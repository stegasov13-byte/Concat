// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! A film made from the phone, from its idea to where everybody sees it.
//!
//! The computer does the work and the phone presses. What it presses goes
//! the way the window's own buttons go. What opens or closes a project, and
//! what another part of the window does, is handed to the event loop: this
//! card is being spoken to while the phone is answered.

use super::cards::{Progress, progress};
use super::phone::{Done, name_of};
use super::*;
use crate::doc_view::{self, end_s, len_s, start_s, tick};
use crate::panes::captions::{CaptionsMsg, caption_style_id, captions_there};
use crate::panes::export::ExportMsg;
use crate::panes::start::StartMsg;
use crate::ui::ExportPhase;
use concat_doc::commands::ClipMove;
use serde_json::{Value, json};

/// How many projects, and how many chats, the phone is told of.
const LISTED: usize = 40;
/// How many pictures go with one idea.
const PICTURES: usize = 9;
/// A gap on the timeline that is none.
const NEAR: f64 = 0.002;

/// What a film that is begun from the phone is to be.
#[derive(Debug, Default)]
pub(super) struct Wanted {
    /// The film this is about, by its idea.
    idea: String,
    ratio: String,
    network: Option<usize>,
    skills: Vec<String>,
}

fn named(path: &Path) -> Value {
    if path.as_os_str().is_empty() || !path.exists() {
        Value::Null
    } else {
        name_of(path).into()
    }
}

fn no(why: &str) -> Done {
    Err(why.to_owned())
}

fn fine() -> Done {
    Ok(json!({}))
}

/// Where the pictures the phone sends wait to be used.
pub fn inbox(data: &Path) -> PathBuf {
    data.join("phone").join("photos")
}

/// A clip on the timeline with what is over it and nowhere else.
struct Block {
    id: ItemId,
    from: f64,
    to: f64,
    with: Vec<ItemId>,
}

/// The film's clips as they follow each other.
fn blocks(studio: &Studio) -> Vec<Block> {
    let doc = studio.committed();
    let all = doc_view::items(doc);
    let mut blocks: Vec<Block> = all
        .iter()
        .filter(|(_, item)| doc_view::kind(doc, item) == doc_view::Kind::Video)
        .map(|(id, item)| Block {
            id: *id,
            from: start_s(item),
            to: end_s(item),
            with: Vec::new(),
        })
        .collect();
    blocks.sort_by(|a, b| a.from.total_cmp(&b.from));
    let ids: Vec<ItemId> = blocks.iter().map(|block| block.id).collect();
    for block in &mut blocks {
        block.with = all
            .iter()
            // A caption heard in a clip goes with it by itself.
            .filter(|(id, item)| !ids.contains(id) && item.heard.is_none())
            .filter(|(_, item)| {
                start_s(item) >= block.from - NEAR && end_s(item) <= block.to + NEAR
            })
            .map(|(id, _)| *id)
            .collect();
    }
    blocks
}

/// Whether the clips follow one another: what is laid over another has no
/// place in a row.
fn in_a_row(blocks: &[Block]) -> bool {
    blocks
        .windows(2)
        .all(|pair| pair[1].from >= pair[0].to - NEAR)
}

fn moved(studio: &Studio, ids: &[ItemId], by: f64) -> Vec<ClipMove> {
    let doc = studio.committed();
    doc_view::items(doc)
        .into_iter()
        .filter(|(id, _)| ids.contains(id))
        .map(|(id, item)| ClipMove {
            item: id,
            start: tick(start_s(item) + by),
            lane: None,
        })
        .collect()
}

impl MakePane {
    // ── what it sees ──

    /// Every project, the chats that belong to none, and what becomes of
    /// the open film.
    pub(super) fn afar_state(&self, studio: &Studio) -> Value {
        let projects: Vec<Value> = studio
            .recents
            .iter()
            .filter(|recent| recent.present)
            .take(LISTED)
            .map(|recent| {
                let folder = Path::new(&recent.info.path);
                let said = self.glimpse_of(folder);
                let edited = recent.edited_at.unwrap_or_default() / 1000;
                json!({
                    "name": name_of(folder),
                    "title": recent.info.name,
                    "last": said.last,
                    "mine": said.mine,
                    "time": talk::moment(said.at.max(edited)),
                    "step": said.step.map(show::step_name),
                    "ready": said.clips.0,
                    "clips": said.clips.1,
                    "picture": named(&said.picture),
                    "open": self.is_open(folder),
                    "writing": self.writing_in(folder),
                    "unread": said.unread,
                })
            })
            .collect();
        let talks: Vec<Value> = self
            .talks()
            .into_iter()
            .take(LISTED)
            .map(|(folder, said)| {
                json!({
                    "name": name_of(&folder),
                    "title": said.title,
                    "last": said.last,
                    "time": talk::moment(said.at),
                    "open": self.free() && self.talk.as_ref() == Some(&folder),
                    "writing": self.writing_in(&folder),
                    "unread": said.unread,
                })
            })
            .collect();
        json!({
            "projects": projects,
            "talks": talks,
            "talk": self.free() && self.talking && self.talk.is_some(),
            "ratios": RATIOS,
            "ratio": RATIOS.iter().position(|ratio| *ratio == self.steps.ratio),
            "sizes": RESOLUTIONS,
            "size": self.clip.size,
            "mode": self.clip.mode,
            "limit": self.clip.limit,
            "photoMode": self.photo.mode,
            "photoLimit": self.photo.limit,
            "photoCount": self.photo_count.clamp(1, 8),
            "casting": self.steps.casting,
            "montage": self.afar_montage(studio),
            "export": self.afar_export(studio),
            "films": self.afar_films(),
            "out": {
                "account": self.out.profile.as_ref().map(|profile| &profile.name),
                "busy": self.out.busy,
                "link": self.out.link,
                "caption": self.steps.caption,
            },
        })
    }

    fn afar_montage(&self, studio: &Studio) -> Value {
        if self.free() {
            return Value::Null;
        }
        let doc = studio.committed();
        let blocks = blocks(studio);
        let clips: Vec<Value> = blocks
            .iter()
            .filter_map(|block| {
                let item = doc_view::item_by(doc, &block.id.to_string())?;
                let file = Path::new(&doc_view::media_of(doc, item)?.path).to_owned();
                let card =
                    self.steps.cards.iter().find(|card| {
                        card.step == Step::Video as usize && card.files.contains(&file)
                    });
                // Its people are what it is known by.
                let picture = card.and_then(|card| {
                    card.uses
                        .iter()
                        .filter_map(|used| {
                            let held = |held: &&Card| held.name == used.name;
                            self.steps.cards.iter().find(held)?.file()
                        })
                        .find(|file| Kind::Image.takes(file))
                });
                Some(json!({
                    "id": block.id.to_string(),
                    "name": card.map_or(item.name.as_str(), |card| card.name.as_str()),
                    "seconds": len_s(item),
                    "file": name_of(&file),
                    "picture": picture.map(|file| name_of(file)),
                }))
            })
            .collect();
        let heard = &studio.captions;
        let language = crate::i18n::current();
        let style = concat_host::caption_styles::find(&studio.host.dirs, caption_style_id(studio));
        json!({
            "clips": clips,
            "row": in_a_row(&blocks),
            "seconds": doc_view::secs(doc_view::duration(doc)),
            "captions": captions_there(studio),
            "hearing": heard.running,
            "left": heard.rest.len(),
            "trouble": heard.message,
            "style": style.map(|style| style.name(&language).to_owned()),
        })
    }

    fn afar_export(&self, studio: &Studio) -> Value {
        let export = &studio.export;
        let (phase, why) = match export.phase {
            ExportPhase::Running => (1, String::new()),
            ExportPhase::Failed => (3, export.message.clone()),
            ExportPhase::Done => (2, String::new()),
            _ => (0, String::new()),
        };
        json!({
            "phase": phase,
            // A film of another project, begun before this one was opened.
            "other": phase == 1 && self.project.as_deref() != Some(export.of()),
            "percent": (export.progress * 100.0).round() as i32,
            "stage": export.stage,
            "why": why,
        })
    }

    /// The films that were made, the newest first.
    fn afar_films(&self) -> Vec<Value> {
        let films = self.steps.films.iter().rev();
        films
            .filter(|film| film.is_file())
            .map(|film| {
                json!({
                    "file": name_of(film),
                    "name": file_name(film),
                    "published": self.steps.published.contains(film),
                })
            })
            .collect()
    }

    /// The files this part told the phone of.
    pub(super) fn afar_file(&self, name: &str, studio: &Studio) -> Option<PathBuf> {
        let is = |path: &PathBuf| name_of(path) == name;
        let doc = studio.committed();
        let recents = studio.recents.iter().filter(|recent| recent.present);
        self.steps
            .films
            .iter()
            .find(|film| is(film))
            .cloned()
            .or_else(|| {
                let items = doc_view::items(doc);
                items.into_iter().find_map(|(_, item)| {
                    let path = PathBuf::from(&doc_view::media_of(doc, item)?.path);
                    is(&path).then_some(path)
                })
            })
            .or_else(|| {
                recents
                    .map(|recent| self.glimpse_of(Path::new(&recent.info.path)).picture)
                    .find(is)
            })
            .or_else(|| {
                let shelf = self.shelf.as_ref()?;
                let all = shelf.all();
                all.iter().map(|kept| shelf.picture(kept)).find(is)
            })
    }

    // ── what it may press ──

    /// Does what the phone asks for; nothing when the order is not one of
    /// these.
    pub(super) fn phone_afar(&mut self, order: &Value, studio: &mut Studio) -> Option<Done> {
        let text = |name: &str| order[name].as_str().unwrap_or_default();
        let number = |name: &str| {
            order[name]
                .as_u64()
                .and_then(|number| usize::try_from(number).ok())
        };
        let what = text("do");
        let needs_film = matches!(
            what,
            "launch"
                | "set"
                | "anew"
                | "own"
                | "library"
                | "take"
                | "shelve"
                | "voices"
                | "voice"
                | "clip"
                | "undo"
                | "captions"
                | "styles"
                | "build"
                | "stop-build"
                | "caption"
                | "caption-write"
                | "read-account"
                | "publish"
        );
        if needs_film && self.project.is_none() {
            return Some(no("Сначала откройте ролик."));
        }
        Some(match what {
            // ── which one ──
            "open" => self.afar_open(text("name"), studio),
            "talk" => self.afar_talk(order["name"].as_str().map(str::to_owned), studio),
            "new" => self.afar_new(order, studio),
            "skills" => self.afar_skills(),
            "skill" => {
                let name = text("name").to_owned();
                let known = self.skills.as_ref().map(Skills::names).unwrap_or_default();
                if self.place().is_none() || !known.contains(&name) {
                    return Some(no("Такого скилла нет."));
                }
                let chosen = &mut self.steps.skills;
                match chosen.iter().position(|held| *held == name) {
                    Some(at) => drop(chosen.remove(at)),
                    None => chosen.push(name),
                }
                self.keep_skills(studio);
                Ok(json!({ "chosen": self.steps.skills }))
            }

            // ── what it is made with ──
            "set" => self.afar_set(text("what"), number("value"), studio),
            "launch" => self.afar_launch(order["id"].as_u64()),

            // ── the people ──
            "anew" | "own" | "shelve" | "voice" => self.afar_card(order, studio),
            "library" => {
                let Some(shelf) = &self.shelf else {
                    return Some(no("Библиотека не открылась."));
                };
                let all: Vec<Value> = shelf
                    .all()
                    .iter()
                    .map(|kept| {
                        json!({
                            "name": kept.name,
                            "kind": show::kind_name(&kept.kind),
                            "picture": name_of(&shelf.picture(kept)),
                        })
                    })
                    .collect();
                Ok(json!({ "items": all }))
            }
            "take" => self.afar_take(text("picture"), order["id"].as_u64(), studio),
            "voices" => match &self.voices {
                Some(voices) => {
                    let names: Vec<&String> =
                        voices.voices.iter().map(|voice| &voice.name).collect();
                    Ok(json!({ "voices": names }))
                }
                None if self.has_key => {
                    self.read_voices();
                    Ok(json!({ "reading": true }))
                }
                None => no("Для озвучки нужен ключ. Его вводят один раз на Mac."),
            },

            // ── the cut ──
            "clip" => self.afar_clip(text("id"), text("how"), studio),
            "undo" => {
                studio.undo();
                studio.request_preview();
                fine()
            }
            "styles" => {
                let language = crate::i18n::current();
                let now = caption_style_id(studio);
                let all: Vec<Value> = concat_host::caption_styles::all(&studio.host.dirs)
                    .iter()
                    .map(|style| {
                        json!({
                            "id": style.id,
                            "name": style.name(&language),
                            "chosen": style.id == now,
                        })
                    })
                    .collect();
                Ok(json!({ "styles": all }))
            }
            "captions" => self.afar_captions(text("how"), text("style"), studio),
            "build" => {
                if studio.export.phase == ExportPhase::Running {
                    return Some(no("Mac уже собирает ролик."));
                }
                if studio.captions.running {
                    return Some(no("Подождите: Mac ещё делает субтитры."));
                }
                if doc_view::items(studio.committed()).is_empty() {
                    return Some(no("Собирать пока нечего: на монтаже пусто."));
                }
                on_ui(|studio, _, _| studio.handle(Msg::Export(ExportMsg::Film)));
                fine()
            }
            "stop-build" => {
                on_ui(|studio, _, _| {
                    if studio.export.phase == ExportPhase::Running {
                        studio.handle(Msg::Export(ExportMsg::Cancel));
                    }
                });
                fine()
            }

            // ── out to be seen ──
            "caption" => {
                text("text").trim().clone_into(&mut self.steps.caption);
                self.save(studio);
                fine()
            }
            "caption-write" => {
                if self.thinking.is_some() {
                    return Some(no("Claude ещё занят. Подождите немного."));
                }
                self.view = Step::Publish as usize;
                self.ask(
                    "Напиши описание к этому ролику для Instagram: коротко, на языке ролика, \
                     с вопросом к зрителям и хэштегами."
                        .to_owned(),
                    studio,
                );
                fine()
            }
            "read-account" => {
                self.press_out(MakeAct::OutLoad, 0, studio);
                fine()
            }
            "publish" => self.afar_publish(text("file"), text("agreed"), studio),
            _ => return None,
        })
    }

    /// Whether another film may be opened now: what this one is at would be
    /// broken off.
    fn held_by(studio: &Studio) -> Option<Done> {
        if studio.export.phase == ExportPhase::Running {
            Some(no("Mac сейчас собирает ролик. Дождитесь или остановите."))
        } else if studio.captions.running {
            Some(no("Mac сейчас делает субтитры. Подождите немного."))
        } else {
            None
        }
    }

    fn afar_open(&mut self, name: &str, studio: &Studio) -> Done {
        let path = studio
            .recents
            .iter()
            .filter(|recent| recent.present)
            .map(|recent| &recent.info.path)
            .find(|path| name_of(Path::new(path)) == name)
            .cloned()
            .ok_or("Этого ролика уже нет на Mac.")?;
        if self.is_open(Path::new(&path)) {
            return fine();
        }
        if let Some(held) = Self::held_by(studio) {
            return held;
        }
        on_ui(move |studio, _, _| {
            studio.handle(Msg::Start(StartMsg::OpenRecent(path)));
        });
        fine()
    }

    fn afar_talk(&mut self, name: Option<String>, studio: &mut Studio) -> Done {
        if let Some(name) = &name
            && !self
                .talks()
                .iter()
                .any(|(folder, _)| name_of(folder) == *name)
        {
            return no("Этого чата уже нет.");
        }
        if self.free() {
            self.talk_afar(name, studio);
            return fine();
        }
        if let Some(held) = Self::held_by(studio) {
            return held;
        }
        on_ui(move |studio, _, _| {
            // A project that cannot be saved stays open, and says so.
            if studio.close_project().is_ok() {
                studio.handle(Msg::Make(MakeMsg::Talk(name)));
            }
        });
        fine()
    }

    /// Puts the chat called `name` on screen, or a new one.
    pub(super) fn talk_afar(&mut self, name: Option<String>, studio: &mut Studio) {
        let Some(name) = name else {
            self.press_talk(MakeAct::TalkNew, 0, studio);
            return;
        };
        self.talking = true;
        let talks = self.talks();
        if let Some((folder, _)) = talks
            .into_iter()
            .find(|(folder, _)| name_of(folder) == name)
        {
            self.show_talk(Some(folder), studio);
        }
    }

    fn afar_new(&mut self, order: &Value, studio: &Studio) -> Done {
        let idea = order["idea"].as_str().unwrap_or_default().trim().to_owned();
        if idea.is_empty() {
            return no("Напишите или скажите, о чём ролик.");
        }
        if let Some(held) = Self::held_by(studio) {
            return held;
        }
        let pictures = self.sent_pictures(&order["photos"], studio)?;
        let at = |name: &str, most: usize| {
            let at = order[name].as_u64().and_then(|at| usize::try_from(at).ok());
            at.filter(|at| *at < most)
        };
        let known = self.skills.as_ref().map(Skills::names).unwrap_or_default();
        let skills = order["skills"].as_array().into_iter().flatten();
        self.wanted = Some(Wanted {
            idea: idea.clone(),
            ratio: RATIOS[at("ratio", RATIOS.len()).unwrap_or(0)].to_owned(),
            network: at("network", VIDEO_MODELS.len()),
            skills: skills
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .filter(|name| known.contains(name))
                .collect(),
        });
        on_ui(move |studio, _, _| {
            studio.handle(Msg::Start(StartMsg::Film(idea, pictures, None)));
        });
        fine()
    }

    /// The film begun just now takes what the phone chose for it.
    pub(super) fn begin_wanted(&mut self, idea: &str, studio: &mut Studio) {
        let Some(wanted) = self.wanted.take().filter(|wanted| wanted.idea == idea) else {
            return;
        };
        self.set_ratio(&wanted.ratio, studio);
        if let Some(at) = wanted.network {
            self.chose(MakePick::Network, at as i32, studio);
        }
        self.steps.skills = wanted.skills;
        self.save(studio);
    }

    /// The pictures the phone sent before, by the names it was given.
    pub(super) fn sent_pictures(
        &self,
        names: &Value,
        studio: &Studio,
    ) -> Result<Vec<PathBuf>, String> {
        let folder = inbox(&studio.host.dirs.data);
        let names = names.as_array().into_iter().flatten();
        names
            .take(PICTURES)
            .map(|name| {
                let name = name.as_str().unwrap_or_default();
                // A name it was given, never a path.
                let plain =
                    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric());
                let path = folder.join(format!("{name}.jpg"));
                if plain && path.is_file() {
                    Ok(path)
                } else {
                    Err("Фото не дошло. Добавьте его ещё раз.".to_owned())
                }
            })
            .collect()
    }

    fn afar_skills(&self) -> Done {
        let Some(skills) = &self.skills else {
            return Ok(json!({ "skills": [] }));
        };
        let notes = skills.notes();
        let all: Vec<Value> = skills
            .names()
            .into_iter()
            .map(|name| {
                let note = notes.get(&name).map(|note| talk::line(note, 120));
                json!({
                    "chosen": self.steps.skills.contains(&name),
                    "name": name,
                    "note": note,
                })
            })
            .collect();
        Ok(json!({ "skills": all }))
    }

    fn afar_set(&mut self, what: &str, value: Option<usize>, studio: &mut Studio) -> Done {
        let value = value.ok_or("Такого нет в списке.")?;
        let (pick, most) = match what {
            "limit" | "photo-limit" => {
                let credits = u32::try_from(value)
                    .ok()
                    .filter(|credits| *credits <= 100_000)
                    .ok_or("Столько поставить нельзя.")?;
                if what == "limit" {
                    self.clip.limit = credits;
                } else {
                    self.photo.limit = credits;
                }
                return fine();
            }
            "ratio" => (MakePick::FilmRatio, RATIOS.len()),
            "size" => (MakePick::ClipSize, RESOLUTIONS.len()),
            "mode" => (MakePick::ClipMode, 3),
            "photo-mode" => (MakePick::PhotoMode, 3),
            "photo-count" => (MakePick::PhotoCount, 8),
            _ => return no("Это выбирают на Mac."),
        };
        if value >= most {
            return no("Такого нет в списке.");
        }
        self.chose(pick, value as i32, studio);
        fine()
    }

    /// What is about to be sent, and with what: shown before it is.
    fn afar_launch(&self, only: Option<u64>) -> Done {
        let open = self.open_cards();
        let cards: Vec<&&Card> = open
            .iter()
            .filter(|card| only.is_none_or(|id| card.id == id))
            .collect();
        if cards.is_empty() {
            return no("Здесь уже нечего запускать.");
        }
        let films = self.viewed() == Step::Video;
        let mut troubles: Vec<String> = Vec::new();
        let rows: Vec<Value> = cards
            .iter()
            .map(|card| {
                let files = self.afar_files(card);
                let count = |kind: Kind| {
                    let of = |files: &Vec<(Kind, PathBuf)>| {
                        files.iter().filter(|(held, _)| *held == kind).count()
                    };
                    files.as_ref().map_or(0, of)
                };
                let picture = files.as_ref().ok().and_then(|files| {
                    let image = |(kind, _): &&(Kind, PathBuf)| *kind == Kind::Image;
                    files.iter().find(image).map(|(_, file)| name_of(file))
                });
                // Those that wait for another card go out after it.
                let waits = files == Err(String::new());
                let trouble = files.as_ref().err().cloned().unwrap_or_default();
                if !trouble.is_empty() && !troubles.contains(&trouble) {
                    troubles.push(trouble.clone());
                }
                json!({
                    "name": card.name,
                    "seconds": card.seconds,
                    "picture": picture,
                    "pictures": count(Kind::Image),
                    "sounds": count(Kind::Audio),
                    "waits": waits,
                    "trouble": trouble,
                })
            })
            .collect();
        troubles.extend(self.afar_unset(&cards));
        let costs: Vec<String> = cards
            .iter()
            .map(|card| self.phone_cost(card))
            .filter(|cost| !cost.is_empty())
            .collect();
        let credits = if films { self.clip.most() } else { 0 };
        Ok(json!({
            "films": films,
            "rows": rows,
            "troubles": troubles,
            "model": match self.viewed() {
                Step::Video => self.steps.network.clone(),
                Step::People | Step::Publish if self.site == 1 => "Flow".to_owned(),
                Step::People | Step::Publish => {
                    let model = self.photo.model.and_then(|at| IMAGE_MODELS.get(at));
                    model.copied().unwrap_or_default().to_owned()
                }
                _ => String::new(),
            },
            "size": films.then(|| RESOLUTIONS.get(self.clip.size)),
            "ratio": self.steps.ratio,
            "account": self.account_used(),
            "free": costs.is_empty(),
            "most": credits.saturating_mul(cards.len() as u32),
            // What is agreed to is this and nothing else.
            "agreed": costs.join("\n"),
        }))
    }

    /// What is still to be chosen before `cards` can go out.
    fn afar_unset(&self, cards: &[&&Card]) -> Vec<String> {
        let mut unset = Vec::new();
        match self.viewed() {
            Step::Video => {
                let held = cards.iter().find_map(|card| self.clip_settings(card).err());
                unset.extend(held);
            }
            Step::People | Step::Publish if self.site == 0 => {
                let held = |card: &&&Card| self.photo_order(card, Vec::new()).err();
                unset.extend(cards.iter().find_map(held));
            }
            _ => return unset,
        }
        if self.site == 0 && self.account_used().is_none() {
            unset.push(t("make.chooseAccount"));
        }
        unset
    }

    fn afar_card(&mut self, order: &Value, studio: &mut Studio) -> Done {
        let id = order["id"].as_u64();
        let Some(row) = self.steps.cards.iter().position(|card| Some(card.id) == id) else {
            return no("Этой карточки уже нет.");
        };
        let card = self.steps.cards[row].clone();
        let working = progress(&card, &self.jobs()) == Progress::Working;
        match order["do"].as_str().unwrap_or_default() {
            "voice" => {
                let name = order["voice"].as_str().unwrap_or_default();
                let voices = self.voices.iter().flat_map(|voices| &voices.voices);
                let known = voices.map(|voice| &voice.name).any(|held| held == name);
                if !known {
                    return no("Такого голоса нет в списке.");
                }
                self.steps.casting.insert(card.kind, name.to_owned());
                self.save(studio);
                fine()
            }
            "shelve" => {
                if card.file().is_none() {
                    return no("Сначала нужна картинка.");
                }
                self.press_card(MakeAct::CardKeep, row as i32, studio);
                fine()
            }
            _ if working => no("Оно ещё делается. Сначала отмените."),
            _ if card.taken() => no("Это принято. Сначала верните на проверку."),
            "anew" => {
                self.press_card(MakeAct::CardAnew, row as i32, studio);
                fine()
            }
            _ => {
                if !matches!(Step::at(card.step), Step::People | Step::Publish) {
                    return no("Своё фото ставят только в картинки.");
                }
                let sent = self.sent_pictures(&json!([order["photo"]]), studio)?;
                self.own_file(card.id, &sent[0], studio);
                fine()
            }
        }
    }

    fn afar_take(&mut self, picture: &str, card: Option<u64>, studio: &mut Studio) -> Done {
        if let Some(id) = card {
            let jobs = self.jobs();
            let held = self.steps.cards.iter().find(|card| card.id == id);
            let held = held.ok_or("Этой карточки уже нет.")?;
            if held.taken() || progress(held, &jobs) == Progress::Working {
                return no("Эту картинку сейчас заменить нельзя.");
            }
        }
        let Some(shelf) = self.shelf.clone() else {
            return no("Библиотека не открылась.");
        };
        self.open_shelf(card);
        let at = self
            .on_shelf()
            .iter()
            .position(|kept| name_of(&shelf.picture(kept)) == picture);
        match at {
            Some(at) => {
                self.take_kept(at, studio);
                fine()
            }
            None => {
                self.shown = None;
                no("Этого в библиотеке уже нет.")
            }
        }
    }

    // ── the cut ──

    fn afar_clip(&mut self, id: &str, how: &str, studio: &mut Studio) -> Done {
        if studio.captions.running {
            return no("Подождите: Mac ещё делает субтитры.");
        }
        let blocks = blocks(studio);
        let Some(at) = blocks.iter().position(|block| block.id.to_string() == id) else {
            return no("Этого куска на монтаже уже нет.");
        };
        if !in_a_row(&blocks) {
            return no("Куски лежат друг на друге. Это поправьте на Mac.");
        }
        let all = |block: &Block| -> Vec<ItemId> {
            std::iter::once(block.id)
                .chain(block.with.iter().copied())
                .collect()
        };
        let (command, moving) = match how {
            "up" | "down" => {
                let first = match how {
                    "up" => at.checked_sub(1),
                    _ => Some(at).filter(|at| at + 1 < blocks.len()),
                };
                let first = first.ok_or("Дальше некуда.")?;
                let (one, two) = (&blocks[first], &blocks[first + 1]);
                // They change places; the gap between them stays as it is.
                let mut moves = moved(studio, &all(two), one.from - two.from);
                let on = (two.to - two.from) + (two.from - one.to);
                moves.extend(moved(studio, &all(one), on));
                let moving = [all(one), all(two)].concat();
                (Command::MoveClips { moves }, moving)
            }
            "remove" => {
                let gone = all(&blocks[at]);
                let back = match blocks.get(at + 1) {
                    Some(next) => blocks[at].from - next.from,
                    None => 0.0,
                };
                let after: Vec<ItemId> = blocks[at + 1..].iter().flat_map(all).collect();
                let moves = moved(studio, &after, back);
                let mut commands = vec![Command::RemoveClips {
                    items: gone,
                    ripple: false,
                }];
                if !moves.is_empty() {
                    commands.push(Command::MoveClips { moves });
                }
                (Command::Batch { commands }, after)
            }
            _ => return no("Этого с телефона сделать нельзя."),
        };
        let command = studio.without_strays(command, &moving);
        let before = studio.committed().clone();
        studio.apply(command);
        if *studio.committed() == before {
            return no("Не получилось. Попробуйте на Mac.");
        }
        studio.request_preview();
        fine()
    }

    fn afar_captions(&mut self, how: &str, style: &str, studio: &mut Studio) -> Done {
        if studio.captions.running && how != "stop" {
            return no("Mac уже делает субтитры.");
        }
        let msg = match how {
            "on" => {
                if ear::model(studio).is_none() {
                    return no(
                        "Для субтитров нужна модель распознавания. Скачайте её один раз на \
                               Mac: Настройки, Распознавание.",
                    );
                }
                CaptionsMsg::All
            }
            "off" => CaptionsMsg::None,
            "stop" => CaptionsMsg::Cancel,
            "style" => {
                if concat_host::caption_styles::find(&studio.host.dirs, style).is_none() {
                    return no("Такого стиля нет.");
                }
                studio.prefs.caption_look = Some(style.to_owned());
                studio.prefs.save(&studio.host.dirs);
                CaptionsMsg::Style(crate::panes::captions::StyleMsg::Apply)
            }
            _ => return no("Этого с телефона сделать нельзя."),
        };
        on_ui(move |studio, _, _| studio.handle(Msg::Captions(msg)));
        fine()
    }

    /// The film of the project in `folder` was exported to `film`; or it
    /// turned out not to play.
    pub(crate) fn film_made(&mut self, folder: &Path, film: &Path, good: bool) {
        let put = |steps: &mut Steps| {
            steps.films.retain(|held| held != film);
            // One written in the place of another was not seen yet.
            steps.published.retain(|held| held != film);
            if good {
                steps.films.push(film.to_owned());
            }
        };
        let kept = if self.project.as_deref() == Some(folder) {
            put(&mut self.steps);
            self.steps.save(folder)
        } else {
            Steps::open(folder).and_then(|mut steps| {
                put(&mut steps);
                steps.save(folder)
            })
        };
        if let Err(error) = kept {
            log::warn!("make: the film is not noted: {error}");
        }
    }

    // ── out to be seen ──

    /// Asks first, always: with what, where to, and that everybody will
    /// see it.
    fn afar_publish(&mut self, file: &str, agreed: &str, studio: &mut Studio) -> Done {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let film = self
            .steps
            .films
            .iter()
            .find(|film| name_of(film) == file && film.is_file())
            .cloned()
            .ok_or("Сначала соберите ролик.")?;
        if self.out.busy != 0 {
            return no("Instagram ещё занят прошлым. Подождите немного.");
        }
        let Some(profile) = &self.out.profile else {
            return no("Сначала нажмите «Проверить аккаунт».");
        };
        // The person agrees to this film with these words on this account.
        let mut hasher = DefaultHasher::new();
        (&film, &self.steps.caption, &profile.id).hash(&mut hasher);
        let said = format!("{:016x}", hasher.finish());
        if agreed != said {
            let again = if self.steps.published.contains(&film) {
                "\n\nВнимание: этот ролик уже отправляли в Instagram. Он может выйти второй раз."
            } else {
                ""
            };
            let words = if self.steps.caption.trim().is_empty() {
                "Без описания."
            } else {
                "С описанием, которое вы видите."
            };
            return Ok(json!({
                "agree": said,
                "text": format!(
                    "Выложить «{}» в Instagram, аккаунт {}? {words} Ролик увидят все.{again}",
                    file_name(&film), profile.name
                ),
            }));
        }
        self.out.clip = Some(film);
        self.publish(studio);
        fine()
    }
}
