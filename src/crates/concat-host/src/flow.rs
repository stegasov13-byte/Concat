// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Google Flow, in a browser window of our own.
//!
//! The person signs in to it themselves, in a window of their own (see
//! [`crate::browser::SignIn`]). The prompt is put
//! into its field; which network makes the picture and the press that
//! makes it stay with the person, since what it costs is only said in the
//! window. Whatever they download there lands in the project.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::browser::Browser;
use crate::dreamina::SiteError;

/// Where it is.
pub const HOME: &str = "https://labs.google/fx/tools/flow";

/// The networks it makes pictures with, for the person to know which.
pub const MODELS: &[&str] = &["Nano Banana 3", "Nano Banana 2.1"];

/// The name of its browser profile.
pub const PROFILE: &str = "flow";

/// Whether somebody is signed in, as the site's own page tells it; nothing
/// when it does not say.
pub fn signed_in(browser: &mut Browser) -> Result<Option<bool>, SiteError> {
    const ASK: &str = "fetch('/fx/api/auth/session').then(a => a.ok ? a.json() : null)\
                       .then(s => s && typeof s === 'object' ? !!s.user : null).catch(() => null)";
    let begun = Instant::now();
    browser.go(HOME)?;
    while begun.elapsed() < Duration::from_secs(40) {
        std::thread::sleep(Duration::from_secs(2));
        if let Ok(said) = browser.evaluate(&format!(
            "location.hostname === 'labs.google' ? {ASK} : null"
        )) && let Some(signed) = said.as_bool()
        {
            return Ok(Some(signed));
        }
    }
    Ok(None)
}

/// Finds the largest field one can write in, and says where it is.
const FIELD: &str = r"(() => {
    const fields = [...document.querySelectorAll('textarea, [contenteditable=true]')]
        .map(e => [e, e.getBoundingClientRect()])
        .filter(([, r]) => r.width > 200 && r.height > 10)
        .sort((a, b) => b[1].width * b[1].height - a[1].width * a[1].height);
    if (!fields.length || location.hostname !== 'labs.google') return null;
    const [e, r] = fields[0];
    e.focus();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
})()";

/// Puts `prompt` into the field once there is one. Gives up when `cancel`
/// is raised.
pub fn fill(browser: &mut Browser, prompt: &str, cancel: &AtomicBool) -> Result<bool, SiteError> {
    let begun = Instant::now();
    // Long enough to sign in and open a project.
    while begun.elapsed() < Duration::from_secs(600) {
        if cancel.load(Ordering::Relaxed) {
            return Err(SiteError::Cancelled);
        }
        if let Ok(field) = browser.evaluate(FIELD)
            && let Some((x, y)) = field["x"].as_f64().zip(field["y"].as_f64())
        {
            browser.click(x, y)?;
            browser.insert(prompt)?;
            std::thread::sleep(Duration::from_millis(600));
            let held = browser.evaluate(&format!(
                "[...document.querySelectorAll('textarea, [contenteditable=true]')]\
                 .some(e => (e.value || e.innerText || '').replace(/\\s+/g, '')\
                 .includes({}.replace(/\\s+/g, '')))",
                json!(prompt)
            ))?;
            return Ok(held == true);
        }
        if !browser.alive() {
            return Err(SiteError::Cancelled);
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    Ok(false)
}

/// The files in `folder` that are whole and not among `known`.
pub fn arrived(folder: &Path, known: &[PathBuf]) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| !known.contains(path))
        // A download under way has a name of the browser's own.
        .filter(|path| {
            path.extension().is_some_and(|extension| {
                ["png", "jpg", "jpeg", "webp", "mp4"]
                    .iter()
                    .any(|known| extension.eq_ignore_ascii_case(known))
            })
        })
        .collect();
    files.sort();
    files
}
