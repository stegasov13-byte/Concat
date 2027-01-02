// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The person's own Instagram on the launch screen: how it does, their clips
//! and the trial reels, and which account all of it is about.

use super::*;
use crate::ui::{MakeMineRow, MakeReelRow};
use concat_host::instagram::{Sums, sums};
use concat_host::trends::Study;

/// The days the overview is about.
const MONTH: i64 = 30;
/// How many of the best clips it shows.
const BEST: usize = 3;
/// Where the connector is signed in to, when it does not say itself.
const CONNECTOR: &str = "https://onboard.windsor.ai/";

/// The pages behind the tabs.
pub(super) const OVERVIEW: i32 = 0;
pub(super) const TRIALS: i32 = 2;

/// The state of the page.
#[derive(Default)]
pub(super) struct Mine {
    /// The launch screen shows it, and which of its tabs.
    pub open: bool,
    pub tab: i32,
    file: PathBuf,
    /// Claude's advice, and of which account.
    advice: Option<(String, Study)>,
    studying: bool,
    /// The accounts there are, while one is chosen.
    pub choosing: bool,
    pub accounts: Vec<(String, String)>,
    /// The address to connect at is being asked for.
    connecting: bool,
    /// The connector was read and has no account.
    pub none: bool,
    /// It is read by itself once, the first time it is looked at.
    looked: bool,
}

impl Mine {
    pub(super) fn open(dirs: &AppDirs) -> Mine {
        let file = dirs.data.join("instagram-advice.json");
        let advice = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        Mine {
            file,
            advice,
            ..Mine::default()
        }
    }
}

impl MakePane {
    /// Shows the page at `tab`.
    pub(super) fn show_mine(&mut self, tab: i32) {
        self.mine.open = true;
        self.mine.tab = tab;
        self.talking = false;
        self.dropping = None;
    }

    pub(super) fn press_mine(&mut self, act: MakeAct, at: usize, studio: &mut Studio) {
        match act {
            MakeAct::MineShow => {
                self.show_mine(OVERVIEW);
                if !std::mem::replace(&mut self.mine.looked, true) && self.out.profile.is_none() {
                    self.press_out(MakeAct::OutLoad, 0, studio);
                }
            }
            MakeAct::MineAccounts => {
                self.mine.choosing = !self.mine.choosing;
                if self.mine.choosing {
                    self.check_account(studio);
                }
            }
            MakeAct::MineAccount => {
                let Some((id, name)) = self.mine.accounts.get(at).cloned() else {
                    return;
                };
                self.mine.choosing = false;
                if self.out.profile.as_ref().is_some_and(|held| held.id == id) {
                    return;
                }
                self.choose_account(id, name, studio);
                // What was read is the other account's.
                self.out.forget();
                self.press_out(MakeAct::OutLoad, 0, studio);
            }
            MakeAct::MineConnect => {
                if std::mem::replace(&mut self.mine.connecting, true) {
                    return;
                }
                if !start(|| {
                    tell(MakeMsg::MineConnect(instagram::connect_address(
                        &AtomicBool::new(false),
                    )));
                }) {
                    self.mine.connecting = false;
                }
            }
            MakeAct::MineStudy => self.study_mine(studio),
            MakeAct::MineCopies => {
                let reel = self
                    .out
                    .profile
                    .as_ref()
                    .and_then(|held| held.reels.get(at));
                if let Some(reel) = reel.cloned() {
                    self.prepare_trials(trial::Source::Reel(Box::new(reel)), studio);
                }
            }
            _ => {}
        }
    }

    pub(super) fn mine_connect(&mut self, found: Result<String, EyesError>, studio: &mut Studio) {
        self.mine.connecting = false;
        let address = found.unwrap_or_else(|error| {
            log::warn!("make: no address to connect at: {error:?}");
            CONNECTOR.to_owned()
        });
        match crate::platform::open_link(&address) {
            Ok(()) => studio.notify(&t("mine.connectThen"), false),
            Err(error) => studio.notify(&error, true),
        }
    }

    fn study_mine(&mut self, studio: &mut Studio) {
        let Some(profile) = self.out.profile.clone() else {
            return;
        };
        if self.mine.studying || profile.reels.is_empty() {
            return;
        }
        self.mine.studying = true;
        let language = language();
        if !start(move || {
            let never = AtomicBool::new(false);
            let found = eyes::own_reels(&profile.reels, &language, &never);
            tell(MakeMsg::MineStudied(profile.id, found));
        }) {
            self.mine.studying = false;
            studio.notify(&t("trends.notStudied"), true);
        }
    }

    pub(super) fn mine_studied(
        &mut self,
        id: String,
        found: Result<Study, EyesError>,
        studio: &mut Studio,
    ) {
        self.mine.studying = false;
        match found {
            Ok(study) => {
                let advice = (id, study);
                let written = serde_json::to_string(&advice)
                    .map_err(std::io::Error::from)
                    .and_then(|text| std::fs::write(&self.mine.file, text));
                if let Err(error) = written {
                    log::warn!("make: {}: {error}", self.mine.file.display());
                }
                self.mine.advice = Some(advice);
            }
            Err(error) => {
                if let Some(said) = eyes_trouble(&error) {
                    studio.notify(&said, true);
                }
            }
        }
    }

    /// What the page shows, its tab of trial reels aside.
    pub(super) fn mine_data(&self, data: &mut MakeData) {
        let mine = &self.mine;
        if !mine.open {
            return;
        }
        data.mine = true;
        data.mine_tab = mine.tab;
        data.mine_none = mine.none;
        data.mine_connecting = mine.connecting;
        data.mine_studying = mine.studying;
        data.mine_choosing = mine.choosing;
        data.mine_accounts = show::put_names(
            &self.lists.mine_accounts,
            mine.accounts.iter().map(|(_, name)| name.clone()),
        );
        data.mine_doing = match self.out.busy {
            1 => t("mine.reading"),
            3 => t("make.fetchingReel"),
            4 => t("unique.making"),
            2 => t("make.publishing"),
            _ if mine.connecting => t("mine.connecting"),
            _ => String::new(),
        }
        .into();
        data.trial_news = self.trial_news().into();
        let Some(profile) = &self.out.profile else {
            return;
        };
        let now = sums(&profile.reels, MONTH, 0);
        let before = sums(&profile.reels, 2 * MONTH, MONTH);
        let (numbers, notes) = told(&now, &before, &profile.reels);
        data.mine_numbers = show::put_names(&self.lists.mine_numbers, numbers);
        data.mine_notes = show::put_names(&self.lists.mine_notes, notes);
        let mut order: Vec<usize> = (0..profile.reels.len()).collect();
        order.sort_by_key(|at| std::cmp::Reverse(profile.reels[*at].views));
        let best = order.into_iter().take(BEST).map(|at| {
            let reel = &profile.reels[at];
            MakeMineRow {
                at: at as i32,
                shown: self.cover_of(reel),
                title: tf("mine.views", &[&show::short(Some(reel.views))]).into(),
                note: if reel.watched > 0.0 {
                    tf("mine.watched", &[&show::tenth(reel.watched)])
                } else {
                    show::since(&reel.day)
                }
                .into(),
            }
        });
        data.mine_best = show::put(&self.lists.mine_best, best.collect());
        if let Some((id, study)) = &mine.advice
            && *id == profile.id
        {
            data.mine_summary = study.summary.as_str().into();
            data.mine_works = show::points(&study.works);
            data.mine_ideas = show::points(&study.ideas);
        }
    }

    pub(super) fn cover_of(&self, reel: &instagram::Reel) -> slint::Image {
        if reel.picture.as_os_str().is_empty() {
            slint::Image::default()
        } else {
            self.small(&reel.picture)
        }
    }

    pub(super) fn reel_row(&self, reel: &instagram::Reel) -> MakeReelRow {
        let likes = reel
            .likes
            .map_or_else(|| "–".to_owned(), |likes| likes.to_string());
        MakeReelRow {
            day: reel.day.as_str().into(),
            when: show::since(&reel.day).into(),
            // Only its own page has room for a picture.
            shown: if self.mine.open {
                self.cover_of(reel)
            } else {
                slint::Image::default()
            },
            caption: reel.caption.replace('\n', " ").into(),
            numbers: tf(
                "make.reelNumbers",
                &[
                    &reel.views,
                    &likes,
                    &reel.shares,
                    &format!("{:.1}", reel.watched),
                    &format!("{:.0}", reel.skipped),
                ],
            )
            .into(),
        }
    }
}

/// The four numbers of the month, and a word on each.
fn told(now: &Sums, before: &Sums, reels: &[instagram::Reel]) -> ([String; 4], [String; 4]) {
    let dash = || "–".to_owned();
    // Only where there is a month before to compare with.
    let change = if before.views > 0 && now.views > 0 {
        let share = (now.views as f64 / before.views as f64 - 1.0) * 100.0;
        if share >= 0.0 {
            tf("mine.more", &[&format!("{share:.0}")])
        } else {
            tf("mine.fewer", &[&format!("{:.0}", -share)])
        }
    } else {
        tf("mine.clips", &[&now.clips])
    };
    let longest = reels.iter().map(|reel| reel.watched).fold(0.0, f64::max);
    (
        [
            show::short(Some(now.views)),
            if now.watched > 0.0 {
                tf("format.seconds", &[&show::tenth(now.watched)])
            } else {
                dash()
            },
            if now.skipped > 0.0 {
                format!("{:.0} %", now.skipped)
            } else {
                dash()
            },
            show::short(Some(now.shares)),
        ],
        [
            change,
            if longest > 0.0 {
                tf("mine.longest", &[&show::tenth(longest)])
            } else {
                String::new()
            },
            t("mine.less"),
            t("mine.moreIsBetter"),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_month_is_compared_only_with_one_there_was() {
        crate::i18n::in_language("ru", || {
            let now = Sums {
                clips: 4,
                views: 120_000,
                shares: 1260,
                watched: 11.4,
                skipped: 34.0,
            };
            let (numbers, notes) = told(&now, &Sums::default(), &[]);
            assert_eq!(numbers[0], "120 тыс.");
            assert_eq!(numbers[1], "11,4 с");
            assert_eq!(numbers[2], "34 %");
            assert!(notes[0].contains('4'), "{}", notes[0]);
            let before = Sums {
                views: 100_000,
                ..now
            };
            assert!(told(&now, &before, &[]).1[0].contains("20 %"));
            assert!(told(&before, &now, &[]).1[0].contains("17 %"));
            assert_eq!(told(&Sums::default(), &now, &[]).0[1], "–");
        });
    }
}
