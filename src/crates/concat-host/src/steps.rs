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

const FILE: &str = "tarvelo.json";

/// The steps, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The story and its words.
    Story,
    /// The pictures.
    Photo,
    /// The voices.
    Voice,
    /// The clips.
    Video,
    /// The cut.
    Montage,
}

impl Step {
    /// All of them.
    pub const ALL: [Step; 5] = [
        Step::Story,
        Step::Photo,
        Step::Voice,
        Step::Video,
        Step::Montage,
    ];
}

/// One thing said in the chat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Said {
    /// The person said it; otherwise Claude did.
    pub mine: bool,
    /// The words.
    pub text: String,
    /// A text Claude wrote to be used, if it did.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub draft: String,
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
    /// Of a picture, what it is: `character`, `storyboard`, `master` or
    /// `other`. Of a voice, whose it is.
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
}

/// How far a project is, and what was said about it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Steps {
    /// How many are accepted.
    #[serde(default)]
    accepted: usize,
    /// The story.
    #[serde(default)]
    pub story: String,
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
}

impl Steps {
    /// Those of the project in `folder`; new ones where it has none yet.
    pub fn open(folder: &Path) -> Result<Steps, String> {
        let path = folder.join(FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|error: serde_json::Error| format!("{FILE}: {error}")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Steps::default()),
            Err(error) => Err(format!("{FILE}: {error}")),
        }
    }

    /// Writes them into the project in `folder`, whole or not at all.
    pub fn save(&self, folder: &Path) -> Result<(), String> {
        let aside = folder.join(".tarvelo.json.new");
        serde_json::to_string_pretty(self)
            .map_err(std::io::Error::other)
            .and_then(|text| std::fs::write(&aside, text))
            .and_then(|()| std::fs::rename(&aside, folder.join(FILE)))
            .map_err(|error| format!("{FILE}: {error}"))
    }

    /// The step being worked on; the last when all are accepted.
    pub fn current(&self) -> Step {
        Step::ALL[self.accepted.min(Step::ALL.len() - 1)]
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
    /// for it and was not made yet.
    pub fn prepare(&mut self, step: Step, cards: Vec<Card>) {
        let step = step as usize;
        self.cards
            .retain(|card| card.step != step || card.job.is_some() || !card.files.is_empty());
        for mut card in cards {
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
            self.cards.push(card);
        }
        self.cards.sort_by_key(|card| card.step);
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

    #[test]
    fn what_was_made_stays_when_a_step_is_prepared_anew() {
        let card = |name: &str| Card {
            name: name.to_owned(),
            ..Card::default()
        };
        let mut steps = Steps::default();
        steps.prepare(Step::Voice, vec![card("1 Mila")]);
        steps.prepare(Step::Photo, vec![card("Mila"), card("Leon")]);
        steps.cards[0].files.push(PathBuf::from("mila.png"));
        steps.prepare(Step::Photo, vec![card("Mila"), card("Kitchen")]);
        let names: Vec<&str> = steps.cards.iter().map(|card| card.name.as_str()).collect();
        assert_eq!(names, ["Mila", "Mila 2", "Kitchen", "1 Mila"]);
        let mut ids: Vec<u64> = steps.cards.iter().map(|card| card.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 4);
    }

    #[test]
    fn a_step_opens_when_the_one_before_is_accepted() {
        let mut steps = Steps::default();
        steps.accept(Step::Photo);
        assert_eq!(steps.current(), Step::Story);
        steps.accept(Step::Story);
        assert!(steps.accepted(Step::Story) && steps.open_to(Step::Photo));
        assert!(!steps.open_to(Step::Story));
        for step in Step::ALL {
            steps.accept(step);
        }
        assert!(steps.accepted(Step::Montage));
        assert_eq!(steps.current(), Step::Montage);
        steps.redo(Step::Voice);
        assert!(steps.accepted(Step::Photo) && !steps.accepted(Step::Voice));
    }
}
