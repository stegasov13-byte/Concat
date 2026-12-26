// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The scene card: a generated clip's folder, the files found for its
//! prompt, and the check of what came back.
//!
//! What a scene is and what Claude is asked are `concat_host::scene` and
//! `concat_host::eyes`; this is what is typed, what is under way and what
//! it found.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use concat_doc::model::Item;
use concat_host::dreamina::VIDEO_MODELS as MODELS;
use concat_host::eyes::{self, Choice, EyesError, Review};
use concat_host::scene::{self, IMAGES, Kind, SOUNDS, Scene, SceneError, Settings};
use slint::{ModelRc, SharedString, VecModel};

use crate::host::on_ui;
use crate::i18n::{t, tf};
use crate::panes::Msg;
use crate::platform;
use crate::studio::Studio;
use crate::ui::{SceneChoiceRow, SceneData, SceneFindingRow, SceneLinkRow};

/// The files a prompt is read from.
const PROMPTS: &[&str] = &["txt", "md"];

pub(super) const RATIOS: [&str; 6] = ["9:16", "16:9", "1:1", "3:4", "4:3", "21:9"];

pub(super) const RESOLUTIONS: [&str; 3] = ["480P", "720P", "1080P"];

/// How far from a finding's moment the clip's nearest frame may be before
/// the moment counts as cut away.
const NEAR: f64 = 0.5;

/// Everything that can happen to the scene card.
#[derive(Debug)]
pub enum SceneMsg {
    Open,
    Close,
    /// The scene, the files or the check: 0, 1, 2.
    TabChanged(i32),

    /// Pick a scene's folder.
    ChooseScene,
    SceneChosen(PathBuf),
    /// Read the folder again: a file was added to it.
    Reload,
    ModelChanged(i32),
    DurationEdited(String),
    RatioChanged(i32),
    ResolutionChanged(i32),
    /// Free only (0), or credits allowed (1).
    PaidChanged(i32),
    LimitEdited(String),

    /// Pick the folder the files are looked for in.
    ChooseSource,
    SourceChosen(PathBuf),
    /// Pick a text file to take the prompt from.
    ChoosePrompt,
    PromptChosen(PathBuf),
    PromptEdited(String),
    NameEdited(String),
    /// Have Claude find the files.
    Pick,
    Picked {
        run: u64,
        found: Result<Vec<Choice>, Trouble>,
    },
    /// Pick the file of one row by hand.
    ChooseFile(i32),
    FileChosen(usize, PathBuf),
    /// Put the scene together: pick where.
    Build,
    BuildIn(PathBuf),
    Built {
        run: u64,
        made: Result<Box<Scene>, SceneError>,
    },

    /// Have Claude check the clip.
    Review,
    Reviewed {
        run: u64,
        clip: Clip,
        found: Result<Review, EyesError>,
    },
    /// The finding of this row, on the timeline.
    GoTo(i32),

    /// Stop what is under way.
    Cancel,
    /// Sign in to Claude.
    SignIn,
}

/// Why the files were not found.
#[derive(Debug)]
pub enum Trouble {
    Folder(SceneError),
    Eyes(EyesError),
}

/// A clip as it was checked: which it is, and the second of its file each
/// frame was taken at.
#[derive(Clone, Debug)]
pub struct Clip {
    item: String,
    name: String,
    path: String,
    seconds: Vec<f64>,
}

/// What is under way, one thing at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Busy {
    #[default]
    No,
    Picking,
    Building,
    Reviewing,
}

/// The scene card's state.
#[derive(Default)]
pub struct ScenePane {
    pub open: bool,
    tab: i32,
    scene: Option<Scene>,
    source: Option<PathBuf>,
    prompt: String,
    name: String,
    choices: Vec<Choice>,
    checked: Option<(Clip, Review)>,
    busy: Busy,
    /// Which run is the one under way; a report from another is late.
    run: u64,
    cancel: Arc<AtomicBool>,
    /// The last question found nobody signed in.
    signed_out: bool,
}

/// What stopped a scene, in words.
pub(super) fn scene_trouble(error: &SceneError) -> String {
    match error {
        SceneError::NoPrompt => t("scene.noPrompt"),
        SceneError::Exists(folder) => tf("scene.exists", &[folder]),
        SceneError::TooMany => t("scene.tooManyFiles"),
        SceneError::File(why) => tf("scene.fileFailed", &[why]),
    }
}

/// Why Claude gave no answer, in words. None when the person stopped it.
pub(in crate::panes) fn eyes_trouble(error: &EyesError) -> Option<String> {
    Some(match error {
        EyesError::Cancelled => return None,
        EyesError::NoClaude => t("scene.noClaude"),
        EyesError::SignedOut => t("scene.signedOut"),
        EyesError::NothingAsked => t("scene.nothingAsked"),
        EyesError::TooMany(count) => tf("scene.tooManyPictures", &[count, &eyes::MOST_PICTURES]),
        EyesError::Picture(why) => tf("scene.fileFailed", &[why]),
        EyesError::TimedOut => t("scene.timedOut"),
        EyesError::Answer(why) => tf("scene.claudeFailed", &[why]),
    })
}

/// The interface's language, as Claude is told it.
pub(in crate::panes) fn language() -> String {
    match crate::i18n::current().as_str() {
        "en" => "English".to_owned(),
        "ru" => "Russian".to_owned(),
        "de" => "German".to_owned(),
        code => format!("the language with the code {code}"),
    }
}

/// The clip to check: the selected video, else the topmost one under the
/// playhead.
fn clip_to_check(studio: &Studio) -> Option<Clip> {
    let doc = studio.committed();
    let is_video = |item: &Item| crate::doc_view::kind(doc, item) == crate::doc_view::Kind::Video;
    let items = crate::doc_view::items(doc);
    let playhead = f64::from(studio.playhead);
    let (id, item) = items
        .iter()
        .find(|(id, item)| studio.selection.contains(&id.to_string()) && is_video(item))
        .or_else(|| {
            items.iter().rev().find(|(_, item)| {
                is_video(item)
                    && crate::doc_view::start_s(item) <= playhead
                    && playhead < crate::doc_view::end_s(item)
            })
        })?;
    let start = crate::doc_view::start_s(item);
    Some(Clip {
        item: id.to_string(),
        name: item.name.clone(),
        path: crate::doc_view::media_of(doc, item)?.path.clone(),
        seconds: eyes::moments(crate::doc_view::len_s(item))
            .into_iter()
            .map(|into| crate::doc_view::source_second(item, start + into))
            .collect(),
    })
}

/// Where on the timeline `item` shows the second `wanted` of its file, by
/// `shows`, which gives the file's second at a timeline second. Looked for
/// rather than worked out, so a clip that was moved, trimmed, sped up or
/// turned round since is still found.
fn nearest(start: f64, length: f64, wanted: f64, shows: impl Fn(f64) -> f64) -> Option<f64> {
    let steps = ((length * 30.0).ceil() as u32).clamp(1, 20_000);
    let (at, off) = (0..steps)
        .map(|step| {
            let at = start + length * f64::from(step) / f64::from(steps);
            (at, (shows(at) - wanted).abs())
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    (off <= NEAR).then_some(at)
}

/// `offered` and, where it is none of them, what is `chosen`; and which of
/// them that is, -1 for nothing chosen.
fn options(offered: &[&str], chosen: &str) -> (Vec<String>, i32) {
    let mut all: Vec<String> = offered.iter().map(|name| (*name).to_owned()).collect();
    if chosen.is_empty() {
        return (all, -1);
    }
    let at = all.iter().position(|name| name == chosen);
    let at = at.unwrap_or_else(|| {
        all.push(chosen.to_owned());
        all.len() - 1
    });
    (all, at as i32)
}

fn chosen(offered: &[&str], was: &str, index: i32) -> Option<String> {
    let (all, _) = options(offered, was);
    all.into_iter().nth(usize::try_from(index).ok()?)
}

pub(super) fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl ScenePane {
    /// Applies one message. The studio is the rest of the window; while
    /// this runs the studio's copy of the pane is a blank it must not read.
    pub fn update(&mut self, msg: SceneMsg, studio: &mut Studio) {
        match msg {
            SceneMsg::Open => self.open = true,
            SceneMsg::Close => self.open = false,
            SceneMsg::TabChanged(tab) => self.tab = tab,

            // The pickers run with the studio unborrowed and answer as
            // messages of their own; see `host::after_dialog`.
            SceneMsg::ChooseScene => ask_folder(t("scene.chooseScene"), SceneMsg::SceneChosen),
            SceneMsg::SceneChosen(folder) => self.read(&folder, studio),
            SceneMsg::Reload => {
                if let Some(folder) = self.scene.as_ref().map(|scene| scene.folder.clone()) {
                    self.read(&folder, studio);
                }
            }
            SceneMsg::ModelChanged(index) => self.set(studio, |settings| {
                if let Some(model) = chosen(MODELS, &settings.model, index) {
                    settings.model = model;
                }
            }),
            SceneMsg::DurationEdited(text) => {
                // Half a number typed is not a length yet.
                let duration = match text.trim() {
                    "" => 0,
                    text => match text.parse::<u32>() {
                        Ok(seconds) => seconds,
                        Err(_) => return,
                    },
                };
                self.set(studio, |settings| settings.duration = duration);
            }
            SceneMsg::RatioChanged(index) => self.set(studio, |settings| {
                if let Some(ratio) = chosen(&RATIOS, &settings.ratio, index) {
                    settings.ratio = ratio;
                }
            }),
            SceneMsg::ResolutionChanged(index) => self.set(studio, |settings| {
                if let Some(resolution) = chosen(&RESOLUTIONS, &settings.resolution, index) {
                    settings.resolution = resolution;
                }
            }),
            SceneMsg::PaidChanged(index) => {
                self.set(studio, |settings| settings.paid = index == 1);
            }

            SceneMsg::LimitEdited(text) => {
                let limit = match text.trim() {
                    "" => 0,
                    text => match text.parse::<u32>() {
                        Ok(credits) => credits,
                        Err(_) => return,
                    },
                };
                self.set(studio, |settings| settings.limit = limit);
            }

            SceneMsg::ChooseSource => ask_folder(t("scene.chooseSource"), SceneMsg::SourceChosen),
            SceneMsg::SourceChosen(folder) => {
                if self.name.is_empty() {
                    self.name = file_name(&folder);
                }
                self.source = Some(folder);
                self.forget_choices();
            }
            SceneMsg::ChoosePrompt => crate::host::pick_files_then(
                t("scene.choosePrompt"),
                Some((t("scene.prompt"), PROMPTS)),
                |studio, _, _, paths| {
                    if let Some(path) = paths.into_iter().next() {
                        studio.handle(Msg::Scene(SceneMsg::PromptChosen(path)));
                    }
                },
            ),
            SceneMsg::PromptChosen(path) => match std::fs::read_to_string(&path) {
                Ok(text) => {
                    self.prompt = text.trim().to_owned();
                    self.forget_choices();
                }
                Err(error) => {
                    let why = format!("{}: {error}", file_name(&path));
                    studio.notify(&tf("scene.fileFailed", &[&why]), true);
                }
            },
            SceneMsg::PromptEdited(text) => {
                self.prompt = text;
                self.forget_choices();
            }
            SceneMsg::NameEdited(name) => self.name = name,
            SceneMsg::Pick => self.pick(),
            SceneMsg::Picked { run, found } => {
                if self.done(run) {
                    match found {
                        Ok(choices) => {
                            self.signed_out = false;
                            self.choices = choices;
                        }
                        Err(Trouble::Folder(error)) => {
                            studio.notify(&scene_trouble(&error), true);
                        }
                        Err(Trouble::Eyes(error)) => self.blind(&error, studio),
                    }
                }
            }
            SceneMsg::ChooseFile(row) => {
                let Some((row, kind)) = usize::try_from(row)
                    .ok()
                    .and_then(|row| Some((row, self.choices.get(row)?.reference.kind)))
                else {
                    return;
                };
                let (title, extensions) = match kind {
                    Kind::Image => (t("scene.choosePicture"), IMAGES),
                    Kind::Audio => (t("scene.chooseSound"), SOUNDS),
                };
                crate::host::pick_files_then(
                    title.clone(),
                    Some((title, extensions)),
                    move |studio, _, _, paths| {
                        if let Some(path) = paths.into_iter().next() {
                            studio.handle(Msg::Scene(SceneMsg::FileChosen(row, path)));
                        }
                    },
                );
            }
            SceneMsg::FileChosen(row, path) => {
                if let Some(choice) = self.choices.get_mut(row)
                    && choice.reference.kind.takes(&path)
                {
                    choice.file = Some(path);
                    choice.sure = true;
                    choice.why = t("scene.chosenByYou");
                }
            }
            SceneMsg::Build => ask_folder(t("scene.chooseWhere"), SceneMsg::BuildIn),
            SceneMsg::BuildIn(parent) => self.build(parent),
            SceneMsg::Built { run, made } => {
                if self.done(run) {
                    match made {
                        Ok(scene) => {
                            studio.notify(&tf("scene.built", &[&scene.name()]), false);
                            self.scene = Some(*scene);
                            self.checked = None;
                            self.tab = 0;
                        }
                        Err(error) => studio.notify(&scene_trouble(&error), true),
                    }
                }
            }

            SceneMsg::Review => self.review(studio),
            SceneMsg::Reviewed { run, clip, found } => {
                if self.done(run) {
                    match found {
                        Ok(review) => {
                            self.signed_out = false;
                            self.checked = Some((clip, review));
                        }
                        Err(error) => self.blind(&error, studio),
                    }
                }
            }
            SceneMsg::GoTo(row) => self.go_to(row, studio),

            SceneMsg::Cancel => self.cancel.store(true, Ordering::Relaxed),
            SceneMsg::SignIn => match eyes::sign_in() {
                Ok(()) => {
                    self.signed_out = false;
                    studio.notify(&t("scene.signInOpened"), false);
                }
                Err(error) => self.blind(&error, studio),
            },
        }
    }

    /// The scene open in the card.
    pub fn scene(&self) -> Option<&Scene> {
        self.scene.as_ref()
    }

    /// Another project is open: what was found in the last one's clip is
    /// not about this one's, and a check of it still running is let go.
    pub fn project_changed(&mut self) {
        self.checked = None;
        if self.busy == Busy::Reviewing {
            self.cancel.store(true, Ordering::Relaxed);
            self.busy = Busy::No;
        }
    }

    fn read(&mut self, folder: &Path, studio: &mut Studio) {
        match Scene::open(folder) {
            Ok(scene) => {
                // A check is of the scene it was made against.
                if self
                    .scene
                    .as_ref()
                    .is_none_or(|before| before.folder != scene.folder)
                {
                    self.checked = None;
                }
                self.scene = Some(scene);
            }
            Err(error) => studio.notify(&scene_trouble(&error), true),
        }
    }

    /// Changes the scene's settings, in its folder too.
    fn set(&mut self, studio: &mut Studio, change: impl FnOnce(&mut Settings)) {
        let Some(scene) = self.scene.as_mut() else {
            return;
        };
        let before = scene.settings.clone();
        change(&mut scene.settings);
        if scene.settings == before {
            return;
        }
        if let Err(error) = scene.settings.save(&scene.folder) {
            scene.settings = before;
            studio.notify(&scene_trouble(&error), true);
        }
    }

    /// The files found are for another prompt or folder now.
    fn forget_choices(&mut self) {
        self.choices.clear();
        if self.busy == Busy::Picking {
            self.cancel.store(true, Ordering::Relaxed);
            self.busy = Busy::No;
        }
    }

    /// Claude did not answer.
    fn blind(&mut self, error: &EyesError, studio: &mut Studio) {
        self.signed_out = *error == EyesError::SignedOut;
        if let Some(said) = eyes_trouble(error) {
            studio.notify(&said, true);
        }
    }

    /// Whether the report is of the run under way, which is then over.
    fn done(&mut self, run: u64) -> bool {
        let ours = self.busy != Busy::No && run == self.run;
        if ours {
            self.busy = Busy::No;
        }
        ours
    }

    /// Starts `work` on a thread of its own - it waits for minutes, and
    /// would hold a lane other jobs need - and hands its report to the
    /// card.
    fn start(
        &mut self,
        busy: Busy,
        work: impl FnOnce(u64, &AtomicBool) -> SceneMsg + Send + 'static,
    ) {
        if self.busy != Busy::No {
            return;
        }
        self.run += 1;
        self.cancel = Arc::new(AtomicBool::new(false));
        let (run, cancel) = (self.run, Arc::clone(&self.cancel));
        let started = std::thread::Builder::new()
            .name("concat scene".to_owned())
            .spawn(move || {
                let report = work(run, &cancel);
                on_ui(move |studio, _, _| studio.handle(Msg::Scene(report)));
            });
        match started {
            Ok(_) => self.busy = busy,
            Err(error) => log::error!("scene: no thread to work on: {error}"),
        }
    }

    fn pick(&mut self) {
        let Some(folder) = self.source.clone() else {
            return;
        };
        let prompt = self.prompt.clone();
        let language = language();
        self.start(Busy::Picking, move |run, cancel| SceneMsg::Picked {
            run,
            found: scene::gather(&folder)
                .map_err(Trouble::Folder)
                .and_then(|(images, sounds)| {
                    eyes::pick(&folder, &images, &sounds, &prompt, &language, cancel)
                        .map_err(Trouble::Eyes)
                }),
        });
    }

    /// Whether every row has its file, so the scene can be put together.
    fn complete(&self) -> bool {
        !self.choices.is_empty() && self.choices.iter().all(|choice| choice.file.is_some())
    }

    fn build(&mut self, parent: PathBuf) {
        if !self.complete() {
            return;
        }
        let files: Vec<_> = self
            .choices
            .iter()
            .filter_map(|choice| Some((choice.reference, choice.file.clone()?)))
            .collect();
        let (name, prompt) = (self.name.clone(), self.prompt.clone());
        self.start(Busy::Building, move |run, _| SceneMsg::Built {
            run,
            made: scene::build(&parent, &name, &prompt, &Settings::default(), &files).map(Box::new),
        });
    }

    fn review(&mut self, studio: &mut Studio) {
        let Some(scene) = self.scene.as_ref() else {
            return;
        };
        let Some(clip) = clip_to_check(studio) else {
            studio.notify(&t("scene.noClip"), true);
            return;
        };
        let (prompt, images) = (scene.prompt.clone(), scene.files(Kind::Image));
        let language = language();
        self.checked = None;
        self.start(Busy::Reviewing, move |run, cancel| SceneMsg::Reviewed {
            run,
            found: eyes::review(
                Path::new(&clip.path),
                &clip.seconds,
                &prompt,
                &images,
                &language,
                cancel,
            ),
            clip,
        });
    }

    fn go_to(&self, row: i32, studio: &mut Studio) {
        let Some((clip, wanted)) = self.checked.as_ref().and_then(|(clip, review)| {
            let finding = review.findings.get(usize::try_from(row).ok()?)?;
            Some((clip, *clip.seconds.get(finding.frame)?))
        }) else {
            return;
        };
        let doc = studio.committed();
        let at = crate::doc_view::items(doc)
            .into_iter()
            .find(|(id, _)| id.to_string() == clip.item)
            .and_then(|(_, item)| {
                nearest(
                    crate::doc_view::start_s(item),
                    crate::doc_view::len_s(item),
                    wanted,
                    |at| crate::doc_view::source_second(item, at),
                )
            });
        match at {
            Some(at) => {
                studio.pause();
                studio.seek(at as f32);
            }
            None => studio.notify(&t("scene.momentGone"), true),
        }
    }

    /// The card as Slint shows it.
    pub fn data(&self) -> SceneData {
        let model = |names: Vec<String>| -> ModelRc<SharedString> {
            ModelRc::new(VecModel::from(
                names
                    .into_iter()
                    .map(SharedString::from)
                    .collect::<Vec<_>>(),
            ))
        };
        let shown = |path: &Path| SharedString::from(&*path.to_string_lossy());
        let blank = Settings::default();
        let settings = self.scene.as_ref().map_or(&blank, |scene| &scene.settings);
        let (models, model_index) = options(MODELS, &settings.model);
        let (ratios, ratio_index) = options(&RATIOS, &settings.ratio);
        let (resolutions, resolution_index) = options(&RESOLUTIONS, &settings.resolution);
        let links: Vec<SceneLinkRow> = self
            .scene
            .iter()
            .flat_map(|scene| &scene.links)
            .map(|link| SceneLinkRow {
                reference: link.reference.to_string().into(),
                file: match &link.file {
                    Some(file) => file_name(file),
                    None => tf(
                        "scene.fileMissing",
                        &[&format!(
                            "{}{}",
                            link.reference.kind.stem(),
                            link.reference.number
                        )],
                    ),
                }
                .into(),
                sound: link.reference.kind == Kind::Audio,
                missing: link.file.is_none(),
                unused: !link.asked && link.file.is_some(),
            })
            .collect();
        let choices: Vec<SceneChoiceRow> = self
            .choices
            .iter()
            .map(|choice| SceneChoiceRow {
                reference: choice.reference.to_string().into(),
                file: choice
                    .file
                    .as_deref()
                    .map(file_name)
                    .unwrap_or_default()
                    .into(),
                why: choice.why.as_str().into(),
                sound: choice.reference.kind == Kind::Audio,
                sure: choice.sure,
            })
            .collect();
        let findings: Vec<SceneFindingRow> = self
            .checked
            .iter()
            .flat_map(|(_, review)| &review.findings)
            .map(|finding| {
                let second = (finding.frame as f64 * eyes::STEP) as u32;
                SceneFindingRow {
                    time: format!("{}:{:02}", second / 60, second % 60).into(),
                    what: finding.what.as_str().into(),
                    serious: finding.serious,
                }
            })
            .collect();
        SceneData {
            open: self.open,
            tab: self.tab,
            busy: self.busy != Busy::No,
            picking: self.busy == Busy::Picking,
            reviewing: self.busy == Busy::Reviewing,
            signed_out: self.signed_out,

            loaded: self.scene.is_some(),
            folder: self
                .scene
                .as_ref()
                .map(|scene| shown(&scene.folder))
                .unwrap_or_default(),
            scene_prompt: self
                .scene
                .as_ref()
                .map(|scene| scene.prompt.as_str().into())
                .unwrap_or_default(),
            missing: self.scene.as_ref().map_or(0, Scene::missing) as i32,
            ready: self.scene.as_ref().is_some_and(Scene::ready),
            models: model(models),
            model: model_index,
            duration: match settings.duration {
                0 => SharedString::default(),
                seconds => seconds.to_string().into(),
            },
            ratios: model(ratios),
            ratio: ratio_index,
            resolutions: model(resolutions),
            resolution: resolution_index,
            paid: settings.paid,
            limit: match settings.limit {
                0 => SharedString::default(),
                credits => credits.to_string().into(),
            },
            replaces: settings.replaces.is_some(),
            links: ModelRc::new(VecModel::from(links)),

            source: self.source.as_deref().map(shown).unwrap_or_default(),
            prompt: self.prompt.as_str().into(),
            name: self.name.as_str().into(),
            can_pick: self.source.is_some() && !self.prompt.trim().is_empty(),
            can_build: self.complete() && !self.name.trim().is_empty(),
            choices: ModelRc::new(VecModel::from(choices)),

            checked: self.checked.is_some(),
            clip: self
                .checked
                .as_ref()
                .map(|(clip, _)| clip.name.as_str().into())
                .unwrap_or_default(),
            summary: self
                .checked
                .as_ref()
                .map(|(_, review)| review.summary.as_str().into())
                .unwrap_or_default(),
            findings: ModelRc::new(VecModel::from(findings)),
        }
    }
}

/// Asks for a folder under the title `title`, and posts it as `then`.
fn ask_folder(title: String, then: fn(PathBuf) -> SceneMsg) {
    crate::host::after_dialog(
        move || platform::pick_folder(&title, ""),
        move |studio, _, _, folder| studio.handle(Msg::Scene(then(folder))),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_is_found_where_the_clip_is_now() {
        // From 4 s on the timeline, showing its file from second 10.
        let at = nearest(4.0, 6.0, 12.0, |at| 10.0 + (at - 4.0)).expect("there");
        assert!((at - 6.0).abs() < 0.04, "{at}");
        // Backwards, twice as fast.
        let at = nearest(0.0, 5.0, 4.0, |at| 10.0 - 2.0 * at).expect("there");
        assert!((at - 3.0).abs() < 0.04, "{at}");
    }

    #[test]
    fn a_moment_cut_away_is_not() {
        assert_eq!(nearest(4.0, 6.0, 2.0, |at| 10.0 + (at - 4.0)), None);
    }

    #[test]
    fn a_choice_of_the_files_own_is_kept() {
        assert_eq!(options(&RATIOS, "").1, -1);
        assert_eq!(options(&RATIOS, "16:9").1, 1);
        let (all, at) = options(&RATIOS, "5:4");
        assert_eq!(all[at as usize], "5:4");
        assert_eq!(chosen(&RATIOS, "5:4", at).as_deref(), Some("5:4"));
        assert_eq!(chosen(&RATIOS, "9:16", -1), None);
    }

    #[test]
    fn a_late_report_is_not_taken() {
        let mut pane = ScenePane {
            busy: Busy::Reviewing,
            run: 2,
            ..Default::default()
        };
        assert!(!pane.done(1));
        assert!(pane.done(2));
        assert!(!pane.done(2));
    }
}
