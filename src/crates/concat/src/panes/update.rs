// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The button that puts a newer version in this one's place, and its card.
//!
//! The newest release is asked about when the program starts and every few
//! hours after. Nothing is fetched or replaced before the person presses;
//! see [`concat_host::updates`].

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use concat_core::Halt;
use concat_host::updates::{self, Installed, Offer, PackageKind};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::App;
use crate::host::{on_ui, spawn_long};
use crate::i18n::{t, tf};
use crate::studio::Studio;
use crate::ui::{Update, UpdateStage};

/// Once the window has held this long, the update that brought it worked.
const SETTLED: Duration = Duration::from_secs(4);
/// How often the newest release is asked about.
const AGAIN: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Default)]
struct State {
    offer: Option<Offer>,
    /// The package, fetched and checked.
    package: Option<PathBuf>,
    /// It is being fetched or put in place.
    at_work: bool,
    turns: Option<slint::Timer>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Called once the window is up.
pub fn start(app: &App) {
    app.global::<Update>()
        .on_install(|| on_ui(|studio, app, _| install(studio, app)));
    slint::Timer::single_shot(SETTLED, || {
        on_ui(|studio, _, _| {
            updates::arrived(&studio.host.dirs);
            look();
        });
    });
    let turns = slint::Timer::default();
    turns.start(slint::TimerMode::Repeated, AGAIN, look);
    STATE.with_borrow_mut(|state| state.turns = Some(turns));
}

/// Asks the newest release; without an answer nothing is shown.
fn look() {
    if STATE.with_borrow(|state| state.at_work) {
        return;
    }
    let language = crate::i18n::current();
    spawn_long(
        move || updates::look(&language),
        |_, app, _, found| match found {
            Ok(Some(offer)) => show(app, offer),
            Ok(None) => {}
            Err(error) => log::info!("update: the newest version is not known: {error}"),
        },
    );
}

/// A date as it is written here: 02.01.2027.
fn day(published: &str) -> String {
    match published.split('-').collect::<Vec<_>>().as_slice() {
        [year, month, day] => format!("{day}.{month}.{year}"),
        _ => published.to_owned(),
    }
}

fn show(app: &App, offer: Offer) {
    let card = app.global::<Update>();
    let megabytes = offer.package.bytes.div_ceil(1_000_000);
    card.set_about(
        tf(
            "update.about",
            &[
                &offer.version,
                &day(&offer.published),
                &megabytes,
                &updates::Version::current(),
            ],
        )
        .into(),
    );
    let notes: Vec<SharedString> = offer.notes.iter().map(Into::into).collect();
    card.set_notes(ModelRc::new(VecModel::from(notes)));
    card.set_offered(true);
    STATE.with_borrow_mut(|state| {
        if state.offer.as_ref() != Some(&offer) {
            state.package = None;
        }
        state.offer = Some(offer);
    });
}

fn stage(app: &App, stage: UpdateStage, said: String) {
    let card = app.global::<Update>();
    card.set_stage(stage);
    card.set_said(said.into());
}

/// What would be broken off by closing the program now.
fn at_work(studio: &Studio) -> bool {
    studio.make.at_work() || studio.export.phase == crate::ui::ExportPhase::Running
}

/// The button: fetches the package, then puts it in place.
fn install(studio: &mut Studio, app: &App) {
    if at_work(studio) {
        stage(app, UpdateStage::Offered, t("update.busy"));
        return;
    }
    let (offer, package) = STATE.with_borrow_mut(|state| {
        if state.at_work {
            return (None, None);
        }
        state.at_work = state.offer.is_some();
        (state.offer.clone(), state.package.clone())
    });
    let Some(offer) = offer else { return };
    if let Some(package) = package.filter(|file| file.is_file()) {
        replace(package, app);
        return;
    }
    app.global::<Update>().set_share(0.0);
    stage(app, UpdateStage::Fetching, String::new());
    let folder = updates::folder(&studio.host.dirs);
    spawn_long(
        move || {
            let mut told = 0;
            updates::download_package(
                &offer.package,
                &folder,
                &AtomicBool::new(false),
                &mut |come, all| {
                    let share = come * 100 / all.max(1);
                    if share != told {
                        told = share;
                        on_ui(move |_, app, _| {
                            app.global::<Update>().set_share(share as f32 / 100.0);
                        });
                    }
                },
            )
        },
        |studio, app, _, fetched| match fetched {
            Ok(package) => {
                STATE.with_borrow_mut(|state| state.package = Some(package.clone()));
                if at_work(studio) {
                    STATE.with_borrow_mut(|state| state.at_work = false);
                    stage(app, UpdateStage::Offered, t("update.busy"));
                } else {
                    replace(package, app);
                }
            }
            Err(error) => {
                STATE.with_borrow_mut(|state| state.at_work = false);
                let why = match error {
                    Halt::Cancelled => String::new(),
                    Halt::Failed(why) => why,
                };
                log::warn!("update: not fetched: {why}");
                stage(app, UpdateStage::Failed, tf("update.notFetched", &[&why]));
            }
        },
    );
}

/// Puts `package` in this build's place and starts it.
fn replace(package: PathBuf, app: &App) {
    stage(app, UpdateStage::Replacing, String::new());
    spawn_long(
        move || {
            let kind = updates::installed_as().unwrap_or(PackageKind::Dmg);
            updates::install(&package, kind)
        },
        |studio, app, _, put| {
            STATE.with_borrow_mut(|state| state.at_work = false);
            match put {
                Ok(Installed::Replaced | Installed::InstallerRunning) => {
                    let dirs = studio.host.dirs.clone();
                    super::settings::quit_for_switch("for an update", move || {
                        if let Err(error) = updates::relaunch(&dirs) {
                            log::error!("update: not started again: {error}; start it by hand");
                        }
                    });
                }
                Ok(Installed::Opened) => stage(app, UpdateStage::Failed, t("update.byHand")),
                Err(error) => {
                    log::warn!("update: not put in place: {error}");
                    let said = format!("{} {error}", t("update.byHand"));
                    stage(app, UpdateStage::Failed, said);
                }
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::day;

    #[test]
    fn a_day_is_written_the_way_it_is_here() {
        assert_eq!(day("2027-01-02"), "02.01.2027");
        assert_eq!(day(""), "");
    }
}
