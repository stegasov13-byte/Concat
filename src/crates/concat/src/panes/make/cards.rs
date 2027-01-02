// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! What Claude prepares for a step, card by card, and what becomes of a
//! card once the person approves it.
//!
//! Claude writes the cards of a step when it is its turn. Approving a
//! card is all there is to do: a picture and a clip go onto the queue and
//! the queue runs, a voice is spoken. A card that is made from others waits
//! until they are there.

use super::*;
use concat_host::dreamina::{Dreamina, free_name, image_free, image_ratios, image_sizes};
use concat_host::projects::folder_name;
use concat_host::scene::{Reference, Settings};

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

/// Asked about before anything that costs goes out.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Confirm {
    /// These cards, for about so many credits in all.
    Cards(Vec<u64>, u32),
    /// The clip, to where everybody sees it.
    Publish,
    /// A new version of this clip, to the same place.
    Again(Box<concat_host::instagram::Reel>),
}

/// What helps a card that came to nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Remedy {
    /// Signing in to the account.
    SignIn,
    /// Paying for it.
    Pay,
    /// Another size, by its place in the list.
    Size(usize),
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
    pub(super) fn jobs(&self) -> Vec<Job> {
        self.queue
            .as_ref()
            .map(|queue| queue.jobs())
            .unwrap_or_default()
    }

    /// What helps `card`, when something is known to.
    pub(super) fn remedy(&self, card: &Card, jobs: &[Job]) -> Option<Remedy> {
        let job = jobs.iter().find(|job| Some(job.id) == card.job)?;
        let State::Failed(error) = &job.state else {
            return None;
        };
        match error {
            SiteError::SignedOut => Some(Remedy::SignIn),
            SiteError::Costs(_, 0) => Some(Remedy::Pay),
            SiteError::NoOption(_) | SiteError::Wrong(Wrong::Shape)
                if job.order.made == Made::Image =>
            {
                let sizes = image_sizes(&job.order.model);
                let other = sizes
                    .iter()
                    .position(|size| *size == "2K")
                    .filter(|_| job.order.resolution != "2K")?;
                Some(Remedy::Size(other))
            }
            _ => None,
        }
    }

    /// Takes the card `id` away, and its order with it when that is not
    /// out. What was made for it stays in the project.
    pub(super) fn take_card(&mut self, id: u64) -> Option<Card> {
        let at = self.steps.cards.iter().position(|card| card.id == id)?;
        let card = self.steps.cards.remove(at);
        self.drop_order(&card);
        Some(card)
    }

    fn drop_order(&self, card: &Card) {
        if let (Some(queue), Some(job)) = (&self.queue, card.job)
            && let Err(error) = queue.remove(job)
        {
            log::warn!("make: an order stays on the list: {error:?}");
        }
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

    /// Has Claude write the cards of the step looked at; or only one of
    /// them anew, with the person's note.
    pub(super) fn prepare(&mut self, only: Option<(u64, String)>, studio: &mut Studio) {
        let step = self.viewed();
        if self.thinking.is_some()
            || self.project.is_none()
            || !step.has_cards()
            || only.is_none() && self.steps.accepted(step)
        {
            return;
        }
        // The prompts are written for the network, which the person names.
        if step == Step::Video && self.steps.network.is_empty() {
            self.trouble(t("scene.chooseModel"), studio);
            return;
        }
        let mut topic = self.topic(step, "", studio);
        topic.clip = None;
        self.live.clear();
        let named = only.as_ref().and_then(|(id, note)| {
            let card = self.steps.cards.iter().find(|card| card.id == *id)?;
            Some((card.name.clone(), note.clone()))
        });
        let id = only.map(|(id, _)| id);
        let made = self.made(step);
        let (run, language) = (self.next_run(), language());
        self.since = Some(std::time::Instant::now());
        let cancel = Arc::new(AtomicBool::new(false));
        self.thinking = Some(Arc::clone(&cancel));
        self.preparing = true;
        if !start(move || {
            let only = named
                .as_ref()
                .map(|(name, note)| (name.as_str(), note.as_str()));
            let found = eyes::plan(step, &topic, only, &made, &language, &cancel, &|so_far| {
                tell(MakeMsg::Live(run, so_far));
            });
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
        let said = std::mem::take(&mut self.live);
        let cards = match found {
            Ok(cards) => cards,
            Err(error) => {
                self.signed_out = error == EyesError::SignedOut;
                if let Some(said) = eyes_trouble(&error) {
                    self.trouble(said, studio);
                }
                return;
            }
        };
        self.signed_out = false;
        match only {
            // Accepted while Claude wrote: what is accepted stays as it is.
            None if self.steps.accepted(step) => return,
            None => {
                let jobs = self.jobs();
                self.steps.prepare(step, cards, &|job| {
                    jobs.iter()
                        .any(|held| held.id == job && !matches!(held.state, State::Failed(_)))
                });
                self.cards_are_there(
                    step,
                    if said.trim().is_empty() {
                        t("make.toApprove")
                    } else {
                        said
                    },
                );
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
                    card.files.clear();
                    card.job = None;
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
        self.confirm = None;
        // A picture's press carries which of the card's it is.
        if act == MakeAct::CardPicture {
            if let Some(id) = self.steps.cards.get(row / 100).map(|card| card.id)
                && let Some(card) = self.steps.card(id)
            {
                card.chosen = row % 100;
                self.save(studio);
            }
            return;
        }
        let Some(card) = self.steps.cards.get(row).cloned() else {
            return;
        };
        self.view = card.step;
        match act {
            MakeAct::CardRemove => {
                self.take_card(card.id);
                self.save(studio);
            }
            MakeAct::CardCancel => self.cancel_card(&card, studio),
            MakeAct::CardRemedy => {
                match self.remedy(&card, &self.jobs()) {
                    Some(Remedy::SignIn) => {
                        self.press_settings(MakeAct::OpenAccounts, 0, studio);
                        return;
                    }
                    Some(Remedy::Pay) => {
                        let choice = if card.step == Step::Video as usize {
                            &mut self.clip
                        } else {
                            &mut self.photo
                        };
                        choice.mode = 1;
                        if choice.limit == 0 {
                            self.trouble(t("make.setLimit"), studio);
                            return;
                        }
                    }
                    Some(Remedy::Size(at)) => self.photo.size = at,
                    None => {}
                }
                self.approve(card.id);
                self.save(studio);
                self.pump(studio);
            }
            MakeAct::CardKeep => self.keep_card(&card, studio),
            MakeAct::CardShelf => self.open_shelf(Some(card.id)),
            MakeAct::CardPlay => {
                let Some(file) = card.file() else { return };
                let spoken = card.step == Step::Voice as usize;
                if spoken && self.listen(card.id, row, file) {
                    return;
                }
                if let Err(error) = crate::platform::open_link(&file.to_string_lossy()) {
                    self.trouble(error, studio);
                }
            }
            MakeAct::CardTake => {
                if let Some(held) = self.steps.card(card.id) {
                    held.kept = if held.taken() {
                        None
                    } else {
                        held.file().cloned()
                    };
                }
                self.save(studio);
            }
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
                        Some(Step::People | Step::Publish) => (t("scene.choosePicture"), IMAGES),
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

    /// Stops what is under way for `card`. What the site has already is
    /// made there all the same; it is only not waited for.
    fn cancel_card(&mut self, card: &Card, studio: &mut Studio) {
        self.drop_order(card);
        if let Some(held) = self.steps.card(card.id) {
            held.approved = false;
            held.job = None;
        }
        if self.flow_card == Some(card.id) {
            self.flow_card = None;
            if let Some(cancel) = &self.flow {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        if card.step == Step::Voice as usize
            && let Some(cancel) = &self.speaking
        {
            cancel.store(true, Ordering::Relaxed);
        }
        self.save(studio);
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
        // Other words want another picture; the one there is stays in the
        // project.
        if card.text != text || card.seconds != seconds {
            card.files.clear();
            card.chosen = 0;
            card.job = None;
            card.why.clear();
        }
        card.text = text;
        card.seconds = seconds;
        self.editing = None;
        self.save(studio);
        true
    }

    pub(super) fn approve(&mut self, id: u64) {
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

    /// The cards of the step looked at that are still to be made.
    pub(super) fn open_cards(&self) -> Vec<&Card> {
        let jobs = self.jobs();
        self.steps
            .cards
            .iter()
            .filter(|card| {
                card.step == self.view
                    && matches!(
                        progress(card, &jobs),
                        Progress::Proposed | Progress::Failed(_)
                    )
            })
            .collect()
    }

    /// Whether what the step looked at makes is paid for whatever it is.
    fn pays(&self) -> bool {
        match self.viewed() {
            Step::People | Step::Publish => self.site == 0 && self.photo.mode == 1,
            Step::Video => self.clip.mode == 1,
            _ => false,
        }
    }

    /// Everything that is open, at once: said first what it comes to, when
    /// it is paid for.
    pub(super) fn approve_all(&mut self, studio: &mut Studio) {
        if self.pays() {
            self.ask_first(studio);
            return;
        }
        let ids = self.open_cards().iter().map(|card| card.id).collect();
        self.approve_these(ids, studio);
    }

    pub(super) fn approve_these(&mut self, ids: Vec<u64>, studio: &mut Studio) {
        for id in ids {
            self.approve(id);
        }
        self.save(studio);
        self.pump(studio);
    }

    /// Asks whether to go on, with the number and the price; which is asked
    /// of the site first when it is not known.
    pub(super) fn ask_first(&mut self, studio: &mut Studio) {
        let ids: Vec<u64> = self.open_cards().iter().map(|card| card.id).collect();
        if ids.is_empty() {
            return;
        }
        match self.price() {
            Some(total) => self.confirm = Some(Confirm::Cards(ids, total)),
            None => self.quote(studio),
        }
    }

    pub(super) fn confirmed(&mut self, studio: &mut Studio) {
        match self.confirm.take() {
            Some(Confirm::Cards(ids, _)) => self.approve_these(ids, studio),
            Some(Confirm::Publish) => self.publish(studio),
            Some(Confirm::Again(reel)) => self.again(*reel, studio),
            None => {}
        }
    }

    /// An order as `card` would be sent, for its price: without its files,
    /// which do not change it.
    fn order_of(&self, card: &Card) -> Result<Order, String> {
        if card.step == Step::Video as usize {
            let settings = self.clip_settings(card)?;
            return Ok(Order {
                made: Made::Video,
                model: settings.model,
                prompt: card.text.clone(),
                ratio: settings.ratio,
                resolution: settings.resolution,
                duration: card.seconds,
                count: 1,
                limit: self.clip.most(),
                fast: true,
                ..Order::default()
            });
        }
        self.photo_order(card, Vec::new()).map(|order| Order {
            fast: true,
            ..order
        })
    }

    /// What the cards that are open cost in all, as far as it is known.
    pub(super) fn price(&self) -> Option<u32> {
        let cards = self.open_cards();
        if cards.is_empty() {
            return None;
        }
        cards.iter().try_fold(0u32, |sum, card| {
            let order = self.order_of(card).ok()?;
            Some(sum.saturating_add(*self.prices.get(&price_key(&order))?))
        })
    }

    /// Asks the site what the first card costs whose price is not known.
    /// Nothing is sent.
    pub(super) fn quote(&mut self, studio: &mut Studio) {
        if self.quoting.is_some() || self.running.is_some() || self.looking {
            return;
        }
        let orders: Result<Vec<Order>, String> = self
            .open_cards()
            .into_iter()
            .map(|card| self.order_of(card))
            .collect();
        let order = match orders {
            Ok(orders) => orders
                .into_iter()
                .find(|order| !self.prices.contains_key(&price_key(order))),
            Err(said) => {
                self.trouble(said, studio);
                return;
            }
        };
        let Some(order) = order else { return };
        let account = match self.account_of() {
            Ok(account) => account,
            Err(Held::Say(said)) => {
                self.trouble(said, studio);
                return;
            }
            Err(Held::Wait) => return,
        };
        let Some(queue) = self.queue.clone() else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.quoting = Some(Arc::clone(&cancel));
        let run = self.run;
        if !start(move || {
            let key = price_key(&order);
            let found = queue.with_browser(&account, |browser| {
                Dreamina::new(browser, &cancel).quote(&order)
            });
            tell(MakeMsg::Quoted { run, key, found });
        }) {
            self.quoting = None;
        }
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
            self.trouble(error, studio);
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
        let waiting: Vec<Card> = self
            .steps
            .cards
            .iter()
            .filter(|card| card.approved && card.job.is_none() && card.files.is_empty())
            .cloned()
            .collect();
        for card in waiting {
            let begun = match Step::at(card.step) {
                Step::People | Step::Publish if self.site == 1 => self.begin_flow(&card, studio),
                Step::People | Step::Publish => self.begin_photo(&card),
                Step::Voice => self.begin_voice(&card),
                Step::Video => self.begin_clip(&card),
                Step::Story | Step::Board | Step::Montage => Err(Held::Say(String::new())),
            };
            match begun {
                Ok(()) | Err(Held::Wait) => {}
                Err(Held::Say(said)) => {
                    // Those that wait for others keep their approval only
                    // while something is on its way.
                    for card in &mut self.steps.cards {
                        card.approved &= card.job.is_some();
                    }
                    self.trouble(said, studio);
                    break;
                }
            }
        }
        self.save(studio);
        self.kick(studio);
    }

    /// Runs the queue for what was approved on the cards.
    pub(super) fn kick(&mut self, studio: &mut Studio) {
        if self.running.is_some() || self.looking || self.quoting.is_some() {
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

    /// The files `card` goes out with. Without a word: another card is to be
    /// made first, and it goes out after that.
    pub(super) fn afar_files(&self, card: &Card) -> Result<Vec<(scene::Kind, PathBuf)>, String> {
        match self.files_of(card) {
            Ok(files) => Ok(files
                .into_iter()
                .map(|(reference, file)| (reference.kind, file))
                .collect()),
            Err(Held::Wait) => Err(String::new()),
            Err(Held::Say(said)) => Err(said),
        }
    }

    fn account_of(&self) -> Result<String, Held> {
        self.account_used()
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
        let order = self.photo_order(card, images)?;
        let project = self
            .project
            .clone()
            .ok_or_else(|| Held::Say(t("sounds.openProjectFirst")))?;
        let job = Job {
            name: folder_name(&card.name),
            account: self.account_of()?,
            order,
            folder: project.join("generated"),
            project: project.to_string_lossy().into_owned(),
            ..Job::default()
        };
        self.order(card, job)
    }

    /// The shape a picture of `kind` has, unless the person chose one: a
    /// sheet and a place lie down, the rest is as the film.
    pub(super) fn shape_of(&self, kind: &str) -> String {
        if matches!(kind, "character" | "location") {
            "16:9".to_owned()
        } else if kind == "cover" || self.steps.ratio.is_empty() {
            "9:16".to_owned()
        } else {
            self.steps.ratio.clone()
        }
    }

    /// The order for the picture of `card`, with what is chosen for
    /// pictures.
    pub(super) fn photo_order(&self, card: &Card, images: Vec<PathBuf>) -> Result<Order, String> {
        let model = self
            .photo
            .model
            .and_then(|at| IMAGE_MODELS.get(at))
            .ok_or_else(|| t("scene.chooseModel"))?;
        if self.photo.mode > 0 && self.photo.limit == 0 {
            return Err(t("make.setLimit"));
        }
        let sizes = image_sizes(model);
        let size = sizes.get(self.photo.size).unwrap_or(&sizes[0]);
        if self.photo.mode == 0 && !image_free(model, size) {
            return Err(tf("make.notFree", &[model, size]));
        }
        let ratio = self
            .photo_ratio
            .checked_sub(1)
            .and_then(|at| image_ratios(model).get(at))
            .map_or_else(|| self.shape_of(&card.kind), |ratio| (*ratio).to_owned());
        Ok(Order {
            made: Made::Image,
            model: (*model).to_owned(),
            prompt: card.text.trim().to_owned(),
            ratio,
            resolution: (*size).to_owned(),
            count: self.photo_count.clamp(1, 8),
            images,
            limit: self.photo.most(),
            fast: self.photo.mode == 1,
            ..Order::default()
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
        if self.personal.flow_signed == Some(true) {
            self.open_flow(card.text.clone(), studio);
        } else {
            self.open_flow_outside(&card.text, studio);
        }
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
            card.id,
        );
        Ok(())
    }

    fn begin_clip(&mut self, card: &Card) -> Result<(), Held> {
        let Some(project) = self.project.clone() else {
            return Err(Held::Say(t("sounds.openProjectFirst")));
        };
        let settings = self.clip_settings(card)?;
        let account = self.account_of()?;
        let files = self.files_of(card)?;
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
        let mut job = scene_job(&scene, account, &project);
        job.order.fast = self.clip.mode == 1;
        self.order(card, job)
    }

    /// What the clip of `card` is made with.
    pub(super) fn clip_settings(&self, card: &Card) -> Result<Settings, String> {
        let model = self
            .clip
            .model
            .and_then(|at| VIDEO_MODELS.get(at))
            .ok_or_else(|| t("scene.chooseModel"))?;
        if self.clip.mode > 0 && self.clip.limit == 0 {
            return Err(t("make.setLimit"));
        }
        if card.seconds == 0 {
            return Err(tf("make.noLength", &[&card.name]));
        }
        Ok(Settings {
            model: (*model).to_owned(),
            duration: card.seconds,
            ratio: if self.steps.ratio.is_empty() {
                RATIOS[0].to_owned()
            } else {
                self.steps.ratio.clone()
            },
            resolution: RESOLUTIONS
                .get(self.clip.size)
                .unwrap_or(&RESOLUTIONS[0])
                .to_string(),
            paid: self.clip.mode > 0,
            limit: self.clip.limit,
            ..Settings::default()
        })
    }

    /// The words of the cards, for Claude.
    pub(super) fn about_cards(&self) -> String {
        let jobs = self.jobs();
        let mut about = String::new();
        for card in &self.steps.cards {
            let what = match Step::at(card.step) {
                Step::People => "Picture",
                Step::Voice => "Sound",
                Step::Publish => "Cover",
                _ => "Clip",
            };
            let state = match progress(card, &jobs) {
                Progress::Done => "ready",
                Progress::Working => "being made",
                Progress::Proposed | Progress::Failed(_) => "proposed, not approved",
            };
            about.push_str(&format!(
                "{what} \"{}\" (step {}, {}{state}): {}\n",
                card.name,
                card.step + 1,
                if card.kind.is_empty() {
                    String::new()
                } else {
                    format!("{}, ", card.kind)
                },
                card.text
            ));
        }
        about
    }
}

/// What a price depends on.
fn price_key(order: &Order) -> String {
    format!(
        "{} {} {} {}",
        order.model, order.resolution, order.duration, order.count
    )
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
    fn a_picture_has_the_shape_its_kind_needs() {
        let mut pane = MakePane::default();
        assert_eq!(pane.shape_of("master"), "9:16");
        pane.steps.ratio = "1:1".into();
        assert_eq!(pane.shape_of("character"), "16:9");
        assert_eq!(pane.shape_of("location"), "16:9");
        assert_eq!(pane.shape_of("master"), "1:1");
        assert_eq!(pane.shape_of("cover"), "9:16");
    }

    #[test]
    fn a_price_is_known_once_for_all_that_are_alike() {
        let mut pane = MakePane {
            view: 1,
            photo: Choice {
                model: Some(0),
                size: 1,
                mode: 1,
                limit: 20,
            },
            photo_count: 2,
            ..MakePane::default()
        };
        for name in ["Mila", "Leon"] {
            let card = Card {
                name: name.into(),
                text: "x".into(),
                ..Card::default()
            };
            pane.steps.add(1, card);
        }
        assert_eq!(pane.price(), None);
        let order = pane.order_of(&pane.steps.cards[0]).expect("an order");
        assert!(order.pays());
        pane.prices.insert(price_key(&order), 8);
        assert_eq!(pane.price(), Some(16));
        // Free where the site takes credits is no order at all.
        pane.photo.mode = 0;
        pane.photo.size = 2;
        assert!(pane.order_of(&pane.steps.cards[0]).is_err());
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
