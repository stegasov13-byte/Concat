// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The remote control: a page for the person's own phone, over HTTP.
//!
//! What the phone sees and may do is the [`Desk`]'s, which the window
//! implements; this is the door. It answers addresses of a home network and
//! of Tailscale's only, so a router that lets the port through to the
//! Internet lets nobody in. There is no encryption of its own: at home that
//! is the Wi-Fi's, away from home Tailscale's.
//!
//! A phone is let in by a code from the computer's screen, good for
//! [`CODE_LIFE`] and for one phone, and gets a key of its own, 128 bits. Of
//! the key only its fingerprint is kept here, so that the list of phones
//! opens nothing, and a phone taken off the list is out at its next
//! request. Wrong codes and keys wait longer each time, as at the socket.

use std::io::{Read, Seek, SeekFrom, Write as _};
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tiny_http::{Header, Method, Request, Response, Server};

use crate::throttle::{Peer, Throttle};
use crate::token;

/// Where the page is served. Fixed: it is in the icon on the phone.
pub const PORT: u16 = 7423;
/// How long a code lets a phone in.
pub const CODE_LIFE: Duration = Duration::from_secs(600);
/// Digits of a code: 64 bits.
const CODE_DIGITS: usize = 16;
/// Requests answered at once; a phone asks for a few.
const MOST_AT_ONCE: usize = 48;
/// The longest order, and the longest recording of speech.
const MOST_ORDER: u64 = 256 * 1024;
const MOST_SPEECH: u64 = 24 * 1024 * 1024;
/// The largest picture; the page makes them smaller than this.
const MOST_PICTURE: u64 = 12 * 1024 * 1024;
/// How many phones there can be.
const MOST_PHONES: usize = 12;
/// A phone heard of this lately is there now.
const HERE: u64 = 20;

/// What the phone controls. Called from several threads at once.
pub trait Desk: Send + Sync + 'static {
    /// Everything the page shows, as JSON.
    fn state(&self) -> Result<Value, String>;
    /// Does what the phone asks. What comes back is the page's.
    fn act(&self, order: Value) -> Result<Value, String>;
    /// Writes down what is said in the recording at `file`.
    fn hear(&self, file: &Path) -> Result<String, String>;
    /// Keeps the picture at `file`, a JPEG by its first bytes, and says what
    /// an order calls it by.
    fn photo(&self, file: &Path) -> Result<String, String>;
    /// The file behind a name the state gave; nothing for any other.
    fn file(&self, name: &str) -> Option<PathBuf>;
    /// A clip that is elsewhere, by a name the state gave: passed on as it
    /// comes, the part `range` asks for.
    fn relay(&self, name: &str, range: Option<&str>) -> Option<Relayed>;
}

/// A clip on its way through.
pub struct Relayed {
    /// The status it was answered with: all of it, or a part.
    pub status: u16,
    /// Which part, as the other side says it.
    pub part: Option<String>,
    /// How much is coming.
    pub length: Option<usize>,
    /// Its bytes.
    pub body: Box<dyn Read + Send>,
}

/// A phone that is let in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Phone {
    /// Its number, never used twice.
    pub id: u64,
    /// What it calls itself.
    pub name: String,
    /// The fingerprint of its key.
    key: String,
    /// When it was last heard of, in seconds since 1970.
    pub seen: u64,
}

impl Phone {
    /// Whether it is there now.
    pub fn here(&self) -> bool {
        now().saturating_sub(self.seen) < HERE
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Book {
    last: u64,
    phones: Vec<Phone>,
}

struct Shared {
    desk: Box<dyn Desk>,
    file: PathBuf,
    book: Mutex<Book>,
    code: Mutex<Option<(String, Instant)>>,
    throttle: Throttle,
    busy: AtomicUsize,
}

/// The page, served until this is dropped.
pub struct Remote {
    shared: Arc<Shared>,
    server: Arc<Server>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|held| held.into_inner())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn fingerprint(key: &str) -> String {
    Sha256::digest(key.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether `ip` is of a home network, of Tailscale's or this machine's own.
pub fn is_near(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || is_tailscale(ip)
        }
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(ip) => is_near(IpAddr::V4(ip)),
            None => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
        },
    }
}

/// Tailscale's addresses, 100.64.0.0/10.
fn is_tailscale(ip: Ipv4Addr) -> bool {
    let [first, second, ..] = ip.octets();
    first == 100 && (64..128).contains(&second)
}

/// The address this machine would be reached at from `other`. Nothing is
/// sent.
fn facing(other: Ipv4Addr) -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((other, 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

/// This machine's address at home.
pub fn home_address() -> Option<Ipv4Addr> {
    facing(Ipv4Addr::new(192, 0, 2, 1)).filter(|ip| is_near(IpAddr::V4(*ip)) && !is_tailscale(*ip))
}

/// This machine's address in the person's own Tailscale network, while
/// Tailscale is on.
pub fn away_address() -> Option<Ipv4Addr> {
    facing(Ipv4Addr::new(100, 100, 100, 100)).filter(|ip| is_tailscale(*ip))
}

impl Remote {
    /// Serves the page on `port`; the phones let in are kept in `file`.
    pub fn start(port: u16, file: PathBuf, desk: Box<dyn Desk>) -> Result<Remote, String> {
        let book = match std::fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|error| format!("{}: {error}", file.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Book::default(),
            Err(error) => return Err(format!("{}: {error}", file.display())),
        };
        let server = Server::http((Ipv4Addr::UNSPECIFIED, port))
            .map(Arc::new)
            .map_err(|error| format!("{port}: {error}"))?;
        let shared = Arc::new(Shared {
            desk,
            file,
            book: Mutex::new(book),
            code: Mutex::default(),
            throttle: Throttle::default(),
            busy: AtomicUsize::new(0),
        });
        let (door, behind) = (Arc::clone(&server), Arc::clone(&shared));
        std::thread::Builder::new()
            .name("concat phone".to_owned())
            .spawn(move || {
                for request in door.incoming_requests() {
                    serve(&behind, request);
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Remote { shared, server })
    }

    /// The port it is served on.
    pub fn port(&self) -> u16 {
        self.server.server_addr().to_ip().map_or(0, |ip| ip.port())
    }

    /// A new code, in the place of the last one.
    pub fn new_code(&self) -> Result<String, String> {
        let mut code = token::mint()?;
        code.truncate(CODE_DIGITS);
        *lock(&self.shared.code) = Some((code.clone(), Instant::now()));
        Ok(code)
    }

    /// The code that lets a phone in now, and for how long still.
    pub fn code(&self) -> Option<(String, Duration)> {
        let code = lock(&self.shared.code);
        let (code, since) = code.as_ref()?;
        let left = CODE_LIFE.checked_sub(since.elapsed())?;
        Some((code.clone(), left))
    }

    /// The phones that are let in.
    pub fn phones(&self) -> Vec<Phone> {
        lock(&self.shared.book).phones.clone()
    }

    /// Shuts the phone numbered `id` out.
    pub fn forget(&self, id: u64) -> Result<(), String> {
        self.shared
            .change(|book| book.phones.retain(|phone| phone.id != id))
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        // Nobody is let in by a thread that is still at work.
        *lock(&self.shared.code) = None;
        self.server.unblock();
    }
}

impl Shared {
    /// Changes the list of phones, on the disk first.
    fn change(&self, change: impl FnOnce(&mut Book)) -> Result<(), String> {
        let mut held = lock(&self.book);
        let mut book = held.clone();
        change(&mut book);
        let aside = self.file.with_extension("new");
        serde_json::to_vec_pretty(&book)
            .map_err(std::io::Error::other)
            .and_then(|text| {
                if let Some(folder) = self.file.parent() {
                    std::fs::create_dir_all(folder)?;
                }
                let mut file = private(&aside)?;
                file.write_all(&text)
            })
            .and_then(|()| std::fs::rename(&aside, &self.file))
            .map_err(|error| format!("{}: {error}", self.file.display()))?;
        *held = book;
        Ok(())
    }

    /// Whether `key` is a phone's; noted that it was there.
    fn knows(&self, key: &str) -> bool {
        let print = fingerprint(key);
        let mut book = lock(&self.book);
        let Some(phone) = book
            .phones
            .iter_mut()
            .find(|phone| token::matches(print.as_bytes(), phone.key.as_bytes()))
        else {
            return false;
        };
        phone.seen = now();
        true
    }

    /// Lets a phone in for `code`, once.
    fn pair(&self, code: &str, name: &str) -> Result<Option<String>, String> {
        let typed: String = code
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|digit| digit.to_ascii_lowercase())
            .collect();
        {
            let mut held = lock(&self.code);
            let right = held.as_ref().is_some_and(|(code, since)| {
                since.elapsed() < CODE_LIFE && token::matches(typed.as_bytes(), code.as_bytes())
            });
            if !right {
                return Ok(None);
            }
            *held = None;
        }
        let key = token::mint()?;
        let name: String = name
            .chars()
            .filter(|letter| !letter.is_control())
            .take(40)
            .collect();
        let print = fingerprint(&key);
        self.change(|book| {
            book.last += 1;
            book.phones.push(Phone {
                id: book.last,
                name: name.trim().to_owned(),
                key: print,
                seen: now(),
            });
            let over = book.phones.len().saturating_sub(MOST_PHONES);
            book.phones.drain(..over);
        })?;
        Ok(Some(key))
    }
}

/// A new file only this user can read.
fn private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

// ── one request ──

type Reply = Response<Box<dyn Read + Send>>;

fn header(name: &str, value: &str) -> Option<Header> {
    Header::from_bytes(name, value).ok()
}

fn reply(status: u16, kind: &str, body: Vec<u8>) -> Reply {
    let length = body.len();
    Response::new(
        status.into(),
        [("Content-Type", kind), ("Cache-Control", "no-store")]
            .into_iter()
            .filter_map(|(name, value)| header(name, value))
            .collect(),
        Box::new(std::io::Cursor::new(body)),
        Some(length),
        None,
    )
}

fn said(status: u16, body: &Value) -> Reply {
    reply(
        status,
        "application/json; charset=utf-8",
        body.to_string().into_bytes(),
    )
}

fn refused(status: u16, why: &str) -> Reply {
    said(status, &json!({ "error": why }))
}

/// Answers `request` on a thread of its own.
fn serve(shared: &Arc<Shared>, request: Request) {
    let peer = request.remote_addr().map(|address| address.ip());
    let Some(peer) = peer.filter(|ip| is_near(*ip)) else {
        // Not a word to anybody from outside.
        let _ = request.respond(reply(403, "text/plain", Vec::new()));
        return;
    };
    if shared.busy.fetch_add(1, Ordering::Relaxed) >= MOST_AT_ONCE {
        shared.busy.fetch_sub(1, Ordering::Relaxed);
        let _ = request.respond(refused(503, "busy"));
        return;
    }
    let behind = Arc::clone(shared);
    let spawned = std::thread::Builder::new()
        .name("concat phone call".to_owned())
        .spawn(move || {
            let mut request = request;
            let mut answer = answer(&behind, peer, &mut request);
            for (name, value) in [
                ("X-Content-Type-Options", "nosniff"),
                ("Referrer-Policy", "no-referrer"),
                (
                    "Content-Security-Policy",
                    "default-src 'self'; style-src 'self' 'unsafe-inline'; \
                     img-src 'self' data:; media-src 'self' blob:; \
                     frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
                ),
            ] {
                if let Some(header) = header(name, value) {
                    answer.add_header(header);
                }
            }
            // A phone that went away is no trouble of ours.
            let _ = request.respond(answer);
            behind.busy.fetch_sub(1, Ordering::Relaxed);
        });
    if spawned.is_err() {
        shared.busy.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The value of the header `name`, in small letters.
fn sent<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|header| header.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|header| header.value.as_str())
}

/// The key in the cookie.
fn carried(request: &Request) -> Option<String> {
    sent(request, "cookie")?
        .split(';')
        .find_map(|part| part.trim().strip_prefix("tarvelo="))
        .map(str::to_owned)
}

fn answer(shared: &Shared, peer: IpAddr, request: &mut Request) -> Reply {
    let url = request.url().to_owned();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let get = *request.method() == Method::Get;
    if get && let Some((kind, body)) = page(path) {
        return reply(200, kind, body.to_vec());
    }
    // Another page in the phone's browser cannot send this header here.
    if !get && (*request.method() != Method::Post || sent(request, "x-tarvelo").is_none()) {
        return refused(405, "no");
    }
    let key = carried(request);
    if path == "/manifest.json" {
        let known = key.filter(|key| shared.knows(key));
        return reply(
            200,
            "application/manifest+json",
            manifest(known).into_bytes(),
        );
    }

    let peer = Peer::Ip(peer);
    if let Some(wait) = shared.throttle.wait(peer) {
        return said(
            429,
            &json!({ "error": "wait", "seconds": wait.as_secs() + 1 }),
        );
    }
    match path {
        "/api/pair" | "/api/enter" if !get => {
            let order = match body(request) {
                Ok(order) => order,
                Err(why) => return refused(400, &why),
            };
            let text = |name: &str| order[name].as_str().unwrap_or_default();
            let key = if path == "/api/enter" {
                Ok(Some(text("key").to_owned()).filter(|key| shared.knows(key)))
            } else {
                shared.pair(text("code"), text("name"))
            };
            match key {
                Err(why) => refused(500, &why),
                Ok(None) => {
                    shared.throttle.failed(peer);
                    refused(401, "key")
                }
                Ok(Some(key)) => {
                    shared.throttle.succeeded(peer);
                    let mut answer = said(200, &json!({ "key": key }));
                    let cookie = format!(
                        "tarvelo={key}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Strict"
                    );
                    if let Some(header) = header("Set-Cookie", &cookie) {
                        answer.add_header(header);
                    }
                    answer
                }
            }
        }
        _ => {
            let Some(key) = key else {
                return refused(401, "key");
            };
            if !shared.knows(&key) {
                // One taken off the list asks on; it is no guesser.
                return refused(401, "key");
            }
            inside(shared, path, query, get, request)
        }
    }
}

/// What a phone that is let in asks for.
fn inside(shared: &Shared, path: &str, query: &str, get: bool, request: &mut Request) -> Reply {
    if get && path == "/api/state" {
        return match shared.desk.state() {
            Ok(state) => {
                let text = state.to_string();
                let version = &fingerprint(&text)[..16];
                if query.strip_prefix("v=") == Some(version) {
                    return said(200, &json!({ "same": true }));
                }
                let whole = format!("{{\"version\":\"{version}\",\"state\":{text}}}");
                reply(200, "application/json; charset=utf-8", whole.into_bytes())
            }
            Err(why) => refused(503, &why),
        };
    }
    if get && let Some(name) = path.strip_prefix("/file/") {
        return shared
            .desk
            .file(name)
            .and_then(|file| {
                let mut answer = file_of(&file, sent(request, "range"))?;
                // To be kept on the phone rather than looked at.
                if query == "save"
                    && let Some(header) = header("Content-Disposition", &kept_as(&file))
                {
                    answer.add_header(header);
                }
                Some(answer)
            })
            .unwrap_or_else(|| refused(404, "gone"));
    }
    if get && let Some(name) = path.strip_prefix("/clip/") {
        return match shared.desk.relay(name, sent(request, "range")) {
            Some(clip) => relayed(clip),
            None => refused(404, "gone"),
        };
    }
    if !get && path == "/api/do" {
        return match body(request).and_then(|order| shared.desk.act(order)) {
            Ok(done) => said(200, &done),
            Err(why) => refused(400, &why),
        };
    }
    if !get && path == "/api/hear" {
        return match hear(shared, request) {
            Ok(text) => said(200, &json!({ "text": text })),
            Err(why) => refused(400, &why),
        };
    }
    if !get && path == "/api/photo" {
        return match photo(shared, request) {
            Ok(name) => said(200, &json!({ "name": name })),
            Err(why) => refused(400, &why),
        };
    }
    refused(404, "no")
}

/// What a file is called on the phone: its own name, its letters written as
/// an address writes them.
fn kept_as(file: &Path) -> String {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let name: String = name
        .bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' => {
                char::from(byte).to_string()
            }
            byte => format!("%{byte:02X}"),
        })
        .collect();
    format!("attachment; filename*=UTF-8''{name}")
}

fn body(request: &mut Request) -> Result<Value, String> {
    let mut text = Vec::new();
    request
        .as_reader()
        .take(MOST_ORDER + 1)
        .read_to_end(&mut text)
        .map_err(|error| error.to_string())?;
    if text.len() as u64 > MOST_ORDER {
        return Err("too long".to_owned());
    }
    serde_json::from_slice(&text).map_err(|error| error.to_string())
}

/// Takes a recording in and has it written down.
fn hear(shared: &Shared, request: &mut Request) -> Result<String, String> {
    // Its name tells the decoder nothing; the file's own head does.
    take_in(request, "m4a", MOST_SPEECH, |file| shared.desk.hear(file))
}

/// Takes a picture in; what is none goes no further.
fn photo(shared: &Shared, request: &mut Request) -> Result<String, String> {
    take_in(request, "jpg", MOST_PICTURE, |file| {
        let mut head = [0; 3];
        std::fs::File::open(file)
            .and_then(|mut file| file.read_exact(&mut head))
            .map_err(|error| error.to_string())?;
        if head != [0xff, 0xd8, 0xff] {
            return Err("no picture".to_owned());
        }
        shared.desk.photo(file)
    })
}

/// Has `work` done with what the phone sends, no longer than `most`, in a
/// file of its own that is gone after it.
fn take_in(
    request: &mut Request,
    extension: &str,
    most: u64,
    work: impl FnOnce(&Path) -> Result<String, String>,
) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "tarvelo-phone-{}-{}.{extension}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let taken = private(&path)
        .and_then(|mut file| std::io::copy(&mut request.as_reader().take(most + 1), &mut file));
    let done = match taken {
        Ok(length) if length > most => Err("too long".to_owned()),
        Ok(_) => work(&path),
        Err(error) => Err(error.to_string()),
    };
    let _ = std::fs::remove_file(&path);
    done
}

/// The bytes `range` asks for of a file `length` long, first and last.
fn part(range: &str, length: u64) -> Option<(u64, u64)> {
    let (from, to) = range.strip_prefix("bytes=")?.split_once('-')?;
    let last = length.checked_sub(1)?;
    let (from, to) = match (from.parse::<u64>(), to.parse::<u64>()) {
        (Ok(from), Ok(to)) => (from, to.min(last)),
        (Ok(from), Err(_)) if to.is_empty() => (from, last),
        (Err(_), Ok(tail)) if from.is_empty() && tail > 0 => (length.saturating_sub(tail), last),
        _ => return None,
    };
    (from <= to).then_some((from, to))
}

/// A file, or the part of it that is asked for: a phone plays a clip in
/// parts.
fn file_of(path: &Path, range: Option<&str>) -> Option<Reply> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok().filter(|held| held.is_file())?.len();
    let extension = path
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase());
    let kind = match extension.as_deref() {
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("m4a") => "audio/mp4",
        Some("wav") => "audio/wav",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        _ => return None,
    };
    let (status, from, to) = match range.map(|range| part(range, length)) {
        None => (200, 0, length.saturating_sub(1)),
        Some(Some((from, to))) => (206, from, to),
        Some(None) => return Some(refused(416, "range")),
    };
    file.seek(SeekFrom::Start(from)).ok()?;
    let count = if length == 0 { 0 } else { to - from + 1 };
    let place = format!("bytes {from}-{to}/{length}");
    let mut headers = vec![
        ("Content-Type", kind),
        ("Accept-Ranges", "bytes"),
        // The name changes with the file.
        ("Cache-Control", "private, max-age=86400"),
    ];
    if status == 206 {
        headers.push(("Content-Range", &place));
    }
    Some(
        Response::new(
            status.into(),
            headers
                .into_iter()
                .filter_map(|(name, value)| header(name, value))
                .collect(),
            Box::new(file.take(count)) as Box<dyn Read + Send>,
            usize::try_from(count).ok(),
            None,
        )
        // In one piece, its length said: a phone wants to know it.
        .with_chunked_threshold(usize::MAX),
    )
}

/// A clip that is passed on. Always a clip, whatever the other side says it
/// is.
fn relayed(clip: Relayed) -> Reply {
    let part = clip.part.unwrap_or_default();
    Response::new(
        clip.status.into(),
        [
            ("Content-Type", "video/mp4"),
            ("Accept-Ranges", "bytes"),
            ("Content-Range", part.as_str()),
        ]
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .filter_map(|(name, value)| header(name, value))
        .collect(),
        clip.body,
        clip.length,
        None,
    )
    .with_chunked_threshold(usize::MAX)
}

/// The page's own files.
fn page(path: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match path {
        "/" => (
            "text/html; charset=utf-8",
            include_bytes!("../phone/index.html"),
        ),
        "/app.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../phone/app.js"),
        ),
        "/app.css" => (
            "text/css; charset=utf-8",
            include_bytes!("../phone/app.css"),
        ),
        "/sw.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../phone/sw.js"),
        ),
        "/icon.png" => ("image/png", include_bytes!("../phone/icon.png")),
        _ => return None,
    })
}

/// What the phone puts on its screen. An icon there may begin without what
/// the browser remembers, so it carries the key.
fn manifest(key: Option<String>) -> String {
    json!({
        "name": "Tarvelo Studio",
        "short_name": "Tarvelo",
        "start_url": key.map_or_else(|| "/".to_owned(), |key| format!("/#k={key}")),
        "display": "standalone",
        "background_color": "#0a0a0b",
        "theme_color": "#0a0a0b",
        "icons": [{ "src": "/icon.png", "sizes": "512x512", "type": "image/png" }],
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream;

    struct Table(PathBuf);

    impl Desk for Table {
        fn state(&self) -> Result<Value, String> {
            Ok(json!({ "step": 1 }))
        }
        fn act(&self, order: Value) -> Result<Value, String> {
            match order["do"].as_str() {
                Some("good") => Ok(json!({ "done": true })),
                _ => Err("unknown".to_owned()),
            }
        }
        fn hear(&self, file: &Path) -> Result<String, String> {
            std::fs::read_to_string(file).map_err(|error| error.to_string())
        }
        fn photo(&self, file: &Path) -> Result<String, String> {
            let length = std::fs::metadata(file).expect("a picture").len();
            Ok(length.to_string())
        }

        fn file(&self, name: &str) -> Option<PathBuf> {
            (name == "clip").then(|| self.0.clone())
        }
        fn relay(&self, name: &str, range: Option<&str>) -> Option<Relayed> {
            (name == "far").then(|| Relayed {
                status: 206,
                part: range.map(|_| "bytes 0-1/5".to_owned()),
                length: Some(2),
                body: Box::new(std::io::Cursor::new(b"ab".to_vec())),
            })
        }
    }

    fn remote(folder: &Path) -> Remote {
        let clip = folder.join("clip.mp4");
        std::fs::write(&clip, b"0123456789").expect("written");
        Remote::start(0, folder.join("phones.json"), Box::new(Table(clip))).expect("served")
    }

    /// The status, the head and the body of an answer.
    fn ask(remote: &Remote, method: &str, path: &str, head: &str, body: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", remote.port())).expect("connected");
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: mac\r\nConnection: close\r\n{head}\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .expect("sent");
        let mut text = Vec::new();
        stream.read_to_end(&mut text).expect("answered");
        let text = String::from_utf8_lossy(&text).into_owned();
        let status = text[9..12].parse().expect("a status");
        (status, text)
    }

    fn post(remote: &Remote, path: &str, cookie: &str, body: &str) -> (u16, String) {
        let head = format!("X-Tarvelo: 1\r\nCookie: a=b; tarvelo={cookie}\r\n");
        ask(remote, "POST", path, &head, body)
    }

    fn let_in(remote: &Remote) -> String {
        let code = remote.new_code().expect("a code");
        let typed = code.to_uppercase();
        let order = json!({ "code": typed, "name": "iPhone" }).to_string();
        let (status, text) = post(remote, "/api/pair", "", &order);
        assert_eq!(status, 200, "{text}");
        let body = text.split("\r\n\r\n").nth(1).expect("a body");
        let body: Value = serde_json::from_str(body).expect("JSON");
        body["key"].as_str().expect("a key").to_owned()
    }

    #[test]
    fn nobody_without_a_key_sees_or_does_anything() {
        let folder = tempfile::tempdir().expect("a folder");
        let remote = remote(folder.path());
        assert_eq!(ask(&remote, "GET", "/", "", "").0, 200, "the page itself");
        for path in ["/api/state", "/file/clip", "/anything"] {
            assert_eq!(ask(&remote, "GET", path, "", "").0, 401, "{path}");
        }
        assert_eq!(post(&remote, "/api/do", "wrong", r#"{"do":"good"}"#).0, 401);
        let (_, manifest) = ask(&remote, "GET", "/manifest.json", "", "");
        assert!(manifest.contains(r#""start_url":"/""#), "{manifest}");
    }

    #[test]
    fn a_code_lets_one_phone_in_once_and_it_can_be_shut_out() {
        let folder = tempfile::tempdir().expect("a folder");
        let remote = remote(folder.path());
        let order = r#"{"code":"","name":"x"}"#;
        assert_eq!(post(&remote, "/api/pair", "", order).0, 401, "no code yet");
        let code = remote.new_code().expect("a code");
        let order = json!({ "code": code, "name": "iPhone" }).to_string();
        assert_eq!(post(&remote, "/api/pair", "", &order).0, 200);
        assert_eq!(post(&remote, "/api/pair", "", &order).0, 401, "a second");
        assert_eq!(remote.phones().len(), 1);

        let key = let_in(&remote);
        let cookie = format!("Cookie: tarvelo={key}\r\n");
        let (status, state) = ask(&remote, "GET", "/api/state", &cookie, "");
        assert_eq!(status, 200);
        assert!(state.contains(r#""step":1"#), "{state}");
        // The key itself is nowhere on the disk.
        let kept = std::fs::read_to_string(folder.path().join("phones.json")).expect("kept");
        assert!(!kept.contains(&key));

        let phone = remote.phones().pop().expect("a phone");
        assert!(phone.here());
        remote.forget(phone.id).expect("forgotten");
        assert_eq!(ask(&remote, "GET", "/api/state", &cookie, "").0, 401);
    }

    #[test]
    fn the_phones_are_known_after_the_program_was_closed() {
        let folder = tempfile::tempdir().expect("a folder");
        let first = remote(folder.path());
        let key = let_in(&first);
        drop(first);
        let second = remote(folder.path());
        let order = json!({ "key": key }).to_string();
        let (status, text) = post(&second, "/api/enter", "", &order);
        assert_eq!(status, 200);
        assert!(text.contains("HttpOnly"), "{text}");
    }

    #[test]
    fn guessing_is_slowed_down() {
        let folder = tempfile::tempdir().expect("a folder");
        let remote = remote(folder.path());
        remote.new_code().expect("a code");
        let order = r#"{"code":"0000","name":"x"}"#;
        let last = (0..6)
            .map(|_| post(&remote, "/api/pair", "", order).0)
            .last();
        assert_eq!(last, Some(429));
    }

    #[test]
    fn an_order_needs_the_pages_own_header() {
        let folder = tempfile::tempdir().expect("a folder");
        let remote = remote(folder.path());
        let key = let_in(&remote);
        let cookie = format!("Cookie: tarvelo={key}\r\n");
        let order = r#"{"do":"good"}"#;
        assert_eq!(ask(&remote, "POST", "/api/do", &cookie, order).0, 405);
        assert_eq!(post(&remote, "/api/do", &key, order).0, 200);
        assert_eq!(post(&remote, "/api/do", &key, r#"{"do":"bad"}"#).0, 400);
        let (status, text) = post(&remote, "/api/hear", &key, "Hallo");
        assert_eq!((status, text.contains("Hallo")), (200, true));
    }

    #[test]
    fn a_picture_is_taken_and_nothing_else_is() {
        let folder = tempfile::tempdir().expect("a folder");
        let remote = remote(folder.path());
        let key = let_in(&remote);
        let (status, text) = post(&remote, "/api/photo", &key, "<html>");
        assert_eq!(status, 400, "{text}");
        assert_eq!(post(&remote, "/api/photo", "wrong", "x").0, 401);
        let mut stream = TcpStream::connect(("127.0.0.1", remote.port())).expect("connected");
        write!(
            stream,
            "POST /api/photo HTTP/1.1\r\nHost: mac\r\nConnection: close\r\nX-Tarvelo: 1\r\n\
             Cookie: tarvelo={key}\r\nContent-Length: 5\r\n\r\n"
        )
        .and_then(|()| stream.write_all(&[0xff, 0xd8, 0xff, 1, 2]))
        .expect("sent");
        let mut text = String::new();
        stream.read_to_string(&mut text).expect("answered");
        assert!(text.contains(r#"{"name":"5"}"#), "{text}");
    }

    #[test]
    fn a_film_is_kept_under_its_own_name() {
        let folder = tempfile::tempdir().expect("a folder");
        let remote = remote(folder.path());
        let head = format!("Cookie: tarvelo={}\r\n", let_in(&remote));
        let (status, text) = ask(&remote, "GET", "/file/clip?save", &head, "");
        assert_eq!(status, 200);
        assert!(
            text.contains("attachment; filename*=UTF-8''clip.mp4"),
            "{text}"
        );
        let (_, text) = ask(&remote, "GET", "/file/clip", &head, "");
        assert!(!text.contains("attachment"), "{text}");
        assert_eq!(
            kept_as(Path::new("/a/Mein \"Film\" 1.mp4")),
            "attachment; filename*=UTF-8''Mein%20%22Film%22%201.mp4"
        );
    }

    #[test]
    fn a_clip_is_given_in_parts_and_no_other_file_at_all() {
        let folder = tempfile::tempdir().expect("a folder");
        let remote = remote(folder.path());
        let key = let_in(&remote);
        let head = |range: &str| format!("Cookie: tarvelo={key}\r\nRange: {range}\r\n");
        let (status, text) = ask(&remote, "GET", "/file/clip", &head("bytes=2-4"), "");
        assert_eq!(status, 206);
        assert!(text.contains("Content-Range: bytes 2-4/10"), "{text}");
        assert!(text.ends_with("\r\n\r\n234"), "{text}");
        let (_, text) = ask(&remote, "GET", "/file/clip", &head("bytes=7-"), "");
        assert!(text.ends_with("789"), "{text}");
        assert_eq!(
            ask(&remote, "GET", "/file/clip", &head("bytes=20-"), "").0,
            416
        );
        let (status, text) = ask(&remote, "GET", "/clip/far", &head("bytes=0-1"), "");
        assert_eq!(status, 206);
        assert!(text.contains("Content-Range: bytes 0-1/5"), "{text}");
        assert!(text.ends_with("\r\n\r\nab"), "{text}");
        for other in [
            "/clip/clip",
            "/file/phones.json",
            "/file/../phones.json",
            "/file/",
        ] {
            assert_eq!(ask(&remote, "GET", other, &head("bytes=0-"), "").0, 404);
        }
    }

    #[test]
    fn only_the_home_network_and_tailscale_are_near() {
        for near in [
            "127.0.0.1",
            "192.168.1.20",
            "10.0.0.4",
            "172.20.10.2",
            "100.101.102.103",
            "::ffff:192.168.1.20",
            "fe80::1",
            "fd7a:115c:a1e0::1",
        ] {
            assert!(is_near(near.parse().expect("an address")), "{near}");
        }
        for far in ["8.8.8.8", "100.128.0.1", "172.32.0.1", "2001:db8::1"] {
            assert!(!is_near(far.parse().expect("an address")), "{far}");
        }
    }
}
