// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The steps from an idea to a finished clip, kept with the project.
//!
//! The next step opens when the one before it is accepted, and what is
//! accepted is not touched until the person takes it up again. The file is
//! one of its own beside the project's, so a project opens in Concat too.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::eyes::Change;

const FILE: &str = "tarvelo.json";

/// How the file is written now: 1 is the seven steps, 0 the five there
/// were before.
const VERSION: u32 = 1;

/// The steps, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The story and its words.
    Story,
    /// The people and the places, in pictures.
    People,
    /// The parts and shots.
    Board,
    /// The voices.
    Voice,
    /// The clips.
    Video,
    /// The cut.
    Montage,
    /// The cover, the description, and out into the world.
    Publish,
}

impl Step {
    /// All of them.
    pub const ALL: [Step; 7] = [
        Step::Story,
        Step::People,
        Step::Board,
        Step::Voice,
        Step::Video,
        Step::Montage,
        Step::Publish,
    ];

    /// The step counted `at` from zero; the last beyond that.
    pub fn at(at: usize) -> Step {
        Step::ALL[at.min(Step::ALL.len() - 1)]
    }

    /// Whether Claude writes cards for it, rather than a text.
    pub fn has_cards(self) -> bool {
        matches!(
            self,
            Step::People | Step::Voice | Step::Video | Step::Publish
        )
    }
}

/// Where a change of the chat stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Standing {
    /// The person is asked.
    #[default]
    Offered,
    /// It is made.
    Made,
    /// It was made and taken back.
    Undone,
    /// It could not be made.
    Failed,
}

/// A change Claude asked for, and what became of it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Asked {
    /// What it asked for.
    pub change: Change,
    /// Where it stands.
    #[serde(default)]
    pub standing: Standing,
    /// What was there before, for a text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
}

/// One thing said in the chat.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Said {
    /// The person said it; otherwise Claude did.
    pub mine: bool,
    /// The words.
    pub text: String,
    /// A text Claude wrote to be used, if it did. What changes now goes
    /// into `changes`; this is read from older projects.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub draft: String,
    /// The step it was said in.
    #[serde(default)]
    pub step: usize,
    /// What it changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<Asked>,
    /// What its step has come to is shown under it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sheet: bool,
    /// Something went wrong, rather than being said.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub trouble: bool,
    /// When it was said, in seconds since 1970; 0 in older projects.
    #[serde(default, skip_serializing_if = "nothing")]
    pub at: u64,
    /// What a long text is shown as until it is unfolded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<Brief>,
}

/// A long text in short: a clip taken apart, that a film is to be made like.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Brief {
    /// What it is.
    pub title: String,
    /// What is in it.
    pub note: String,
    /// What it looks like.
    #[serde(default)]
    pub picture: PathBuf,
}

fn nothing(number: &u64) -> bool {
    *number == 0
}

/// What the clock on the wall showed `at` seconds after 1970, as
/// `"2026-12-28"` and `"14:42"`.
pub fn clock(at: u64) -> (String, String) {
    let away = seconds_east(at);
    let local = at.saturating_add_signed(away);
    let minutes = local / 60;
    (
        crate::trends::day((local / 86_400) as i64),
        format!("{}:{:02}", minutes / 60 % 24, minutes % 60),
    )
}

/// How far the clock here is ahead of Greenwich's.
#[cfg(unix)]
fn seconds_east(at: u64) -> i64 {
    let at = at as libc::time_t;
    // SAFETY: all of `tm` may be zero, and both pointers are to values that
    // live through the call.
    unsafe {
        let mut here: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&at, &mut here).is_null() {
            return 0;
        }
        here.tm_gmtoff
    }
}

#[cfg(not(unix))]
fn seconds_east(_: u64) -> i64 {
    0
}

/// Now, as [`Said::at`] counts.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// A file of another card that a card's text refers to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Use {
    /// How the text calls it: `@Image1`.
    pub reference: String,
    /// The card it is from, by its name.
    pub name: String,
}

/// One thing a step needs, prepared by Claude for the person to approve: a
/// picture, a voice's lines, a clip.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    /// Its number, never used twice in a project.
    pub id: u64,
    /// The step it is of, as [`Step`] counts them.
    pub step: usize,
    /// What it is called; the others refer to it by this.
    pub name: String,
    /// Of a picture, what it is: `character`, `location`, `master`, `cover`
    /// or `other`. Of a voice, whose it is.
    #[serde(default)]
    pub kind: String,
    /// The prompt, or the words to speak.
    pub text: String,
    /// A clip's length.
    #[serde(default)]
    pub seconds: u32,
    /// The files its text refers to.
    #[serde(default)]
    pub uses: Vec<Use>,
    /// Its order on the queue, once it is on it.
    #[serde(default)]
    pub job: Option<u64>,
    /// What was made for it, or chosen by the person.
    #[serde(default)]
    pub files: Vec<PathBuf>,
    /// Which of them is taken.
    #[serde(default)]
    pub chosen: usize,
    /// The file the person looked at or listened to and accepted: a new one
    /// in its place is not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<PathBuf>,
    /// The person approved it, and it has not been started yet. Not kept:
    /// nothing starts by itself when a project is opened.
    #[serde(skip)]
    pub approved: bool,
    /// Why it came to nothing the last time.
    #[serde(skip)]
    pub why: String,
}

impl Card {
    /// The file taken.
    pub fn file(&self) -> Option<&PathBuf> {
        self.files.get(self.chosen).or(self.files.first())
    }

    /// Whether the person accepted what is there now.
    pub fn taken(&self) -> bool {
        self.kept.is_some() && self.kept.as_ref() == self.file()
    }
}

/// How far a project is, and what was said about it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Steps {
    /// How the file is written.
    #[serde(default)]
    version: u32,
    /// How many are accepted.
    #[serde(default)]
    accepted: usize,
    /// The story.
    #[serde(default)]
    pub story: String,
    /// The storyboard.
    #[serde(default)]
    pub board: String,
    /// The description it is published with.
    #[serde(default)]
    pub caption: String,
    /// The film's shape, "9:16"; empty until it is settled.
    #[serde(default)]
    pub ratio: String,
    /// How long the film is to be, in seconds; 0 until it is settled.
    #[serde(default)]
    pub seconds: u32,
    /// The network its clips are made with; empty until it is settled.
    #[serde(default)]
    pub network: String,
    /// The person's instruction for this project alone.
    #[serde(default)]
    pub rules: String,
    /// The set of skills it is made with.
    #[serde(default)]
    pub set: String,
    /// The file of rules Claude follows in this project.
    #[serde(default)]
    pub skill: Option<PathBuf>,
    /// The chat.
    #[serde(default)]
    pub chat: Vec<Said>,
    /// What the steps need, in their order.
    #[serde(default)]
    pub cards: Vec<Card>,
    /// The number of the newest card.
    #[serde(default)]
    last: u64,
    /// Who is spoken by which voice, both by name.
    #[serde(default)]
    pub casting: BTreeMap<String, String>,
    /// The skills the person chose for the chat, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    /// Claude answered while the person was elsewhere.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unread: bool,
    /// The whole film, each time it was exported, the newest last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub films: Vec<PathBuf>,
    /// What was sent out to be seen by everybody: it is not sent a second
    /// time without a word.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub published: Vec<PathBuf>,
}

impl Steps {
    /// Those of the project in `folder`; new ones where it has none yet.
    pub fn open(folder: &Path) -> Result<Steps, String> {
        let path = folder.join(FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let mut steps: Steps = serde_json::from_str(&text)
                    .map_err(|error: serde_json::Error| format!("{FILE}: {error}"))?;
                steps.renew();
                Ok(steps)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Steps::default()),
            Err(error) => Err(format!("{FILE}: {error}")),
        }
    }

    /// Adds to the chat, with the time it is.
    pub fn say(&mut self, said: Said) {
        self.chat.push(Said { at: now(), ..said });
    }

    /// Takes over what was kept when there were five steps: between the
    /// pictures and the voices is the storyboard now, and after the cut the
    /// publishing.
    fn renew(&mut self) {
        if self.version >= VERSION {
            return;
        }
        let now = |step: usize| if step < 2 { step } else { step + 1 };
        // Past the pictures it had no storyboard, and did without.
        self.accepted = now(self.accepted);
        for card in &mut self.cards {
            card.step = now(card.step);
        }
        let current = self.current() as usize;
        for said in &mut self.chat {
            said.step = current;
        }
        self.version = VERSION;
    }

    /// Writes them into the project in `folder`, whole or not at all.
    pub fn save(&self, folder: &Path) -> Result<(), String> {
        let aside = folder.join(".tarvelo.json.new");
        let kept = Steps {
            version: VERSION,
            ..self.clone()
        };
        serde_json::to_string_pretty(&kept)
            .map_err(std::io::Error::other)
            .and_then(|text| std::fs::write(&aside, text))
            .and_then(|()| std::fs::rename(&aside, folder.join(FILE)))
            .map_err(|error| format!("{FILE}: {error}"))
    }

    /// The step being worked on; the last when all are accepted.
    pub fn current(&self) -> Step {
        Step::at(self.accepted)
    }

    /// Whether `step` is accepted.
    pub fn accepted(&self, step: Step) -> bool {
        (step as usize) < self.accepted
    }

    /// Whether `step` can be worked on: it is its turn, and it is not
    /// accepted yet.
    pub fn open_to(&self, step: Step) -> bool {
        step as usize == self.accepted
    }

    /// Accepts `step`, when it is its turn.
    pub fn accept(&mut self, step: Step) {
        if self.open_to(step) {
            self.accepted += 1;
        }
    }

    /// Puts what Claude prepared for `step` in the place of what is there
    /// for it. What is made or being made stays, and is not prepared a
    /// second time; `working` says which orders still are.
    pub fn prepare(&mut self, step: Step, cards: Vec<Card>, working: &dyn Fn(u64) -> bool) {
        let step = step as usize;
        self.cards.retain(|card| {
            card.step != step || !card.files.is_empty() || card.job.is_some_and(working)
        });
        for card in cards {
            let same = |held: &Card| {
                held.step == step && held.name.trim().eq_ignore_ascii_case(card.name.trim())
            };
            if !self.cards.iter().any(same) {
                self.add(step, card);
            }
        }
        self.cards.sort_by_key(|card| card.step);
    }

    /// Adds `card` to `step`, and returns its number.
    pub fn add(&mut self, step: usize, mut card: Card) -> u64 {
        self.last += 1;
        card.id = self.last;
        card.step = step;
        // The others find it by its name.
        let name = card.name.clone();
        let mut number = 2;
        while self.cards.iter().any(|held| held.name == card.name) {
            card.name = format!("{name} {number}");
            number += 1;
        }
        // Behind the others of its step, so that rows stay where they are.
        let at = self
            .cards
            .iter()
            .position(|held| held.step > step)
            .unwrap_or(self.cards.len());
        self.cards.insert(at, card);
        self.last
    }

    /// The card numbered `id`.
    pub fn card(&mut self, id: u64) -> Option<&mut Card> {
        self.cards.iter_mut().find(|card| card.id == id)
    }

    /// Takes `step` up again, and with it those after it.
    pub fn redo(&mut self, step: Step) {
        self.accepted = self.accepted.min(step as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str) -> Card {
        Card {
            name: name.to_owned(),
            ..Card::default()
        }
    }

    #[test]
    fn what_was_made_stays_when_a_step_is_prepared_anew() {
        let mut steps = Steps::default();
        let idle = |_| false;
        steps.prepare(Step::Voice, vec![card("1 Mila")], &idle);
        steps.prepare(Step::People, vec![card("Mila"), card("Leon")], &idle);
        steps.cards[0].files.push(PathBuf::from("mila.png"));
        steps.prepare(Step::People, vec![card("mila"), card("Kitchen")], &idle);
        let names: Vec<&str> = steps.cards.iter().map(|card| card.name.as_str()).collect();
        assert_eq!(names, ["Mila", "Kitchen", "1 Mila"]);
        let mut ids: Vec<u64> = steps.cards.iter().map(|card| card.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 3);
    }

    #[test]
    fn what_failed_is_replaced_and_what_is_out_is_not() {
        let mut steps = Steps::default();
        let working = |job| job == 1;
        steps.prepare(Step::People, vec![card("Mila"), card("Leon")], &working);
        steps.cards[0].job = Some(1);
        steps.cards[1].job = Some(2);
        let ids: Vec<u64> = steps.cards.iter().map(|card| card.id).collect();
        steps.prepare(Step::People, vec![card("Mila"), card("Leon")], &working);
        let names: Vec<&str> = steps.cards.iter().map(|card| card.name.as_str()).collect();
        assert_eq!(names, ["Mila", "Leon"]);
        assert_eq!(steps.cards[0].id, ids[0]);
        assert_ne!(steps.cards[1].id, ids[1]);
    }

    #[test]
    fn a_project_of_five_steps_opens_with_seven() {
        let folder = tempfile::tempdir().expect("a folder");
        std::fs::write(
            folder.path().join(FILE),
            r#"{"accepted":2,"story":"s","chat":[{"mine":true,"text":"a"}],
                "cards":[{"id":1,"step":1,"name":"Mila","text":"x"},
                         {"id":2,"step":2,"name":"1 Mila","text":"y"}],"last":2}"#,
        )
        .expect("written");
        let steps = Steps::open(folder.path()).expect("read");
        assert_eq!(steps.current(), Step::Voice);
        assert_eq!(steps.cards[1].step, Step::Voice as usize);
        assert_eq!(steps.chat[0].step, Step::Voice as usize);
        // Once is enough.
        steps.save(folder.path()).expect("written");
        let again = Steps::open(folder.path()).expect("read");
        assert_eq!(again.current(), Step::Voice);
        assert_eq!(again.cards, steps.cards);
    }

    #[test]
    fn a_step_opens_when_the_one_before_is_accepted() {
        let mut steps = Steps::default();
        steps.accept(Step::People);
        assert_eq!(steps.current(), Step::Story);
        steps.accept(Step::Story);
        assert!(steps.accepted(Step::Story) && steps.open_to(Step::People));
        assert!(!steps.open_to(Step::Story));
        for step in Step::ALL {
            steps.accept(step);
        }
        assert!(steps.accepted(Step::Publish));
        assert_eq!(steps.current(), Step::Publish);
        steps.redo(Step::Voice);
        assert!(steps.accepted(Step::People) && !steps.accepted(Step::Voice));
    }
}
