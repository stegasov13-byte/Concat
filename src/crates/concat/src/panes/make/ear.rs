// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Speaking instead of typing: a microphone beside every field.
//!
//! What is said is written down on this computer, by the engine that also
//! writes the subtitles, and put at the end of what the field holds. It is
//! never sent by itself.

use super::*;
use concat_host::record::Microphone;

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

/// An open microphone.
pub struct Ear(Microphone);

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
    Listening(usize, Ear),
    /// What was said is being written down.
    Writing(usize),
}

impl Hearing {
    /// The field it is for, or -1; and 1 opening, 2 listening, 3 writing.
    pub(super) fn state(&self) -> (i32, i32) {
        match self {
            Hearing::Not => (-1, 0),
            Hearing::Opening(field) => (*field as i32, 1),
            Hearing::Listening(field, _) => (*field as i32, 2),
            Hearing::Writing(field) => (*field as i32, 3),
        }
    }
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
                let path = std::env::temp_dir()
                    .join(format!("tarvelo-dictation-{}.wav", std::process::id()));
                if !start(move || {
                    let opened = Microphone::open(None)
                        .and_then(|microphone| microphone.begin(path).map(|()| Ear(microphone)));
                    tell(MakeMsg::Listening(opened));
                }) {
                    self.hearing = Hearing::Not;
                }
            }
            Hearing::Listening(field, ear) => self.write_down(field, ear, studio),
            busy => self.hearing = busy,
        }
    }

    pub(super) fn listening(&mut self, found: Result<Ear, String>, studio: &mut Studio) {
        let Hearing::Opening(field) = self.hearing else {
            return;
        };
        self.hearing = match found {
            Ok(ear) => Hearing::Listening(field, ear),
            Err(error) => {
                studio.notify(&tf("make.noMicrophone", &[&error]), true);
                Hearing::Not
            }
        };
    }

    fn write_down(&mut self, field: usize, ear: Ear, studio: &mut Studio) {
        let Some(model) = model(studio) else {
            return;
        };
        let dirs = studio.host.dirs.clone();
        let transcriber = Arc::clone(&studio.host.transcriber);
        self.hearing = Hearing::Writing(field);
        if !start(move || {
            let heard = ear.0.end().and_then(|take| {
                drop(ear);
                // A touch of the button is not a sentence, and the engine
                // makes words up for silence.
                if take.seconds < 0.4 {
                    let _ = std::fs::remove_file(&take.path);
                    return Ok(String::new());
                }
                let request = concat_speech::transcribe::TranscribeRequest {
                    path: take.path.to_string_lossy().into_owned(),
                    audio_stream: None,
                    source_start: 0.0,
                    window: take.seconds,
                    model_id: model,
                    // Whichever is spoken.
                    language: None,
                };
                let found = write_down(&dirs, &transcriber, &request);
                let _ = std::fs::remove_file(&take.path);
                found.map(|segments| {
                    segments
                        .iter()
                        .map(|segment| segment.text.trim())
                        .filter(|text| !text.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
            });
            tell(MakeMsg::Heard(heard));
        }) {
            self.hearing = Hearing::Not;
        }
    }

    pub(super) fn heard(&mut self, found: Result<String, String>, studio: &mut Studio) {
        let Hearing::Writing(field) = std::mem::take(&mut self.hearing) else {
            return;
        };
        match found {
            Ok(said) if said.trim().is_empty() => {
                studio.notify(&t("make.nothingHeard"), true);
            }
            Ok(said) => {
                let field = FIELDS[field];
                let text = joined(&self.typed(field), &said);
                self.edited(field, text, studio);
            }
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
