// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Pictures large, and the library of people and places that every project
//! shares.
//!
//! A project takes a copy: what is changed or thrown away in the library
//! later changes nothing in it.

use super::*;
use concat_host::kept::Kept;

/// The picture looked at large.
pub(super) struct Looked {
    /// The card's number and which of its files; or a file of the library.
    pub card: u64,
    pub index: usize,
}

/// The library while it is open.
pub(super) struct Shown {
    /// The card that is to have what is taken; without one a new card gets
    /// it.
    pub card: Option<u64>,
    pub query: String,
    /// 0 all, 1 people, 2 places.
    pub kind: i32,
}

impl MakePane {
    pub(super) fn open_shelf(&mut self, card: Option<u64>) {
        self.shown = Some(Shown {
            card,
            query: String::new(),
            kind: 0,
        });
    }

    /// What of the library is shown now.
    pub(super) fn on_shelf(&self) -> Vec<Kept> {
        let (Some(shelf), Some(shown)) = (&self.shelf, &self.shown) else {
            return Vec::new();
        };
        let query = shown.query.trim().to_lowercase();
        shelf
            .all()
            .into_iter()
            .filter(|kept| match shown.kind {
                1 => kept.kind == "character",
                2 => kept.kind == "location",
                _ => true,
            })
            .filter(|kept| {
                kept.name.to_lowercase().contains(&query)
                    || kept.prompt.to_lowercase().contains(&query)
            })
            .collect()
    }

    /// Puts the card's picture into the library, with all that is known of
    /// it.
    pub(super) fn keep_card(&mut self, card: &Card, studio: &mut Studio) {
        let (Some(shelf), Some(file)) = (&self.shelf, card.file()) else {
            return;
        };
        let kept = Kept {
            name: card.name.clone(),
            kind: card.kind.clone(),
            prompt: card.text.clone(),
            voice: self
                .steps
                .casting
                .get(&card.name)
                .cloned()
                .unwrap_or_default(),
            ..Kept::default()
        };
        match shelf.keep(kept, file) {
            Ok(()) => studio.notify(&tf("make.kept", &[&card.name]), false),
            Err(error) => self.trouble(tf("scene.fileFailed", &[&error]), studio),
        }
    }

    pub(super) fn press_shelf(&mut self, act: MakeAct, row: i32, studio: &mut Studio) {
        let at = usize::try_from(row).unwrap_or(usize::MAX);
        match act {
            MakeAct::ShelfOpen => self.open_shelf(None),
            MakeAct::ShelfClose => self.shown = None,
            MakeAct::ShelfTake => self.take_kept(at, studio),
            MakeAct::ShelfRemove => {
                if let (Some(shelf), Some(kept)) = (&self.shelf, self.on_shelf().get(at))
                    && let Err(error) = shelf.remove(&kept.id)
                {
                    self.trouble(tf("scene.fileFailed", &[&error]), studio);
                }
            }

            // The card's row times a hundred, and which of its pictures.
            MakeAct::LookAt => {
                self.looked = self.steps.cards.get(at / 100).map(|card| Looked {
                    card: card.id,
                    index: at % 100,
                });
            }
            // One on, or one back; past the last of a card is the next
            // card's.
            MakeAct::LookOn => self.look_on(row),
            MakeAct::LookClose => self.looked = None,
            MakeAct::LookTake => {
                if let Some(looked) = self.looked.take() {
                    if let Some(card) = self.steps.card(looked.card)
                        && looked.index < card.files.len()
                    {
                        card.chosen = looked.index;
                    }
                    self.save(studio);
                }
            }
            MakeAct::LookShow => {
                if let Some(file) = self.looked_at()
                    && let Err(error) = crate::platform::reveal(&file.to_string_lossy())
                {
                    self.trouble(error, studio);
                }
            }
            MakeAct::LookAnew => {
                if let Some(looked) = self.looked.take()
                    && let Some(row) = self
                        .steps
                        .cards
                        .iter()
                        .position(|card| card.id == looked.card)
                {
                    self.press_card(MakeAct::CardAnew, row as i32, studio);
                }
            }
            _ => {}
        }
    }

    /// The file looked at large.
    pub(super) fn looked_at(&self) -> Option<&PathBuf> {
        let looked = self.looked.as_ref()?;
        self.steps
            .cards
            .iter()
            .find(|card| card.id == looked.card)?
            .files
            .get(looked.index)
    }

    fn look_on(&mut self, by: i32) {
        let Some(looked) = &self.looked else { return };
        let view = self.view;
        let all: Vec<(u64, usize)> = self
            .steps
            .cards
            .iter()
            .filter(|card| card.step == view)
            .flat_map(|card| (0..card.files.len()).map(|index| (card.id, index)))
            .collect();
        let Some(now) = all
            .iter()
            .position(|held| *held == (looked.card, looked.index))
        else {
            return;
        };
        let next = (now as i32 + by).rem_euclid(all.len() as i32) as usize;
        let (card, index) = all[next];
        self.looked = Some(Looked { card, index });
    }

    /// Copies what the library has at `at` into the project.
    pub(super) fn take_kept(&mut self, at: usize, studio: &mut Studio) {
        let Some(kept) = self.on_shelf().get(at).cloned() else {
            return;
        };
        let (Some(shelf), Some(shown)) = (&self.shelf, self.shown.take()) else {
            return;
        };
        let picture = shelf.picture(&kept);
        let id = match shown.card {
            Some(id) => id,
            None => self.steps.add(
                Step::People as usize,
                Card {
                    name: kept.name.clone(),
                    kind: kept.kind.clone(),
                    text: kept.prompt.clone(),
                    ..Card::default()
                },
            ),
        };
        if !kept.voice.is_empty() {
            self.steps
                .casting
                .entry(kept.name.clone())
                .or_insert_with(|| kept.voice.clone());
        }
        self.own_file(id, &picture, studio);
        self.save(studio);
    }
}
