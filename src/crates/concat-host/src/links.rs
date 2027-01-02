// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! A clip somebody has the link of, brought here from Instagram, Facebook
//! or YouTube.
//!
//! The sites are read by yt-dlp, a program of its own that is fetched from
//! its makers when it is first needed, checked against the digest they
//! publish, and kept up to date: the sites change, and only a fresh one
//! reads them. YouTube also needs something that runs JavaScript, Deno.
//! Nobody is signed in anywhere, and no browser's cookies are read.

use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use concat_core::Halt;
use concat_media::variant::{self, Change, Clock};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Why a clip did not come.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The person stopped it.
    Cancelled,
    /// It is not a link to a clip on one of the three sites.
    BadLink,
    /// There is no way to the internet.
    Offline,
    /// The site shows it only to who is signed in.
    SignIn,
    /// Its owner lets only some see it.
    Private,
    /// It is not there, or not any more.
    Gone,
    /// It is not shown in this country.
    Region,
    /// There is a post, and no clip in it.
    NoVideo,
    /// It is being broadcast, and has no end yet.
    Live,
    /// The programs it takes could not be fetched.
    Tools,
    /// The disk is full.
    Full,
    /// Something else; the log has what.
    Failed,
}

/// The sites a clip can come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Site {
    /// instagram.com
    Instagram,
    /// facebook.com and fb.watch
    Facebook,
    /// youtube.com and youtu.be
    Youtube,
}

impl Site {
    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Site::Instagram => "Instagram",
            Site::Facebook => "Facebook",
            Site::Youtube => "YouTube",
        }
    }
}

/// The link in `text` and the site it is of. Only https, only the three
/// sites, and nothing that could be taken for anything but an address.
pub fn accepted(text: &str) -> Option<(String, Site)> {
    let link = text.split_whitespace().find(|word| {
        word.get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
    })?;
    let rest = &link[8..];
    if link.len() > 2000 || !rest.bytes().all(|byte| byte.is_ascii_graphic()) {
        return None;
    }
    if rest.contains(['"', '\'', '\\', '<', '>', '`']) {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest[..end].to_ascii_lowercase();
    // Neither a name before an @ nor a door of its own.
    if host.contains(['@', ':']) {
        return None;
    }
    let of = |name: &str| host == name || host.ends_with(&format!(".{name}"));
    let site = if of("instagram.com") {
        Site::Instagram
    } else if of("facebook.com") || of("fb.watch") {
        Site::Facebook
    } else if of("youtube.com") || of("youtu.be") {
        Site::Youtube
    } else {
        return None;
    };
    // The site itself is no clip.
    let there = rest[end..].trim_start_matches('/');
    (!there.is_empty() && !there.starts_with(['?', '#']))
        .then(|| (format!("https://{host}{}", &rest[end..]), site))
}

/// A clip as its site describes it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clip {
    /// Where it is.
    pub link: String,
    /// What it is called.
    pub title: String,
    /// Whose it is.
    pub owner: String,
    /// The site's name.
    pub site: String,
    /// How long it is; nought when the site does not say.
    pub seconds: f64,
    /// Its cover, when there is one.
    pub picture: PathBuf,
}

/// What is brought of a clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Picture and sound.
    Whole,
    /// What is heard.
    Sound,
}

// ── the programs it takes ──

/// How long a program is good before its makers are asked for a newer one.
const FRESH: Duration = Duration::from_secs(12 * 3600);

/// Where the programs are.
#[derive(Clone, Debug)]
pub struct Tools {
    reader: PathBuf,
    runner: Option<PathBuf>,
}

/// A program as its makers publish it.
struct Published {
    /// What it is called here.
    name: &'static str,
    /// The file to fetch, and the one with its digest.
    url: String,
    sums: String,
    /// The line of `sums` that is about it ends in this.
    file: String,
    /// It comes packed.
    packed: bool,
    /// About how large it is, in bytes.
    size: u64,
}

fn reader() -> Published {
    let base = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
    Published {
        name: "yt-dlp",
        url: format!("{base}/yt-dlp_macos"),
        sums: format!("{base}/SHA2-256SUMS"),
        file: "yt-dlp_macos".to_owned(),
        packed: false,
        size: 38_000_000,
    }
}

fn runner() -> Published {
    let base = "https://github.com/denoland/deno/releases/latest/download";
    let machine = if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "x86_64"
    };
    let file = format!("deno-{machine}-apple-darwin.zip");
    Published {
        name: "deno",
        url: format!("{base}/{file}"),
        sums: format!("{base}/{file}.sha256sum"),
        file,
        packed: true,
        size: 44_200_000,
    }
}

/// The digest `sums` has for `file`.
fn digest(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        let digest = words.next()?;
        let name = words.next()?.trim_start_matches('*');
        (name == file && digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| digest.to_ascii_lowercase())
    })
}

/// Has the programs for a clip of `site` ready in `folder`. `progress`
/// hears how much of a program has come, when one is fetched.
pub fn tools(
    folder: &Path,
    site: Site,
    cancel: &AtomicBool,
    progress: &dyn Fn(f64),
) -> Result<Tools, Trouble> {
    if !cfg!(target_os = "macos") {
        log::warn!("links: only on a Mac");
        return Err(Trouble::Tools);
    }
    let reader = provide(folder, &reader(), cancel, progress)?;
    let runner = match site {
        Site::Youtube => Some(provide(folder, &runner(), cancel, progress)?),
        _ => None,
    };
    Ok(Tools { reader, runner })
}

fn provide(
    folder: &Path,
    wanted: &Published,
    cancel: &AtomicBool,
    progress: &dyn Fn(f64),
) -> Result<PathBuf, Trouble> {
    let program = folder.join(wanted.name);
    // Its digest as it was published, and by its age when that was asked.
    let note = folder.join(format!("{}.sha256", wanted.name));
    let have = program.is_file();
    let young = std::fs::metadata(&note)
        .and_then(|held| held.modified())
        .ok()
        .and_then(|then| SystemTime::now().duration_since(then).ok())
        .is_some_and(|age| age < FRESH);
    if have && young {
        return Ok(program);
    }
    match renew(folder, &program, &note, wanted, cancel, progress) {
        Ok(()) => Ok(program),
        // The one that is there may well do.
        Err(trouble) if have && trouble != Trouble::Cancelled => {
            log::warn!("links: {} was not renewed: {trouble:?}", wanted.name);
            Ok(program)
        }
        Err(trouble) => Err(trouble),
    }
}

fn renew(
    folder: &Path,
    program: &Path,
    note: &Path,
    wanted: &Published,
    cancel: &AtomicBool,
    progress: &dyn Fn(f64),
) -> Result<(), Trouble> {
    let on_disk = |error: std::io::Error| {
        log::warn!("links: {}: {error}", folder.display());
        disk(&error)
    };
    std::fs::create_dir_all(folder).map_err(on_disk)?;
    let sums = fetched(&wanted.sums, 1024 * 1024)?;
    let Some(digest) = digest(&String::from_utf8_lossy(&sums), &wanted.file) else {
        log::warn!("links: no digest for {}", wanted.file);
        return Err(Trouble::Tools);
    };
    let held = std::fs::read_to_string(note).unwrap_or_default();
    if program.is_file() && held == digest {
        // Written again: it was asked today.
        return std::fs::write(note, &digest).map_err(on_disk);
    }
    // Named for its digest: the rest of another one is never added to it.
    let partial = folder.join(format!("{}-{}.part", wanted.name, &digest[..12]));
    crate::models::download(
        &wanted.url,
        &partial,
        wanted.size,
        cancel,
        &mut |got, all| {
            progress(got as f64 / all.max(1) as f64);
        },
    )
    .map_err(|halt| match halt {
        Halt::Cancelled => Trouble::Cancelled,
        Halt::Failed(why) => {
            log::warn!("links: {} did not come: {why}", wanted.name);
            Trouble::Tools
        }
    })?;
    if let Err(why) = crate::models::verify(&partial, &digest) {
        log::warn!("links: {why}");
        let _ = std::fs::remove_file(&partial);
        return Err(Trouble::Tools);
    }
    let ready = if wanted.packed {
        let opened = folder.join(format!("{}-opened", wanted.name));
        let _ = std::fs::remove_dir_all(&opened);
        let done = Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(&partial)
            .arg(&opened)
            .status()
            .map_err(on_disk)?;
        let _ = std::fs::remove_file(&partial);
        let inside = opened.join(wanted.name);
        if !done.success() || !inside.is_file() {
            log::warn!("links: {} could not be opened", wanted.file);
            return Err(Trouble::Tools);
        }
        inside
    } else {
        partial
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&ready, std::fs::Permissions::from_mode(0o755))
            .map_err(on_disk)?;
    }
    // In one step: one that is running keeps the file it began with.
    std::fs::rename(&ready, program).map_err(on_disk)?;
    let _ = std::fs::remove_dir_all(folder.join(format!("{}-opened", wanted.name)));
    std::fs::write(note, &digest).map_err(on_disk)?;
    log::info!("links: {} is ready, {}", wanted.name, &digest[..12]);
    Ok(())
}

fn disk(error: &std::io::Error) -> Trouble {
    match error.kind() {
        std::io::ErrorKind::StorageFull => Trouble::Full,
        _ => Trouble::Failed,
    }
}

/// What is at `url`, `most` bytes of it at most.
fn fetched(url: &str, most: u64) -> Result<Vec<u8>, Trouble> {
    use crate::net::Cause;
    let wait = Duration::from_secs(20);
    let answer = crate::net::get(url, wait, wait, crate::net::Trust::System, &|asked| asked)
        .map_err(|failure| {
            log::warn!("links: {:?}", failure.cause);
            match failure.cause {
                Cause::Status(_) => Trouble::Tools,
                _ => Trouble::Offline,
            }
        })?;
    let mut bytes = Vec::new();
    answer
        .into_reader()
        .take(most)
        .read_to_end(&mut bytes)
        .map_err(|_| Trouble::Offline)?;
    Ok(bytes)
}

// ── asking the site ──

/// A program with all it started, which go when it goes.
struct Running(Child);

impl Running {
    fn stop(&mut self) {
        // yt-dlp is a shell around itself, and has others work for it.
        #[cfg(unix)]
        if let Ok(id) = i32::try_from(self.0.id()) {
            // SAFETY: a signal to the group begun for this child, which has
            // not been waited for, so that its number is still its own.
            unsafe {
                libc::kill(-id, libc::SIGKILL);
            }
        }
        let _ = self.0.kill();
    }
}

impl Tools {
    /// What every question begins with. The person's own settings for
    /// yt-dlp, its cookies and its plugins are none of ours.
    fn command(&self) -> Command {
        let mut command = Command::new(&self.reader);
        command.args([
            "--ignore-config",
            "--no-plugin-dirs",
            "--no-cookies",
            "--no-cookies-from-browser",
            "--no-cache-dir",
            "--no-playlist",
            "--playlist-items",
            "1",
            "--encoding",
            "utf-8",
            "--color",
            "never",
            "--socket-timeout",
            "20",
            "--retries",
            "5",
            "--no-js-runtimes",
        ]);
        if let Some(runner) = &self.runner {
            let mut runtime = std::ffi::OsString::from("deno:");
            runtime.push(runner);
            command.arg("--js-runtimes").arg(runtime);
        }
        command
    }
}

/// Runs `command` to its end and returns what it said. `heard` hears each
/// line. It is stopped when `cancel` says so, and when it was silent for
/// `patience`.
fn run(
    mut command: Command,
    cancel: &AtomicBool,
    patience: Duration,
    heard: &mut dyn FnMut(&str),
) -> Result<String, Trouble> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(|error| {
        log::warn!("links: yt-dlp does not start: {error}");
        Trouble::Tools
    })?;
    let (send, lines) = mpsc::channel();
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    std::thread::spawn(move || {
        let Some(stdout) = stdout else { return };
        for line in std::io::BufReader::new(stdout)
            .split(b'\n')
            .map_while(Result::ok)
        {
            if send
                .send(String::from_utf8_lossy(&line).into_owned())
                .is_err()
            {
                return;
            }
        }
    });
    let complained = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut stderr) = stderr {
            let _ = stderr.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let mut running = Running(child);
    let mut last = Instant::now();
    let mut said = String::new();
    loop {
        match lines.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                last = Instant::now();
                heard(&line);
                said.push_str(&line);
                said.push('\n');
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        let halted = if cancel.load(Ordering::Relaxed) {
            Some(Trouble::Cancelled)
        } else {
            (last.elapsed() > patience).then_some(Trouble::Offline)
        };
        if let Some(halted) = halted {
            running.stop();
            let _ = running.0.wait();
            return Err(halted);
        }
    }
    let status = running.0.wait().map_err(|_| Trouble::Failed)?;
    let complained = complained.join().unwrap_or_default();
    if status.success() {
        return Ok(said);
    }
    for line in complained.lines().filter(|line| line.starts_with("ERROR")) {
        log::warn!("links: {}", line.chars().take(400).collect::<String>());
    }
    Err(reason(&complained))
}

/// What yt-dlp means by what it complains of.
fn reason(complained: &str) -> Trouble {
    let said: String = complained
        .lines()
        .filter(|line| line.starts_with("ERROR"))
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase()
        .replace('\u{2019}', "'");
    let any = |parts: &[&str]| parts.iter().any(|part| said.contains(part));
    if any(&["no space left"]) {
        Trouble::Full
    } else if any(&[
        "failed to resolve",
        "getaddrinfo",
        "nodename nor servname",
        "network is unreachable",
        "no route to host",
        "network is down",
        "timed out",
        "connection reset",
        "connection aborted",
    ]) {
        Trouble::Offline
    } else if any(&[
        "private video",
        "video is private",
        "account is private",
        "members-only",
        "members only",
        "join this channel",
        "only available for registered users who follow",
        "only visible to",
    ]) {
        Trouble::Private
    } else if any(&[
        "in your country",
        "geo restrict",
        "geo-restrict",
        "your location",
    ]) {
        Trouble::Region
    } else if any(&[
        "login required",
        "log in",
        "login page",
        "logged-in",
        "logged in",
        "sign in",
        "registered users",
        "--cookies",
        "empty media response",
        "rate-limit reached",
        "confirm your age",
        "not a bot",
    ]) {
        Trouble::SignIn
    } else if any(&["live event will begin", "premieres in", "is live"]) {
        Trouble::Live
    } else if any(&[
        "no video in this post",
        "no video formats",
        "no video found",
        "there is no video",
        "requested format is not available",
    ]) {
        Trouble::NoVideo
    } else if any(&[
        "unsupported url",
        "is not a valid url",
        "incomplete youtube id",
    ]) {
        Trouble::BadLink
    } else if any(&[
        "video unavailable",
        "video is unavailable",
        "has been removed",
        "no longer available",
        "does not exist",
        "isn't available",
        "is not available",
        "http error 404",
        "has been terminated",
    ]) {
        Trouble::Gone
    } else {
        Trouble::Failed
    }
}

/// How long it may say nothing: on an old computer it takes its while to
/// unpack itself.
const PATIENCE: Duration = Duration::from_secs(150);
/// What the site said of a clip.
const SAID: &str = "said.json";

/// Asks the site about the clip at `link`, and puts what it says and the
/// clip's cover into `folder`.
pub fn look(
    tools: &Tools,
    link: &str,
    site: Site,
    folder: &Path,
    cancel: &AtomicBool,
) -> Result<Clip, Trouble> {
    let said = ask(tools, link, folder, cancel)?;
    let mut clip = described(&said, link, site);
    if let Some(cover) = covers(&said).iter().find_map(|url| keep_cover(url, folder)) {
        clip.picture = cover;
    }
    if (clip.seconds <= 0.0 || clip.picture.as_os_str().is_empty())
        && !cancel.load(Ordering::Relaxed)
    {
        peek(&said, folder, &mut clip);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(Trouble::Cancelled);
    }
    Ok(clip)
}

fn ask(tools: &Tools, link: &str, folder: &Path, cancel: &AtomicBool) -> Result<Value, Trouble> {
    std::fs::create_dir_all(folder).map_err(|error| disk(&error))?;
    let mut command = tools.command();
    command.args(["--dump-single-json", "--", link]);
    let said = run(command, cancel, PATIENCE, &mut |_| ())?;
    let said: Value = said
        .lines()
        .find_map(|line| serde_json::from_str(line).ok())
        .ok_or(Trouble::Failed)?;
    // A post with several, or a list: the first clip of it.
    let said = match said["entries"].as_array() {
        Some(entries) => entries
            .iter()
            .find(|entry| entry["formats"].is_array())
            .cloned()
            .ok_or(Trouble::NoVideo)?,
        None => said,
    };
    if said["is_live"] == true || matches!(said["live_status"].as_str(), Some("is_upcoming")) {
        return Err(Trouble::Live);
    }
    std::fs::write(folder.join(SAID), said.to_string()).map_err(|error| disk(&error))?;
    Ok(said)
}

fn described(said: &Value, link: &str, site: Site) -> Clip {
    let text = |name: &str| said[name].as_str().unwrap_or_default().trim().to_owned();
    let first_line = |text: String| -> String {
        let line = text.lines().map(str::trim).find(|line| !line.is_empty());
        line.unwrap_or_default().chars().take(140).collect()
    };
    let title = match site {
        // Instagram has no titles, and yt-dlp writes "Video by somebody".
        Site::Instagram => first_line(text("description")),
        _ => String::new(),
    };
    let title = if title.is_empty() {
        first_line(text("title"))
    } else {
        title
    };
    let owner = ["channel", "uploader", "creator", "uploader_id"]
        .iter()
        .map(|name| text(name))
        .find(|name| !name.is_empty())
        .unwrap_or_default();
    Clip {
        link: link.to_owned(),
        title,
        owner,
        site: site.name().to_owned(),
        seconds: said["duration"].as_f64().unwrap_or(0.0).max(0.0),
        picture: PathBuf::new(),
    }
}

/// Where its cover is, the best first.
fn covers(said: &Value) -> Vec<String> {
    let listed = said["thumbnails"].as_array().into_iter().flatten().rev();
    let mut all: Vec<String> = std::iter::once(&said["thumbnail"])
        .chain(listed.map(|one| &one["url"]))
        .filter_map(Value::as_str)
        .filter(|url| url.starts_with("https://"))
        .map(str::to_owned)
        .collect();
    all.dedup();
    all.truncate(4);
    all
}

/// Takes from the beginning of the clip itself what its site did not say:
/// how long it is, and a picture of it.
fn peek(said: &Value, folder: &Path, clip: &mut Clip) {
    let formats = said["formats"].as_array().into_iter().flatten();
    let url = formats
        .filter(|format| format["protocol"] == "https" && format["ext"] == "mp4")
        .filter(|format| format["vcodec"] != "none")
        .filter_map(|format| format["url"].as_str())
        .find(|url| url.starts_with("https://"));
    let Some(bytes) = url.and_then(|url| fetched(url, 2 * 1024 * 1024).ok()) else {
        return;
    };
    let head = folder.join("head.mp4");
    if std::fs::write(&head, bytes).is_err() {
        return;
    }
    if clip.seconds <= 0.0
        && let Ok(info) = concat_media::probe::probe(&head)
    {
        clip.seconds = info.duration.map_or(0.0, |length| length.as_f64());
    }
    if clip.picture.as_os_str().is_empty() {
        let drawn = crate::media::still_at(&head.to_string_lossy(), 0.5, 480)
            .ok()
            .and_then(|frame| concat_media::jpeg(&frame, 3).ok());
        if let (Some(bytes), Some(name)) = (drawn, folder.file_name()) {
            let file = folder.join(format!("cover-{}.jpg", name.to_string_lossy()));
            if std::fs::write(&file, bytes).is_ok() {
                clip.picture = file;
            }
        }
    }
    let _ = std::fs::remove_file(&head);
}

fn keep_cover(url: &str, folder: &Path) -> Option<PathBuf> {
    let bytes = fetched(url, 12 * 1024 * 1024).ok()?;
    let ending = match bytes.get(..12)? {
        [0xff, 0xd8, 0xff, ..] => "jpg",
        [0x89, b'P', b'N', b'G', ..] => "png",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P'] => "webp",
        _ => return None,
    };
    // The folder's own name is in it: the phone keeps pictures by name.
    let name = folder.file_name()?.to_string_lossy();
    let file = folder.join(format!("cover-{name}.{ending}"));
    std::fs::write(&file, bytes).ok()?;
    Some(file)
}

// ── bringing it ──

/// The shorter side of the largest picture that is brought, and the longer.
const SIDE: u64 = 1080;
const LENGTH: u64 = 1920;

/// Which of the files the site has are fetched: one with picture and sound,
/// or one of each. With about how much there is of each.
fn chosen(said: &Value, part: Part) -> Vec<(String, f64)> {
    let all = said["formats"].as_array().cloned().unwrap_or_default();
    let has = |format: &Value, kind: &str| !matches!(format[kind].as_str(), Some("none"));
    let known = |format: &Value, kind: &str| has(format, kind) && format[kind].is_string();
    let usable: Vec<&Value> = all
        .iter()
        .filter(|format| format["format_id"].is_string() && format["has_drm"] != true)
        .filter(|format| format["protocol"] != "mhtml" && format["ext"] != "mhtml")
        .filter(|format| has(format, "vcodec") || has(format, "acodec"))
        .collect();
    let number = |format: &Value, name: &str| format[name].as_f64().unwrap_or(0.0);
    let side = |format: &Value| match (format["width"].as_u64(), format["height"].as_u64()) {
        (Some(width), Some(height)) => width.min(height),
        (_, Some(height)) => height,
        _ => 0,
    };
    let starts = |format: &Value, name: &str, with: &[&str]| {
        let codec = format[name].as_str().unwrap_or_default().to_lowercase();
        with.iter().any(|with| codec.starts_with(with))
    };
    let size = |format: &Value| {
        number(format, "filesize")
            .max(number(format, "filesize_approx"))
            .max(number(format, "tbr"))
            .max(1.0)
    };
    // In pieces they come as well, only slower.
    let direct = |format: &Value| {
        !format["protocol"]
            .as_str()
            .is_some_and(|protocol| protocol.contains("m3u8"))
    };
    let by = |a: &[f64], b: &[f64]| {
        a.iter()
            .zip(b)
            .map(|(a, b)| a.total_cmp(b))
            .find(|order| order.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    };
    let yes = |it: bool| f64::from(u8::from(it));

    let seen = |format: &Value| {
        let side = side(format);
        let longer = format["width"].as_u64().max(format["height"].as_u64());
        let fits = side <= SIDE && longer.unwrap_or(0) <= LENGTH;
        [
            yes(fits),
            // Of those too large the smallest.
            if fits { side as f64 } else { -(side as f64) },
            yes(format["dynamic_range"]
                .as_str()
                .is_none_or(|range| range == "SDR")),
            number(format, "fps"),
            yes(starts(format, "vcodec", &["avc", "h264"])),
            yes(has(format, "acodec")),
            yes(direct(format)),
            number(format, "tbr"),
        ]
    };
    let heard = |format: &Value| {
        [
            // The language it was made in, before those it was put into.
            number(format, "language_preference"),
            yes(!has(format, "vcodec")),
            yes(starts(format, "acodec", &["mp4a", "aac"])),
            yes(direct(format)),
            number(format, "abr").max(number(format, "tbr")),
        ]
    };
    let id = |format: &Value| format["format_id"].as_str().unwrap_or_default().to_owned();
    let best = |formats: Vec<&Value>, worth: &dyn Fn(&Value) -> Vec<f64>| {
        formats
            .into_iter()
            .max_by(|a, b| by(&worth(a), &worth(b)))
            .cloned()
    };
    let sounds: Vec<&Value> = usable
        .iter()
        .copied()
        .filter(|format| has(format, "acodec"))
        .collect();
    // A file whose sound nobody speaks of most likely has one.
    let sound = best(sounds, &|format| {
        let mut worth = vec![yes(known(format, "acodec") || !has(format, "vcodec"))];
        worth.extend(heard(format));
        worth
    });
    if part == Part::Sound {
        return sound.iter().map(|sound| (id(sound), size(sound))).collect();
    }
    let pictures: Vec<&Value> = usable
        .iter()
        .copied()
        .filter(|format| has(format, "vcodec"))
        .collect();
    let Some(picture) = best(pictures, &|format| seen(format).to_vec()) else {
        return Vec::new();
    };
    let mut files = vec![(id(&picture), size(&picture))];
    if !has(&picture, "acodec")
        && let Some(sound) = sound
    {
        files.push((id(&sound), size(&sound)));
    }
    files
}

/// How much of `files` has come, going by a line yt-dlp writes.
fn share(line: &str, files: &[(String, f64)]) -> Option<f64> {
    let mut words = line.strip_prefix(HAS_COME)?.split_whitespace();
    let (file, got) = (words.next()?, words.next()?.parse::<f64>().ok()?);
    let all = words.find_map(|word| word.parse::<f64>().ok())?;
    let at = files.iter().position(|(id, _)| id == file)?;
    let whole: f64 = files.iter().map(|(_, size)| size).sum();
    let before: f64 = files[..at].iter().map(|(_, size)| size).sum();
    Some(((before + files[at].1 * (got / all.max(1.0)).min(1.0)) / whole).clamp(0.0, 1.0))
}

const HAS_COME: &str = "tarvelo-has-come ";
/// How long the addresses a site gives for its files are good, to be safe.
const GOOD_FOR: Duration = Duration::from_secs(1800);

/// Brings `part` of `clip` into `folder`, as the one or two files the site
/// has of it.
pub fn bring(
    tools: &Tools,
    clip: &Clip,
    part: Part,
    folder: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(f64),
) -> Result<Vec<PathBuf>, Trouble> {
    let note = folder.join(SAID);
    let fresh = std::fs::metadata(&note)
        .and_then(|held| held.modified())
        .ok()
        .and_then(|then| then.elapsed().ok())
        .is_some_and(|age| age < GOOD_FOR);
    let held = fresh
        .then(|| std::fs::read(&note).ok())
        .flatten()
        .and_then(|held| serde_json::from_slice(&held).ok());
    let said = match held {
        Some(said) => said,
        None => ask(tools, &clip.link, folder, cancel)?,
    };
    let files = chosen(&said, part);
    if files.is_empty() {
        return Err(Trouble::NoVideo);
    }
    let parts = folder.join("parts");
    let _ = std::fs::remove_dir_all(&parts);
    std::fs::create_dir_all(&parts).map_err(|error| disk(&error))?;
    let mut came = Vec::new();
    // Each into a folder of its own, whatever it is called.
    for (at, (id, _)) in files.iter().enumerate() {
        let place = parts.join(at.to_string());
        let mut command = tools.command();
        command
            .args([
                "--newline",
                "--progress",
                "--fixup",
                "never",
                "--no-mtime",
                "--concurrent-fragments",
                "4",
                "--progress-template",
            ])
            .arg(format!(
                "download:{HAS_COME}{at} %(progress.downloaded_bytes)s \
                 %(progress.total_bytes)s %(progress.total_bytes_estimate)s"
            ))
            .args(["-f", id, "-o", "clip.%(ext)s", "-P"])
            .arg(&place)
            .arg("--load-info-json")
            .arg(&note);
        let numbered: Vec<(String, f64)> = files
            .iter()
            .enumerate()
            .map(|(at, (_, size))| (at.to_string(), *size))
            .collect();
        run(command, cancel, PATIENCE, &mut |line| {
            if let Some(share) = share(line, &numbered) {
                progress(share);
            }
        })?;
        let file = std::fs::read_dir(&place)
            .map_err(|error| disk(&error))?
            .flatten()
            .map(|entry| entry.path())
            .find(|path| {
                let ending = path.extension().unwrap_or_default().to_string_lossy();
                !matches!(&*ending, "part" | "ytdl" | "json")
            })
            .ok_or(Trouble::Failed)?;
        came.push(file);
    }
    Ok(came)
}

/// A clip that is ready for the phone.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ready {
    /// The file.
    pub file: PathBuf,
    /// Its picture's sides.
    pub width: u32,
    /// See `width`.
    pub height: u32,
    /// How large it is, in bytes.
    pub bytes: u64,
    /// How long it is.
    pub seconds: f64,
}

/// Makes one MP4 a phone plays of the files [`bring`] brought: what fits is
/// taken over as it is, anything else is written anew, each frame once.
/// `progress` hears how far the writing is, when there is any.
pub fn finish(
    parts: &[PathBuf],
    folder: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(f64),
) -> Result<Ready, Trouble> {
    let failed = |error: concat_media::Error| {
        if matches!(error, concat_media::Error::Cancelled) {
            return Trouble::Cancelled;
        }
        log::warn!("links: {error}");
        match &error {
            concat_media::Error::Io { source, .. } => disk(source),
            _ => Trouble::Failed,
        }
    };
    let stopped = || cancel.load(Ordering::Relaxed);
    let picture = parts.first().ok_or(Trouble::NoVideo)?;
    let sound = parts.get(1).map(PathBuf::as_path);
    let seen = concat_media::probe::probe(picture).map_err(failed)?;
    let heard = match sound {
        Some(sound) => concat_media::probe::probe(sound).map_err(failed)?.audio,
        None => seen.audio,
    };
    let fits = seen.video.as_ref().ok_or(Trouble::NoVideo)?.codec == "h264"
        && heard.is_none_or(|heard| heard.codec == "aac");
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    let file = folder.join(format!("video-{name}.mp4"));
    let _ = std::fs::remove_file(&file);
    let result = if fits {
        concat_media::join::together(picture, sound, &file, &stopped)
    } else {
        let whole = folder.join("parts").join("whole.mkv");
        concat_media::join::together(picture, sound, &whole, &stopped).and_then(|()| {
            let frames = Clock::read(&whole)?.frames().max(1) as f64;
            let same = Change {
                speed: 1000,
                zoom: 1.0,
                contrast: 1.0,
                saturation: 1.0,
                gain_db: 0.0,
                head: 0.0,
                tail: 0.0,
                place: (0.0, 0.0),
            };
            variant::write(&whole, &file, &same, &[], &stopped, &mut |done| {
                progress((done as f64 / frames).min(1.0));
            })
        })
    };
    if let Err(error) = result {
        let _ = std::fs::remove_file(&file);
        return Err(failed(error));
    }
    let made = concat_media::probe::probe(&file).map_err(failed)?;
    let video = made.video.ok_or(Trouble::Failed)?;
    Ok(Ready {
        width: video.width,
        height: video.height,
        bytes: std::fs::metadata(&file).map_or(0, |held| held.len()),
        seconds: made.duration.map_or(0.0, |length| length.as_f64()),
        file,
    })
}

/// How long the sound at `file` is; nothing when there is none.
pub fn sound_of(file: &Path) -> Result<Option<f64>, Trouble> {
    let info = concat_media::probe::probe(file).map_err(|error| {
        log::warn!("links: {error}");
        Trouble::Failed
    })?;
    Ok(info
        .audio
        .is_some()
        .then(|| info.duration.map_or(0.0, |length| length.as_f64())))
}

// ── hearing all of it ──

/// How much is heard at once, in seconds.
pub const PIECE: f64 = 600.0;
/// Something said so near the end of a piece may go on in the next.
const EDGE: f64 = 5.0;

/// What is said in a piece: when each part of it begins and ends, and its
/// words.
pub type Heard = Vec<(f64, f64, String)>;

/// Has all of a recording of `length` seconds written down, piece after
/// piece. `hear` is given where a piece begins and how long it is, and
/// returns what is said in it, with when it begins and ends in the piece.
/// Nothing that is said is cut in two: a piece ends before it.
pub fn all_heard<E>(
    length: f64,
    hear: &mut dyn FnMut(f64, f64) -> Result<Heard, E>,
) -> Result<String, E> {
    let mut all = Vec::new();
    let mut from = 0.0;
    loop {
        let last = from + PIECE >= length;
        let window = if last {
            (length - from).max(1.0)
        } else {
            PIECE
        };
        let mut said = hear(from, window)?;
        let mut next = from + PIECE;
        if !last
            && said.len() > 1
            && let Some((begins, ends, _)) = said.last()
            && *ends > PIECE - EDGE
            // Else it would be heard for ever.
            && *begins > PIECE / 2.0
        {
            next = from + begins;
            said.pop();
        }
        all.extend(
            said.into_iter()
                .map(|(.., text)| text.trim().to_owned())
                .filter(|text| !text.is_empty()),
        );
        if last {
            return Ok(all.join(" "));
        }
        from = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_links_to_the_three_sites_are_taken() {
        let site = |text: &str| accepted(text).map(|(_, site)| site);
        for (text, wanted) in [
            (
                "https://www.instagram.com/reel/Dhcze-3I0xq/?igsh=abc",
                Site::Instagram,
            ),
            (
                "Schau mal https://instagram.com/p/DhTCUEzO9Zh/ !",
                Site::Instagram,
            ),
            ("https://m.facebook.com/watch/?v=123", Site::Facebook),
            ("https://fb.watch/abc/", Site::Facebook),
            ("https://youtu.be/dQw4w9WgXcQ?si=x", Site::Youtube),
            ("HTTPS://WWW.YouTube.com/shorts/abc", Site::Youtube),
        ] {
            assert_eq!(site(text), Some(wanted), "{text}");
        }
        for text in [
            "",
            "instagram.com/reel/abc",
            "http://www.instagram.com/reel/abc/",
            "https://www.instagram.com/",
            "https://instagram.com.example.com/reel/abc",
            "https://notinstagram.com/reel/abc",
            "https://instagram.com@example.com/reel/abc",
            "https://youtube.com:8080/watch?v=abc",
            "https://vimeo.com/123",
            "file:///etc/passwd",
            "--exec https",
            "https://youtu.be/abc\"$(id)",
        ] {
            assert_eq!(site(text), None, "{text}");
        }
        assert_eq!(
            accepted("https://WWW.youtube.com/watch?v=AbC")
                .expect("taken")
                .0,
            "https://www.youtube.com/watch?v=AbC"
        );
    }

    #[test]
    fn the_digest_is_the_one_of_just_this_file() {
        let (one, other) = ("a".repeat(64), "B".repeat(64));
        let sums = format!("{one}  yt-dlp_macos.zip\n{other}  yt-dlp_macos\n");
        assert_eq!(digest(&sums, "yt-dlp_macos"), Some("b".repeat(64)));
        assert_eq!(digest(&format!("{one} *deno.zip"), "deno.zip"), Some(one));
        assert_eq!(digest("short  yt-dlp_macos", "yt-dlp_macos"), None);
        assert_eq!(digest("", "yt-dlp_macos"), None);
    }

    fn ids(said: &Value, part: Part) -> Vec<String> {
        chosen(said, part).into_iter().map(|(id, _)| id).collect()
    }

    #[test]
    fn the_best_up_to_1080_is_chosen_and_what_a_phone_plays_first() {
        let video = |id: &str, width: u64, height: u64, codec: &str| {
            json!({ "format_id": id, "width": width, "height": height, "vcodec": codec,
                "acodec": "none", "fps": 30, "tbr": 2000 })
        };
        let sound = |id: &str, codec: &str, abr: u64, language: i64| {
            json!({ "format_id": id, "vcodec": "none", "acodec": codec, "abr": abr,
                "language_preference": language })
        };
        let said = json!({ "formats": [
            { "format_id": "sb", "protocol": "mhtml", "vcodec": "none", "acodec": "none" },
            { "format_id": "18", "width": 640, "height": 360, "vcodec": "avc1", "acodec": "mp4a" },
            video("4k", 3840, 2160, "vp9"),
            video("vp9", 1920, 1080, "vp9"),
            video("avc", 1920, 1080, "avc1.640028"),
            sound("opus", "opus", 160, 10),
            sound("aac", "mp4a.40.2", 128, 10),
            sound("dubbed", "mp4a.40.2", 128, -1),
        ]});
        assert_eq!(ids(&said, Part::Whole), ["avc", "aac"]);
        assert_eq!(ids(&said, Part::Sound), ["aac"]);
        // An upright one is as large as it is wide.
        let upright = json!({ "formats": [
            video("720", 720, 1280, "avc1"),
            video("1080", 1080, 1920, "vp09"),
        ]});
        assert_eq!(ids(&upright, Part::Whole), ["1080"]);
        // A wide one is measured by its length too.
        let wide = json!({ "formats": [
            video("1920", 1920, 818, "avc1"), video("2048", 2048, 872, "vp9"),
        ]});
        assert_eq!(ids(&wide, Part::Whole), ["1920"]);
        // Only larger ones: the smallest. A mute clip has no second file.
        let large = json!({ "formats": [
            video("4k", 3840, 2160, "avc1"), video("2k", 2560, 1440, "avc1"),
        ]});
        assert_eq!(ids(&large, Part::Whole), ["2k"]);
        assert!(ids(&large, Part::Sound).is_empty());
        // Facebook does not say what is in its files.
        let untold = json!({ "formats": [
            { "format_id": "sd", "tbr": 1 }, { "format_id": "hd", "tbr": 2 },
        ]});
        assert_eq!(ids(&untold, Part::Whole), ["hd"]);
        assert!(ids(&json!({}), Part::Whole).is_empty());
    }

    #[test]
    fn a_line_says_how_much_of_both_files_has_come() {
        let files = [("0".to_owned(), 90.0), ("1".to_owned(), 10.0)];
        let line = |words: &str| share(&format!("{HAS_COME}{words}"), &files);
        assert!((line("0 50 100 NA").expect("a share") - 0.45).abs() < 1e-9);
        assert!((line("1 50 NA 100.0").expect("a share") - 0.95).abs() < 1e-9);
        assert_eq!(line("0 50 NA NA"), None);
        assert_eq!(share("[download] 50%", &files), None);
    }

    #[test]
    fn a_complaint_is_understood() {
        for (said, wanted) in [
            (
                "ERROR: [youtube] a: Private video. Sign in if you've been granted access",
                Trouble::Private,
            ),
            (
                "ERROR: [youtube] a: Sign in to confirm you\u{2019}re not a bot. Use --cookies",
                Trouble::SignIn,
            ),
            (
                "ERROR: [Instagram] a: Requested content is not available, rate-limit reached or login required",
                Trouble::SignIn,
            ),
            (
                "ERROR: [youtube] a: Unable to download API page: Failed to resolve 'www.youtube.com'",
                Trouble::Offline,
            ),
            (
                "ERROR: [youtube] a: Video unavailable. This video has been removed by the uploader",
                Trouble::Gone,
            ),
            (
                "ERROR: The uploader has not made this video available in your country",
                Trouble::Region,
            ),
            (
                "ERROR: [Instagram] a: There is no video in this post",
                Trouble::NoVideo,
            ),
            (
                "ERROR: Unsupported URL: https://www.facebook.com/x",
                Trouble::BadLink,
            ),
            ("WARNING: log in\nERROR: something new", Trouble::Failed),
            (
                "ERROR: [youtube] a: This video is unavailable",
                Trouble::Gone,
            ),
            ("", Trouble::Failed),
        ] {
            assert_eq!(reason(said), wanted, "{said}");
        }
    }

    #[test]
    fn a_clip_is_described_without_what_yt_dlp_made_up() {
        let said = json!({ "title": "Video by mira", "description": "\n Erste Zeile \nzweite",
            "channel": "mira.her", "duration": 41.6 });
        let clip = described(&said, "https://x", Site::Instagram);
        assert_eq!(
            (clip.title.as_str(), clip.owner.as_str()),
            ("Erste Zeile", "mira.her")
        );
        assert!((clip.seconds - 41.6).abs() < 1e-9);
        assert_eq!(described(&said, "", Site::Youtube).title, "Video by mira");
        assert_eq!(described(&json!({}), "", Site::Facebook).title, "");
    }

    #[test]
    fn a_long_recording_is_heard_to_its_end_and_nothing_is_cut() {
        let mut asked = Vec::new();
        let text = all_heard::<()>(1500.0, &mut |from, window| {
            asked.push((from, window));
            Ok(match asked.len() {
                1 => vec![(0.0, 590.0, " eins ".into()), (596.0, 600.0, "zw".into())],
                2 => vec![(0.0, 5.0, "zwei".into()), (5.0, 400.0, "drei".into())],
                _ => vec![(0.0, 9.0, "vier".into())],
            })
        });
        assert_eq!(text, Ok("eins zwei drei vier".to_owned()));
        assert_eq!(asked, [(0.0, 600.0), (596.0, 600.0), (1196.0, 304.0)]);
        // One that never pauses comes to an end as well.
        let mut count = 0;
        let _ = all_heard::<()>(3000.0, &mut |_, _| {
            count += 1;
            Ok(vec![(0.0, 600.0, "a".into())])
        });
        assert_eq!(count, 5);
        assert_eq!(all_heard(10.0, &mut |_, _| Err("no")), Err("no"));
    }

    /// A yt-dlp of our own: what it is given is written down, and it does as
    /// the real one does.
    #[cfg(unix)]
    fn pretend(folder: &Path, body: &str) -> Tools {
        use std::os::unix::fs::PermissionsExt;
        let reader = folder.join("reader");
        std::fs::write(&reader, format!("#!/bin/sh\n{body}")).expect("written");
        std::fs::set_permissions(&reader, std::fs::Permissions::from_mode(0o755)).expect("set");
        Tools {
            reader,
            runner: None,
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_link_is_one_word_and_a_list_gives_its_first_clip() {
        let dir = tempfile::tempdir().expect("a folder");
        let tools = pretend(
            dir.path(),
            "for word; do echo \"$word\" >> \"$0.words\"; done\n\
             echo '{\"entries\":[{\"id\":\"photo\"},{\"title\":\"t\",\"formats\":[]}]}'",
        );
        let link = "https://youtu.be/a;touch%20b&c=$(id)";
        let go = AtomicBool::new(false);
        let clip = look(&tools, link, Site::Youtube, &dir.path().join("one"), &go).expect("seen");
        assert_eq!(clip.title, "t");
        let words = std::fs::read_to_string(dir.path().join("reader.words")).expect("words");
        assert!(words.ends_with(&format!("\n--\n{link}\n")), "{words}");
        for wanted in ["--ignore-config", "--no-cookies", "--no-playlist"] {
            assert!(words.contains(wanted), "{wanted}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn stopping_ends_it_and_all_it_started() {
        let dir = tempfile::tempdir().expect("a folder");
        let mark = dir.path().join("late");
        let body = format!("(sleep 3; touch '{}') & sleep 30", mark.display());
        let tools = pretend(dir.path(), &body);
        let cancel = AtomicBool::new(false);
        let begun = Instant::now();
        let out = std::thread::scope(|scope| {
            let work = scope.spawn(|| ask(&tools, "https://x", dir.path(), &cancel));
            std::thread::sleep(Duration::from_millis(500));
            cancel.store(true, Ordering::Relaxed);
            work.join().expect("ended")
        });
        assert_eq!(out, Err(Trouble::Cancelled));
        assert!(begun.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_secs(3));
        assert!(!mark.exists(), "what it started went on");
    }

    #[cfg(unix)]
    #[test]
    fn the_files_are_brought_one_after_the_other() {
        let dir = tempfile::tempdir().expect("a folder");
        let said = json!({ "formats": [
            { "format_id": "v", "height": 720, "width": 1280, "vcodec": "avc1", "acodec": "none", "filesize": 75 },
            { "format_id": "a", "vcodec": "none", "acodec": "mp4a", "filesize": 25 },
        ]});
        std::fs::write(dir.path().join(SAID), said.to_string()).expect("written");
        let tools = pretend(
            dir.path(),
            "while [ $# -gt 0 ]; do [ \"$1\" = -P ] && place=$2; [ \"$1\" = -f ] && id=$2; \
             case \"$1\" in download:*) n=$(echo \"$1\" | cut -d' ' -f2);; esac; shift; done\n\
             mkdir -p \"$place\"; echo \"tarvelo-has-come $n 1 1 NA\"; echo $id > \"$place/clip.mp4\"",
        );
        let shares = std::sync::Mutex::new(Vec::new());
        let go = AtomicBool::new(false);
        let came = bring(
            &tools,
            &Clip::default(),
            Part::Whole,
            dir.path(),
            &go,
            &|share| {
                shares.lock().expect("held").push(share);
            },
        )
        .expect("came");
        let read = |path: &PathBuf| std::fs::read_to_string(path).expect("read");
        assert_eq!(came.iter().map(read).collect::<Vec<_>>(), ["v\n", "a\n"]);
        assert_eq!(*shares.lock().expect("held"), [0.75, 1.0]);
    }

    /// The whole way with a real link in `CONCAT_LINK`, the programs and
    /// the clip in the folder `CONCAT_LINK_FOLDER`.
    #[test]
    #[ignore = "needs a link and the internet"]
    fn a_real_clip_comes() {
        let link = std::env::var("CONCAT_LINK").expect("a link");
        let folder = PathBuf::from(std::env::var_os("CONCAT_LINK_FOLDER").expect("a folder"));
        let (link, site) = accepted(&link).expect("one of the three");
        let go = AtomicBool::new(false);
        let begun = Instant::now();
        let tools = tools(&folder.join("tools"), site, &go, &|_| ()).expect("the programs");
        println!("programs after {:.1?}", begun.elapsed());
        let place = folder.join("clip");
        let clip = look(&tools, &link, site, &place, &go).expect("seen");
        println!("{clip:?} after {:.1?}", begun.elapsed());
        let parts = bring(&tools, &clip, Part::Whole, &place, &go, &|_| ()).expect("came");
        println!("{parts:?} after {:.1?}", begun.elapsed());
        let ready = finish(&parts, &place, &go, &|_| ()).expect("made");
        println!("{ready:?} after {:.1?}", begun.elapsed());
    }
}
