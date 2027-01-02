// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The Create card: a clip from its idea to where it is published, in one
//! chat with Claude, step by step.
//!
//! What is generated and how is the host's: `queue` runs the orders,
//! `dreamina`, `flow` and `lumean` are the sites, `steps` is how far the
//! project is, `skills` what Claude goes by. This is what is typed, what is
//! under way, and what goes into the project when it is there.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use concat_doc::commands::Command;
use concat_doc::model::{ItemId, MediaId};
use concat_doc::time::{Tick, TickDur};
use concat_host::browser::BrowserError;
use concat_host::dreamina::{IMAGE_MODELS, Made, Order, SiteError, VIDEO_MODELS, Wrong};
use concat_host::eyes::{self, EyesError, Reply};
use concat_host::instagram::{self, Profile};
use concat_host::kept::Shelf;
use concat_host::lumean::{self, Voice, VoiceError, Voices};
use concat_host::queue::{Job, Queue, Report, State};
use concat_host::scene::{self, IMAGES, Kind, Piece, SOUNDS, Scene, SceneError};
use concat_host::skills::{Personal, Skills};
use concat_host::steps::{Brief, Card, Said, Step, Steps};
use concat_host::{dirs::AppDirs, flow, notice};
use slint::{ModelRc, SharedString, VecModel};

use super::scene::{
    RATIOS, RESOLUTIONS, SceneMsg, eyes_trouble, file_name, language, scene_trouble,
};
use crate::host::on_ui;
use crate::i18n::{t, tf};
use crate::panes::Msg;
use crate::panes::settings::SettingsMsg;
use crate::studio::Studio;
use crate::ui::{MakeAct, MakeData, MakeField, MakePick};

mod accounts;
mod afar;
mod cards;
mod chat;
mod ear;
mod link;
mod listen;
mod mine;
mod out;
mod phone;
mod radar;
mod reels;
mod shelf;
mod show;
mod talk;
mod trial;
mod watch;

use accounts::Signing;
pub use afar::inbox;
use cards::Confirm;
pub use ear::Ear;
use ear::Hearing;
use mine::Mine;
use out::Out;
pub use phone::listener;
use radar::{Radar, Reading};
use shelf::{Looked, Shown};
use show::Lists;
pub use show::step_name;
use talk::Away;
pub use talk::moment;
use trial::Trying;

/// The pages of the settings that are this card's.
pub const ACCOUNTS_PAGE: i32 = 6;
pub const CLAUDE_PAGE: i32 = 8;

/// Everything that can happen to the Create card.
#[derive(Debug)]
pub enum MakeMsg {
    Open,
    Close,
    /// A button, and the row it is in.
    Press(MakeAct, i32),
    /// Something typed.
    Edited(MakeField, String),
    /// Something chosen from a list.
    Chose(MakePick, i32),
    /// The person's phone asks for something, and waits for what came of
    /// it.
    Phone(serde_json::Value, std::sync::mpsc::Sender<phone::Done>),
    /// The chat of that name that belongs to no film, or a new one: the
    /// phone asks for it.
    Talk(Option<String>),
    /// The voice of a card is over.
    Hush(u64),
    /// The scene of the scene card, onto the queue.
    AddScene,
    /// The project made for an idea is open: the idea is the first thing
    /// said in it.
    Begin(String, Vec<PathBuf>, Option<Brief>),

    /// Pictures to go with the next question.
    Attached(Vec<PathBuf>),
    /// Claude is answering: the answer so far.
    Live(u64, String),
    Answered {
        run: u64,
        step: Step,
        answer: Result<Reply, EyesError>,
    },
    /// Claude wrote the cards of a step, or one of them anew.
    Prepared {
        run: u64,
        step: Step,
        only: Option<u64>,
        found: Result<Vec<Card>, EyesError>,
    },
    /// The person's own file for a card.
    CardFile(u64, PathBuf),
    /// The site said what a card costs.
    Quoted {
        run: u64,
        key: String,
        found: Result<u32, SiteError>,
    },
    VoicesRead(Result<Voices, VoiceError>),
    Spoken {
        project: PathBuf,
        card: u64,
        made: Result<PathBuf, VoiceError>,
    },
    /// Files came from Flow.
    Arrived(PathBuf, Vec<PathBuf>),
    FlowOver(Result<(), SiteError>),
    PieceBuilt(Result<Box<Scene>, SceneError>),
    /// The person is through with a sign-in window.
    SignedIn(Signing, Result<(), SiteError>),
    /// An account's credits were looked up.
    Looked(String, Result<Option<u32>, SiteError>),
    FlowLooked(Result<Option<bool>, SiteError>),
    ClaudeLooked(Result<(), EyesError>),
    Queue(Report),
    /// Put what was made for this project into it.
    Settle,

    /// The microphone is open, or is not to be had.
    Listening(Result<Ear, String>),
    /// What was said into it.
    /// A piece of what is being said, written down.
    Said(String),
    /// All of it is written down, or it could not be.
    Heard(Result<(), String>),

    ReelsRead(String, Result<Profile, EyesError>),
    /// Where an account is connected, and what Claude says of the clips of
    /// one.
    MineConnect(Result<String, EyesError>),
    MineStudied(String, Result<concat_host::trends::Study, EyesError>),
    ReelFetched(PathBuf, Result<PathBuf, String>),
    OutChosen(PathBuf),
    Published(Result<String, EyesError>),
    /// A new version of a clip that is out there: where its making is, and
    /// how it ended.
    AgainStage(instagram::Stage),
    AgainDone(Result<String, instagram::AgainError>),

    /// Apify is through: what was counted as spent for it, and what it
    /// brought.
    TrendsRead(
        f64,
        concat_host::trends::Outcome<Vec<concat_host::trends::Clip>>,
    ),
    /// What Claude advises of the trends, by their codes.
    TrendsAdvised(Result<Vec<String>, EyesError>),
    /// Which channel is being read, what all of them brought, and what
    /// Claude makes of it.
    ChannelNow(String),
    ChannelsRead(f64, concat_host::trends::Gathered),
    ChannelsStudied(Result<concat_host::trends::Study, EyesError>),
    /// How far the clip that is taken apart is, and what came of it.
    ClipStage(concat_host::breakdown::Stage),
    ClipTaken(Box<radar::Taken>),

    /// Trial reels: the clip they are made of, how far that is, and what
    /// came of it.
    TrialClip(PathBuf),
    /// What the work for the phone's link says, and which work.
    Link(u64, link::News),
    TrialStage(concat_host::trials::Stage),
    TrialPrepared(Box<trial::Prepared>),
    /// Another description for one of them.
    TrialText(u64, Result<String, EyesError>),
    /// The accounts of Instagram there are.
    TrialAccounts(Result<Vec<(String, String)>, EyesError>),
    /// It is time to look whether one is due, and what became of it.
    TrialTurn,
    TrialSent(u64, Result<String, instagram::Unsent>),
}

/// What is chosen for pictures, or for clips.
#[derive(Default)]
struct Choice {
    /// None chosen until the person does.
    model: Option<usize>,
    size: usize,
    /// 0 free only, 1 paid at once, 2 whichever there is.
    mode: i32,
    /// The most credits one may cost.
    limit: u32,
}

impl Choice {
    /// The most an order may cost.
    fn most(&self) -> u32 {
        if self.mode == 0 { 0 } else { self.limit }
    }
}

/// The Create card's state.
#[derive(Default)]
pub struct MakePane {
    pub open: bool,
    /// The step looked at.
    view: usize,
    queue: Option<Arc<Queue>>,
    config: PathBuf,
    /// The project's folder; none on the launch screen.
    project: Option<PathBuf>,
    steps: Steps,

    personal: Personal,
    skills: Option<Skills>,
    shelf: Option<Shelf>,
    lists: Lists,

    question: String,
    /// What the film is to be about, on the launch screen.
    idea: String,
    attached: Vec<PathBuf>,
    /// The pictures of the question that is out.
    asked_with: Vec<PathBuf>,
    /// Which question is out, and the number of the newest there was.
    run: u64,
    runs: u64,
    thinking: Option<Arc<AtomicBool>>,
    since: Option<std::time::Instant>,
    /// The questions of chats that are not on screen; one of them is being
    /// answered now.
    away: Vec<Away>,
    aside: bool,
    /// What was typed into them and not sent.
    drafts: HashMap<PathBuf, String>,
    /// The project open last.
    last: Option<PathBuf>,
    /// Where the chats are that belong to no film, the one shown, and
    /// whether the launch screen shows them.
    talks: PathBuf,
    talk: Option<PathBuf>,
    talking: bool,
    /// The chat that goes if the person says so.
    dropping: Option<PathBuf>,
    /// The list of skills for the chat is open, and what is looked for.
    picking: bool,
    skill_query: String,
    /// What Claude has answered so far.
    live: String,
    signed_out: bool,
    /// Claude is writing cards, not answering.
    preparing: bool,
    /// The last edits the chat made to the timeline: in which message, how
    /// many, and the document after them.
    edits: Option<(usize, usize, concat_doc::model::Model)>,

    /// The card open for typing, and what is typed.
    editing: Option<u64>,
    card_text: String,
    card_seconds: u32,
    card_note: String,
    /// The orders approved on the cards since the program started.
    started: Vec<u64>,
    /// What a card costs, by what it is made with.
    prices: HashMap<String, u32>,
    quoting: Option<Arc<AtomicBool>>,
    /// Asked about before it goes out.
    confirm: Option<Confirm>,
    thumbs: RefCell<HashMap<PathBuf, slint::Image>>,
    /// What is seen of voices and clips, and the voice that is played.
    wides: RefCell<HashMap<PathBuf, slint::Image>>,
    arts: RefCell<HashMap<PathBuf, listen::Art>>,
    listened: Option<listen::Listened>,

    photo: Choice,
    /// As the card needs it, then the network's own.
    photo_ratio: usize,
    photo_count: u32,
    clip: Choice,
    /// Dreamina, then Flow.
    site: i32,

    flow: Option<Arc<AtomicBool>>,
    /// The card whose picture is made there now.
    flow_card: Option<u64>,
    /// A prompt to put into the page that is open.
    flow_prompt: Arc<Mutex<Option<String>>>,

    key: String,
    has_key: bool,
    voices: Option<Voices>,
    speaking: Option<Arc<AtomicBool>>,

    account: Option<usize>,
    account_name: String,
    /// The account being given another name, or being asked about before it
    /// is taken away.
    renaming: Option<usize>,
    removing: Option<usize>,
    looking: bool,
    signing: Option<(Signing, Arc<AtomicBool>)>,
    /// 0 not known, 1 signed in, 2 not, 3 being looked at.
    claude: i32,
    running: Option<Arc<AtomicBool>>,
    /// What stopped the queue, where only the person can help.
    needed: Option<SiteError>,
    note: String,

    /// The step whose instruction the settings show, and the skill.
    rule_step: usize,
    skill: Option<usize>,
    skill_text: String,

    hearing: Hearing,
    looked: Option<Looked>,
    shown: Option<Shown>,
    out: Out,
    radar: Radar,
    mine: Mine,
    /// What the phone gave a link of.
    link: link::Link,
    trying: Trying,
    /// What the phone wants the film to be that it has just begun.
    wanted: Option<afar::Wanted>,
}

/// What stopped a site, in words.
fn site_trouble(error: &SiteError) -> String {
    match error {
        SiteError::Browser(BrowserError::Missing) => t("make.noBrowser"),
        SiteError::Browser(BrowserError::Start(why)) => tf("make.browserFailed", &[why]),
        SiteError::Browser(BrowserError::Closed) => t("make.browserClosed"),
        SiteError::Browser(BrowserError::Silent) => t("make.browserSilent"),
        SiteError::Browser(BrowserError::Script(why)) => tf("make.siteChanged", &[why]),
        SiteError::SignedOut => t("make.siteSignedOut"),
        SiteError::Stuck(step) => tf("make.siteChanged", &[step]),
        SiteError::NoOption(option) => tf("make.noOption", &[option]),
        SiteError::Wrong(Wrong::Model) => t("make.wrongModel"),
        SiteError::Wrong(Wrong::Shape) => t("make.wrongShape"),
        SiteError::Wrong(Wrong::Amount) => t("make.wrongAmount"),
        SiteError::Wrong(Wrong::Images) => t("make.wrongImages"),
        SiteError::Wrong(Wrong::Sounds) => t("make.wrongSounds"),
        SiteError::Wrong(Wrong::Prompt) => t("make.wrongPrompt"),
        SiteError::Costs(cost, limit) => tf("make.costs", &[cost, limit]),
        SiteError::NoPrice => t("make.noPrice"),
        SiteError::AskedToPay => t("make.askedToPay"),
        SiteError::Rejected(why) => tf("make.rejected", &[why]),
        SiteError::Never => t("make.never"),
        SiteError::File(why) => tf("scene.fileFailed", &[why]),
        SiteError::Damaged(why) => tf("make.damaged", &[why]),
        SiteError::Cancelled => t("make.stopped"),
    }
}

/// Why nothing was spoken, in words. None when the person stopped it.
fn voice_trouble(error: &VoiceError) -> Option<String> {
    Some(match error {
        VoiceError::Cancelled => return None,
        VoiceError::NoKey => t("make.noKey"),
        VoiceError::BadKey => t("make.badKey"),
        VoiceError::TooLong(needed, left) => tf("make.tooFewCharacters", &[needed, left]),
        VoiceError::Rejected(why) | VoiceError::Failed(why) => tf("make.voiceFailed", &[why]),
    })
}

/// Starts `work` on a thread of its own: these wait for minutes or hours.
fn start(work: impl FnOnce() + Send + 'static) -> bool {
    std::thread::Builder::new()
        .name("concat make".to_owned())
        .spawn(work)
        .inspect_err(|error| log::error!("make: no thread to work on: {error}"))
        .is_ok()
}

/// Hands `msg` to the card from any thread.
fn tell(msg: MakeMsg) {
    on_ui(move |studio, _, _| studio.handle(Msg::Make(msg)));
}

fn number(text: &str) -> Option<u32> {
    match text.trim() {
        "" => Some(0),
        text => text.parse().ok(),
    }
}

/// The selected video clip: its id, its file, its name, and the seconds of
/// the file it shows.
fn piece(studio: &Studio) -> Option<(String, PathBuf, String, f64, f64)> {
    let doc = studio.committed();
    let items = crate::doc_view::items(doc);
    let (id, item) = items.iter().find(|(id, item)| {
        studio.selection.contains(&id.to_string())
            && crate::doc_view::kind(doc, item) == crate::doc_view::Kind::Video
    })?;
    let from = crate::doc_view::source_second(item, crate::doc_view::start_s(item));
    let to = crate::doc_view::source_second(item, crate::doc_view::end_s(item));
    Some((
        id.to_string(),
        PathBuf::from(&crate::doc_view::media_of(doc, item)?.path),
        item.name.clone(),
        from.min(to),
        from.max(to),
    ))
}

/// The bin's id for `file`, which is in the project's folder already.
fn into_bin(studio: &mut Studio, file: &Path) -> Result<MediaId, String> {
    let path = file.to_string_lossy().into_owned();
    let held = |studio: &Studio| {
        crate::doc_view::bin(studio.committed())
            .find(|(_, media)| media.path == path)
            .map(|(id, _)| id)
    };
    if let Some(id) = held(studio) {
        return Ok(id);
    }
    let media = concat_host::media::probe(&path)?.to_new_media();
    studio
        .apply(Command::AddMedia { media })
        .and_then(|id| id.typed::<MediaId>())
        .or_else(|| held(studio))
        .ok_or_else(|| file_name(file))
}

/// Puts what `job` made into the open project: into the bin, and a clip
/// where it belongs - in the place of the one it was made for, which stays
/// in the bin, or after the last.
fn place(studio: &mut Studio, job: &Job) -> Result<(), String> {
    for file in &job.files {
        let media = into_bin(studio, file)?;
        if job.order.made != Made::Video {
            continue;
        }
        let old = job.replaces.as_deref().and_then(|wanted| {
            crate::doc_view::items(studio.committed())
                .into_iter()
                .find(|(id, _)| id.to_string() == wanted)
                .map(|(id, _)| id)
        });
        if let Some(item) = old {
            let item: ItemId = item;
            let mut shown = concat_host::media::probe(&file.to_string_lossy())?.to_new_media();
            shown.name = file_name(file);
            studio.apply(Command::ReplaceClipMedia {
                item,
                file: shown,
                enhanced: false,
                copy_start: TickDur::ZERO,
                source_start: Some(Tick::ZERO),
            });
        } else {
            let doc = studio.committed();
            let end = crate::doc_view::items(doc)
                .iter()
                .filter(|(_, item)| {
                    crate::doc_view::kind(doc, item) == crate::doc_view::Kind::Video
                })
                .map(|(_, item)| crate::doc_view::end_s(item))
                .fold(0.0, f64::max);
            studio.apply(Command::AddClipAtFirstFree {
                media,
                start: crate::doc_view::tick(end),
            });
        }
    }
    studio.request_preview();
    Ok(())
}

/// The order for the clip of `scene`.
fn scene_job(scene: &Scene, account: String, project: &Path) -> Job {
    let files = |kind| -> Vec<PathBuf> {
        scene
            .files(kind)
            .into_iter()
            .map(|(_, file)| file)
            .collect()
    };
    let settings = &scene.settings;
    Job {
        name: scene.name(),
        account,
        order: Order {
            made: Made::Video,
            model: settings.model.clone(),
            prompt: scene.prompt.clone(),
            ratio: settings.ratio.clone(),
            resolution: settings.resolution.clone(),
            duration: settings.duration,
            count: 1,
            images: files(Kind::Image),
            sounds: files(Kind::Audio),
            limit: if settings.paid { settings.limit } else { 0 },
            fast: settings.paid,
        },
        folder: project.join("generated"),
        project: project.to_string_lossy().into_owned(),
        ..Job::default()
    }
}

impl MakePane {
    /// The card with the queue, the accounts and the person's instruction
    /// as they were left.
    pub fn open(dirs: &AppDirs) -> MakePane {
        let personal = Personal::open(&dirs.config);
        personal.take_effect();
        let skills = Skills::open(&dirs.data);
        // The first time, the ones the Claude app has are taken over; later
        // it is only asked what they are for.
        {
            let skills = skills.clone();
            start(move || {
                let found = if skills.names().is_empty() {
                    skills.fetch(false)
                } else {
                    skills.learn()
                };
                match found {
                    Ok(found) => log::info!("make: {} skills are the Claude app's", found.came),
                    Err(error) => log::warn!("make: the skills were not read: {error}"),
                }
            });
        }
        MakePane {
            queue: Some(Arc::new(Queue::open(&dirs.data.join("generate")))),
            config: dirs.config.clone(),
            talks: dirs.data.join("chats"),
            has_key: lumean::key(&dirs.config).is_some(),
            personal,
            skills: Some(skills),
            shelf: Some(Shelf::open(&dirs.data)),
            out: Out::open(&dirs.data),
            radar: Radar::open(dirs),
            mine: Mine::open(dirs),
            link: link::Link::open(&dirs.data),
            trying: Trying::open(dirs),
            photo: Choice {
                size: 1,
                ..Choice::default()
            },
            photo_count: 1,
            ..MakePane::default()
        }
    }

    /// Another project is open, or none.
    pub fn project_changed(&mut self, project: Option<PathBuf>) {
        if let Some(cancel) = self.quoting.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.leave_chat();
        self.editing = None;
        self.confirm = None;
        self.radar.open = false;
        self.flow_card = None;
        self.looked = None;
        self.shown = None;
        self.thumbs.borrow_mut().clear();
        self.wides.borrow_mut().clear();
        self.arts.borrow_mut().clear();
        self.hush();
        self.steps = Steps::default();
        self.view = 0;
        if let Some(folder) = &project {
            match Steps::open(folder) {
                Ok(steps) => self.steps = steps,
                Err(error) => {
                    // Not written over: without a project to keep them in,
                    // nothing here is saved.
                    on_ui(move |studio, _, _| {
                        studio.notify(&tf("scene.fileFailed", &[&error]), true);
                    });
                    self.project = None;
                    return;
                }
            }
            self.view = self.steps.current() as usize;
            self.clip.model = self.network();
            // Whoever talked to Claude here goes on with that.
            self.open = !self.steps.chat.is_empty();
            self.last = project.clone();
            // What was made while it was closed goes in once it is whole.
            tell(MakeMsg::Settle);
        }
        self.project = project;
        if self.project.is_some() {
            self.return_to_chat();
        } else {
            self.open = false;
            self.resume_talk();
        }
    }

    fn save(&self, studio: &mut Studio) {
        let Some(folder) = self.place() else { return };
        // A chat that belongs to no film has its folder from when something
        // is said in it.
        if self.free()
            && let Err(error) = std::fs::create_dir_all(folder)
        {
            studio.notify(&tf("scene.fileFailed", &[&error]), true);
        } else if let Err(error) = self.steps.save(folder) {
            studio.notify(&tf("scene.fileFailed", &[&error]), true);
        }
    }

    fn viewed(&self) -> Step {
        Step::at(self.view)
    }

    /// Says what went wrong where the person is looking: in the chat, or
    /// over the window when the chat is not there.
    fn trouble(&mut self, said: String, studio: &mut Studio) {
        if said.is_empty() {
            return;
        }
        let seen = match &self.project {
            Some(_) => self.open,
            None => self.talking && self.talk.is_some(),
        };
        if !seen && !self.aside {
            studio.notify(&said, true);
            return;
        }
        // Said twice in a row it is said once.
        if self
            .steps
            .chat
            .last()
            .is_none_or(|last| !last.trouble || last.text != said)
        {
            self.steps.say(Said {
                text: said,
                step: self.view,
                trouble: true,
                ..Said::default()
            });
            self.save(studio);
        }
    }

    /// Applies one message. The studio is the rest of the window; while
    /// this runs the studio's copy of the pane is a blank it must not read.
    pub fn update(&mut self, msg: MakeMsg, studio: &mut Studio) {
        match msg {
            MakeMsg::Open => self.open = true,
            MakeMsg::Close => {
                self.open = false;
                self.hush();
                self.looked = None;
                self.shown = None;
            }
            MakeMsg::Press(act, row) => self.press(act, row, studio),
            MakeMsg::Edited(field, text) => self.edited(field, text, studio),
            MakeMsg::Chose(pick, index) => self.chose(pick, index, studio),
            MakeMsg::Phone(order, answer) => {
                let done = crate::i18n::in_language("ru", || self.phone_act(&order, studio));
                let _ = answer.send(done);
            }
            MakeMsg::Talk(name) => self.talk_afar(name, studio),
            MakeMsg::Hush(card) => self.hushed(card),
            MakeMsg::AddScene => self.add_scene(studio),
            MakeMsg::Begin(idea, pictures, brief) => {
                self.open = true;
                self.view = 0;
                self.begin_wanted(&idea, studio);
                self.attached = pictures;
                self.ask_with(idea, brief, studio);
            }

            MakeMsg::Attached(files) => self.attached.extend(files),
            MakeMsg::Live(run, text) => {
                if run != self.run {
                    self.live_away(run, text);
                } else if self.thinking.is_some() {
                    self.live = text;
                }
            }
            MakeMsg::Answered { run, step, answer } => {
                if run == self.run {
                    self.answered(step, answer, studio);
                } else {
                    self.beside(run, studio, |pane, studio| {
                        pane.answered(step, answer, studio);
                    });
                }
            }
            MakeMsg::Prepared {
                run,
                step,
                only,
                found,
            } => {
                if run == self.run {
                    self.prepared(step, only, found, studio);
                } else {
                    self.beside(run, studio, |pane, studio| {
                        pane.prepared(step, only, found, studio);
                    });
                }
            }
            MakeMsg::CardFile(id, path) => self.own_file(id, &path, studio),
            MakeMsg::Quoted { run, key, found } => {
                self.quoting = None;
                match found {
                    Ok(credits) => {
                        self.prices.insert(key, credits);
                        if run == self.run {
                            self.ask_first(studio);
                        }
                    }
                    Err(SiteError::Cancelled) => {}
                    Err(error) => self.trouble(site_trouble(&error), studio),
                }
            }
            MakeMsg::VoicesRead(found) => match found {
                Ok(voices) => self.voices = Some(voices),
                Err(error) => {
                    self.has_key &= error != VoiceError::BadKey;
                    if let Some(said) = voice_trouble(&error) {
                        self.trouble(said, studio);
                    }
                }
            },
            MakeMsg::Spoken {
                project,
                card,
                made,
            } => self.spoken(&project, card, made, studio),
            MakeMsg::Arrived(project, files) => {
                if self.project.as_ref() == Some(&project) {
                    for file in &files {
                        match into_bin(studio, file) {
                            Ok(_) => {
                                studio.notify(&tf("make.inProject", &[&file_name(file)]), false);
                            }
                            Err(error) => studio.notify(&error, true),
                        }
                    }
                    if let Some(id) = self.flow_card.take() {
                        self.has_file(id, files, studio);
                    }
                }
            }
            MakeMsg::FlowOver(ended) => {
                self.flow = None;
                let said = match &ended {
                    Ok(()) | Err(SiteError::Cancelled) => String::new(),
                    Err(error) => site_trouble(error),
                };
                // Closed before its picture came: it is to be approved
                // anew, and those behind it with it.
                if let Some(id) = self.flow_card.take() {
                    for card in &mut self.steps.cards {
                        card.approved = false;
                        if card.id == id {
                            card.why = if said.is_empty() {
                                t("make.flowNoPicture")
                            } else {
                                said.clone()
                            };
                        }
                    }
                } else {
                    self.trouble(said, studio);
                }
            }
            MakeMsg::PieceBuilt(made) => match made {
                Ok(scene) => {
                    self.note.clear();
                    studio.notify(&t("make.pieceReady"), false);
                    studio.handle(Msg::Scene(SceneMsg::SceneChosen(scene.folder)));
                    studio.handle(Msg::Scene(SceneMsg::TabChanged(0)));
                    studio.handle(Msg::Scene(SceneMsg::Open));
                }
                Err(error) => self.trouble(scene_trouble(&error), studio),
            },
            MakeMsg::SignedIn(which, ended) => self.signed_in(which, ended, studio),
            MakeMsg::Looked(account, found) => {
                self.looking = false;
                match found {
                    Ok(_) => {
                        studio.notify(&tf("make.signedInTo", &[&account]), false);
                        // The first one there is needs no choosing.
                        if self.account.is_none() {
                            self.account = self.queue.as_ref().and_then(|queue| {
                                queue
                                    .accounts()
                                    .iter()
                                    .position(|held| held.name == account)
                            });
                        }
                        self.kick(studio);
                    }
                    Err(error) => studio.notify(&site_trouble(&error), true),
                }
            }
            MakeMsg::FlowLooked(found) => {
                self.looking = false;
                match found {
                    Ok(signed) => {
                        self.personal.flow_signed = signed;
                        self.keep_personal(studio);
                    }
                    Err(error) => studio.notify(&site_trouble(&error), true),
                }
            }
            MakeMsg::ClaudeLooked(found) => {
                self.claude = if found.is_ok() { 1 } else { 2 };
                self.signed_out = found == Err(EyesError::SignedOut);
            }
            MakeMsg::Queue(report) => self.reported(report, studio),
            MakeMsg::Settle => self.settle(studio),

            MakeMsg::Listening(found) => self.listening(found, studio),
            MakeMsg::Said(piece) => self.said_aloud(&piece, studio),
            MakeMsg::Heard(found) => self.heard(found, studio),

            MakeMsg::ReelsRead(wanted, found) => self.reels_read(&wanted, found, studio),
            MakeMsg::MineConnect(found) => self.mine_connect(found, studio),
            MakeMsg::MineStudied(id, found) => self.mine_studied(id, found, studio),
            MakeMsg::ReelFetched(project, found) => self.reel_fetched(&project, found, studio),
            MakeMsg::OutChosen(path) => self.out.clip = Some(path),
            MakeMsg::Published(found) => self.published(found, studio),
            MakeMsg::AgainStage(stage) => self.out.busy = out::busy(stage),
            MakeMsg::AgainDone(found) => self.again_done(found, studio),
            MakeMsg::TrendsRead(reserved, brought) => self.trends_read(reserved, brought, studio),
            MakeMsg::TrendsAdvised(found) => self.trends_advised(found, studio),
            MakeMsg::ClipStage(stage) => self.clip_stage(stage),
            MakeMsg::ClipTaken(found) => self.clip_taken(*found, studio),
            MakeMsg::ChannelNow(name) => self.channel_now(name),
            MakeMsg::ChannelsRead(reserved, out) => self.channels_read(reserved, out, studio),
            MakeMsg::ChannelsStudied(found) => self.channels_studied(found, studio),
            MakeMsg::Link(run, news) => self.link.heard(run, news),
            MakeMsg::TrialClip(path) => self.prepare_trials(trial::Source::Clip(path), studio),
            MakeMsg::TrialStage(stage) => self.trial_stage(stage),
            MakeMsg::TrialPrepared(found) => self.trials_prepared(*found, studio),
            MakeMsg::TrialText(id, found) => self.trial_text(id, found, studio),
            MakeMsg::TrialAccounts(found) => self.trial_accounts(found, studio),
            MakeMsg::TrialTurn => self.turn_trials(studio),
            MakeMsg::TrialSent(id, found) => self.trial_sent(id, found, studio),
        }
    }

    fn press(&mut self, act: MakeAct, row: i32, studio: &mut Studio) {
        let at = usize::try_from(row).unwrap_or(usize::MAX);
        match act {
            MakeAct::View => {
                self.view = at.min(Step::ALL.len() - 1);
                self.confirm = None;
            }
            MakeAct::Accept | MakeAct::Skip => self.accept(Step::at(at), studio),
            MakeAct::Redo => {
                self.steps.redo(Step::at(at));
                self.save(studio);
            }

            MakeAct::Ask => {
                let question = std::mem::take(&mut self.question);
                self.ask(question, studio);
            }
            MakeAct::StopAsking => {
                for cancel in self.thinking.iter().chain(&self.quoting) {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            MakeAct::ChangeApply
            | MakeAct::ChangeUndo
            | MakeAct::ChangeLeave
            | MakeAct::ChangeAnew => {
                self.press_change(act, at / 100, at % 100, studio);
            }
            MakeAct::Attach => crate::host::pick_files_then(
                t("scene.choosePicture"),
                Some((t("scene.choosePicture"), IMAGES)),
                |studio, _, _, paths| {
                    studio.handle(Msg::Make(MakeMsg::Attached(paths)));
                },
            ),
            MakeAct::DropAttached => self.attached.clear(),
            MakeAct::Dictate => self.dictate(row, studio),

            MakeAct::Prepare => self.prepare(None, studio),
            MakeAct::ApproveAll => self.approve_all(studio),
            MakeAct::Quote => self.quote(studio),
            MakeAct::Confirm => self.confirmed(studio),
            MakeAct::LeaveConfirm => self.confirm = None,
            MakeAct::CardApprove
            | MakeAct::CardEdit
            | MakeAct::CardSave
            | MakeAct::CardLeave
            | MakeAct::CardAsk
            | MakeAct::CardOwn
            | MakeAct::CardAnew
            | MakeAct::CardPicture
            | MakeAct::CardRemove
            | MakeAct::CardCancel
            | MakeAct::CardRemedy
            | MakeAct::CardKeep
            | MakeAct::CardShelf
            | MakeAct::CardTake
            | MakeAct::CardPlay => self.press_card(act, row, studio),

            MakeAct::TalkShow
            | MakeAct::TalkLeave
            | MakeAct::TalkNew
            | MakeAct::TalkOpen
            | MakeAct::TalkAsk
            | MakeAct::TalkDrop
            | MakeAct::TalkKeep
            | MakeAct::BackToFilm
            | MakeAct::SkillsPick
            | MakeAct::SkillTick
            | MakeAct::SkillDrop
            | MakeAct::SkillsClear
            | MakeAct::SkillWhole
            | MakeAct::SkillBack => self.press_talk(act, at, studio),

            MakeAct::Captions => {
                self.open = false;
                on_ui(|studio, _, _| {
                    studio.handle(Msg::Captions(crate::panes::captions::CaptionsMsg::Open));
                });
            }
            MakeAct::Export => {
                self.open = false;
                on_ui(|studio, _, _| {
                    studio.handle(Msg::Export(crate::panes::export::ExportMsg::Open));
                });
            }
            MakeAct::CheckClip => {
                studio.handle(Msg::Scene(SceneMsg::TabChanged(2)));
                studio.handle(Msg::Scene(SceneMsg::Open));
            }
            MakeAct::OpenScene => studio.handle(Msg::Scene(SceneMsg::Open)),
            MakeAct::Run => self.start_queue(),
            MakeAct::Stop => {
                if let Some(cancel) = &self.running {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            MakeAct::JobAgain | MakeAct::JobRemove => {
                let Some(queue) = &self.queue else { return };
                let Some(id) = queue.jobs().get(at).map(|job| job.id) else {
                    return;
                };
                let changed = if act == MakeAct::JobAgain {
                    queue.again(id)
                } else {
                    queue.remove(id)
                };
                if let Err(error) = changed {
                    self.trouble(site_trouble(&error), studio);
                }
                self.pump(studio);
            }
            MakeAct::RedoPiece => {
                let note = self.note.clone();
                self.redo_piece(None, note, studio);
            }

            MakeAct::OpenAccounts
            | MakeAct::OpenRules
            | MakeAct::SignIn
            | MakeAct::SignInDone
            | MakeAct::LookAccount
            | MakeAct::RemoveAccount
            | MakeAct::RemoveSure
            | MakeAct::RenameAccount
            | MakeAct::SaveName
            | MakeAct::LeaveAccount
            | MakeAct::SignInClaude
            | MakeAct::LookClaude
            | MakeAct::SignInFlow
            | MakeAct::CloseFlow
            | MakeAct::KeepKey
            | MakeAct::ChangeKey
            | MakeAct::ReadVoices
            | MakeAct::FetchSkills
            | MakeAct::FetchSkill
            | MakeAct::ShowSkills
            | MakeAct::SaveSkill
            | MakeAct::RemoveSkill
            | MakeAct::ResetStep => self.press_settings(act, at, studio),

            MakeAct::ShelfOpen
            | MakeAct::ShelfTake
            | MakeAct::ShelfRemove
            | MakeAct::ShelfClose
            | MakeAct::LookAt
            | MakeAct::LookOn
            | MakeAct::LookClose
            | MakeAct::LookTake
            | MakeAct::LookShow
            | MakeAct::LookAnew => self.press_shelf(act, row, studio),

            MakeAct::OutLoad
            | MakeAct::OutChoose
            | MakeAct::OutPublish
            | MakeAct::OutTable
            | MakeAct::OutFetch
            | MakeAct::OutOpen
            | MakeAct::OutAgain => self.press_out(act, at, studio),

            MakeAct::TrendsOpen
            | MakeAct::TrendsClose
            | MakeAct::TrendsFind
            | MakeAct::TrendsStop
            | MakeAct::TrendsShow
            | MakeAct::TrendsRepeat
            | MakeAct::TrendsLike
            | MakeAct::TrendsHide
            | MakeAct::TrendsMore
            | MakeAct::TrendsAdvise
            | MakeAct::TrendsTable
            | MakeAct::WatchClose
            | MakeAct::WatchToggle
            | MakeAct::WatchMute
            | MakeAct::WatchSeek
            | MakeAct::WatchPage
            | MakeAct::BreakdownClose
            | MakeAct::BreakdownSave
            | MakeAct::BreakdownFilm
            | MakeAct::ChannelAdd
            | MakeAct::ChannelRead
            | MakeAct::ChannelTable
            | MakeAct::ChannelRemove
            | MakeAct::ChannelShow
            | MakeAct::ChannelStudy
            | MakeAct::KeepTrendsKey
            | MakeAct::ChangeTrendsKey => self.press_radar(act, at, studio),

            MakeAct::MineShow
            | MakeAct::MineAccounts
            | MakeAct::MineAccount
            | MakeAct::MineConnect
            | MakeAct::MineStudy
            | MakeAct::MineCopies => self.press_mine(act, at, studio),

            MakeAct::TrialShow
            | MakeAct::TrialFile
            | MakeAct::TrialFilms
            | MakeAct::TrialFilm
            | MakeAct::TrialStop
            | MakeAct::TrialOther
            | MakeAct::TrialKeep
            | MakeAct::TrialDrop
            | MakeAct::TrialQueue
            | MakeAct::TrialBack
            | MakeAct::TrialAccount
            | MakeAct::TrialAgree
            | MakeAct::TrialHalt
            | MakeAct::TrialPlan
            | MakeAct::TrialSooner
            | MakeAct::TrialAfter
            | MakeAct::TrialNextDay
            | MakeAct::TrialWatch
            | MakeAct::TrialCover
            | MakeAct::TrialAnew
            | MakeAct::TrialType
            | MakeAct::TrialEarlier
            | MakeAct::TrialLater
            | MakeAct::TrialEdit
            | MakeAct::TrialRemove
            | MakeAct::TrialAgain
            | MakeAct::TrialPage => self.press_trial(act, at, studio),

            MakeAct::CreateFilm => {
                let idea = self.idea.trim().to_owned();
                if idea.is_empty() {
                    return;
                }
                let pictures = std::mem::take(&mut self.attached);
                // Opening a project has a word with this card, so not
                // while the card is speaking.
                on_ui(move |studio, _, _| {
                    studio.handle(Msg::Start(crate::panes::start::StartMsg::Film(
                        idea, pictures, None,
                    )));
                });
            }
        }
    }

    /// The person is content with `step`, or goes on without it.
    fn accept(&mut self, step: Step, studio: &mut Studio) {
        if !self.steps.open_to(step) {
            return;
        }
        self.steps.accept(step);
        self.editing = None;
        self.confirm = None;
        self.save(studio);
        if step == Step::Publish {
            return;
        }
        self.view = step as usize + 1;
        self.follow(studio);
    }

    fn edited(&mut self, field: MakeField, text: String, studio: &mut Studio) {
        match field {
            MakeField::Question => self.question = text,
            MakeField::Idea => self.idea = text,
            MakeField::Story => {
                if !self.steps.accepted(Step::Story) {
                    self.steps.story = text;
                    self.save(studio);
                }
            }
            MakeField::Board => {
                if !self.steps.accepted(Step::Board) {
                    self.steps.board = text;
                    self.save(studio);
                }
            }
            MakeField::Caption => {
                self.steps.caption = text;
                self.save(studio);
            }
            MakeField::FilmSeconds => {
                if let Some(seconds) = number(&text) {
                    self.steps.seconds = seconds;
                    self.save(studio);
                }
            }
            MakeField::PhotoLimit => {
                if let Some(credits) = number(&text) {
                    self.photo.limit = credits;
                }
            }
            MakeField::ClipLimit => {
                if let Some(credits) = number(&text) {
                    self.clip.limit = credits;
                }
            }
            MakeField::Key => self.key = text,
            MakeField::Note => self.note = text,
            MakeField::CardText => self.card_text = text,
            MakeField::CardNote => self.card_note = text,
            MakeField::CardSeconds => {
                if let Some(seconds) = number(&text) {
                    self.card_seconds = seconds;
                }
            }
            MakeField::AccountName => self.account_name = text,
            MakeField::Instruction => {
                self.personal.instruction = text;
                self.keep_personal(studio);
            }
            MakeField::ProjectRules => {
                self.steps.rules = text;
                self.save(studio);
            }
            MakeField::StepRule => {
                self.personal.steps.insert(self.rule_step, text);
                self.keep_personal(studio);
            }
            MakeField::SkillText => self.skill_text = text,
            MakeField::SkillQuery => self.skill_query = text,
            MakeField::Channel | MakeField::TrendsKey | MakeField::TrendsLimit => {
                self.radar_edited(field, text, studio)
            }
            MakeField::TrialCaption => self.trial_edited(text, studio),
            MakeField::ShelfQuery => {
                if let Some(shown) = &mut self.shown {
                    shown.query = text;
                }
            }
        }
    }

    fn chose(&mut self, pick: MakePick, index: i32, studio: &mut Studio) {
        let Ok(at) = usize::try_from(index) else {
            return;
        };
        // What is asked about is what was chosen then.
        self.confirm = None;
        match pick {
            MakePick::Site => self.site = index,
            MakePick::PhotoModel => {
                self.photo.model = Some(at);
                // The sizes and shapes are the network's own.
                self.photo.size = 1;
                self.photo_ratio = 0;
            }
            MakePick::PhotoRatio => self.photo_ratio = at,
            MakePick::PhotoSize => self.photo.size = at,
            MakePick::PhotoCount => self.photo_count = index as u32 + 1,
            MakePick::PhotoMode => self.photo.mode = index,
            MakePick::Account => self.account = Some(at),
            MakePick::Network => {
                self.clip.model = Some(at);
                self.steps.network = VIDEO_MODELS.get(at).copied().unwrap_or("").to_owned();
                self.save(studio);
            }
            MakePick::FilmRatio => {
                self.set_ratio(RATIOS.get(at).copied().unwrap_or(""), studio);
                self.save(studio);
            }
            MakePick::ClipSize => self.clip.size = at,
            MakePick::ClipMode => self.clip.mode = index,
            // The card's row times a hundred, and the voice.
            MakePick::CardVoice => {
                let voice = self
                    .voices
                    .as_ref()
                    .and_then(|voices| voices.voices.get(at % 100));
                if let (Some(card), Some(voice)) = (self.steps.cards.get(at / 100), voice) {
                    self.steps
                        .casting
                        .insert(card.kind.clone(), voice.name.clone());
                    self.save(studio);
                }
            }
            MakePick::Set => {
                self.steps.set = concat_host::skills::SETS
                    .get(at)
                    .copied()
                    .unwrap_or("")
                    .to_owned();
                self.save(studio);
            }
            MakePick::ShelfKind => {
                if let Some(shown) = &mut self.shown {
                    shown.kind = index;
                }
            }
            MakePick::ChannelShares
            | MakePick::ChannelMost
            | MakePick::ChannelDays
            | MakePick::TrendsTop
            | MakePick::TrendsDays
            | MakePick::TrendsLeast
            | MakePick::TrendsMarked
            | MakePick::TrendsShown => {
                self.radar_chose(pick, at, studio);
            }
            MakePick::MineTab => self.mine.tab = at as i32,
            MakePick::TrialCount | MakePick::TrialGap | MakePick::TrialGraduates => {
                self.trial_chose(pick, at, studio);
            }
            MakePick::ModelWrite
            | MakePick::ModelLook
            | MakePick::ModelSmall
            | MakePick::RuleStep
            | MakePick::Skill
            | MakePick::SkillPlace => self.chose_setting(pick, at, studio),
        }
    }

    /// The film's shape from now on; the timeline takes it over while there
    /// is nothing on it.
    fn set_ratio(&mut self, ratio: &str, studio: &mut Studio) {
        if !RATIOS.contains(&ratio) {
            return;
        }
        self.steps.ratio = ratio.to_owned();
        let doc = studio.committed();
        if !crate::doc_view::items(doc).is_empty() {
            return;
        }
        let (Some(id), Some(sequence)) = (
            crate::doc_view::showing(doc),
            crate::doc_view::sequence(doc),
        ) else {
            return;
        };
        let sides = ratio
            .split_once(':')
            .and_then(|(across, down)| Some((across.parse::<f64>().ok()?, down.parse().ok()?)));
        let Some((across, down)) = sides else { return };
        let short = sequence.frame.width.min(sequence.frame.height).get();
        let long = |much: f64, less: f64| {
            // Even, as the encoders want it.
            ((f64::from(short) * much / less / 2.0).round() * 2.0) as u32
        };
        let (width, height) = if across >= down {
            (long(across, down), short)
        } else {
            (short, long(down, across))
        };
        let mut frame = sequence.frame.clone();
        if let (Some(width), Some(height)) = (
            std::num::NonZeroU32::new(width),
            std::num::NonZeroU32::new(height),
        ) && (frame.width, frame.height) != (width, height)
        {
            frame.width = width;
            frame.height = height;
            studio.apply(Command::SetTimelineVideo {
                sequence: id,
                frame,
            });
        }
    }

    /// Which of the networks the film is made with.
    fn network(&self) -> Option<usize> {
        VIDEO_MODELS
            .iter()
            .position(|model| *model == self.steps.network)
    }

    // ── pictures ──

    /// The project's folder for what is generated, or a word that none is
    /// open.
    fn folder(&self, studio: &mut Studio) -> Option<(PathBuf, PathBuf)> {
        let Some(project) = self.project.clone() else {
            studio.notify(&t("sounds.openProjectFirst"), true);
            return None;
        };
        let folder = project.join("generated");
        Some((project, folder))
    }

    /// Opens Flow with `prompt` in its field; in the window that is open
    /// already, when one is.
    fn open_flow(&mut self, prompt: String, studio: &mut Studio) {
        let waiting = Arc::clone(&self.flow_prompt);
        *self
            .flow_prompt
            .lock()
            .unwrap_or_else(|held| held.into_inner()) = Some(prompt);
        if self.flow.is_some() {
            return;
        }
        let Some((project, folder)) = self.folder(studio) else {
            return;
        };
        let Some(queue) = self.queue.clone() else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.flow = Some(Arc::clone(&cancel));
        if !start(move || {
            let ended = queue.in_profile(flow::PROFILE, flow::HOME, |browser| {
                std::fs::create_dir_all(&folder)
                    .map_err(|error| SiteError::File(format!("{}: {error}", folder.display())))?;
                // Without a sign-in the page is there and nothing works.
                if flow::signed_in(browser)? == Some(false) {
                    return Err(SiteError::SignedOut);
                }
                let mut known = flow::arrived(&folder, &[]);
                browser.download_to(&folder)?;
                browser.go(flow::HOME)?;
                browser.show()?;
                while !cancel.load(Ordering::Relaxed) && browser.alive() {
                    let prompt = waiting
                        .lock()
                        .unwrap_or_else(|held| held.into_inner())
                        .take();
                    if let Some(prompt) = prompt
                        && !flow::fill(browser, &prompt, &cancel)?
                    {
                        on_ui(|studio, _, _| studio.notify(&t("make.flowNoField"), true));
                    }
                    let files = flow::arrived(&folder, &known);
                    if !files.is_empty() {
                        known.extend(files.iter().cloned());
                        tell(MakeMsg::Arrived(project.clone(), files));
                    }
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
                Ok(())
            });
            tell(MakeMsg::FlowOver(ended));
        }) {
            self.flow = None;
        }
    }

    /// Flow in the person's own browser, where they are signed in: the
    /// prompt is on the clipboard, and what they download is taken over.
    fn open_flow_outside(&mut self, prompt: &str, studio: &mut Studio) {
        copy_text(prompt);
        if self.flow.is_some() {
            return;
        }
        let Some((project, folder)) = self.folder(studio) else {
            return;
        };
        let Some(downloads) = std::env::home_dir().map(|home| home.join("Downloads")) else {
            return;
        };
        if let Err(error) = crate::platform::open_link(flow::HOME) {
            self.trouble(error, studio);
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.flow = Some(Arc::clone(&cancel));
        if !start(move || {
            let mut known = flow::arrived(&downloads, &[]);
            let ended = loop {
                if cancel.load(Ordering::Relaxed) {
                    break Ok(());
                }
                std::thread::sleep(std::time::Duration::from_secs(2));
                let files = flow::arrived(&downloads, &known);
                if files.is_empty() {
                    continue;
                }
                known.extend(files.iter().cloned());
                let taken: Result<Vec<PathBuf>, std::io::Error> = std::fs::create_dir_all(&folder)
                    .and_then(|()| {
                        files
                            .iter()
                            .map(|file| {
                                let stem = file.file_stem().unwrap_or_default().to_string_lossy();
                                let extension =
                                    file.extension().unwrap_or_default().to_string_lossy();
                                let target = concat_host::dreamina::free_name(
                                    &folder,
                                    &concat_host::projects::folder_name(&stem),
                                    &extension,
                                );
                                std::fs::copy(file, &target).map(|_| target)
                            })
                            .collect()
                    });
                match taken {
                    Ok(files) => tell(MakeMsg::Arrived(project.clone(), files)),
                    Err(error) => break Err(SiteError::File(error.to_string())),
                }
            };
            tell(MakeMsg::FlowOver(ended));
        }) {
            self.flow = None;
        }
    }

    // ── voices ──

    fn read_voices(&self) {
        let Some(key) = lumean::key(&self.config) else {
            return;
        };
        start(move || tell(MakeMsg::VoicesRead(lumean::voices(&key))));
    }

    /// The words that may be spoken: the story's, and those of the voices'
    /// cards.
    pub(super) fn approved_words(&self) -> String {
        std::iter::once(self.steps.story.as_str())
            .chain(
                self.steps
                    .cards
                    .iter()
                    .filter(|card| card.step == Step::Voice as usize)
                    .map(|card| card.text.as_str()),
            )
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn speak_with(
        &mut self,
        key: String,
        voice: Voice,
        text: String,
        project: PathBuf,
        name: String,
        card: u64,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.speaking = Some(Arc::clone(&cancel));
        if !start(move || {
            let made = lumean::speak(&key, &voice, &text, &project.join("audio"), &name, &cancel);
            tell(MakeMsg::Spoken {
                project,
                card,
                made,
            });
        }) {
            self.speaking = None;
        }
    }

    fn spoken(
        &mut self,
        project: &Path,
        card: u64,
        made: Result<PathBuf, VoiceError>,
        studio: &mut Studio,
    ) {
        self.speaking = None;
        let ours = self.project.as_deref() == Some(project);
        match made {
            Ok(file) => {
                if ours && let Err(error) = into_bin(studio, &file) {
                    self.trouble(error, studio);
                    return;
                }
                self.read_voices();
                if ours {
                    self.has_file(card, vec![file], studio);
                }
            }
            Err(error) => {
                // One that failed stops those behind it: it is most often
                // the key or the characters left.
                if ours {
                    for held in &mut self.steps.cards {
                        held.approved = false;
                        if held.id == card {
                            held.why = voice_trouble(&error).unwrap_or_default();
                        }
                    }
                }
            }
        }
    }

    // ── clips ──

    fn add_scene(&mut self, studio: &mut Studio) {
        let Some((project, _)) = self.folder(studio) else {
            return;
        };
        let Some(scene) = studio.scene.scene().filter(|scene| scene.ready()).cloned() else {
            return;
        };
        self.open = true;
        self.view = Step::Video as usize;
        let Some(account) = self.account_used() else {
            self.trouble(t("make.chooseAccount"), studio);
            return;
        };
        let job = Job {
            replaces: scene.settings.replaces.clone(),
            ..scene_job(&scene, account, &project)
        };
        let Some(queue) = &self.queue else { return };
        match queue.add(job) {
            Ok(_) => studio.notify(&t("make.queued"), false),
            Err(error) => self.trouble(site_trouble(&error), studio),
        }
    }

    /// Prepares a scene for a part of the clip selected, all of it unless
    /// `part` says which of its seconds.
    fn redo_piece(&mut self, part: Option<(f64, f64)>, note: String, studio: &mut Studio) {
        let Some((project, _)) = self.folder(studio) else {
            return;
        };
        let Some((item, clip, _, from, to)) = piece(studio) else {
            self.trouble(t("make.selectPiece"), studio);
            return;
        };
        let Some(scene) = studio.scene.scene().cloned() else {
            self.trouble(t("make.openItsScene"), studio);
            return;
        };
        let (from, to) = match part {
            Some((begin, end)) if end > begin => ((from + begin).min(to), (from + end).min(to)),
            _ => (from, to),
        };
        start(move || {
            let made = scene::build_piece(
                &project.join("scenes"),
                &scene,
                &Piece {
                    clip: &clip,
                    from,
                    to,
                    note: &note,
                    item: &item,
                },
            );
            tell(MakeMsg::PieceBuilt(made.map(Box::new)));
        });
    }

    fn start_queue(&mut self) {
        if self.running.is_some() || self.looking || self.quoting.is_some() {
            return;
        }
        let Some(queue) = self.queue.clone() else {
            return;
        };
        self.needed = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.running = Some(Arc::clone(&cancel));
        if !start(move || {
            queue.run(&cancel, &|report| tell(MakeMsg::Queue(report)));
        }) {
            self.running = None;
        }
    }

    fn reported(&mut self, report: Report, studio: &mut Studio) {
        let title = t("make.title");
        let name = |id: u64| {
            self.queue
                .iter()
                .flat_map(|queue| queue.jobs())
                .find(|job| job.id == id)
                .map(|job| job.name)
                .unwrap_or_default()
        };
        match report {
            Report::Changed => {}
            Report::Done(id) => {
                let said = tf("make.jobDone", &[&name(id)]);
                studio.notify(&said, false);
                notice::show(&title, &said);
                self.settle(studio);
            }
            Report::Failed(id) => {
                let said = tf("make.jobFailed", &[&name(id)]);
                studio.notify(&said, true);
                notice::show(&title, &said);
                // What was to be made from it cannot be.
                self.pump(studio);
            }
            Report::Finished => {
                self.running = None;
                notice::show(&title, &t("make.allDone"));
                // Approved while the last of it was being finished.
                self.kick(studio);
            }
            Report::Stopped(error) => {
                self.running = None;
                let said = site_trouble(&error);
                self.needed = phone::needs_person(&error).then(|| error.clone());
                if error == SiteError::Cancelled {
                    studio.notify(&said, false);
                } else {
                    notice::show(&title, &said);
                    self.trouble(said, studio);
                }
            }
        }
    }

    fn settle(&mut self, studio: &mut Studio) {
        let (Some(queue), Some(project)) = (self.queue.clone(), self.project.clone()) else {
            return;
        };
        for job in queue.jobs() {
            if job.state != State::Done || job.placed || Path::new(&job.project) != project {
                continue;
            }
            // Noted first: placed twice is worse than placed by hand.
            if let Err(error) = queue.placed(job.id) {
                self.trouble(site_trouble(&error), studio);
                return;
            }
            if let Err(error) = place(studio, &job) {
                self.trouble(error, studio);
            }
        }
        self.collect(studio);
    }
}

/// Puts `text` on the clipboard, where there is a command for it: the
/// window's own way in needs an element that shows the text.
fn copy_text(text: &str) {
    use std::io::Write as _;
    if !cfg!(target_os = "macos") {
        return;
    }
    let copied = std::process::Command::new("pbcopy")
        .env("LC_ALL", "en_US.UTF-8")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(text.as_bytes())?;
            }
            child.wait()
        });
    if let Err(error) = copied {
        log::warn!("make: nothing was copied: {error}");
    }
}
