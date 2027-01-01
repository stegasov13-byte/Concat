// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The remote control: its page of the settings, and what the phone may see
//! and do.
//!
//! The door is `concat_server::phone`'s. What goes through it is the Create
//! card's (`make::phone`), asked for on the event-loop thread, so the phone
//! presses what the person at the window presses and nothing is kept twice.
//! No key and no password is ever among it.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use concat_server::phone::{self, Desk, Relayed, Remote};
use serde_json::Value;
use slint::{ModelRc, VecModel};

use crate::host::{Shell, on_ui};
use crate::i18n::{t, tf};
use crate::panes::Msg;
use crate::panes::make::MakeMsg;
use crate::studio::Studio;
use crate::ui::{PhoneAct, PhoneData, PhoneRow};

/// How long the window may take to answer: it may be drawing.
const PATIENCE: Duration = Duration::from_secs(10);

/// What happens on the remote control's page.
#[derive(Debug)]
pub enum PhoneMsg {
    /// The program starts: serve, if that is switched on.
    Launch,
    /// A button, and the row it is in.
    Press(PhoneAct, i32),
}

/// The remote control, and its page.
#[derive(Default)]
pub struct PhonePane {
    remote: Option<Remote>,
    /// Keeps the computer from going to sleep.
    awake: Option<Vigil>,
    /// Why it is not served, when it should be.
    error: String,
    key_shown: bool,
    help: bool,
    /// The code is for Tailscale's address.
    away: bool,
    home: Option<String>,
    far: Option<String>,
    tailscale: bool,
    /// The code drawn last, and for what.
    drawn: RefCell<(String, slint::Image)>,
    rows: Rc<VecModel<PhoneRow>>,
}

/// The computer stays awake while this is held: on the charger only, and
/// its screen may go dark.
struct Vigil(std::process::Child);

impl Vigil {
    fn begin() -> Option<Vigil> {
        if !cfg!(target_os = "macos") {
            return None;
        }
        // `-s` counts on the charger alone; `-w` ends it with this program,
        // however that ends.
        std::process::Command::new("/usr/bin/caffeinate")
            .args(["-s", "-w", &std::process::id().to_string()])
            .spawn()
            .inspect_err(|error| log::warn!("phone: the Mac may go to sleep: {error}"))
            .ok()
            .map(Vigil)
    }
}

impl Drop for Vigil {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `text` as a picture a camera reads.
fn drawn(text: &str) -> slint::Image {
    let Ok(code) = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium) else {
        return slint::Image::default();
    };
    // The white around it is part of it.
    let (edge, scale) = (4, 8);
    let side = (code.size() + 2 * edge) * scale;
    let mut picture = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(side as u32, side as u32);
    for (at, pixel) in picture.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (at as i32 % side, at as i32 / side);
        let dark = code.get_module(x / scale - edge, y / scale - edge);
        let tone = if dark { 0 } else { 255 };
        *pixel = slint::Rgb8Pixel::new(tone, tone, tone);
    }
    slint::Image::from_rgb8(picture)
}

/// A code as a person reads it: in fours.
fn in_fours(code: &str) -> String {
    let digits: Vec<char> = code.chars().collect();
    digits
        .chunks(4)
        .map(|four| four.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

/// When a phone was last there.
fn last_seen(seen: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    match now.saturating_sub(seen) / 60 {
        0 => t("phone.justNow"),
        minutes @ 1..=59 => tf("phone.minutesAgo", &[&minutes]),
        minutes @ 60..=1439 => tf("phone.hoursAgo", &[&(minutes / 60)]),
        minutes => tf("phone.daysAgo", &[&(minutes / 1440)]),
    }
}

impl PhonePane {
    pub fn update(&mut self, msg: PhoneMsg, studio: &mut Studio) {
        match msg {
            PhoneMsg::Launch => self.follow(studio),
            PhoneMsg::Press(act, row) => self.press(act, row, studio),
        }
    }

    fn press(&mut self, act: PhoneAct, row: i32, studio: &mut Studio) {
        match act {
            PhoneAct::Switch => {
                studio.prefs.phone.enabled = row == 1;
                studio.prefs.save(&studio.host.dirs);
                self.follow(studio);
                if self.remote.is_some() {
                    self.new_code();
                }
            }
            PhoneAct::Awake => {
                studio.prefs.phone.awake = row == 1;
                studio.prefs.save(&studio.host.dirs);
                self.follow(studio);
            }
            PhoneAct::ShowKey => self.key_shown = !self.key_shown,
            PhoneAct::NewCode => self.new_code(),
            PhoneAct::Place => {
                // The code that is up is good for either address.
                self.away = row == 1;
            }
            PhoneAct::Forget => {
                let Some(remote) = &self.remote else { return };
                let phones = remote.phones();
                if let Some(phone) = usize::try_from(row).ok().and_then(|at| phones.get(at))
                    && let Err(error) = remote.forget(phone.id)
                {
                    studio.notify(&error, true);
                }
            }
            PhoneAct::Help => self.help = !self.help,
            PhoneAct::Look => self.look(),
        }
    }

    /// Serves or does not, as the switches are.
    fn follow(&mut self, studio: &mut Studio) {
        let wanted = &studio.prefs.phone;
        self.error.clear();
        if !wanted.enabled {
            self.remote = None;
            self.awake = None;
            return;
        }
        if self.remote.is_none() {
            let file = studio.host.dirs.config.join("phones.json");
            let small = studio.host.dirs.data.join("phone");
            match Remote::start(phone::PORT, file, Box::new(Window { small })) {
                Ok(remote) => self.remote = Some(remote),
                Err(error) => {
                    log::warn!("phone: {error}");
                    self.error = tf("phone.failed", &[&error]);
                }
            }
            self.look();
        }
        if !wanted.awake || self.remote.is_none() {
            self.awake = None;
        } else if self.awake.is_none() {
            self.awake = Vigil::begin();
        }
    }

    fn new_code(&mut self) {
        self.key_shown = false;
        if let Some(remote) = &self.remote
            && let Err(error) = remote.new_code()
        {
            self.error = tf("phone.failed", &[&error]);
        }
    }

    /// Looks up where this computer is to be found; asked by the page while
    /// it is open.
    fn look(&mut self) {
        // The computer's name holds when the router gives it another
        // number, and the icon on the phone with it.
        let name = self.home.take().filter(|home| home.ends_with(".local"));
        self.home =
            phone::home_address().map(|ip| name.or_else(own_name).unwrap_or(ip.to_string()));
        self.far = phone::away_address().map(|ip| ip.to_string());
        self.tailscale = self.far.is_some() || Path::new("/Applications/Tailscale.app").exists();
        self.away &= self.far.is_some();
    }

    /// The page's.
    pub fn data(&self, studio: &Studio) -> PhoneData {
        if !studio.settings.open || studio.settings.tab != PHONE_PAGE {
            return PhoneData::default();
        }
        let code = self.remote.as_ref().and_then(Remote::code);
        let host = if self.away { &self.far } else { &self.home };
        let address = host
            .as_ref()
            .map(|host| format!("http://{host}:{}", phone::PORT));
        let picture = match (&address, &code) {
            (Some(address), Some((code, _))) => {
                let text = format!("{address}/#p={code}");
                let mut held = self.drawn.borrow_mut();
                if held.0 != text {
                    *held = (text.clone(), drawn(&text));
                }
                held.1.clone()
            }
            _ => slint::Image::default(),
        };
        let phones = self.remote.as_ref().map(Remote::phones).unwrap_or_default();
        crate::studio::sync(
            &self.rows,
            phones
                .iter()
                .map(|phone| PhoneRow {
                    name: phone.name.as_str().into(),
                    here: phone.here(),
                    seen: if phone.here() {
                        t("phone.here")
                    } else {
                        last_seen(phone.seen)
                    }
                    .into(),
                })
                .collect(),
        );
        PhoneData {
            on: studio.prefs.phone.enabled,
            awake: studio.prefs.phone.awake,
            error: self.error.as_str().into(),
            served: self.remote.is_some(),
            has_code: code.is_some(),
            code: picture,
            key_shown: self.key_shown,
            key: match &code {
                Some((code, _)) if self.key_shown => in_fours(code),
                _ => "•••• •••• •••• ••••".to_owned(),
            }
            .into(),
            left: code
                .as_ref()
                .map(|(_, left)| tf("phone.codeLeft", &[&left.as_secs().div_ceil(60)]))
                .unwrap_or_default()
                .into(),
            address: address.unwrap_or_else(|| t("phone.noNetwork")).into(),
            away: self.away,
            tailscale: match (&self.far, self.tailscale) {
                (Some(_), _) => 2,
                (None, true) => 1,
                (None, false) => 0,
            },
            help: self.help,
            phones: ModelRc::from(Rc::clone(&self.rows)),
        }
    }
}

/// The page of the settings that is this one's.
pub const PHONE_PAGE: i32 = 9;

/// This computer's name in the home network.
fn own_name() -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let said = std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "LocalHostName"])
        .output()
        .ok()?;
    let name = String::from_utf8(said.stdout).ok()?;
    let name = name.trim();
    (!name.is_empty()).then(|| format!("{name}.local"))
}

// ── what the phone reaches ──

/// The window, from the door's threads.
struct Window {
    /// Small copies of pictures.
    small: PathBuf,
}

fn gone() -> String {
    "the window does not answer".to_owned()
}

/// Asks the window; nothing in it changes, and nothing is drawn anew.
fn ask<T: Send + 'static>(body: impl FnOnce(&Studio) -> T + Send + 'static) -> Result<T, String> {
    let (send, receive) = mpsc::channel();
    slint::invoke_from_event_loop(move || {
        Shell::with(|shell, _| {
            if let Ok(studio) = shell.studio.try_borrow() {
                let _ = send.send(body(&studio));
            }
        });
    })
    .map_err(|error| error.to_string())?;
    receive.recv_timeout(PATIENCE).map_err(|_| gone())
}

impl Desk for Window {
    fn state(&self) -> Result<Value, String> {
        ask(|studio| studio.make.phone_state(studio))
    }

    fn act(&self, order: Value) -> Result<Value, String> {
        let (send, receive) = mpsc::channel();
        on_ui(move |studio, _, _| studio.handle(Msg::Make(MakeMsg::Phone(order, send))));
        receive.recv_timeout(PATIENCE).map_err(|_| gone())?
    }

    fn hear(&self, file: &Path) -> Result<String, String> {
        let hear = ask(crate::panes::make::listener)??;
        hear(file)
    }

    fn file(&self, name: &str) -> Option<PathBuf> {
        let wanted = name.to_owned();
        let file = ask(move |studio| studio.make.phone_file(&wanted)).ok()??;
        Some(smaller(&file, &self.small.join(format!("{name}.jpg"))).unwrap_or(file))
    }

    fn relay(&self, name: &str, range: Option<&str>) -> Option<Relayed> {
        let name = name.to_owned();
        let url = ask(move |studio| studio.make.phone_clip(&name)).ok()??;
        let wait = Duration::from_secs(20);
        let came = concat_host::net::get(
            &url,
            wait,
            wait,
            concat_host::net::Trust::System,
            &|request| match range {
                Some(range) => request.set("Range", range),
                None => request,
            },
        )
        .inspect_err(|error| log::info!("phone: a clip did not come: {:?}", error.cause))
        .ok()?;
        Some(Relayed {
            status: came.status(),
            part: came.header("Content-Range").map(str::to_owned),
            length: came
                .header("Content-Length")
                .and_then(|length| length.parse().ok()),
            body: came.into_reader(),
        })
    }
}

/// A copy of a large picture that a phone loads quickly, at `copy`; nothing
/// where the file itself will do.
fn smaller(file: &Path, copy: &Path) -> Option<PathBuf> {
    const SIDE: u32 = 900;
    let extension = file.extension()?.to_string_lossy().to_ascii_lowercase();
    if !["png", "jpg", "jpeg"].contains(&extension.as_str())
        || std::fs::metadata(file).ok()?.len() < 400_000
    {
        return None;
    }
    if copy.exists() {
        return Some(copy.to_owned());
    }
    let made = image::ImageReader::open(file)
        .and_then(|reader| reader.with_guessed_format())
        .map_err(|error| error.to_string())
        .and_then(|reader| reader.decode().map_err(|error| error.to_string()))
        .and_then(|picture| {
            std::fs::create_dir_all(copy.parent().unwrap_or(Path::new(".")))
                .map_err(|error| error.to_string())?;
            // Two threads may be at it: each its own file, then the name.
            let aside = copy.with_extension(format!("{:?}.jpg", std::thread::current().id()));
            picture
                .thumbnail(SIDE, SIDE)
                .into_rgb8()
                .save(&aside)
                .map_err(|error| error.to_string())?;
            std::fs::rename(&aside, copy).map_err(|error| error.to_string())
        });
    match made {
        Ok(()) => Some(copy.to_owned()),
        Err(error) => {
            log::warn!("phone: {}: {error}", file.display());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_read_in_fours() {
        assert_eq!(in_fours("0123456789abcdef"), "0123 4567 89ab cdef");
    }

    #[test]
    fn the_code_is_square_with_white_around_it() {
        let picture = drawn("http://macbook.local:7423/#p=0123456789abcdef");
        let size = picture.size();
        assert!(size.width == size.height && size.width > 200, "{size:?}");
        let pixels = picture.to_rgb8().expect("pixels");
        assert!(
            pixels.as_slice()[..size.width as usize * 32]
                .iter()
                .all(|pixel| pixel.r == 255)
        );
    }
}
