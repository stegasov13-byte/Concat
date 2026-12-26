// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! What Claude prepares for a step, card by card, and what becomes of a
//! card once the person approves it.
//!
//! Accepting a step has Claude write the cards of the next. Approving a
//! card is all there is to do: a picture and a clip go onto the queue and
//! the queue runs, a voice is spoken. A card that is made from others waits
//! until they are there.

use super::*;
use concat_host::dreamina::free_name;
use concat_host::projects::folder_name;
use concat_host::scene::{Reference, Settings};

use crate::ui::{MakeCardRow, MakePictureRow};

/// The widest a picture of a card is shown, in pixels.
const SHOWN: u32 = 240;

/// How far a card has got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Progress {
    /// To be approved.
    Proposed,
    /// Approved, on the queue or being spoken.
    Working,
    /// Its file is there.
    Done,
    /// It came to nothing: why.
    Failed(String),
}

/// Why a card cannot be started yet.
enum Held {
    /// What it is made from is still being made.
    Wait,
    /// It never will be without the person: what to tell them.
    Say(String),
}

pub(super) fn progress(card: &Card, jobs: &[Job]) -> Progress {
    if !card.files.is_empty() {
        return Progress::Done;
    }
    // An order taken off the queue is a card nobody approved.
    if let Some(job) = card.job.and_then(|id| jobs.iter().find(|job| job.id == id)) {
        return match &job.state {
            State::Failed(error) => Progress::Failed(site_trouble(error)),
            _ => Progress::Working,
        };
    }
    if card.approved {
        Progress::Working
    } else if card.why.is_empty() {
        Progress::Proposed
    } else {
        Progress::Failed(card.why.clone())
    }
}

/// Whether the queue may start by itself: something approved on the cards
/// waits, and nothing else does. What the person put on the list without
/// starting it is not sent along with it.
fn may_start(jobs: &[Job], started: &[u64]) -> bool {
    let mut waiting = jobs
        .iter()
        .filter(|job| job.state == State::Waiting)
        .peekable();
    waiting.peek().is_some() && waiting.all(|job| started.contains(&job.id))
}

impl MakePane {
    fn jobs(&self) -> Vec<Job> {
        self.queue
            .as_ref()
            .map(|queue| queue.jobs())
            .unwrap_or_default()
    }

    /// The card in `row`, when its step is the one being worked on.
    fn open_card(&self, row: usize) -> Option<&Card> {
        self.steps
            .cards
            .get(row)
            .filter(|card| card.step == self.steps.current() as usize)
            .filter(|_| self.steps.open_to(self.steps.current()))
    }

    // ── Claude writes ──

    /// The files there are for the cards of the steps before `step`.
    fn made(&self, step: Step) -> Vec<(String, PathBuf)> {
        self.steps
            .cards
            .iter()
            .filter(|card| card.step < step as usize)
            .filter_map(|card| Some((card.name.clone(), card.file()?.clone())))
            .filter(|(_, file)| file.exists())
            .collect()
    }

    /// Has Claude write the story from the idea in its field.
    pub(super) fn write_story(&mut self, studio: &mut Studio) {
        if self.thinking.is_some()
            || !self.steps.open_to(Step::Story)
            || self.steps.story.trim().is_empty()
        {
            return;
        }
        // The idea goes along in words, so it stays in the chat.
        let was = std::mem::replace(
            &mut self.question,
            tf("make.askStory", &[&self.steps.story.trim()]),
        );
        self.ask(studio);
        self.question = was;
        self.taking = self.thinking.is_some();
    }

    /// Has Claude write the cards of the step being worked on; or only
    /// `card` anew, with the person's note.
    pub(super) fn prepare(&mut self, only: Option<(u64, String)>, studio: &mut Studio) {
        let step = self.steps.current();
        if self.thinking.is_some()
            || self.project.is_none()
            || !self.steps.open_to(step)
            || matches!(step, Step::Story | Step::Montage)
        {
            return;
        }
        let Some(mut topic) = self.topic(studio) else {
            return;
        };
        topic.clip = None;
        let named = only.as_ref().and_then(|(id, note)| {
            let card = self.steps.cards.iter().find(|card| card.id == *id)?;
            Some((card.name.clone(), note.clone()))
        });
        let id = only.map(|(id, _)| id);
        let made = self.made(step);
        self.run += 1;
        let (run, language) = (self.run, language());
        let cancel = Arc::new(AtomicBool::new(false));
        self.thinking = Some(Arc::clone(&cancel));
        self.preparing = true;
        if !start(move || {
            let only = named
                .as_ref()
                .map(|(name, note)| (name.as_str(), note.as_str()));
            let found = eyes::plan(step, &topic, only, &made, &language, &cancel);
            tell(MakeMsg::Prepared {
                run,
                step,
                only: id,
                found,
            });
        }) {
            self.thinking = None;
            self.preparing = false;
        }
    }

    pub(super) fn prepared(
        &mut self,
        step: Step,
        only: Option<u64>,
        found: Result<Vec<Card>, EyesError>,
        studio: &mut Studio,
    ) {
        self.thinking = None;
        self.preparing = false;
        let cards = match found {
            Ok(cards) => cards,
            Err(error) => {
                self.signed_out = error == EyesError::SignedOut;
                if let Some(said) = eyes_trouble(&error) {
                    studio.notify(&said, true);
                }
                return;
            }
        };
        self.signed_out = false;
        // Accepted while Claude wrote: what is accepted stays as it is.
        if !self.steps.open_to(step) {
            return;
        }
        match only {
            None => {
                self.steps.prepare(step, cards);
                self.editing = None;
                if step == Step::Voice && self.has_key && self.voices.is_none() {
                    self.read_voices();
                }
            }
            Some(id) => {
                if let (Some(card), Some(new)) = (self.steps.card(id), cards.into_iter().next()) {
                    card.text = new.text;
                    card.uses = new.uses;
                    card.seconds = new.seconds;
                    if self.editing == Some(id) {
                        self.editing = None;
                    }
                }
            }
        }
        self.save(studio);
        notice::show(&t("make.title"), &t("make.toApprove"));
    }

    // ── the person decides ──

    pub(super) fn press_card(&mut self, act: MakeAct, row: i32, studio: &mut Studio) {
        let row = usize::try_from(row).unwrap_or(usize::MAX);
        // A picture's press carries which of the card's it is.
        if act == MakeAct::CardPicture {
            if let Some(id) = self.open_card(row / 100).map(|card| card.id)
                && let Some(card) = self.steps.card(id)
            {
                card.chosen = row % 100;
                self.save(studio);
            }
            return;
        }
        let Some(card) = self.open_card(row).cloned() else {
            return;
        };
        match act {
            MakeAct::CardApprove => {
                self.approve(card.id);
                self.save(studio);
                self.pump(studio);
            }
            MakeAct::CardEdit => {
                self.editing = Some(card.id);
                self.card_text = card.text;
                self.card_seconds = card.seconds;
                self.card_note.clear();
            }
            MakeAct::CardLeave => self.editing = None,
            MakeAct::CardSave => {
                self.keep_edit(studio);
            }
            MakeAct::CardAsk => {
                // What was typed is what Claude changes.
                let note = self.card_note.clone();
                let id = card.id;
                if self.thinking.is_none() && self.keep_edit(studio) {
                    self.prepare(Some((id, note)), studio);
                }
            }
            MakeAct::CardAnew => {
                // The files stay in the project.
                if let Some(card) = self.steps.card(card.id) {
                    card.files.clear();
                    card.chosen = 0;
                    card.job = None;
                    card.why.clear();
                }
                self.save(studio);
            }
            MakeAct::CardOwn => {
                let id = card.id;
                let (title, extensions): (String, &'static [&'static str]) =
                    match Step::ALL.get(card.step) {
                        Some(Step::Photo) => (t("scene.choosePicture"), IMAGES),
                        Some(Step::Voice) => (t("scene.chooseSound"), SOUNDS),
                        _ => (t("make.chooseClip"), &["mp4", "mov", "webm", "mkv"]),
                    };
                crate::host::pick_files_then(
                    title.clone(),
                    Some((title, extensions)),
                    move |studio, _, _, paths| {
                        if let Some(path) = paths.into_iter().next() {
                            studio.handle(Msg::Make(MakeMsg::CardFile(id, path)));
                        }
                    },
                );
            }
            _ => {}
        }
    }

    /// Writes down what was typed over a card; false when nothing is open.
    fn keep_edit(&mut self, studio: &mut Studio) -> bool {
        let (text, seconds) = (self.card_text.trim().to_owned(), self.card_seconds);
        let Some(card) = self.editing.and_then(|id| self.steps.card(id)) else {
            return false;
        };
        if text.is_empty() {
            return false;
        }
        card.text = text;
        card.seconds = seconds;
        self.editing = None;
        self.save(studio);
        true
    }

    fn approve(&mut self, id: u64) {
        let jobs = self.jobs();
        let Some(card) = self.steps.card(id) else {
            return;
        };
        let was = match progress(card, &jobs) {
            Progress::Proposed | Progress::Failed(_) => card.job.take(),
            Progress::Working | Progress::Done => return,
        };
        card.approved = true;
        card.why.clear();
        // The order that came to nothing makes room for the new one.
        if let (Some(queue), Some(was)) = (&self.queue, was)
            && let Err(error) = queue.remove(was)
        {
            log::warn!("make: a failed order stays on the list: {error:?}");
        }
    }

    pub(super) fn approve_all(&mut self, studio: &mut Studio) {
        let step = self.steps.current();
        if !self.steps.open_to(step) {
            return;
        }
        let jobs = self.jobs();
        let ids: Vec<u64> = self
            .steps
            .cards
            .iter()
            .filter(|card| {
                card.step == step as usize && progress(card, &jobs) == Progress::Proposed
            })
            .map(|card| card.id)
            .collect();
        for id in ids {
            self.approve(id);
        }
        self.save(studio);
        self.pump(studio);
    }

    /// A file of the person's own for a card: a copy of it.
    pub(super) fn own_file(&mut self, id: u64, path: &Path, studio: &mut Studio) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let Some(card) = self.steps.card(id) else {
            return;
        };
        let step = card.step;
        let folder = project.join(if step == Step::Voice as usize {
            "audio"
        } else {
            "generated"
        });
        let extension = path
            .extension()
            .map(|extension| extension.to_string_lossy().into_owned())
            .unwrap_or_default();
        let target = free_name(&folder, &folder_name(&card.name), &extension);
        let copied = std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::copy(path, &target))
            .map_err(|error| tf("scene.fileFailed", &[&error]))
            .and_then(|_| {
                if step == Step::Video as usize {
                    place(
                        studio,
                        &Job {
                            files: vec![target.clone()],
                            ..Job::default()
                        },
                    )
                } else {
                    into_bin(studio, &target).map(|_| ())
                }
            });
        if let Err(error) = copied {
            studio.notify(&error, true);
            return;
        }
        self.has_file(id, vec![target], studio);
    }

    /// What was made for card `id` is there.
    pub(super) fn has_file(&mut self, id: u64, files: Vec<PathBuf>, studio: &mut Studio) {
        if let Some(card) = self.steps.card(id) {
            card.files = files;
            card.chosen = 0;
            card.approved = false;
            card.why.clear();
        }
        self.save(studio);
        self.pump(studio);
    }

    /// Takes over what the queue has made for the cards.
    pub(super) fn collect(&mut self, studio: &mut Studio) {
        let ready: Vec<(u64, Vec<PathBuf>)> = self
            .jobs()
            .into_iter()
            .filter(|job| job.state == State::Done && !job.files.is_empty())
            .filter_map(|job| {
                let card = self
                    .steps
                    .cards
                    .iter()
                    .find(|card| card.job == Some(job.id) && card.files.is_empty())?;
                Some((card.id, job.files))
            })
            .collect();
        for (id, files) in ready {
            self.has_file(id, files, studio);
        }
    }

    // ── what is approved is made ──

    /// Starts every approved card that can be. One question at a time: the
    /// first that lacks a choice says so, and nothing after it starts.
    pub(super) fn pump(&mut self, studio: &mut Studio) {
        let step = self.steps.current();
        let waiting: Vec<Card> = self
            .steps
            .cards
            .iter()
            .filter(|card| card.approved && card.job.is_none() && card.files.is_empty())
            .cloned()
            .collect();
        for card in waiting {
            // Its step was accepted or left meanwhile.
            let begun = if card.step != step as usize || !self.steps.open_to(step) {
                Err(Held::Say(String::new()))
            } else {
                match step {
                    Step::Photo if self.site == 1 => self.begin_flow(&card, studio),
                    Step::Photo => self.begin_photo(&card),
                    Step::Voice => self.begin_voice(&card),
                    Step::Video => self.begin_clip(&card),
                    Step::Story | Step::Montage => Err(Held::Say(String::new())),
                }
            };
            match begun {
                Ok(()) | Err(Held::Wait) => {}
                Err(Held::Say(said)) => {
                    // Those that wait for others keep their approval only
                    // while something is on its way.
                    for card in &mut self.steps.cards {
                        card.approved &= card.job.is_some();
                    }
                    if !said.is_empty() {
                        studio.notify(&said, true);
                    }
                    break;
                }
            }
        }
        self.save(studio);
        self.kick(studio);
    }

    /// Runs the queue for what was approved on the cards.
    pub(super) fn kick(&mut self, studio: &mut Studio) {
        if self.running.is_some() || self.looking {
            return;
        }
        let jobs = self.jobs();
        if may_start(&jobs, &self.started) {
            self.start_queue();
        } else if jobs
            .iter()
            .any(|job| job.state == State::Waiting && self.started.contains(&job.id))
        {
            studio.notify(&t("make.queued"), false);
        }
    }

    /// The files `card` refers to, in its text's numbering.
    fn files_of(&self, card: &Card) -> Result<Vec<(Reference, PathBuf)>, Held> {
        let jobs = self.jobs();
        let mut files = Vec::new();
        for wanted in &card.uses {
            let Some(reference) = scene::references(&wanted.reference).into_iter().next() else {
                continue;
            };
            let from = self
                .steps
                .cards
                .iter()
                .find(|held| held.name == wanted.name);
            let Some(from) = from.filter(|from| from.id != card.id) else {
                return Err(Held::Say(tf(
                    "make.noFileFor",
                    &[&card.name, &wanted.reference],
                )));
            };
            match (progress(from, &jobs), from.file()) {
                (Progress::Done, Some(file)) if reference.kind.takes(file) => {
                    files.push((reference, file.clone()));
                }
                (Progress::Working, _) => return Err(Held::Wait),
                (Progress::Done, _) => {
                    return Err(Held::Say(tf(
                        "make.noFileFor",
                        &[&card.name, &wanted.reference],
                    )));
                }
                _ => {
                    return Err(Held::Say(tf(
                        "make.firstApprove",
                        &[&card.name, &from.name],
                    )));
                }
            }
        }
        files.sort_by_key(|(reference, _)| *reference);
        files.dedup_by_key(|(reference, _)| *reference);
        // The text may refer to what Claude forgot to list.
        for reference in scene::references(&card.text) {
            if !files.iter().any(|(held, _)| *held == reference) {
                return Err(Held::Say(tf("make.noFileFor", &[&card.name, &reference])));
            }
        }
        Ok(files)
    }

    fn account_name(&self) -> Result<String, Held> {
        self.queue
            .as_ref()
            .and_then(|queue| Some(queue.accounts().get(self.account?)?.name.clone()))
            .ok_or_else(|| Held::Say(t("make.chooseAccount")))
    }

    /// Puts the order of `card` onto the queue.
    fn order(&mut self, card: &Card, job: Job) -> Result<(), Held> {
        let Some(queue) = &self.queue else {
            return Err(Held::Say(String::new()));
        };
        let id = queue
            .add(job)
            .map_err(|error| Held::Say(site_trouble(&error)))?;
        self.started.push(id);
        if let Some(card) = self.steps.card(card.id) {
            card.job = Some(id);
            card.approved = false;
        }
        Ok(())
    }

    fn begin_photo(&mut self, card: &Card) -> Result<(), Held> {
        let files = self.files_of(card)?;
        let images = files.into_iter().map(|(_, file)| file).collect();
        let job = self.photo_job(&card.name, &card.text, images)?;
        self.order(card, job)
    }

    /// An order for pictures with what is chosen for them.
    pub(super) fn photo_job(
        &self,
        name: &str,
        prompt: &str,
        images: Vec<PathBuf>,
    ) -> Result<Job, String> {
        let project = self
            .project
            .clone()
            .ok_or_else(|| t("sounds.openProjectFirst"))?;
        let model = self
            .photo_model
            .and_then(|at| IMAGE_MODELS.get(at))
            .ok_or_else(|| t("scene.chooseModel"))?;
        if self.photo_paid && self.photo_limit == 0 {
            return Err(t("make.setLimit"));
        }
        let account = self.account_name().map_err(|_| t("make.chooseAccount"))?;
        Ok(Job {
            name: folder_name(name),
            account,
            order: Order {
                made: Made::Image,
                model: (*model).to_owned(),
                prompt: prompt.trim().to_owned(),
                ratio: RATIOS
                    .get(self.photo_ratio)
                    .unwrap_or(&RATIOS[0])
                    .to_string(),
                resolution: SIZES.get(self.photo_size).unwrap_or(&SIZES[2]).to_string(),
                count: self.photo_count.clamp(1, 8),
                images,
                limit: if self.photo_paid { self.photo_limit } else { 0 },
                ..Order::default()
            },
            folder: project.join("generated"),
            project: project.to_string_lossy().into_owned(),
            ..Job::default()
        })
    }

    fn begin_flow(&mut self, card: &Card, studio: &mut Studio) -> Result<(), Held> {
        // One at a time: what is downloaded next is this card's.
        if self.flow_card.is_some() {
            return Err(Held::Wait);
        }
        let files = self.files_of(card)?;
        self.flow_card = Some(card.id);
        if !files.is_empty() {
            let names: Vec<String> = files.iter().map(|(_, file)| file_name(file)).collect();
            studio.notify(&tf("make.flowReferences", &[&names.join(", ")]), false);
        }
        self.open_flow(card.text.clone(), studio);
        Ok(())
    }

    fn begin_voice(&mut self, card: &Card) -> Result<(), Held> {
        if self.speaking.is_some() {
            return Err(Held::Wait);
        }
        let Some(project) = self.project.clone() else {
            return Err(Held::Say(t("sounds.openProjectFirst")));
        };
        let Some(key) = lumean::key(&self.config) else {
            return Err(Held::Say(t("make.noKey")));
        };
        let voice = self.voices.as_ref().and_then(|voices| {
            let wanted = self.steps.casting.get(&card.kind)?;
            voices.voices.iter().find(|voice| voice.name == *wanted)
        });
        let Some(voice) = voice.cloned() else {
            return Err(Held::Say(tf("make.voiceFor", &[&card.kind])));
        };
        self.speak_with(
            key,
            voice,
            card.text.clone(),
            project,
            folder_name(&card.name),
            Some(card.id),
        );
        Ok(())
    }

    fn begin_clip(&mut self, card: &Card) -> Result<(), Held> {
        let Some(project) = self.project.clone() else {
            return Err(Held::Say(t("sounds.openProjectFirst")));
        };
        let Some(model) = self.clip_model.and_then(|at| VIDEO_MODELS.get(at)) else {
            return Err(Held::Say(t("scene.chooseModel")));
        };
        if self.clip_paid && self.clip_limit == 0 {
            return Err(Held::Say(t("make.setLimit")));
        }
        if card.seconds == 0 {
            return Err(Held::Say(tf("make.noLength", &[&card.name])));
        }
        let account = self.account_name()?;
        let files = self.files_of(card)?;
        let settings = Settings {
            model: (*model).to_owned(),
            duration: card.seconds,
            ratio: RATIOS
                .get(self.clip_ratio)
                .unwrap_or(&RATIOS[0])
                .to_string(),
            resolution: RESOLUTIONS
                .get(self.clip_size)
                .unwrap_or(&RESOLUTIONS[0])
                .to_string(),
            paid: self.clip_paid,
            limit: self.clip_limit,
            ..Settings::default()
        };
        let scenes = project.join("scenes");
        // A scene made before stays; this one takes the next name.
        let stem = folder_name(&card.name);
        let name = (1..)
            .map(|number| match number {
                1 => stem.clone(),
                number => format!("{stem} {number}"),
            })
            .find(|name| !scenes.join(name).exists())
            .unwrap_or(stem);
        let scene = std::fs::create_dir_all(&scenes)
            .map_err(|error| Held::Say(tf("scene.fileFailed", &[&error])))
            .and_then(|()| {
                scene::build(&scenes, &name, &card.text, &settings, &files)
                    .map_err(|error| Held::Say(scene_trouble(&error)))
            })?;
        if !scene.ready() {
            return Err(Held::Say(tf("make.noFileFor", &[&card.name, &"@"])));
        }
        self.order(card, scene_job(&scene, account, &project))
    }

    // ── the window ──

    pub(super) fn card_rows(&self) -> (Vec<MakeCardRow>, Vec<MakePictureRow>) {
        let jobs = self.jobs();
        let voices = self.voices.as_ref().map(|voices| &voices.voices);
        let mut pictures = Vec::new();
        let rows = self
            .steps
            .cards
            .iter()
            .enumerate()
            .map(|(row, card)| {
                let progress = progress(card, &jobs);
                if card.step == Step::Photo as usize {
                    for (index, file) in card.files.iter().enumerate().take(8) {
                        pictures.push(MakePictureRow {
                            card: row as i32,
                            index: index as i32,
                            shown: self.shown(file),
                            chosen: index == card.chosen,
                        });
                    }
                }
                MakeCardRow {
                    step: card.step as i32,
                    name: card.name.as_str().into(),
                    kind: match card.kind.as_str() {
                        "character" => t("make.character"),
                        "storyboard" => t("make.storyboard"),
                        "master" => t("make.master"),
                        "other" => t("make.other"),
                        kind => kind.to_owned(),
                    }
                    .into(),
                    text: card.text.as_str().into(),
                    seconds: card.seconds as i32,
                    uses: card
                        .uses
                        .iter()
                        .map(|used| format!("{} = {}", used.reference, used.name))
                        .collect::<Vec<_>>()
                        .join(", ")
                        .into(),
                    state: match progress {
                        Progress::Proposed => 0,
                        Progress::Working => 1,
                        Progress::Done => 2,
                        Progress::Failed(_) => 3,
                    },
                    why: match progress {
                        Progress::Failed(why) => why.into(),
                        _ => SharedString::default(),
                    },
                    file: card
                        .file()
                        .map(|file| file_name(file))
                        .unwrap_or_default()
                        .into(),
                    voice: self
                        .steps
                        .casting
                        .get(&card.kind)
                        .and_then(|wanted| voices?.iter().position(|voice| voice.name == *wanted))
                        .map_or(-1, |at| at as i32),
                    editing: self.editing == Some(card.id),
                }
            })
            .collect();
        (rows, pictures)
    }

    /// A small copy of the picture in `file`, read once.
    fn shown(&self, file: &Path) -> slint::Image {
        self.thumbs
            .borrow_mut()
            .entry(file.to_owned())
            .or_insert_with(|| {
                let read = image::ImageReader::open(file)
                    .and_then(|reader| reader.with_guessed_format())
                    .map_err(|error| error.to_string())
                    .and_then(|reader| reader.decode().map_err(|error| error.to_string()));
                match read {
                    Ok(picture) => {
                        let small = picture.thumbnail(SHOWN, SHOWN).into_rgba8();
                        slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(
                            small.as_raw(),
                            small.width(),
                            small.height(),
                        ))
                    }
                    Err(error) => {
                        log::warn!("make: {} is not shown: {error}", file.display());
                        slint::Image::default()
                    }
                }
            })
            .clone()
    }

    /// The words of the cards, for Claude.
    pub(super) fn about_cards(&self) -> String {
        let jobs = self.jobs();
        let mut about = String::new();
        for card in &self.steps.cards {
            let what = match Step::ALL.get(card.step) {
                Some(Step::Photo) => "Picture",
                Some(Step::Voice) => "Sound",
                _ => "Clip",
            };
            let state = match progress(card, &jobs) {
                Progress::Done => "ready",
                Progress::Working => "being made",
                Progress::Proposed | Progress::Failed(_) => "proposed, not approved",
            };
            about.push_str(&format!(
                "{what} \"{}\" ({state}): {}\n",
                card.name, card.text
            ));
        }
        about
    }
}

impl From<String> for Held {
    fn from(said: String) -> Held {
        Held::Say(said)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: u64, state: State) -> Job {
        Job {
            id,
            state,
            ..Job::default()
        }
    }

    #[test]
    fn only_what_was_approved_starts_the_queue() {
        assert!(!may_start(&[], &[]));
        assert!(may_start(&[job(1, State::Waiting)], &[1]));
        assert!(!may_start(
            &[job(1, State::Waiting), job(2, State::Waiting)],
            &[1]
        ));
        assert!(!may_start(&[job(1, State::Done)], &[1]));
    }

    #[test]
    fn a_card_is_as_far_as_its_order() {
        let mut card = Card {
            job: Some(4),
            ..Card::default()
        };
        assert_eq!(
            progress(&card, &[job(4, State::Waiting)]),
            Progress::Working
        );
        // Taken off the queue by hand.
        assert_eq!(progress(&card, &[]), Progress::Proposed);
        card.files.push(PathBuf::from("a.png"));
        assert_eq!(progress(&card, &[]), Progress::Done);
    }
}
