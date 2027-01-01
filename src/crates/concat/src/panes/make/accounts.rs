// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The two pages of the settings that are the Create card's: every
//! sign-in in one place, and what Claude goes by.
//!
//! Signing in happens on the sites' own pages, in a window nothing drives.
//! No password is seen here.

use super::*;

/// What is being signed in to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signing {
    /// The Dreamina account of this name.
    Dreamina(String),
    Flow,
}

impl MakePane {
    /// Writes down what the person set for every project, and goes by it.
    pub(super) fn keep_personal(&mut self, studio: &mut Studio) {
        self.personal.take_effect();
        if let Err(error) = self.personal.save(&self.config) {
            studio.notify(&tf("scene.fileFailed", &[&error]), true);
        }
    }

    /// Whether the settings show one of the pages this fills.
    pub(super) fn in_settings(studio: &Studio) -> bool {
        studio.settings.open && [ACCOUNTS_PAGE, CLAUDE_PAGE].contains(&studio.settings.tab)
    }

    fn account_at(&self, at: usize) -> Option<String> {
        let queue = self.queue.as_ref()?;
        queue.accounts().get(at).map(|held| held.name.clone())
    }

    /// The row of the account that is used: the one chosen, or the only one
    /// there is.
    pub(super) fn account_row(&self) -> Option<usize> {
        self.account
            .or_else(|| (self.queue.as_ref()?.accounts().len() == 1).then_some(0))
    }

    /// Its name.
    pub(super) fn account_used(&self) -> Option<String> {
        self.account_at(self.account_row()?)
    }

    /// Opens the window to sign in to `which`, until the person says that
    /// they are through.
    fn sign_in(&mut self, which: Signing, studio: &mut Studio) {
        if self.signing.is_some() || self.looking {
            return;
        }
        // Two windows on one profile do not start.
        if self.running.is_some() || self.flow.is_some() || self.quoting.is_some() {
            studio.notify(&t("make.busyNow"), true);
            return;
        }
        let Some(queue) = self.queue.clone() else {
            return;
        };
        let done = Arc::new(AtomicBool::new(false));
        self.signing = Some((which.clone(), Arc::clone(&done)));
        if !start(move || {
            let ended = match &which {
                Signing::Dreamina(name) => queue.sign_in(name, &done),
                Signing::Flow => queue.sign_in_to(flow::PROFILE, flow::HOME, &done),
            };
            tell(MakeMsg::SignedIn(which, ended));
        }) {
            self.signing = None;
        }
    }

    pub(super) fn signed_in(
        &mut self,
        which: Signing,
        ended: Result<(), SiteError>,
        studio: &mut Studio,
    ) {
        self.signing = None;
        if let Err(error) = ended {
            studio.notify(&site_trouble(&error), true);
            return;
        }
        // Whether it came to anything is seen on the site, not believed.
        match which {
            Signing::Dreamina(name) => self.look(name),
            Signing::Flow => self.look_flow(),
        }
    }

    fn look(&mut self, account: String) {
        if self.looking || self.running.is_some() || self.signing.is_some() {
            return;
        }
        let Some(queue) = self.queue.clone() else {
            return;
        };
        self.looking = true;
        if !start(move || {
            let found = queue.look(&account, &AtomicBool::new(false));
            queue.close_windows();
            tell(MakeMsg::Looked(account, found));
        }) {
            self.looking = false;
        }
    }

    fn look_flow(&mut self) {
        if self.looking || self.running.is_some() || self.flow.is_some() {
            return;
        }
        let Some(queue) = self.queue.clone() else {
            return;
        };
        self.looking = true;
        if !start(move || {
            let found = queue.in_profile(flow::PROFILE, flow::HOME, flow::signed_in);
            queue.close_windows();
            tell(MakeMsg::FlowLooked(found));
        }) {
            self.looking = false;
        }
    }

    fn look_claude(&mut self) {
        if self.claude == 3 {
            return;
        }
        self.claude = 3;
        if !start(|| {
            tell(MakeMsg::ClaudeLooked(eyes::known(&AtomicBool::new(false))));
        }) {
            self.claude = 0;
        }
    }

    fn open_page(&mut self, page: i32) {
        if self.claude == 0 {
            self.look_claude();
        }
        on_ui(move |studio, _, _| {
            studio.handle(Msg::Settings(SettingsMsg::Open));
            studio.handle(Msg::Settings(SettingsMsg::PageChanged(page)));
        });
    }

    pub(super) fn press_settings(&mut self, act: MakeAct, at: usize, studio: &mut Studio) {
        match act {
            MakeAct::OpenAccounts => self.open_page(ACCOUNTS_PAGE),
            MakeAct::OpenRules => self.open_page(CLAUDE_PAGE),
            // The row after the last is a new account.
            MakeAct::SignIn => {
                let name = match self.account_at(at) {
                    Some(name) => name,
                    None => {
                        let Some(queue) = &self.queue else { return };
                        let name = queue.free_account();
                        if let Err(error) = queue.add_account(&name) {
                            studio.notify(&site_trouble(&error), true);
                            return;
                        }
                        name
                    }
                };
                self.sign_in(Signing::Dreamina(name), studio);
            }
            MakeAct::SignInDone => {
                if let Some((_, done)) = &self.signing {
                    done.store(true, Ordering::Relaxed);
                }
            }
            MakeAct::LookAccount => {
                if let Some(name) = self.account_at(at) {
                    self.look(name);
                }
            }
            MakeAct::RemoveAccount => {
                self.renaming = None;
                self.removing = Some(at);
            }
            MakeAct::RemoveSure => self.remove_account(at, studio),
            MakeAct::RenameAccount => {
                self.removing = None;
                self.account_name = self.account_at(at).unwrap_or_default();
                self.renaming = Some(at);
            }
            MakeAct::SaveName => {
                let name = self.account_name.trim().to_owned();
                if let (Some(queue), Some(old)) = (&self.queue, self.account_at(at))
                    && !name.is_empty()
                    && let Err(error) = queue.rename_account(&old, &name)
                {
                    studio.notify(&site_trouble(&error), true);
                }
                self.renaming = None;
            }
            MakeAct::LeaveAccount => {
                self.renaming = None;
                self.removing = None;
            }

            MakeAct::SignInClaude => match eyes::sign_in() {
                Ok(()) => {
                    self.signed_out = false;
                    self.claude = 0;
                    studio.notify(&t("scene.signInOpened"), false);
                }
                Err(error) => {
                    if let Some(said) = eyes_trouble(&error) {
                        studio.notify(&said, true);
                    }
                }
            },
            MakeAct::LookClaude => self.look_claude(),
            MakeAct::SignInFlow => self.sign_in(Signing::Flow, studio),
            MakeAct::CloseFlow => {
                if let Some(cancel) = &self.flow {
                    cancel.store(true, Ordering::Relaxed);
                }
            }

            MakeAct::KeepKey => {
                match lumean::keep_key(&self.config, &std::mem::take(&mut self.key)) {
                    Ok(()) => {
                        self.has_key = lumean::key(&self.config).is_some();
                        self.read_voices();
                    }
                    Err(error) => studio.notify(&tf("scene.fileFailed", &[&error]), true),
                }
            }
            MakeAct::ChangeKey => self.has_key = false,
            MakeAct::ReadVoices => self.read_voices(),

            MakeAct::FetchSkills => {
                let Some(skills) = self.skills.clone() else {
                    return;
                };
                self.skill = None;
                start(move || {
                    let found = skills.fetch(true);
                    on_ui(move |studio, _, _| match found {
                        Ok(found) if !found.own.is_empty() => studio.notify(
                            &tf(
                                "make.skillsOwn",
                                &[&found.came, &found.own.len(), &found.own.join(", ")],
                            ),
                            false,
                        ),
                        Ok(found) => {
                            studio.notify(&tf("make.skillsFetched", &[&found.came]), false);
                        }
                        Err(error) => studio.notify(&tf("scene.fileFailed", &[&error]), true),
                    });
                });
            }
            MakeAct::FetchSkill => {
                let (Some(skills), Some(name)) = (self.skills.clone(), self.skill_name()) else {
                    return;
                };
                self.skill = None;
                start(move || {
                    let found = skills.fetch_over(&name);
                    on_ui(move |studio, _, _| match found {
                        Ok(found) if found.came > 0 => {
                            studio.notify(&tf("make.skillTaken", &[&name]), false);
                        }
                        Ok(_) => studio.notify(&tf("make.skillNotThere", &[&name]), true),
                        Err(error) => studio.notify(&tf("scene.fileFailed", &[&error]), true),
                    });
                });
            }
            MakeAct::ShowSkills => {
                if let Some(skills) = &self.skills
                    && let Err(error) =
                        crate::platform::open_link(&skills.folder().to_string_lossy())
                {
                    studio.notify(&error, true);
                }
            }
            MakeAct::SaveSkill => {
                if let (Some(skills), Some(name)) = (&self.skills, self.skill_name()) {
                    match skills.edit(&name, &self.skill_text) {
                        Ok(()) => studio.notify(&tf("make.skillSaved", &[&name]), false),
                        Err(error) => studio.notify(&tf("scene.fileFailed", &[&error]), true),
                    }
                }
            }
            MakeAct::RemoveSkill => {
                if let (Some(skills), Some(name)) = (&self.skills, self.skill_name()) {
                    if let Err(error) = skills.remove(&name) {
                        studio.notify(&tf("scene.fileFailed", &[&error]), true);
                        return;
                    }
                    self.skill = None;
                    self.personal.placed.remove(&name);
                    self.keep_personal(studio);
                }
            }
            MakeAct::ResetStep => {
                self.personal.steps.remove(&self.rule_step);
                self.keep_personal(studio);
            }
            _ => {}
        }
    }

    fn remove_account(&mut self, at: usize, studio: &mut Studio) {
        self.removing = None;
        // A window is open on a profile then.
        if self.signing.is_some() || self.looking {
            studio.notify(&t("make.busyNow"), true);
            return;
        }
        let (Some(queue), Some(name)) = (&self.queue, self.account_at(at)) else {
            return;
        };
        match queue.remove_account(&name) {
            Ok(true) => {
                // The one chosen is known by its row.
                self.account = match self.account {
                    Some(chosen) if chosen == at => None,
                    Some(chosen) if chosen > at => Some(chosen - 1),
                    chosen => chosen,
                };
            }
            Ok(false) => studio.notify(&t("make.accountBusy"), true),
            Err(error) => studio.notify(&site_trouble(&error), true),
        }
    }

    pub(super) fn skill_name(&self) -> Option<String> {
        self.skills.as_ref()?.names().get(self.skill?).cloned()
    }

    pub(super) fn chose_setting(&mut self, pick: MakePick, at: usize, studio: &mut Studio) {
        let model = eyes::MODELS.get(at).copied().unwrap_or("").to_owned();
        match pick {
            MakePick::ModelWrite => self.personal.models.write = model,
            MakePick::ModelLook => self.personal.models.look = model,
            MakePick::ModelSmall => self.personal.models.small = model,
            MakePick::RuleStep => {
                self.rule_step = at.min(Step::ALL.len() - 1);
                return;
            }
            MakePick::Skill => {
                self.skill = Some(at);
                self.skill_text = self
                    .skill_name()
                    .and_then(|name| self.skills.as_ref()?.read(&name))
                    .unwrap_or_default();
                return;
            }
            // By the set, on every step, then on one of them.
            MakePick::SkillPlace => {
                let Some(name) = self.skill_name() else {
                    return;
                };
                match at.checked_sub(1) {
                    Some(step) => {
                        self.personal.placed.insert(name, step);
                    }
                    None => {
                        self.personal.placed.remove(&name);
                    }
                }
            }
            _ => return,
        }
        self.keep_personal(studio);
    }
}
