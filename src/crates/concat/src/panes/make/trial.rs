// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Trial reels on the launch screen: a finished clip is put in, versions of
//! it are made and written to, and once the person agrees they go out by
//! themselves; see [`concat_host::trials`].

use super::*;
use crate::ui::{MakeTrialRow, MakeTrialState};
use concat_host::awake::Awake;
use concat_host::lock::ProjectLock;
use concat_host::steps::{clock, now};
use concat_host::trials::{self, COUNTS, Draft, GAPS, Stage, Standing, Trial, Trials, Trouble};
use concat_host::unique;

/// How often it is looked whether one is due.
const TURN: std::time::Duration = std::time::Duration::from_secs(15);
/// How far one press moves the time of one, in seconds.
const NUDGE: u64 = 1800;
/// The most finished clips that are offered.
const MOST: usize = 12;

/// What versions are made of.
pub(super) enum Source {
    Clip(PathBuf),
    /// One of the person's own, out on Instagram.
    Reel(Box<instagram::Reel>),
}

/// What was prepared, and why nothing is written to it.
pub(crate) type Prepared = Result<(Draft, Option<EyesError>), Trouble>;

/// The page's state.
#[derive(Default)]
pub(super) struct Trying {
    folder: PathBuf,
    pub kept: Trials,
    /// Nobody else sends them while this is held: a second window of the
    /// program would send each once more.
    place: Option<ProjectLock>,
    /// What is kept could not be read, and is not written over.
    broken: bool,
    /// The clip versions are being made of, and how far that is.
    pub preparing: Option<(String, Stage, Arc<AtomicBool>)>,
    /// What is being made is the first of the wishes.
    pub straight: bool,
    /// When the draft that is being made is to go out.
    pub start: u64,
    /// Those a new description is being written for.
    anew: Vec<u64>,
    /// The ones that go out are looked at while there is a draft.
    looking: bool,
    /// Another clip is to be put in.
    adding: bool,
    /// Asked before the draft goes.
    asked: bool,
    /// The account is being looked up.
    pub checking: bool,
    /// The row that is typed into.
    row: usize,
    /// The one going out later whose words are open.
    editing: Option<u64>,
    /// The finished clips to choose from.
    films: Option<Vec<PathBuf>>,
    /// The version that is watched.
    watched: Option<u64>,
    turns: Option<slint::Timer>,
    awake: Option<Awake>,
}

/// What the page shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    /// Where a clip is put in.
    Empty,
    Draft,
    Queue,
}

impl Trying {
    pub(super) fn open(dirs: &AppDirs) -> Trying {
        let mut trying = Trying {
            folder: dirs.data.join("trials"),
            ..Trying::default()
        };
        trying.read();
        if trying.kept.waiting().next().is_some() || !trying.kept.wishes.is_empty() {
            tell(MakeMsg::TrialTurn);
        }
        trying
    }

    fn read(&mut self) {
        match Trials::open(&self.folder) {
            Ok(kept) => {
                self.kept = kept;
                self.broken = false;
            }
            Err(error) => {
                log::error!("make: {error}");
                self.broken = true;
            }
        }
    }

    /// Whether these are this window's to change and to send.
    pub(super) fn mine(&mut self) -> Result<(), String> {
        if self.place.is_none() {
            std::fs::create_dir_all(&self.folder).map_err(|error| error.to_string())?;
            self.place = Some(
                ProjectLock::acquire(&self.folder, "trials").map_err(|error| error.to_string())?,
            );
            // The window that had them may have sent some.
            self.read();
        }
        if self.broken {
            return Err("trials.json".to_owned());
        }
        Ok(())
    }

    fn save(&mut self) -> Result<(), String> {
        self.mine()?;
        self.kept
            .save(&self.folder)
            .map_err(|error| error.to_string())
    }

    fn page(&self) -> Page {
        if self.looking && !self.kept.queue.is_empty() {
            Page::Queue
        } else if self.kept.draft.is_some() {
            Page::Draft
        } else if self.adding || self.preparing.is_some() || self.kept.queue.is_empty() {
            Page::Empty
        } else {
            Page::Queue
        }
    }

    /// The versions on the page.
    fn rows(&self) -> &[Trial] {
        match self.page() {
            Page::Empty => &[],
            Page::Draft => self
                .kept
                .draft
                .as_ref()
                .map_or(&[], |draft| draft.trials.as_slice()),
            Page::Queue => &self.kept.queue,
        }
    }

    fn row_mut(&mut self, at: usize) -> Option<&mut Trial> {
        match self.page() {
            Page::Empty => None,
            Page::Draft => self.kept.draft.as_mut()?.trials.get_mut(at),
            Page::Queue => self
                .kept
                .queue
                .get_mut(at)
                .filter(|trial| trial.standing == Standing::Waiting),
        }
    }

    /// Whether a new description is being written for it.
    pub(super) fn is_writing(&self, id: u64) -> bool {
        self.anew.contains(&id)
    }

    /// Where it is in the draft.
    pub(super) fn in_draft(&self, id: u64) -> Option<usize> {
        let draft = self.kept.draft.as_ref()?;
        draft.trials.iter().position(|trial| trial.id == id)
    }

    pub(super) fn by_id(&mut self, id: u64) -> Option<&mut Trial> {
        let draft = self
            .kept
            .draft
            .iter_mut()
            .flat_map(|draft| &mut draft.trials);
        draft
            .chain(&mut self.kept.queue)
            .find(|trial| trial.id == id)
    }
}

/// "file:///Users/…", with what an address may not have written as it has to
/// be.
fn address(file: &Path) -> String {
    let mut address = String::from("file://");
    for byte in file.to_string_lossy().bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            address.push(char::from(byte));
        } else {
            address.push_str(&format!("%{byte:02X}"));
        }
    }
    address
}

/// A time to come: "Today, 18:00".
pub(super) fn when(at: u64) -> String {
    let (day, time) = clock(at);
    if day == clock(now()).0 {
        tf("trial.today", &[&time])
    } else if day == clock(now() + 86_400).0 {
        tf("trial.tomorrow", &[&time])
    } else {
        format!("{}, {time}", show::short_day(&day))
    }
}

/// How long until `at`.
pub(super) fn until(at: u64) -> String {
    let minutes = at.saturating_sub(now()).div_ceil(60);
    let long = if minutes < 60 {
        tf("format.minutes", &[&minutes])
    } else {
        tf("format.hoursMinutes", &[&(minutes / 60), &(minutes % 60)])
    };
    tf("trial.in", &[&long])
}

/// "101,5 %", without a nought at its end.
fn percent(share: f64) -> String {
    format!("{} %", (share * 1000.0).round() / 10.0).replace('.', &t("format.point"))
}

/// What was changed in version `number`, in the order of the page's names.
fn changes(number: u32) -> [SharedString; 6] {
    let change = unique::change(number);
    let point = t("format.point");
    let place = match (change.place.0 < 0.5, change.place.1 < 0.5) {
        (true, true) => t("unique.leftUp"),
        (false, true) => t("unique.rightUp"),
        (true, false) => t("unique.leftDown"),
        (false, false) => t("unique.rightDown"),
    };
    [
        format!("{}×", change.speed as f64 / 1000.0).replace('.', &point),
        format!("{}, {place}", percent(change.zoom)),
        percent(change.contrast),
        percent(change.saturation),
        format!("{:+.1} dB", change.gain_db)
            .replace('.', &point)
            .replace('-', "−"),
        tf(
            "format.seconds",
            &[&format!("{:.2}", change.head).replace('.', &point)],
        ),
    ]
    .map(SharedString::from)
}

/// The clips that were finished last, out of `folders`.
fn finished(folders: impl Iterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut seen = std::collections::BTreeSet::new();
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = folders
        .filter(|folder| seen.insert(folder.clone()))
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flatten()
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let name = path.file_name()?.to_string_lossy().to_lowercase();
            let clip = name.ends_with(".mp4") || name.ends_with(".mov");
            // Not what was a version already, and nothing hidden.
            if !clip || name.contains("_unik") || name.starts_with('.') {
                return None;
            }
            let written = path.metadata().ok().filter(|file| file.is_file())?;
            Some((written.modified().ok()?, path))
        })
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    found.truncate(MOST);
    found.into_iter().map(|(_, path)| path).collect()
}

impl MakePane {
    /// Whether a clip dropped on the window belongs to this page.
    pub fn takes_trial(&self) -> bool {
        self.project.is_none()
            && self.mine.open
            && self.mine.tab == mine::TRIALS
            && self.trying.page() == Page::Empty
    }

    /// Says what went wrong, over the window.
    fn trial_trouble(error: String, studio: &mut Studio) {
        studio.notify(&error, true);
    }

    pub(super) fn keep_trials(&mut self, studio: &mut Studio) -> bool {
        let kept = self.trying.save();
        self.wind();
        match kept {
            Ok(()) => true,
            Err(error) => {
                Self::trial_trouble(tf("scene.fileFailed", &[&error]), studio);
                false
            }
        }
    }

    /// The clock runs, and the Mac stays awake, as long as one waits.
    fn wind(&mut self) {
        let trying = &mut self.trying;
        let kept = &trying.kept;
        let waits = !kept.stopped && (kept.waiting().next().is_some() || !kept.wishes.is_empty());
        if !waits {
            trying.turns = None;
            trying.awake = None;
            return;
        }
        if trying.turns.is_none() {
            let turns = slint::Timer::default();
            turns.start(slint::TimerMode::Repeated, TURN, || {
                tell(MakeMsg::TrialTurn);
            });
            trying.turns = Some(turns);
        }
        trying.awake.get_or_insert_with(Awake::hold);
    }

    pub(super) fn press_trial(&mut self, act: MakeAct, at: usize, studio: &mut Studio) {
        match act {
            MakeAct::TrialShow => {
                self.show_mine(mine::TRIALS);
                if self.trying.kept.account.is_empty() {
                    self.check_account(studio);
                }
            }
            MakeAct::TrialFile => crate::host::pick_files_then(
                t("make.chooseClip"),
                Some((t("make.chooseClip"), &["mp4", "mov"])),
                |studio, _, _, paths| {
                    if let Some(path) = paths.into_iter().next() {
                        studio.handle(Msg::Make(MakeMsg::TrialClip(path)));
                    }
                },
            ),
            MakeAct::TrialFilms => {
                self.trying.films = match self.trying.films.take() {
                    Some(_) => None,
                    None => {
                        let chosen = studio.prefs.export_folders.values().map(PathBuf::from);
                        let projects = concat_host::projects::recents(&self.config)
                            .into_iter()
                            .map(|recent| PathBuf::from(recent.info.path));
                        let usual = PathBuf::from(&studio.export.folder);
                        let usual = (!usual.as_os_str().is_empty()).then_some(usual);
                        Some(finished(usual.into_iter().chain(chosen).chain(projects)))
                    }
                }
            }
            MakeAct::TrialFilm => {
                let film = self.trying.films.as_ref().and_then(|films| films.get(at));
                if let Some(film) = film.cloned() {
                    self.prepare_trials(Source::Clip(film), studio);
                }
            }
            MakeAct::TrialStop => {
                if let Some((_, _, cancel)) = &self.trying.preparing {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            MakeAct::TrialOther => self.trying.asked = true,
            MakeAct::TrialKeep => self.trying.asked = false,
            MakeAct::TrialDrop => {
                self.trying.asked = false;
                if let Some(draft) = self.trying.kept.draft.take() {
                    draft.trials.iter().for_each(trials::discard);
                }
                self.trying.adding = true;
                self.keep_trials(studio);
            }
            MakeAct::TrialQueue => self.trying.looking = true,
            MakeAct::TrialBack => {
                self.trying.looking = false;
                self.trying.adding = true;
            }
            MakeAct::TrialAccount => self.check_account(studio),
            MakeAct::TrialAgree => self.agree_trials(studio),
            MakeAct::TrialHalt => {
                self.trying.kept.stopped = !self.trying.kept.stopped;
                self.keep_trials(studio);
                self.turn_trials(studio);
            }
            MakeAct::TrialPlan
            | MakeAct::TrialSooner
            | MakeAct::TrialAfter
            | MakeAct::TrialNextDay => {
                if let Some(draft) = &mut self.trying.kept.draft {
                    draft.start = match act {
                        // The next half hour, or at once again.
                        MakeAct::TrialPlan if draft.start == 0 => (now() / NUDGE + 1) * NUDGE,
                        MakeAct::TrialPlan => 0,
                        MakeAct::TrialSooner => draft.start.saturating_sub(NUDGE).max(now()),
                        MakeAct::TrialAfter => draft.start + NUDGE,
                        _ => draft.start + 86_400,
                    };
                    self.keep_trials(studio);
                }
            }
            MakeAct::TrialWatch => self.watch_trial(at),
            MakeAct::TrialCover => self.next_cover(at, studio),
            MakeAct::TrialAnew => self.write_anew(at, studio),
            MakeAct::TrialType => self.trying.row = at,
            MakeAct::TrialEarlier | MakeAct::TrialLater => {
                let draft = self.trying.page() == Page::Draft;
                if let Some(trial) = self.trying.row_mut(at) {
                    trial.at = if act == MakeAct::TrialLater {
                        trial.at + NUDGE
                    } else {
                        trial.at.saturating_sub(NUDGE)
                    };
                    if !draft {
                        trial.at = trial.at.max(now());
                    }
                    self.keep_trials(studio);
                }
            }
            MakeAct::TrialEdit => {
                let id = self.trying.rows().get(at).map(|trial| trial.id);
                self.trying.editing = if self.trying.editing == id { None } else { id };
            }
            MakeAct::TrialRemove => {
                let id = self.trying.rows().get(at).map(|trial| trial.id);
                if let Some(id) = id {
                    self.remove_trial(id, studio);
                }
            }
            MakeAct::TrialAgain => {
                self.trying.kept.again(at, now());
                self.keep_trials(studio);
                self.turn_trials(studio);
            }
            MakeAct::TrialPage => {
                let link = self.trying.rows().get(at).map(|trial| trial.link.clone());
                let link = link
                    .filter(|link| link.starts_with("https://"))
                    .unwrap_or_else(|| "https://www.instagram.com/".to_owned());
                if let Err(error) = crate::platform::open_link(&link) {
                    Self::trial_trouble(error, studio);
                }
            }
            _ => {}
        }
    }

    /// Takes a version off the list it is in.
    pub(super) fn remove_trial(&mut self, id: u64, studio: &mut Studio) {
        let trying = &mut self.trying;
        if let Some(at) = trying.in_draft(id) {
            if let Some(draft) = &mut trying.kept.draft {
                trials::discard(&draft.trials.remove(at));
                if draft.trials.is_empty() {
                    trying.kept.draft = None;
                    trying.adding = true;
                }
            }
        } else if let Some(at) = trying.kept.queue.iter().position(|trial| trial.id == id) {
            trying.kept.remove(at);
        }
        self.keep_trials(studio);
    }

    pub(super) fn trial_edited(&mut self, text: String, studio: &mut Studio) {
        let row = self.trying.row;
        if let Some(trial) = self.trying.row_mut(row) {
            trial.caption = text;
            self.keep_trials(studio);
        }
    }

    pub(super) fn trial_chose(&mut self, pick: MakePick, at: usize, studio: &mut Studio) {
        let kept = &mut self.trying.kept;
        match pick {
            MakePick::TrialCount => kept.count = COUNTS.get(at).copied().unwrap_or(3),
            MakePick::TrialGap => kept.gap = GAPS.get(at).copied().unwrap_or(180),
            MakePick::TrialGraduates => kept.graduates = at == 1,
            _ => return,
        }
        self.keep_trials(studio);
    }

    /// Looks up which account they go out on.
    pub(super) fn check_account(&mut self, studio: &mut Studio) {
        if self.trying.checking {
            return;
        }
        self.trying.checking = true;
        if !start(|| {
            tell(MakeMsg::TrialAccounts(instagram::accounts(
                &AtomicBool::new(false),
            )));
        }) {
            self.trying.checking = false;
            Self::trial_trouble(t("trial.noAccount"), studio);
        }
    }

    pub(super) fn trial_accounts(
        &mut self,
        found: Result<Vec<(String, String)>, EyesError>,
        studio: &mut Studio,
    ) {
        self.trying.checking = false;
        match found {
            Ok(found) => {
                self.mine.accounts.clone_from(&found);
                self.mine.none = found.is_empty();
                let read = self.out.profile.as_ref().map(|profile| profile.id.clone());
                let known = |id: &str| found.iter().find(|(held, _)| held == id);
                let chosen = known(&self.trying.kept.account)
                    .or_else(|| known(read.as_deref()?))
                    .or(found.first())
                    .cloned();
                let (id, name) = chosen.unwrap_or_default();
                self.choose_account(id, name, studio);
            }
            Err(error) => {
                if let Some(said) = eyes_trouble(&error) {
                    Self::trial_trouble(tf("make.instagramFailed", &[&said]), studio);
                }
            }
        }
    }

    /// What is to go out goes out on this account; what was agreed to
    /// before stays with its own.
    pub(super) fn choose_account(&mut self, id: String, name: String, studio: &mut Studio) {
        let kept = &mut self.trying.kept;
        if kept.account == id && kept.account_name == name {
            return;
        }
        kept.account = id;
        kept.account_name = name;
        self.keep_trials(studio);
    }

    /// The account the page is about; empty before one is known.
    pub(super) fn account(&self) -> &str {
        &self.trying.kept.account
    }

    /// How far the trial reels are, in a line.
    pub(super) fn trial_news(&self) -> String {
        let trying = &self.trying;
        if let Some((name, stage, _)) = &trying.preparing {
            return format!("{name}: {}", doing(*stage));
        }
        if trying.kept.draft.is_some() {
            return t("trial.ready");
        }
        let Some(next) = trying.kept.waiting().map(|trial| trial.at).min() else {
            return t("mine.trialHint");
        };
        if trying.kept.stopped {
            return t("trial.stopped");
        }
        let out = |trial: &&Trial| trial.standing == Standing::Out;
        let out = trying.kept.queue.iter().filter(out).count();
        let out = tf("trial.outOf", &[&out, &trying.kept.queue.len()]);
        format!("{out} · {}", tf("trial.next", &[&when(next)]))
    }

    /// Makes the versions of a clip and has them written to.
    pub(super) fn prepare_trials(&mut self, source: Source, studio: &mut Studio) {
        self.show_mine(mine::TRIALS);
        if self.trying.preparing.is_some() {
            return;
        }
        if let Err(error) = self.trying.mine() {
            Self::trial_trouble(tf("scene.fileFailed", &[&error]), studio);
            return;
        }
        // What was prepared before is not thrown away unasked.
        self.trying.looking = false;
        if self.trying.kept.draft.is_some() {
            studio.notify(&t("trial.draftFirst"), true);
            return;
        }
        self.trying.films = None;
        let (count, gap) = (self.trying.kept.count, self.trying.kept.gap);
        self.trying.start = 0;
        self.make_trials(source, count, gap, studio);
    }

    /// The same, whatever the window shows.
    pub(super) fn make_trials(
        &mut self,
        source: Source,
        count: usize,
        gap: u64,
        studio: &mut Studio,
    ) {
        if self.trying.preparing.is_some() {
            return;
        }
        self.trying.straight = false;
        let cancel: Arc<AtomicBool> = Arc::default();
        let (name, stage) = match &source {
            Source::Clip(clip) => (file_name(clip), Stage::Making(0)),
            Source::Reel(reel) => (called(reel), Stage::Fetching),
        };
        self.trying.preparing = Some((name.clone(), stage, Arc::clone(&cancel)));
        if self.trying.kept.account.is_empty() {
            self.check_account(studio);
        }

        let model = ear::model(studio);
        let dirs = studio.host.dirs.clone();
        let transcriber = Arc::clone(&studio.host.transcriber);
        let (root, counter) = (self.trying.folder.clone(), unique::counter(&dirs.config));
        let language = language();
        if !start(move || {
            let _awake = Awake::hold();
            let hear = |clip: &Path, seconds: f64| {
                // Without a model the pictures have to do.
                let Some(model) = model else {
                    return Ok(String::new());
                };
                let request = concat_speech::transcribe::TranscribeRequest {
                    path: clip.to_string_lossy().into_owned(),
                    audio_stream: None,
                    source_start: 0.0,
                    window: seconds,
                    model_id: model,
                    language: None,
                };
                let heard = ear::write_down(&dirs, &transcriber, &request)?;
                let lines: Vec<&str> = heard.iter().map(|segment| segment.text.trim()).collect();
                Ok(lines.join("\n"))
            };
            let said = std::cell::Cell::new(None);
            let now = |stage| {
                // Not for every frame: for every hundredth part.
                if said.replace(Some(stage)) != Some(stage) {
                    tell(MakeMsg::TrialStage(stage));
                }
            };
            let (clip, owner, fetched) = match source {
                Source::Clip(clip) => {
                    let owner = clip.to_string_lossy().into_owned();
                    (Ok(clip), owner, false)
                }
                Source::Reel(reel) => (
                    instagram::fetch(&reel, &root.join("from")),
                    format!("instagram:{}", reel.id),
                    true,
                ),
            };
            let found = clip.map_err(Trouble::Fetch).and_then(|clip| {
                let found = trials::prepare(
                    &clip, &root, counter, owner, count, gap, &language, hear, &now, &cancel,
                );
                if fetched {
                    let _ = std::fs::remove_file(&clip);
                }
                found
            });
            let found = found.map(|(mut draft, missing)| {
                if fetched {
                    for trial in &mut draft.trials {
                        trial.film.clone_from(&name);
                    }
                    draft.film = name;
                }
                (draft, missing)
            });
            tell(MakeMsg::TrialPrepared(Box::new(found)));
        }) {
            self.trying.preparing = None;
        }
    }

    pub(super) fn trial_stage(&mut self, now: Stage) {
        if let Some((_, stage, _)) = &mut self.trying.preparing {
            *stage = now;
        }
    }

    pub(super) fn trials_prepared(&mut self, found: Prepared, studio: &mut Studio) {
        let stopped = { self.trying.preparing.take() }
            .is_some_and(|(_, _, cancel)| cancel.load(Ordering::Relaxed));
        let wish = (std::mem::take(&mut self.trying.straight)
            && !self.trying.kept.wishes.is_empty())
        .then(|| self.trying.kept.wishes.remove(0));
        let wished = wish.is_some();
        let said = match found {
            // One that was stopped at the last moment does not go out.
            Ok((draft, _)) if wished && stopped => {
                draft.trials.iter().for_each(trials::discard);
                None
            }
            Ok((mut draft, missing)) => {
                if let Some(wish) = &wish {
                    self.trying.kept.granted(wish, draft, now());
                } else {
                    draft.start = self.trying.start;
                    self.trying.kept.prepared(draft);
                    self.trying.adding = false;
                    notice::show(&t("trial.title"), &t("trial.ready"));
                }
                self.keep_trials(studio);
                missing
                    .as_ref()
                    .and_then(eyes_trouble)
                    .map(|why| tf("trial.noTexts", &[&why]))
            }
            Err(Trouble::Cancelled) => None,
            Err(Trouble::Fetch(why)) => Some(tf("make.againStale", &[&why])),
            Err(Trouble::Length) => Some(t("trial.length")),
            Err(Trouble::Failed(why)) => Some(tf("trial.failed", &[&why])),
        };
        if let Some(said) = said {
            if wished {
                // Nobody has to be at the window then.
                notice::show(&t("trial.title"), &said);
            }
            Self::trial_trouble(said, studio);
        }
        if wished {
            self.keep_trials(studio);
            self.turn_trials(studio);
        }
    }

    /// Begins with what is planned next, when nothing else is being made.
    fn grant_wish(&mut self, studio: &mut Studio) {
        if self.trying.preparing.is_some() || self.trying.kept.stopped {
            return;
        }
        if let Some(wish) = self.trying.kept.wishes.first().cloned() {
            let source = Source::Reel(Box::new(wish.reel));
            self.make_trials(source, wish.count, wish.gap, studio);
            self.trying.straight = self.trying.preparing.is_some();
        }
    }

    /// Plays a version in the window.
    fn watch_trial(&mut self, at: usize) {
        let Some(trial) = self.trying.rows().get(at).cloned() else {
            return;
        };
        let cover = self.small(&trial.picture);
        self.trying.watched = Some(trial.id);
        self.play(&address(&trial.file), cover);
        if !self.plays() {
            self.trying.watched = None;
            if let Err(error) = crate::platform::reveal(&trial.file.to_string_lossy()) {
                log::warn!("make: {error}");
            }
        }
    }

    /// The cover a little further on in the clip, and from its start again.
    fn next_cover(&mut self, at: usize, studio: &mut Studio) {
        const STEPS: f64 = 12.0;
        let Some(trial) = self.trying.row_mut(at) else {
            return;
        };
        let length = concat_media::probe(&trial.file)
            .ok()
            .and_then(|info| info.duration)
            .map_or(0.0, |length| length.as_f64());
        if length <= 0.0 {
            return;
        }
        let was = trial.cover;
        trial.cover += length / STEPS;
        if trial.cover > length - 0.3 {
            trial.cover = (trial.cover - length).max(0.0);
        }
        let made = trials::picture(trial);
        if made.is_err() {
            trial.cover = was;
        }
        self.keep_trials(studio);
        if let Err(error) = made {
            Self::trial_trouble(tf("scene.fileFailed", &[&error]), studio);
        }
    }

    /// Another description for one of the draft.
    pub(super) fn write_anew(&mut self, at: usize, studio: &mut Studio) {
        let Some(draft) = &self.trying.kept.draft else {
            return;
        };
        let Some(trial) = draft.trials.get(at) else {
            return;
        };
        if self.trying.anew.contains(&trial.id) {
            return;
        }
        let (id, file, words) = (trial.id, trial.file.clone(), draft.words.clone());
        let before: Vec<String> = draft
            .trials
            .iter()
            .map(|trial| trial.caption.clone())
            .filter(|caption| !caption.trim().is_empty())
            .collect();
        let language = language();
        self.trying.anew.push(id);
        if !start(move || {
            let never = AtomicBool::new(false);
            let found = eyes::trial_texts(&file, &words, 1, &before, &language, &never)
                .and_then(|mut found| found.pop().ok_or_else(|| EyesError::Answer(String::new())))
                .map(|text| text.caption);
            tell(MakeMsg::TrialText(id, found));
        }) {
            self.trying.anew.retain(|held| *held != id);
            Self::trial_trouble(t("scene.timedOut"), studio);
        }
    }

    pub(super) fn trial_text(
        &mut self,
        id: u64,
        found: Result<String, EyesError>,
        studio: &mut Studio,
    ) {
        self.trying.anew.retain(|held| *held != id);
        match found {
            Ok(caption) => {
                // One that is out already keeps the words it went with.
                if let Some(trial) = self
                    .trying
                    .by_id(id)
                    .filter(|trial| trial.standing == Standing::Waiting)
                {
                    trial.caption = caption;
                    self.keep_trials(studio);
                }
            }
            Err(error) => {
                if let Some(said) = eyes_trouble(&error) {
                    Self::trial_trouble(said, studio);
                }
            }
        }
    }

    /// The person's one press: from now on they go out by themselves.
    pub(super) fn agree_trials(&mut self, studio: &mut Studio) {
        if self.trying.checking {
            return;
        }
        if self.trying.kept.account.is_empty() {
            Self::trial_trouble(t("trial.noAccount"), studio);
            return;
        }
        // Before anything goes out it has to be certain that it can be
        // written down.
        if let Err(error) = self.trying.mine() {
            Self::trial_trouble(tf("scene.fileFailed", &[&error]), studio);
            return;
        }
        if self.trying.kept.agree(now()) {
            self.trying.adding = false;
            self.trying.asked = false;
            self.trying.looking = true;
            if self.keep_trials(studio) {
                self.turn_trials(studio);
            }
        }
    }

    /// Sends the one that is due.
    pub(super) fn turn_trials(&mut self, studio: &mut Studio) {
        if let Err(error) = self.trying.mine() {
            // Another window of the program sends them.
            log::info!("make: trial reels are not sent from here: {error}");
            self.trying.turns = None;
            return;
        }
        self.grant_wish(studio);
        let Some(trial) = self.trying.kept.due(now()) else {
            self.wind();
            return;
        };
        // That it is being sent is written down first, or it is not sent.
        if !self.keep_trials(studio) {
            if let Some(held) = self.trying.by_id(trial.id) {
                held.standing = Standing::Failed;
            }
            return;
        }
        let id = trial.id;
        if !start(move || {
            let found = trials::send(&trial, &AtomicBool::new(false));
            tell(MakeMsg::TrialSent(id, found));
        }) {
            self.trial_sent(
                id,
                Err(instagram::Unsent::Before(EyesError::TimedOut)),
                studio,
            );
        }
    }

    pub(super) fn trial_sent(
        &mut self,
        id: u64,
        found: Result<String, instagram::Unsent>,
        studio: &mut Studio,
    ) {
        let is_out = found.is_ok();
        let unsure = matches!(found, Err(instagram::Unsent::MaybeOut(_)));
        let given_up = self.trying.kept.sent(id, found, now());
        let (film, place) = self
            .trying
            .by_id(id)
            .map(|trial| (trial.film.clone(), trial.place))
            .unwrap_or_default();
        if is_out {
            // The clip is on Instagram now; its picture stays for the list.
            if let Some(trial) = self.trying.by_id(id)
                && let Err(error) = std::fs::remove_file(&trial.file)
            {
                log::warn!("make: {}: {error}", trial.file.display());
            }
        }
        self.keep_trials(studio);
        let said = if is_out {
            tf("trial.wentOut", &[&film, &place])
        } else if given_up && unsure {
            tf("trial.maybeOut", &[&film, &place])
        } else if given_up {
            tf("trial.notOut", &[&film, &place])
        } else {
            return;
        };
        studio.notify(&said, !is_out);
        notice::show(&t("trial.title"), &said);
    }

    /// What the page shows.
    pub(super) fn trial_data(&self, data: &mut MakeData) {
        let trying = &self.trying;
        if !self.mine.open {
            return;
        }
        let kept = &trying.kept;
        let lists = &self.lists;
        let page = trying.page();
        data.trial_page = page as i32;
        data.trial_counts = show::put_names(&lists.trial_counts, COUNTS.map(|n| n.to_string()));
        data.trial_count = place_of(&COUNTS, &kept.count);
        data.trial_gaps = show::put_names(&lists.trial_gaps, GAPS.map(reels::pause));
        data.trial_gap = place_of(&GAPS, &kept.gap);
        data.trial_graduates = i32::from(kept.graduates);
        data.trial_asked = trying.asked;
        data.trial_stopped = kept.stopped;
        data.trial_account = if trying.checking {
            t("trial.checking")
        } else {
            kept.account_name.clone()
        }
        .into();
        data.trial_checking = trying.checking;
        data.trial_waiting = kept.waiting().count() as i32;
        if let Some((name, stage, _)) = &trying.preparing {
            data.trial_film = name.as_str().into();
            data.trial_doing = doing(*stage).into();
        }
        if let Some(films) = &trying.films {
            data.trial_choosing = true;
            data.trial_films =
                show::put_names(&lists.trial_films, films.iter().map(|film| file_name(film)));
        }
        let times = match page {
            Page::Draft => kept.draft_times(now()),
            _ => trying.rows().iter().map(|trial| trial.at).collect(),
        };
        data.trial_limit = tf("trial.limit", &[&trials::MOST_A_DAY]).into();
        data.trial_start = { kept.draft.iter() }
            .filter(|draft| draft.start > 0)
            .map(|draft| tf("trial.start", &[&when(draft.start)]))
            .collect::<String>()
            .into();
        match (page, &kept.draft) {
            (Page::Draft, Some(draft)) => data.trial_film = draft.film.as_str().into(),
            (Page::Queue, _) => {
                let out = |trial: &&Trial| trial.standing == Standing::Out;
                let out = kept.queue.iter().filter(out).count();
                data.trial_share = out as f32 / kept.queue.len().max(1) as f32;
                data.trial_film = tf("trial.outOf", &[&out, &kept.queue.len()]).into();
            }
            _ => {}
        }
        let last = trying
            .rows()
            .iter()
            .zip(&times)
            .filter(|(trial, _)| trial.standing == Standing::Waiting)
            .map(|(_, at)| *at)
            .max();
        data.trial_until = last.map(when).unwrap_or_default().into();
        let rows = trying.rows().iter().zip(times);
        let rows = rows
            .map(|(trial, at)| self.trial_row(trial, page, at))
            .collect();
        data.trials = show::put(&lists.trials, rows);
        if let Some(id) = trying.watched
            && self.plays()
        {
            data.watch_mine = true;
            data.watch_row = trying
                .rows()
                .iter()
                .position(|trial| trial.id == id)
                .map_or(0, |at| at as i32);
        }
    }

    fn trial_row(&self, trial: &Trial, page: Page, at: u64) -> MakeTrialRow {
        let [tempo, picture, contrast, colour, loudness, cut] = changes(trial.number);
        let (state, said, note) = match trial.standing {
            Standing::Waiting if page == Page::Draft && at <= now() => {
                (MakeTrialState::Waiting, t("trial.atOnce"), String::new())
            }
            Standing::Waiting => {
                let note = if self.trying.kept.stopped {
                    t("trial.stopped")
                } else if trial.tries > 0 {
                    t("trial.later")
                } else {
                    until(at)
                };
                (MakeTrialState::Waiting, when(at), note)
            }
            Standing::Sending => (MakeTrialState::Sending, t("trial.sending"), String::new()),
            Standing::Out => (
                MakeTrialState::Out,
                tf("trial.out", &[&when(trial.at)]),
                t("trial.kind"),
            ),
            Standing::Failed => (
                MakeTrialState::Failed,
                t("trial.refused"),
                trial.why.clone(),
            ),
            Standing::Unsure => (MakeTrialState::Unsure, t("trial.unsure"), t("trial.look")),
        };
        let seconds = trial.cover as u64;
        MakeTrialRow {
            title: if page == Page::Draft {
                tf("trial.copy", &[&trial.place])
            } else {
                format!("{} · {}", trial.film, tf("trial.copy", &[&trial.place]))
            }
            .into(),
            caption: trial.caption.as_str().into(),
            shown: if trial.picture.as_os_str().is_empty() {
                slint::Image::default()
            } else {
                self.small(&trial.picture)
            },
            cover: format!("{}:{:02}", seconds / 60, seconds % 60).into(),
            state,
            said: said.into(),
            note: note.into(),
            writing: self.trying.anew.contains(&trial.id),
            editing: self.trying.editing == Some(trial.id),
            tempo,
            picture,
            contrast,
            colour,
            loudness,
            cut,
        }
    }
}

/// What is being done at `stage`.
pub(super) fn doing(stage: Stage) -> String {
    match stage {
        Stage::Fetching => t("make.fetchingReel"),
        Stage::Making(share) => tf("trial.making", &[&share]),
        Stage::Hearing => t("trial.hearing"),
        Stage::Writing => t("trial.writing"),
    }
}

/// What one of the person's clips goes by: how its description begins.
pub(super) fn called(reel: &instagram::Reel) -> String {
    const MOST: usize = 36;
    let line = reel.caption.lines().find(|line| !line.trim().is_empty());
    let Some(line) = line.map(str::trim) else {
        return format!("Reel {}", reel.day);
    };
    if line.chars().count() <= MOST {
        return line.to_owned();
    }
    let short: String = line.chars().take(MOST).collect();
    format!("{}…", short.trim_end())
}

/// Where `held` is in `list`, or none of them.
fn place_of<T: PartialEq>(list: &[T], held: &T) -> i32 {
    list.iter()
        .position(|one| one == held)
        .map_or(-1, |at| at as i32)
}

/// A draft with these descriptions, for the tests.
#[cfg(test)]
pub(super) fn ready(folder: &Path, captions: &[&str]) -> Draft {
    Draft {
        film: "A quarrel".into(),
        trials: captions
            .iter()
            .zip(1..)
            .map(|(caption, place)| Trial {
                place,
                file: folder.join(format!("copy {place}.mp4")),
                caption: (*caption).to_owned(),
                at: u64::from(place - 1) * 300,
                ..Trial::default()
            })
            .collect(),
        ..Draft::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_keeps_names_with_spaces_and_letters_of_ours() {
        assert_eq!(
            address(Path::new("/a b/ZU SPÄT #1.mp4")),
            "file:///a%20b/ZU%20SP%C3%84T%20%231.mp4"
        );
    }

    #[test]
    fn the_changes_are_those_of_the_version() {
        crate::i18n::in_language("ru", || {
            let said = changes(1).map(|text| text.to_string());
            assert_eq!(said[0], "1,01×");
            assert_eq!(said[1], "96 %, влево и вверх");
            assert_eq!(said[2], "101 %");
            assert_eq!(said[3], "102 %");
            assert_eq!(said[4], "−0,4 dB");
            assert_eq!(said[5], "0,05 с");
        });
    }

    #[test]
    fn finished_clips_come_newest_first_without_versions() {
        let folder = std::env::temp_dir().join(format!("tarvelo-films-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        for name in ["a.mp4", "a_unik1.mp4", "notes.txt", ".b.mp4", "c.MOV"] {
            std::fs::write(folder.join(name), b"x").expect("written");
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        // The same folder twice is looked through once.
        let found = finished([folder.clone(), folder.clone()].into_iter());
        let names: Vec<String> = found.iter().map(|path| file_name(path)).collect();
        std::fs::remove_dir_all(&folder).expect("tidied");
        assert_eq!(names, ["c.MOV", "a.mp4"]);
    }

    #[test]
    fn the_page_goes_from_empty_to_what_was_made_to_what_goes_out() {
        let mut trying = Trying::default();
        assert!(trying.page() == Page::Empty);
        trying.kept.account = "1".into();
        trying.kept.prepared(Draft {
            trials: vec![Trial::default()],
            ..Draft::default()
        });
        assert!(trying.page() == Page::Draft);
        assert!(trying.kept.agree(0));
        assert!(trying.page() == Page::Queue);
        trying.adding = true;
        assert!(trying.page() == Page::Empty);
        trying.looking = true;
        assert!(trying.page() == Page::Queue);
        // One that is being sent is not changed any more.
        trying.kept.due(0).expect("one");
        assert!(trying.row_mut(0).is_none());
    }
}
