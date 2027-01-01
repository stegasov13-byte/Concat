// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! What the cards show of a voice and of a clip - how loud it is, how long,
//! a picture of it - and the voice that is listened to on its card.

use super::*;
use concat_host::media;
use concat_host::stream::Stream;
use slint::ComponentHandle;

/// How many strokes a voice is drawn with.
const STROKES: usize = 64;
/// The widest a clip's picture is.
const WIDTH: u32 = 640;
/// How often the card is told how far the voice is.
const TURN: std::time::Duration = std::time::Duration::from_millis(50);

/// What is seen of a file.
#[derive(Clone, Default)]
pub(super) struct Art {
    pub bars: ModelRc<f32>,
    pub length: SharedString,
    pub poster: slint::Image,
}

/// The same, as it was read.
#[derive(Debug, Default)]
pub struct Raw {
    bars: Vec<f32>,
    seconds: f64,
    poster: Option<concat_core::frame::Frame>,
}

/// The voice that is listened to.
pub(super) struct Listened {
    card: u64,
    stream: Rc<Stream>,
    playing: bool,
    _turns: slint::Timer,
}

/// Seconds as a player shows them: 1:05.
fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0).round() as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// How loud it is in each of `strokes` equal parts, the loudest being 1.
fn strokes(loud: &[f32], strokes: usize) -> Vec<f32> {
    if loud.is_empty() || strokes == 0 {
        return Vec::new();
    }
    let strokes = strokes.min(loud.len());
    let parts: Vec<f32> = (0..strokes)
        .map(|at| {
            let part = &loud[at * loud.len() / strokes..(at + 1) * loud.len() / strokes];
            part.iter().sum::<f32>() / part.len().max(1) as f32
        })
        .collect();
    let most = parts.iter().copied().fold(0.0, f32::max);
    if most <= 0.0 {
        return vec![0.0; strokes];
    }
    parts.iter().map(|part| part / most).collect()
}

/// Reads `file`, which takes a while.
fn read(file: &Path) -> Raw {
    let path = file.to_string_lossy();
    let seconds = media::probe(&path)
        .ok()
        .and_then(|found| found.duration)
        .unwrap_or_default();
    let sound = file
        .extension()
        .and_then(|end| end.to_str())
        .is_some_and(|end| scene::SOUNDS.contains(&end.to_lowercase().as_str()));
    if sound {
        let bars = media::peaks(&path, None, None)
            .map(|peaks| {
                let loud: Vec<f32> = peaks
                    .min
                    .iter()
                    .zip(&peaks.max)
                    .map(|(low, high)| high - low)
                    .collect();
                strokes(&loud, STROKES)
            })
            .unwrap_or_default();
        Raw {
            bars,
            seconds,
            poster: None,
        }
    } else {
        Raw {
            bars: Vec::new(),
            seconds,
            poster: media::card_still(&path, seconds / 3.0, WIDTH).ok(),
        }
    }
}

/// The address of `file` for a player.
fn address(file: &Path) -> String {
    let mut out = String::from("file://");
    for byte in file.to_string_lossy().bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn show(row: Option<usize>, share: f32, playing: bool) {
    crate::host::Shell::with(|_, app| {
        let shown = app.global::<crate::ui::Listen>();
        shown.set_card(row.map_or(-1, |row| row as i32));
        shown.set_share(share);
        shown.set_playing(playing);
    });
}

impl MakePane {
    /// What is seen of `file`; nothing until it was read.
    pub(super) fn art(&self, file: &Path) -> Art {
        let mut held = self.arts.borrow_mut();
        if let Some(art) = held.get(file) {
            return art.clone();
        }
        held.insert(file.to_owned(), Art::default());
        let file = file.to_owned();
        crate::host::spawn_wave(
            move || {
                let raw = read(&file);
                (file, raw)
            },
            |studio, _, _, (file, raw)| {
                let art = Art {
                    bars: ModelRc::from(Rc::new(VecModel::from(raw.bars))),
                    length: if raw.seconds > 0.0 {
                        clock(raw.seconds).into()
                    } else {
                        SharedString::default()
                    },
                    poster: raw
                        .poster
                        .as_ref()
                        .map(crate::host::image_of)
                        .unwrap_or_default(),
                };
                studio.make.arts.borrow_mut().insert(file, art);
            },
        );
        Art::default()
    }

    /// Plays the voice of `card` on its card, or stops it; false when there
    /// is no player for it here.
    pub(super) fn listen(&mut self, card: u64, row: usize, file: &Path) -> bool {
        if let Some(held) = self.listened.as_mut().filter(|held| held.card == card) {
            held.playing = !held.playing;
            if held.playing {
                held.stream.play();
            } else {
                held.stream.pause();
            }
            let now = held.stream.moment();
            let share = now.at / now.length.max(0.1);
            show(Some(row), share as f32, held.playing);
            return true;
        }
        self.hush();
        let Some(stream) = Stream::open(&address(file)).map(Rc::new) else {
            return false;
        };
        stream.play();
        show(Some(row), 0.0, true);
        let turns = slint::Timer::default();
        let played = Rc::clone(&stream);
        turns.start(slint::TimerMode::Repeated, TURN, move || {
            let now = played.moment();
            if now.failed || (now.length > 0.0 && now.at >= now.length - 0.03) {
                tell(MakeMsg::Hush(card));
            } else if now.length > 0.0 {
                let share = (now.at / now.length) as f32;
                crate::host::Shell::with(|_, app| {
                    app.global::<crate::ui::Listen>().set_share(share);
                });
            }
        });
        self.listened = Some(Listened {
            card,
            stream,
            playing: true,
            _turns: turns,
        });
        true
    }

    /// Nothing is listened to any more.
    pub(super) fn hush(&mut self) {
        if self.listened.take().is_some() {
            show(None, 0.0, false);
        }
    }

    /// The voice of `card` is over.
    pub(super) fn hushed(&mut self, card: u64) {
        if self.listened.as_ref().is_some_and(|held| held.card == card) {
            self.hush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_is_drawn_by_how_loud_it_is() {
        assert_eq!(
            strokes(&[0.0, 0.0, 0.5, 0.5, 0.25, 0.25], 3),
            [0.0, 1.0, 0.5]
        );
        assert_eq!(strokes(&[0.2], 3), [1.0]);
        assert_eq!(strokes(&[0.0, 0.0], 2), [0.0, 0.0]);
        assert!(strokes(&[], 3).is_empty());
    }

    #[test]
    fn a_file_has_an_address_whatever_it_is_called() {
        assert_eq!(
            address(Path::new("/Users/a b/Zu spät#1.mp3")),
            "file:///Users/a%20b/Zu%20sp%C3%A4t%231.mp3"
        );
    }
}
