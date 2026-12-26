// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The Create card: a clip from its idea to the cut, step by step, with
//! Claude to talk to beside it.
//!
//! What is generated and how is the host's: `queue` runs the orders,
//! `dreamina`, `flow` and `lumean` are the sites, `steps` is how far the
//! project is. This is what is typed, what is under way, and what goes
//! into the project when it is there.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use concat_doc::commands::Command;
use concat_doc::model::{ItemId, MediaId};
use concat_doc::time::{Tick, TickDur};
use concat_host::browser::BrowserError;
use concat_host::dreamina::{IMAGE_MODELS, Made, Order, SiteError, VIDEO_MODELS, Wrong};
use concat_host::eyes::{self, EyesError, Reply, Topic};
use concat_host::lumean::{self, Voice, VoiceError, Voices};
use concat_host::queue::{Job, Queue, Report, State};
use concat_host::scene::{self, IMAGES, Kind, Piece, SOUNDS, Scene, SceneError};
use concat_host::steps::{Card, Said, Step, Steps};
use concat_host::{dirs::AppDirs, flow, notice};
use slint::{ModelRc, SharedString, VecModel};

use super::scene::{
    RATIOS, RESOLUTIONS, SceneMsg, eyes_trouble, file_name, language, scene_trouble,
};
use crate::host::on_ui;
use crate::i18n::{t, tf};
use crate::panes::Msg;
use crate::studio::Studio;
use crate::ui::{MakeAccountRow, MakeAct, MakeData, MakeField, MakeJobRow, MakePick, MakeSaidRow};

mod cards;

const SIZES: [&str; 4] = ["1K", "1.5K", "2K", "4K"];

/// The most of a skill's text one question carries, in characters.
const MOST_RULES: usize = 60_000;

/// How much of the chat one question carries.
const REMEMBERED: usize = 20;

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
    /// The scene of the scene card, onto the queue.
    AddScene,

    SkillChosen(PathBuf),
    ReferencesChosen(Vec<PathBuf>),
    OwnVoiceChosen(Vec<PathBuf>),
    Answered {
        run: u64,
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
    VoicesRead(Result<Voices, VoiceError>),
    Spoken {
        project: PathBuf,
        /// The card it is for.
        card: Option<u64>,
        made: Result<PathBuf, VoiceError>,
    },
    /// Files came from Flow.
    Arrived(PathBuf, Vec<PathBuf>),
    FlowOver(Result<(), SiteError>),
    PieceBuilt(Result<Box<Scene>, SceneError>),
    /// An account's credits were looked up.
    Looked(String, Result<Option<u32>, SiteError>),
    Queue(Report),
    /// Put what was made for this project into it.
    Settle,
}

/// The Create card's state.
#[derive(Default)]
pub struct MakePane {
    pub open: bool,
    tab: i32,
    queue: Option<Arc<Queue>>,
    config: PathBuf,
    /// The project's folder; none on the launch screen.
    project: Option<PathBuf>,
    steps: Steps,

    question: String,
    /// Which question is out.
    run: u64,
    thinking: Option<Arc<AtomicBool>>,
    signed_out: bool,
    /// Claude is writing cards, not answering.
    preparing: bool,
    /// What Claude answers is the story, and goes into its place.
    taking: bool,

    /// The card open for typing, and what is typed.
    editing: Option<u64>,
    card_text: String,
    card_seconds: u32,
    card_note: String,
    /// The orders approved on the cards since the program started.
    started: Vec<u64>,
    thumbs: RefCell<HashMap<PathBuf, slint::Image>>,
    /// None chosen until the person does.
    clip_model: Option<usize>,
    clip_ratio: usize,
    clip_size: usize,
    clip_paid: bool,
    clip_limit: u32,

    /// Dreamina, then Flow.
    site: i32,
    photo_kind: i32,
    /// None chosen until the person does.
    photo_model: Option<usize>,
    photo_ratio: usize,
    photo_size: usize,
    photo_count: u32,
    photo_paid: bool,
    photo_limit: u32,
    photo_prompt: String,
    references: Vec<PathBuf>,
    flow: Option<Arc<AtomicBool>>,
    /// The card whose picture is made there now.
    flow_card: Option<u64>,
    /// A prompt to put into the page that is open.
    flow_prompt: Arc<Mutex<Option<String>>>,

    key: String,
    has_key: bool,
    voices: Option<Voices>,
    voice: Option<usize>,
    voice_text: String,
    speaking: Option<Arc<AtomicBool>>,

    account: Option<usize>,
    account_name: String,
    looking: bool,
    running: Option<Arc<AtomicBool>>,
    note: String,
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
        },
        folder: project.join("generated"),
        project: project.to_string_lossy().into_owned(),
        ..Job::default()
    }
}

impl MakePane {
    /// The card with the queue and the accounts as they were left.
    pub fn open(dirs: &AppDirs) -> MakePane {
        MakePane {
            queue: Some(Arc::new(Queue::open(&dirs.data.join("generate")))),
            config: dirs.config.clone(),
            has_key: lumean::key(&dirs.config).is_some(),
            photo_count: 1,
            photo_size: 2,
            ..MakePane::default()
        }
    }

    /// Another project is open, or none.
    pub fn project_changed(&mut self, project: Option<PathBuf>) {
        if let Some(cancel) = self.thinking.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.run += 1;
        self.preparing = false;
        self.taking = false;
        self.editing = None;
        self.flow_card = None;
        self.thumbs.borrow_mut().clear();
        self.steps = Steps::default();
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
            // What was made while it was closed goes in once it is whole.
            tell(MakeMsg::Settle);
        }
        self.project = project;
    }

    fn save(&self, studio: &mut Studio) {
        if let Some(folder) = &self.project
            && let Err(error) = self.steps.save(folder)
        {
            studio.notify(&tf("scene.fileFailed", &[&error]), true);
        }
    }

    /// Applies one message. The studio is the rest of the window; while
    /// this runs the studio's copy of the pane is a blank it must not read.
    pub fn update(&mut self, msg: MakeMsg, studio: &mut Studio) {
        match msg {
            MakeMsg::Open => self.open = true,
            MakeMsg::Close => self.open = false,
            MakeMsg::Press(act, row) => self.press(act, row, studio),
            MakeMsg::Edited(field, text) => self.edited(field, text, studio),
            MakeMsg::Chose(pick, index) => {
                self.chose(pick, index);
                if pick == MakePick::CardVoice {
                    self.save(studio);
                }
            }
            MakeMsg::AddScene => self.add_scene(studio),

            MakeMsg::SkillChosen(path) => {
                self.steps.skill = Some(path);
                self.save(studio);
            }
            MakeMsg::ReferencesChosen(files) => self.references.extend(files),
            MakeMsg::OwnVoiceChosen(files) => {
                for file in files {
                    match studio.adopt_sound(&file_name(&file.with_extension("")), &file) {
                        Ok(_) => {
                            studio.notify(&tf("make.inProject", &[&file_name(&file)]), false);
                        }
                        Err(error) => studio.notify(&error, true),
                    }
                }
            }
            MakeMsg::Answered { run, answer } => {
                if run != self.run {
                    return;
                }
                self.thinking = None;
                let taking = std::mem::take(&mut self.taking);
                match answer {
                    Ok(answer) => {
                        self.signed_out = false;
                        if taking
                            && self.steps.open_to(Step::Story)
                            && !answer.draft.trim().is_empty()
                        {
                            self.steps.story = answer.draft.trim().to_owned();
                        }
                        self.steps.chat.push(Said {
                            mine: false,
                            text: answer.reply,
                            draft: answer.draft,
                        });
                        self.save(studio);
                    }
                    Err(error) => {
                        self.signed_out = error == EyesError::SignedOut;
                        // Asked again without typing it again.
                        if let Some(asked) = self.steps.chat.pop_if(|said| said.mine)
                            && !taking
                        {
                            self.question = asked.text;
                        }
                        self.save(studio);
                        if let Some(said) = eyes_trouble(&error) {
                            studio.notify(&said, true);
                        }
                    }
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
                }
            }
            MakeMsg::CardFile(id, path) => self.own_file(id, &path, studio),
            MakeMsg::VoicesRead(found) => match found {
                Ok(voices) => self.voices = Some(voices),
                Err(error) => {
                    self.has_key &= error != VoiceError::BadKey;
                    if let Some(said) = voice_trouble(&error) {
                        studio.notify(&said, true);
                    }
                }
            },
            MakeMsg::Spoken {
                project,
                card,
                made,
            } => {
                self.speaking = None;
                match made {
                    Ok(file) => {
                        if self.project.as_ref() == Some(&project)
                            && let Err(error) = into_bin(studio, &file)
                        {
                            studio.notify(&error, true);
                            return;
                        }
                        studio.notify(&tf("make.inProject", &[&file_name(&file)]), false);
                        self.read_voices();
                        if let Some(id) = card
                            && self.project.as_ref() == Some(&project)
                        {
                            self.has_file(id, vec![file], studio);
                        }
                    }
                    Err(error) => {
                        let said = voice_trouble(&error);
                        if let Some(said) = &said {
                            studio.notify(said, true);
                        }
                        // One that failed stops those behind it: it is most
                        // often the key or the characters left.
                        if card.is_some() && self.project.as_ref() == Some(&project) {
                            for held in &mut self.steps.cards {
                                held.approved = false;
                                if Some(held.id) == card {
                                    held.why = said.clone().unwrap_or_default();
                                }
                            }
                        }
                    }
                }
            }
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
                // Closed before its picture came: it is to be approved anew.
                if self.flow_card.take().is_some() {
                    for card in &mut self.steps.cards {
                        card.approved = false;
                    }
                }
                if let Err(error) = ended
                    && error != SiteError::Cancelled
                {
                    studio.notify(&site_trouble(&error), true);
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
                Err(error) => studio.notify(&scene_trouble(&error), true),
            },
            MakeMsg::Looked(account, found) => {
                self.looking = false;
                match found {
                    Ok(_) => {
                        studio.notify(&tf("make.signedInTo", &[&account]), false);
                        self.kick(studio);
                    }
                    Err(error) => studio.notify(&site_trouble(&error), true),
                }
            }
            MakeMsg::Queue(report) => self.reported(report, studio),
            MakeMsg::Settle => self.settle(studio),
        }
    }

    fn press(&mut self, act: MakeAct, row: i32, studio: &mut Studio) {
        let at = usize::try_from(row).unwrap_or(usize::MAX);
        match act {
            MakeAct::Tab => self.tab = row,
            MakeAct::Accept => {
                if let Some(step) = Step::ALL.get(at) {
                    self.steps.accept(*step);
                    self.editing = None;
                    self.save(studio);
                    self.follow(*step, studio);
                }
            }
            MakeAct::Redo => {
                if let Some(step) = Step::ALL.get(at) {
                    self.steps.redo(*step);
                    self.save(studio);
                }
            }

            MakeAct::WriteStory => self.write_story(studio),
            MakeAct::Prepare => self.prepare(None, studio),
            MakeAct::ApproveAll => self.approve_all(studio),
            MakeAct::CardApprove
            | MakeAct::CardEdit
            | MakeAct::CardSave
            | MakeAct::CardLeave
            | MakeAct::CardAsk
            | MakeAct::CardOwn
            | MakeAct::CardAnew
            | MakeAct::CardPicture => self.press_card(act, row, studio),

            MakeAct::Ask => self.ask(studio),
            MakeAct::Captions => {
                self.open = false;
                on_ui(|studio, _, _| {
                    studio.handle(Msg::Captions(crate::panes::captions::CaptionsMsg::Open));
                });
            }
            MakeAct::StopAsking => {
                if let Some(cancel) = &self.thinking {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            MakeAct::UseDraft => {
                if let Some(draft) = self.steps.chat.get(at).map(|said| said.draft.clone()) {
                    self.use_draft(draft, studio);
                }
            }
            MakeAct::ChooseSkill => crate::host::pick_files_then(
                t("make.chooseSkill"),
                Some((t("make.skill"), &["md", "txt"])),
                |studio, _, _, paths| {
                    if let Some(path) = paths.into_iter().next() {
                        studio.handle(Msg::Make(MakeMsg::SkillChosen(path)));
                    }
                },
            ),
            MakeAct::DropSkill => {
                self.steps.skill = None;
                self.save(studio);
            }
            MakeAct::SignInClaude => match eyes::sign_in() {
                Ok(()) => {
                    self.signed_out = false;
                    studio.notify(&t("scene.signInOpened"), false);
                }
                Err(error) => {
                    if let Some(said) = eyes_trouble(&error) {
                        studio.notify(&said, true);
                    }
                }
            },

            MakeAct::ChooseReferences => crate::host::pick_files_then(
                t("scene.choosePicture"),
                Some((t("scene.choosePicture"), IMAGES)),
                |studio, _, _, paths| {
                    studio.handle(Msg::Make(MakeMsg::ReferencesChosen(paths)));
                },
            ),
            MakeAct::DropReferences => self.references.clear(),
            MakeAct::QueuePhotos => self.add_photos(studio),
            MakeAct::OpenFlow => self.open_flow(self.photo_prompt.trim().to_owned(), studio),
            MakeAct::CloseFlow => {
                if let Some(cancel) = &self.flow {
                    cancel.store(true, Ordering::Relaxed);
                }
            }

            MakeAct::KeepKey => {
                match lumean::keep_key(&self.config, &std::mem::take(&mut self.key)) {
                    Ok(()) => {
                        self.has_key = lumean::key(&self.config).is_some();
                        self.read_voices();
                    }
                    Err(error) => studio.notify(&tf("scene.fileFailed", &[&error]), true),
                }
            }
            MakeAct::ChangeKey => self.has_key = false,
            MakeAct::ReadVoices => self.read_voices(),
            MakeAct::Speak => self.speak(studio),
            MakeAct::StopSpeaking => {
                if let Some(cancel) = &self.speaking {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            MakeAct::OwnVoice => crate::host::pick_files_then(
                t("scene.chooseSound"),
                Some((t("scene.chooseSound"), SOUNDS)),
                |studio, _, _, paths| {
                    studio.handle(Msg::Make(MakeMsg::OwnVoiceChosen(paths)));
                },
            ),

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
                    studio.notify(&site_trouble(&error), true);
                }
                self.pump(studio);
            }
            MakeAct::RedoPiece => self.redo_piece(studio),

            MakeAct::AddAccount => {
                let Some(queue) = &self.queue else { return };
                match queue.add_account(&self.account_name) {
                    Ok(()) => {
                        self.account_name.clear();
                        self.account = queue.accounts().len().checked_sub(1);
                    }
                    Err(error) => studio.notify(&site_trouble(&error), true),
                }
            }
            MakeAct::ShowAccount | MakeAct::LookAccount => {
                self.visit(at, act == MakeAct::LookAccount);
            }
        }
    }

    fn edited(&mut self, field: MakeField, text: String, studio: &mut Studio) {
        match field {
            MakeField::Story => {
                if self.steps.open_to(Step::Story) {
                    self.steps.story = text;
                    self.save(studio);
                }
            }
            MakeField::Question => self.question = text,
            MakeField::PhotoPrompt => self.photo_prompt = text,
            MakeField::PhotoLimit => {
                if let Some(credits) = number(&text) {
                    self.photo_limit = credits;
                }
            }
            MakeField::Key => self.key = text,
            MakeField::VoiceText => self.voice_text = text,
            MakeField::Note => self.note = text,
            MakeField::CardText => self.card_text = text,
            MakeField::CardNote => self.card_note = text,
            MakeField::CardSeconds => {
                if let Some(seconds) = number(&text) {
                    self.card_seconds = seconds;
                }
            }
            MakeField::ClipLimit => {
                if let Some(credits) = number(&text) {
                    self.clip_limit = credits;
                }
            }
            MakeField::AccountName => self.account_name = text,
        }
    }

    fn chose(&mut self, pick: MakePick, index: i32) {
        let Ok(at) = usize::try_from(index) else {
            return;
        };
        match pick {
            MakePick::Site => self.site = index,
            MakePick::PhotoKind => self.photo_kind = index,
            MakePick::PhotoModel => self.photo_model = Some(at),
            MakePick::PhotoRatio => self.photo_ratio = at,
            MakePick::PhotoSize => self.photo_size = at,
            MakePick::PhotoCount => self.photo_count = index as u32 + 1,
            MakePick::PhotoPaid => self.photo_paid = index == 1,
            MakePick::Voice => self.voice = Some(at),
            MakePick::Account => self.account = Some(at),
            MakePick::ClipModel => self.clip_model = Some(at),
            MakePick::ClipRatio => self.clip_ratio = at,
            MakePick::ClipSize => self.clip_size = at,
            MakePick::ClipPaid => self.clip_paid = index == 1,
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
                }
            }
        }
    }

    // ── the chat ──

    /// The project as Claude is told it.
    fn about(&self, studio: &Studio) -> String {
        let step = match self.steps.current() {
            Step::Story => "story",
            Step::Photo => "pictures",
            Step::Voice => "voices",
            Step::Video => "clips",
            Step::Montage => "cut",
        };
        let project = self
            .project
            .as_deref()
            .map(file_name)
            .unwrap_or_else(|| "none is open".to_owned());
        let mut about = format!("Project: {project}\nStep now: {step}\n");
        if !self.steps.story.trim().is_empty() {
            let accepted = if self.steps.accepted(Step::Story) {
                "accepted"
            } else {
                "not accepted yet"
            };
            about.push_str(&format!("Story ({accepted}):\n{}\n", self.steps.story));
        }
        if !self.photo_prompt.trim().is_empty() {
            about.push_str(&format!("Picture's prompt now:\n{}\n", self.photo_prompt));
        }
        if !self.voice_text.trim().is_empty() {
            about.push_str(&format!("Lines to speak now:\n{}\n", self.voice_text));
        }
        about.push_str(&self.about_cards());
        if let Some(scene) = studio.scene.scene() {
            about.push_str(&format!(
                "Clip's scene \"{}\", {} s, prompt:\n{}\n",
                scene.name(),
                scene.settings.duration,
                scene.prompt
            ));
        }
        let doc = studio.committed();
        for (id, item) in crate::doc_view::items(doc) {
            let selected = if studio.selection.contains(&id.to_string()) {
                " (SELECTED)"
            } else {
                ""
            };
            about.push_str(&format!(
                "On the timeline: \"{}\" from {:.1} s to {:.1} s{selected}\n",
                item.name,
                crate::doc_view::start_s(item),
                crate::doc_view::end_s(item)
            ));
            // A long cut is not worth more words than the question.
            if about.len() > 80_000 {
                break;
            }
        }
        about
    }

    /// What Claude is told with every question; none, with a word why,
    /// when the skill's file cannot be read.
    fn topic(&self, studio: &mut Studio) -> Option<Topic> {
        let rules = match &self.steps.skill {
            None => String::new(),
            Some(path) => match std::fs::read_to_string(path) {
                Ok(text) => text.chars().take(MOST_RULES).collect(),
                Err(error) => {
                    let why = format!("{}: {error}", path.display());
                    studio.notify(&tf("scene.fileFailed", &[&why]), true);
                    return None;
                }
            },
        };
        let skip = self.steps.chat.len().saturating_sub(REMEMBERED);
        Some(Topic {
            about: self.about(studio),
            rules,
            before: self.steps.chat[skip..]
                .iter()
                .map(|said| {
                    let text = if said.draft.is_empty() {
                        said.text.clone()
                    } else {
                        format!("{}\n[draft]\n{}", said.text, said.draft)
                    };
                    (said.mine, text)
                })
                .collect(),
            clip: piece(studio).map(|(_, file, _, from, to)| {
                let part = (to - from) / 4.0;
                (file, (0..4).map(|at| from + part * f64::from(at)).collect())
            }),
        })
    }

    /// After `step` was accepted: Claude prepares the next, unless it is
    /// prepared already.
    fn follow(&mut self, step: Step, studio: &mut Studio) {
        self.tab = 0;
        let next = step as usize + 1;
        if self.steps.current() as usize == next
            && !self.steps.cards.iter().any(|card| card.step == next)
        {
            self.prepare(None, studio);
        }
    }

    fn ask(&mut self, studio: &mut Studio) {
        if self.thinking.is_some() || self.question.trim().is_empty() {
            return;
        }
        let Some(topic) = self.topic(studio) else {
            return;
        };
        let question = std::mem::take(&mut self.question);
        self.steps.chat.push(Said {
            mine: true,
            text: question.clone(),
            draft: String::new(),
        });
        self.save(studio);
        self.run += 1;
        let (run, language) = (self.run, language());
        let cancel = Arc::new(AtomicBool::new(false));
        self.thinking = Some(Arc::clone(&cancel));
        if !start(move || {
            let answer = eyes::chat(&question, &topic, &language, &cancel);
            tell(MakeMsg::Answered { run, answer });
        }) {
            self.thinking = None;
        }
    }

    /// Puts a text Claude wrote where the step waits for one.
    fn use_draft(&mut self, draft: String, studio: &mut Studio) {
        match self.steps.current() {
            Step::Story => {
                self.steps.story = draft;
                self.save(studio);
                self.tab = 0;
            }
            Step::Photo => {
                self.photo_prompt = draft;
                self.tab = 2;
            }
            Step::Voice => {
                self.voice_text = draft;
                self.tab = 3;
            }
            Step::Video | Step::Montage => {
                studio.handle(Msg::Scene(SceneMsg::PromptEdited(draft)));
                studio.handle(Msg::Scene(SceneMsg::TabChanged(1)));
                studio.handle(Msg::Scene(SceneMsg::Open));
            }
        }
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

    fn account(&self, studio: &mut Studio) -> Option<String> {
        let account = self
            .queue
            .as_ref()
            .and_then(|queue| queue.accounts().get(self.account?).cloned());
        if account.is_none() {
            studio.notify(&t("make.chooseAccount"), true);
        }
        Some(account?.name)
    }

    fn add(&mut self, job: Job, studio: &mut Studio) {
        let Some(queue) = &self.queue else { return };
        match queue.add(job) {
            Ok(_) => {
                studio.notify(&t("make.queued"), false);
                self.tab = 4;
                self.open = true;
            }
            Err(error) => studio.notify(&site_trouble(&error), true),
        }
    }

    fn add_photos(&mut self, studio: &mut Studio) {
        let name = match self.photo_kind {
            0 => "character",
            1 => "storyboard",
            2 => "master",
            _ => "picture",
        };
        match self.photo_job(name, &self.photo_prompt, self.references.clone()) {
            Ok(job) => self.add(job, studio),
            Err(said) => studio.notify(&said, true),
        }
    }

    /// Opens Flow with `prompt` in its field; in the window that is open
    /// already, when one is.
    fn open_flow(&mut self, prompt: String, studio: &mut Studio) {
        let waiting = Arc::clone(&self.flow_prompt);
        let put = |prompt| {
            *self
                .flow_prompt
                .lock()
                .unwrap_or_else(|held| held.into_inner()) = prompt;
        };
        put(Some(prompt).filter(|prompt| !prompt.is_empty()));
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

    // ── voices ──

    fn read_voices(&self) {
        let Some(key) = lumean::key(&self.config) else {
            return;
        };
        start(move || tell(MakeMsg::VoicesRead(lumean::voices(&key))));
    }

    fn speak(&mut self, studio: &mut Studio) {
        if self.speaking.is_some() {
            return;
        }
        let Some((project, _)) = self.folder(studio) else {
            return;
        };
        let voice = self
            .voices
            .as_ref()
            .and_then(|voices| voices.voices.get(self.voice?).cloned());
        let Some((voice, key)) = voice.zip(lumean::key(&self.config)) else {
            studio.notify(&t("make.chooseVoice"), true);
            return;
        };
        if let Some(line) = lumean::unapproved(&self.voice_text, &self.approved_words()) {
            studio.notify(&tf("make.notInStory", &[&line]), true);
            return;
        }
        let (text, name) = (
            self.voice_text.clone(),
            concat_host::projects::folder_name(&voice.name),
        );
        self.speak_with(key, voice, text, project, name, None);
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
        card: Option<u64>,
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

    // ── clips ──

    fn add_scene(&mut self, studio: &mut Studio) {
        let Some((project, _)) = self.folder(studio) else {
            return;
        };
        let Some(scene) = studio.scene.scene().filter(|scene| scene.ready()).cloned() else {
            return;
        };
        let replaces = scene.settings.replaces.clone();
        // A piece made anew is asked for by itself; the rest waits for its
        // step.
        if replaces.is_none() && !self.steps.open_to(Step::Video) {
            studio.notify(&t("make.videoNotOpen"), true);
            self.open = true;
            self.tab = 0;
            return;
        }
        let Some(account) = self.account(studio) else {
            self.open = true;
            self.tab = 5;
            return;
        };
        self.add(
            Job {
                replaces,
                ..scene_job(&scene, account, &project)
            },
            studio,
        );
    }

    fn redo_piece(&mut self, studio: &mut Studio) {
        let Some((project, _)) = self.folder(studio) else {
            return;
        };
        let Some((item, clip, _, from, to)) = piece(studio) else {
            studio.notify(&t("make.selectPiece"), true);
            return;
        };
        let Some(scene) = studio.scene.scene().cloned() else {
            studio.notify(&t("make.openItsScene"), true);
            return;
        };
        let note = self.note.clone();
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
        if self.running.is_some() || self.looking {
            return;
        }
        let Some(queue) = self.queue.clone() else {
            return;
        };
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
                studio.notify(&said, error != SiteError::Cancelled);
                if error != SiteError::Cancelled {
                    notice::show(&title, &said);
                }
            }
        }
    }

    fn settle(&mut self, studio: &mut Studio) {
        let (Some(queue), Some(project)) = (&self.queue, &self.project) else {
            return;
        };
        for job in queue.jobs() {
            if job.state != State::Done || job.placed || Path::new(&job.project) != project {
                continue;
            }
            // Noted first: placed twice is worse than placed by hand.
            if let Err(error) = queue.placed(job.id) {
                studio.notify(&site_trouble(&error), true);
                return;
            }
            if let Err(error) = place(studio, &job) {
                studio.notify(&error, true);
            }
        }
        self.collect(studio);
    }

    /// Opens the browser of the account in `row`: for the person to sign
    /// in, or to see its credits.
    fn visit(&mut self, row: usize, look: bool) {
        if self.looking || self.running.is_some() {
            return;
        }
        let Some(queue) = self.queue.clone() else {
            return;
        };
        let Some(account) = queue.accounts().get(row).map(|held| held.name.clone()) else {
            return;
        };
        self.looking = look;
        start(move || {
            if look {
                let found = queue.look(&account, &AtomicBool::new(false));
                tell(MakeMsg::Looked(account, found));
            } else if let Err(error) =
                queue.with_browser(&account, |browser| browser.show().map_err(SiteError::from))
            {
                on_ui(move |studio, _, _| studio.notify(&site_trouble(&error), true));
            }
        });
    }

    /// The card as Slint shows it; `studio` for the clip selected.
    pub fn data(&self, studio: &Studio) -> MakeData {
        if !self.open {
            return MakeData::default();
        }
        fn rows<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
            ModelRc::new(VecModel::from(rows))
        }
        fn names(list: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
            rows(list.into_iter().map(SharedString::from).collect())
        }
        let offered = |list: &[&str]| names(list.iter().map(|name| (*name).to_owned()));
        let at = |index: Option<usize>| index.map_or(-1, |index| index as i32);
        let credits = |credits: u32| match credits {
            0 => SharedString::default(),
            credits => credits.to_string().into(),
        };
        let accounts = self
            .queue
            .as_ref()
            .map(|queue| queue.accounts())
            .unwrap_or_default();
        let jobs = self
            .queue
            .as_ref()
            .map(|queue| queue.jobs())
            .unwrap_or_default();
        let selected = piece(studio);
        let (cards, pictures) = self.card_rows();
        MakeData {
            open: true,
            tab: self.tab,
            project: self.project.is_some(),
            step: self.steps.current() as i32,
            accepted: Step::ALL
                .iter()
                .filter(|step| self.steps.accepted(**step))
                .count() as i32,
            story: self.steps.story.as_str().into(),

            chat: rows(
                self.steps
                    .chat
                    .iter()
                    .map(|said| MakeSaidRow {
                        mine: said.mine,
                        text: said.text.as_str().into(),
                        draft: said.draft.as_str().into(),
                    })
                    .collect(),
            ),
            question: self.question.as_str().into(),
            thinking: self.thinking.is_some(),
            preparing: self.preparing,
            writing: self.taking,
            signed_out: self.signed_out,
            skill: self
                .steps
                .skill
                .as_deref()
                .map(|path| {
                    // Every skill's file is called the same; its folder
                    // says which it is.
                    path.parent()
                        .filter(|_| file_name(path) == "SKILL.md")
                        .map_or_else(|| file_name(path), file_name)
                })
                .unwrap_or_default()
                .into(),

            site: self.site,
            photo_kind: self.photo_kind,
            photo_models: offered(IMAGE_MODELS),
            photo_model: at(self.photo_model),
            photo_ratios: offered(&RATIOS),
            photo_ratio: self.photo_ratio as i32,
            photo_sizes: offered(&SIZES),
            photo_size: self.photo_size as i32,
            photo_count: self.photo_count as i32 - 1,
            photo_paid: self.photo_paid,
            photo_limit: credits(self.photo_limit),
            photo_prompt: self.photo_prompt.as_str().into(),
            references: self
                .references
                .iter()
                .map(|file| file_name(file))
                .collect::<Vec<_>>()
                .join(", ")
                .into(),
            flow_models: flow::MODELS.join(", ").into(),
            flow_open: self.flow.is_some(),

            has_key: self.has_key,
            key: self.key.as_str().into(),
            voices: names(
                self.voices
                    .iter()
                    .flat_map(|voices| &voices.voices)
                    .map(|voice| voice.name.clone()),
            ),
            voice: at(self.voice),
            voices_left: self
                .voices
                .as_ref()
                .map(|voices| voices.left.to_string().into())
                .unwrap_or_default(),
            voice_text: self.voice_text.as_str().into(),
            speaking: self.speaking.is_some(),

            account_names: names(accounts.iter().map(|account| account.name.clone())),
            accounts: rows(
                accounts
                    .iter()
                    .map(|account| MakeAccountRow {
                        name: account.name.as_str().into(),
                        credits: account
                            .credits
                            .map(|credits| credits.to_string().into())
                            .unwrap_or_default(),
                    })
                    .collect(),
            ),
            account: at(self.account),
            account_name: self.account_name.as_str().into(),
            looking: self.looking,
            running: self.running.is_some(),
            waiting: jobs
                .iter()
                .filter(|job| matches!(job.state, State::Waiting | State::Sent))
                .count() as i32,
            most: self
                .queue
                .as_ref()
                .map_or(0, |queue| queue.most())
                .to_string()
                .into(),
            jobs: rows(
                jobs.iter()
                    .map(|job| MakeJobRow {
                        name: job.name.as_str().into(),
                        detail: format!(
                            "{} · {} · {}{}",
                            job.account,
                            job.order.model,
                            job.order.resolution,
                            match job.order.made {
                                Made::Video => format!(" · {} s", job.order.duration),
                                Made::Image => format!(" · ×{}", job.order.count),
                            }
                        )
                        .into(),
                        state: match job.state {
                            State::Waiting => 0,
                            State::Sent => 1,
                            State::Done => 2,
                            State::Failed(_) => 3,
                        },
                        paid: job.order.limit > 0,
                        limit: job.order.limit.to_string().into(),
                        why: match &job.state {
                            State::Failed(error) => site_trouble(error).into(),
                            _ => SharedString::default(),
                        },
                    })
                    .collect(),
            ),
            cards: rows(cards),
            pictures: rows(pictures),
            card_text: self.card_text.as_str().into(),
            card_seconds: credits(self.card_seconds),
            card_note: self.card_note.as_str().into(),

            clip_models: offered(VIDEO_MODELS),
            clip_model: at(self.clip_model),
            clip_ratio: self.clip_ratio as i32,
            clip_sizes: offered(&RESOLUTIONS),
            clip_size: self.clip_size as i32,
            clip_paid: self.clip_paid,
            clip_limit: credits(self.clip_limit),
            note: self.note.as_str().into(),
            piece: selected
                .map(|(_, _, name, from, to)| format!("{name}: {from:.1}–{to:.1} s").into())
                .unwrap_or_default(),
        }
    }
}
