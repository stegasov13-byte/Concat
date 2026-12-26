// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! A caption style of the person's own: said in words, shown on a picture
//! or in a clip, or read from a file. Claude writes it, and from then on it
//! is a style like any other, for every project. Also what a style is for:
//! put on the captions there are, and Claude setting right what was
//! misheard and naming the word of each phrase that stands out.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use concat_doc::commands::{CaptionEdit, Command};
use concat_doc::model::{CaptionLook, ItemId, LaneId};
use concat_host::caption_styles::{self, CaptionPackage, OWN_AUTHOR, PackageError};
use concat_host::captions::{CAPTION_OFFSETS, CAPTION_SIZES, CaptionRow};
use concat_host::eyes::{self, CaptionWish, EyesError};
use concat_host::scene::IMAGES;

use super::{CaptionsMsg, CaptionsPane, edit_captions, list_rows, picked_style};
use crate::host::{on_ui, on_ui_in_project, project_epoch};
use crate::i18n::{t, tf};
use crate::panes::Msg;
use crate::panes::scene::{eyes_trouble, language};
use crate::studio::Studio;

/// What a clip shown as a sample may be.
const CLIPS: &[&str] = &["mp4", "mov", "webm", "mkv"];

/// What happens to a style of the person's own.
#[derive(Clone, Debug)]
pub enum StyleMsg {
    /// What the style is to be, typed.
    Asked(String),
    /// Asks for a picture or a clip with such captions.
    ChooseSample,
    /// The one chosen, or none any more.
    Sample(Option<PathBuf>),
    /// Claude makes a style, or with `change` changes the one picked.
    Make {
        /// The picked one is changed.
        change: bool,
    },
    /// The style, or why there is none.
    Made {
        /// The run it is of.
        run: u64,
        /// The style it takes the place of.
        replaces: Option<String>,
        /// Its file's text.
        written: Result<String, EyesError>,
    },
    /// Asks for a style's file.
    ChooseFile,
    /// The one chosen.
    FromFile(PathBuf),
    /// The picked style taken away, if it is the person's own.
    Remove,
    /// The picked style put on every caption there is.
    Apply,
    /// Claude sets the captions' words right and marks the keywords.
    Words,
    /// What it found, for the captions as they were.
    Found {
        /// The run it is of.
        run: u64,
        /// The captions asked about.
        rows: Vec<(ItemId, String)>,
        /// What it found.
        wishes: Result<Vec<CaptionWish>, EyesError>,
    },
    /// Stops Claude.
    Stop,
    /// Opens Claude's sign-in.
    SignIn,
}

/// What Claude is at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Busy {
    #[default]
    No,
    Style,
    Words,
}

/// The style being made.
#[derive(Default)]
pub struct StyleMaker {
    asked: String,
    sample: Option<PathBuf>,
    busy: Busy,
    run: u64,
    cancel: Arc<AtomicBool>,
    signed_out: bool,
}

/// The style being made, as the page shows it.
pub struct StyleData {
    /// What is asked for.
    pub asked: String,
    /// The sample's file name, or nothing.
    pub sample: String,
    /// 0 idle, 1 making a style, 2 at the words.
    pub busy: i32,
    /// Nobody is signed in to Claude.
    pub signed_out: bool,
    /// The picked style is the person's own.
    pub own: bool,
}

fn is_own(style: &CaptionPackage) -> bool {
    !style.builtin && style.id.starts_with(&format!("{OWN_AUTHOR}."))
}

/// Whether a style marks one word of a phrase.
fn has_keywords(style: &CaptionPackage) -> bool {
    style
        .look
        .word_looks
        .as_ref()
        .is_some_and(|looks| !looks.keyword.is_empty())
}

/// `text`'s words with `was`'s line breaks between them.
fn laid_like(was: &str, text: &str) -> String {
    let mut breaks = Vec::new();
    let mut gap = String::new();
    let mut inside = false;
    for ch in was.trim().chars() {
        if ch.is_whitespace() {
            gap.push(ch);
            inside = false;
        } else {
            if !inside && !gap.is_empty() {
                breaks.push(gap.contains('\n'));
                gap.clear();
            }
            inside = true;
        }
    }
    let mut out = String::new();
    for (index, word) in text.split_whitespace().enumerate() {
        if index > 0 {
            let line = breaks.get(index - 1).copied().unwrap_or_default();
            out.push(if line { '\n' } else { ' ' });
        }
        out.push_str(word);
    }
    out
}

/// The edits that follow `wishes` for the captions asked about, those
/// changed since left alone.
fn follow(
    asked: &[(ItemId, String)],
    wishes: &[CaptionWish],
    now: &[CaptionRow],
) -> Vec<CaptionEdit> {
    let mut edits = Vec::new();
    for wish in wishes {
        let Some((item, was)) = asked.get(wish.caption) else {
            continue;
        };
        let Some(row) = now.iter().find(|row| row.id == *item && row.text == *was) else {
            continue;
        };
        for (word, held) in row.words.iter().enumerate() {
            if held.keyword {
                edits.push(CaptionEdit::SetKeyword {
                    item: *item,
                    word,
                    on: false,
                });
            }
        }
        let text = laid_like(was, &wish.text);
        if text != *was {
            edits.push(CaptionEdit::SetText { item: *item, text });
        }
        edits.push(CaptionEdit::SetKeyword {
            item: *item,
            word: wish.keyword,
            on: true,
        });
    }
    edits
}

impl CaptionsPane {
    pub(super) fn style(&mut self, msg: StyleMsg, studio: &mut Studio) {
        match msg {
            StyleMsg::Asked(text) => self.maker.asked = text,
            StyleMsg::ChooseSample => {
                static BOTH: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
                let kinds = BOTH.get_or_init(|| [IMAGES, CLIPS].concat());
                crate::host::pick_files_then(
                    t("captionMaker.chooseSample"),
                    Some((t("captionMaker.chooseSample"), kinds.as_slice())),
                    |studio, _, _, paths| {
                        if let Some(path) = paths.into_iter().next() {
                            studio.handle(Msg::Captions(CaptionsMsg::Style(StyleMsg::Sample(
                                Some(path),
                            ))));
                        }
                    },
                );
            }
            StyleMsg::Sample(path) => self.maker.sample = path,
            StyleMsg::Make { change } => self.make_style(change, studio),
            StyleMsg::Made {
                run,
                replaces,
                written,
            } => {
                if !self.finished(run) {
                    return;
                }
                match written {
                    Ok(source) => {
                        self.maker.signed_out = false;
                        self.keep_style(&source, replaces.as_deref(), studio);
                    }
                    Err(error) => self.style_trouble(&error, studio),
                }
            }
            StyleMsg::ChooseFile => crate::host::pick_files_then(
                t("captionMaker.fromFile"),
                Some((t("captionMaker.fromFile"), &["toml"])),
                |studio, _, _, paths| {
                    if let Some(path) = paths.into_iter().next() {
                        studio.handle(Msg::Captions(CaptionsMsg::Style(StyleMsg::FromFile(path))));
                    }
                },
            ),
            StyleMsg::FromFile(path) => match std::fs::read_to_string(&path) {
                Ok(source) => self.keep_style(&source, None, studio),
                Err(error) => {
                    let why = format!("{}: {error}", path.display());
                    studio.notify(&tf("scene.fileFailed", &[&why]), true);
                }
            },
            StyleMsg::Remove => {
                let Some(style) = picked_style(studio).filter(is_own) else {
                    return;
                };
                match caption_styles::remove(&studio.host.dirs, &style.id) {
                    Ok(()) => {
                        self.forget_card(&style.id);
                        studio.prefs.caption_look = None;
                        studio.prefs.save(&studio.host.dirs);
                    }
                    Err(error) => {
                        studio.notify(&tf("scene.fileFailed", &[&error]), true);
                    }
                }
            }
            StyleMsg::Apply => apply_style(studio),
            StyleMsg::Words => self.right_words(false, studio),
            StyleMsg::Found { run, rows, wishes } => {
                if !self.finished(run) {
                    return;
                }
                match wishes {
                    Ok(wishes) => {
                        self.maker.signed_out = false;
                        let edits = follow(&rows, &wishes, &list_rows(studio));
                        if !edits.is_empty() {
                            edit_captions(studio, edits);
                            studio.notify(&t("captionMaker.wordsDone"), false);
                        }
                    }
                    Err(error) => self.style_trouble(&error, studio),
                }
            }
            StyleMsg::Stop => self.maker.cancel.store(true, Ordering::Relaxed),
            StyleMsg::SignIn => match eyes::sign_in() {
                Ok(()) => {
                    self.maker.signed_out = false;
                    studio.notify(&t("scene.signInOpened"), false);
                }
                Err(error) => self.style_trouble(&error, studio),
            },
        }
    }

    /// The style being made, for the page.
    pub fn style_data(&self, studio: &Studio) -> StyleData {
        StyleData {
            asked: self.maker.asked.clone(),
            sample: self
                .maker
                .sample
                .as_deref()
                .and_then(Path::file_name)
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            busy: self.maker.busy as i32,
            signed_out: self.maker.signed_out,
            own: picked_style(studio).is_some_and(|style| is_own(&style)),
        }
    }

    /// The captions just heard: their words set right and their keywords
    /// marked, where the style has a look for them.
    pub(super) fn after_heard(&mut self, studio: &mut Studio) {
        if picked_style(studio).is_some_and(|style| has_keywords(&style)) {
            self.right_words(true, studio);
        }
    }

    fn finished(&mut self, run: u64) -> bool {
        let ours = self.maker.run == run && self.maker.busy != Busy::No;
        if ours {
            self.maker.busy = Busy::No;
        }
        ours
    }

    fn style_trouble(&mut self, error: &EyesError, studio: &mut Studio) {
        self.maker.signed_out = *error == EyesError::SignedOut;
        if let Some(why) = eyes_trouble(error) {
            studio.notify(&why, true);
        }
    }

    /// Starts Claude at `busy` on a thread of its own, unless it is at
    /// something. What `work` returns is handed back here, while the same
    /// project is open when it is about its captions.
    fn ask_claude(
        &mut self,
        busy: Busy,
        work: impl FnOnce(u64, &AtomicBool) -> StyleMsg + Send + 'static,
    ) {
        if self.maker.busy != Busy::No {
            return;
        }
        self.maker.run += 1;
        self.maker.cancel = Arc::new(AtomicBool::new(false));
        let (run, cancel) = (self.maker.run, Arc::clone(&self.maker.cancel));
        let epoch = project_epoch();
        let started = std::thread::Builder::new()
            .name("concat caption style".to_owned())
            .spawn(move || {
                let msg = Msg::Captions(CaptionsMsg::Style(work(run, &cancel)));
                if busy == Busy::Words {
                    on_ui_in_project(epoch, move |studio, _, _| studio.handle(msg));
                } else {
                    on_ui(move |studio, _, _| studio.handle(msg));
                }
            });
        match started {
            Ok(_) => self.maker.busy = busy,
            Err(error) => log::error!("captions: no thread to work on: {error}"),
        }
    }

    fn make_style(&mut self, change: bool, studio: &mut Studio) {
        let asked = self.maker.asked.trim().to_owned();
        let sample = self.maker.sample.clone();
        if asked.is_empty() && sample.is_none() {
            studio.notify(&t("captionMaker.sayFirst"), true);
            return;
        }
        let changed = picked_style(studio).filter(|style| change && is_own(style));
        let now = changed
            .as_ref()
            .and_then(|style| style.folder.as_ref())
            .and_then(|folder| std::fs::read_to_string(folder.join("caption.toml")).ok());
        let replaces = changed.map(|style| style.id);
        let language = language();
        self.ask_claude(Busy::Style, move |run, cancel| StyleMsg::Made {
            run,
            replaces,
            written: eyes::caption_style(
                &asked,
                sample.as_deref(),
                now.as_deref(),
                &|source| {
                    caption_styles::check(source)
                        .err()
                        .map(|error| error.message)
                },
                &language,
                cancel,
            ),
        });
    }

    /// Installs a style and picks it.
    fn keep_style(&mut self, source: &str, replaces: Option<&str>, studio: &mut Studio) {
        match caption_styles::install(&studio.host.dirs, source, replaces) {
            Ok(style) => {
                self.forget_card(&style.id);
                studio.prefs.caption_look = Some(style.id.clone());
                studio.prefs.save(&studio.host.dirs);
                self.maker.asked.clear();
                self.maker.sample = None;
                let name = style.name(&crate::i18n::current()).to_owned();
                studio.notify(&tf("captionMaker.made", &[&name]), false);
            }
            Err(PackageError { message, .. }) => {
                studio.notify(&tf("captionMaker.badStyle", &[&message]), true);
            }
        }
    }

    /// A style's card is painted anew.
    fn forget_card(&self, id: &str) {
        let start = format!("{id}|");
        self.cards
            .borrow_mut()
            .retain(|key, _| !key.starts_with(&start));
    }

    /// Claude over the captions' words: every caption's, or with `fresh`
    /// those that have no keyword yet.
    fn right_words(&mut self, fresh: bool, studio: &mut Studio) {
        let rows: Vec<(ItemId, String)> = list_rows(studio)
            .into_iter()
            .filter(|row| !fresh || !row.words.iter().any(|word| word.keyword))
            .map(|row| (row.id, row.text))
            .collect();
        if rows.is_empty() {
            return;
        }
        let script = studio.make.approved_words();
        let language = language();
        self.ask_claude(Busy::Words, move |run, cancel| {
            let texts: Vec<String> = rows.iter().map(|(_, text)| text.clone()).collect();
            let wishes = eyes::caption_words(&texts, &script, &language, cancel);
            StyleMsg::Found { run, rows, wishes }
        });
    }
}

/// Puts the picked style on every caption of the timeline showing, where
/// each lane has its captions.
fn apply_style(studio: &mut Studio) {
    let Some(style) = picked_style(studio) else {
        return;
    };
    let mut lanes: Vec<LaneId> = Vec::new();
    for row in list_rows(studio) {
        if !lanes.contains(&row.lane) {
            lanes.push(row.lane);
        }
    }
    let commands: Vec<Command> = lanes
        .into_iter()
        .map(|lane| {
            let offset_y = studio
                .doc()
                .lanes
                .get(lane)
                .and_then(|lane| lane.captions.as_ref())
                .map_or(CAPTION_OFFSETS[0], |look| look.offset_y);
            Command::SetCaptionLook {
                lane,
                look: Some(CaptionLook {
                    title: style.title(CAPTION_SIZES[1]),
                    offset_y,
                }),
            }
        })
        .collect();
    if !commands.is_empty() {
        studio.apply(Command::Batch { commands });
    }
}

#[cfg(test)]
mod tests {
    use super::laid_like;

    #[test]
    fn words_put_right_keep_their_lines() {
        assert_eq!(
            laid_like("wer ist\nnora", "Wer ist Nora?"),
            "Wer ist\nNora?"
        );
        assert_eq!(laid_like("ja", "Ja genau"), "Ja genau");
        assert_eq!(laid_like("ein zwei\ndrei", "Eins zwei"), "Eins zwei");
    }
}
