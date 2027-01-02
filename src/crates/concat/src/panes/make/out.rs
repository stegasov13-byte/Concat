// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The last step: the clip goes out to Instagram, and what became of those
//! before it comes back.
//!
//! Nothing is published but by the person's own press, and the bar over it
//! that asks once more.

use super::*;

/// How far back the clips are read.
const DAYS: u32 = 90;

/// What the step has got.
#[derive(Default)]
pub(super) struct Out {
    /// Where the last reading is kept.
    file: PathBuf,
    pub profile: Option<Profile>,
    /// The clip to publish.
    pub clip: Option<PathBuf>,
    /// 0 nothing, 1 reading, 2 publishing, 3 fetching a clip, 4 making
    /// a new version of one.
    pub busy: i32,
    pub cancel: Arc<AtomicBool>,
    /// Where the clip is, once it is out.
    pub link: String,
}

/// What [`Out::busy`] is at `stage`.
pub(super) fn busy(stage: instagram::Stage) -> i32 {
    match stage {
        instagram::Stage::Fetching => 3,
        instagram::Stage::Making => 4,
        instagram::Stage::Publishing => 2,
    }
}

impl Out {
    pub(super) fn open(data: &Path) -> Out {
        let file = data.join("instagram.json");
        let profile = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        Out {
            file,
            profile,
            ..Out::default()
        }
    }
}

impl Out {
    /// Lets go of what was read: another account is looked at.
    pub(super) fn forget(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if self.busy == 1 {
            self.busy = 0;
        }
        self.profile = None;
        let _ = std::fs::remove_file(&self.file);
    }

    fn covers(&self) -> PathBuf {
        self.file.with_file_name("instagram-covers")
    }

    /// Throws away the covers of clips that are not in the list any more.
    fn tidy(&self) {
        let kept: std::collections::BTreeSet<&Path> = self
            .profile
            .iter()
            .flat_map(|profile| &profile.reels)
            .map(|reel| reel.picture.as_path())
            .collect();
        let there = std::fs::read_dir(self.covers()).into_iter().flatten();
        for file in there.filter_map(|entry| entry.ok().map(|entry| entry.path())) {
            if !kept.contains(file.as_path()) {
                let _ = std::fs::remove_file(file);
            }
        }
    }
}

impl MakePane {
    pub(super) fn press_out(&mut self, act: MakeAct, at: usize, studio: &mut Studio) {
        match act {
            MakeAct::OutLoad => {
                if self.out.busy != 0 {
                    return;
                }
                self.out.cancel = Arc::default();
                let cancel = Arc::clone(&self.out.cancel);
                self.out.busy = 1;
                let (wanted, covers) = (self.account().to_owned(), self.out.covers());
                if !start(move || {
                    let found = instagram::profile(DAYS, &wanted, &covers, &cancel);
                    tell(MakeMsg::ReelsRead(wanted, found));
                }) {
                    self.out.busy = 0;
                }
            }
            MakeAct::OutChoose => crate::host::pick_files_then(
                t("make.chooseClip"),
                Some((t("make.chooseClip"), &["mp4", "mov"])),
                |studio, _, _, paths| {
                    if let Some(path) = paths.into_iter().next() {
                        studio.handle(Msg::Make(MakeMsg::OutChosen(path)));
                    }
                },
            ),
            MakeAct::OutPublish => {
                if self.out.busy != 0 {
                    return;
                }
                if self.out.clip.is_none() {
                    self.trouble(t("make.chooseClipFirst"), studio);
                } else if self.out.profile.is_none() {
                    // The account is what the reading finds out.
                    self.trouble(t("make.readReelsFirst"), studio);
                } else {
                    self.confirm = Some(Confirm::Publish);
                }
            }
            MakeAct::OutAgain => {
                if self.out.busy == 0
                    && let Some(reel) = self.reel(at)
                {
                    self.confirm = Some(Confirm::Again(Box::new(reel.clone())));
                }
            }
            MakeAct::OutTable => self.write_table(),
            MakeAct::OutFetch => {
                let Some((project, folder)) = self.folder(studio) else {
                    return;
                };
                let Some(reel) = self.reel(at).cloned() else {
                    return;
                };
                if self.out.busy != 0 {
                    return;
                }
                self.out.busy = 3;
                if !start(move || {
                    let found = instagram::fetch(&reel, &folder);
                    tell(MakeMsg::ReelFetched(project, found));
                }) {
                    self.out.busy = 0;
                }
            }
            MakeAct::OutOpen => {
                // The row before the first is the clip just published.
                let link = self
                    .reel(at)
                    .map_or_else(|| self.out.link.clone(), |reel| reel.link.clone());
                if link.starts_with("https://")
                    && let Err(error) = crate::platform::open_link(&link)
                {
                    self.trouble(error, studio);
                }
            }
            _ => {}
        }
    }

    fn reel(&self, at: usize) -> Option<&instagram::Reel> {
        self.out.profile.as_ref()?.reels.get(at)
    }

    /// `wanted` is the account it was asked of, empty for whichever there is.
    pub(super) fn reels_read(
        &mut self,
        wanted: &str,
        found: Result<Profile, EyesError>,
        studio: &mut Studio,
    ) {
        // Another one was chosen meanwhile, and is being read.
        let other = match &found {
            Ok(profile) if wanted.is_empty() => {
                !self.account().is_empty() && profile.id != self.account()
            }
            Err(EyesError::Cancelled) if wanted.is_empty() => !self.account().is_empty(),
            _ => wanted != self.account() && !wanted.is_empty(),
        };
        if other {
            return;
        }
        self.out.busy = 0;
        match found {
            // The connector has no account.
            Ok(profile) if profile.id.is_empty() => {
                self.mine.none = true;
                self.out.forget();
                self.choose_account(String::new(), String::new(), studio);
            }
            Ok(profile) => {
                self.mine.none = false;
                self.choose_account(profile.id.clone(), profile.name.clone(), studio);
                let written = serde_json::to_string(&profile)
                    .map_err(std::io::Error::from)
                    .and_then(|text| std::fs::write(&self.out.file, text));
                if let Err(error) = written {
                    log::warn!("make: {}: {error}", self.out.file.display());
                }
                self.out.profile = Some(profile);
                self.out.tidy();
            }
            Err(error) => {
                if let Some(said) = eyes_trouble(&error) {
                    self.trouble(tf("make.instagramFailed", &[&said]), studio);
                }
            }
        }
    }

    pub(super) fn reel_fetched(
        &mut self,
        project: &Path,
        found: Result<PathBuf, String>,
        studio: &mut Studio,
    ) {
        self.out.busy = 0;
        if self.project.as_deref() != Some(project) {
            return;
        }
        match found.and_then(|file| into_bin(studio, &file).map(|_| file)) {
            Ok(file) => studio.notify(&tf("make.inProject", &[&file_name(&file)]), false),
            Err(error) => self.trouble(tf("scene.fileFailed", &[&error]), studio),
        }
    }

    /// Sends the clip out. Only [`Confirm::Publish`] leads here.
    pub(super) fn publish(&mut self, studio: &mut Studio) {
        let (Some(clip), Some(profile)) = (self.out.clip.clone(), &self.out.profile) else {
            return;
        };
        let (id, caption) = (profile.id.clone(), self.steps.caption.clone());
        self.out.cancel = Arc::default();
        let cancel = Arc::clone(&self.out.cancel);
        self.out.busy = 2;
        self.out.link.clear();
        // From now on it may be out, whatever comes back.
        if !self.steps.published.contains(&clip) {
            self.steps.published.push(clip.clone());
            self.save(studio);
        }
        if start(move || {
            tell(MakeMsg::Published(instagram::publish(
                &id, &clip, &caption, 0.0, &cancel,
            )));
        }) {
            studio.notify(&t("make.publishing"), false);
        } else {
            self.out.busy = 0;
        }
    }

    /// Makes a new version of `reel` and sends it out. Only
    /// [`Confirm::Again`] leads here.
    pub(super) fn again(&mut self, reel: instagram::Reel, studio: &mut Studio) {
        let Some(id) = self.out.profile.as_ref().map(|profile| profile.id.clone()) else {
            return;
        };
        if self.out.busy != 0 {
            return;
        }
        let folder = self.out.file.with_file_name("instagram-new");
        let counter = concat_host::unique::counter(&studio.host.dirs.config);
        self.out.cancel = Arc::default();
        let cancel = Arc::clone(&self.out.cancel);
        self.out.busy = busy(instagram::Stage::Fetching);
        self.out.link.clear();
        if start(move || {
            let found = instagram::again(&id, &reel, &folder, counter, &cancel, &|stage| {
                tell(MakeMsg::AgainStage(stage));
            });
            tell(MakeMsg::AgainDone(found));
        }) {
            studio.notify(&t("make.againStarted"), false);
        } else {
            self.out.busy = 0;
        }
    }

    pub(super) fn again_done(
        &mut self,
        found: Result<String, instagram::AgainError>,
        studio: &mut Studio,
    ) {
        use instagram::AgainError;
        let found = match found {
            Ok(link) => Ok(link),
            Err(AgainError::Publish(error)) => Err(error),
            Err(AgainError::Fetch(error)) => {
                self.out.busy = 0;
                return self.trouble(tf("make.againStale", &[&error]), studio);
            }
            Err(AgainError::Make(error)) => {
                self.out.busy = 0;
                return self.trouble(tf("make.againFailed", &[&error]), studio);
            }
        };
        // The clip chosen for publishing is another one and stays chosen.
        let clip = self.out.clip.take();
        self.published(found, studio);
        self.out.clip = clip;
    }

    pub(super) fn published(&mut self, found: Result<String, EyesError>, studio: &mut Studio) {
        self.out.busy = 0;
        match found {
            Ok(link) => {
                self.out.link = link;
                // Not sent a second time by a second press.
                self.out.clip = None;
                studio.notify(&t("make.published"), false);
                notice::show(&t("make.title"), &t("make.published"));
            }
            // One that was stopped may be out all the same.
            Err(error) => {
                let said = eyes_trouble(&error).unwrap_or_default();
                self.trouble(tf("make.publishFailed", &[&said]), studio);
            }
        }
    }

    /// Writes the clips as a table for Excel, where the person says.
    fn write_table(&self) {
        let Some(profile) = &self.out.profile else {
            return;
        };
        let titles = [
            t("make.colDay"),
            t("make.colCaption"),
            t("make.colViews"),
            t("make.colLikes"),
            t("make.colComments"),
            t("make.colShares"),
            t("make.colSaved"),
            t("make.colWatched"),
            t("make.colSkipped"),
            t("make.colLink"),
        ];
        let folder = self.project.clone().unwrap_or_default();
        let table = instagram::table(&profile.reels, &titles);
        let title = t("make.table");
        crate::host::after_dialog(
            move || crate::platform::save_file(&title, &folder, "Instagram.csv", ("CSV", &["csv"])),
            move |studio, _, _, path| {
                let shown = std::fs::write(&path, table)
                    .map_err(|error| tf("scene.fileFailed", &[&error]))
                    .and_then(|()| crate::platform::reveal(&path.to_string_lossy()));
                if let Err(error) = shown {
                    studio.notify(&error, true);
                }
            },
        );
    }
}
