// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! What does well on Instagram: the clips the whole world watched most this
//! week, and everything a channel has out, with its numbers.
//!
//! Instagram shows this to nobody through its own interface, so Apify is
//! asked, with the key of the person's account there. It takes money by the
//! clip. Every request carries the most it may cost, which Apify keeps to,
//! and that much is written down as spent before it goes out: a program
//! that is closed halfway has counted too much rather than too little.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

fn base() -> String {
    #[cfg(test)]
    if let Some(place) = tests::PLACE.with_borrow(Clone::clone) {
        return place;
    }
    "https://api.apify.com/v2".to_owned()
}

/// Reads the clips of Instagram's own trending topics.
const TRENDING: &str = "s_actors~instagram-trending-reels";
/// Looks clips up by what they are about. Instagram lists few for a word and
/// mostly old ones; this one goes on to what those who made them published
/// since. What its filters leave out costs nothing.
const WORDS: &str = "deepmine~instagram-reels-search";
/// The same, and knows which of them Instagram says were made with AI. It
/// gives up early when its filters leave nothing.
const SEARCH: &str = "automation_craft~instagram-search-scraper";
/// Reads a channel's clips, and how many follow it. Instagram lists them by
/// day alone, so the strongest are only known once all were read.
const READER: &str = "deepmine~instagram-reels-scraper";
/// The same for seven times as much, when the first one fails.
const REELS: &str = "s_actors~instagram-reels-scraper";
/// Reads how often a channel's clips were sent on, which the others do not
/// know.
const SHARES: &str = "data-slayer~instagram-profile-reels";

/// What Apify takes in dollars without a subscription, which is the most:
/// for a clip from each of them.
const TRENDING_EACH: f64 = 0.00064;
const WORDS_EACH: f64 = 0.00065;
const SEARCH_EACH: f64 = 0.00051;
/// For a word that brought anything, and for starting it.
const WORD_EACH: f64 = 0.00042;
const SEARCH_START: f64 = 0.0075;
const READER_EACH: f64 = 0.00008;
const SHARES_EACH: f64 = 0.0025;
/// What a clip is taken to cost when Apify does not say.
const DEAREST: f64 = 0.005;
/// For starting, and for looking a channel up.
const START: f64 = 0.006;
/// Apify starts nothing for less.
const LEAST: f64 = 0.01;

/// What is looked up, in English and in German: clips from elsewhere are not
/// wanted. A run is over
/// once it brought as much as it may, so there are several, and what brings
/// most stands first.
const WITH_AI: &[&str] = &[
    "ai video",
    "ai animation",
    "ai film",
    "ki video",
    "ai generated",
    "ai art",
    "ki film",
    "ai short film",
    "made with ai",
    "ai story",
    "ai cat",
    "ai funny",
    "ai movie",
    "ai character",
    "veo 3",
    "sora",
    "kling ai",
    "seedance",
    "runway ai",
    "midjourney",
    "higgsfield",
    "ai commercial",
    "ai cartoon",
    "ai horror",
    "ai baby",
    "ai music video",
];
/// The kinds of clips that can be made with AI. Most is read of these: the
/// world's most watched are mostly people showing themselves, and broad
/// words bring the same.
const KINDS: &[&str] = &[
    "ai animation",
    "ai film",
    "ai video",
    "ai commercial",
    "3d animation",
    "cartoon",
    "animated story",
    "anime",
    "short film",
    "comedy skit",
    "funny commercial",
    "creative ad",
    "ki video",
    "kurzfilm",
];
const ABOUT_LIFE: &[&str] = &[
    "funny",
    "comedy",
    "skit",
    "relatable",
    "pov",
    "couple",
    "love story",
    "relationship",
    "marriage",
    "family",
    "mom",
    "dad",
    "friends",
    "school",
    "office",
    "story time",
    "plot twist",
    "drama",
    "sad story",
    "motivation",
];
const ABOUT_FILM: &[&str] = &[
    "animation",
    "cartoon",
    "3d animation",
    "anime",
    "short film",
    "animated story",
    "cinematic",
    "movie scene",
    "fantasy",
    "horror",
    "funny animals",
    "cat",
    "dog",
    "talking animals",
    "fairy tale",
    "dragon",
    "robot",
    "superhero",
    "satisfying",
    "magic",
    "funny commercial",
    "creative ad",
];
/// The same where German is spoken. On their own, or the English ones would
/// use up what a run may bring.
const GERMAN: &[&str] = &[
    "beziehung",
    "liebe",
    "lustig",
    "familie",
    "freundschaft",
    "alltag",
    "zeichentrick",
    "werbung",
    "kindheit",
    "humor deutsch",
];
/// Out of how many days the clips may be: today, two days, a week.
pub const SPANS: [i64; 3] = [1, 2, 7];

/// From how many views on a clip may count: the choices.
pub const LEASTS: [u64; 5] = [10_000, 50_000, 100_000, 300_000, 1_000_000];
/// How many clips of one channel are asked for.
const OF_ONE: usize = 2;

/// What is looked for.
#[derive(Clone, Copy, Debug)]
pub struct Search {
    /// How far to look, one of [`TOPS`].
    pub wanted: usize,
    /// Out of how many days, one of [`SPANS`].
    pub days: i64,
    /// From how many views on.
    pub least: u64,
    /// Only what Instagram itself says was made with AI.
    pub marked: bool,
}

/// How much is looked for: each clip that is read costs.
struct Reach {
    /// Each run: who looks, for which words, how many clips a word may
    /// bring, and how many the run.
    runs: Vec<(&'static str, &'static [&'static str], usize, usize)>,
    /// Asked for of the whole world's topics, where nobody is told what was
    /// made with AI.
    trending: usize,
}

impl Reach {
    fn of(top: usize, marked: bool) -> Reach {
        let top = top.clamp(TOPS[0], TOPS[3]);
        let share = |whole: usize| (whole * top / TOPS[3]).max(10);
        let runs = if marked {
            vec![
                (SEARCH, WITH_AI, 3, share(70)),
                (SEARCH, ABOUT_FILM, 1, share(20)),
                (SEARCH, ABOUT_LIFE, 1, share(15)),
                (SEARCH, GERMAN, 1, share(15)),
            ]
        } else {
            vec![
                (WORDS, KINDS, 30, share(110)),
                (WORDS, WITH_AI, 4, share(50)),
                (WORDS, ABOUT_LIFE, 3, share(20)),
                (WORDS, GERMAN, 3, share(20)),
                // For the mark the others do not know.
                (SEARCH, WITH_AI, 1, share(25)),
            ]
        };
        Reach {
            runs,
            trending: if marked { 0 } else { share(30) },
        }
    }

    /// How many clips it brings at most.
    fn clips(&self) -> usize {
        self.trending + self.runs.iter().map(|(.., most)| most).sum::<usize>()
    }

    /// What it costs at most, in dollars.
    fn cost(&self) -> f64 {
        let words: f64 = self
            .runs
            .iter()
            .map(|(actor, words, _, most)| run_price(actor, words.len(), *most))
            .sum();
        let topics = match self.trending {
            0 => 0.0,
            most => price(most, TRENDING_EACH),
        };
        words + topics
    }
}

/// What `actor` takes at most for looking up so many `words`.
fn run_price(actor: &str, words: usize, clips: usize) -> f64 {
    if actor == SEARCH {
        word_price(words, clips)
    } else {
        // It takes nothing for starting.
        (clips as f64 * WORDS_EACH).max(LEAST)
    }
}

/// What looking so many `words` up costs at most, for so many `clips`.
fn word_price(words: usize, clips: usize) -> f64 {
    SEARCH_START + words as f64 * WORD_EACH + clips as f64 * SEARCH_EACH
}

/// How many of a channel's clips are read, the newest.
pub const MOST_CLIPS: usize = 1000;
/// How many of them may be asked how often they were sent on: an account
/// without a subscription is not told of more.
const MOST_SENT: usize = 100;
/// The most channels read in one go.
pub const MOST_CHANNELS: usize = 20;
/// How far can be looked. What that brings at most says [`at_most`].
pub const TOPS: [usize; 4] = [5, 10, 15, 20];

/// How many clips a search that looks as far as `top` brings at most.
pub fn at_most(top: usize, marked: bool) -> usize {
    Reach::of(top, marked).clips()
}

/// What a clip is, going by what is written to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    /// Drawn or animated.
    Animation,
    /// An acted scene.
    Skit,
    /// A commercial.
    Ad,
    /// None of these.
    Other,
}

impl Theme {
    /// What `clip` is.
    pub fn of(clip: &Clip) -> Theme {
        let text = clip.caption.to_lowercase();
        let words: Vec<&str> = text
            .split(|letter: char| !letter.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();
        let is = |whole: &[&str], within: &[&str]| {
            words
                .iter()
                .any(|word| whole.contains(word) || within.iter().any(|part| word.contains(part)))
        };
        if is(
            &[
                "ad",
                "ads",
                "advert",
                "advertising",
                "werbung",
                "werbespot",
                "werbefilm",
            ],
            &["commercial"],
        ) {
            Theme::Ad
        } else if is(
            &["3d", "pixar", "trickfilm"],
            &["animat", "cartoon", "anime", "zeichentrick"],
        ) {
            Theme::Animation
        } else if is(
            &[
                "pov",
                "drama",
                "couple",
                "couples",
                "beziehung",
                "plottwist",
                "story",
            ],
            &[
                "comedy",
                "skit",
                "sketch",
                "shortfilm",
                "kurzfilm",
                "funny",
                "lustig",
                "humor",
                "humour",
            ],
        ) || text.contains("short film")
            || text.contains("plot twist")
        {
            Theme::Skit
        } else {
            Theme::Other
        }
    }
}

/// How many clips are remembered as liked, and as hidden.
const REMEMBERED: usize = 300;

/// Why nothing was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrendError {
    /// Apify does not know the key.
    BadKey,
    /// The account at Apify has nothing left.
    NoMoney,
    /// There was nothing: what Apify says to it.
    Nothing(String),
    /// There were clips, and Claude took none of them.
    NoneFit,
    /// Something else: what.
    Failed(String),
    /// The person stopped it.
    Cancelled,
}

/// A clip somebody has out.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clip {
    /// Whose it is.
    pub owner: String,
    /// The day it was published, "2026-12-23".
    pub day: String,
    /// Its description.
    pub caption: String,
    /// Its numbers; nothing where Instagram does not say.
    pub views: Option<u64>,
    /// How often it was liked.
    pub likes: Option<u64>,
    /// How often it was commented on.
    pub comments: Option<u64>,
    /// How often it was sent on.
    pub shares: Option<u64>,
    /// How long it is, in seconds.
    pub seconds: f64,
    /// Its page.
    pub link: String,
    /// How many follow whose it is.
    pub followers: Option<u64>,
    /// Where its cover and the clip itself are, for a while.
    pub cover: String,
    /// The clip itself.
    pub video: String,
    /// The cover, once it is here.
    pub picture: PathBuf,
    /// Why it does well, as Claude sees it.
    pub why: String,
    /// What kind of clip it is, in a word or two.
    pub kind: String,
    /// What holds the viewer, in a few words.
    pub title: String,
    /// Instagram says it was made with AI.
    pub ai: bool,
}

impl Clip {
    /// What it is called in its link.
    pub fn code(&self) -> &str {
        code(&self.link)
    }

    /// Whether `other` is the same clip, whoever brought it.
    pub fn same(&self, other: &Clip) -> bool {
        self.code() == other.code()
    }
}

/// What the week's clips have in common, as Claude sees it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Study {
    /// In a few sentences.
    pub summary: String,
    /// What works in them.
    pub works: Vec<String>,
    /// What to make of it in the person's own films.
    pub ideas: Vec<String>,
}

/// A channel that was read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Channel {
    /// Its name on Instagram.
    pub name: String,
    /// The day it was read.
    pub read: String,
    /// How many follow it.
    pub followers: Option<u64>,
    /// Its strongest clips, those seen most first.
    pub clips: Vec<Clip>,
    /// Out of how many they were chosen; zero when they are all there were.
    pub looked: usize,
    /// How often its clips were seen on average, the weak ones too.
    pub average: u64,
}

impl Channel {
    /// How many times its usual views `clip` has.
    pub fn stronger(&self, clip: &Clip) -> Option<f64> {
        let average = match self.average {
            0 => average(&self.clips),
            average => average,
        };
        (average > 0).then_some(clip.views? as f64 / average as f64)
    }
}

/// How often `clips` were seen on average.
fn average(clips: &[Clip]) -> u64 {
    let views: Vec<u64> = clips.iter().filter_map(|clip| clip.views).collect();
    views.iter().sum::<u64>() / (views.len() as u64).max(1)
}

/// What is wanted of the channels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wish {
    /// Whose.
    pub names: Vec<String>,
    /// How many of the strongest of each; zero for all.
    pub most: usize,
    /// Of the last so many days; zero for all.
    pub days: i64,
    /// How often they were sent on too, which costs more.
    pub sent: bool,
}

impl Default for Wish {
    fn default() -> Self {
        Wish {
            names: Vec::new(),
            most: 5,
            days: 0,
            sent: false,
        }
    }
}

impl Wish {
    /// The most that reading one of the channels costs.
    pub fn each(&self) -> f64 {
        let read = MOST_CLIPS as f64 * READER_EACH;
        if self.sent {
            read + price(MOST_SENT, SHARES_EACH)
        } else {
            read
        }
    }

    /// The most that reading them all costs.
    pub fn cost(&self) -> f64 {
        self.each() * self.names.len() as f64
    }
}

/// What is kept of all this.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trends {
    /// The channels read last.
    pub channels: Vec<Channel>,
    /// What their strongest clips have in common.
    pub channels_study: Study,
    /// What is wanted of which channels.
    pub wish: Wish,
    /// The clips of the week.
    pub top: Vec<Clip>,
    /// How many of them are wanted.
    pub wanted: usize,
    /// Out of how many days the next ones are to be, one of [`SPANS`].
    pub days: i64,
    /// Out of how many days these are.
    pub top_days: i64,
    /// From how many views on the next ones count, one of [`LEASTS`].
    pub least: u64,
    /// The next ones are to be marked as made with AI.
    pub marked: bool,
    /// What they have in common.
    pub study: Study,
    /// The day they were found.
    pub found: String,
    /// The clips the person liked, and those below they hid,
    /// the last first.
    pub liked: Vec<Clip>,
    /// Those not to be seen again.
    pub hidden: Vec<Clip>,
    /// What Claude advises of the week's, by their codes, the best first;
    /// nothing when it was not asked.
    pub advice: Option<Vec<String>>,
    /// The most a month may cost, in dollars.
    pub limit: f64,
    /// The month `spent` is of, "2026-12".
    month: String,
    spent: f64,
}

impl Default for Trends {
    fn default() -> Self {
        Trends {
            channels: Vec::new(),
            channels_study: Study::default(),
            wish: Wish::default(),
            top: Vec::new(),
            wanted: TOPS[3],
            days: SPANS[2],
            top_days: SPANS[2],
            least: LEASTS[3],
            marked: false,
            study: Study::default(),
            found: String::new(),
            liked: Vec::new(),
            hidden: Vec::new(),
            advice: None,
            // What Apify gives away every month.
            limit: 5.0,
            month: String::new(),
            spent: 0.0,
        }
    }
}

impl Trends {
    /// What is kept in `folder`. A file that cannot be read is an error:
    /// what was spent is in it.
    pub fn open(folder: &Path) -> Result<Trends, String> {
        match std::fs::read_to_string(folder.join("trends.json")) {
            Ok(text) => {
                let mut kept: Trends =
                    serde_json::from_str(&text).map_err(|error| format!("trends.json: {error}"))?;
                // Channels were kept without the wish once.
                if kept.wish.names.is_empty() {
                    let names = kept.channels.iter().map(|channel| channel.name.clone());
                    kept.wish.names = names.take(MOST_CHANNELS).collect();
                }
                Ok(kept)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Trends::default()),
            Err(error) => Err(format!("trends.json: {error}")),
        }
    }

    /// Keeps it in `folder`, whole or not at all.
    pub fn save(&self, folder: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(folder)?;
        let aside = folder.join("trends.json.new");
        std::fs::write(&aside, serde_json::to_string(self)?)?;
        std::fs::rename(aside, folder.join("trends.json"))
    }

    /// What this month has cost so far.
    pub fn spent(&self) -> f64 {
        if self.month == today()[..7] {
            self.spent
        } else {
            0.0
        }
    }

    /// What may still be spent this month.
    pub fn left(&self) -> f64 {
        (self.limit - self.spent()).max(0.0)
    }

    /// Counts `cost` as spent; nothing when the month has not that much
    /// left, or too little for anything.
    #[must_use]
    pub fn reserve(&mut self, cost: f64) -> bool {
        if cost < LEAST || cost > self.left() + 1e-9 {
            return false;
        }
        self.spent = self.spent() + cost;
        today()[..7].clone_into(&mut self.month);
        true
    }

    /// Of `reserved`, only `cost` was taken.
    pub fn settle(&mut self, reserved: f64, cost: f64) {
        self.spent = (self.spent - reserved + cost).max(0.0);
    }

    /// Whether the person liked `clip`, or hid it.
    pub fn taste(&self, clip: &Clip) -> Option<bool> {
        let among = |list: &[Clip]| list.iter().any(|held| held.same(clip));
        if among(&self.hidden) {
            Some(false)
        } else {
            among(&self.liked).then_some(true)
        }
    }

    /// The person likes `clip`, or hides it; not any more when they did
    /// before. Nothing else is done to clips like it, or of whose it is.
    pub fn mark(&mut self, clip: &Clip, liked: bool) {
        let before = self.taste(clip);
        self.liked.retain(|held| !held.same(clip));
        self.hidden.retain(|held| !held.same(clip));
        if before != Some(liked) {
            let list = if liked {
                &mut self.liked
            } else {
                &mut self.hidden
            };
            list.insert(0, clip.clone());
            list.truncate(REMEMBERED);
        }
    }

    /// Whether the cover at `picture` is still shown anywhere.
    pub fn shows(&self, picture: &Path) -> bool {
        let all = self.top.iter().chain(&self.liked).chain(&self.hidden);
        all.into_iter().any(|clip| clip.picture == picture)
    }

    /// What is looked for next.
    pub fn search(&self) -> Search {
        Search {
            wanted: self.wanted,
            days: self.days,
            least: self.least,
            marked: self.marked,
        }
    }

    /// The most that looking for the week's clips costs.
    pub fn find_cost(&self) -> f64 {
        Reach::of(self.wanted, self.marked).cost()
    }
}

/// What `clips` of them cost at most.
fn price(clips: usize, each: f64) -> f64 {
    (clips as f64 * each + START).max(LEAST)
}

/// The key kept in `config`, if one was given.
pub fn key(config: &Path) -> Option<String> {
    crate::lumean::read_key(config, "apify.key")
}

/// Keeps `key` in `config`, for the person's eyes only.
pub fn keep_key(config: &Path, key: &str) -> std::io::Result<()> {
    crate::lumean::write_key(config, "apify.key", key)
}

/// The names of all channels in `text`, which may be several.
pub fn channel_names(text: &str) -> Option<Vec<String>> {
    let typed = text.split(|letter: char| letter.is_whitespace() || ",;".contains(letter));
    typed
        .filter(|typed| !typed.is_empty())
        .map(channel_name)
        .collect::<Option<Vec<String>>>()
        .filter(|names| !names.is_empty())
}

/// The channel's name in what was typed: its name, with or without the
/// sign before it, or its address.
pub fn channel_name(text: &str) -> Option<String> {
    let text = text.trim();
    let name = match text.split_once("instagram.com/") {
        Some((_, rest)) => rest,
        None => text.trim_start_matches('@'),
    };
    let name = match text.contains("instagram.com/") {
        true => name.split(['/', '?', '#']).next().unwrap_or(""),
        false => name,
    }
    .to_lowercase();
    let page = ["p", "reel", "reels", "explore", "stories", "tv", "popular"];
    let fits = (1..=30).contains(&name.len())
        && name
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || "._".contains(letter));
    (fits && !page.contains(&name.as_str())).then_some(name)
}

/// The day so many days after the first of 1970, "2026-12-30".
pub fn day(days: i64) -> String {
    // Years are counted from March: the odd day is then the last of one.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let date = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{date:02}")
}

fn days_now() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| (since.as_secs() / 86_400) as i64)
}

/// Today, "2026-12-30".
pub fn today() -> String {
    day(days_now())
}

/// How many days ago `text`, "2026-12-30", was.
pub fn days_since(text: &str) -> Option<i64> {
    let now = days_now();
    // Nothing on Instagram is older than this.
    (0..=8000).find(|ago| day(now - ago) == text)
}

/// The day so many days before today.
pub(crate) fn days_ago(days: i64) -> String {
    day(days_now() - days)
}

/// A request to Apify. The key is in its head, not in the address.
fn ask(key: &str, path: &str, body: Option<&Value>) -> Result<Value, Refused> {
    let url = format!("{}{path}", base());
    let connect = Duration::from_secs(20);
    let read = Duration::from_secs(90);
    let trust = crate::net::Trust::System;
    let prepare = |request: ureq::Request| request.set("Authorization", &format!("Bearer {key}"));
    let answer = match body {
        Some(body) => crate::net::post(&url, connect, read, trust, &prepare, body),
        None => crate::net::get(&url, connect, read, trust, &prepare),
    };
    let failed = |why: String| Refused {
        error: TrendError::Failed(why),
        unheard: true,
    };
    match answer {
        Ok(answer) => {
            let mut text = String::new();
            // Longer than what ureq reads into a text by itself.
            std::io::Read::read_to_string(&mut answer.into_reader(), &mut text)
                .map_err(|error| failed(error.to_string()))?;
            serde_json::from_str(&text).map_err(|error| failed(error.to_string()))
        }
        Err(failure) => {
            use crate::net::Cause;
            let unheard = !matches!(
                failure.cause,
                Cause::Status(400..=499)
                    | Cause::Offline
                    | Cause::Dns
                    | Cause::Refused
                    | Cause::Blocked
                    | Cause::Certificate
                    | Cause::Proxy
            );
            let cause = failure.cause;
            let error = match failure.error {
                ureq::Error::Status(401, _) => TrendError::BadKey,
                ureq::Error::Status(402, _) => TrendError::NoMoney,
                ureq::Error::Status(code, answer) => {
                    let said = answer.into_string().unwrap_or_default();
                    let said: Value = serde_json::from_str(&said).unwrap_or_default();
                    let kind = said["error"]["type"].as_str().unwrap_or_default();
                    if kind.contains("usage") || kind.contains("not-enough") {
                        TrendError::NoMoney
                    } else {
                        let said = said["error"]["message"].as_str().unwrap_or_default();
                        TrendError::Failed(format!("{code} {said}").trim().to_owned())
                    }
                }
                ureq::Error::Transport(_) => TrendError::Failed(cause.describe()),
            };
            Err(Refused { error, unheard })
        }
    }
}

/// A request that brought nothing.
struct Refused {
    error: TrendError,
    /// It may have been carried out all the same.
    unheard: bool,
}

/// What `run` was charged for, in dollars; nothing when it does not say.
fn charged(run: &Value) -> Option<f64> {
    let counts = run["chargedEventCounts"].as_object()?;
    Some(
        counts
            .iter()
            .map(|(event, count)| {
                let told = &run["pricingInfo"]["pricingPerEvent"]["actorChargeEvents"][event];
                let price = told["eventPriceUsd"]
                    .as_f64()
                    .or_else(|| {
                        told["eventTieredPricingUsd"]["FREE"]["tieredEventPriceUsd"].as_f64()
                    })
                    .unwrap_or(DEAREST);
                price * count.as_f64().unwrap_or(0.0)
            })
            .sum(),
    )
}

/// What came of a request, and what it cost.
#[derive(Clone, Debug)]
pub struct Outcome<T> {
    /// What it brought.
    pub found: Result<T, TrendError>,
    /// In dollars.
    pub cost: f64,
    /// It came to its end, rather than to the end of the money.
    pub whole: bool,
    /// Nothing came of any word looked up, so what there is are only the
    /// topics of the day.
    pub wordless: bool,
}

impl<T> Outcome<T> {
    fn none(error: TrendError, cost: f64) -> Outcome<T> {
        Outcome {
            found: Err(error),
            cost,
            whole: false,
            wordless: false,
        }
    }
}

/// Has `actor` work on `input` for no more than `most` dollars, and returns
/// the rows it brings.
fn run(
    key: &str,
    actor: &str,
    input: &Value,
    most: f64,
    cancel: &AtomicBool,
) -> Outcome<Vec<Value>> {
    let begun = ask(
        key,
        &format!("/actors/{actor}/runs?maxTotalChargeUsd={most:.4}&timeout=1800"),
        Some(input),
    );
    let mut state = match begun {
        Ok(mut answer) => answer["data"].take(),
        Err(refused) => {
            return Outcome::none(refused.error, if refused.unheard { most } else { 0.0 });
        }
    };
    let Some(id) = state["id"]
        .as_str()
        .filter(|id| plain(id))
        .map(str::to_owned)
    else {
        return Outcome::none(TrendError::Failed("no run".to_owned()), most);
    };
    let mut stopped = false;
    let mut lost = 0;
    loop {
        let standing = state["status"].as_str().unwrap_or_default();
        if !["READY", "RUNNING", "TIMING-OUT", "ABORTING"].contains(&standing) {
            break;
        }
        if cancel.load(Ordering::Relaxed) && !stopped {
            stopped = true;
            // One that is not heard runs on, and is counted as it ends.
            let _ = ask(key, &format!("/actor-runs/{id}/abort"), Some(&json!({})));
        }
        match ask(key, &format!("/actor-runs/{id}?waitForFinish=3"), None) {
            Ok(mut answer) => {
                lost = 0;
                state = answer["data"].take();
            }
            // The network may be away for a moment; the run goes on.
            Err(_) if lost < 20 && !(stopped && lost > 2) => {
                lost += 1;
                std::thread::sleep(Duration::from_secs(3));
            }
            Err(refused) => {
                let error = if stopped {
                    TrendError::Cancelled
                } else {
                    refused.error
                };
                return Outcome::none(error, most);
            }
        }
    }
    let cost = charged(&state).map_or(most, |cost| cost.min(most));
    // Why there is little or nothing, it says here alone.
    let told: String = state["statusMessage"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(400)
        .collect();
    log::info!("trends: {actor}: {} for {cost:.4}: {told}", state["status"]);
    if stopped {
        return Outcome::none(TrendError::Cancelled, cost);
    }
    let rows = state["defaultDatasetId"]
        .as_str()
        .filter(|id| plain(id))
        .ok_or_else(|| TrendError::Failed("no list".to_owned()))
        .and_then(|list| rows(key, list));
    Outcome {
        found: rows.and_then(|rows| {
            // What went wrong is a row of the list, or stands beside it.
            let good = |row: &&Value| row["error"].is_null() && row["errorDescription"].is_null();
            if rows.iter().any(|row| good(&row)) {
                return Ok(rows);
            }
            let said = rows
                .iter()
                .find_map(|row| row["errorDescription"].as_str().or(row["error"].as_str()))
                .or(state["statusMessage"].as_str())
                .unwrap_or_default();
            Err(TrendError::Nothing(said.chars().take(200).collect()))
        }),
        cost,
        whole: state["status"] == "SUCCEEDED" && cost + 0.002 < most,
        wordless: false,
    }
}

/// The clips among the rows of `out`.
fn clips(out: Outcome<Vec<Value>>) -> Outcome<Vec<Clip>> {
    Outcome {
        found: out.found.and_then(|rows| {
            let clips: Vec<Clip> = rows.iter().filter_map(clip).collect();
            if clips.is_empty() {
                Err(TrendError::Nothing(String::new()))
            } else {
                Ok(clips)
            }
        }),
        cost: out.cost,
        whole: out.whole,
        wordless: out.wordless,
    }
}

/// Whether `id` can stand in an address as it is.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|letter| letter.is_ascii_alphanumeric())
}

/// All rows of the list `list`.
fn rows(key: &str, list: &str) -> Result<Vec<Value>, TrendError> {
    const PAGE: usize = 250;
    let mut all = Vec::new();
    loop {
        let page = ask(
            key,
            &format!(
                "/datasets/{list}/items?format=json&offset={}&limit={PAGE}",
                all.len()
            ),
            None,
        )
        .map_err(|refused| refused.error)?;
        let Value::Array(page) = page else {
            return Err(TrendError::Failed("no list".to_owned()));
        };
        let whole = page.len() == PAGE;
        all.extend(page);
        if !whole {
            return Ok(all);
        }
    }
}

/// The clip in a row; nothing when the row is of something else. Each of
/// those asked has names of its own for the same.
fn clip(row: &Value) -> Option<Clip> {
    let link = row["reelUrl"].as_str().or(row["url"].as_str())?;
    if !link.starts_with("https://www.instagram.com/") {
        return None;
    }
    // The list says what became of each word, too.
    if row["type"].as_str().is_some_and(|kind| kind != "reel") {
        return None;
    }
    let text = |fields: &[&str]| {
        fields
            .iter()
            .find_map(|field| row[*field].as_str())
            .unwrap_or_default()
            .to_owned()
    };
    let count = |fields: &[&str]| fields.iter().find_map(|field| row[*field].as_u64());
    Some(Clip {
        owner: row["owner"]["username"]
            .as_str()
            .map_or_else(|| text(&["ownerUsername", "authorUsername"]), str::to_owned)
            .to_lowercase(),
        day: text(&["postedAt"]).get(..10).unwrap_or_default().to_owned(),
        caption: text(&["caption"]),
        views: count(&["plays", "playCount"]),
        likes: count(&["likes", "likeCount"]),
        comments: count(&["comments", "commentCount"]),
        seconds: ["durationSeconds", "videoDuration"]
            .iter()
            .find_map(|field| row[*field].as_f64())
            .unwrap_or(0.0),
        link: link.to_owned(),
        followers: count(&["profileFollowers", "authorFollowers"]),
        cover: text(&["coverUrl", "cover", "thumbnailUrl", "displayUrl"]),
        video: text(&["videoUrl"]),
        ai: marked(&row["aiLabel"]),
        ..Clip::default()
    })
}

/// Whether `label`, what Instagram says of AI, says anything.
fn marked(label: &Value) -> bool {
    match label {
        Value::Null => false,
        Value::Bool(made) => *made,
        Value::String(said) => {
            !["", "none", "false", "no"].contains(&said.trim().to_lowercase().as_str())
        }
        Value::Array(said) => !said.is_empty(),
        Value::Object(said) => !said.is_empty(),
        Value::Number(_) => true,
    }
}

/// What a clip is called in its link.
fn code(link: &str) -> &str {
    link.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

/// The first of `names` in `row` that `fits`, those further out first.
fn within<'a, T>(
    row: &'a Value,
    names: &[&str],
    fits: impl Fn(&'a Value) -> Option<T>,
) -> Option<T> {
    let mut layer = vec![row];
    while !layer.is_empty() {
        for held in &layer {
            if let Some(found) = names.iter().find_map(|name| fits(held.get(*name)?)) {
                return Some(found);
            }
        }
        layer = layer
            .into_iter()
            .filter_map(Value::as_object)
            .flat_map(|held| held.values())
            .collect();
    }
    None
}

/// Writes down on `clips` how often they were sent on, from `rows`, and
/// returns on how many.
fn share(clips: &mut [Clip], rows: &[Value]) -> usize {
    let known: std::collections::HashMap<&str, u64> = rows
        .iter()
        .filter_map(|row| {
            let code = within(row, &["code", "shortcode"], Value::as_str)?;
            let names = ["share_count", "shareCount", "shares", "reshare_count"];
            Some((code, within(row, &names, Value::as_u64)?))
        })
        .collect();
    let mut count = 0;
    for clip in clips {
        clip.shares = known.get(code(&clip.link)).copied();
        count += usize::from(clip.shares.is_some());
    }
    count
}

/// Each of `clips` once, seen most first.
fn once(mut clips: Vec<Clip>) -> Vec<Clip> {
    clips.sort_by_key(|clip| std::cmp::Reverse(clip.views.unwrap_or(0)));
    let mut met = std::collections::HashSet::new();
    clips.retain(|clip| met.insert(clip.code().to_owned()));
    clips
}

/// Looks for the clips that were seen most, as `search` has it, and puts
/// their covers into `folder`. All that is found comes, seen most first.
/// The clips themselves stay where they are.
pub fn find(key: &str, search: &Search, folder: &Path, cancel: &AtomicBool) -> Outcome<Vec<Clip>> {
    let mut out = look_up(search, &|actor, input, most| {
        run(key, actor, input, most, cancel)
    });
    out.found = out.found.map(|mut found| {
        // Eight at a time, or two hundred covers take their while.
        for some in found.chunks_mut(8) {
            std::thread::scope(|scope| {
                for clip in some {
                    scope.spawn(|| clip.picture = fetch(clip, &clip.cover, "jpg", folder, cancel));
                }
            });
        }
        found
    });
    out
}

/// Words that say a clip is from India or its neighbours, which its makers
/// like to put into the tags of clips described in English.
const INDIAN: &[&str] = &[
    "india",
    "indian",
    "indians",
    "bharat",
    "desi",
    "hindi",
    "hinglish",
    "bollywood",
    "tollywood",
    "kollywood",
    "tamil",
    "telugu",
    "malayalam",
    "kannada",
    "marathi",
    "punjabi",
    "bhojpuri",
    "gujarati",
    "bengali",
    "haryanvi",
    "urdu",
    "mumbai",
    "delhi",
    "kolkata",
    "chennai",
    "hyderabad",
    "bangalore",
    "kerala",
    "punjab",
    "rajasthan",
    "pakistan",
    "pakistani",
    "bangladesh",
    "nepali",
    "diwali",
    "bhai",
    "yaar",
    "rupees",
];
/// Of these a tag may be made up with others, "#indiancomedy". No other word
/// has them in it.
const IN_A_TAG: &[&str] = &[
    "indianc",
    "indianr",
    "indianm",
    "indianv",
    "indianw",
    "indianf",
    "hindi",
    "bollywood",
    "desimeme",
    "desicomedy",
    "bhojpuri",
    "punjabi",
    "pakistani",
];
/// Small words, which tell a language best: of those wanted, and of others
/// that are written with the same letters.
const WANTED: &[&str] = &[
    "the", "and", "you", "your", "is", "are", "was", "with", "this", "that", "for", "of", "to",
    "it", "my", "her", "his", "when", "what", "who", "der", "die", "das", "und", "ich", "du",
    "ist", "nicht", "ein", "eine", "mit", "wenn", "auf", "sie", "wir", "wie", "für", "von",
];
const OTHERS: &[&str] = &[
    "el", "los", "las", "que", "una", "por", "para", "como", "pero", "muy", "esta", "cuando",
    "você", "não", "uma", "isso", "meu", "minha", "mais", "quando", "les", "est", "une", "pour",
    "dans", "avec", "je", "vous", "pas", "sur", "il", "che", "di", "non", "sono", "della", "per",
    "bir", "bu", "ve", "için", "çok", "ama", "yang", "dan", "ini", "itu", "tidak", "aku", "hai",
    "kya", "nahi", "nahin", "mera", "meri", "tera", "aur", "ka", "ko", "nie", "jest", "się",
];

/// Whether the description of `clip` says that it comes from elsewhere than
/// where English or German is spoken. What says nothing may stay: Claude
/// sees its cover.
fn from_elsewhere(clip: &Clip) -> bool {
    let text = clip.caption.to_lowercase();
    let (mut letters, mut strange) = (0, 0);
    for letter in text.chars().filter(|letter| letter.is_alphabetic()) {
        // A sign of Korean, Chinese or Japanese says as much as some letters.
        let weight = if letter >= '\u{1100}' && !('\u{1e00}'..='\u{1fff}').contains(&letter) {
            3
        } else {
            1
        };
        letters += weight;
        // Behind these come Greek, Cyrillic and all the others.
        if letter > '\u{24f}' && !('\u{1e00}'..='\u{1eff}').contains(&letter) {
            strange += weight;
        }
    }
    // A word or two in another script do not make it foreign.
    if strange >= 4 && strange * 4 > letters {
        return true;
    }
    let (mut wanted, mut others) = (0, 0);
    let words = text.split(|letter: char| !letter.is_alphabetic() && letter != '#');
    for word in words.filter(|word| !word.is_empty()) {
        let bare = word.trim_start_matches('#');
        if INDIAN.contains(&bare)
            || (word.starts_with('#') && IN_A_TAG.iter().any(|part| bare.contains(part)))
        {
            return true;
        }
        if WANTED.contains(&bare) {
            wanted += 1;
        } else if OTHERS.contains(&bare) {
            others += 1;
        }
    }
    others >= 2 && others > wanted
}

/// An actor at work: its name, what it is given, and the most it may cost.
type Worker<'a> = &'a (dyn Fn(&str, &Value, f64) -> Outcome<Vec<Value>> + Sync);

/// How many actors work at once. An account without a subscription may have
/// five, and refuses the next; one is left for what else the person runs.
const AT_ONCE: usize = 4;

/// Does `work` for each number below `count`, [`AT_ONCE`] of them at a time,
/// and returns what came of each, in order; nothing for one that broke down.
fn a_few_at_a_time<T: Send>(count: usize, work: &(dyn Fn(usize) -> T + Sync)) -> Vec<Option<T>> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut done: Vec<Option<T>> = std::iter::repeat_with(|| None).take(count).collect();
    std::thread::scope(|scope| {
        let hands: Vec<_> = (0..AT_ONCE.min(count))
            .map(|_| {
                scope.spawn(|| {
                    let mut found = Vec::new();
                    loop {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        if at >= count {
                            return found;
                        }
                        let one =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(at)));
                        found.push((at, one.ok()));
                    }
                })
            })
            .collect();
        for (at, one) in hands
            .into_iter()
            .flat_map(|hand| hand.join().unwrap_or_default())
        {
            done[at] = one;
        }
    });
    done
}

/// The clips `search` is after, without their covers.
fn look_up(search: &Search, work: Worker<'_>) -> Outcome<Vec<Clip>> {
    let reach = Reach::of(search.wanted, search.marked);
    let begins = days_ago(search.days);
    let mut asked: Vec<(&str, Value, f64)> = reach
        .runs
        .iter()
        .map(|(actor, words, of_each, most)| {
            let input = if *actor == SEARCH {
                json!({
                    "searchTypes": ["reels"],
                    "keywords": words,
                    "maxResultsPerKeyword": of_each,
                    "maxResults": most,
                    "sortBy": "mostPlayed",
                    "postedSince": begins,
                    "minPlays": search.least,
                    "includeDetails": true,
                    // Without these hardly anything is of this week.
                    "includeCreatorReels": true,
                    "maxReelsPerCreator": OF_ONE,
                    "maxRunSeconds": 900,
                    "captionLanguages": ["en", "de"],
                })
            } else {
                json!({
                    "keywords": words,
                    "maxResultsPerKeyword": of_each,
                    "maxResults": most,
                    "sortBy": "most_viewed",
                    "maxAgeDays": search.days,
                    "minPlays": search.least,
                    "searchCreatorReels": true,
                    // Few who make a funny clip write "funny" under it. What
                    // is said to be made with AI should say so.
                    "requireKeywordMatch": *words == WITH_AI,
                })
            };
            (*actor, input, run_price(actor, words.len(), *most))
        })
        .collect();
    if reach.trending > 0 {
        let input = json!({
            // It knows no two days; the third is left out below.
            "postedWithin": match search.days {
                ..=1 => "24 hours",
                2 => "3 days",
                _ => "7 days",
            },
            "sortBy": "plays",
            "minPlays": search.least,
            "maxReels": reach.trending,
            // One thing everybody films would fill the list.
            "maxReelsPerTopic": 5,
        });
        asked.push((TRENDING, input, price(reach.trending, TRENDING_EACH)));
    }
    let at_work = |at: usize| clips(work(asked[at].0, &asked[at].1, asked[at].2));
    let mut came: Vec<Outcome<Vec<Clip>>> = a_few_at_a_time(asked.len(), &at_work)
        .into_iter()
        .zip(&asked)
        .map(|(one, (_, _, most))| {
            one.unwrap_or_else(|| Outcome::none(TrendError::Failed(String::new()), *most))
        })
        .collect();
    // Apify refuses what is too much at once with the same number as what
    // cannot be paid for. Alone it is let in, if it was only that.
    let refused = |one: &Outcome<Vec<Clip>>| matches!(one.found, Err(TrendError::NoMoney));
    if !came.iter().all(refused) {
        for (at, one) in came.iter_mut().enumerate() {
            if refused(one) {
                log::info!("trends: run {at} was refused beside the others, and is asked again");
                *one = at_work(at);
            }
        }
    }
    let cost = came.iter().map(|one| one.cost).sum();
    let whole = came.iter().all(|one| one.whole);
    let (mut found, mut topics) = (Vec::new(), Vec::new());
    let mut labelled = std::collections::HashSet::new();
    let mut wrong: Option<TrendError> = None;
    for (at, one) in came.into_iter().enumerate() {
        match one.found {
            Ok(brought) => {
                log::info!("trends: run {at} brought {} clips", brought.len());
                for clip in brought {
                    if clip.day < begins
                        || clip.views.is_none_or(|views| views < search.least)
                        || (search.marked && !clip.ai)
                        || from_elsewhere(&clip)
                    {
                        continue;
                    }
                    if clip.ai {
                        labelled.insert(code(&clip.link).to_owned());
                    }
                    if at < reach.runs.len() {
                        found.push(clip);
                    } else {
                        topics.push(clip);
                    }
                }
            }
            Err(error) => {
                log::warn!("trends: run {at} brought nothing: {error:?}");
                // That one of them found nothing says less than the others.
                if !matches!(wrong, Some(ref held) if !matches!(held, TrendError::Nothing(_))) {
                    wrong = Some(error);
                }
            }
        }
    }
    let stopped = wrong == Some(TrendError::Cancelled);
    let wordless = found.is_empty();
    log::info!(
        "trends: {} by word and {} of the topics are left",
        found.len(),
        topics.len()
    );
    found.append(&mut topics);
    let mut found = once(found);
    for clip in &mut found {
        // Only one of those asked knows, and another may have brought it.
        clip.ai |= labelled.contains(code(&clip.link));
    }
    Outcome {
        found: if stopped {
            Err(TrendError::Cancelled)
        } else if found.is_empty() {
            Err(match wrong {
                Some(error) if !matches!(error, TrendError::Nothing(_)) => error,
                _ => TrendError::NoneFit,
            })
        } else {
            Ok(found)
        },
        cost,
        whole,
        wordless,
    }
}

/// Brings what `link` leads to here, a file of `clip`; an empty path when it
/// does not come.
fn fetch(clip: &Clip, link: &str, extension: &str, folder: &Path, cancel: &AtomicBool) -> PathBuf {
    let Some(name) = plain_code(&clip.link) else {
        return PathBuf::new();
    };
    if cancel.load(Ordering::Relaxed) || !from_instagram(link) {
        return PathBuf::new();
    }
    crate::dreamina::download(link, folder, name, extension).unwrap_or_else(|error| {
        log::warn!("trends: {name}.{extension} did not come: {error}");
        PathBuf::new()
    })
}

/// Brings the cover at `address`, of the clip at `link`, into `folder`; an
/// empty path when it does not come. One that is there is not fetched again.
pub(crate) fn cover(link: &str, address: &str, folder: &Path, cancel: &AtomicBool) -> PathBuf {
    if let Some(name) = plain_code(link) {
        let there = folder.join(format!("{name}.jpg"));
        if there.is_file() {
            return there;
        }
    }
    let clip = Clip {
        link: link.to_owned(),
        ..Clip::default()
    };
    fetch(&clip, address, "jpg", folder, cancel)
}

/// Brings the clip itself here, into `folder`; no file is there when it did
/// not come. Its address holds for a day or two.
pub(crate) fn fetch_video(clip: &Clip, folder: &Path, cancel: &AtomicBool) -> PathBuf {
    fetch(clip, &clip.video, "mp4", folder, cancel)
}

/// What Instagram calls the clip at `link`, when that will do as the name of
/// a file.
pub(crate) fn plain_code(link: &str) -> Option<&str> {
    let name = code(link);
    let plain = |letter: char| letter.is_ascii_alphanumeric() || "-_".contains(letter);
    (!name.is_empty() && name.chars().all(plain)).then_some(name)
}

/// Whether `link` leads to where Instagram keeps its pictures.
fn from_instagram(link: &str) -> bool {
    link.strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .is_some_and(|host| host.ends_with(".cdninstagram.com") || host.ends_with(".fbcdn.net"))
}

/// Reads the channel `name` and keeps its strongest clips, as `wish` has it.
pub fn channel(key: &str, name: &str, wish: &Wish, cancel: &AtomicBool) -> Outcome<Channel> {
    let most = MOST_CLIPS as f64 * READER_EACH;
    let begins = (wish.days > 0).then(|| day(days_now() - wish.days));
    let mut input = json!({
        "profiles": [name],
        "maxReelsPerProfile": MOST_CLIPS,
        "includeComments": false,
    });
    if let Some(begins) = &begins {
        input["onlyPostsNewerThan"] = json!(begins);
    }
    let mut read = clips(run(key, READER, &input, most, cancel));
    let left = most - read.cost;
    if let Err(error @ (TrendError::Failed(_) | TrendError::Nothing(_))) = &read.found
        && left >= LEAST
        && !cancel.load(Ordering::Relaxed)
    {
        log::warn!("trends: @{name} is read elsewhere: {error:?}");
        let mut input = json!({ "profiles": [name], "maxReelsPerProfile": MOST_CLIPS });
        if let Some(begins) = &begins {
            input["postedAfter"] = json!(begins);
        }
        let other = clips(run(key, REELS, &input, left, cancel));
        read.cost += other.cost;
        if other.found.is_ok() {
            read.found = other.found;
            read.whole = other.whole;
        }
    }
    let (mut cost, mut whole) = (read.cost, read.whole);
    let found = read.found.map(|mut all| {
        whole &= all.len() < MOST_CLIPS;
        let (looked, usual) = (all.len(), average(&all));
        let followers = all.iter().find_map(|clip| clip.followers);
        // The newest first, to know how far back the strongest go.
        all.sort_by(|one, other| other.day.cmp(&one.day));
        let mut places: Vec<usize> = (0..all.len()).collect();
        places.sort_by_key(|place| std::cmp::Reverse(all[*place].views));
        if wish.most > 0 {
            places.truncate(wish.most);
        }
        let back = places.iter().max().map_or(0, |place| place + 1);
        let mut chosen: Vec<Clip> = places.iter().map(|place| all[*place].clone()).collect();
        if wish.sent && !cancel.load(Ordering::Relaxed) {
            // Three more: those pinned come before the newest.
            let asked = (back + 3).min(looked).min(MOST_SENT);
            let input = json!({
                "username": name,
                "maxResults": asked,
                "compactOutput": true,
            });
            let sent = run(key, SHARES, &input, price(asked, SHARES_EACH), cancel);
            cost += sent.cost;
            // What was read already is worth keeping without them.
            match sent.found {
                Ok(rows) => {
                    let count = share(&mut chosen, &rows);
                    log::info!("trends: shares of {count} of {} clips", chosen.len());
                }
                Err(error) => log::warn!("trends: no shares: {error:?}"),
            }
        }
        Channel {
            name: name.to_owned(),
            read: today(),
            followers,
            clips: chosen,
            looked,
            average: usual,
        }
    });
    Outcome {
        found,
        cost,
        whole,
        wordless: false,
    }
}

/// What came of reading several channels.
#[derive(Clone, Debug, Default)]
pub struct Gathered {
    /// Those that were read.
    pub channels: Vec<Channel>,
    /// Those that were not, and why.
    pub failed: Vec<(String, TrendError)>,
    /// Those of which older clips were left out.
    pub cut: Vec<String>,
    /// In dollars.
    pub cost: f64,
}

/// Reads the channels of `wish` one after the other; `now` is told which.
pub fn gather(key: &str, wish: &Wish, cancel: &AtomicBool, now: &dyn Fn(&str)) -> Gathered {
    let mut out = Gathered::default();
    for name in &wish.names {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        now(name);
        let read = channel(key, name, wish, cancel);
        out.cost += read.cost;
        match read.found {
            Ok(channel) => {
                out.channels.push(channel);
                if !read.whole {
                    out.cut.push(name.clone());
                }
            }
            Err(error) => {
                // The next would only fail as this one did.
                let over = matches!(error, TrendError::BadKey | TrendError::NoMoney);
                out.failed.push((name.clone(), error));
                if over {
                    break;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// Where Apify is for a test.
        pub(super) static PLACE: std::cell::RefCell<Option<String>> =
            const { std::cell::RefCell::new(None) };
    }

    /// An Apify that gives these answers one after the other, and what it
    /// was asked.
    fn apify(answers: Vec<(u16, Value)>) -> std::thread::JoinHandle<Vec<String>> {
        use std::io::{Read, Write};
        let door = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let place = format!("http://{}", door.local_addr().expect("an address"));
        PLACE.set(Some(place));
        std::thread::spawn(move || {
            let mut asked = Vec::new();
            for (code, answer) in answers {
                let (mut line, _) = door.accept().expect("a caller");
                let mut said = Vec::new();
                let mut part = [0; 4096];
                // The head, and as much after it as it says.
                loop {
                    let read = line.read(&mut part).expect("a request");
                    said.extend_from_slice(&part[..read]);
                    let text = String::from_utf8_lossy(&said).to_lowercase();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else {
                        continue;
                    };
                    let length = head
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: "))
                        .map_or(0, |length| length.trim().parse().expect("a length"));
                    if read == 0 || body.len() >= length {
                        break;
                    }
                }
                asked.push(String::from_utf8_lossy(&said).into_owned());
                let body = answer.to_string();
                write!(
                    line,
                    "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .expect("an answer");
            }
            asked
        })
    }

    fn state(standing: &str, reels: u64) -> Value {
        json!({ "data": {
            "id": "run1", "status": standing, "defaultDatasetId": "list1",
            "chargedEventCounts": { "actor-start": 1, "reel": reels },
            "pricingInfo": { "pricingPerEvent": { "actorChargeEvents": {
                "reel": { "eventPriceUsd": 0.0026 }
            } } }
        } })
    }

    #[test]
    fn a_channel_is_read_for_no_more_than_was_allowed() {
        let row = |link: &str, day: &str| {
            json!({ "reelUrl": format!("https://www.instagram.com/reel/{link}/"),
                    "postedAt": format!("{day}T10:00:00Z"), "profileFollowers": 70,
                    "plays": if link == "b" { 9 } else { 5 } })
        };
        let there = apify(vec![
            (201, state("RUNNING", 0)),
            (200, state("SUCCEEDED", 3)),
            (
                200,
                json!([
                    row("a", "2026-01-01"),
                    row("b", "2026-02-01"),
                    row("c", "2025-01-01")
                ]),
            ),
            // The shares come from another, by the clip's code.
            (201, state("SUCCEEDED", 1)),
            (
                200,
                json!([{ "media": { "code": "a", "share_count": 4 } }, { "code": "x" }]),
            ),
        ]);
        let wish = Wish {
            most: 2,
            sent: true,
            ..Wish::default()
        };
        let out = channel("secret", "wer", &wish, &AtomicBool::new(false));
        let asked = there.join().expect("asked");
        let read = out.found.expect("a channel");
        // Two of the three, the one seen most first.
        assert_eq!((read.clips.len(), read.looked), (2, 3));
        assert_eq!((read.followers, read.average), (Some(70), 6));
        assert_eq!(read.clips[0].day, "2026-02-01");
        assert_eq!(read.stronger(&read.clips[0]), Some(1.5));
        assert_eq!(
            (read.clips[0].shares, read.clips[1].shares),
            (None, Some(4))
        );
        assert!(out.whole);
        assert!((out.cost - 0.0204).abs() < 1e-9, "{}", out.cost);
        assert!(asked[0].starts_with("POST /actors/deepmine~instagram-reels-scraper/runs?"));
        assert!(asked[0].contains("maxTotalChargeUsd=0.0800"));
        assert!(asked[0].contains("Authorization: Bearer secret"));
        assert!(asked[0].contains("\"maxReelsPerProfile\":1000"));
        assert!(!asked[0].contains("onlyPostsNewerThan"));
        assert!(asked[3].contains("maxTotalChargeUsd=0.0135"));
        // The key goes in the head, never in an address.
        assert!(
            asked
                .iter()
                .all(|asked| !asked.lines().next().unwrap_or("").contains("secret"))
        );
    }

    #[test]
    fn what_was_not_begun_costs_nothing() {
        let no = |kind: &str| json!({ "error": { "type": kind, "message": "no" } });
        for (code, kind, error) in [
            (401, "user-or-token-not-found", TrendError::BadKey),
            (
                402,
                "not-enough-usage-to-run-paid-actor",
                TrendError::NoMoney,
            ),
            (403, "x", TrendError::Failed("403 no".into())),
        ] {
            let there = apify(vec![(code, no(kind))]);
            let out = channel("k", "wer", &Wish::default(), &AtomicBool::new(false));
            there.join().expect("asked");
            assert_eq!((out.found.err(), out.cost), (Some(error), 0.0));
        }
    }

    #[test]
    fn one_that_is_stopped_is_stopped_there_and_counted() {
        let there = apify(vec![
            (201, state("RUNNING", 0)),
            (200, state("ABORTING", 0)),
            (200, state("ABORTED", 10)),
        ]);
        let out = channel("k", "wer", &Wish::default(), &AtomicBool::new(true));
        let asked = there.join().expect("asked");
        assert!(asked[1].starts_with("POST /actor-runs/run1/abort"));
        assert_eq!(out.found.err(), Some(TrendError::Cancelled));
        assert!((out.cost - 0.031).abs() < 1e-9);
    }

    fn seen(link: &str, day: &str, views: u64) -> Clip {
        Clip {
            owner: link.into(),
            link: format!("https://www.instagram.com/p/{link}/"),
            day: day.into(),
            views: Some(views),
            ..Clip::default()
        }
    }

    #[test]
    fn days_are_told_by_the_calendar() {
        assert_eq!(day(0), "1970-01-01");
        assert_eq!(day(19_782), "2024-02-29");
        assert_eq!(day(20_817), "2026-12-30");
        assert_eq!(day(20_819), "2027-01-01");
    }

    #[test]
    fn a_channel_is_known_by_its_name_or_its_address() {
        for typed in [
            "@El.Tarvelo",
            " el.tarvelo ",
            "https://www.instagram.com/el.tarvelo/reels/?hl=de",
        ] {
            assert_eq!(channel_name(typed).as_deref(), Some("el.tarvelo"));
        }
        for typed in [
            "",
            "zwei worte",
            "a/b",
            "https://www.instagram.com/reel/abc/",
        ] {
            assert_eq!(channel_name(typed), None, "{typed}");
        }
    }

    #[test]
    fn the_most_seen_come_first_and_nothing_twice() {
        let clips = vec![
            seen("old", "2026-10-01", 900),
            seen("a", "2026-12-28", 10),
            seen("b", "2026-12-29", 50),
            seen("a", "2026-12-28", 10),
        ];
        let links: Vec<String> = once(clips).into_iter().map(|clip| clip.link).collect();
        assert_eq!(links.len(), 3);
        assert!(links[0].contains("/old/") && links[1].contains("/b/") && links[2].contains("/a/"));
    }

    #[test]
    fn a_month_costs_no_more_than_it_may() {
        let mut trends = Trends {
            limit: 1.0,
            ..Trends::default()
        };
        assert!(trends.reserve(0.75));
        assert!(!trends.reserve(0.5));
        trends.settle(0.75, 0.25);
        assert!((trends.spent() - 0.25).abs() < 1e-9);
        assert!(trends.reserve(0.75));
        assert!(!trends.reserve(0.01));
        trends.month = "2020-01".into();
        assert_eq!(trends.spent(), 0.0);
        assert!(trends.reserve(0.5) && (trends.spent() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn what_channels_cost_is_known_beforehand() {
        let mut wish = Wish {
            names: vec!["a".into(); 5],
            ..Wish::default()
        };
        assert!((wish.cost() - 0.4).abs() < 1e-9);
        wish.sent = true;
        assert!((wish.each() - 0.336).abs() < 1e-9);
        let most = Trends::default().find_cost();
        assert!(most < 0.2, "{most}");
        let marked = Trends {
            marked: true,
            ..Trends::default()
        };
        assert!(marked.find_cost() < 0.15);
        // A shorter list costs less than half as much.
        let few = Trends {
            wanted: 5,
            ..Trends::default()
        };
        assert!(few.find_cost() < 0.12, "{}", few.find_cost());
    }

    #[test]
    fn several_channels_are_typed_at_once() {
        let names = channel_names("@eins, zwei\nhttps://www.instagram.com/drei/");
        assert_eq!(
            names,
            Some(vec!["eins".into(), "zwei".into(), "drei".into()])
        );
        assert_eq!(channel_names("eins und/oder"), None);
        assert_eq!(channel_names("  "), None);
    }

    #[test]
    fn days_are_counted_back() {
        assert_eq!(days_since(&today()), Some(0));
        assert_eq!(days_since(&days_ago(7)), Some(7));
        assert_eq!(days_since(""), None);
    }

    #[test]
    fn a_channel_that_fails_is_read_elsewhere_and_the_next_one_too() {
        let row = |link: &str| json!([{ "reelUrl": format!("https://www.instagram.com/reel/{link}/"), "plays": 5 }]);
        let there = apify(vec![
            (201, state("FAILED", 0)),
            (200, json!([])),
            (201, state("SUCCEEDED", 1)),
            (200, row("a")),
            (201, state("SUCCEEDED", 1)),
            (200, row("b")),
        ]);
        let wish = Wish {
            names: vec!["eins".into(), "zwei".into()],
            days: 90,
            ..Wish::default()
        };
        let out = gather("k", &wish, &AtomicBool::new(false), &|_| ());
        let asked = there.join().expect("asked");
        let names: Vec<&str> = out.channels.iter().map(|held| held.name.as_str()).collect();
        assert_eq!(names, ["eins", "zwei"]);
        assert!(out.failed.is_empty());
        let begins = day(days_now() - 90);
        assert!(asked[0].contains(&format!("\"onlyPostsNewerThan\":\"{begins}\"")));
        assert!(asked[2].contains("s_actors~instagram-reels-scraper"));
        assert!(asked[2].contains(&format!("\"postedAfter\":\"{begins}\"")));
        assert!(asked[4].contains("deepmine~instagram-reels-scraper"));
    }

    #[test]
    fn one_that_ran_out_of_money_is_not_whole() {
        let row = json!([{ "reelUrl": "https://www.instagram.com/reel/a/" }]);
        let there = apify(vec![(201, state("SUCCEEDED", 40)), (200, row)]);
        let out = channel("k", "wer", &Wish::default(), &AtomicBool::new(false));
        there.join().expect("asked");
        assert!(out.found.is_ok() && !out.whole);
    }

    #[test]
    fn a_clip_is_liked_or_hidden_and_others_like_it_are_not() {
        let (one, other) = (seen("a", "2026-12-28", 5), seen("b", "2026-12-28", 9));
        let mut kept = Trends {
            top: vec![one.clone(), other.clone()],
            ..Trends::default()
        };
        kept.mark(&one, true);
        assert_eq!((kept.taste(&one), kept.taste(&other)), (Some(true), None));
        kept.mark(&one, false);
        assert_eq!(kept.taste(&one), Some(false));
        assert!(kept.liked.is_empty() && kept.hidden.len() == 1);
        kept.mark(&one, false);
        assert_eq!(kept.taste(&one), None);
        assert_eq!(kept.top.len(), 2);
    }

    #[test]
    fn the_theme_is_read_from_what_is_written_to_it() {
        let of = |caption: &str| {
            Theme::of(&Clip {
                caption: caption.into(),
                ..Clip::default()
            })
        };
        assert_eq!(
            of("part 1 #aifilm #aianimation #3danimation"),
            Theme::Animation
        );
        assert_eq!(of("My first AI commercial, in 3D"), Theme::Ad);
        assert_eq!(of("POV: dad walks in #funny"), Theme::Skit);
        assert_eq!(of("Ein Kurzfilm über uns"), Theme::Skit);
        assert_eq!(of("Animals, and my Bewerbung is addressed"), Theme::Other);
        assert_eq!(of(""), Theme::Other);
    }

    /// A row as the one that looks words up gives it.
    fn row(code: &str, day: &str, plays: u64, label: Value) -> Value {
        json!({ "type": "reel", "url": format!("https://www.instagram.com/reel/{code}/"),
                "owner": { "username": code }, "postedAt": format!("{day}T15:52:19.000Z"),
                "playCount": plays, "durationSeconds": 5.4, "aiLabel": label,
                "coverUrl": "https://x.cdninstagram.com/a.jpg" })
    }

    fn brought(rows: Vec<Value>) -> Outcome<Vec<Value>> {
        Outcome {
            found: Ok(rows),
            cost: 0.01,
            whole: true,
            wordless: false,
        }
    }

    #[test]
    fn the_worlds_most_watched_come_most_watched_first() {
        let day = today();
        let asked = std::sync::Mutex::new(Vec::new());
        let search = Trends::default().search();
        let out = look_up(&search, &|actor, input, most| {
            asked
                .lock()
                .expect("asked")
                .push((actor.to_owned(), input.clone(), most));
            if actor == TRENDING {
                return brought(vec![
                    json!({ "reelUrl": "https://www.instagram.com/reel/d/", "ownerUsername": "du",
                            "postedAt": day, "plays": 900_000 }),
                ]);
            }
            brought(match input["keywords"][0].as_str() {
                Some("ai video") => vec![
                    row("a", &day, 400_000, json!("AI info")),
                    row("klein", &day, 70_000, Value::Null),
                    row("alt", &days_ago(9), 5_000_000, Value::Null),
                    json!({ "type": "keyword", "url": "https://www.instagram.com/x/" }),
                ],
                Some("ai animation") => vec![row("b", &day, 2_000_000, Value::Null)],
                _ => vec![row("a", &day, 400_000, json!("AI info"))],
            })
        });
        let found = out.found.expect("clips");
        let owners: Vec<&str> = found.iter().map(|clip| clip.owner.as_str()).collect();
        assert_eq!(owners, ["b", "du", "a"]);
        assert!(found[2].ai && !found[0].ai);
        assert!((out.cost - 0.06).abs() < 1e-9);
        assert!(!out.wordless);
        let asked = asked.into_inner().expect("asked");
        assert_eq!(asked.len(), 6);
        for (actor, input, most) in &asked {
            assert_eq!(input["minPlays"], 300_000);
            assert!(*most < 0.08);
            if actor == SEARCH {
                assert_eq!(input["postedSince"], days_ago(7));
                assert_eq!(input["includeCreatorReels"], true);
            } else if actor == WORDS {
                assert_eq!(input["maxAgeDays"], 7);
                assert_eq!(input["searchCreatorReels"], true);
            }
        }
    }

    #[test]
    fn only_what_is_marked_when_that_is_wanted() {
        let day = today();
        let mut search = Trends::default().search();
        search.marked = true;
        let out = look_up(&search, &|actor, _, _| {
            assert_ne!(actor, TRENDING);
            brought(vec![
                row("a", &day, 400_000, json!({ "text": "AI info" })),
                row("b", &day, 900_000, Value::Null),
                row("c", &day, 800_000, json!(false)),
            ])
        });
        let found = out.found.expect("clips");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].owner, "a");
        let none = look_up(&search, &|_, _, _| {
            brought(vec![row("b", &day, 900_000, Value::Null)])
        });
        assert_eq!(none.found, Err(TrendError::NoneFit));
    }

    #[test]
    fn a_wrong_key_is_told_and_one_that_fails_stops_nobody() {
        let search = Trends::default().search();
        let out = look_up(&search, &|_, _, _| Outcome::none(TrendError::BadKey, 0.0));
        assert_eq!(out.found, Err(TrendError::BadKey));
        let day = today();
        let out = look_up(&search, &|actor, _, _| {
            if actor == TRENDING {
                brought(vec![row("a", &day, 400_000, Value::Null)])
            } else {
                Outcome::none(TrendError::Failed("away".into()), 0.0)
            }
        });
        assert!(out.wordless);
        assert_eq!(out.found.map(|found| found.len()), Ok(1));
    }

    #[test]
    fn only_what_is_english_or_german_stays() {
        let says = |caption: &str| {
            from_elsewhere(&Clip {
                caption: caption.into(),
                ..Clip::default()
            })
        };
        for kept in [
            "",
            "part 1 ! He rolled out the red carpet for her. #aifilm #plottwist",
            "GODZILLA VS TITAN SERPENT — Did the right Titan win? 🐍 #Kaiju",
            "Wenn du ihm nicht glaubst und er die Wahrheit sagt #kurzfilm",
            "Road trip through Indiana with my dad #indiana #indianapolis",
            "She said que sera and left 😭",
            "我 love this",
        ] {
            assert!(!says(kept), "{kept}");
        }
        for gone in [
            "day 8 of animating indian indie & hindi songs the way they are",
            "When mom calls you 😂 #funny #indiancomedy",
            "Ya no sabías cómo bajar a comer o como verla a los ojos, pero que risa",
            "오늘 저녁은 고등어 From a screaming reel to crispy grilled mackerel",
            "Когда мама зовёт ужинать #ai",
            "Bhai kya scene hai yeh 😂",
        ] {
            assert!(says(gone), "{gone}");
        }
    }

    #[test]
    fn all_that_is_found_comes_and_each_clip_once() {
        let day = today();
        let search = Trends::default().search();
        let many = |name: &str, views: u64| {
            (0..60)
                .map(|at| row(&format!("{name}{at}"), &day, views, Value::Null))
                .collect()
        };
        let out = look_up(&search, &|actor, input, _| {
            brought(match input["keywords"][0].as_str() {
                _ if actor == TRENDING => many("sport", 9_000_000),
                Some("ai animation" | "funny") => many("trick", 350_000),
                _ => Vec::new(),
            })
        });
        let found = out.found.expect("clips");
        let of = |name: &str| found.iter().filter(|c| c.owner.starts_with(name)).count();
        assert_eq!((of("trick"), of("sport"), found.len()), (60, 60, 120));
        assert!(found[0].owner.starts_with("sport"));
        assert!(at_most(TOPS[3], false) > at_most(TOPS[0], false));
    }

    #[test]
    fn the_mark_is_kept_whoever_brought_the_clip() {
        let day = today();
        let search = Trends::default().search();
        let out = look_up(&search, &|actor, _, _| {
            let label = if actor == SEARCH {
                json!("AI info")
            } else {
                Value::Null
            };
            brought(vec![row("a", &day, 400_000, label)])
        });
        let found = out.found.expect("clips");
        assert!(found.len() == 1 && found[0].ai);
    }

    #[test]
    fn whoever_asks_for_two_days_gets_nothing_older() {
        let mut search = Trends::default().search();
        search.days = 2;
        let out = look_up(&search, &|actor, input, _| {
            if actor == TRENDING {
                assert_eq!(input["postedWithin"], "3 days");
            }
            brought(vec![
                row("zwei", &days_ago(2), 400_000, Value::Null),
                row("drei", &days_ago(3), 400_000, Value::Null),
            ])
        });
        let found = out.found.expect("clips");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].owner, "zwei");
    }

    #[test]
    fn what_a_run_was_charged_for_is_added_up() {
        let told = json!({
            "chargedEventCounts": { "reel": 100, "actor-start": 1 },
            "pricingInfo": { "pricingPerEvent": { "actorChargeEvents": {
                "reel": { "eventTieredPricingUsd": { "FREE": { "tieredEventPriceUsd": 0.0026 } } }
            } } }
        });
        assert!((charged(&told).expect("told") - 0.265).abs() < 1e-9);
        assert_eq!(charged(&json!({})), None);
    }

    #[test]
    fn a_hidden_number_is_not_a_number() {
        let row = json!({
            "reelUrl": "https://www.instagram.com/reel/x/", "ownerUsername": "Wer",
            "postedAt": "2026-12-29T10:00:00.000Z", "likes": null, "plays": 809_683,
            "comments": -1, "durationSeconds": 61.1
        });
        let clip = clip(&row).expect("a clip");
        assert_eq!(
            (clip.likes, clip.views, clip.comments),
            (None, Some(809_683), None)
        );
        assert_eq!(
            (clip.owner.as_str(), clip.day.as_str()),
            ("wer", "2026-12-29")
        );
        assert_eq!(super::clip(&json!({ "error": "no_items" })), None);
    }

    #[test]
    fn no_more_actors_work_at_once_than_an_account_may_have() {
        use std::sync::atomic::AtomicUsize;
        let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let done = a_few_at_a_time(9, &|at| {
            most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(15));
            now.fetch_sub(1, Ordering::SeqCst);
            at * 2
        });
        let wanted: Vec<Option<usize>> = (0..9).map(|at| Some(at * 2)).collect();
        assert_eq!(done, wanted);
        assert!(most.load(Ordering::SeqCst) <= AT_ONCE);
    }

    #[test]
    fn one_refused_beside_the_others_is_asked_again_alone() {
        use std::sync::atomic::AtomicUsize;
        let (asked, trending) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let search = Search {
            wanted: 20,
            days: 7,
            least: 10_000,
            marked: false,
        };
        let _ = look_up(&search, &|actor, _, _| {
            asked.fetch_add(1, Ordering::SeqCst);
            if actor == TRENDING && trending.fetch_add(1, Ordering::SeqCst) == 0 {
                return Outcome::none(TrendError::NoMoney, 0.0);
            }
            Outcome {
                found: Ok(Vec::new()),
                cost: 0.0,
                whole: true,
                wordless: false,
            }
        });
        assert_eq!(trending.load(Ordering::SeqCst), 2);
        assert_eq!(asked.load(Ordering::SeqCst), 7);
        // With nothing left at all nobody is asked twice.
        asked.store(0, Ordering::SeqCst);
        let out = look_up(&search, &|_, _, _| {
            asked.fetch_add(1, Ordering::SeqCst);
            Outcome::none(TrendError::NoMoney, 0.0)
        });
        assert_eq!(asked.load(Ordering::SeqCst), 6);
        assert!(matches!(out.found, Err(TrendError::NoMoney)));
    }

    #[test]
    fn covers_come_from_instagram_alone() {
        assert!(from_instagram(
            "https://scontent-lax3-1.cdninstagram.com/v/a.jpg?x"
        ));
        assert!(!from_instagram("https://example.com/?a.cdninstagram.com"));
        assert!(!from_instagram("http://a.cdninstagram.com/a.jpg"));
        assert!(!from_instagram(
            "https://a.cdninstagram.com@example.com/a.jpg"
        ));
    }
}
