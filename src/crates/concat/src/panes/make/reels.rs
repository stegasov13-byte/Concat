// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The phone's Instagram tab: the person's own clips, versions of one of
//! them, and how those go out as trial reels; see [`super::trial`].
//!
//! Like everything else the phone sees it is in Russian. Nothing goes out
//! but after the person agreed to how many, how often and on which account.

use super::phone::{Done, name_of};
use super::trial::{Source, called, until, when};
use super::*;
use concat_host::steps::now;
use concat_host::trials::{COUNTS, GAPS, MOST_A_DAY, Stage, Standing, Trial, Wish};
use serde_json::{Value, json};

/// The most clips the phone is given.
const MOST: usize = 60;

fn no(why: &str) -> Done {
    Err(why.to_owned())
}

/// What the person agrees to, so that nothing else is done in its name.
fn sealed(what: impl std::hash::Hash) -> String {
    use std::hash::Hasher;
    let mut hasher = std::hash::DefaultHasher::new();
    what.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// A pause in words.
pub(super) fn pause(minutes: u64) -> String {
    match minutes {
        1440 => t("trial.day"),
        0..60 => tf("format.minutes", &[&minutes]),
        _ => tf("trial.hours", &[&(minutes / 60)]),
    }
}

fn copies(count: usize) -> String {
    let word = match (count % 10, count % 100) {
        (_, 11..=14) => "копий",
        (1, _) => "копия",
        (2..=4, _) => "копии",
        _ => "копий",
    };
    format!("{count} {word}")
}

fn start_in_words(start: u64) -> String {
    if start <= now() {
        "сразу, как будут готовы".to_owned()
    } else {
        format!("начало: {}", when(start))
    }
}

/// The time the person chose; nought for at once.
fn start_of(order: &Value) -> Result<u64, String> {
    const FURTHEST: u64 = 60 * 86_400;
    let start = order["start"].as_u64().unwrap_or(0);
    if start == 0 || (now()..=now() + FURTHEST).contains(&start) {
        Ok(start)
    } else if start < now() {
        Err("Это время уже прошло. Выберите другое.".to_owned())
    } else {
        Err("Так далеко вперёд нельзя: не больше 60 дней.".to_owned())
    }
}

fn picture(path: &Path) -> Value {
    if path.as_os_str().is_empty() {
        Value::Null
    } else {
        name_of(path).into()
    }
}

impl MakePane {
    /// What the tab shows.
    pub(super) fn phone_reels(&self) -> Value {
        let kept = &self.trying.kept;
        let reels = self.out.profile.iter().flat_map(|profile| &profile.reels);
        let items: Vec<Value> = reels
            .take(MOST)
            .map(|reel| {
                json!({
                    "id": reel.id,
                    "title": called(reel),
                    "since": show::since(&reel.day),
                    "views": show::short(Some(reel.views)),
                    "likes": show::short(reel.likes),
                    "picture": picture(&reel.picture),
                })
            })
            .collect();
        let preparing = self.trying.preparing.as_ref().map(|(name, stage, cancel)| {
            json!({
                "name": name,
                "what": trial::doing(*stage),
                "share": match stage {
                    Stage::Making(share) => Some(*share),
                    _ => None,
                },
                "stopping": cancel.load(Ordering::Relaxed),
                "straight": self.trying.straight,
            })
        });
        let draft = kept.draft.as_ref().map(|draft| {
            let rows = draft.trials.iter().zip(kept.draft_times(now()));
            let rows = rows.map(|(trial, at)| {
                let at = if at <= now() {
                    t("trial.atOnce")
                } else {
                    when(at)
                };
                self.phone_trial(trial, at, String::new())
            });
            json!({
                "film": draft.film,
                "rows": rows.collect::<Vec<_>>(),
                "start": draft.start,
                "when": start_in_words(draft.start),
            })
        });
        let queue: Vec<Value> = kept
            .queue
            .iter()
            .map(|trial| {
                let (said, note) = match trial.standing {
                    Standing::Waiting if kept.stopped => (when(trial.at), t("trial.stopped")),
                    Standing::Waiting if trial.tries > 0 => (when(trial.at), t("trial.later")),
                    Standing::Waiting => (when(trial.at), until(trial.at)),
                    Standing::Sending => (t("trial.sending"), String::new()),
                    Standing::Out => (tf("trial.out", &[&when(trial.at)]), String::new()),
                    Standing::Failed => (t("trial.refused"), trial.why.clone()),
                    Standing::Unsure => (t("trial.unsure"), t("trial.look")),
                };
                self.phone_trial(trial, said, note)
            })
            .collect();
        // The one that is being made is shown above.
        let wishes = { kept.wishes.iter().enumerate() }
            .skip(usize::from(self.trying.straight))
            .map(|(at, wish)| {
                json!({
                    "at": at,
                    "id": wish.reel.id,
                    "title": called(&wish.reel),
                    "picture": picture(&wish.reel.picture),
                    "what": format!("{}, {}", copies(wish.count), start_in_words(wish.start)),
                })
            });
        json!({
            "account": kept.account_name,
            "none": self.mine.none,
            "reading": self.out.busy == 1 || self.trying.checking,
            "items": items,
            "counts": COUNTS,
            "count": kept.count,
            "gaps": GAPS.map(pause),
            "gap": GAPS.iter().position(|gap| *gap == kept.gap),
            "preparing": preparing,
            "draft": draft,
            "queue": queue,
            "stopped": kept.stopped,
            "wishes": wishes.collect::<Vec<_>>(),
            "most": MOST_A_DAY,
            "lately": kept.lately(&kept.account, now()),
        })
    }

    fn phone_trial(&self, trial: &Trial, said: String, note: String) -> Value {
        json!({
            "id": trial.id,
            "film": trial.film,
            "place": trial.place,
            "caption": trial.caption,
            "picture": picture(&trial.picture),
            // One that is out is on Instagram, and not here any more.
            "file": if trial.standing == Standing::Out {
                Value::Null
            } else {
                picture(&trial.file)
            },
            "said": said,
            "note": note,
            "state": match trial.standing {
                Standing::Waiting => 0,
                Standing::Sending => 1,
                Standing::Out => 2,
                Standing::Failed => 3,
                Standing::Unsure => 4,
            },
            "link": if trial.link.starts_with("https://") { trial.link.as_str() } else { "" },
            "writing": self.trying.is_writing(trial.id),
        })
    }

    /// The files the phone may ask for.
    pub(super) fn reel_files(&self) -> impl Iterator<Item = &PathBuf> {
        let kept = &self.trying.kept;
        let covers = self.out.profile.iter().flat_map(|profile| &profile.reels);
        let drafts = kept.draft.iter().flat_map(|draft| &draft.trials);
        let trials = drafts.chain(&kept.queue);
        covers
            .map(|reel| &reel.picture)
            .chain(trials.flat_map(|trial| [&trial.picture, &trial.file]))
    }

    /// Does what the tab asks for; its orders begin with "reel".
    pub(super) fn phone_reel(&mut self, order: &Value, studio: &mut Studio) -> Done {
        let text = |name: &str| order[name].as_str().unwrap_or_default();
        let id = order["id"].as_u64();
        let what = text("do");
        if what == "reels-read" {
            if self.out.busy != 0 {
                return no("Instagram ещё занят прошлым. Подождите немного.");
            }
            self.press_out(MakeAct::OutLoad, 0, studio);
            return Ok(json!({}));
        }
        if what == "reel-stop" {
            self.press_trial(MakeAct::TrialStop, 0, studio);
            return Ok(json!({}));
        }
        // Another window of the program may have them.
        if self.trying.mine().is_err() {
            return no("Пробные рилсы сейчас ведёт другое окно программы на Mac.");
        }
        match what {
            "reel-copies" => return self.phone_copies(order, studio),
            "reel-agree" => return self.phone_agree(text("agreed"), studio),
            "reel-start" => {
                let start = start_of(order)?;
                let draft = self.trying.kept.draft.as_mut();
                draft.ok_or("Готовых копий уже нет.")?.start = start;
                self.keep_trials(studio);
            }
            "reel-unwish" => {
                let at = order["at"].as_u64().and_then(|at| usize::try_from(at).ok());
                let wishes = &mut self.trying.kept.wishes;
                // The list may have moved on since the phone saw it.
                let held = at.and_then(|at| wishes.get(at));
                if held.is_none_or(|wish| wish.reel.id != text("id")) {
                    return no("Этого в плане уже нет.");
                }
                let at = at.unwrap_or_default();
                if at == 0 && self.trying.straight {
                    return no("Эти копии уже делаются. Нажмите «Остановить».");
                }
                wishes.remove(at);
                self.keep_trials(studio);
            }
            "reel-drop" => self.press_trial(MakeAct::TrialDrop, 0, studio),
            "reel-halt" => self.press_trial(MakeAct::TrialHalt, 0, studio),
            "reel-caption" | "reel-anew" | "reel-remove" | "reel-again" => {
                let found = id.and_then(|id| self.trying.by_id(id));
                let Some(trial) = found else {
                    return no("Этой копии уже нет.");
                };
                let (id, standing) = (trial.id, trial.standing);
                match what {
                    "reel-caption" if standing == Standing::Waiting => {
                        text("text").clone_into(&mut trial.caption);
                        self.keep_trials(studio);
                    }
                    "reel-anew" if standing == Standing::Waiting => {
                        let at = self.trying.in_draft(id).ok_or("Описание уже принято.")?;
                        self.write_anew(at, studio);
                    }
                    "reel-remove" if standing != Standing::Sending => {
                        self.remove_trial(id, studio);
                    }
                    "reel-again" if matches!(standing, Standing::Failed | Standing::Unsure) => {
                        if text("agreed") != "again" {
                            let said = if standing == Standing::Unsure {
                                "Неизвестно, вышла ли эта копия. Сначала посмотрите в Instagram: если она там, вторая будет лишней."
                            } else {
                                "Копия выйдет сразу."
                            };
                            return Ok(json!({ "agree": "again", "text": said }));
                        }
                        let row = self.trying.kept.queue.iter().position(|held| held.id == id);
                        let row = row.ok_or("Этой копии уже нет.")?;
                        self.trying.kept.again(row, now());
                        self.keep_trials(studio);
                        self.turn_trials(studio);
                    }
                    _ => return no("С этой копией сейчас так нельзя."),
                }
            }
            _ => return no("Этого с телефона сделать нельзя."),
        }
        Ok(json!({}))
    }

    /// What goes along with the yes to sending.
    fn phone_terms(&self, start: u64, offsets: &[u64], gap: &str) -> String {
        let count = offsets.len();
        let kept = &self.trying.kept;
        let mut said = format!(
            "Аккаунт {}. {} {} как пробные рилсы",
            kept.account_name,
            if count == 1 {
                "Выйдет"
            } else {
                "Выйдут"
            },
            copies(count)
        );
        if count > 1 {
            said.push_str(&format!(", пауза между ними: {gap}"));
        }
        said.push('.');
        if start > now() {
            said.push_str(&format!(" Начало: {}.", when(start)));
        }
        let times = { kept }.times(&kept.account, start, offsets.iter().copied(), now());
        let first = { times.first() }.zip(offsets.first());
        let moved = first.is_some_and(|(first, zero)| {
            { times.iter().zip(offsets) }.any(|(at, offset)| at - first > offset - zero)
        });
        if moved && let Some(last) = times.last() {
            said.push_str(&format!(
                " За сутки выходит не больше {MOST_A_DAY}, поэтому часть выйдет позже, последняя: {}.",
                when(*last)
            ));
        }
        if start == 0 && kept.first(now()) > now() {
            said.push_str(" Они встанут за теми, что уже ждут.");
        }
        if kept.stopped && kept.waiting().next().is_some() {
            said.push_str(" Остановленные тоже пойдут дальше.");
        }
        if kept.graduates {
            said.push_str(" Удачную копию Instagram сам покажет подписчикам.");
        }
        said.push_str(" Mac должен оставаться включённым.");
        said
    }

    /// Versions of the clip the person tapped on. `straight` is that they go
    /// out as soon as they are made.
    fn phone_copies(&mut self, order: &Value, studio: &mut Studio) -> Done {
        let at = |name: &str| order[name].as_u64().and_then(|at| usize::try_from(at).ok());
        let reel = order["id"].as_str().unwrap_or_default();
        let reels = self.out.profile.iter().flat_map(|profile| &profile.reels);
        let reel = { reels }
            .find(|held| held.id == reel)
            .cloned()
            .ok_or("Этого ролика уже нет в списке. Обновите список.")?;
        let count = at("count")
            .and_then(|at| COUNTS.get(at))
            .ok_or("Такого числа копий нет.")?;
        let gap = at("gap")
            .and_then(|at| GAPS.get(at))
            .ok_or("Такой паузы нет.")?;
        let (count, gap, start) = (*count, *gap, start_of(order)?);
        let straight = order["straight"] == true;
        if !straight && self.trying.preparing.is_some() {
            return no(
                "Mac ещё делает прошлые копии. Без просмотра можно добавить в план уже сейчас.",
            );
        }
        if !straight && self.trying.kept.draft.is_some() {
            return no("Сначала решите, что делать с готовыми копиями.");
        }
        if straight {
            let account = &self.trying.kept.account;
            if account.is_empty() || self.trying.checking {
                return no("Сначала обновите список: аккаунт ещё не известен.");
            }
            let offsets: Vec<u64> = (0..count as u64).map(|at| at * gap * 60).collect();
            let said = sealed((&reel.id, count, gap, start, account));
            if order["agreed"].as_str() != Some(&said) {
                return Ok(json!({
                    "agree": said,
                    "text": format!(
                        "{} Копии и описания вы заранее не увидите.",
                        self.phone_terms(start, &offsets, &pause(gap))
                    ),
                }));
            }
        }
        let kept = &mut self.trying.kept;
        (kept.count, kept.gap) = (count, gap);
        if straight {
            // Kept, so that it is done after a restart too.
            kept.wishes.push(Wish {
                reel,
                count,
                gap,
                start,
                account: kept.account.clone(),
                account_name: kept.account_name.clone(),
            });
            kept.stopped = false;
            if !self.keep_trials(studio) {
                self.trying.kept.wishes.pop();
                return no("Mac не смог это записать.");
            }
            self.turn_trials(studio);
            return Ok(json!({}));
        }
        if !self.keep_trials(studio) {
            return no("Mac не смог это записать.");
        }
        self.trying.start = start;
        self.make_trials(Source::Reel(Box::new(reel)), count, gap, studio);
        if self.trying.preparing.is_none() {
            return no("Mac не начал делать копии.");
        }
        Ok(json!({}))
    }

    /// The draft as the person sees it goes out.
    fn phone_agree(&mut self, agreed: &str, studio: &mut Studio) -> Done {
        let kept = &self.trying.kept;
        let Some(draft) = &kept.draft else {
            return no("Готовых копий уже нет.");
        };
        if kept.account.is_empty() || self.trying.checking {
            return no("Сначала обновите список: аккаунт ещё не известен.");
        }
        if draft
            .trials
            .iter()
            .any(|trial| self.trying.is_writing(trial.id))
        {
            return no("Claude ещё пишет описание. Подождите немного.");
        }
        let words: Vec<_> = { draft.trials.iter() }
            .map(|trial| (trial.id, &trial.caption, trial.at))
            .collect();
        let said = sealed((&words, draft.start, &kept.account));
        if agreed != said {
            let gap = pause(kept.gap);
            let offsets: Vec<u64> = draft.trials.iter().map(|trial| trial.at).collect();
            let empty = { draft.trials.iter() }.any(|trial| trial.caption.trim().is_empty());
            let empty = if empty {
                "\n\nВнимание: не у всех копий есть описание."
            } else {
                ""
            };
            return Ok(json!({
                "agree": said,
                "text": format!("{}{empty}", self.phone_terms(draft.start, &offsets, &gap)),
            }));
        }
        self.agree_trials(studio);
        if self.trying.kept.draft.is_some() {
            return no("Mac не смог это записать.");
        }
        Ok(json!({}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_and_a_count_are_said_as_people_say_them() {
        crate::i18n::in_language("ru", || {
            let said = GAPS.map(pause);
            assert_eq!(said[0], "5 мин");
            assert_eq!(said[4], "3 ч");
            assert_eq!(said[6], "1 день");
        });
        let said = [1, 2, 3, 5, 10, 11, 21].map(copies);
        assert_eq!(said[0], "1 копия");
        assert_eq!(said[2], "3 копии");
        assert_eq!(said[4..], ["10 копий", "11 копий", "21 копия"]);
    }

    #[test]
    fn a_yes_is_to_one_thing_only() {
        assert_eq!(sealed(("1", 3, 180)), sealed(("1", 3, 180)));
        assert_ne!(sealed(("1", 3, 180)), sealed(("1", 5, 180)));
        assert_ne!(sealed(("1", 3, 180)), sealed(("2", 3, 180)));
    }
}
