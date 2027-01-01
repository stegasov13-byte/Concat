// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! What the window shows of the Create card.

use super::cards::{Progress, Remedy, progress};
use super::radar::{self, DAYS, MOSTS, called, dollars, grouped, strongest};
use super::*;
use crate::studio::sync;
use crate::ui::{
    MakeAccountRow, MakeCardRow, MakeChangeRow, MakeFactRow, MakeFoundRow, MakeJobRow, MakeLineRow,
    MakePictureRow, MakeReelRow, MakeSaidRow, MakeShelfRow, MakeShotRow, MakeSpanRow, MakeTrendRow,
    MakeVoiceRow,
};
use concat_host::breakdown::Stage;
use concat_host::dreamina::{image_free, image_ratios, image_sizes};
use concat_host::eyes::{Change, What};
use concat_host::skills::SETS;
use concat_host::steps::{Asked, Standing};
use slint::StyledText;

/// The widest a picture is shown on a card, and looked at large.
const SMALL: u32 = 240;
const LARGE: u32 = 2400;

/// The rows the window shows. They are changed in place: a list that is
/// another one each time would take the field typed in away from under the
/// person.
#[derive(Default)]
pub(super) struct Lists {
    said: Rc<VecModel<MakeSaidRow>>,
    changes: Rc<VecModel<MakeChangeRow>>,
    cards: Rc<VecModel<MakeCardRow>>,
    pictures: Rc<VecModel<MakePictureRow>>,
    accounts: Rc<VecModel<MakeAccountRow>>,
    jobs: Rc<VecModel<MakeJobRow>>,
    shelf: Rc<VecModel<MakeShelfRow>>,
    reels: Rc<VecModel<MakeReelRow>>,
    trends: Rc<VecModel<MakeTrendRow>>,
    channels: Rc<VecModel<MakeFoundRow>>,
    tops: Rc<VecModel<SharedString>>,
    days: Rc<VecModel<SharedString>>,
    facts: Rc<VecModel<MakeFactRow>>,
    shots: Rc<VecModel<MakeShotRow>>,
    spans: Rc<VecModel<MakeSpanRow>>,
    legend: Rc<VecModel<MakeVoiceRow>>,
    lines: Rc<VecModel<MakeLineRow>>,
    shares: Rc<VecModel<SharedString>>,
    channel_names: Rc<VecModel<SharedString>>,
    mosts: Rc<VecModel<SharedString>>,
    periods: Rc<VecModel<SharedString>>,

    ratios: Rc<VecModel<SharedString>>,
    networks: Rc<VecModel<SharedString>>,
    sets: Rc<VecModel<SharedString>>,
    photo_models: Rc<VecModel<SharedString>>,
    photo_ratios: Rc<VecModel<SharedString>>,
    photo_sizes: Rc<VecModel<SharedString>>,
    clip_sizes: Rc<VecModel<SharedString>>,
    account_names: Rc<VecModel<SharedString>>,
    voices: Rc<VecModel<SharedString>>,
    models: Rc<VecModel<SharedString>>,
    steps: Rc<VecModel<SharedString>>,
    skills: Rc<VecModel<SharedString>>,
    places: Rc<VecModel<SharedString>>,

    /// Texts as they were formatted: that is not done again at every turn.
    styled: RefCell<HashMap<String, StyledText>>,
    /// The picture looked at large.
    large: RefCell<Option<(PathBuf, slint::Image)>>,
    /// The skills of a step, for what they depend on.
    used: RefCell<(String, String)>,
}

/// `rows` in `list`, and the list for the window.
fn put<T: Clone + PartialEq + 'static>(list: &Rc<VecModel<T>>, rows: Vec<T>) -> ModelRc<T> {
    sync(list, rows);
    ModelRc::from(Rc::clone(list))
}

fn put_names(
    list: &Rc<VecModel<SharedString>>,
    names: impl IntoIterator<Item = String>,
) -> ModelRc<SharedString> {
    put(list, names.into_iter().map(SharedString::from).collect())
}

/// `lines` as points under one another.
fn points(lines: &[String]) -> SharedString {
    let lines: Vec<String> = lines.iter().map(|line| format!("•\u{a0}{line}")).collect();
    lines.join("\n").into()
}

/// `number` with one place after the point, as the language writes it.
fn tenth(number: f64) -> String {
    let text = format!("{number:.1}");
    let text = text.strip_suffix(".0").unwrap_or(&text);
    text.replace('.', &t("format.point"))
}

/// A number short enough for a card.
pub(super) fn short(number: Option<u64>) -> String {
    match number {
        None => "–".to_owned(),
        Some(number @ 0..10_000) => grouped(number),
        Some(number @ 10_000..999_500) => {
            tf("format.thousands", &[&(number as f64 / 1000.0).round()])
        }
        Some(number) => tf("format.millions", &[&tenth(number as f64 / 1_000_000.0)]),
    }
}

/// How many times its usual views a clip has.
fn times(stronger: f64) -> String {
    if stronger < 10.0 {
        format!("×{}", tenth(stronger))
    } else {
        format!("×{stronger:.0}")
    }
}

/// "2026-12-28" as "28.12."; as it is when it is no day.
fn short_day(day: &str) -> String {
    match (day.get(5..7), day.get(8..10)) {
        (Some(month), Some(day)) => format!("{day}.{month}."),
        _ => day.to_owned(),
    }
}

/// How long ago `day` was, and which day it was.
pub(super) fn since(day: &str) -> String {
    let ago = match concat_host::trends::days_since(day) {
        None => return short_day(day),
        Some(0) => t("format.today"),
        Some(1) => t("format.yesterday"),
        Some(days) => tf("format.daysAgo", &[&days]),
    };
    format!("{ago} · {}", short_day(day))
}

/// A step's name.
pub(super) fn step_name(step: Step) -> String {
    match step {
        Step::Story => t("make.story"),
        Step::People => t("make.people"),
        Step::Board => t("make.board"),
        Step::Voice => t("make.voice"),
        Step::Video => t("make.video"),
        Step::Montage => t("make.montage"),
        Step::Publish => t("make.publish"),
    }
}

/// What a card is of.
pub(super) fn kind_name(kind: &str) -> String {
    match kind {
        "character" => t("make.character"),
        "location" => t("make.location"),
        "master" => t("make.master"),
        "cover" => t("make.cover"),
        "storyboard" => t("make.storyboard"),
        "other" => t("make.other"),
        kind => kind.to_owned(),
    }
}

/// Claude's answer without what the window has no form for: a heading is a
/// line in bold, a table one line a row.
fn plainer(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut fenced = false;
    for line in text.lines() {
        let bare = line.trim();
        if bare.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        let row = bare.len() > 1 && bare.starts_with('|');
        if row && bare.chars().all(|letter| "|-: ".contains(letter)) {
            continue;
        }
        if bare.len() > 2 && bare.chars().all(|letter| "-*_ ".contains(letter)) {
            out.push('\n');
            continue;
        }
        let line = if row {
            bare.trim_matches('|')
                .split('|')
                .map(str::trim)
                .collect::<Vec<_>>()
                .join(" · ")
        } else if bare.starts_with('#') && !fenced {
            let heading = bare.trim_start_matches('#').trim().replace("**", "");
            format!("**{heading}**\n")
        } else if fenced {
            bare.to_owned()
        } else {
            line.trim_end().trim_start_matches("> ").to_owned()
        };
        // What looks like a tag would be taken for one.
        out.push_str(&line.replace('<', "\\<"));
        // The person's lines stay lines.
        out.push_str(if line.is_empty() { "\n" } else { "  \n" });
    }
    out
}

/// What a change does, in a line.
fn change_line(change: &Change) -> String {
    let name = change.name.trim();
    match change.what {
        What::Story => t("make.didStory"),
        What::Storyboard => t("make.didBoard"),
        What::Caption => t("make.didCaption"),
        What::Card => tf("make.didCard", &[&name]),
        What::CardRemove => tf("make.didCardRemove", &[&name]),
        What::Rule => tf("make.didRule", &[&change.text.trim()]),
        What::ProjectRule => tf("make.didProjectRule", &[&change.text.trim()]),
        What::Skill => tf("make.didSkill", &[&name]),
        What::Film => t("make.didFilm"),
        What::Step => tf(
            "make.didStep",
            &[&step_name(Step::at(change.step.saturating_sub(1)))],
        ),
        What::Prepare => t("make.didPrepare"),
        What::Generate if name.is_empty() => t("make.didGenerateAll"),
        What::Generate => tf("make.didGenerate", &[&name]),
        What::Accept => t("make.didAccept"),
        What::Redo => t("make.didRedo"),
        What::Undo => t("make.didUndo"),
        What::Title => tf("make.didTitle", &[&change.text.trim()]),
        What::ClipSplit => t("make.didSplit"),
        What::ClipRemove => t("make.didRemove"),
        What::ClipTrim => t("make.didTrim"),
        What::ClipMove => t("make.didMove"),
        What::ClipVolume => t("make.didVolume"),
    }
}

/// Whether a change that was made can be taken back.
fn undoes(asked: &Asked) -> bool {
    !matches!(
        asked.change.what,
        What::Step | What::Prepare | What::Generate | What::Accept | What::Redo | What::Undo
    )
}

fn credits(credits: u32) -> SharedString {
    match credits {
        0 => SharedString::default(),
        credits => credits.to_string().into(),
    }
}

fn at(index: Option<usize>) -> i32 {
    index.map_or(-1, |index| index as i32)
}

impl MakePane {
    /// `text` with its bold and its lists.
    fn styled(&self, text: &str) -> StyledText {
        let mut held = self.lists.styled.borrow_mut();
        if held.len() > 600 {
            held.clear();
        }
        held.entry(text.to_owned())
            .or_insert_with(|| {
                StyledText::from_markdown(&plainer(text))
                    .unwrap_or_else(|_| StyledText::from_plain_text(text))
            })
            .clone()
    }

    /// The picture in `file`, no larger than `size`.
    fn read_picture(file: &Path, size: u32) -> slint::Image {
        let read = image::ImageReader::open(file)
            .and_then(|reader| reader.with_guessed_format())
            .map_err(|error| error.to_string())
            .and_then(|reader| reader.decode().map_err(|error| error.to_string()));
        match read {
            Ok(picture) => {
                let picture = if picture.width().max(picture.height()) > size {
                    picture.thumbnail(size, size)
                } else {
                    picture
                }
                .into_rgba8();
                slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(
                    picture.as_raw(),
                    picture.width(),
                    picture.height(),
                ))
            }
            Err(error) => {
                log::warn!("make: {} is not shown: {error}", file.display());
                slint::Image::default()
            }
        }
    }

    /// A small copy of the picture in `file`, read once.
    pub(super) fn small(&self, file: &Path) -> slint::Image {
        self.thumbs
            .borrow_mut()
            .entry(file.to_owned())
            .or_insert_with(|| Self::read_picture(file, SMALL))
            .clone()
    }

    fn large(&self) -> slint::Image {
        let mut held = self.lists.large.borrow_mut();
        let Some(file) = self.looked_at() else {
            *held = None;
            return slint::Image::default();
        };
        if held.as_ref().is_none_or(|(path, _)| path != file) {
            *held = Some((file.clone(), Self::read_picture(file, LARGE)));
        }
        held.as_ref()
            .map(|(_, picture)| picture.clone())
            .unwrap_or_default()
    }

    /// The skills the step looked at goes by, by their names.
    fn used(&self) -> String {
        let (set, wan) = self.set();
        let step = self.viewed();
        let key = format!("{set} {wan} {step:?} {:?}", self.personal.placed);
        let mut held = self.lists.used.borrow_mut();
        if held.0 != key {
            let rules = self.skills_for(step, "");
            let mut used = rules.used.join(", ");
            if rules.cut {
                used = tf("make.skillsCut", &[&used]);
            }
            *held = (key, used);
        }
        held.1.clone()
    }

    /// What is going on, in a line; nothing while nothing is.
    pub(super) fn doing(&self) -> String {
        if self.preparing {
            t("make.writingCards")
        } else if self.thinking.is_some() {
            t("make.thinking")
        } else if self.quoting.is_some() {
            t("make.askingPrice")
        } else if self.speaking.is_some() {
            t("make.speaking")
        } else if self.signing.is_some() {
            t("make.signingIn")
        } else if self.looking {
            t("make.looking")
        } else {
            match self.out.busy {
                1 => t("make.readingReels"),
                2 => t("make.publishing"),
                3 => t("make.fetchingReel"),
                4 => t("unique.making"),
                _ => String::new(),
            }
        }
    }

    pub(super) fn said_rows(&self) -> (Vec<MakeSaidRow>, Vec<MakeChangeRow>) {
        let mut changes = Vec::new();
        let said = self
            .steps
            .chat
            .iter()
            .enumerate()
            .filter(|(_, said)| said.step == self.view)
            .map(|(row, said)| {
                for (index, asked) in said.changes.iter().enumerate() {
                    changes.push(MakeChangeRow {
                        said: row as i32,
                        index: index as i32,
                        text: change_line(&asked.change).into(),
                        state: match asked.standing {
                            Standing::Offered => 0,
                            Standing::Made => 1,
                            Standing::Undone => 2,
                            Standing::Failed => 3,
                        },
                        why: match asked.standing {
                            Standing::Failed => asked.before.as_deref().unwrap_or("").into(),
                            _ => SharedString::default(),
                        },
                        undoes: undoes(asked),
                    });
                }
                let text = if said.draft.is_empty() {
                    said.text.clone()
                } else {
                    format!("{}\n\n{}", said.text, said.draft)
                };
                MakeSaidRow {
                    at: row as i32,
                    mine: said.mine,
                    trouble: said.trouble,
                    sheet: said.sheet,
                    rich: if said.mine || said.trouble {
                        StyledText::default()
                    } else {
                        self.styled(&text)
                    },
                    text: text.into(),
                }
            })
            .collect();
        (said, changes)
    }

    fn card_rows(&self, jobs: &[Job]) -> (Vec<MakeCardRow>, Vec<MakePictureRow>) {
        let voices = self.voices.as_ref().map(|voices| &voices.voices);
        let mut pictures = Vec::new();
        let rows = self
            .steps
            .cards
            .iter()
            .enumerate()
            .filter(|(_, card)| card.step == self.view)
            .map(|(row, card)| {
                let progress = progress(card, jobs);
                let pictured = matches!(self.viewed(), Step::People | Step::Publish);
                if pictured {
                    for (index, file) in card.files.iter().enumerate().take(8) {
                        pictures.push(MakePictureRow {
                            card: row as i32,
                            index: index as i32,
                            shown: self.small(file),
                            chosen: index == card.chosen,
                        });
                    }
                }
                MakeCardRow {
                    at: row as i32,
                    name: card.name.as_str().into(),
                    kind: kind_name(&card.kind).into(),
                    text: card.text.as_str().into(),
                    seconds: card.seconds as i32,
                    uses: card
                        .uses
                        .iter()
                        .map(|used| format!("{} = {}", used.reference, used.name))
                        .collect::<Vec<_>>()
                        .join(", ")
                        .into(),
                    state: match progress {
                        Progress::Proposed => 0,
                        Progress::Working => 1,
                        Progress::Done => 2,
                        Progress::Failed(_) => 3,
                    },
                    why: match progress {
                        Progress::Failed(why) => why.into(),
                        _ => SharedString::default(),
                    },
                    remedy: match self.remedy(card, jobs) {
                        Some(Remedy::SignIn) => t("make.signIn"),
                        Some(Remedy::Pay) => t("make.payInstead"),
                        Some(Remedy::Size(at)) => {
                            let sizes = self
                                .photo
                                .model
                                .and_then(|model| IMAGE_MODELS.get(model))
                                .map(|model| image_sizes(model));
                            let size = sizes.and_then(|sizes| sizes.get(at).copied());
                            tf("make.sizeInstead", &[&size.unwrap_or("2K")])
                        }
                        None => String::new(),
                    }
                    .into(),
                    file: card
                        .file()
                        .map(|file| file_name(file))
                        .unwrap_or_default()
                        .into(),
                    voice: self
                        .steps
                        .casting
                        .get(&card.kind)
                        .and_then(|wanted| voices?.iter().position(|voice| voice.name == *wanted))
                        .map_or(-1, |at| at as i32),
                    editing: self.editing == Some(card.id),
                }
            })
            .collect();
        (rows, pictures)
    }

    fn job_rows(jobs: &[Job]) -> Vec<MakeJobRow> {
        jobs.iter()
            .map(|job| MakeJobRow {
                name: job.name.as_str().into(),
                detail: format!(
                    "{} · {} · {}{}",
                    job.account,
                    job.order.model,
                    job.order.resolution,
                    match job.order.made {
                        Made::Video => format!(" · {} s", job.order.duration),
                        Made::Image => format!(" · ×{}", job.order.count),
                    }
                )
                .into(),
                state: match job.state {
                    State::Waiting => 0,
                    State::Sent => 1,
                    State::Done => 2,
                    State::Failed(_) => 3,
                },
                paid: job.order.limit > 0,
                limit: job.order.limit.to_string().into(),
                why: match &job.state {
                    State::Failed(error) => site_trouble(error).into(),
                    _ => SharedString::default(),
                },
            })
            .collect()
    }

    /// The pages of the settings.
    fn settings_data(&self, data: &mut MakeData) {
        let lists = &self.lists;
        let model = |chosen: &str| {
            eyes::MODELS
                .iter()
                .position(|model| *model == chosen)
                .map_or(-1, |at| at as i32)
        };
        data.claude = self.claude;
        data.instruction = self.personal.instruction.as_str().into();
        data.models = put_names(
            &lists.models,
            eyes::MODELS.iter().map(|model| match *model {
                "" => t("make.modelOwn"),
                model => model.to_owned(),
            }),
        );
        data.model_write = model(&self.personal.models.write);
        data.model_look = model(&self.personal.models.look);
        data.model_small = model(&self.personal.models.small);
        data.steps = put_names(&lists.steps, Step::ALL.map(step_name));
        data.rule_step = self.rule_step as i32;
        data.step_rule = eyes::instruction(Step::at(self.rule_step)).into();
        data.step_rule_own = self.personal.steps.contains_key(&self.rule_step);
        data.skills = put_names(
            &lists.skills,
            self.skills.iter().flat_map(|skills| skills.names()),
        );
        data.skill = at(self.skill);
        data.skill_text = self.skill_text.as_str().into();
        data.places = put_names(
            &lists.places,
            [t("make.bySet"), t("make.everyStep")]
                .into_iter()
                .chain(Step::ALL.map(step_name)),
        );
        data.skill_place = self
            .skill_name()
            .and_then(|name| self.personal.placed.get(&name))
            .map_or(0, |step| *step as i32 + 1);
        data.has_key = self.has_key;
        data.key = self.key.as_str().into();
        data.flow_signed = match self.personal.flow_signed {
            None => 0,
            Some(true) => 1,
            Some(false) => 2,
        };
        data.instagram = self
            .out
            .profile
            .as_ref()
            .map(|profile| profile.name.as_str().into())
            .unwrap_or_default();
    }

    /// Trends and channels.
    fn radar_data(&self, data: &mut MakeData) {
        let radar = &self.radar;
        let kept = &radar.kept;
        data.trends_open = radar.open;
        data.has_trends_key = radar.has_key;
        data.trends_key = radar.key.as_str().into();
        data.trends_limit = radar.limit.as_str().into();
        data.trends_spent = dollars(kept.spent()).into();
        data.trends_most = dollars(kept.limit).into();
        let tops = concat_host::trends::TOPS;
        data.trends_tops = put_names(&self.lists.tops, tops.map(|top| top.to_string()));
        let place = tops.iter().position(|top| *top == kept.wanted);
        data.trends_top = place.unwrap_or(tops.len() - 1) as i32;
        let spans = concat_host::trends::SPANS;
        data.trends_spans = put_names(
            &self.lists.days,
            [t("trends.today"), t("trends.days"), t("trends.week")],
        );
        let place = spans.iter().position(|days| *days == kept.days);
        data.trends_span = place.unwrap_or(spans.len() - 1) as i32;
        let shown = if kept.top.is_empty() {
            kept.days
        } else {
            kept.top_days
        };
        data.trends_title = radar::trends_title(shown).into();
        data.trends_wanted = kept.wanted.to_string().into();
        // The launch screen shows them too.
        if !radar.open && self.project.is_some() {
            return;
        }
        data.trends_doing = match &radar.reading {
            None => String::new(),
            Some((_, cancel)) if cancel.load(Ordering::Relaxed) => t("trends.stopping"),
            Some((Reading::Week, _)) => t("trends.finding"),
            Some((Reading::Clip(stage), _)) => match stage {
                Stage::Fetching => t("trends.fetching"),
                Stage::Frames => t("breakdown.frames"),
                Stage::Speech => t("breakdown.speech"),
                Stage::Watching(part, parts) => tf("breakdown.watching", &[part, parts]),
                Stage::Concluding => t("breakdown.concluding"),
            },
            Some((Reading::Study, _)) => t("trends.studying"),
            Some((Reading::Channel(name), _)) => tf("trends.reading", &[name]),
        }
        .into();
        data.find_price = dollars(kept.find_cost()).into();
        if !kept.found.is_empty() {
            data.trends_found = tf("trends.found", &[&kept.found]).into();
        }
        data.trends_summary = kept.study.summary.as_str().into();
        data.trends_works = points(&kept.study.works);
        data.trends_ideas = points(&kept.study.ideas);
        let number = |number: Option<u64>| number.map_or_else(|| "–".to_owned(), grouped);
        data.trends = put(
            &self.lists.trends,
            kept.top
                .iter()
                .enumerate()
                .map(|(row, clip)| MakeTrendRow {
                    name: format!("{}. @{} · {}", row + 1, clip.owner, clip.day).into(),
                    numbers: tf(
                        "trends.numbers",
                        &[
                            &number(clip.views),
                            &number(clip.likes),
                            &number(clip.comments),
                            &format!("{:.0}", clip.seconds),
                        ],
                    )
                    .into(),
                    caption: clip.caption.replace('\n', " ").into(),
                    why: clip.why.as_str().into(),
                    owner: clip.owner.as_str().into(),
                    since: since(&clip.day).into(),
                    kind: clip.kind.as_str().into(),
                    title: match clip.title.trim() {
                        "" => called(clip),
                        title => title,
                    }
                    .into(),
                    views: short(clip.views).into(),
                    likes: short(clip.likes).into(),
                    comments: short(clip.comments).into(),
                    shown: if clip.picture.as_os_str().is_empty() {
                        slint::Image::default()
                    } else {
                        self.small(&clip.picture)
                    },
                })
                .collect(),
        );
        data.channel = radar.channel.as_str().into();
        self.channels_data(data);
        if let Some(watched) = &radar.watched {
            data.watch_open = true;
            data.watch_row = watched.at as i32;
        }
        self.breakdown_data(data);
    }

    /// The clip that was taken apart.
    fn breakdown_data(&self, data: &mut MakeData) {
        let Some((clip, taken)) = &self.radar.taken else {
            return;
        };
        let seconds = |length: f64| tf("breakdown.seconds", &[&tenth(length)]);
        let whole = taken.looked.max(0.1);
        let share = |length: f64| (length / whole) as f32;
        data.breakdown_open = true;
        data.breakdown_title = tf("breakdown.of", &[&clip.owner]).into();
        let mut seen = tf(
            "breakdown.seen",
            &[&grouped(taken.frames as u64), &tenth(taken.rate)],
        );
        if taken.seconds - taken.looked > 1.0 {
            let part = tf("breakdown.onlyFirst", &[&seconds(taken.looked)]);
            seen = format!("{seen} {part}");
        }
        data.breakdown_seen = seen.into();

        let mut facts = vec![
            (seconds(taken.seconds), t("breakdown.length")),
            (taken.shots.len().to_string(), t("breakdown.count")),
            (seconds(taken.usual()), t("breakdown.usual")),
        ];
        if let Some(first) = taken.first_word() {
            facts.push((seconds(first), t("breakdown.firstWord")));
            facts.push((seconds(taken.silent()), t("breakdown.silent")));
        }
        data.breakdown_facts = put(
            &self.lists.facts,
            facts
                .into_iter()
                .map(|(number, name)| MakeFactRow {
                    number: number.into(),
                    name: name.into(),
                })
                .collect(),
        );
        data.breakdown_hold = taken.hold.as_str().into();
        data.breakdown_least = taken
            .shots
            .iter()
            .map(|shot| share(shot.end - shot.start))
            .fold(1.0, f32::min);
        data.breakdown_shots = put(
            &self.lists.shots,
            taken
                .shots
                .iter()
                .map(|shot| {
                    let how = radar::joint(shot.joint);
                    let length = seconds(shot.end - shot.start);
                    MakeShotRow {
                        shown: if shot.picture.as_os_str().is_empty() {
                            slint::Image::default()
                        } else {
                            self.small(&shot.picture)
                        },
                        name: shot.name.as_str().into(),
                        note: if how.is_empty() {
                            length
                        } else {
                            format!("{length} · {how}")
                        }
                        .into(),
                        what: shot.what.as_str().into(),
                        start: share(shot.start),
                        share: share(shot.end - shot.start),
                    }
                })
                .collect(),
        );

        // Whoever speaks first has the first colour.
        let mut voices: Vec<&str> = Vec::new();
        for line in taken.lines.iter().filter(|line| !line.pause) {
            if !voices.contains(&line.who.as_str()) {
                voices.push(&line.who);
            }
        }
        let tone = |line: &concat_host::breakdown::Line| {
            let at = voices.iter().position(|who| *who == line.who);
            if line.pause {
                -1
            } else {
                at.unwrap_or(0) as i32
            }
        };
        let mut legend: Vec<MakeVoiceRow> = voices
            .iter()
            .enumerate()
            .map(|(at, who)| MakeVoiceRow {
                name: (*who).into(),
                tone: at as i32,
            })
            .collect();
        if taken.lines.iter().any(|line| line.pause) {
            legend.push(MakeVoiceRow {
                name: t("breakdown.silence").into(),
                tone: -1,
            });
        }
        data.breakdown_voices = put(&self.lists.legend, legend);
        data.breakdown_spans = put(
            &self.lists.spans,
            taken
                .lines
                .iter()
                .map(|line| MakeSpanRow {
                    start: share(line.start),
                    share: share(line.end - line.start),
                    tone: tone(line),
                })
                .collect(),
        );
        data.breakdown_lines = put(
            &self.lists.lines,
            taken
                .lines
                .iter()
                .map(|line| MakeLineRow {
                    time: radar::second(line.start).into(),
                    who: if line.pause {
                        t("breakdown.pause").into()
                    } else {
                        line.who.as_str().into()
                    },
                    said: if line.pause {
                        seconds(line.end - line.start).into()
                    } else {
                        format!("«{}»", line.text).into()
                    },
                    how: line.how.as_str().into(),
                    why: line.why.as_str().into(),
                    tone: tone(line),
                })
                .collect(),
        );
        data.breakdown_take = points(&taken.take);
        data.breakdown_change = points(&taken.change);
    }

    /// The channels, and the strongest of their clips.
    fn channels_data(&self, data: &mut MakeData) {
        /// So many are on the page; the table has them all.
        const SHOWN: usize = 10;
        let kept = &self.radar.kept;
        let wish = &kept.wish;
        data.channel_names = put_names(&self.lists.channel_names, wish.names.iter().cloned());
        data.channel_shares = put_names(
            &self.lists.shares,
            [t("trends.withoutShares"), t("trends.withShares")],
        );
        data.channel_share = i32::from(wish.sent);
        data.channel_mosts = put_names(
            &self.lists.mosts,
            MOSTS.map(|most| match most {
                0 => t("trends.all"),
                most => tf("trends.top", &[&most]),
            }),
        );
        let place = MOSTS.iter().position(|most| *most == wish.most);
        data.channel_most = place.unwrap_or(0) as i32;
        data.channel_periods = put_names(
            &self.lists.periods,
            [t("trends.months"), t("trends.year"), t("trends.allTime")],
        );
        let place = DAYS.iter().position(|days| *days == wish.days);
        data.channel_period = place.unwrap_or(DAYS.len() - 1) as i32;
        if !wish.names.is_empty() {
            let cost = dollars(wish.cost());
            data.gather_price = tf("trends.gatherCost", &[&cost, &wish.names.len()]).into();
        }

        let found = strongest(&kept.channels);
        if found.is_empty() {
            return;
        }
        let looked: usize = kept
            .channels
            .iter()
            .map(|channel| channel.looked.max(channel.clips.len()))
            .sum();
        data.channels_title = tf("trends.gathered", &[&found.len()]).into();
        data.channels_from = tf(
            "trends.gatheredFrom",
            &[
                &kept.channels.len(),
                &grouped(looked as u64),
                &kept.channels[0].read,
            ],
        )
        .into();
        let shown = found.len().min(SHOWN);
        data.channels_note = tf("trends.firstOnly", &[&shown, &found.len()]).into();
        let number = |number: Option<u64>| number.map_or_else(|| "–".to_owned(), grouped);
        data.channel_clips = put(
            &self.lists.channels,
            found
                .into_iter()
                .take(SHOWN)
                .map(|(channel, clip)| MakeFoundRow {
                    channel: format!("@{}", channel.name).into(),
                    day: short_day(&clip.day).into(),
                    title: called(clip).into(),
                    views: number(clip.views).into(),
                    likes: number(clip.likes).into(),
                    comments: number(clip.comments).into(),
                    stronger: channel.stronger(clip).map(times).unwrap_or_default().into(),
                })
                .collect(),
        );
        let study = &kept.channels_study;
        data.channels_summary = study.summary.as_str().into();
        data.channels_works = points(&study.works);
        data.channels_ideas = points(&study.ideas);
    }

    /// The last step's own.
    fn out_data(&self, data: &mut MakeData) {
        data.caption = self.steps.caption.as_str().into();
        data.out_clip = self
            .out
            .clip
            .as_deref()
            .map(file_name)
            .unwrap_or_default()
            .into();
        data.out_link = self.out.link.as_str().into();
        data.out_busy = self.out.busy != 0;
        data.reels_read = self.out.profile.is_some();
        data.reels = put(
            &self.lists.reels,
            self.out
                .profile
                .iter()
                .flat_map(|profile| &profile.reels)
                .map(|reel| MakeReelRow {
                    day: reel.day.as_str().into(),
                    caption: reel.caption.replace('\n', " ").into(),
                    numbers: tf(
                        "make.reelNumbers",
                        &[
                            &reel.views,
                            &reel
                                .likes
                                .map_or_else(|| "–".to_owned(), |likes| likes.to_string()),
                            &reel.shares,
                            &format!("{:.1}", reel.watched),
                            &format!("{:.0}", reel.skipped),
                        ],
                    )
                    .into(),
                })
                .collect(),
        );
    }

    /// The window's.
    pub fn data(&self, studio: &Studio) -> MakeData {
        // Behind an open project with nothing of it shown there is nothing
        // to say.
        let settings = Self::in_settings(studio);
        if !self.open && !settings && self.project.is_some() {
            return MakeData::default();
        }
        let lists = &self.lists;
        let (hear_field, hear_state) = self.hearing.state();
        let accounts = self
            .queue
            .as_ref()
            .map(|queue| queue.accounts())
            .unwrap_or_default();
        let mut data = MakeData {
            open: self.open,
            project: self.project.is_some(),
            idea: self.idea.as_str().into(),
            hear_field,
            hear_state,
            attached: self
                .attached
                .iter()
                .map(|file| file_name(file))
                .collect::<Vec<_>>()
                .join(", ")
                .into(),
            doing: self.doing().into(),
            signing: match &self.signing {
                None => -1,
                Some((Signing::Flow, _)) => -2,
                Some((Signing::Dreamina(name), _)) => {
                    at(accounts.iter().position(|account| account.name == *name))
                }
            },
            looking: self.looking,
            renaming: at(self.renaming),
            removing: at(self.removing),
            account_name: self.account_name.as_str().into(),
            accounts: put(
                &lists.accounts,
                accounts
                    .iter()
                    .map(|account| MakeAccountRow {
                        name: account.name.as_str().into(),
                        credits: account
                            .credits
                            .map(|credits| credits.to_string().into())
                            .unwrap_or_default(),
                        signed: account.signed,
                        busy: self
                            .queue
                            .as_ref()
                            .is_some_and(|queue| queue.busy(&account.name)),
                    })
                    .collect(),
            ),
            account_names: put_names(
                &lists.account_names,
                accounts.iter().map(|account| account.name.clone()),
            ),
            account: at(self.account_row()),
            ..MakeData::default()
        };
        if settings {
            self.settings_data(&mut data);
        }
        if settings || self.radar.open || self.project.is_none() {
            self.radar_data(&mut data);
        }
        if !self.open {
            return data;
        }

        let jobs = self.jobs();
        let (said, changes) = self.said_rows();
        let (cards, pictures) = self.card_rows(&jobs);
        let step = self.viewed();
        data.view = self.view as i32;
        data.step = self.steps.current() as i32;
        data.accepted = Step::ALL
            .iter()
            .filter(|step| self.steps.accepted(**step))
            .count() as i32;
        data.sheet_said = said.iter().any(|said| said.sheet);
        data.said = put(&lists.said, said);
        data.changes = put(&lists.changes, changes);
        data.cards = put(&lists.cards, cards);
        data.pictures = put(&lists.pictures, pictures);
        data.question = self.question.as_str().into();
        data.thinking = self.thinking.is_some();
        data.stoppable = self.thinking.is_some() || self.quoting.is_some();
        data.live = self.styled(&self.live);
        data.signed_out = self.signed_out;
        data.used = self.used().into();
        data.rules = self.steps.rules.as_str().into();
        data.sets = put_names(
            &lists.sets,
            [
                t("make.setFilm"),
                t("make.setMusic"),
                t("make.setSeries"),
                t("make.setNarrator"),
                t("make.setNone"),
            ],
        );
        let (set, _) = self.set();
        data.set = at(SETS.iter().position(|held| *held == set));

        data.story = self.steps.story.as_str().into();
        data.board = self.steps.board.as_str().into();
        data.ratios = put_names(&lists.ratios, RATIOS.iter().map(|ratio| (*ratio).into()));
        data.ratio = at(RATIOS.iter().position(|ratio| *ratio == self.steps.ratio));
        data.seconds = credits(self.steps.seconds);
        data.networks = put_names(
            &lists.networks,
            VIDEO_MODELS.iter().map(|model| (*model).into()),
        );
        data.network = at(self.network());

        data.site = self.site;
        data.flow_models = flow::MODELS.join(", ").into();
        data.flow_open = self.flow.is_some();
        data.flow_signed = i32::from(self.personal.flow_signed == Some(true));
        let model = self.photo.model.and_then(|at| IMAGE_MODELS.get(at));
        let sizes = model.map(|model| image_sizes(model)).unwrap_or_default();
        data.photo_models = put_names(
            &lists.photo_models,
            IMAGE_MODELS.iter().map(|model| (*model).into()),
        );
        data.photo_model = at(self.photo.model);
        data.photo_ratios = put_names(
            &lists.photo_ratios,
            std::iter::once(t("make.ratioByCard")).chain(
                model
                    .map(|model| image_ratios(model))
                    .unwrap_or_default()
                    .iter()
                    .map(|ratio| (*ratio).to_owned()),
            ),
        );
        data.photo_ratio = self.photo_ratio as i32;
        data.photo_sizes = put_names(
            &lists.photo_sizes,
            sizes.iter().map(|size| {
                // Which of them the free way has is known before it fails.
                if model.is_some_and(|model| image_free(model, size)) {
                    (*size).to_owned()
                } else {
                    tf("make.sizePaid", &[size])
                }
            }),
        );
        data.photo_size = self.photo.size as i32;
        data.photo_count = self.photo_count as i32 - 1;
        data.photo_mode = self.photo.mode;
        data.photo_limit = credits(self.photo.limit);
        data.clip_sizes = put_names(
            &lists.clip_sizes,
            RESOLUTIONS.iter().map(|size| (*size).to_owned()),
        );
        data.clip_size = self.clip.size as i32;
        data.clip_mode = self.clip.mode;
        data.clip_limit = credits(self.clip.limit);

        data.open_cards = self.open_cards().len() as i32;
        data.price = self
            .price()
            .map(|price| price.to_string().into())
            .unwrap_or_default();
        data.confirm = match &self.confirm {
            None => String::new(),
            Some(Confirm::Cards(ids, total)) => tf("make.confirmCards", &[&ids.len(), total]),
            Some(Confirm::Again(reel)) => {
                let first: String = reel.caption.lines().next().unwrap_or("").into();
                let mut short: String = first.chars().take(60).collect();
                if short.len() < first.len() {
                    short.push('…');
                }
                let name = self.out.profile.as_ref().map(|profile| &profile.name);
                tf(
                    "make.confirmAgain",
                    &[&reel.day, &short, &name.cloned().unwrap_or_default()],
                )
            }
            Some(Confirm::Publish) => tf(
                "make.confirmPublish",
                &[
                    &self.out.clip.as_deref().map(file_name).unwrap_or_default(),
                    &self
                        .out
                        .profile
                        .as_ref()
                        .map(|profile| profile.name.clone())
                        .unwrap_or_default(),
                ],
            ),
        }
        .into();
        data.card_text = self.card_text.as_str().into();
        data.card_seconds = credits(self.card_seconds);
        data.card_note = self.card_note.as_str().into();

        data.has_key = self.has_key;
        data.voices = put_names(
            &lists.voices,
            self.voices
                .iter()
                .flat_map(|voices| &voices.voices)
                .map(|voice| voice.name.clone()),
        );
        data.voices_left = self
            .voices
            .as_ref()
            .map(|voices| voices.left.to_string().into())
            .unwrap_or_default();

        data.running = self.running.is_some();
        data.waiting = jobs
            .iter()
            .filter(|job| matches!(job.state, State::Waiting | State::Sent))
            .count() as i32;
        data.most = self
            .queue
            .as_ref()
            .map_or(0, |queue| queue.most())
            .to_string()
            .into();
        data.jobs = put(&lists.jobs, Self::job_rows(&jobs));
        data.note = self.note.as_str().into();
        data.piece = piece(studio)
            .map(|(_, _, name, from, to)| format!("{name}: {from:.1}–{to:.1} s").into())
            .unwrap_or_default();

        if step == Step::Publish {
            self.out_data(&mut data);
        }
        if let Some(looked) = &self.looked
            && let Some(card) = self.steps.cards.iter().find(|card| card.id == looked.card)
        {
            data.looking_at = true;
            data.look_name =
                format!("{} · {}/{}", card.name, looked.index + 1, card.files.len()).into();
            data.look_chosen = looked.index == card.chosen;
            data.look = self.large();
        }
        if let Some(shown) = &self.shown {
            data.shelf_open = true;
            data.shelf_kind = shown.kind;
            data.shelf_query = shown.query.as_str().into();
            let kept = self.on_shelf();
            data.shelf = put(
                &lists.shelf,
                kept.iter()
                    .map(|kept| MakeShelfRow {
                        name: kept.name.as_str().into(),
                        kind: kind_name(&kept.kind).into(),
                        shown: self
                            .shelf
                            .as_ref()
                            .map_or_else(slint::Image::default, |shelf| {
                                self.small(&shelf.picture(kept))
                            }),
                    })
                    .collect(),
            );
        }
        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_shown_formatted_whatever_is_in_it() {
        let text = "# Szene 1\n\nMila: **Hallo**\nLeon: <leise> ja\n\n| Zeit | Bild |\n|---|---|\n\
                    | 0 s | Küche |\n\n- eins\n- zwei\n\n---\n```\ncode\n```\n> Zitat";
        let plain = plainer(text);
        assert!(plain.contains("**Szene 1**"), "{plain}");
        assert!(plain.contains("0 s · Küche"), "{plain}");
        assert!(!plain.contains("---") && !plain.contains("```"), "{plain}");
        StyledText::from_markdown(&plain).expect("shown with its formatting");
    }
}
