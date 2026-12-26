// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Dreamina, worked through its own page: a clip or a picture asked for,
//! waited for and fetched.
//!
//! Everything asked is read back from the page before anything is sent -
//! the model, the shape, the length, every file, the prompt word for word -
//! and the price last. A free order goes out only when the page says both
//! zero and unlimited; a paid one only up to the credits it was given. The
//! look at the price and the press are one step inside the page (`send` in
//! dreamina.js), so the price cannot change between them. A window asking
//! for money is never agreed to.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::browser::{Browser, BrowserError};

const PAGE: &str = include_str!("dreamina.js");
const SITE: &str = "https://dreamina.capcut.com/ai-tool";

/// The networks that make clips, by the names the site gives them.
pub const VIDEO_MODELS: &[&str] = &[
    "HappyWan",
    "Dreamina Seedance 2.6",
    "Dreamina Seedance 2.6 Flash",
    "Dreamina Seedance 2.5",
    "Dreamina Seedance 2.5 Flash",
    "Dreamina Seedance 2.5 Draft",
];

/// The networks that make pictures.
pub const IMAGE_MODELS: &[&str] = &["Seedream 5.5", "Nano Banana 3"];

/// How long the slow site is given for a page, or for the files.
const PAGE_PATIENCE: Duration = Duration::from_secs(240);
const STEP_PATIENCE: Duration = Duration::from_secs(20);

/// What is made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Made {
    /// A clip.
    #[default]
    Video,
    /// Pictures.
    Image,
}

/// One thing to have made.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Order {
    /// A clip or pictures.
    pub made: Made,
    /// The network, as the site names it.
    pub model: String,
    /// The prompt, word for word.
    pub prompt: String,
    /// "9:16".
    pub ratio: String,
    /// "480P", or "2K" for a picture.
    pub resolution: String,
    /// A clip's length in seconds.
    #[serde(default)]
    pub duration: u32,
    /// How many pictures.
    #[serde(default)]
    pub count: u32,
    /// The pictures it is made from, in the prompt's order.
    #[serde(default)]
    pub images: Vec<PathBuf>,
    /// The voices, in the prompt's order.
    #[serde(default)]
    pub sounds: Vec<PathBuf>,
    /// The most credits it may cost in all; zero is free only.
    #[serde(default)]
    pub limit: u32,
}

/// What of an order the page did not take over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Wrong {
    /// Another network.
    Model,
    /// Another shape or resolution.
    Shape,
    /// Another length, or another number of pictures.
    Amount,
    /// Not every picture arrived.
    Images,
    /// Not every sound arrived.
    Sounds,
    /// The prompt is not the same word for word.
    Prompt,
}

/// Why an order came to nothing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SiteError {
    /// The browser.
    Browser(BrowserError),
    /// Nobody is signed in to this account.
    SignedOut,
    /// The page never got there: the step.
    Stuck(String),
    /// The site has no such choice for this network: which.
    NoOption(String),
    /// The page does not hold what was asked.
    Wrong(Wrong),
    /// It costs more than the order may: how much, and the most.
    Costs(u32, u32),
    /// The page did not say what it costs.
    NoPrice,
    /// The site asked for money after all. Nothing was agreed to.
    AskedToPay,
    /// The site turned it down: its word for it.
    Rejected(String),
    /// Nothing came within the hours it was given.
    Never,
    /// A file: which, and why.
    File(String),
    /// What came does not open: why.
    Damaged(String),
    /// The person stopped it.
    Cancelled,
}

impl From<BrowserError> for SiteError {
    fn from(error: BrowserError) -> SiteError {
        SiteError::Browser(error)
    }
}

impl SiteError {
    /// Whether the next order would fail the same way: then the queue
    /// waits for the person instead of failing one after another.
    pub fn stops_all(&self) -> bool {
        matches!(
            self,
            SiteError::Browser(
                BrowserError::Missing | BrowserError::Start(_) | BrowserError::Closed
            ) | SiteError::SignedOut
                | SiteError::Cancelled
        )
    }
}

/// The page as it stands; see `state` in dreamina.js.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Page {
    kind: String,
    parts: Vec<String>,
    price: Option<u32>,
    free: bool,
    unlimited: Option<bool>,
    balance: Option<u32>,
    signed_out: bool,
    images: usize,
    sounds: usize,
    items: usize,
    listed: bool,
    loading: bool,
    prompt: bool,
    available: bool,
    paid: bool,
    queued: bool,
    failed: String,
    served: u32,
    url: String,
}

/// An order that went out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    /// The credits it took.
    pub cost: u32,
    /// The page it can be watched on.
    pub page: String,
}

/// Something in the site's library.
#[derive(Clone, Debug, Deserialize)]
struct Tile {
    id: String,
    source: String,
    seconds: Option<u32>,
}

/// Dreamina in a browser, and what stops the wait on it.
pub struct Dreamina<'a> {
    browser: &'a mut Browser,
    cancel: &'a AtomicBool,
}

/// What `order` differs in from what the page holds.
fn differs(order: &Order, page: &Page) -> Option<Wrong> {
    let has = |part: &str| page.parts.iter().any(|held| held == part);
    if !has(&order.model) {
        return Some(Wrong::Model);
    }
    if !has(&order.ratio) || !has(&order.resolution) {
        return Some(Wrong::Shape);
    }
    let amount = match order.made {
        Made::Video => {
            has(&format!("{}s", order.duration))
                && !page
                    .parts
                    .iter()
                    .any(|part| counted(part, "Video").is_some_and(|count| count > 1))
        }
        Made::Image => page
            .parts
            .iter()
            .any(|part| counted(part, "Bild").or(counted(part, "Image")) == Some(order.count)),
    };
    if !amount {
        return Some(Wrong::Amount);
    }
    if page.images != order.images.len() {
        return Some(Wrong::Images);
    }
    if page.sounds != order.sounds.len() {
        return Some(Wrong::Sounds);
    }
    (!page.prompt).then_some(Wrong::Prompt)
}

/// The number in "3 Bilder", for the word "Bild".
fn counted(part: &str, word: &str) -> Option<u32> {
    let (number, rest) = part.split_once(' ')?;
    rest.starts_with(word).then(|| number.parse().ok())?
}

/// Which of `tiles`, the newest first, came after those `known`.
fn fresh<'t>(tiles: &'t [Tile], known: &[String]) -> &'t [Tile] {
    let end = tiles
        .iter()
        .position(|tile| known.contains(&tile.id))
        .unwrap_or(tiles.len());
    &tiles[..end]
}

/// The site's name for a file's kind.
fn mime(path: &Path) -> &'static str {
    match path
        .extension()
        .map(|extension| extension.to_string_lossy().to_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("wav") => "audio/wav",
        _ => "audio/mpeg",
    }
}

impl<'a> Dreamina<'a> {
    /// Dreamina in `browser`, given up when `cancel` is raised.
    pub fn new(browser: &'a mut Browser, cancel: &'a AtomicBool) -> Dreamina<'a> {
        Dreamina { browser, cancel }
    }

    /// The address its browser opens on.
    pub fn home() -> String {
        format!("{SITE}/generate?type=video")
    }

    fn pause(&self, length: Duration) -> Result<(), SiteError> {
        let until = Instant::now() + length;
        while Instant::now() < until {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(SiteError::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(100).min(length));
        }
        Ok(())
    }

    /// Runs one of the page's own functions; put into the page first when
    /// it was loaded anew.
    fn ask(&mut self, call: &str) -> Result<Value, SiteError> {
        Ok(self.browser.evaluate(&format!(
            "(window.__tarvelo || {PAGE}, window.__tarvelo.{call})"
        ))?)
    }

    fn page(&mut self, prompt: &str) -> Result<Page, SiteError> {
        let state = self.ask(&format!("state({})", json!(prompt)))?;
        serde_json::from_value(state)
            .map_err(|error| SiteError::Browser(BrowserError::Script(error.to_string())))
    }

    /// Waits until the page is as `there` wants it.
    fn until(
        &mut self,
        step: &'static str,
        patience: Duration,
        prompt: &str,
        there: impl Fn(&Page) -> bool,
    ) -> Result<Page, SiteError> {
        let begun = Instant::now();
        loop {
            match self.page(prompt) {
                Ok(page) if there(&page) => return Ok(page),
                // A page on its way to the next has nothing to read.
                Ok(_) | Err(SiteError::Browser(BrowserError::Script(_))) => {}
                Err(error) => return Err(error),
            }
            if begun.elapsed() > patience {
                return Err(SiteError::Stuck(step.to_owned()));
            }
            self.pause(Duration::from_millis(700))?;
        }
    }

    fn spot(&mut self, what: &str, name: &str) -> Result<Option<(f64, f64)>, SiteError> {
        let spot = self.ask(&format!("spot({}, {})", json!(what), json!(name)))?;
        Ok(spot["x"].as_f64().zip(spot["y"].as_f64()))
    }

    /// Presses on something once it is there.
    fn press(&mut self, what: &'static str, name: &str) -> Result<(), SiteError> {
        let begun = Instant::now();
        loop {
            if self.spot(what, name)?.is_some() {
                // Where it is once it has stopped moving.
                self.pause(Duration::from_millis(350))?;
                if let Some((x, y)) = self.spot(what, name)? {
                    self.browser.click(x, y)?;
                    return self.pause(Duration::from_millis(700));
                }
            }
            if begun.elapsed() > STEP_PATIENCE {
                return Err(match what {
                    "option" | "model-name" => SiteError::NoOption(name.to_owned()),
                    _ => SiteError::Stuck(what.to_owned()),
                });
            }
            self.pause(Duration::from_millis(400))?;
        }
    }

    fn escape(&mut self) -> Result<(), SiteError> {
        self.browser.key("Escape", 27)?;
        self.pause(Duration::from_millis(500))
    }

    /// Opens the page that makes `made`, and waits until it can be worked.
    fn open(&mut self, made: Made) -> Result<Page, SiteError> {
        let kind = match made {
            Made::Video => "video",
            Made::Image => "image",
        };
        self.browser.go(&format!("{SITE}/generate?type={kind}"))?;
        let begun = Instant::now();
        loop {
            match self.page("") {
                Ok(page) if page.kind == kind && page.parts.len() > 3 && page.price.is_some() => {
                    // It puts its own last choices in a moment later.
                    self.pause(Duration::from_millis(2500))?;
                    return self.page("");
                }
                Ok(page) if page.signed_out && begun.elapsed() > Duration::from_secs(20) => {
                    return Err(SiteError::SignedOut);
                }
                Ok(_) | Err(SiteError::Browser(BrowserError::Script(_))) => {}
                Err(error) => return Err(error),
            }
            if begun.elapsed() > PAGE_PATIENCE {
                return Err(SiteError::Stuck("page".to_owned()));
            }
            self.pause(Duration::from_secs(1))?;
        }
    }

    /// The credits of the account signed in.
    pub fn balance(&mut self) -> Result<Option<u32>, SiteError> {
        Ok(self.open(Made::Video)?.balance)
    }

    /// Fills the page with `order` and reads it back. Nothing is sent.
    fn prepare(&mut self, order: &Order) -> Result<Page, SiteError> {
        let page = self.open(order.made)?;
        let mut left = page.items;
        while left > 0 {
            // All at once from their list, or, a few, one by one: the
            // cross is there once the pointer is on the pile.
            if let Some((x, y)) = self.spot("references", "")? {
                self.browser.hover(x, y)?;
                self.pause(Duration::from_millis(700))?;
            }
            self.press("remove", "")?;
            left = self
                .until("remove", STEP_PATIENCE, "", |page| page.items < left)?
                .items;
        }
        self.choose_model(&order.model)?;
        self.choose_shape(order)?;
        match order.made {
            Made::Video => self.choose_length(order.duration)?,
            Made::Image => self.choose_count(order.count)?,
        }
        self.attach(order)?;
        self.ask(&format!("write({})", json!(order.prompt)))?;
        self.until("prompt", STEP_PATIENCE, &order.prompt, |page| page.prompt)?;
        // Free is taken wherever the site has it, whatever the order may
        // cost.
        if self.page("")?.unlimited == Some(false) {
            self.press("unlimited", "")?;
            self.pause(Duration::from_secs(2))?;
            if self.page("")?.unlimited == Some(false) {
                self.escape()?;
            }
        }
        // The price is fetched anew after every change; the last one is of
        // the order as it stands.
        self.pause(Duration::from_millis(1500))?;
        let page = match self.until("price", STEP_PATIENCE, &order.prompt, |page| {
            page.price.is_some() && page.available
        }) {
            Ok(page) => page,
            Err(SiteError::Stuck(_)) => self.page(&order.prompt)?,
            Err(error) => return Err(error),
        };
        match differs(order, &page) {
            Some(wrong) => Err(SiteError::Wrong(wrong)),
            None => Ok(page),
        }
    }

    fn choose_model(&mut self, model: &str) -> Result<(), SiteError> {
        let holds = |page: &Page| page.parts.iter().any(|part| part == model);
        if holds(&self.page("")?) {
            return Ok(());
        }
        self.press("model", "")?;
        self.press("model-name", model)?;
        self.until("model", STEP_PATIENCE, "", holds)?;
        // Its other choices follow the network.
        self.pause(Duration::from_millis(1500))
    }

    fn choose_shape(&mut self, order: &Order) -> Result<(), SiteError> {
        let holds = |page: &Page| {
            [&order.ratio, &order.resolution]
                .iter()
                .all(|wanted| page.parts.iter().any(|part| part == *wanted))
        };
        if holds(&self.page("")?) {
            return Ok(());
        }
        self.press("format", "")?;
        self.press("option", &order.ratio)?;
        self.press("option", &order.resolution)?;
        self.escape()?;
        self.until("format", STEP_PATIENCE, "", holds).map(drop)
    }

    fn choose_length(&mut self, seconds: u32) -> Result<(), SiteError> {
        let wanted = format!("{seconds}s");
        let holds = |page: &Page| page.parts.contains(&wanted);
        if holds(&self.page("")?) {
            return Ok(());
        }
        self.press("length", "")?;
        self.press("length-field", "")?;
        let range = self.ask("range()")?;
        if let (Some(least), Some(most)) = (range[0].as_u64(), range[1].as_u64())
            && !(least..=most).contains(&u64::from(seconds))
        {
            self.escape()?;
            return Err(SiteError::NoOption(format!("{seconds} s ({least}-{most})")));
        }
        self.browser.insert(&seconds.to_string())?;
        self.browser.key("Tab", 9)?;
        self.escape()?;
        self.until("length", STEP_PATIENCE, "", holds).map(drop)
    }

    fn choose_count(&mut self, count: u32) -> Result<(), SiteError> {
        let holds = |page: &Page| {
            page.parts
                .iter()
                .any(|part| counted(part, "Bild").or(counted(part, "Image")) == Some(count))
        };
        if holds(&self.page("")?) {
            return Ok(());
        }
        self.press("count", "")?;
        self.press("option", &count.to_string())?;
        self.escape()?;
        self.until("count", STEP_PATIENCE, "", holds).map(drop)
    }

    /// Unfolds the pile of files, which is what counts them by kind.
    fn open_references(&mut self) -> Result<(), SiteError> {
        for _ in 0..2 {
            if self.page("")?.listed {
                return Ok(());
            }
            if let Some((x, y)) = self.spot("references", "")? {
                self.browser.hover(x, y)?;
                self.pause(Duration::from_millis(900))?;
            }
            if let Some((x, y)) = self.spot("references", "")? {
                self.browser.click(x, y)?;
            }
            self.pause(Duration::from_millis(1200))?;
            if !self.page("")?.listed {
                // A few files have no list, and that opened one of them.
                self.escape()?;
            }
        }
        Ok(())
    }

    fn attach(&mut self, order: &Order) -> Result<(), SiteError> {
        let files: Vec<&PathBuf> = order.images.iter().chain(&order.sounds).collect();
        if files.is_empty() {
            return Ok(());
        }
        for file in &files {
            let bytes = std::fs::read(file)
                .map_err(|error| SiteError::File(format!("{}: {error}", file.display())))?;
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            // By the piece: a message to the browser has its limit, and a
            // multiple of three bytes ends no piece in the middle of one.
            for (index, piece) in bytes.chunks(3 << 20).enumerate() {
                let piece = base64::engine::general_purpose::STANDARD.encode(piece);
                self.ask(&format!(
                    "file({}, {}, {}, {})",
                    json!(name),
                    json!(mime(file)),
                    json!(piece),
                    index == 0
                ))?;
            }
        }
        self.ask("offer()")?;
        self.press("upload", "")?;
        self.until("upload", STEP_PATIENCE, "", |page| page.served > 0)?;
        let begun = Instant::now();
        loop {
            self.pause(Duration::from_secs(2))?;
            let page = self.page("")?;
            let all = page.images == order.images.len() && page.sounds == order.sounds.len();
            if all && !page.loading {
                return Ok(());
            }
            if !all {
                self.open_references()?;
            }
            if begun.elapsed() > PAGE_PATIENCE {
                return Err(SiteError::Wrong(if page.images == order.images.len() {
                    Wrong::Sounds
                } else {
                    Wrong::Images
                }));
            }
        }
    }

    /// Fills the page with `order` and says what it would cost, sending
    /// nothing.
    pub fn quote(&mut self, order: &Order) -> Result<u32, SiteError> {
        let page = self.prepare(order)?;
        let price = page.price.ok_or(SiteError::NoPrice)?;
        Ok(price * order.count.max(1))
    }

    /// Sends `order`, once. `mark` is told what the library held before,
    /// just before the press: from then on it counts as sent, whatever
    /// happens, so that no crash can send it twice. When it cannot note
    /// that, it says so and nothing is sent.
    pub fn send(
        &mut self,
        order: &Order,
        mark: &mut dyn FnMut(Option<Vec<String>>) -> bool,
    ) -> Result<Sent, SiteError> {
        // The library first: going there afterwards would empty the page.
        let known: Vec<String> = self
            .library(order.made)?
            .into_iter()
            .map(|tile| tile.id)
            .collect();
        let page = self.prepare(order)?;
        let times = order.count.max(1);
        let price = page.price.ok_or(SiteError::NoPrice)? * times;
        if price > order.limit || (order.limit == 0 && !page.free) {
            return Err(SiteError::Costs(price, order.limit));
        }
        if page.paid {
            return Err(SiteError::AskedToPay);
        }
        if !page.available {
            return Err(SiteError::Stuck("send".to_owned()));
        }
        if !mark(Some(known)) {
            return Err(SiteError::Cancelled);
        }
        let sent = self.ask(&format!("send({}, {times})", order.limit))?;
        if sent["sent"] != true {
            mark(None);
            return Err(match sent["cost"].as_u64() {
                Some(cost) => SiteError::Costs(cost as u32 * times, order.limit),
                None => SiteError::NoPrice,
            });
        }
        let begun = Instant::now();
        let mut watched = String::new();
        while begun.elapsed() < Duration::from_secs(120) {
            self.pause(Duration::from_secs(2))?;
            // Pressed is pressed: a page that does not answer for a moment
            // does not make it unsent.
            let Ok(page) = self.page("") else { continue };
            if page.paid {
                mark(None);
                return Err(SiteError::AskedToPay);
            }
            watched = page.url;
            if page.queued {
                break;
            }
        }
        // Not seen queued is not known unsent: the library will tell.
        Ok(Sent {
            cost: price,
            page: watched,
        })
    }

    /// What the library holds, the newest first.
    fn library(&mut self, made: Made) -> Result<Vec<Tile>, SiteError> {
        let (tab, list) = match made {
            Made::Video => ("videos", "videos()"),
            Made::Image => ("images", "images()"),
        };
        self.browser.go(&format!("{SITE}/asset"))?;
        let begun = Instant::now();
        while self.spot(tab, "").unwrap_or(None).is_none() {
            if begun.elapsed() > PAGE_PATIENCE {
                return Err(SiteError::Stuck("library".to_owned()));
            }
            self.pause(Duration::from_secs(1))?;
        }
        self.press(tab, "")?;
        let begun = Instant::now();
        loop {
            self.pause(Duration::from_secs(3))?;
            let tiles: Vec<Tile> = serde_json::from_value(self.ask(list)?).unwrap_or_default();
            // An account that never made one has an empty library, and the
            // site is given its time to say otherwise.
            if !tiles.is_empty() || begun.elapsed() > Duration::from_secs(45) {
                return Ok(tiles);
            }
        }
    }

    /// Waits for what `order` made: the library is looked into until more
    /// is there than `known`. `waited` is how long it has been out already.
    pub fn collect(
        &mut self,
        order: &Order,
        known: &[String],
        watched: &str,
        waited: Duration,
        folder: &Path,
        name: &str,
    ) -> Result<Vec<PathBuf>, SiteError> {
        const PATIENCE: Duration = Duration::from_secs(6 * 3600);
        let begun = Instant::now();
        let mut round = 0_u32;
        loop {
            // What the site says of it is on the page it was sent from,
            // and going there each time would only wear it out.
            round += 1;
            if round.is_multiple_of(6) && watched.starts_with(SITE) {
                self.browser.go(watched)?;
                self.pause(Duration::from_secs(12))?;
                if let Ok(page) = self.page("")
                    && !page.failed.is_empty()
                    && !page.queued
                {
                    return Err(SiteError::Rejected(page.failed));
                }
            }
            match self.library(order.made) {
                Ok(tiles) => {
                    let fresh = fresh(&tiles, known);
                    match order.made {
                        Made::Video => {
                            // The earliest of its length is this one's: one
                            // is out at a time.
                            let ours = fresh.iter().rev().find(|tile| {
                                tile.seconds
                                    .is_some_and(|seconds| seconds.abs_diff(order.duration) <= 1)
                            });
                            if let Some(tile) = ours {
                                let source = self.video_source(tile)?;
                                if !source.is_empty() {
                                    return self
                                        .fetch(&source, folder, name, "mp4")
                                        .map(|file| vec![file]);
                                }
                            }
                        }
                        Made::Image => {
                            let count = order.count.max(1) as usize;
                            if fresh.len() >= count {
                                let ids: Vec<String> = fresh[fresh.len() - count..]
                                    .iter()
                                    .map(|tile| tile.id.clone())
                                    .collect();
                                return self.fetch_images(&ids, folder, name);
                            }
                        }
                    }
                }
                Err(error) if error.stops_all() => return Err(error),
                // The network gone for a while does not lose what is made.
                Err(error) => log::info!("dreamina: the library did not open: {error:?}"),
            }
            if waited + begun.elapsed() > PATIENCE {
                return Err(SiteError::Never);
            }
            self.pause(Duration::from_secs(40))?;
        }
    }

    fn video_source(&mut self, tile: &Tile) -> Result<String, SiteError> {
        if tile.source.starts_with("https:") {
            return Ok(tile.source.clone());
        }
        // Its address is there once the pointer has been over it.
        if let Some((x, y)) = self.spot("video-card", &tile.id)? {
            self.browser.hover(x, y)?;
            self.pause(Duration::from_millis(2500))?;
        }
        let tiles: Vec<Tile> = serde_json::from_value(self.ask("videos()")?).unwrap_or_default();
        Ok(tiles
            .into_iter()
            .find(|held| held.id == tile.id && held.source.starts_with("https:"))
            .map(|held| held.source)
            .unwrap_or_default())
    }

    /// Fetches pictures in their full size, which only the site's own
    /// download button names the address of.
    fn fetch_images(
        &mut self,
        ids: &[String],
        folder: &Path,
        name: &str,
    ) -> Result<Vec<PathBuf>, SiteError> {
        let mut files = Vec::new();
        for (index, id) in ids.iter().enumerate() {
            if index > 0 {
                self.library(Made::Image)?;
            }
            self.press("image-card", id)?;
            self.pause(Duration::from_secs(2))?;
            self.ask("overhear()")?;
            self.press("download", "")?;
            let begun = Instant::now();
            let source = loop {
                let heard = self.ask("heard()")?;
                match heard.as_str() {
                    Some(source) if source.contains(id.as_str()) => break source.to_owned(),
                    _ if begun.elapsed() > Duration::from_secs(60) => {
                        return Err(SiteError::Stuck("download".to_owned()));
                    }
                    _ => self.pause(Duration::from_millis(500))?,
                }
            };
            files.push(self.fetch(&source, folder, &format!("{name}_{}", index + 1), "png")?);
        }
        Ok(files)
    }

    /// Fetches `source` into `folder` under `name`, never over a file that
    /// is there, and has it read through once.
    fn fetch(
        &mut self,
        source: &str,
        folder: &Path,
        name: &str,
        extension: &str,
    ) -> Result<PathBuf, SiteError> {
        let mut last = SiteError::Stuck("download".to_owned());
        for _ in 0..3 {
            match download(source, folder, name, extension) {
                Ok(file) => match opens(&file) {
                    Ok(()) => return Ok(file),
                    Err(why) => {
                        let _ = std::fs::remove_file(&file);
                        last = SiteError::Damaged(why);
                    }
                },
                Err(why) => last = SiteError::File(why),
            }
            self.pause(Duration::from_secs(4))?;
        }
        Err(last)
    }
}

/// `name`.`extension` in `folder`, numbered when that is taken.
pub fn free_name(folder: &Path, name: &str, extension: &str) -> PathBuf {
    let mut path = folder.join(format!("{name}.{extension}"));
    let mut number = 2;
    while path.exists() {
        path = folder.join(format!("{name} {number}.{extension}"));
        number += 1;
    }
    path
}

/// Fetches `source` whole into a new file.
pub(crate) fn download(
    source: &str,
    folder: &Path,
    name: &str,
    extension: &str,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let answer = crate::net::get(
        source,
        Duration::from_secs(30),
        Duration::from_secs(120),
        crate::net::Trust::System,
        &|request| request,
    )
    .map_err(|failure| match &failure.error {
        // The address in full holds the key to the file.
        ureq::Error::Status(code, _) => format!("HTTP {code}"),
        ureq::Error::Transport(why) => why.kind().to_string(),
    })?;
    let length: Option<u64> = answer
        .header("content-length")
        .and_then(|length| length.parse().ok());
    let part = free_name(folder, name, "part");
    let written = std::fs::File::create(&part)
        .and_then(|mut file| std::io::copy(&mut answer.into_reader(), &mut file))
        .map_err(|error| error.to_string())
        .and_then(|written| match length {
            Some(length) if length != written => Err(format!("{written} / {length}")),
            _ => Ok(()),
        })
        .and_then(|()| {
            let mut head = Vec::new();
            std::fs::File::open(&part)
                .and_then(|file| file.take(12).read_to_end(&mut head))
                .map_err(|error| error.to_string())?;
            let path = free_name(folder, name, picture_kind(&head).unwrap_or(extension));
            std::fs::rename(&part, &path).map_err(|error| error.to_string())?;
            Ok(path)
        });
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written
}

/// What a picture is by its first bytes. The site hands out a JPEG as
/// readily as a PNG, and a wrong ending keeps the file from being read.
fn picture_kind(head: &[u8]) -> Option<&'static str> {
    match head {
        [0xff, 0xd8, 0xff, ..] => Some("jpg"),
        [0x89, b'P', b'N', b'G', ..] => Some("png"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("webp"),
        _ => None,
    }
}

/// Whether every picture of the file can be read, as far as looking at it
/// every second and at its last moment tells.
pub fn opens(file: &Path) -> Result<(), String> {
    let info = concat_media::probe(file).map_err(crate::media::describe)?;
    if info.require_video().is_err() {
        // A sound: that it opened with a length is what there is to ask.
        return match info.duration {
            Some(_) => Ok(()),
            None => Err("no length".to_owned()),
        };
    }
    let path = file.to_string_lossy();
    let length = info.duration.map_or(0.0, |length| length.as_f64());
    let mut second = 0.0;
    loop {
        crate::media::still_at(&path, second, 160)?;
        second += 1.0;
        if second >= length - 0.2 {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order() -> Order {
        Order {
            model: "HappyWan".into(),
            prompt: "@Image1".into(),
            ratio: "9:16".into(),
            resolution: "480P".into(),
            duration: 27,
            images: vec!["a.png".into()],
            ..Default::default()
        }
    }

    fn page(parts: &[&str]) -> Page {
        Page {
            parts: parts.iter().map(|part| (*part).to_owned()).collect(),
            images: 1,
            prompt: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_picture_is_named_after_what_it_is() {
        assert_eq!(picture_kind(&[0xff, 0xd8, 0xff, 0xe0]), Some("jpg"));
        assert_eq!(picture_kind(b"\x89PNG\r\n"), Some("png"));
        assert_eq!(picture_kind(b"RIFF\0\0\0\0WEBP"), Some("webp"));
        assert_eq!(picture_kind(b"RIFF\0\0\0\0WAVE"), None);
    }

    #[test]
    fn a_page_that_holds_the_order_differs_in_nothing() {
        let page = page(&["KI-Video", "HappyWan", "9:16", "480P", "27s"]);
        assert_eq!(differs(&order(), &page), None);
    }

    #[test]
    fn whatever_is_not_as_asked_is_found() {
        // A network whose name begins the same is another one.
        let held = page(&["HappyWan 2", "9:16", "480P", "27s"]);
        assert_eq!(differs(&order(), &held), Some(Wrong::Model));
        let held = page(&["HappyWan", "16:9", "480P", "27s"]);
        assert_eq!(differs(&order(), &held), Some(Wrong::Shape));
        let held = page(&["HappyWan", "9:16", "480P", "27s", "2 Videos"]);
        assert_eq!(differs(&order(), &held), Some(Wrong::Amount));
        let mut held = page(&["HappyWan", "9:16", "480P", "27s"]);
        held.sounds = 1;
        assert_eq!(differs(&order(), &held), Some(Wrong::Sounds));
        held.sounds = 0;
        held.prompt = false;
        assert_eq!(differs(&order(), &held), Some(Wrong::Prompt));
    }

    #[test]
    fn pictures_are_counted() {
        let order = Order {
            made: Made::Image,
            model: "Seedream 5.5".into(),
            ratio: "16:9".into(),
            resolution: "2K".into(),
            count: 3,
            ..Default::default()
        };
        let mut held = page(&["Seedream 5.5", "16:9", "2K", "3 Bilder"]);
        held.images = 0;
        assert_eq!(differs(&order, &held), None);
        assert_eq!(counted("1 Bild", "Bild"), Some(1));
        assert_eq!(counted("Bilder", "Bild"), None);
    }

    #[test]
    fn what_came_since_is_what_is_above_the_known() {
        let tile = |id: &str| Tile {
            id: id.into(),
            source: String::new(),
            seconds: None,
        };
        let tiles = [tile("c"), tile("b"), tile("a")];
        assert_eq!(fresh(&tiles, &["a".into()]).len(), 2);
        assert_eq!(fresh(&tiles, &["c".into()]).len(), 0);
        assert_eq!(fresh(&tiles, &[]).len(), 3);
    }
}
