// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! What the person's phone sees of this card, and what it may press.
//!
//! The phone's page is in Russian whatever the window is in, so the words
//! made here are too. What costs something is done only when the order says
//! that the person agreed to it, and to how much; and so is what everybody
//! will see. There is no order for a key, a password or a sign-in: those
//! stay at the window. `afar` has the orders that make a film as a whole.

use super::cards::{Progress, progress};
use super::radar::{Reading, called, dollars};
use super::*;
use concat_host::breakdown::Stage;
use concat_host::trends::{Clip, SPANS, TOPS, at_most};
use serde_json::{Value, json};

/// How much of a step's chat the phone is given.
const SAID: usize = 60;

/// What an order of the phone comes to.
pub type Done = Result<Value, String>;

/// What `path` is asked for by: the phone is never told a path, and can ask
/// for nothing it was not given the name of.
pub fn name_of(path: &Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    path.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn named(path: &Path) -> Value {
    if path.as_os_str().is_empty() {
        Value::Null
    } else {
        name_of(path).into()
    }
}

/// Whether only the person at the computer can help: a sign-in, or a page
/// that is not as it was, which a check for robots looks like.
pub(super) fn needs_person(error: &SiteError) -> bool {
    matches!(
        error,
        SiteError::SignedOut | SiteError::Stuck(_) | SiteError::Browser(_)
    )
}

/// Writes down a recording, with what the window has for it. Called off the
/// event loop: it takes its time.
pub fn listener(
    studio: &Studio,
) -> Result<impl FnOnce(&Path) -> Result<String, String> + Send + use<>, String> {
    let model = ear::model(studio).ok_or_else(|| {
        crate::i18n::in_language("ru", || t("captions.downloadTranscriberModelFirst"))
    })?;
    let dirs = studio.host.dirs.clone();
    let transcriber = Arc::clone(&studio.host.transcriber);
    Ok(move |file: &Path| {
        let request = concat_speech::transcribe::TranscribeRequest {
            path: file.to_string_lossy().into_owned(),
            audio_stream: None,
            source_start: 0.0,
            // All of it, however long: a phone's recording does not always
            // say.
            window: 600.0,
            model_id: model,
            language: None,
        };
        ear::write_down(&dirs, &transcriber, &request).map(|segments| {
            segments
                .iter()
                .map(|segment| segment.text.trim())
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        })
    })
}

impl MakePane {
    // ── what it sees ──

    /// Everything the phone's page shows.
    pub fn phone_state(&self, studio: &Studio) -> Value {
        crate::i18n::in_language("ru", || {
            let jobs = self.jobs();
            json!({
                "project": self.project.as_deref().map(file_name),
                "trends": self.phone_trends(),
                "breakdown": self.phone_breakdown(),
                "chat": self.phone_chat(&jobs),
                "queue": self.phone_queue(&jobs),
                "videos": self.phone_videos(),
                "afar": self.afar_state(studio),
                "link": self.link.state(),
                "reels": self.phone_reels(),
                "notice": {
                    "token": studio.toast.token,
                    "text": studio.toast.message,
                    "bad": studio.toast.kind != crate::ui::ToastKind::Done,
                },
            })
        })
    }

    fn phone_trends(&self) -> Value {
        let kept = &self.radar.kept;
        let place = |found: Option<usize>, last: usize| found.unwrap_or(last);
        // All of them would be much for a phone to ask for every second.
        let items: Vec<Value> = kept
            .top
            .iter()
            .filter(|clip| kept.taste(clip) != Some(false))
            .take(60)
            .map(|clip| {
                json!({
                    "link": clip.link,
                    "clip": named(Path::new(&clip.video)),
                    "picture": named(&clip.picture),
                    "title": called(clip),
                    "owner": clip.owner,
                    "since": show::since(&clip.day),
                    "views": show::short(clip.views),
                    "likes": show::short(clip.likes),
                    "comments": show::short(clip.comments),
                    "seconds": clip.seconds,
                    "caption": clip.caption,
                })
            })
            .collect();
        json!({
            "ready": self.radar.has_key,
            "title": radar::trends_title(if kept.top.is_empty() { kept.days } else { kept.top_days }),
            "found": kept.found,
            "reading": self.phone_reading(),
            "tops": TOPS.map(|top| at_most(top, kept.marked)),
            "top": place(TOPS.iter().position(|top| *top == kept.wanted), TOPS.len() - 1),
            "spans": [t("trends.today"), t("trends.days"), t("trends.week")],
            "span": place(SPANS.iter().position(|days| *days == kept.days), SPANS.len() - 1),
            "price": dollars(kept.find_cost()),
            "spent": dollars(kept.spent()),
            "limit": dollars(kept.limit),
            "items": items,
        })
    }

    /// What is being read, in words.
    fn phone_reading(&self) -> String {
        match &self.radar.reading {
            None => String::new(),
            Some((_, cancel)) if cancel.load(Ordering::Relaxed) => t("trends.stopping"),
            Some((Reading::Week, _)) => t("trends.finding"),
            Some((Reading::Study | Reading::Advice, _)) => t("trends.studying"),
            Some((Reading::Channel(name), _)) => tf("trends.reading", &[name]),
            Some((Reading::Clip(stage), _)) => match stage {
                Stage::Fetching => t("trends.fetching"),
                Stage::Frames => t("breakdown.frames"),
                Stage::Speech => t("breakdown.speech"),
                Stage::Watching(part, parts) => tf("breakdown.watching", &[part, parts]),
                Stage::Concluding => t("breakdown.concluding"),
            },
        }
    }

    fn phone_breakdown(&self) -> Value {
        let Some((clip, taken)) = &self.radar.taken else {
            return Value::Null;
        };
        let shots: Vec<Value> = taken
            .shots
            .iter()
            .map(|shot| {
                json!({
                    "picture": named(&shot.picture),
                    "name": shot.name,
                    "what": shot.what,
                    "seconds": shot.end - shot.start,
                })
            })
            .collect();
        let lines: Vec<Value> = taken
            .lines
            .iter()
            .map(|line| {
                json!({
                    "at": line.start,
                    "seconds": line.end - line.start,
                    "pause": line.pause,
                    "who": line.who,
                    "text": line.text,
                    "how": line.how,
                    "why": line.why,
                })
            })
            .collect();
        json!({
            "link": clip.link,
            "title": called(clip),
            "picture": named(&clip.picture),
            "seconds": taken.seconds,
            "first": taken.first_word(),
            "hold": taken.hold,
            "shots": shots,
            "lines": lines,
            "take": taken.take,
            "change": taken.change,
        })
    }

    fn phone_chat(&self, jobs: &[Job]) -> Value {
        let (said, changes) = self.said_rows();
        let skip = said.len().saturating_sub(SAID);
        let said: Vec<Value> = said
            .iter()
            .skip(skip)
            .map(|said| {
                let asked: Vec<Value> = changes
                    .iter()
                    .filter(|change| change.said == said.at)
                    .map(|change| {
                        json!({
                            "index": change.index,
                            "text": change.text.as_str(),
                            "state": change.state,
                            "why": change.why.as_str(),
                            "undoes": change.undoes,
                            "skill": change.skill.as_str(),
                            "section": change.section.as_str(),
                            "old": change.old.as_str(),
                            "new": change.new.as_str(),
                        })
                    })
                    .collect();
                json!({
                    "at": said.at,
                    "mine": said.mine,
                    "trouble": said.trouble,
                    "text": said.text.as_str(),
                    "time": said.time.as_str(),
                    "brief": said.brief.as_str(),
                    "note": said.brief_note.as_str(),
                    "changes": asked,
                })
            })
            .collect();
        let step = self.viewed();
        let sheet = match step {
            Step::Story => &self.steps.story,
            Step::Board => &self.steps.board,
            Step::Publish => &self.steps.caption,
            _ => "",
        };
        let steps: Vec<Value> = Step::ALL
            .iter()
            .map(|step| {
                json!({
                    "name": show::step_name(*step),
                    "accepted": self.steps.accepted(*step),
                })
            })
            .collect();
        let accounts: Vec<String> = self
            .queue
            .iter()
            .flat_map(|queue| queue.accounts())
            .map(|account| account.name)
            .collect();
        json!({
            "view": self.view,
            "current": self.steps.current() as usize,
            "free": self.free(),
            "over": self.steps.accepted(Step::Publish),
            "steps": steps,
            "said": said,
            "sheet": sheet,
            "hasCards": step.has_cards(),
            "cards": self.phone_cards(jobs),
            "open": self.open_cards().len(),
            "thinking": self.thinking.is_some(),
            "doing": self.doing(),
            "live": self.live,
            "skills": self.steps.skills,
            "signedOut": self.signed_out,
            "confirm": match &self.confirm {
                Some(Confirm::Cards(ids, total)) => {
                    tf("make.confirmCards", &[&ids.len(), total])
                }
                _ => String::new(),
            },
            "networks": VIDEO_MODELS,
            "network": self.network(),
            "photos": IMAGE_MODELS,
            "photo": self.photo.model,
            "flow": self.site == 1,
            "accounts": accounts,
            "account": self.account_row(),
        })
    }

    /// The most `card` may cost, in the words of what it costs; nothing when
    /// it is free.
    pub(super) fn phone_cost(&self, card: &Card) -> String {
        let credits = match Step::at(card.step) {
            Step::Video => self.clip.most(),
            Step::People | Step::Publish if self.site == 0 => {
                self.photo.most() * self.photo_count.clamp(1, 8)
            }
            Step::Voice => {
                let letters = card.text.chars().count();
                return format!("до {letters} знаков озвучки");
            }
            _ => 0,
        };
        match credits {
            0 => String::new(),
            credits => format!("до {credits} кредитов"),
        }
    }

    fn phone_cards(&self, jobs: &[Job]) -> Vec<Value> {
        self.steps
            .cards
            .iter()
            .filter(|card| card.step == self.view)
            .map(|card| {
                let (state, why) = match progress(card, jobs) {
                    Progress::Proposed => (0, String::new()),
                    Progress::Working => (1, String::new()),
                    Progress::Done => (2, String::new()),
                    Progress::Failed(why) => (3, why),
                };
                let files: Vec<String> = card.files.iter().map(|file| name_of(file)).collect();
                json!({
                    "id": card.id,
                    "name": card.name,
                    "voice": self.steps.casting.get(&card.kind),
                    "kind": show::kind_name(&card.kind),
                    "text": card.text,
                    "seconds": card.seconds,
                    "state": state,
                    "why": why,
                    "files": files,
                    "chosen": card.chosen,
                    "cost": self.phone_cost(card),
                    "taken": card.taken(),
                })
            })
            .collect()
    }

    fn phone_queue(&self, jobs: &[Job]) -> Value {
        let running = self.running.is_some();
        let mut need = self.needed.as_ref().map(site_trouble);
        let rows: Vec<Value> = jobs
            .iter()
            .map(|job| {
                let (state, why) = match &job.state {
                    State::Waiting => (0, String::new()),
                    State::Sent => (1, String::new()),
                    State::Done => (2, String::new()),
                    State::Failed(error) => {
                        if need.is_none() && !running && needs_person(error) {
                            need = Some(site_trouble(error));
                        }
                        (3, site_trouble(error))
                    }
                };
                json!({
                    "id": job.id,
                    "name": job.name,
                    "model": job.order.model,
                    "seconds": if job.order.made == Made::Video { job.order.duration } else { 0 },
                    "state": state,
                    "why": why,
                    "sent": job.sent,
                    "picture": job.order.images.first().map(|file| name_of(file)),
                })
            })
            .collect();
        json!({
            "running": running,
            "need": need,
            "most": self.queue.as_ref().map_or(0, |queue| queue.most()),
            "jobs": rows,
        })
    }

    /// The clips of the open project that are there.
    fn phone_videos(&self) -> Vec<Value> {
        self.steps
            .cards
            .iter()
            .filter(|card| card.step == Step::Video as usize)
            .filter_map(|card| {
                let file = card.file()?;
                Some(json!({
                    "id": card.id,
                    "name": card.name,
                    "seconds": card.seconds,
                    "model": self.steps.network,
                    "file": name_of(file),
                    "accepted": card.kept.as_ref() == Some(file),
                }))
            })
            .collect()
    }

    /// The file the phone was given `name` for.
    pub fn phone_file(&self, name: &str, studio: &Studio) -> Option<PathBuf> {
        let jobs = self.jobs();
        let taken = self.radar.taken.iter();
        taken
            .flat_map(|(clip, taken)| {
                std::iter::once(&clip.picture).chain(taken.shots.iter().map(|shot| &shot.picture))
            })
            .chain(self.radar.kept.top.iter().map(|clip| &clip.picture))
            .chain(self.steps.cards.iter().flat_map(|card| &card.files))
            .chain(jobs.iter().filter_map(|job| job.order.images.first()))
            .chain(self.link.files())
            .chain(self.reel_files())
            .find(|path| name_of(path) == name)
            .cloned()
            .or_else(|| self.afar_file(name, studio))
    }

    /// The address of the clip the phone was given `name` for.
    pub fn phone_clip(&self, name: &str) -> Option<String> {
        let clips = self.radar.kept.top.iter().map(|clip| &clip.video);
        clips
            .filter(|video| video.starts_with("https://"))
            .find(|video| name_of(Path::new(video)) == name)
            .cloned()
    }

    /// Whether something would be broken off by closing the program: an
    /// answer, what is generated, or a clip that is read.
    pub fn at_work(&self) -> bool {
        self.thinking.is_some()
            || !self.away.is_empty()
            || self.running.is_some()
            || self.radar.reading.is_some()
            || self.link.at_work()
            || self.trying.preparing.is_some()
    }

    // ── what it may press ──

    /// Does what the phone asks for.
    pub(super) fn phone_act(&mut self, order: &Value, studio: &mut Studio) -> Done {
        let text = |name: &str| order[name].as_str().unwrap_or_default();
        let number = |name: &str| {
            order[name]
                .as_u64()
                .and_then(|number| usize::try_from(number).ok())
        };
        let id = order["id"].as_u64();
        let agreed = text("agreed");
        let busy = || Err("Claude ещё занят. Подождите немного.".to_owned());
        let fine = || Ok(json!({}));
        let done = match text("do") {
            // ── trends ──
            "wish" => {
                if let Some(top) = number("top") {
                    self.radar_chose(MakePick::TrendsTop, top, studio);
                }
                if let Some(span) = number("span") {
                    self.radar_chose(MakePick::TrendsDays, span, studio);
                }
                fine()
            }
            "find" => {
                // What the person agreed to is what it costs now.
                let price = dollars(self.radar.kept.find_cost());
                if agreed != price {
                    return Err(format!("Цена теперь {price} $. Подтвердите ещё раз."));
                }
                if self.radar.reading.is_some() {
                    return Err("Mac ещё занят прошлым поиском или разбором.".to_owned());
                }
                self.press_radar(MakeAct::TrendsFind, 0, studio);
                fine()
            }
            "stop-reading" => {
                self.press_radar(MakeAct::TrendsStop, 0, studio);
                fine()
            }
            "study" => {
                if self.radar.reading.is_some() {
                    return Err("Mac ещё занят прошлым поиском или разбором.".to_owned());
                }
                let link = text("link");
                let at = |clip: &Clip| !link.is_empty() && clip.link == link;
                match self.radar.kept.top.iter().find(|clip| at(clip)).cloned() {
                    Some(clip) => {
                        self.radar.taken = None;
                        self.repeat(clip, studio);
                        fine()
                    }
                    None => Err("Этого ролика уже нет в ленте.".to_owned()),
                }
            }
            "close-study" => {
                self.press_radar(MakeAct::BreakdownClose, 0, studio);
                fine()
            }
            "film" => {
                if self.radar.taken.is_none() {
                    return Err("Сначала разберите ролик.".to_owned());
                }
                if self.thinking.is_some() {
                    return busy();
                }
                self.press_radar(MakeAct::BreakdownFilm, 0, studio);
                fine()
            }

            // ── a link ──
            "link-look" | "link-video" | "link-text" | "link-stop" => {
                self.phone_link(order, studio)
            }

            // ── the person's own clips ──
            what if what.starts_with("reel") => self.phone_reel(order, studio),

            // ── the queue ──
            "run" => {
                let most = self.queue.as_ref().map_or(0, |queue| queue.most());
                if most > 0 && agreed != most.to_string() {
                    return Ok(json!({ "agree": most.to_string(),
                        "text": format!("Очередь спишет не больше {most} кредитов.") }));
                }
                self.go_on(studio);
                fine()
            }
            "stop-queue" => {
                self.press(MakeAct::Stop, 0, studio);
                fine()
            }
            "again" | "remove" => {
                let Some(at) = self.jobs().iter().position(|job| Some(job.id) == id) else {
                    return Err("Этого задания уже нет в очереди.".to_owned());
                };
                let job = &self.jobs()[at];
                let again = text("do") == "again";
                // One on its way is made all the same; it is not let go of
                // from afar.
                if job.state == State::Sent {
                    return Err("Оно уже генерируется.".to_owned());
                }
                let limit = job.order.limit;
                if again && limit > 0 && agreed != limit.to_string() {
                    return Ok(json!({ "agree": limit.to_string(),
                        "text": format!("Это платно: до {limit} кредитов.") }));
                }
                let act = if again {
                    MakeAct::JobAgain
                } else {
                    MakeAct::JobRemove
                };
                self.press(act, at as i32, studio);
                if again {
                    self.start_queue();
                }
                fine()
            }
            _ => match self.phone_afar(order, studio) {
                Some(done) => done,
                None => self.phone_project(order, studio),
            },
        };
        if done.is_ok() {
            log::info!("phone: {}", text("do"));
        }
        done
    }

    /// The queue goes on after the person helped at the computer.
    fn go_on(&mut self, studio: &mut Studio) {
        self.needed = None;
        for (at, job) in self.jobs().iter().enumerate() {
            if matches!(&job.state, State::Failed(error) if needs_person(error)) {
                self.press(MakeAct::JobAgain, at as i32, studio);
            }
        }
        self.start_queue();
    }

    /// What is pressed in the open project.
    fn phone_project(&mut self, order: &Value, studio: &mut Studio) -> Done {
        // A chat that belongs to no film is talked in, and no more.
        let what = order["do"].as_str().unwrap_or_default();
        let talked = self.talk.is_some() && matches!(what, "ask" | "stop-asking" | "change");
        if self.project.is_none() && !talked {
            return Err("Сначала откройте ролик.".to_owned());
        }
        let text = |name: &str| order[name].as_str().unwrap_or_default();
        let number = |name: &str| {
            order[name]
                .as_u64()
                .and_then(|number| usize::try_from(number).ok())
        };
        let agreed = text("agreed");
        let busy = "Claude ещё занят. Подождите немного.";
        let fine = || Ok(json!({}));
        match text("do") {
            "view" => {
                let step = number("step").filter(|step| *step < Step::ALL.len());
                self.view = step.ok_or("Такого шага нет.")?;
                self.confirm = None;
                return fine();
            }
            "ask" => {
                if self.thinking.is_some() {
                    return Err(busy.to_owned());
                }
                let question = text("text").trim().to_owned();
                if question.is_empty() {
                    return Err("Напишите или скажите, что нужно.".to_owned());
                }
                self.attached = self.sent_pictures(&order["photos"], studio)?;
                self.ask(question, studio);
                return fine();
            }
            "stop-asking" => {
                self.press(MakeAct::StopAsking, 0, studio);
                return fine();
            }
            "accept" => {
                let step = Step::at(number("step").unwrap_or(usize::MAX));
                if !self.steps.open_to(step) {
                    return Err("Сначала примите шаги перед ним.".to_owned());
                }
                if self.thinking.is_some() {
                    return Err(busy.to_owned());
                }
                self.accept(step, studio);
                return fine();
            }
            "change" => {
                let act = match text("how") {
                    "apply" => MakeAct::ChangeApply,
                    "undo" => MakeAct::ChangeUndo,
                    "anew" => MakeAct::ChangeAnew,
                    _ => MakeAct::ChangeLeave,
                };
                let (Some(said), Some(index)) = (number("at"), number("index")) else {
                    return Err("Этой правки уже нет.".to_owned());
                };
                self.press_change(act, said, index, studio);
                return fine();
            }
            "choose" => {
                let pick = match text("what") {
                    "network" => MakePick::Network,
                    "photo" => MakePick::PhotoModel,
                    "account" => MakePick::Account,
                    _ => return Err("Это выбирают на Mac.".to_owned()),
                };
                let at = number("index").unwrap_or(usize::MAX);
                let known = match pick {
                    MakePick::Network => at < VIDEO_MODELS.len(),
                    MakePick::PhotoModel => at < IMAGE_MODELS.len(),
                    _ => self
                        .queue
                        .as_ref()
                        .is_some_and(|queue| at < queue.accounts().len()),
                };
                if !known {
                    return Err("Такого нет в списке.".to_owned());
                }
                self.chose(pick, at as i32, studio);
                return fine();
            }
            "prepare" => {
                if self.thinking.is_some() {
                    return Err(busy.to_owned());
                }
                self.prepare(None, studio);
                return fine();
            }
            "approve-all" => {
                let costs: Vec<String> = self
                    .open_cards()
                    .iter()
                    .map(|card| self.phone_cost(card))
                    .filter(|cost| !cost.is_empty())
                    .collect();
                if !costs.is_empty() && agreed != costs.join("\n") {
                    return Ok(json!({ "agree": costs.join("\n"),
                        "text": format!("Это платно. По карточкам: {}.", costs.join(", ")) }));
                }
                let ids = self.open_cards().iter().map(|card| card.id).collect();
                self.approve_these(ids, studio);
                return fine();
            }
            _ => {}
        }

        // The rest is about one card.
        let id = order["id"].as_u64();
        let Some(row) = self.steps.cards.iter().position(|card| Some(card.id) == id) else {
            return Err("Этой карточки уже нет.".to_owned());
        };
        let card = self.steps.cards[row].clone();
        let now = progress(&card, &self.jobs());
        let accepted = card.kept.is_some() && card.kept.as_ref() == card.file();
        match text("do") {
            "approve" => {
                let cost = self.phone_cost(&card);
                if !cost.is_empty() && agreed != cost {
                    return Ok(json!({ "agree": cost,
                        "text": format!("«{}»: это платно, {cost}.", card.name) }));
                }
                self.press_card(MakeAct::CardApprove, row as i32, studio);
            }
            "cancel" => self.press_card(MakeAct::CardCancel, row as i32, studio),
            "edit" => {
                if matches!(now, Progress::Working | Progress::Done) {
                    return Err("Карточка уже в работе или готова.".to_owned());
                }
                self.press_card(MakeAct::CardEdit, row as i32, studio);
                text("text").clone_into(&mut self.card_text);
                self.press_card(MakeAct::CardSave, row as i32, studio);
                self.editing = None;
            }
            "picture" => {
                let at = number("index").filter(|at| *at < card.files.len().min(100));
                let at = at.ok_or("Такой картинки нет.")?;
                self.press_card(MakeAct::CardPicture, (row * 100 + at) as i32, studio);
            }
            "keep" => {
                // Said of the file the person watched, not of whichever
                // came in its place since.
                let file = card.file().filter(|file| name_of(file) == text("file"));
                let file = file.ok_or("Это уже заменено новым.")?.clone();
                if let Some(held) = self.steps.card(card.id) {
                    held.kept = Some(file);
                }
                self.save(studio);
            }
            "unkeep" => {
                if let Some(held) = self.steps.card(card.id) {
                    held.kept = None;
                }
                self.save(studio);
            }
            "redo" => {
                let note = text("note").trim().to_owned();
                if note.is_empty() {
                    return Err("Напишите или скажите, что переделать.".to_owned());
                }
                if accepted {
                    return Err("Видео принято. Сначала верните его на проверку.".to_owned());
                }
                if self.thinking.is_some() {
                    return Err(busy.to_owned());
                }
                if matches!(now, Progress::Working) {
                    return Err("Оно ещё делается.".to_owned());
                }
                self.view = card.step;
                self.prepare(Some((card.id, note)), studio);
                if self.thinking.is_none() {
                    return Err("Claude не начал. Посмотрите чат.".to_owned());
                }
            }
            _ => return Err("Этого с телефона сделать нельзя.".to_owned()),
        }
        fine()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_asked_for_by_a_name_that_tells_nothing() {
        let path = Path::new("/Users/somebody/film/generated/Block 1.mp4");
        let name = name_of(path);
        assert_eq!(name, name_of(path));
        assert!(name.len() == 16 && name.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(named(Path::new("")), Value::Null);
    }

    fn project_of(pane: &MakePane) -> PathBuf {
        pane.project.clone().expect("a project")
    }

    #[test]
    fn only_what_the_person_can_help_with_calls_for_them() {
        assert!(needs_person(&SiteError::SignedOut));
        assert!(needs_person(&SiteError::Stuck("send".into())));
        assert!(!needs_person(&SiteError::Rejected("words".into())));
        assert!(!needs_person(&SiteError::Cancelled));
    }

    /// The phone's orders against the program's own state. `HOME` has to be
    /// an empty folder: the settings are written there.
    #[test]
    #[ignore = "starts the whole engine; give it a HOME of its own"]
    fn the_phone_sees_the_project_and_pays_for_nothing_unasked() {
        let home = PathBuf::from(std::env::var_os("HOME").expect("a home"));
        assert!(home.starts_with("/private/tmp"), "not the person's own");
        let host = crate::host::Host::start(None).expect("the engine");
        let mut studio = Studio::new(host);
        let project = home.join("Film");
        std::fs::create_dir_all(&project).expect("a folder");
        let clip = project.join("Block 1.mp4");
        std::fs::write(&clip, b"clip").expect("a clip");

        let mut pane = MakePane::open(&studio.host.dirs);
        let refused = |done: Done| done.expect_err("refused");
        let order = json!({ "do": "ask", "text": "x" });
        refused(pane.phone_act(&order, &mut studio));

        // A link is looked at only when it is one, and nothing is fetched
        // without one.
        for (order, why) in [
            (
                json!({ "do": "link-look", "link": "https://example.com/a" }),
                "не подходит",
            ),
            (json!({ "do": "link-video" }), "вставьте ссылку"),
            (json!({ "do": "link-text" }), "вставьте ссылку"),
        ] {
            let said = refused(pane.phone_act(&order, &mut studio));
            assert!(said.contains(why), "{said}");
        }
        assert_eq!(pane.phone_state(&studio)["link"]["doing"], Value::Null);
        assert!(!pane.at_work());

        pane.project = Some(project);
        pane.view = Step::Video as usize;
        pane.clip.mode = 1;
        pane.clip.limit = 120;
        let made = Card {
            name: "Block 1".into(),
            text: "A kitchen".into(),
            seconds: 28,
            files: vec![clip.clone()],
            ..Card::default()
        };
        let open = Card {
            name: "Block 2".into(),
            text: "A door".into(),
            seconds: 24,
            ..Card::default()
        };
        let made = pane.steps.add(Step::Video as usize, made);
        let open = pane.steps.add(Step::Video as usize, open);

        let state = pane.phone_state(&studio);
        assert_eq!(state["project"], "Film");
        assert_eq!(state["chat"]["steps"][0]["name"], "Сюжет");
        assert_eq!(state["chat"]["cards"][1]["cost"], "до 120 кредитов");
        let video = &state["videos"][0];
        assert_eq!(video["accepted"], false);
        let file = video["file"].as_str().expect("a name").to_owned();
        assert_eq!(pane.phone_file(&file, &studio), Some(clip.clone()));
        assert_eq!(pane.phone_file("../Block 1.mp4", &studio), None);
        // Neither a path nor a key goes to the phone.
        let text = state.to_string();
        assert!(!text.contains("/private"), "{text}");

        // What costs something is asked about, and not done.
        let order = json!({ "do": "approve", "id": open });
        let asked = pane.phone_act(&order, &mut studio).expect("an answer");
        assert_eq!(asked["agree"], "до 120 кредитов");
        let asked = pane
            .phone_act(&json!({ "do": "approve-all" }), &mut studio)
            .expect("an answer");
        assert!(asked["agree"].is_string());
        assert!(pane.jobs().is_empty());
        assert!(pane.steps.cards.iter().all(|card| !card.approved));
        refused(pane.phone_act(&json!({ "do": "find", "agreed": "0" }), &mut studio));
        assert!(pane.radar.reading.is_none());

        // Words are kept, a clip is accepted, and only the one watched.
        let order = json!({ "do": "edit", "id": open, "text": "A window" });
        pane.phone_act(&order, &mut studio).expect("kept");
        assert_eq!(pane.steps.card(open).expect("the card").text, "A window");
        let other = json!({ "do": "keep", "id": made, "file": "other" });
        refused(pane.phone_act(&other, &mut studio));
        let order = json!({ "do": "keep", "id": made, "file": file });
        pane.phone_act(&order, &mut studio).expect("accepted");
        assert_eq!(pane.phone_state(&studio)["videos"][0]["accepted"], true);
        let order = json!({ "do": "redo", "id": made, "note": "slower" });
        refused(pane.phone_act(&order, &mut studio));
        // Another clip in its place is not accepted.
        pane.steps.card(made).expect("the card").files = vec!["new.mp4".into()];
        assert_eq!(pane.phone_state(&studio)["videos"][0]["accepted"], false);

        // The film goes out only once the person agreed to this film, these
        // words and this account.
        let order = json!({ "do": "publish", "file": file });
        refused(pane.phone_act(&order, &mut studio));
        pane.steps.films = vec![clip.clone()];
        refused(pane.phone_act(&order, &mut studio));
        pane.out.profile = Some(Profile {
            id: "1".into(),
            name: "me".into(),
            reels: Vec::new(),
        });
        let asked = pane.phone_act(&order, &mut studio).expect("an answer");
        let agreed = asked["agree"].as_str().expect("asked").to_owned();
        assert!(asked["text"].as_str().expect("words").contains("me"));
        let changed = json!({ "do": "caption", "text": "Other words" });
        pane.phone_act(&changed, &mut studio).expect("kept");
        let order = json!({ "do": "publish", "file": file, "agreed": agreed });
        let asked = pane.phone_act(&order, &mut studio).expect("an answer");
        assert_ne!(asked["agree"], agreed.as_str());
        assert!(pane.out.busy == 0 && pane.out.clip.is_none());
        assert!(pane.steps.published.is_empty());

        // Versions of an own clip: nothing is made or sent unasked.
        let order = json!({ "do": "reel-copies", "id": "r1", "count": 2, "gap": 0 });
        refused(pane.phone_act(&order, &mut studio));
        pane.out.profile = Some(Profile {
            id: "1".into(),
            name: "me".into(),
            reels: vec![instagram::Reel {
                id: "r1".into(),
                caption: "A quarrel".into(),
                ..instagram::Reel::default()
            }],
        });
        let state = pane.phone_state(&studio);
        assert_eq!(state["reels"]["items"][0]["title"], "A quarrel");
        assert_eq!(state["reels"]["gaps"][0], "5 мин");
        let order =
            json!({ "do": "reel-copies", "id": "r1", "count": 2, "gap": 0, "straight": true });
        // Not before the account is known.
        refused(pane.phone_act(&order, &mut studio));
        pane.trying.kept.account = "1".into();
        pane.trying.kept.account_name = "me".into();
        // In the phone's language, as the program does it.
        let asked = crate::i18n::in_language("ru", || pane.phone_act(&order, &mut studio));
        let asked = asked.expect("an answer");
        let said = asked["text"].as_str().expect("words");
        assert!(said.contains("3 копии") && said.contains("5 мин"), "{said}");
        assert!(pane.trying.preparing.is_none());
        let ready = trial::ready(&project_of(&pane), &["One", "Two"]);
        pane.trials_prepared(Ok((ready, None)), &mut studio);
        let state = pane.phone_state(&studio);
        let second = state["reels"]["draft"]["rows"][1]["id"].as_u64();
        assert!(!state.to_string().contains("/private"));
        refused(pane.phone_act(
            &json!({ "do": "reel-copies", "id": "r1", "count": 0, "gap": 0 }),
            &mut studio,
        ));
        refused(pane.phone_act(&json!({ "do": "reel-start", "start": 5 }), &mut studio));
        let later = concat_host::steps::now() + 7200;
        let order = json!({ "do": "reel-start", "start": later });
        pane.phone_act(&order, &mut studio).expect("planned");
        let asked = pane
            .phone_act(&json!({ "do": "reel-agree" }), &mut studio)
            .expect("an answer");
        let said = asked["text"].as_str().expect("words");
        assert!(said.contains("Начало"), "{said}");
        let agree = json!({ "do": "reel-agree" });
        let asked = pane.phone_act(&agree, &mut studio).expect("an answer");
        let seen = asked["agree"].as_str().expect("asked").to_owned();
        let order = json!({ "do": "reel-caption", "id": second, "text": "Other" });
        pane.phone_act(&order, &mut studio).expect("kept");
        // The yes was to other words.
        let order = json!({ "do": "reel-agree", "agreed": seen });
        let asked = pane.phone_act(&order, &mut studio).expect("an answer");
        assert_ne!(asked["agree"], seen.as_str());
        assert!(pane.trying.kept.queue.is_empty());
        let order = json!({ "do": "reel-remove", "id": second });
        pane.phone_act(&order, &mut studio).expect("removed");
        pane.phone_act(&json!({ "do": "reel-drop" }), &mut studio)
            .expect("dropped");
        assert!(pane.trying.kept.draft.is_none());
        refused(pane.phone_act(&agree, &mut studio));
        refused(pane.phone_act(&json!({ "do": "reel-other" }), &mut studio));

        // What is about to be sent is told before, with its price.
        let launch = pane
            .phone_act(&json!({ "do": "launch" }), &mut studio)
            .expect("told");
        assert_eq!(launch["rows"][0]["name"], "Block 2");
        assert_eq!(launch["most"], 120);
        assert_eq!(launch["free"], false);
        assert!(pane.jobs().is_empty());

        // A picture is one the phone sent, and never a path.
        for name in ["../../x", "nothere", ""] {
            let order = json!({ "do": "new", "idea": "x", "photos": [name] });
            refused(pane.phone_act(&order, &mut studio));
        }
        refused(pane.phone_act(&json!({ "do": "open", "name": "x" }), &mut studio));
        refused(pane.phone_act(
            &json!({ "do": "set", "what": "mode", "value": 9 }),
            &mut studio,
        ));
        let order = json!({ "do": "set", "what": "mode", "value": 0 });
        pane.phone_act(&order, &mut studio).expect("set");
        assert_eq!(pane.clip.mode, 0);

        for other in ["key", "sign-in", "quit", ""] {
            let order = json!({ "do": other, "id": made });
            refused(pane.phone_act(&order, &mut studio));
        }

        // The switch: served while it is on, and not when it is off.
        use crate::panes::phone::PhoneMsg;
        use crate::ui::PhoneAct;
        let there = || std::net::TcpStream::connect(("127.0.0.1", 7423)).is_ok();
        assert!(!there(), "off until it is switched on");
        studio.handle(Msg::Phone(PhoneMsg::Press(PhoneAct::Switch, 1)));
        assert!(there());
        studio.handle(Msg::Phone(PhoneMsg::Press(PhoneAct::Switch, 0)));
        std::thread::sleep(std::time::Duration::from_secs(1));
        assert!(!there());
    }
}
