// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Chats beside the one on screen: those of other projects, where Claude may
//! still be writing, and those that belong to no film.
//!
//! A chat that belongs to no film is kept the way a project's is, in a
//! folder of its own, and goes through the same questions and answers.

use super::*;
use crate::panes::start::StartMsg;
use concat_host::eyes::What;
use concat_host::steps::{Standing, clock, now};
use std::time::{Duration, Instant, SystemTime};

/// A question that is out while its chat is not on screen.
pub(super) struct Away {
    folder: PathBuf,
    run: u64,
    cancel: Arc<AtomicBool>,
    since: Instant,
    live: String,
    preparing: bool,
    asked_with: Vec<PathBuf>,
}

/// What a list says of a chat.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Glimpse {
    /// The step its film is at.
    pub step: Option<Step>,
    /// What it is about: the first thing the person said.
    pub title: String,
    /// What was said last, in a line, and whether the person said it.
    pub last: String,
    pub mine: bool,
    /// When, in seconds since 1970; 0 when it is not known.
    pub at: u64,
    pub unread: bool,
    /// How many of its clips are there, and of how many.
    pub clips: (usize, usize),
    /// A picture of it: of its first clip's hero, or whatever there is.
    pub picture: PathBuf,
}

/// The first `most` letters of `text`, in one line without its marks.
pub(super) fn line(text: &str, most: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().take(60).collect();
    let plain = words.join(" ").replace(['*', '#', '`'], "");
    let plain = plain.trim();
    let mut short: String = plain.chars().take(most).collect();
    if short.len() < plain.len() {
        short.truncate(short.trim_end().len());
        short.push('…');
    }
    short
}

impl Glimpse {
    fn of(steps: &Steps) -> Glimpse {
        let last = steps.chat.iter().rev().find(|said| !said.trouble);
        let first = steps.chat.iter().find(|said| said.mine);
        Glimpse {
            step: Some(steps.current()),
            title: first.map(|said| line(&said.text, 48)).unwrap_or_default(),
            last: last
                .map(|said| match &said.brief {
                    Some(brief) => brief.title.clone(),
                    None => line(&said.text, 90),
                })
                .unwrap_or_default(),
            mine: last.is_some_and(|said| said.mine),
            at: last.map_or(0, |said| said.at),
            unread: steps.unread,
            clips: {
                let clips = || {
                    let clip = |card: &&Card| card.step == Step::Video as usize;
                    steps.cards.iter().filter(clip)
                };
                let there = clips().filter(|card| !card.files.is_empty());
                (there.count(), clips().count())
            },
            picture: steps
                .cards
                .iter()
                .filter(|card| card.step == Step::People as usize)
                .find_map(Card::file)
                .cloned()
                .unwrap_or_default(),
        }
    }
}

/// When something was said, as a list shows it: the time today, and the day
/// before that.
pub fn moment(at: u64) -> String {
    if at == 0 {
        return String::new();
    }
    let (day, time) = clock(at);
    if day == clock(now()).0 {
        time
    } else if day == clock(now() - 86_400).0 {
        t("format.yesterday")
    } else {
        show::short_day(&day)
    }
}

/// The same over what was said: the time with it on any day.
pub(super) fn said_at(at: u64) -> String {
    if at == 0 {
        return String::new();
    }
    let (day, time) = clock(at);
    if day == clock(now()).0 {
        time
    } else {
        format!("{}, {time}", moment(at))
    }
}

/// What was read of a folder: when it was looked at, the file's time then,
/// and what it said.
type Seen = HashMap<PathBuf, (Instant, Option<SystemTime>, Option<Glimpse>)>;

thread_local! {
    // The lists ask at every key; a file is read when it is another one.
    static SEEN: RefCell<Seen> = RefCell::default();
}

/// What the list says of the chat in `folder`.
fn glimpse(folder: &Path) -> Option<Glimpse> {
    SEEN.with_borrow_mut(|seen| {
        let held = seen.get(folder);
        if let Some((looked, _, said)) = held
            && looked.elapsed() < Duration::from_millis(700)
        {
            return said.clone();
        }
        let written = std::fs::metadata(folder.join("tarvelo.json"))
            .and_then(|file| file.modified())
            .ok();
        let said = match held {
            Some((_, before, said)) if *before == written => said.clone(),
            _ => written
                .and_then(|_| Steps::open(folder).ok())
                .map(|steps| Glimpse::of(&steps)),
        };
        seen.insert(folder.to_owned(), (Instant::now(), written, said.clone()));
        said
    })
}

fn look_again(folder: &Path) {
    SEEN.with_borrow_mut(|seen| seen.remove(folder));
}

impl MakePane {
    /// Where the chat on screen is kept: the open project's folder, or that
    /// of the chat that belongs to none.
    pub(super) fn place(&self) -> Option<&PathBuf> {
        self.project.as_ref().or(self.talk.as_ref())
    }

    /// Whether the chat on screen belongs to no film.
    pub(super) fn free(&self) -> bool {
        self.project.is_none()
    }

    /// The number of a question that goes out.
    pub(super) fn next_run(&mut self) -> u64 {
        self.runs += 1;
        self.run = self.runs;
        self.run
    }

    // ── leaving a chat and coming back ──

    /// Lets the chat on screen go; a question that is out goes on.
    pub(super) fn leave_chat(&mut self) {
        let place = self.place().cloned();
        let cancel = self.thinking.take();
        if let Some(folder) = place {
            if let Some(cancel) = cancel {
                self.away.push(Away {
                    folder: folder.clone(),
                    run: self.run,
                    cancel,
                    since: self.since.unwrap_or_else(Instant::now),
                    live: std::mem::take(&mut self.live),
                    preparing: self.preparing,
                    asked_with: std::mem::take(&mut self.asked_with),
                });
            }
            let draft = std::mem::take(&mut self.question);
            if !draft.trim().is_empty() {
                self.drafts.insert(folder.clone(), draft);
            }
            look_again(&folder);
        }
        self.next_run();
        self.preparing = false;
        self.live.clear();
        self.question.clear();
        self.attached.clear();
        self.asked_with.clear();
        self.edits = None;
        self.picking = false;
        self.skill_query.clear();
    }

    /// Takes up the chat that is on screen now: what was typed into it, and
    /// the question that is still out.
    pub(super) fn return_to_chat(&mut self) {
        let Some(folder) = self.place().cloned() else {
            return;
        };
        self.question = self.drafts.remove(&folder).unwrap_or_default();
        if let Some(at) = self.away.iter().position(|away| away.folder == folder) {
            let away = self.away.remove(at);
            self.run = away.run;
            self.thinking = Some(away.cancel);
            self.since = Some(away.since);
            self.live = away.live;
            self.preparing = away.preparing;
            self.asked_with = away.asked_with;
        }
        if self.steps.unread {
            self.steps.unread = false;
            if let Err(error) = self.steps.save(&folder) {
                log::warn!("make: {error}");
            }
        }
        look_again(&folder);
    }

    /// The answer so far, for a chat that is not on screen.
    pub(super) fn live_away(&mut self, run: u64, text: String) {
        if let Some(away) = self.away.iter_mut().find(|away| away.run == run) {
            away.live = text;
        }
    }

    /// Has `work` done in the chat the question `run` was asked in, as
    /// though it were on screen, and the chat on screen left as it is.
    pub(super) fn beside(
        &mut self,
        run: u64,
        studio: &mut Studio,
        work: impl FnOnce(&mut Self, &mut Studio),
    ) {
        let Some(at) = self.away.iter().position(|away| away.run == run) else {
            return;
        };
        let away = self.away.remove(at);
        if !away.folder.is_dir() {
            return;
        }
        let steps = match Steps::open(&away.folder) {
            Ok(steps) => steps,
            Err(error) => {
                // Not written over: what is in it cannot be read.
                studio.notify(&tf("scene.fileFailed", &[&error]), true);
                return;
            }
        };
        let free = away.folder.starts_with(&self.talks);
        let (project, talk) = if free {
            (None, Some(away.folder.clone()))
        } else {
            (Some(away.folder.clone()), None)
        };
        let project = std::mem::replace(&mut self.project, project);
        let talk = std::mem::replace(&mut self.talk, talk);
        let steps = std::mem::replace(&mut self.steps, steps);
        let live = std::mem::replace(&mut self.live, away.live);
        let asked_with = std::mem::replace(&mut self.asked_with, away.asked_with);
        let thinking = self.thinking.take();
        let preparing = std::mem::replace(&mut self.preparing, away.preparing);
        let attached = std::mem::take(&mut self.attached);
        let question = std::mem::take(&mut self.question);
        let editing = self.editing.take();
        let edits = self.edits.take();
        let view = self.view;
        self.view = self.steps.current() as usize;
        self.aside = true;

        work(self, studio);
        self.steps.unread = true;
        self.save(studio);

        self.aside = false;
        self.project = project;
        self.talk = talk;
        self.steps = steps;
        self.live = live;
        self.asked_with = asked_with;
        self.thinking = thinking;
        self.preparing = preparing;
        self.attached = attached;
        self.question = question;
        self.editing = editing;
        self.edits = edits;
        self.view = view;
        look_again(&away.folder);
        let name = if free {
            t("talk.title")
        } else {
            file_name(&away.folder)
        };
        let said = tf("talk.answered", &[&name]);
        studio.notify(&said, false);
        notice::show(&t("make.title"), &said);
    }

    /// Whether Claude is writing in the chat kept in `folder`.
    pub fn writing_in(&self, folder: &Path) -> bool {
        self.thinking.is_some() && self.place().is_some_and(|place| place == folder)
            || self.away.iter().any(|away| away.folder == folder)
    }

    /// What the list of projects says of the one in `folder`.
    pub fn glimpse_of(&self, folder: &Path) -> Glimpse {
        if self.place().is_some_and(|place| place == folder) {
            return Glimpse::of(&self.steps);
        }
        glimpse(folder).unwrap_or_default()
    }

    /// Whether `folder` is the project that is open.
    pub fn is_open(&self, folder: &Path) -> bool {
        self.project.as_deref() == Some(folder)
    }

    /// The film worked on last, while none is open.
    pub(super) fn left(&self) -> Option<&PathBuf> {
        self.last
            .as_ref()
            .filter(|folder| self.project.is_none() && folder.is_dir())
    }

    // ── the chats that belong to no film ──

    /// Those there are, the newest first.
    pub(super) fn talks(&self) -> Vec<(PathBuf, Glimpse)> {
        let mut found: Vec<(PathBuf, Glimpse)> = std::fs::read_dir(&self.talks)
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|folder| folder.is_dir())
            .map(|folder| {
                let said = self.glimpse_of(&folder);
                (folder, said)
            })
            .filter(|(_, said)| !said.title.is_empty())
            .collect();
        found.sort_by_key(|(_, said)| std::cmp::Reverse(said.at));
        found
    }

    /// Puts the chat in `folder` on screen; a new one without.
    pub(super) fn show_talk(&mut self, folder: Option<PathBuf>, studio: &mut Studio) {
        if self.project.is_some() {
            return;
        }
        if folder.is_some() && folder == self.talk {
            return;
        }
        self.leave_chat();
        self.steps = Steps::default();
        self.view = 0;
        self.talk = None;
        let folder = folder.unwrap_or_else(|| {
            let mut number = now();
            while self.talks.join(number.to_string()).exists() {
                number += 1;
            }
            self.talks.join(number.to_string())
        });
        match Steps::open(&folder) {
            Ok(steps) => {
                self.steps = steps;
                self.talk = Some(folder);
                self.return_to_chat();
            }
            Err(error) => studio.notify(&tf("scene.fileFailed", &[&error]), true),
        }
    }

    /// The launch screen is there again: the chat it showed before.
    pub(super) fn resume_talk(&mut self) {
        let newest = || Some(self.talks().into_iter().next()?.0);
        let folder = self
            .talk
            .clone()
            .or_else(|| self.talking.then(newest).flatten());
        self.talk = None;
        let Some(folder) = folder else {
            return;
        };
        if let Ok(steps) = Steps::open(&folder) {
            self.steps = steps;
            self.talk = Some(folder);
            self.return_to_chat();
        }
    }

    /// Throws the chat in `folder` away, and what Claude is still to answer
    /// in it. The newest of the others takes its place on screen.
    fn drop_talk(&mut self, folder: &Path) -> std::io::Result<()> {
        // Nothing but a chat of ours.
        if folder.parent() != Some(self.talks.as_path()) {
            return Ok(());
        }
        let shown = self.project.is_none() && self.talk.as_deref() == Some(folder);
        if shown {
            self.leave_chat();
            self.steps = Steps::default();
            self.view = 0;
            self.talk = None;
        }
        self.away.retain(|away| {
            let its = away.folder == folder;
            if its {
                away.cancel
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            !its
        });
        self.drafts.remove(folder);
        let gone = match std::fs::remove_dir_all(folder) {
            // One nothing was said in yet was never written.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        };
        look_again(folder);
        if shown {
            self.resume_talk();
        }
        gone
    }

    pub(super) fn press_talk(&mut self, act: MakeAct, at: usize, studio: &mut Studio) {
        match act {
            MakeAct::TalkShow => {
                self.talking = true;
                self.mine.open = false;
                if self.talk.is_none() {
                    let newest = self.talks().into_iter().next().map(|(folder, _)| folder);
                    self.show_talk(newest, studio);
                }
            }
            MakeAct::TalkLeave => {
                self.talking = false;
                self.mine.open = false;
                self.dropping = None;
            }
            MakeAct::BackToFilm => {
                if let Some(folder) = self.left().cloned() {
                    studio.handle(Msg::Start(StartMsg::OpenRecent(
                        folder.to_string_lossy().into_owned(),
                    )));
                }
            }
            MakeAct::TalkNew => {
                self.talking = true;
                // An empty one is new already.
                if self.talk.is_none() || !self.steps.chat.is_empty() {
                    let chosen = std::mem::take(&mut self.steps.skills);
                    self.show_talk(None, studio);
                    // What one works with stays at hand.
                    self.steps.skills = chosen;
                }
            }
            MakeAct::TalkOpen => {
                let found = self.talks().into_iter().nth(at);
                if let Some((folder, _)) = found {
                    self.show_talk(Some(folder), studio);
                }
            }
            // By its folder: the list may move while it is asked.
            MakeAct::TalkAsk => {
                self.dropping = self.talks().into_iter().nth(at).map(|(folder, _)| folder);
            }
            MakeAct::TalkKeep => self.dropping = None,
            MakeAct::TalkDrop => {
                if let Some(folder) = self.dropping.take()
                    && let Err(error) = self.drop_talk(&folder)
                {
                    studio.notify(&tf("scene.fileFailed", &[&error]), true);
                }
            }
            MakeAct::SkillsPick => {
                self.picking = !self.picking;
                self.skill_query.clear();
            }
            MakeAct::SkillTick => {
                let Some(name) = self.names_found().into_iter().nth(at) else {
                    return;
                };
                let chosen = &mut self.steps.skills;
                match chosen.iter().position(|held| *held == name) {
                    Some(at) => drop(chosen.remove(at)),
                    None => chosen.push(name),
                }
                self.keep_skills(studio);
            }
            MakeAct::SkillDrop if at < self.steps.skills.len() => {
                self.steps.skills.remove(at);
                self.keep_skills(studio);
            }
            MakeAct::SkillsClear => {
                self.steps.skills.clear();
                self.keep_skills(studio);
            }
            MakeAct::SkillWhole => {
                let Some(name) = self.skill_about() else {
                    return;
                };
                self.show_skill(&name);
                self.press_settings(MakeAct::OpenRules, 0, studio);
            }
            MakeAct::SkillBack => {
                let (Some(skills), Some(name)) = (self.skills.clone(), self.skill_about()) else {
                    return;
                };
                let Some(text) = skills.earlier(&name) else {
                    return;
                };
                match skills.edit(&name, &text) {
                    Ok(()) => {
                        self.skill = None;
                        studio.notify(&tf("talk.skillBack", &[&name]), false);
                    }
                    Err(error) => studio.notify(&tf("scene.fileFailed", &[&error]), true),
                }
            }
            _ => {}
        }
    }

    // ── skills for the chat ──

    /// A chat nothing was said in yet has no file to keep them in.
    pub(super) fn keep_skills(&mut self, studio: &mut Studio) {
        if !(self.free() && self.steps.chat.is_empty()) {
            self.save(studio);
        }
    }

    /// The names of the skills that go with what is typed into the search.
    pub(super) fn names_found(&self) -> Vec<String> {
        let wanted = self.skill_query.trim().to_lowercase();
        let Some(skills) = &self.skills else {
            return Vec::new();
        };
        let mut names = skills.names();
        if !wanted.is_empty() {
            let notes = skills.notes();
            names.retain(|name| {
                name.to_lowercase().contains(&wanted)
                    || notes
                        .get(name)
                        .is_some_and(|note| note.to_lowercase().contains(&wanted))
            });
        }
        names
    }

    /// The skill the chat is about: the one changed last, or the only one
    /// chosen.
    pub(super) fn skill_about(&self) -> Option<String> {
        let names = self.skills.as_ref()?.names();
        self.steps
            .chat
            .iter()
            .rev()
            .flat_map(|said| said.changes.iter().rev())
            .find(|asked| asked.change.what == What::Skill && asked.standing == Standing::Made)
            .map(|asked| asked.change.name.trim().to_owned())
            .or_else(|| match self.steps.skills.as_slice() {
                [only] => Some(only.clone()),
                _ => None,
            })
            .filter(|name| names.contains(name))
    }

    /// Has the settings show the skill `name`.
    fn show_skill(&mut self, name: &str) {
        let Some(skills) = &self.skills else { return };
        if let Some(at) = skills.names().iter().position(|held| held == name) {
            self.skill = Some(at);
            self.skill_text = skills.read(name).unwrap_or_default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_short_and_without_marks() {
        assert_eq!(line("## Hallo\n**du** da", 90), "Hallo du da");
        assert_eq!(line("eins zwei drei", 9), "eins zwei…");
        assert_eq!(line("", 9), "");
    }

    #[test]
    fn a_chat_goes_with_its_question_and_the_others_stay() {
        let talks = std::env::temp_dir().join(format!("tarvelo-talks-{}", std::process::id()));
        let (one, two) = (talks.join("1"), talks.join("2"));
        for folder in [&one, &two] {
            std::fs::create_dir_all(folder).expect("a folder");
            Steps::default().save(folder).expect("a chat");
        }
        let mut pane = MakePane {
            talks: talks.clone(),
            talk: Some(one.clone()),
            talking: true,
            ..MakePane::default()
        };
        pane.next_run();
        let cancel: Arc<AtomicBool> = Arc::default();
        pane.thinking = Some(Arc::clone(&cancel));
        pane.drop_talk(&one).expect("gone");
        assert!(!one.exists() && two.is_dir());
        assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
        assert!(pane.talk.is_none() && pane.away.is_empty() && pane.thinking.is_none());
        // What is no chat of ours is left alone.
        pane.drop_talk(&talks).expect("nothing");
        pane.drop_talk(&two.join("inside")).expect("nothing");
        assert!(two.is_dir());
        // One that is there no more is no trouble.
        pane.drop_talk(&one).expect("nothing");
        std::fs::remove_dir_all(&talks).expect("tidied");
    }

    #[test]
    fn a_question_goes_on_while_another_chat_is_on_screen() {
        // Neither is there: nothing is written for what is only looked at.
        let folder = std::env::temp_dir().join("tarvelo-no-such-folder");
        let (film, other) = (folder.join("film"), folder.join("other"));
        let mut pane = MakePane {
            project: Some(film.clone()),
            ..MakePane::default()
        };
        let run = pane.next_run();
        pane.thinking = Some(Arc::default());
        pane.question = "typed".to_owned();
        pane.leave_chat();
        assert!(pane.thinking.is_none() && pane.question.is_empty());
        assert!(pane.writing_in(&film) && !pane.writing_in(&other));

        pane.project = Some(other.clone());
        pane.return_to_chat();
        assert!(pane.thinking.is_none());
        let newer = pane.next_run();
        assert!(newer > run);
        pane.live_away(run, "so far".to_owned());

        pane.leave_chat();
        pane.project = Some(film);
        pane.return_to_chat();
        assert_eq!(pane.run, run);
        assert_eq!(
            (pane.live.as_str(), pane.question.as_str()),
            ("so far", "typed")
        );
        assert!(pane.thinking.is_some() && pane.away.is_empty());
        // The next question has a number of its own all the same.
        assert!(pane.next_run() > newer);
    }
}
