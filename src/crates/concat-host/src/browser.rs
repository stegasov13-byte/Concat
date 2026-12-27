// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! A browser of our own, for the sites that generate pictures and clips.
//!
//! The person signs in to a site themselves, in an ordinary window this
//! program does not drive ([`SignIn`]); what the site remembers stays in
//! the account's own folder, and no password passes through here. The window is the ordinary one, in sight all the
//! time, and stays open between jobs, since the sites are slow to load.
//!
//! It is Chrome, or one of its kin, driven over the pipe Chrome itself
//! offers for that (`--remote-debugging-pipe`): unlike the port, nothing
//! else on the computer can reach it. When this program ends, the pipe
//! closes and the browser with it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Why the browser did not do as told.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BrowserError {
    /// None on this computer.
    Missing,
    /// It would not start: why.
    Start(String),
    /// Its window was closed.
    Closed,
    /// It took too long to answer.
    Silent,
    /// The page's script failed: how.
    Script(String),
}

/// What is said back: the answers by the number of the call, and whether
/// the browser is gone.
#[derive(Default)]
struct Answers {
    held: HashMap<u64, Value>,
    gone: bool,
}

type Shared = Arc<(Mutex<Answers>, Condvar)>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|held| held.into_inner())
}

/// A running browser and the one page of it that is driven.
pub struct Browser {
    child: std::process::Child,
    writer: Arc<Mutex<std::fs::File>>,
    answers: Shared,
    next: u64,
    /// The page, as the browser names the talk with it.
    session: String,
    target: String,
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.post("Browser.close", &json!({}), false);
        // It writes its cookies on the way out: killed outright, a sign-in
        // of a minute ago would be lost.
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_secs(5) {
            if matches!(self.child.try_wait(), Ok(Some(_)) | Err(_)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The browsers looked for, the likeliest first.
#[cfg(target_os = "macos")]
fn find() -> Option<PathBuf> {
    let home = std::env::home_dir();
    let roots: Vec<PathBuf> = [Some(PathBuf::from("/Applications"))]
        .into_iter()
        .chain([home.as_ref().map(|home| home.join("Applications"))])
        .flatten()
        .collect();
    let named = |name: &str| format!("{name}.app/Contents/MacOS/{name}");
    for name in [
        "Google Chrome",
        "Microsoft Edge",
        "Brave Browser",
        "Chromium",
    ] {
        for root in &roots {
            let path = root.join(named(name));
            if path.is_file() {
                return Some(path);
            }
        }
    }
    // The one Playwright keeps, by version, the newest first.
    let kept = home?.join("Library/Caches/ms-playwright");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(kept)
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("chromium-"))
        })
        .collect();
    versions.sort();
    versions.iter().rev().find_map(|version| {
        ["chrome-mac-x64", "chrome-mac-arm64", "chrome-mac"]
            .iter()
            .flat_map(|folder| {
                ["Google Chrome for Testing", "Chromium"]
                    .map(|name| version.join(folder).join(named(name)))
            })
            .find(|path| path.is_file())
    })
}

#[cfg(all(unix, not(target_os = "macos")))]
fn find() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let folders: Vec<PathBuf> = std::env::split_paths(&path).collect();
    [
        "google-chrome",
        "google-chrome-stable",
        "chromium",
        "chromium-browser",
        "microsoft-edge",
        "brave-browser",
    ]
    .iter()
    .find_map(|name| {
        folders
            .iter()
            .map(|folder| folder.join(name))
            .find(|path| path.is_file())
    })
}

/// Starts `program` with the two ends it reads and writes the protocol on
/// as its descriptors 3 and 4, and returns ours.
#[cfg(unix)]
fn start(
    program: &Path,
    arguments: &[String],
) -> std::io::Result<(std::process::Child, std::fs::File, std::fs::File)> {
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;

    let (their_in, our_out) = std::io::pipe()?;
    let (our_in, their_out) = std::io::pipe()?;
    // Out of the way of 3 and 4 themselves, which either may have been
    // given: one laid over the other would cut it off.
    let aside = |fd: i32| -> std::io::Result<i32> {
        // SAFETY: duplicates a descriptor that is open here; the copy is
        // closed in this function.
        let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 10) };
        if copy < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(copy)
    };
    let read = aside(their_in.as_raw_fd())?;
    let write = aside(their_out.as_raw_fd())?;
    let mut command = std::process::Command::new(program);
    command
        .args(arguments)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // SAFETY: between fork and exec only dup2 is called, which is safe
    // there; both descriptors are open until spawn returns.
    unsafe {
        command.pre_exec(move || {
            if libc::dup2(read, 3) < 0 || libc::dup2(write, 4) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn();
    // SAFETY: the two copies made above, closed once.
    unsafe {
        libc::close(read);
        libc::close(write);
    }
    Ok((
        child?,
        std::fs::File::from(OwnedFd::from(our_in)),
        std::fs::File::from(OwnedFd::from(our_out)),
    ))
}

/// Reads what the browser says until it is gone.
#[cfg(unix)]
fn listen(from: std::fs::File, writer: &Mutex<std::fs::File>, answers: &Shared) {
    use std::io::{BufRead, BufReader, Write};

    let mut from = BufReader::new(from);
    let mut message = Vec::new();
    loop {
        message.clear();
        match from.read_until(0, &mut message) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        message.pop();
        let Ok(said) = serde_json::from_slice::<Value>(&message) else {
            continue;
        };
        if let Some(id) = said["id"].as_u64() {
            // Zero is nobody's question.
            if id != 0 {
                lock(&answers.0).held.insert(id, said);
                answers.1.notify_all();
            }
        } else if said["method"] == "Page.javascriptDialogOpening" {
            // "Leave this page?" would hold every call after it. Anything
            // else a page asks is not ours to agree to.
            let leave = said["params"]["type"] == "beforeunload";
            let reply = json!({
                "id": 0,
                "sessionId": said["sessionId"],
                "method": "Page.handleJavaScriptDialog",
                "params": { "accept": leave },
            });
            let mut bytes = reply.to_string().into_bytes();
            bytes.push(0);
            let _ = lock(writer).write_all(&bytes);
        }
    }
    lock(&answers.0).gone = true;
    answers.1.notify_all();
}

/// Makes the folder a sign-in is kept in: nobody else's to read.
#[cfg(unix)]
fn private(profile: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    std::fs::create_dir_all(profile)?;
    std::fs::set_permissions(profile, std::fs::Permissions::from_mode(0o700))
}

/// What a window on `profile` is started with, whether it is driven or not:
/// a cookie written by one is only read by the other when both keep their
/// secrets the same way.
fn arguments(profile: &Path) -> Vec<String> {
    vec![
        format!("--user-data-dir={}", profile.display()),
        "--no-first-run".to_owned(),
        "--no-default-browser-check".to_owned(),
        // No question about the keychain at every start.
        "--use-mock-keychain".to_owned(),
        "--password-store=basic".to_owned(),
    ]
}

/// An ordinary window for the person to sign in with, and nothing else:
/// this program has no hold on it at all. Google turns a sign-in away in a
/// window something else has the reins of, and that is its good right; what
/// is signed in here is there afterwards in the window that does the work,
/// which keeps the same profile.
pub struct SignIn {
    child: std::process::Child,
}

impl SignIn {
    /// Opens the window on `url`.
    #[cfg(unix)]
    pub fn open(profile: &Path, url: &str) -> Result<SignIn, BrowserError> {
        let program = find().ok_or(BrowserError::Missing)?;
        let failed = |error: std::io::Error| BrowserError::Start(error.to_string());
        private(profile).map_err(failed)?;
        let child = std::process::Command::new(program)
            .args(arguments(profile))
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(failed)?;
        Ok(SignIn { child })
    }

    /// Opens a window; there is no profile to share with it here yet.
    #[cfg(not(unix))]
    pub fn open(_: &Path, _: &str) -> Result<SignIn, BrowserError> {
        Err(BrowserError::Missing)
    }

    /// Whether the person has closed it.
    pub fn closed(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)) | Err(_))
    }
}

impl Drop for SignIn {
    /// Asks it to close as the person would, so that it writes down what
    /// was signed in to, and waits for that.
    fn drop(&mut self) {
        #[cfg(unix)]
        if !self.closed()
            && let Ok(id) = i32::try_from(self.child.id())
        {
            // SAFETY: a signal to our own child, which has not been waited
            // for, so the number is still its own.
            unsafe {
                libc::kill(id, libc::SIGTERM);
            }
        }
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_secs(10) {
            if self.closed() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Browser {
    /// Opens a window that keeps its cookies in `profile`, on `url`.
    #[cfg(unix)]
    pub fn open(profile: &Path, url: &str) -> Result<Browser, BrowserError> {
        let program = find().ok_or(BrowserError::Missing)?;
        let failed = |error: std::io::Error| BrowserError::Start(error.to_string());
        private(profile).map_err(failed)?;
        let mut arguments = arguments(profile);
        arguments.extend(
            [
                "--remote-debugging-pipe",
                // A page behind another window goes on working.
                "--disable-background-timer-throttling",
                "--disable-backgrounding-occluded-windows",
                "--disable-renderer-backgrounding",
                "--window-size=1440,900",
                url,
            ]
            .map(str::to_owned),
        );
        let (child, from, to) = start(&program, &arguments).map_err(failed)?;
        let answers: Shared = Arc::default();
        let writer = Arc::new(Mutex::new(to));
        {
            let (writer, answers) = (Arc::clone(&writer), Arc::clone(&answers));
            std::thread::Builder::new()
                .name("concat browser".to_owned())
                .spawn(move || listen(from, &writer, &answers))
                .map_err(failed)?;
        }
        let mut browser = Browser {
            child,
            writer,
            answers,
            next: 0,
            session: String::new(),
            target: String::new(),
        };
        let begun = Instant::now();
        loop {
            match browser.take_page() {
                Ok(true) => return Ok(browser),
                Err(BrowserError::Closed) => {
                    return Err(BrowserError::Start("already open".to_owned()));
                }
                _ if begun.elapsed() > Duration::from_secs(40) => {
                    return Err(BrowserError::Silent);
                }
                _ => std::thread::sleep(Duration::from_millis(300)),
            }
        }
    }

    /// Opens a window; there is no way to drive one here yet.
    #[cfg(not(unix))]
    pub fn open(_: &Path, _: &str) -> Result<Browser, BrowserError> {
        Err(BrowserError::Missing)
    }

    /// Takes hold of the first page there is.
    fn take_page(&mut self) -> Result<bool, BrowserError> {
        let patience = Duration::from_secs(10);
        let targets = self.call("Target.getTargets", json!({}), false, patience)?;
        let Some(target) = targets["targetInfos"].as_array().and_then(|targets| {
            targets
                .iter()
                .find(|target| {
                    target["type"] == "page"
                        && !target["url"]
                            .as_str()
                            .unwrap_or_default()
                            .starts_with("devtools:")
                })
                .and_then(|target| target["targetId"].as_str().map(str::to_owned))
        }) else {
            return Ok(false);
        };
        let attached = self.call(
            "Target.attachToTarget",
            json!({ "targetId": target, "flatten": true }),
            false,
            patience,
        )?;
        let Some(session) = attached["sessionId"].as_str() else {
            return Ok(false);
        };
        self.session = session.to_owned();
        self.target = target;
        self.call("Page.enable", json!({}), true, patience)?;
        // A page behind another window opens no menus and finishes no
        // animation unless it is told that it is looked at.
        self.call(
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": true }),
            true,
            patience,
        )?;
        Ok(true)
    }

    /// Whether its window is still there. A tab closed by hand is replaced
    /// by another of the window's.
    pub fn alive(&mut self) -> bool {
        if lock(&self.answers.0).gone {
            return false;
        }
        self.evaluate("1").is_ok() || matches!(self.take_page(), Ok(true))
    }

    fn post(&mut self, method: &str, params: &Value, page: bool) -> Result<u64, BrowserError> {
        use std::io::Write;

        self.next += 1;
        let mut message = json!({ "id": self.next, "method": method, "params": params });
        if page {
            message["sessionId"] = json!(self.session);
        }
        let mut bytes = message.to_string().into_bytes();
        bytes.push(0);
        lock(&self.writer)
            .write_all(&bytes)
            .map_err(|_| BrowserError::Closed)?;
        Ok(self.next)
    }

    fn call(
        &mut self,
        method: &str,
        params: Value,
        page: bool,
        patience: Duration,
    ) -> Result<Value, BrowserError> {
        let id = self.post(method, &params, page)?;
        let until = Instant::now() + patience;
        let mut answers = lock(&self.answers.0);
        let mut said = loop {
            if let Some(said) = answers.held.remove(&id) {
                break said;
            }
            if answers.gone {
                return Err(BrowserError::Closed);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(BrowserError::Silent);
            }
            answers = self
                .answers
                .1
                .wait_timeout(answers, left)
                .unwrap_or_else(|held| held.into_inner())
                .0;
        };
        if let Some(error) = said["error"]["message"].as_str() {
            // The page this talked to is gone, the window may not be.
            return Err(BrowserError::Script(error.to_owned()));
        }
        Ok(said["result"].take())
    }

    /// Goes to `url`; what is there is read afterwards.
    pub fn go(&mut self, url: &str) -> Result<(), BrowserError> {
        let went = self.call(
            "Page.navigate",
            json!({ "url": url }),
            true,
            Duration::from_secs(120),
        )?;
        match went["errorText"].as_str() {
            Some(error) if error != "net::ERR_ABORTED" => {
                Err(BrowserError::Script(error.to_owned()))
            }
            _ => Ok(()),
        }
    }

    /// Brings the window to the front, for the person.
    pub fn show(&mut self) -> Result<(), BrowserError> {
        self.call(
            "Target.activateTarget",
            json!({ "targetId": self.target }),
            false,
            Duration::from_secs(10),
        )
        .map(drop)
    }

    /// Runs `script` in the page and returns what it came to, a promise
    /// awaited.
    pub fn evaluate(&mut self, script: &str) -> Result<Value, BrowserError> {
        let mut said = self.call(
            "Runtime.evaluate",
            json!({
                "expression": script,
                "returnByValue": true,
                "awaitPromise": true,
                "userGesture": true,
            }),
            true,
            Duration::from_secs(90),
        )?;
        if said["exceptionDetails"].is_object() {
            let why = said["exceptionDetails"]["exception"]["description"]
                .as_str()
                .or(said["exceptionDetails"]["text"].as_str())
                .unwrap_or("?");
            return Err(BrowserError::Script(why.chars().take(300).collect()));
        }
        Ok(said["result"]["value"].take())
    }

    fn mouse(&mut self, kind: &str, x: f64, y: f64, pressed: bool) -> Result<(), BrowserError> {
        self.call(
            "Input.dispatchMouseEvent",
            json!({
                "type": kind,
                "x": x,
                "y": y,
                "button": if pressed { "left" } else { "none" },
                "clickCount": u8::from(pressed),
            }),
            true,
            Duration::from_secs(20),
        )
        .map(drop)
    }

    /// Moves the pointer there.
    pub fn hover(&mut self, x: f64, y: f64) -> Result<(), BrowserError> {
        self.mouse("mouseMoved", x, y, false)
    }

    /// Presses there, as the mouse does.
    pub fn click(&mut self, x: f64, y: f64) -> Result<(), BrowserError> {
        self.hover(x, y)?;
        self.mouse("mousePressed", x, y, true)?;
        self.mouse("mouseReleased", x, y, true)
    }

    /// Presses a key that writes nothing: Escape, Tab.
    pub fn key(&mut self, key: &str, code: u32) -> Result<(), BrowserError> {
        for kind in ["rawKeyDown", "keyUp"] {
            self.call(
                "Input.dispatchKeyEvent",
                json!({
                    "type": kind,
                    "key": key,
                    "code": key,
                    "windowsVirtualKeyCode": code,
                }),
                true,
                Duration::from_secs(20),
            )?;
        }
        Ok(())
    }

    /// Types `text` where the caret is.
    pub fn insert(&mut self, text: &str) -> Result<(), BrowserError> {
        self.call(
            "Input.insertText",
            json!({ "text": text }),
            true,
            Duration::from_secs(20),
        )
        .map(drop)
    }

    /// Has what the page downloads put in `folder`.
    pub fn download_to(&mut self, folder: &Path) -> Result<(), BrowserError> {
        self.call(
            "Browser.setDownloadBehavior",
            json!({ "behavior": "allow", "downloadPath": folder.to_string_lossy() }),
            false,
            Duration::from_secs(20),
        )
        .map(drop)
    }
}
