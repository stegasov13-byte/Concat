// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The person's Instagram: what they published and how it did, and a new
//! clip put there.
//!
//! There is no sign-in of ours for it. The person's Claude account has a
//! connector that is signed in already, and Claude is asked to use it:
//! only the tools that a thing needs, and for publishing only when the
//! person has pressed on it.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::eyes::{EyesError, connected};

/// A clip that is out there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reel {
    /// What Instagram calls it.
    pub id: String,
    /// The day it was published, "2026-12-23".
    pub day: String,
    /// Its description.
    pub caption: String,
    /// How often it was seen.
    pub views: u64,
    /// How often it was liked; nothing when Instagram does not say.
    pub likes: Option<u64>,
    /// How often it was commented on.
    pub comments: Option<u64>,
    /// How often it was sent on.
    pub shares: u64,
    /// How often it was saved.
    pub saved: u64,
    /// How many of a hundred left within the first three seconds.
    pub skipped: f64,
    /// How long it was watched on average, in seconds.
    pub watched: f64,
    /// Its page.
    pub link: String,
    /// The clip itself, for a while.
    pub file: String,
    /// Its cover, for a while, and where it was put here.
    pub cover: String,
    /// Empty when it did not come.
    pub picture: PathBuf,
}

/// An account and its clips, the newest first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// What the connector calls it.
    pub id: String,
    /// Its name on Instagram.
    pub name: String,
    /// Its clips.
    pub reels: Vec<Reel>,
}

fn object(fields: Value) -> Value {
    let names: Vec<String> = fields
        .as_object()
        .map(|fields| fields.keys().cloned().collect())
        .unwrap_or_default();
    json!({
        "type": "object",
        "properties": fields,
        "required": names,
        "additionalProperties": false,
    })
}

fn read<T: serde::de::DeserializeOwned>(answer: Value) -> Result<T, EyesError> {
    serde_json::from_value(answer).map_err(|error| EyesError::Answer(error.to_string()))
}

/// The account and what it published in the last `days`. `wanted` is what
/// the connector calls the account; empty for the first it has. The covers go
/// into `covers`.
pub fn profile(
    days: u32,
    wanted: &str,
    covers: &Path,
    cancel: &AtomicBool,
) -> Result<Profile, EyesError> {
    let (which, only) = if wanted.is_empty() {
        ("the first account".to_owned(), String::new())
    } else {
        let id = json!(wanted);
        (
            format!("the account with the id {id}"),
            format!(", accounts [{id}]"),
        )
    };
    let text = || json!({ "type": "string" });
    let number = || json!({ "type": "number" });
    let count = || json!({ "type": "integer" });
    let perhaps = || json!({ "type": ["integer", "null"] });
    let task = format!(
        "Read the person's Instagram with the connector. First get_connectors: {which} of the \
         connector \"instagram\"; `id` and `name` are its. Then get_data once, connector \
         \"instagram\"{only}, date_preset \"last_{days}dT\", fields [\"media_id\", \"timestamp\", \
         \"media_type\", \"media_caption\", \"media_views\", \"media_like_count\", \
         \"media_comments_count\", \"media_shares\", \"media_saved\", \
         \"media_reel_avg_watch_time\", \"media_reel_skip_rate\", \"media_permalink\", \
         \"media_thumbnail_url\", \"media_url\"]. If it answers \"pending\", call it again the same way. If it refuses because \
         the plan includes fewer days, call it again for as many days as it names, such as \
         \"last_30dT\". Return every row of a \
         video or reel, the newest first: `day` is the date of timestamp, `watched` is \
         media_reel_avg_watch_time divided by 1000, `skipped` is media_reel_skip_rate as a \
         percentage from 0 to 100, `file` is media_url and `cover` media_thumbnail_url, both \
         copied exactly. Copy numbers exactly; a \
         number that is not there is 0, or null for likes and comments. Without an account return \
         empty texts and no reels."
    );
    let mut found: Profile = read(connected(
        &task,
        &["get_connectors", "get_fields", "get_data"],
        &object(json!({
            "id": text(),
            "name": text(),
            "reels": { "type": "array", "items": object(json!({
                "id": text(),
                "day": text(),
                "caption": text(),
                "views": count(),
                "likes": perhaps(),
                "comments": perhaps(),
                "shares": count(),
                "saved": count(),
                "skipped": number(),
                "watched": number(),
                "link": text(),
                "file": text(),
                "cover": text(),
            })) },
        })),
        cancel,
    )?)?;
    // Four at a time, or a hundred covers take their while.
    for some in found.reels.chunks_mut(4) {
        std::thread::scope(|scope| {
            for reel in some {
                scope.spawn(|| {
                    reel.picture = crate::trends::cover(&reel.link, &reel.cover, covers, cancel);
                });
            }
        });
    }
    Ok(found)
}

/// What the clips of some days came to.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sums {
    /// How many clips there were.
    pub clips: usize,
    /// How often they were seen.
    pub views: u64,
    /// How often they were sent on.
    pub shares: u64,
    /// How long one was watched on average, in seconds, and how many of a
    /// hundred left within three seconds: one that was seen more counts more.
    pub watched: f64,
    /// See above.
    pub skipped: f64,
}

/// Adds up those of `reels` that were published from `from` days ago on, and
/// before `until` days ago.
pub fn sums(reels: &[Reel], from: i64, until: i64) -> Sums {
    let mut sums = Sums::default();
    let (mut watched, mut skipped) = ((0.0, 0.0), (0.0, 0.0));
    for reel in reels {
        let Some(ago) = crate::trends::days_since(&reel.day) else {
            continue;
        };
        if ago >= from || ago < until {
            continue;
        }
        sums.clips += 1;
        sums.views += reel.views;
        sums.shares += reel.shares;
        let weight = reel.views as f64;
        // What Instagram did not say is nought, and says nothing.
        if reel.watched > 0.0 {
            watched = (watched.0 + reel.watched * weight, watched.1 + weight);
        }
        if reel.skipped > 0.0 {
            skipped = (skipped.0 + reel.skipped * weight, skipped.1 + weight);
        }
    }
    let mean = |(sum, weight): (f64, f64)| if weight > 0.0 { sum / weight } else { 0.0 };
    sums.watched = mean(watched);
    sums.skipped = mean(skipped);
    sums
}

/// The address at which the person lets the connector into an account of
/// Instagram. They sign in there; the program sees none of it.
pub fn connect_address(cancel: &AtomicBool) -> Result<String, EyesError> {
    let found: Link = read(connected(
        "Call get_connector_connect_info for the connector \"instagram\" once. Return in `link` its \
         connect_url, copied exactly.",
        &["get_connectors", "get_connector_connect_info"],
        &object(json!({ "link": { "type": "string" } })),
        cancel,
    )?)?;
    if ours(&found.link) {
        Ok(found.link)
    } else {
        Err(EyesError::Answer("no address of windsor.ai".to_owned()))
    }
}

/// Whether `link` is one the connector's own service hands out: a clip is
/// not sent anywhere else, whatever an answer says.
fn ours(link: &str) -> bool {
    link.strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .is_some_and(|host| host == "windsor.ai" || host.ends_with(".windsor.ai"))
}

/// Who a clip is shown to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// Everybody.
    All,
    /// Those first who do not follow the account; the person decides in
    /// Instagram whether the others see it.
    Trial,
    /// The same, and Instagram shows it to all when it does well.
    TrialThenAll,
}

impl Shown {
    /// What the connector is told of it, in the middle of its list.
    fn told(self) -> &'static str {
        match self {
            Shown::All => "",
            Shown::Trial => "trial_params {\"graduation_strategy\": \"MANUAL\"}, ",
            Shown::TrialThenAll => "trial_params {\"graduation_strategy\": \"SS_PERFORMANCE\"}, ",
        }
    }
}

/// Why a clip is not known to be out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unsent {
    /// It never got as far as being published.
    Before(EyesError),
    /// Instagram would not have it, and why.
    Refused(String),
    /// Publishing was asked for and no answer came: it may be out.
    MaybeOut(EyesError),
}

impl Unsent {
    /// What was said about it, as it came; empty where there is nothing.
    pub fn why(&self) -> String {
        match self {
            Unsent::Refused(why)
            | Unsent::Before(EyesError::Answer(why))
            | Unsent::MaybeOut(EyesError::Answer(why)) => why.clone(),
            Unsent::Before(_) | Unsent::MaybeOut(_) => String::new(),
        }
    }
}

impl From<Unsent> for EyesError {
    fn from(unsent: Unsent) -> EyesError {
        match unsent {
            Unsent::Refused(why) => EyesError::Answer(why),
            Unsent::Before(error) | Unsent::MaybeOut(error) => error,
        }
    }
}

/// The accounts of Instagram the connector has: what it calls each, and its
/// name.
pub fn accounts(cancel: &AtomicBool) -> Result<Vec<(String, String)>, EyesError> {
    #[derive(Deserialize)]
    struct One {
        id: String,
        name: String,
    }
    #[derive(Deserialize)]
    struct Found {
        accounts: Vec<One>,
    }
    let text = || json!({ "type": "string" });
    let found: Found = read(connected(
        "Call get_connectors once. Return every account of the connector \"instagram\" and of no \
         other: `id` and `name`, copied exactly. Without one return none.",
        &["get_connectors"],
        &object(json!({
            "accounts": {
                "type": "array",
                "items": object(json!({ "id": text(), "name": text() })),
            },
        })),
        cancel,
    )?)?;
    let found = found.accounts.into_iter();
    Ok(found
        .filter(|one| !one.id.is_empty())
        .map(|one| (one.id, one.name))
        .collect())
}

/// Publishes `clip` on the account `id` with `caption`: it is out there
/// when this returns, with its page. `second` is the picture of the clip
/// that is its cover.
pub fn publish(
    id: &str,
    clip: &Path,
    caption: &str,
    second: f64,
    cancel: &AtomicBool,
) -> Result<String, EyesError> {
    publish_as(id, clip, caption, second, Shown::All, cancel).map_err(EyesError::from)
}

/// Has the file at `clip` where Instagram can fetch it, and returns the
/// address.
fn upload(id: &str, clip: &Path, cancel: &AtomicBool) -> Result<String, EyesError> {
    let place: Link = read(connected(
        &format!(
            "Call instagram_upload_video for the account {} once. Return in `link` the address it \
             gives for sending the file from a shell, copied exactly.",
            json!(id)
        ),
        &["instagram_upload_video"],
        &object(json!({ "link": { "type": "string" } })),
        cancel,
    )?)?;
    if !ours(&place.link) {
        return Err(EyesError::Answer(format!(
            "an address that is not the connector's: {}",
            place.link.chars().take(80).collect::<String>()
        )));
    }
    let said = send(&place.link, clip).map_err(EyesError::Answer)?;
    let link = first_link(&said, &place.link)
        .ok_or_else(|| EyesError::Answer(said.chars().take(200).collect()))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(EyesError::Cancelled);
    }
    Ok(link)
}

#[derive(Deserialize)]
struct Link {
    link: String,
}

/// [`publish`], for those `shown` says.
pub fn publish_as(
    id: &str,
    clip: &Path,
    caption: &str,
    second: f64,
    shown: Shown,
    cancel: &AtomicBool,
) -> Result<String, Unsent> {
    let link = upload(id, clip, cancel).map_err(Unsent::Before)?;
    let out = connected(
        &format!(
            "The person has approved this and pressed Publish. Call instagram_create_video_post \
             exactly once, with account {}, video_url {}, caption {}, thumb_offset {}, {}\
             is_ai_generated true. Do not call it a second time, whatever it answers, and do not \
             leave any of these out. Return in `link` the address of the post or, when there is \
             none, its id; when it failed, \"failed: \" and why.",
            json!(id),
            json!(link),
            json!(caption),
            (second.max(0.0) * 1000.0).round() as u64,
            shown.told(),
        ),
        &["instagram_create_video_post"],
        &object(json!({ "link": { "type": "string" } })),
        cancel,
    )
    .and_then(read::<Link>)
    .map_err(|error| match error {
        // Claude was not there to be asked.
        EyesError::NoClaude | EyesError::SignedOut => Unsent::Before(error),
        error => Unsent::MaybeOut(error),
    })?;
    match out.link.strip_prefix("failed:") {
        Some(why) => Err(Unsent::Refused(why.trim().to_owned())),
        None => Ok(out.link),
    }
}

/// Sends `clip` to `address` as a form does, and returns what it answers.
fn send(address: &str, clip: &Path) -> Result<String, String> {
    const EDGE: &str = "tarvelo-7f3a91c2e5b84d06";
    let file = std::fs::File::open(clip).map_err(|error| error.to_string())?;
    let length = file.metadata().map_err(|error| error.to_string())?.len();
    let kind = match clip.extension() {
        Some(extension) if extension.eq_ignore_ascii_case("mov") => "video/quicktime",
        _ => "video/mp4",
    };
    // A name of ours: the person's may say what is nobody's business.
    let head = format!(
        "--{EDGE}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"clip.{}\"\r\n\
         Content-Type: {kind}\r\n\r\n",
        if kind == "video/mp4" { "mp4" } else { "mov" }
    );
    let tail = format!("\r\n--{EDGE}--\r\n");
    let whole = head.len() as u64 + length + tail.len() as u64;
    let body = std::io::Cursor::new(head.into_bytes())
        .chain(file)
        .chain(std::io::Cursor::new(tail.into_bytes()));
    let answer = crate::net::upload(
        address,
        Duration::from_secs(30),
        Duration::from_secs(300),
        crate::net::Trust::System,
        &format!("multipart/form-data; boundary={EDGE}"),
        whole,
        body,
    );
    match answer {
        Ok(answer) => answer.into_string().map_err(|error| error.to_string()),
        Err(failure) => Err(match failure.error {
            ureq::Error::Status(code, answer) => {
                let said = answer.into_string().unwrap_or_default();
                format!(
                    "HTTP {code}: {}",
                    said.chars().take(160).collect::<String>()
                )
            }
            // The address in full holds the key to the place.
            ureq::Error::Transport(why) => why.kind().to_string(),
        }),
    }
}

/// The first address in `said` that is not the one it was sent to.
fn first_link(said: &str, sent: &str) -> Option<String> {
    let mut rest = said;
    while let Some(at) = rest.find("https://") {
        let from = &rest[at..];
        let end = from
            .find(|letter: char| letter.is_whitespace() || "\"'<>\\)]}".contains(letter))
            .unwrap_or(from.len());
        let link = from[..end].trim_end_matches(['.', ',']);
        if link != sent && ours(link) {
            return Some(link.to_owned());
        }
        rest = &from[end..];
    }
    None
}

/// Fetches the clip of `reel` into `folder`, to be worked on.
pub fn fetch(reel: &Reel, folder: &Path) -> Result<PathBuf, String> {
    if !reel.file.starts_with("https://") {
        return Err("no address".to_owned());
    }
    let name = crate::projects::folder_name(&format!("Reel {}", reel.day));
    crate::dreamina::download(&reel.file, folder, &name, "mp4")
}

/// Where [`again`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Fetching the clip that is out there.
    Fetching,
    /// Making the new version of it.
    Making,
    /// Publishing the new version.
    Publishing,
}

/// Why [`again`] came to nothing.
#[derive(Debug)]
pub enum AgainError {
    /// The clip did not come; its address holds only for a while.
    Fetch(String),
    /// No new version came of it.
    Make(String),
    /// It was not published, or nobody can say.
    Publish(EyesError),
}

/// Makes one new version of the person's own `reel` (see
/// [`crate::unique`]) and publishes it on the account `id` under the same
/// description. The same clip a second time gives the next version. What
/// is fetched and made on the way, in `folder`, is gone again at the end.
pub fn again(
    id: &str,
    reel: &Reel,
    folder: &Path,
    counter: PathBuf,
    cancel: &AtomicBool,
    stage: &dyn Fn(Stage),
) -> Result<String, AgainError> {
    stage(Stage::Fetching);
    let original = fetch(reel, folder).map_err(AgainError::Fetch)?;
    let batch = crate::unique::plan(&original, 1, counter, format!("instagram:{}", reel.id));
    let gone = |path: &Path| {
        if let Err(error) = std::fs::remove_file(path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("instagram: {}: {error}", path.display());
        }
    };
    stage(Stage::Making);
    let made = crate::unique::make(&original.to_string_lossy(), &batch, cancel, &mut |_| {})
        .map_err(|halt| match halt {
            concat_core::Halt::Failed(error) => error,
            concat_core::Halt::Cancelled => String::new(),
        })
        .and_then(|()| {
            let copy = batch.copies.first().ok_or_else(String::new)?;
            let copy = PathBuf::from(&copy.output);
            crate::dreamina::opens(&copy).map(|()| copy)
        });
    gone(&original);
    let out = match made {
        Ok(copy) => {
            stage(Stage::Publishing);
            publish(id, &copy, &reel.caption, 0.0, cancel).map_err(AgainError::Publish)
        }
        Err(error) => Err(AgainError::Make(error)),
    };
    for copy in &batch.copies {
        gone(Path::new(&copy.output));
    }
    out
}

/// `reels` as a table that Excel opens: the text of a .csv file. `titles`
/// are the columns' names.
pub fn table(reels: &[Reel], titles: &[String]) -> String {
    let cell = |text: &str| {
        let text = text.replace(['\r', '\n'], " ").replace('"', "\"\"");
        // A cell that begins like a formula would be worked out as one.
        let guard = if text.starts_with(['=', '+', '-', '@']) {
            "'"
        } else {
            ""
        };
        format!("\"{guard}{text}\"")
    };
    let perhaps = |number: Option<u64>| number.map(|n| n.to_string()).unwrap_or_default();
    // The mark at the start is what has Excel read it as UTF-8.
    let mut table = String::from("\u{feff}");
    table.push_str(
        &titles
            .iter()
            .map(|title| cell(title))
            .collect::<Vec<_>>()
            .join(";"),
    );
    table.push_str("\r\n");
    for reel in reels {
        table.push_str(
            &[
                cell(&reel.day),
                cell(&reel.caption),
                reel.views.to_string(),
                perhaps(reel.likes),
                perhaps(reel.comments),
                reel.shares.to_string(),
                reel.saved.to_string(),
                format!("{:.1}", reel.watched).replace('.', ","),
                format!("{:.0}", reel.skipped),
                cell(&reel.link),
            ]
            .join(";"),
        );
        table.push_str("\r\n");
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_goes_nowhere_but_to_the_connector() {
        assert!(ours("https://mcp.windsor.ai/upload/abc"));
        assert!(!ours("https://windsor.ai.example.com/upload"));
        assert!(!ours("https://example.com/?windsor.ai"));
        assert!(!ours("http://mcp.windsor.ai/upload"));
    }

    #[test]
    fn the_clips_of_some_days_are_added_up_by_how_often_they_were_seen() {
        let reel = |ago, views, watched, skipped| Reel {
            day: crate::trends::days_ago(ago),
            views,
            watched,
            skipped,
            shares: 2,
            ..Reel::default()
        };
        let reels = [
            reel(1, 300, 10.0, 20.0),
            reel(29, 100, 2.0, 0.0),
            reel(30, 1000, 5.0, 5.0),
            Reel::default(),
        ];
        let now = sums(&reels, 30, 0);
        assert_eq!((now.clips, now.views, now.shares), (2, 400, 4));
        assert!((now.watched - 8.0).abs() < 1e-9);
        assert!((now.skipped - 20.0).abs() < 1e-9);
        assert_eq!(sums(&reels, 60, 30).views, 1000);
        assert_eq!(sums(&[], 30, 0), Sums::default());
    }

    #[test]
    fn a_trial_is_told_as_one_and_an_ordinary_clip_is_not() {
        assert_eq!(Shown::All.told(), "");
        assert!(Shown::Trial.told().contains("\"MANUAL\""));
        assert!(Shown::TrialThenAll.told().contains("\"SS_PERFORMANCE\""));
    }

    #[test]
    fn the_link_is_found_in_the_answer() {
        let sent = "https://mcp.windsor.ai/upload/abc";
        let said = r#"{"for":"https://mcp.windsor.ai/upload/abc","links":["https://files.windsor.ai/x.mp4?k=1"]}"#;
        assert_eq!(
            first_link(said, sent).as_deref(),
            Some("https://files.windsor.ai/x.mp4?k=1")
        );
        assert_eq!(first_link("nothing", sent), None);
    }

    #[test]
    fn a_table_keeps_its_columns_whatever_is_in_a_caption() {
        let reel = Reel {
            day: "2026-12-23".into(),
            caption: "=1+1; \"Ja\"\nnein".into(),
            views: 1539,
            watched: 16.94,
            ..Reel::default()
        };
        let table = table(&[reel], &["Day".into(), "Text".into()]);
        let line = table.lines().nth(1).expect("a line");
        assert_eq!(
            line,
            "\"2026-12-23\";\"'=1+1; \"\"Ja\"\" nein\";1539;;;0;0;16,9;0;\"\""
        );
    }
}
