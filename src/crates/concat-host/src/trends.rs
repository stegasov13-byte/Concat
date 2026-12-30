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
/// Finds some of them by another way, for when that brings too few.
const SAMPLE: &str = "khadinakbar~instagram-trending-reels-scraper";
/// Reads all of a channel's clips, and how many follow it.
const REELS: &str = "s_actors~instagram-reels-scraper";
/// Reads how often a channel's clips were sent on, which the other does not
/// know.
const SHARES: &str = "data-slayer~instagram-profile-reels";

/// What Apify takes in dollars without a subscription, which is the most:
/// for a clip from each of them.
const TRENDING_EACH: f64 = 0.00064;
const SAMPLE_EACH: f64 = 0.005;
const REELS_EACH: f64 = 0.00058;
const SHARES_EACH: f64 = 0.0025;
/// For starting, and for looking a channel up.
const START: f64 = 0.006;
/// Apify starts nothing for less.
const LEAST: f64 = 0.01;

/// How many clips are asked for to choose the week's from.
const FROM_TRENDING: usize = 100;
const FROM_SAMPLE: usize = 40;
/// Fewer views than this is no trend.
const SEEN: u64 = 300_000;
/// The most clips of a channel that can be read.
const MOST_CLIPS: usize = 10_000;
/// How many the list of the week has.
pub const TOP: usize = 20;

/// Why nothing was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrendError {
    /// Apify does not know the key.
    BadKey,
    /// The account at Apify has nothing left.
    NoMoney,
    /// There was nothing: what Apify says to it.
    Nothing(String),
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
    /// Its clips, those seen most first.
    pub clips: Vec<Clip>,
}

/// What is kept of all this.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trends {
    /// The channels read.
    pub channels: Vec<Channel>,
    /// The clips of the week.
    pub top: Vec<Clip>,
    /// What they have in common.
    pub study: Study,
    /// The day they were found.
    pub found: String,
    /// The most a month may cost, in dollars.
    pub limit: f64,
    /// Read the shares of a channel too, which costs more.
    pub shares: bool,
    /// The month `spent` is of, "2026-12".
    month: String,
    spent: f64,
}

impl Default for Trends {
    fn default() -> Self {
        Trends {
            channels: Vec::new(),
            top: Vec::new(),
            study: Study::default(),
            found: String::new(),
            // What Apify gives away every month.
            limit: 5.0,
            shares: true,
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
                serde_json::from_str(&text).map_err(|error| format!("trends.json: {error}"))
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

    /// The most that looking for the week's clips costs.
    pub fn find_cost() -> f64 {
        price(FROM_TRENDING, TRENDING_EACH) + price(FROM_SAMPLE, SAMPLE_EACH)
    }

    /// The most that reading a channel may cost: what is left, for nobody
    /// knows beforehand how many clips there are.
    pub fn channel_cost(&self) -> f64 {
        let mut most = price(MOST_CLIPS, REELS_EACH);
        if self.shares {
            most += price(MOST_CLIPS, SHARES_EACH);
        }
        most.min(self.left())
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
fn day(days: i64) -> String {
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

/// The first day of the week that ends today.
pub fn week_begins() -> String {
    day(days_now() - 7)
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
                    .unwrap_or(SAMPLE_EACH);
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
}

impl<T> Outcome<T> {
    fn none(error: TrendError, cost: f64) -> Outcome<T> {
        Outcome {
            found: Err(error),
            cost,
            whole: false,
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
    let link = row["reelUrl"].as_str()?;
    if !link.starts_with("https://www.instagram.com/") {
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
        owner: text(&["ownerUsername", "creatorUsername"]).to_lowercase(),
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
        followers: count(&["profileFollowers"]),
        cover: text(&["coverUrl", "thumbnailUrl", "displayUrl"]),
        video: text(&["videoUrl"]),
        ..Clip::default()
    })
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

/// The clips of a week that begins on `begins`, those seen most first, and
/// after them older ones while there is room.
fn best(clips: Vec<Clip>, begins: &str) -> Vec<Clip> {
    let mut seen = std::collections::HashSet::new();
    let mut clips: Vec<Clip> = clips
        .into_iter()
        .filter(|clip| seen.insert(code(&clip.link).to_owned()))
        .collect();
    clips.sort_by_key(|clip| {
        (
            clip.day.as_str() < begins,
            std::cmp::Reverse(clip.views.unwrap_or(0)),
        )
    });
    clips.truncate(TOP);
    clips
}

/// Looks for the clips the world watched most this week, and puts their
/// covers into `folder`. The clips themselves stay where they are.
pub fn find(key: &str, folder: &Path, cancel: &AtomicBool) -> Outcome<Vec<Clip>> {
    let mut out = clips(run(
        key,
        TRENDING,
        &json!({
            "postedWithin": "7 days",
            "sortBy": "plays",
            "minPlays": SEEN,
            "maxReels": FROM_TRENDING,
            // One thing everybody films would fill the list.
            "maxReelsPerTopic": 5,
        }),
        price(FROM_TRENDING, TRENDING_EACH),
        cancel,
    ));
    let more = match &out.found {
        Ok(found) => found.len() < TOP,
        // The other would only fail as this one did.
        Err(TrendError::BadKey | TrendError::NoMoney | TrendError::Cancelled) => false,
        Err(error) => {
            log::warn!("trends: the topics brought nothing: {error:?}");
            true
        }
    };
    if more && !cancel.load(Ordering::Relaxed) {
        let sample = clips(run(
            key,
            SAMPLE,
            &json!({
                "maxResults": FROM_SAMPLE,
                "minPlayCount": SEEN,
                "includeMediaUrls": true,
            }),
            price(FROM_SAMPLE, SAMPLE_EACH),
            cancel,
        ));
        out.cost += sample.cost;
        match (&mut out.found, sample.found) {
            (Ok(found), Ok(others)) => found.extend(others),
            (Err(_), Ok(others)) => out.found = Ok(others),
            (_, Err(error)) => log::warn!("trends: the sample brought nothing: {error:?}"),
        }
    }
    out.found = out.found.map(|found| {
        let mut top = best(found, &week_begins());
        // Four at a time, or twenty covers take their while.
        for some in top.chunks_mut(4) {
            std::thread::scope(|scope| {
                for clip in some {
                    scope.spawn(|| clip.picture = fetch(clip, &clip.cover, "jpg", folder, cancel));
                }
            });
        }
        top
    });
    out
}

/// Brings what `link` leads to here, a file of `clip`; an empty path when it
/// does not come.
fn fetch(clip: &Clip, link: &str, extension: &str, folder: &Path, cancel: &AtomicBool) -> PathBuf {
    let name = code(&clip.link);
    let plain = name
        .chars()
        .all(|letter| letter.is_ascii_alphanumeric() || "-_".contains(letter));
    if !plain || cancel.load(Ordering::Relaxed) || !from_instagram(link) {
        return PathBuf::new();
    }
    crate::dreamina::download(link, folder, name, extension).unwrap_or_else(|error| {
        log::warn!("trends: {name}.{extension} did not come: {error}");
        PathBuf::new()
    })
}

/// Pictures out of `video` at `seconds`, in `folder`, named by the second.
fn stills(video: &Path, seconds: &[f64], folder: &Path) -> Vec<PathBuf> {
    let name = video.file_stem().unwrap_or_default().to_string_lossy();
    seconds
        .iter()
        .filter_map(|second| {
            let copy = folder.join(format!("{name} at {second:.1} s.png"));
            match crate::eyes::still(video, *second, &copy) {
                Ok(()) => Some(copy),
                Err(error) => {
                    log::warn!("trends: {name}: no picture: {error:?}");
                    None
                }
            }
        })
        .collect()
}

/// The pictures Claude is shown of `clip` when the person makes a film after
/// it. Only then is the clip itself brought here, into `folder`, where it
/// takes the place of the last one. Without it there is its cover alone, and
/// the answer is false.
pub fn shown(clip: &Clip, folder: &Path, cancel: &AtomicBool) -> (Vec<PathBuf>, bool) {
    const PICTURES: u32 = 12;
    if let Ok(before) = std::fs::read_dir(folder) {
        for old in before.flatten() {
            let _ = std::fs::remove_file(old.path());
        }
    }
    let video = fetch(clip, &clip.video, "mp4", folder, cancel);
    if video.is_file() {
        let length = crate::eyes::clip_seconds(&video);
        let seconds: Vec<f64> = (0..PICTURES)
            .map(|at| length * (f64::from(at) + 0.3) / f64::from(PICTURES))
            .collect();
        let found = stills(&video, &seconds, folder);
        if !found.is_empty() {
            return (found, true);
        }
    }
    let cover = Some(clip.picture.clone()).filter(|cover| cover.is_file());
    (cover.into_iter().collect(), false)
}

/// Whether `link` leads to where Instagram keeps its pictures.
fn from_instagram(link: &str) -> bool {
    link.strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .is_some_and(|host| host.ends_with(".cdninstagram.com") || host.ends_with(".fbcdn.net"))
}

/// Reads all clips of the channel `name`, with `shares` also how often they
/// were sent on, for no more than `most` dollars.
pub fn channel(
    key: &str,
    name: &str,
    shares: bool,
    most: f64,
    cancel: &AtomicBool,
) -> Outcome<Channel> {
    let input = json!({ "profiles": [name], "maxReelsPerProfile": MOST_CLIPS });
    let first = price(MOST_CLIPS, REELS_EACH).min(most);
    let read = clips(run(key, REELS, &input, first, cancel));
    let (mut cost, mut whole) = (read.cost, read.whole);
    let found = read.found.map(|mut clips| {
        let left = price(clips.len(), SHARES_EACH).min(most - cost);
        if shares && left >= LEAST && !cancel.load(Ordering::Relaxed) {
            let input = json!({
                "username": name,
                "maxResults": clips.len(),
                "compactOutput": true,
            });
            let sent = run(key, SHARES, &input, left, cancel);
            cost += sent.cost;
            // What was read already is worth keeping without them.
            match sent.found {
                Ok(rows) => {
                    let count = share(&mut clips, &rows);
                    log::info!("trends: shares of {count} of {} clips", clips.len());
                }
                Err(error) => log::warn!("trends: no shares: {error:?}"),
            }
        } else if shares {
            whole = false;
        }
        clips.sort_by_key(|clip| std::cmp::Reverse(clip.views));
        Channel {
            name: name.to_owned(),
            read: today(),
            followers: clips.iter().find_map(|clip| clip.followers),
            clips,
        }
    });
    Outcome { found, cost, whole }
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
            (200, state("SUCCEEDED", 2)),
            (200, json!([row("a", "2026-01-01"), row("b", "2026-02-01")])),
            // The shares come from another, by the clip's code.
            (201, state("SUCCEEDED", 1)),
            (
                200,
                json!([{ "media": { "code": "a", "share_count": 4 } }, { "code": "x" }]),
            ),
        ]);
        let out = channel("secret", "wer", true, 0.5, &AtomicBool::new(false));
        let asked = there.join().expect("asked");
        let read = out.found.expect("a channel");
        assert_eq!((read.clips.len(), read.followers), (2, Some(70)));
        // The one seen most is first.
        assert_eq!(read.clips[0].day, "2026-02-01");
        assert_eq!(
            (read.clips[0].shares, read.clips[1].shares),
            (None, Some(4))
        );
        assert!(out.whole);
        assert!((out.cost - 0.0178).abs() < 1e-9, "{}", out.cost);
        assert!(asked[0].starts_with("POST /actors/s_actors~instagram-reels-scraper/runs?"));
        assert!(asked[0].contains("maxTotalChargeUsd=0.5000"));
        assert!(asked[0].contains("Authorization: Bearer secret"));
        assert!(asked[0].contains("\"maxReelsPerProfile\":10000"));
        assert!(asked[3].contains("maxTotalChargeUsd=0.0110"));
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
            let out = channel("k", "wer", false, 0.5, &AtomicBool::new(false));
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
        let out = channel("k", "wer", false, 0.5, &AtomicBool::new(true));
        let asked = there.join().expect("asked");
        assert!(asked[1].starts_with("POST /actor-runs/run1/abort"));
        assert_eq!(out.found.err(), Some(TrendError::Cancelled));
        assert!((out.cost - 0.031).abs() < 1e-9);
    }

    fn seen(link: &str, day: &str, views: u64) -> Clip {
        Clip {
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
    fn the_week_comes_first_and_nothing_twice() {
        let clips = vec![
            seen("old", "2026-10-01", 900),
            seen("a", "2026-12-28", 10),
            seen("b", "2026-12-29", 50),
            seen("a", "2026-12-28", 10),
        ];
        let links: Vec<String> = best(clips, "2026-12-23")
            .into_iter()
            .map(|clip| clip.link)
            .collect();
        assert_eq!(links.len(), 3);
        assert!(links[0].contains("/b/") && links[1].contains("/a/") && links[2].contains("/old/"));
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
    fn a_channel_is_never_dearer_than_what_is_left() {
        let mut trends = Trends {
            limit: 0.5,
            ..Trends::default()
        };
        assert!((trends.channel_cost() - 0.5).abs() < 1e-9);
        trends.limit = 100.0;
        assert!((trends.channel_cost() - 30.812).abs() < 1e-9);
        trends.shares = false;
        assert!((trends.channel_cost() - 5.806).abs() < 1e-9);
        assert!((Trends::find_cost() - 0.276).abs() < 1e-9);
    }

    #[test]
    fn one_that_ran_out_of_money_is_not_whole() {
        let row = json!([{ "reelUrl": "https://www.instagram.com/reel/a/" }]);
        let there = apify(vec![(201, state("SUCCEEDED", 5)), (200, row)]);
        let out = channel("k", "wer", false, 0.018, &AtomicBool::new(false));
        there.join().expect("asked");
        assert!(out.found.is_ok() && !out.whole);
    }

    #[test]
    fn the_week_is_filled_up_from_elsewhere() {
        let day = today();
        let there = apify(vec![
            (201, state("SUCCEEDED", 1)),
            (
                200,
                json!([{ "reelUrl": "https://www.instagram.com/reel/a/", "ownerUsername": "Wer",
                         "postedAt": day, "plays": 400_000, "durationSeconds": 9.5 }]),
            ),
            (201, state("SUCCEEDED", 1)),
            (
                200,
                json!([{ "reelUrl": "https://www.instagram.com/reel/b/", "creatorUsername": "du",
                         "postedAt": day, "playCount": 900_000 }]),
            ),
        ]);
        let folder = std::env::temp_dir().join("concat-trends-none");
        let out = find("k", &folder, &AtomicBool::new(false));
        let asked = there.join().expect("asked");
        let top = out.found.expect("clips");
        let owners: Vec<&str> = top.iter().map(|clip| clip.owner.as_str()).collect();
        assert_eq!(owners, ["du", "wer"]);
        assert!(asked[0].contains("\"postedWithin\":\"7 days\""));
        assert!(asked[2].contains("khadinakbar"));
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
