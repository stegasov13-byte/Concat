// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Speaking instead of typing: a microphone beside every field.
//!
//! What is said is written down on this computer, by the engine that also
//! writes the subtitles, and put at the end of what the field holds, piece
//! by piece while the person still speaks. It is never sent by itself.

use super::*;
use concat_host::record::Microphone;
use concat_speech::dictate;
use slint::ComponentHandle;
use std::sync::atomic::AtomicU32;
use std::time::{Duration, Instant};

/// The fields there is a microphone at, by the number their button gives.
const FIELDS: [MakeField; 13] = [
    MakeField::Question,
    MakeField::Idea,
    MakeField::Story,
    MakeField::Board,
    MakeField::Caption,
    MakeField::CardText,
    MakeField::CardNote,
    MakeField::Note,
    MakeField::Instruction,
    MakeField::ProjectRules,
    MakeField::StepRule,
    MakeField::SkillText,
    MakeField::ShelfQuery,
];

/// An open microphone, and the file it is written to.
pub struct Ear(Microphone, PathBuf);

impl std::fmt::Debug for Ear {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("Ear")
    }
}

/// How far the dictation is.
#[derive(Default)]
pub(super) enum Hearing {
    #[default]
    Not,
    /// The microphone is being opened for this field.
    Opening(usize),
    /// It is open, with the timer that shows how loud it is.
    Listening(
        usize,
        Ear,
        #[expect(dead_code, reason = "it runs for as long as it is held")] slint::Timer,
        Words,
    ),
    /// The last of what was said is being written down.
    Writing(usize, Words),
}

/// What has been written down so far.
#[derive(Clone, Copy, Default)]
pub(super) struct Words {
    any: bool,
}

impl Hearing {
    /// The field it is for, or -1; and 1 opening, 2 listening, 3 writing.
    pub(super) fn state(&self) -> (i32, i32) {
        match self {
            Hearing::Not => (-1, 0),
            Hearing::Opening(field) => (*field as i32, 1),
            Hearing::Listening(field, ..) => (*field as i32, 2),
            Hearing::Writing(field, _) => (*field as i32, 3),
        }
    }
}

/// How many bars of loudness are shown, and how often there is a new one.
const BARS: usize = 130;
const BAR_EVERY: Duration = Duration::from_millis(60);
/// Under this nobody speaks; of the loudest sample there can be.
const HUSH: f32 = 0.012;
/// So long nothing is heard before it is said so: at first, and after
/// something was.
const DEAF_FIRST: Duration = Duration::from_secs(3);
const DEAF_LATER: Duration = Duration::from_secs(10);

/// A timer that shows how loud the microphone is, straight onto the
/// window, with no publish around it.
fn meter() -> slint::Timer {
    let timer = slint::Timer::default();
    let bars = std::rc::Rc::new(slint::VecModel::from(vec![0.0f32; BARS]));
    let begun = Instant::now();
    let mut loud: Option<Instant> = None;
    let mut given = false;
    timer.start(slint::TimerMode::Repeated, BAR_EVERY, move || {
        crate::host::Shell::with(|shell, app| {
            // A dialog can run this under a handler that holds the studio.
            let Ok(studio) = shell.studio.try_borrow() else {
                return;
            };
            let Hearing::Listening(_, ear, ..) = &studio.make.hearing else {
                return;
            };
            let level = ear.0.level();
            if level.peak > HUSH {
                loud = Some(Instant::now());
            }
            let deaf = match loud {
                Some(last) => last.elapsed() > DEAF_LATER,
                None => begun.elapsed() > DEAF_FIRST,
            };
            let ears = app.global::<crate::ui::Ears>();
            if !given {
                given = true;
                ears.set_bars(slint::ModelRc::from(bars.clone()));
            }
            bars.remove(0);
            bars.push(concat_host::record::meter_position(level.peak));
            let seconds = ear.0.seconds() as u64;
            ears.set_time(format!("{}:{:02}", seconds / 60, seconds % 60).into());
            ears.set_deaf(deaf || ear.0.failed().is_some());
        });
    });
    timer
}

/// `held` with `said` after it, a space between them where one belongs.
fn joined(held: &str, said: &str) -> String {
    let said = said.trim();
    if held.is_empty() || held.ends_with(char::is_whitespace) || said.is_empty() {
        format!("{held}{said}")
    } else {
        format!("{held} {said}")
    }
}

impl MakePane {
    /// Starts to listen for the field of number `row`, or stops; -1 is the
    /// key's, for the field listened for, or the question.
    pub(super) fn dictate(&mut self, row: i32, studio: &mut Studio) {
        match std::mem::take(&mut self.hearing) {
            Hearing::Not => {
                let field = usize::try_from(row).unwrap_or(0);
                if field >= FIELDS.len() {
                    return;
                }
                // Without a model the words would be lost, so it is said
                // before anything is spoken.
                if model(studio).is_none() {
                    studio.notify(&t("captions.downloadTranscriberModelFirst"), true);
                    return;
                }
                self.hearing = Hearing::Opening(field);
                static TAKES: AtomicU32 = AtomicU32::new(0);
                let path = std::env::temp_dir().join(format!(
                    "tarvelo-dictation-{}-{}.wav",
                    std::process::id(),
                    TAKES.fetch_add(1, Ordering::Relaxed)
                ));
                if !start(move || {
                    let opened = Microphone::open(None).and_then(|microphone| {
                        microphone
                            .begin(path.clone())
                            .map(|()| Ear(microphone, path))
                    });
                    tell(MakeMsg::Listening(opened));
                }) {
                    self.hearing = Hearing::Not;
                }
            }
            Hearing::Listening(field, ear, _, words) => {
                self.hearing = Hearing::Writing(field, words);
                let path = ear.1.clone();
                start(move || {
                    let _ = ear.0.end();
                    drop(ear);
                    // What writes it down waits for this.
                    let _ = std::fs::write(dictate::ended(&path), b"");
                });
            }
            busy => self.hearing = busy,
        }
    }

    pub(super) fn listening(&mut self, found: Result<Ear, String>, studio: &mut Studio) {
        let Hearing::Opening(field) = self.hearing else {
            return;
        };
        self.hearing = match found {
            Ok(ear) => {
                let path = ear.1.clone();
                let model = model(studio).unwrap_or_default();
                let dirs = studio.host.dirs.clone();
                if start(move || {
                    let program = std::env::current_exe().ok();
                    let done = dictate::dictate(
                        program.as_deref(),
                        &dirs,
                        &path,
                        &model,
                        &AtomicBool::new(false),
                        &mut |said| tell(MakeMsg::Said(said)),
                    );
                    for file in [
                        &path,
                        &dictate::ended(&path),
                        &path.with_extension("piece.wav"),
                    ] {
                        let _ = std::fs::remove_file(file);
                    }
                    tell(MakeMsg::Heard(done.map_err(|halt| format!("{halt:?}"))));
                }) {
                    Hearing::Listening(field, ear, meter(), Words::default())
                } else {
                    Hearing::Not
                }
            }
            Err(error) => {
                studio.notify(&tf("make.noMicrophone", &[&error]), true);
                Hearing::Not
            }
        };
    }

    /// A piece of what is said goes to the end of the field.
    pub(super) fn said_aloud(&mut self, piece: &str, studio: &mut Studio) {
        let (Hearing::Listening(field, _, _, words) | Hearing::Writing(field, words)) =
            &mut self.hearing
        else {
            return;
        };
        words.any = true;
        let field = FIELDS[*field];
        let text = joined(&self.typed(field), piece);
        self.edited(field, text, studio);
    }

    pub(super) fn heard(&mut self, found: Result<(), String>, studio: &mut Studio) {
        let (Hearing::Listening(_, _, _, words) | Hearing::Writing(_, words)) =
            std::mem::take(&mut self.hearing)
        else {
            return;
        };
        match found {
            Ok(()) if !words.any => studio.notify(&t("make.nothingHeard"), true),
            Ok(()) => (),
            Err(error) => studio.notify(&tf("make.notHeard", &[&error]), true),
        }
    }

    /// What `field` holds.
    fn typed(&self, field: MakeField) -> String {
        match field {
            MakeField::Question => self.question.clone(),
            MakeField::Idea => self.idea.clone(),
            MakeField::Story => self.steps.story.clone(),
            MakeField::Board => self.steps.board.clone(),
            MakeField::Caption => self.steps.caption.clone(),
            MakeField::CardText => self.card_text.clone(),
            MakeField::CardNote => self.card_note.clone(),
            MakeField::Note => self.note.clone(),
            MakeField::Instruction => self.personal.instruction.clone(),
            MakeField::ProjectRules => self.steps.rules.clone(),
            MakeField::StepRule => eyes::instruction(Step::at(self.rule_step)),
            MakeField::SkillText => self.skill_text.clone(),
            MakeField::ShelfQuery => self
                .shown
                .as_ref()
                .map(|shown| shown.query.clone())
                .unwrap_or_default(),
            _ => String::new(),
        }
    }
}

/// Writes down what is said as `request` has it, in a program of its own
/// where there can be one.
pub(super) fn write_down(
    dirs: &AppDirs,
    transcriber: &concat_speech::transcribe::Transcriber,
    request: &concat_speech::transcribe::TranscribeRequest,
) -> Result<Vec<concat_speech::transcribe::Segment>, String> {
    std::env::current_exe()
        .ok()
        .and_then(|program| concat_speech::apart::transcribe(&program, dirs, request, |_| ()))
        .unwrap_or_else(|| transcriber.transcribe(dirs, request, |_| ()))
        .map_err(|halt| format!("{halt:?}"))
}

/// The model that writes down what is said: the one in use, or any there
/// is.
pub(super) fn model(studio: &Studio) -> Option<String> {
    let models = crate::panes::settings::installed(&studio.settings.transcribers);
    models
        .iter()
        .find(|model| model.active)
        .or(models.first())
        .map(|model| model.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_said_goes_after_what_is_there() {
        assert_eq!(joined("", " Hallo "), "Hallo");
        assert_eq!(joined("Mila", "geht"), "Mila geht");
        assert_eq!(joined("Mila\n", "geht"), "Mila\ngeht");
        assert_eq!(joined("Mila", " "), "Mila");
    }
}
