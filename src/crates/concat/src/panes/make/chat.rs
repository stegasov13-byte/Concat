// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The one chat: what Claude is told, and what becomes of what it wants
//! changed.
//!
//! A change to what is still being worked on is made at once and can be
//! taken back. One to what was accepted or made, one that may cost
//! something, and accepting itself wait for the person's press.

use super::*;
use concat_doc::commands::{ClipMove, Edge, ItemPatch};
use concat_doc::model::Title;
use concat_host::eyes::{Change, Topic, What};
use concat_host::skills::with_line;
use concat_host::steps::{Asked, Standing};

/// How much of the chat one question carries: of its own step, and of the
/// others.
const REMEMBERED: usize = 20;
const OVERHEARD: usize = 4;

/// Whether `what` is an edit of the timeline.
fn cuts(what: What) -> bool {
    matches!(
        what,
        What::ClipSplit
            | What::ClipRemove
            | What::ClipTrim
            | What::ClipMove
            | What::ClipVolume
            | What::Title
    )
}

/// The network that `named` means, as the site calls it.
fn network_named(named: &str) -> Option<usize> {
    let named = named.trim().to_lowercase();
    if named.is_empty() {
        return None;
    }
    VIDEO_MODELS
        .iter()
        .position(|model| model.to_lowercase() == named)
        .or_else(|| {
            VIDEO_MODELS
                .iter()
                .position(|model| model.to_lowercase().contains(&named))
        })
}

impl MakePane {
    // ── what Claude is told ──

    /// The project as Claude is told it.
    fn about(&self, studio: &Studio) -> String {
        let project = self
            .project
            .as_deref()
            .map(file_name)
            .unwrap_or_else(|| "none is open".to_owned());
        let steps = &self.steps;
        let state = |step: Step| {
            if steps.accepted(step) {
                "accepted"
            } else {
                "not accepted yet"
            }
        };
        let or = |text: &str| {
            if text.is_empty() {
                "not settled".to_owned()
            } else {
                text.to_owned()
            }
        };
        let mut about = format!(
            "Project: {project}\nThe person looks at step {}; step {} is the one to be finished \
             next.\nFilm: shape {}, length {}, network {} (there are: {})\n",
            self.view + 1,
            steps.current() as usize + 1,
            or(&steps.ratio),
            match steps.seconds {
                0 => "not settled".to_owned(),
                seconds => format!("{seconds} s"),
            },
            or(&steps.network),
            VIDEO_MODELS.join(", "),
        );
        for (name, step, text) in [
            ("Story", Step::Story, &steps.story),
            ("Storyboard", Step::Board, &steps.board),
            ("Description for publishing", Step::Publish, &steps.caption),
        ] {
            if !text.trim().is_empty() {
                about.push_str(&format!("{name} ({}):\n{text}\n", state(step)));
            }
        }
        about.push_str(&self.about_cards());
        about.push_str(&self.about_skills());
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
                "On the timeline: id {id}, \"{}\" from {:.2} s to {:.2} s{selected}\n",
                item.name,
                crate::doc_view::start_s(item),
                crate::doc_view::end_s(item)
            ));
            // A long cut is not worth more words than the question.
            if about.len() > 160_000 {
                break;
            }
        }
        about
    }

    /// The skills there are, as Claude is told them.
    fn about_skills(&self) -> String {
        let Some(skills) = &self.skills else {
            return String::new();
        };
        let chosen = if self.steps.skills.is_empty() {
            String::new()
        } else {
            format!(
                "The person chose for this chat: {}. Work by these.\n",
                self.steps.skills.join(", ")
            )
        };
        format!(
            "Skills there are (the text of one that is not under Skill in the rules is shown to \
             you when the person names it): {}\n{chosen}",
            skills.names().join(", ")
        )
    }

    /// The set of skills the project is made with; whether its clips come
    /// from HappyWan.
    pub(super) fn set(&self) -> (&str, bool) {
        let set = match self.steps.set.as_str() {
            "" => "film",
            set => set,
        };
        (set, self.steps.network.contains("Wan"))
    }

    /// The skills `step` goes by, those `question` names among them.
    pub(super) fn skills_for(&self, step: Step, question: &str) -> concat_host::skills::Rules {
        let Some(skills) = &self.skills else {
            return concat_host::skills::Rules::default();
        };
        let question = question.to_lowercase();
        // What the person chose for the chat comes first.
        let mut more = self.steps.skills.clone();
        if !self.free() {
            for name in self.personal.placed_on(step) {
                if !more.contains(&name) {
                    more.push(name);
                }
            }
        }
        if !question.is_empty() {
            for name in skills.names() {
                if question.contains(&name.to_lowercase()) && !more.contains(&name) {
                    more.push(name);
                }
            }
        }
        let (set, wan) = if self.free() {
            ("none", false)
        } else {
            self.set()
        };
        skills.rules(set, step, wan, &more)
    }

    /// Everything Claude goes by, the more particular first.
    fn rules(&self, step: Step, question: &str) -> String {
        let mut rules = String::new();
        let mut add = |title: &str, text: &str| {
            if !text.trim().is_empty() {
                rules.push_str(&format!("## {title}\n{}\n\n", text.trim()));
            }
        };
        add("For this project", &self.steps.rules);
        add("For every project", &self.personal.instruction);
        if self.free() {
            add("Skills", &self.skills_for(step, question).text);
            return rules;
        }
        add(
            "Skills for this step",
            &self.skills_for(step, question).text,
        );
        // A skill chosen before there were sets of them.
        if let Some(path) = &self.steps.skill {
            match std::fs::read_to_string(path) {
                Ok(text) => add("Skill of this project", &text),
                Err(error) => log::warn!("make: {}: {error}", path.display()),
            }
        }
        add("What this step is to come to", &eyes::instruction(step));
        rules
    }

    /// What Claude is told with every question about `step`.
    pub(super) fn topic(&self, step: Step, question: &str, studio: &Studio) -> Topic {
        let said = |here: bool| {
            self.steps
                .chat
                .iter()
                .filter(move |said| (said.step == step as usize) == here && !said.trouble)
        };
        let last = |said: Vec<&Said>, most: usize| -> Vec<(bool, String)> {
            let skip = said.len().saturating_sub(most);
            said[skip..]
                .iter()
                .map(|said| (said.mine, said.text.clone()))
                .collect()
        };
        let mut before = last(said(false).collect(), OVERHEARD);
        before.extend(last(said(true).collect(), REMEMBERED));
        Topic {
            free: self.free(),
            about: if self.free() {
                self.about_skills()
            } else {
                self.about(studio)
            },
            rules: self.rules(step, question),
            before,
            // Its pictures are read with every question, so only where
            // clips are what it is about.
            clip: piece(studio)
                .filter(|_| !self.free() && step as usize >= Step::Video as usize)
                .map(|(_, file, _, from, to)| {
                    let part = (to - from) / 4.0;
                    (file, (0..4).map(|at| from + part * f64::from(at)).collect())
                }),
            pictures: self.attached.clone(),
        }
    }

    // ── a question and its answer ──

    pub(super) fn ask(&mut self, question: String, studio: &mut Studio) {
        self.ask_with(question, None, studio);
    }

    /// Asks `question`; the chat shows `brief` in its place until the person
    /// unfolds it.
    pub(super) fn ask_with(&mut self, question: String, brief: Option<Brief>, studio: &mut Studio) {
        if question.trim().is_empty() || self.place().is_none() {
            return;
        }
        if self.thinking.is_some() {
            // Not lost while the last one is being answered.
            self.question = question;
            return;
        }
        let step = self.viewed();
        let topic = self.topic(step, &question, studio);
        self.asked_with = std::mem::take(&mut self.attached);
        self.picking = false;
        self.steps.say(Said {
            mine: true,
            brief,
            text: question.trim().to_owned(),
            step: self.view,
            ..Said::default()
        });
        self.save(studio);
        let (run, language) = (self.next_run(), language());
        self.live.clear();
        self.since = Some(std::time::Instant::now());
        let cancel = Arc::new(AtomicBool::new(false));
        self.thinking = Some(Arc::clone(&cancel));
        if !start(move || {
            let answer = eyes::chat(&question, &topic, &language, &cancel, &|so_far| {
                tell(MakeMsg::Live(run, so_far));
            });
            tell(MakeMsg::Answered { run, step, answer });
        }) {
            self.thinking = None;
        }
    }

    pub(super) fn answered(
        &mut self,
        step: Step,
        answer: Result<Reply, EyesError>,
        studio: &mut Studio,
    ) {
        self.thinking = None;
        self.live.clear();
        let reply = match answer {
            Ok(reply) => reply,
            Err(error) => {
                self.signed_out = error == EyesError::SignedOut;
                // Asked again without typing it again; in a chat that is not
                // on screen the question stays where it is.
                if !self.aside
                    && let Some(asked) = self.steps.chat.pop_if(|said| said.mine)
                {
                    self.question = asked.text;
                    self.attached = std::mem::take(&mut self.asked_with);
                }
                self.save(studio);
                if let Some(said) = eyes_trouble(&error) {
                    self.trouble(said, studio);
                }
                return;
            }
        };
        self.signed_out = false;
        let at = self.steps.chat.len();
        self.steps.say(Said {
            text: reply.answer,
            step: step as usize,
            ..Said::default()
        });
        let mut edits = 0;
        let mut goes_on = None;
        for change in reply.changes {
            let mut asked = Asked {
                change,
                ..Asked::default()
            };
            if self.may(&asked.change) {
                if matches!(asked.change.what, What::Prepare) {
                    goes_on = Some(asked.change.step);
                    asked.standing = Standing::Made;
                } else {
                    self.make(&mut asked, studio);
                }
            }
            edits += usize::from(cuts(asked.change.what) && asked.standing == Standing::Made);
            self.steps.chat[at].changes.push(asked);
        }
        if edits > 0 {
            self.edits = Some((at, edits, studio.committed().clone()));
        }
        self.show_under(at);
        self.save(studio);
        if let Some(step) = goes_on {
            if let Some(step) = step.checked_sub(1).filter(|step| *step < Step::ALL.len()) {
                self.view = step;
            }
            self.prepare(None, studio);
        }
    }

    /// Shows what the step has come to under the message `at`, when that is
    /// what changed it.
    fn show_under(&mut self, at: usize) {
        let step = self.steps.chat[at].step;
        let changed = self.steps.chat[at].changes.iter().any(|asked| {
            asked.standing == Standing::Made
                && match asked.change.what {
                    What::Story => step == Step::Story as usize,
                    What::Storyboard => step == Step::Board as usize,
                    What::Caption => step == Step::Publish as usize,
                    What::Card => self
                        .card_named(&asked.change.name)
                        .is_some_and(|card| card.step == step),
                    _ => false,
                }
        });
        if changed {
            for said in &mut self.steps.chat {
                said.sheet &= said.step != step;
            }
            self.steps.chat[at].sheet = true;
        }
    }

    /// Notes that the cards of `step` are there, with what Claude says to
    /// them.
    pub(super) fn cards_are_there(&mut self, step: Step, said: String) {
        for held in &mut self.steps.chat {
            held.sheet &= held.step != step as usize;
        }
        self.steps.say(Said {
            text: said,
            step: step as usize,
            sheet: true,
            ..Said::default()
        });
    }

    /// After a step was accepted: what the next one begins with, unless it
    /// is begun already.
    pub(super) fn follow(&mut self, studio: &mut Studio) {
        if self.thinking.is_some() {
            return;
        }
        let step = self.viewed();
        let begun = match step {
            Step::Board => !self.steps.board.trim().is_empty(),
            step => self
                .steps
                .cards
                .iter()
                .any(|card| card.step == step as usize),
        };
        if begun {
            return;
        }
        match step {
            Step::Story | Step::Montage => {}
            Step::Board => self.ask(t("make.askBoard"), studio),
            // Which network it is is the person's to say, and the prompts
            // are written for it.
            Step::Video if self.steps.network.is_empty() => {}
            Step::People | Step::Voice | Step::Video => self.prepare(None, studio),
            Step::Publish => {
                if self.steps.caption.trim().is_empty() {
                    self.ask(t("make.askCaption"), studio);
                }
            }
        }
    }

    // ── what it wants changed ──

    /// The card called `name`, whatever its capitals; or the only one whose
    /// name has it in it.
    pub(super) fn card_named(&self, name: &str) -> Option<&Card> {
        let name = name.trim().to_lowercase();
        if name.is_empty() {
            return None;
        }
        let cards = &self.steps.cards;
        if let Some(card) = cards.iter().find(|card| card.name.to_lowercase() == name) {
            return Some(card);
        }
        let mut near = cards
            .iter()
            .filter(|card| card.name.to_lowercase().contains(&name));
        near.next().filter(|_| near.next().is_none())
    }

    /// Whether a change is made without the person being asked again.
    fn may(&self, change: &Change) -> bool {
        // Nothing of the film on screen is touched for one that is not.
        if self.aside
            && (cuts(change.what)
                || matches!(
                    change.what,
                    What::Film | What::Step | What::Prepare | What::Undo
                )
                || change.uses.iter().any(|used| used.reference == "own"))
        {
            return false;
        }
        // There is no film to change.
        if self.free() && change.what != What::Rule {
            return false;
        }
        let open = |step: Step| !self.steps.accepted(step);
        match change.what {
            What::Story => open(Step::Story),
            What::Storyboard => open(Step::Board),
            What::Prepare => {
                let step = Step::at(change.step.saturating_sub(1));
                open(step) && step.has_cards()
            }
            What::Card | What::CardRemove => match self.card_named(&change.name) {
                Some(card) => {
                    open(Step::at(card.step))
                        && matches!(
                            cards::progress(card, &self.jobs()),
                            cards::Progress::Proposed | cards::Progress::Failed(_)
                        )
                }
                None => change.what == What::Card,
            },
            What::Skill | What::Generate | What::Accept | What::Redo => false,
            _ => true,
        }
    }

    /// Makes a change, and notes how it went.
    fn make(&mut self, asked: &mut Asked, studio: &mut Studio) {
        match self.change(&asked.change, studio) {
            Ok(before) => {
                asked.before = before;
                asked.standing = Standing::Made;
            }
            Err(why) => {
                asked.standing = Standing::Failed;
                asked.before = Some(why);
            }
        }
    }

    /// Makes a change; what was there before comes back, or why it could
    /// not be made.
    fn change(&mut self, change: &Change, studio: &mut Studio) -> Result<Option<String>, String> {
        let text = change.text.trim();
        let needed = || {
            if text.is_empty() {
                Err(t("make.nothingWritten"))
            } else {
                Ok(text.to_owned())
            }
        };
        match change.what {
            What::Story => Ok(Some(std::mem::replace(&mut self.steps.story, needed()?))),
            What::Storyboard => Ok(Some(std::mem::replace(&mut self.steps.board, needed()?))),
            What::Caption => Ok(Some(std::mem::replace(&mut self.steps.caption, needed()?))),
            What::Card => self.change_card(change, studio),
            What::CardRemove => {
                let id = self
                    .card_named(&change.name)
                    .map(|card| card.id)
                    .ok_or_else(|| tf("make.noSuchCard", &[&change.name]))?;
                let card = self.take_card(id);
                Ok(card.and_then(|card| serde_json::to_string(&card).ok()))
            }
            What::Rule => {
                let before = self.personal.instruction.clone();
                self.personal.remember(&needed()?);
                self.keep_personal(studio);
                Ok(Some(before))
            }
            What::ProjectRule => {
                let after = with_line(&self.steps.rules, &needed()?);
                Ok(Some(std::mem::replace(&mut self.steps.rules, after)))
            }
            What::Skill => {
                let skills = self.skills.as_ref().ok_or_else(String::new)?;
                let name = change.name.trim();
                if name.is_empty() {
                    return Err(t("make.nothingWritten"));
                }
                let before = skills.read(name);
                let after = skills
                    .changed(name, &change.old, &change.text)
                    .ok_or_else(|| tf("make.notInSkill", &[&name]))?;
                skills
                    .edit(name, &after)
                    .map_err(|error| tf("scene.fileFailed", &[&error]))?;
                self.skill = None;
                Ok(before)
            }
            What::Film => {
                let before =
                    serde_json::json!([self.steps.ratio, self.steps.seconds, self.steps.network]);
                if RATIOS.contains(&text) {
                    self.set_ratio(text, studio);
                }
                if change.seconds >= 1.0 {
                    self.steps.seconds = change.seconds.round() as u32;
                }
                if let Some(at) = network_named(&change.kind) {
                    self.steps.network = VIDEO_MODELS[at].to_owned();
                    self.clip.model = Some(at);
                }
                Ok(Some(before.to_string()))
            }
            What::Step => {
                let step = change
                    .step
                    .checked_sub(1)
                    .filter(|step| *step < Step::ALL.len())
                    .ok_or_else(String::new)?;
                self.view = step;
                Ok(None)
            }
            What::Prepare => {
                let step = change.step.checked_sub(1).ok_or_else(String::new)?;
                self.steps.redo(Step::at(step));
                self.view = step;
                self.prepare(None, studio);
                Ok(None)
            }
            What::Generate => {
                if change.name.trim().is_empty() {
                    if let Some(step) = change.step.checked_sub(1) {
                        self.view = step.min(Step::ALL.len() - 1);
                    }
                    self.approve_all(studio);
                } else {
                    let (id, step) = self
                        .card_named(&change.name)
                        .map(|card| (card.id, card.step))
                        .ok_or_else(|| tf("make.noSuchCard", &[&change.name]))?;
                    self.view = step;
                    self.approve(id);
                    self.save(studio);
                    self.pump(studio);
                }
                Ok(None)
            }
            What::Accept => {
                let step = change.step.checked_sub(1).unwrap_or(self.view);
                self.accept(Step::at(step), studio);
                Ok(None)
            }
            What::Undo => {
                studio.undo();
                Ok(None)
            }
            What::Redo => {
                let part = (change.to > change.from).then_some((change.from, change.to));
                self.redo_piece(part, needed()?, studio);
                Ok(None)
            }
            _ => {
                Self::cut(change, studio)?;
                Ok(None)
            }
        }
    }

    /// One edit of the timeline.
    fn cut(change: &Change, studio: &mut Studio) -> Result<(), String> {
        use crate::doc_view::{dur, end_s, items, parse, start_s, tick};
        if change.what == What::Title {
            let words = change.text.trim();
            if words.is_empty() || change.to <= change.from {
                return Err(t("make.nothingWritten"));
            }
            let len = concat_doc::time::TickLen::new(tick(change.to - change.from).get());
            return Self::edit(
                Command::AddTextClip {
                    start: tick(change.from.max(0.0)),
                    len,
                    lane: None,
                    above: true,
                    offset_y: None,
                    title: Some(Title {
                        content: words.to_owned(),
                        ..Title::default()
                    }),
                },
                studio,
            );
        }
        let gone = || t("make.noSuchClip");
        let item: ItemId = parse(change.name.trim()).ok_or_else(gone)?;
        let (from, to) = items(studio.committed())
            .iter()
            .find(|(id, _)| *id == item)
            .map(|(_, held)| (start_s(held), end_s(held)))
            .ok_or_else(gone)?;
        let command = match change.what {
            What::ClipSplit => {
                if change.from <= from || change.from >= to {
                    return Err(t("make.outsideClip"));
                }
                Command::SplitClips {
                    items: vec![item],
                    at: tick(change.from),
                }
            }
            What::ClipRemove => Command::RemoveClips {
                items: vec![item],
                ripple: false,
            },
            What::ClipMove => Command::MoveClips {
                moves: vec![ClipMove {
                    item,
                    start: tick(change.from.max(0.0)),
                    lane: None,
                }],
            },
            What::ClipVolume => Command::UpdateClip {
                item,
                patch: ItemPatch {
                    volume: Some(change.seconds.clamp(0.0, 4.0)),
                    ..ItemPatch::default()
                },
            },
            What::ClipTrim => {
                if change.to <= change.from {
                    return Err(t("make.outsideClip"));
                }
                let edge = |edge, delta: f64| Command::TrimClip {
                    item,
                    edge,
                    delta: dur(delta),
                    ripple: false,
                };
                Command::Batch {
                    commands: [
                        (Edge::Tail, change.to - to),
                        (Edge::Head, change.from - from),
                    ]
                    .into_iter()
                    .filter(|(_, delta)| delta.abs() > 0.001)
                    .map(|(which, delta)| edge(which, delta))
                    .collect(),
                }
            }
            _ => return Err(gone()),
        };
        Self::edit(command, studio)?;
        studio.request_preview();
        Ok(())
    }

    /// Makes an edit; one that changes nothing is said to, for there is
    /// nothing to take back then.
    fn edit(command: Command, studio: &mut Studio) -> Result<(), String> {
        let before = studio.committed().clone();
        studio.apply(command);
        if *studio.committed() == before {
            return Err(t("make.nothingChanged"));
        }
        Ok(())
    }

    /// A card as Claude wants it: a new one, or one there is with other
    /// words. What was made of it stays in the project, and is not its any
    /// more.
    fn change_card(
        &mut self,
        change: &Change,
        studio: &mut Studio,
    ) -> Result<Option<String>, String> {
        let own = change
            .uses
            .iter()
            .find(|used| used.reference == "own")
            .and_then(|used| {
                self.asked_with
                    .iter()
                    .find(|file| file_name(file) == used.name)
                    .cloned()
            });
        let uses: Vec<_> = change
            .uses
            .iter()
            .filter(|used| used.reference != "own")
            .cloned()
            .collect();
        let text = change.text.trim().to_owned();
        let found = self.card_named(&change.name).map(|card| card.id);
        let (id, before) = if let Some(id) = found {
            let card = self.steps.card(id).ok_or_else(String::new)?;
            let before = serde_json::to_string(card).ok();
            if !text.is_empty() && text != card.text {
                card.text = text;
                card.files.clear();
                card.chosen = 0;
                card.job = None;
                card.approved = false;
            }
            if !uses.is_empty() {
                card.uses = uses;
            }
            if change.seconds >= 1.0 {
                card.seconds = change.seconds.round() as u32;
            }
            card.why.clear();
            if self.editing == Some(id) {
                self.editing = None;
            }
            (id, before)
        } else {
            let step = change.step.checked_sub(1).unwrap_or(self.view);
            if !Step::at(step).has_cards()
                || change.name.trim().is_empty()
                || text.is_empty() && own.is_none()
            {
                return Err(tf("make.noSuchCard", &[&change.name]));
            }
            let id = self.steps.add(
                step,
                Card {
                    name: change.name.trim().to_owned(),
                    kind: change.kind.trim().to_owned(),
                    text,
                    seconds: change.seconds.max(0.0).round() as u32,
                    uses,
                    ..Card::default()
                },
            );
            (id, None)
        };
        if let Some(own) = own {
            self.own_file(id, &own, studio);
        }
        Ok(before)
    }

    /// The person's word on a change: make it, take it back, or leave it.
    pub(super) fn press_change(
        &mut self,
        act: MakeAct,
        said: usize,
        index: usize,
        studio: &mut Studio,
    ) {
        let Some(mut asked) = self
            .steps
            .chat
            .get(said)
            .and_then(|said| said.changes.get(index))
            .cloned()
        else {
            return;
        };
        match (act, asked.standing) {
            (MakeAct::ChangeApply, Standing::Offered | Standing::Undone) => {
                self.make(&mut asked, studio);
            }
            (MakeAct::ChangeLeave, Standing::Offered) => asked.standing = Standing::Undone,
            // Nothing else can be asked while Claude answers.
            (MakeAct::ChangeAnew, _) if self.thinking.is_some() => return,
            (MakeAct::ChangeAnew, Standing::Offered) => asked.standing = Standing::Undone,
            (MakeAct::ChangeUndo, Standing::Made) if cuts(asked.change.what) => {
                self.undo_edits(said, studio);
                return;
            }
            (MakeAct::ChangeUndo, Standing::Made) => {
                if let Err(why) = self.undo(&asked, studio) {
                    self.trouble(why, studio);
                    return;
                }
                asked.standing = Standing::Undone;
            }
            _ => return,
        }
        if let Some(held) = self
            .steps
            .chat
            .get_mut(said)
            .and_then(|said| said.changes.get_mut(index))
        {
            *held = asked;
        }
        self.save(studio);
        if act == MakeAct::ChangeAnew {
            self.ask(t("talk.another"), studio);
        }
    }

    /// Takes back every edit the message `at` made to the timeline, unless
    /// something else was edited since.
    fn undo_edits(&mut self, at: usize, studio: &mut Studio) {
        let now = self
            .edits
            .take_if(|(said, _, after)| *said == at && *after == *studio.committed());
        let Some((_, count, _)) = now else {
            self.trouble(t("make.editedSince"), studio);
            return;
        };
        for _ in 0..count {
            studio.undo();
        }
        for asked in &mut self.steps.chat[at].changes {
            if cuts(asked.change.what) && asked.standing == Standing::Made {
                asked.standing = Standing::Undone;
            }
        }
        self.save(studio);
    }

    /// Puts back what `asked` changed.
    fn undo(&mut self, asked: &Asked, studio: &mut Studio) -> Result<(), String> {
        let change = &asked.change;
        let before = asked.before.clone();
        match change.what {
            What::Story => self.steps.story = before.unwrap_or_default(),
            What::Storyboard => self.steps.board = before.unwrap_or_default(),
            What::Caption => self.steps.caption = before.unwrap_or_default(),
            What::ProjectRule => self.steps.rules = before.unwrap_or_default(),
            What::Rule => {
                self.personal.instruction = before.unwrap_or_default();
                self.keep_personal(studio);
            }
            What::Skill => {
                let skills = self.skills.as_ref().ok_or_else(String::new)?;
                match before {
                    Some(text) => skills.edit(&change.name, &text),
                    None => skills.remove(&change.name),
                }
                .map_err(|error| tf("scene.fileFailed", &[&error]))?;
                self.skill = None;
            }
            What::Film => {
                let (ratio, seconds, network) = before
                    .and_then(|text| serde_json::from_str::<(String, u32, String)>(&text).ok())
                    .ok_or_else(String::new)?;
                self.steps.ratio = ratio;
                self.steps.seconds = seconds;
                self.steps.network = network;
                self.clip.model = self.network();
            }
            What::Card | What::CardRemove => {
                let id = self.card_named(&change.name).map(|card| card.id);
                match before.and_then(|text| serde_json::from_str::<Card>(&text).ok()) {
                    Some(card) => match self.steps.card(card.id) {
                        Some(held) => *held = card,
                        None => {
                            self.steps.add(card.step, card);
                        }
                    },
                    None => {
                        self.take_card(id.ok_or_else(String::new)?);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_network_is_known_by_part_of_its_name() {
        assert_eq!(network_named("happywan"), Some(0));
        assert_eq!(
            network_named("Dreamina Seedance 2.5").map(|at| VIDEO_MODELS[at]),
            Some("Dreamina Seedance 2.5")
        );
        assert_eq!(
            network_named("Seedance 2.5 flash").map(|at| VIDEO_MODELS[at]),
            Some("Dreamina Seedance 2.5 Flash")
        );
        assert_eq!(network_named(""), None);
        assert_eq!(network_named("another"), None);
    }

    #[test]
    fn what_was_accepted_or_costs_waits_for_the_person() {
        let mut pane = MakePane {
            project: Some(PathBuf::from("film")),
            ..MakePane::default()
        };
        let change = |what, name: &str| Change {
            what,
            name: name.to_owned(),
            step: 2,
            ..Change::default()
        };
        pane.steps.add(
            1,
            Card {
                name: "Mila".into(),
                ..Card::default()
            },
        );
        assert!(pane.may(&change(What::Story, "")));
        assert!(pane.may(&change(What::Card, "mila")));
        assert!(!pane.may(&change(What::Generate, "")));
        assert!(!pane.may(&change(What::Accept, "")));
        assert!(!pane.may(&change(What::Skill, "scenario")));
        // For a chat that is not on screen nothing of the timeline is cut.
        assert!(pane.may(&change(What::ClipRemove, "1")));
        pane.aside = true;
        assert!(!pane.may(&change(What::ClipRemove, "1")));
        assert!(pane.may(&change(What::Story, "")));
        pane.aside = false;
        pane.steps.accept(Step::Story);
        assert!(!pane.may(&change(What::Story, "")));
        pane.steps.accept(Step::People);
        assert!(!pane.may(&change(What::Card, "Mila")));
        assert!(!pane.may(&change(What::Prepare, "")));
        // One that is made is not thrown away unasked.
        pane.steps.redo(Step::People);
        pane.steps.cards[0].files.push(PathBuf::from("a.png"));
        assert!(!pane.may(&change(What::Card, "Mila")));
    }

    #[test]
    fn a_card_is_found_by_a_part_only_one_has() {
        let mut pane = MakePane::default();
        for name in ["Mila", "1 Mila", "Kitchen at night"] {
            pane.steps.add(
                1,
                Card {
                    name: name.into(),
                    ..Card::default()
                },
            );
        }
        let found = |name| pane.card_named(name).map(|card| card.name.clone());
        assert_eq!(found("mila").as_deref(), Some("Mila"));
        assert_eq!(found("kitchen").as_deref(), Some("Kitchen at night"));
        assert_eq!(found("il"), None);
        assert_eq!(found(" "), None);
    }
}
