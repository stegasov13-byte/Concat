// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! A clip of the trends watched in the window. It is played from its address
//! and never kept; see `concat_host::stream`.

use super::*;
use concat_host::stream::{Picture, Stream};
use slint::ComponentHandle;

/// How often the window asks for the picture to be shown.
const TURN: std::time::Duration = std::time::Duration::from_millis(33);

/// A clip that is watched. The timer goes with it, and the sound.
pub(super) struct Watched {
    /// Which of the week's it is.
    pub at: usize,
    stream: Rc<Stream>,
    playing: bool,
    muted: bool,
    _turns: slint::Timer,
}

/// Seconds as a player shows them: 1:05.
fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn image(picture: &Picture) -> slint::Image {
    slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(
        &picture.pixels,
        picture.width,
        picture.height,
    ))
}

/// Shows what `stream` is at.
fn turn(stream: &Stream) {
    let now = stream.moment();
    // Round and round, as Instagram plays it.
    if now.length > 0.0 && now.at >= now.length - 0.05 {
        stream.seek(0.0);
        return;
    }
    let picture = stream.picture();
    crate::host::Shell::with(|_, app| {
        let shown = app.global::<crate::ui::Watch>();
        if let Some(picture) = &picture {
            shown.set_picture(image(picture));
        }
        if now.length > 0.0 {
            shown.set_share((now.at / now.length) as f32);
            shown.set_time(format!("{} / {}", clock(now.at), clock(now.length)).into());
        }
        shown.set_waiting(now.waiting);
        shown.set_failed(now.failed);
    });
}

impl Watched {
    /// Plays the clip at `address`, the one of number `at`, with `cover` to
    /// be seen until it begins; nothing where there is no player.
    pub(super) fn begin(
        at: usize,
        address: &str,
        cover: slint::Image,
        muted: bool,
    ) -> Option<Watched> {
        let stream = Rc::new(Stream::open(address)?);
        crate::host::Shell::with(|_, app| {
            let shown = app.global::<crate::ui::Watch>();
            shown.set_picture(cover);
            shown.set_share(0.0);
            shown.set_time(SharedString::new());
            shown.set_waiting(true);
            shown.set_failed(false);
            shown.set_playing(true);
            shown.set_muted(muted);
        });
        stream.mute(muted);
        stream.play();
        let turns = slint::Timer::default();
        let played = Rc::clone(&stream);
        turns.start(slint::TimerMode::Repeated, TURN, move || turn(&played));
        Some(Watched {
            at,
            stream,
            playing: true,
            muted,
            _turns: turns,
        })
    }

    /// Plays on, or stops.
    pub(super) fn toggle(&mut self) {
        self.playing = !self.playing;
        if self.playing {
            self.stream.play();
        } else {
            self.stream.pause();
        }
        let playing = self.playing;
        crate::host::Shell::with(|_, app| app.global::<crate::ui::Watch>().set_playing(playing));
    }

    /// Takes the sound away, or gives it back; true when it is away.
    pub(super) fn mute(&mut self) -> bool {
        self.muted = !self.muted;
        let muted = self.muted;
        self.stream.mute(muted);
        crate::host::Shell::with(|_, app| app.global::<crate::ui::Watch>().set_muted(muted));
        muted
    }

    /// Goes to so many thousandths of the clip.
    pub(super) fn seek(&self, thousandths: usize) {
        let length = self.stream.moment().length;
        // Not to its very end, or it begins again at once.
        let to = length * thousandths.min(1000) as f64 / 1000.0;
        self.stream.seek(to.min(length - 0.3));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_counts_in_minutes() {
        assert_eq!(clock(9.9), "0:09");
        assert_eq!(clock(65.0), "1:05");
    }
}
