// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Lumean, which speaks a text in a voice of the person's own templates.
//!
//! It is asked by its public interface with the key the person pasted once;
//! the key is in a file only they can read and goes nowhere else. An order
//! takes characters from the subscription, and is not placed when fewer
//! are left than it needs: Lumean would take the rest from the wallet.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const BASE: &str = "https://api.lumean.app/api/public";

/// Why nothing was spoken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceError {
    /// No key was given yet.
    NoKey,
    /// Lumean does not know the key.
    BadKey,
    /// The text needs more characters than the subscription has left: how
    /// many, and how many there are.
    TooLong(u64, u64),
    /// Lumean could not make it.
    Rejected(String),
    /// Something else: what.
    Failed(String),
    /// The person stopped it.
    Cancelled,
}

/// One of the person's voices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voice {
    /// Lumean's number for it.
    pub id: String,
    /// The person's name for it.
    pub name: String,
    /// What a character costs.
    per_character: u64,
}

/// The voices, and the characters the subscription has left.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Voices {
    /// The voices, by name.
    pub voices: Vec<Voice>,
    /// The characters left.
    pub left: u64,
}

/// The key kept in `config`, if one was given.
pub fn key(config: &Path) -> Option<String> {
    read_key(config, "lumean.key")
}

/// Keeps `key` in `config`, for the person's eyes only.
pub fn keep_key(config: &Path, key: &str) -> std::io::Result<()> {
    write_key(config, "lumean.key", key)
}

/// The key in the file `name` of `config`, if there is one.
pub(crate) fn read_key(config: &Path, name: &str) -> Option<String> {
    let key = std::fs::read_to_string(config.join(name)).ok()?;
    let key = key.trim().to_owned();
    (!key.is_empty()).then_some(key)
}

/// Keeps `key` in the file `name` of `config`, which only the person can
/// read.
pub(crate) fn write_key(config: &Path, name: &str, key: &str) -> std::io::Result<()> {
    use std::io::Write;

    std::fs::create_dir_all(config)?;
    let path = config.join(name);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(key.trim().as_bytes())
}

fn ask(key: &str, path: &str, body: Option<&Value>) -> Result<Value, VoiceError> {
    let url = format!("{BASE}{path}");
    let connect = Duration::from_secs(20);
    let read = Duration::from_secs(60);
    let trust = crate::net::Trust::System;
    let prepare = |request: ureq::Request| {
        request
            .set("X-API-KEY", key)
            .set("Accept", "application/json")
    };
    let answer = match body {
        Some(body) => crate::net::post(&url, connect, read, trust, &prepare, body),
        None => crate::net::get(&url, connect, read, trust, &prepare),
    };
    match answer {
        Ok(answer) => answer
            .into_string()
            .map_err(|error| error.to_string())
            .and_then(|text| serde_json::from_str(&text).map_err(|error| error.to_string()))
            .map_err(VoiceError::Failed),
        Err(failure) => Err(match failure.error {
            ureq::Error::Status(401 | 403, _) => VoiceError::BadKey,
            ureq::Error::Status(code, answer) => {
                let said = answer.into_string().unwrap_or_default();
                let said = serde_json::from_str::<Value>(&said)
                    .ok()
                    .and_then(|said| said["message"].as_str().map(str::to_owned))
                    .unwrap_or_default();
                VoiceError::Rejected(format!("{code} {said}").trim().to_owned())
            }
            ureq::Error::Transport(why) => VoiceError::Failed(why.kind().to_string()),
        }),
    }
}

/// The person's voices, and what is left to speak with them.
pub fn voices(key: &str) -> Result<Voices, VoiceError> {
    let templates = ask(key, "/templates", None)?;
    let subscriptions = ask(key, "/subscriptions", None)?;
    Ok(Voices {
        voices: listed(&templates),
        left: left(&subscriptions),
    })
}

fn listed(templates: &Value) -> Vec<Voice> {
    templates["data"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|template| {
            Some(Voice {
                id: template["id"].as_str()?.to_owned(),
                name: template["name"].as_str()?.to_owned(),
                per_character: template["service"]["units_per_char"].as_u64()?.max(1),
            })
        })
        .collect()
}

fn left(subscriptions: &Value) -> u64 {
    subscriptions["data"]["subscriptions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|subscription| subscription["items"].as_array())
        .flatten()
        .filter(|item| item["is_usable"] == true)
        .filter_map(|item| item["tokens_remaining"].as_u64())
        .sum()
}

/// The words of `text` without the notes in brackets that say how to speak
/// them, and without anything but letters and digits: two texts that sound
/// the same are the same.
fn spoken(text: &str) -> String {
    let mut depth = 0_u32;
    text.chars()
        .filter(|letter| match letter {
            '[' | '{' => {
                depth += 1;
                false
            }
            ']' | '}' => {
                depth = depth.saturating_sub(1);
                false
            }
            _ => depth == 0 && letter.is_alphanumeric(),
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// The first line of `text` that is not in `story`.
pub fn unapproved(text: &str, story: &str) -> Option<String> {
    let story = spoken(story);
    text.lines()
        .find(|line| !story.contains(&spoken(line)))
        .map(|line| line.trim().to_owned())
}

/// Has `voice` speak `text`, and puts what comes into `folder` as `name`.
pub fn speak(
    key: &str,
    voice: &Voice,
    text: &str,
    folder: &Path,
    name: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf, VoiceError> {
    let text = text.trim();
    // As it is now, not as it was when the list was drawn.
    let left = left(&ask(key, "/subscriptions", None)?);
    let needed = text.chars().count() as u64 * voice.per_character;
    if needed > left {
        return Err(VoiceError::TooLong(needed, left));
    }
    let order = ask(
        key,
        "/orders",
        Some(&json!({ "template_id": voice.id, "input_text": text })),
    )?;
    let id = order["data"]["id"]
        .as_str()
        .ok_or_else(|| VoiceError::Failed("no order".to_owned()))?
        .to_owned();
    let begun = Instant::now();
    let mut unheard = 0;
    let path = loop {
        for _ in 0..30 {
            if cancel.load(Ordering::Relaxed) {
                return Err(VoiceError::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let order = match ask(key, &format!("/orders/{id}"), None) {
            Ok(order) => order,
            // It is being made whether or not it can be asked about.
            Err(error) => {
                unheard += 1;
                if unheard > 20 {
                    return Err(error);
                }
                continue;
            }
        };
        let order = &order["data"];
        match order["status"].as_str() {
            Some("completed") => {
                break order["result"]["files"][0]
                    .as_str()
                    .ok_or_else(|| VoiceError::Failed("no file".to_owned()))?
                    .to_owned();
            }
            Some(status @ ("failed" | "compensated" | "cancelled" | "canceled" | "error")) => {
                return Err(VoiceError::Rejected(status.to_owned()));
            }
            _ if begun.elapsed() > Duration::from_secs(1800) => {
                return Err(VoiceError::Failed("30 min".to_owned()));
            }
            _ => {}
        }
    };
    let place = ask(key, "/storage/url", Some(&json!({ "path": path })))?;
    let url = place["data"]["url"]
        .as_str()
        .or(place["data"].as_str())
        .ok_or_else(|| VoiceError::Failed("no address".to_owned()))?;
    let file = crate::dreamina::download(url, folder, name, "mp3").map_err(VoiceError::Failed)?;
    crate::dreamina::opens(&file).map_err(VoiceError::Failed)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_approved_words_are_spoken() {
        let story = "LEO: Wegen dir…\nMILA: Nichts. Ich schwör's!";
        assert_eq!(
            unapproved("[nervous] Wegen dir.\n{{pause=3s}}\n", story),
            None
        );
        assert_eq!(
            unapproved("Nichts.\nUnd du?", story).as_deref(),
            Some("Und du?")
        );
    }

    #[test]
    fn what_is_left_is_the_sum_of_what_can_be_used() {
        let said = json!({ "data": { "subscriptions": [{ "items": [
            { "is_usable": true, "tokens_remaining": 900 },
            { "is_usable": false, "tokens_remaining": 5000 },
        ] }] } });
        assert_eq!(left(&said), 900);
        assert_eq!(left(&json!({})), 0);
    }

    #[test]
    fn voices_are_read() {
        let said = json!({ "data": { "items": [
            { "id": "a", "name": "Leo", "service": { "units_per_char": 1 } },
            { "id": "b", "name": "Image", "service": { "units_per_char": null } },
        ] } });
        assert_eq!(listed(&said).len(), 1);
    }
}
