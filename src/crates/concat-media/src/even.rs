//! Footage whose frames come at a steady rate but are stamped unevenly.
//!
//! A generator that makes 24 pictures a second and writes them on a clock
//! of 60 stamps them 0, 3, 5, 8, 10 sixtieths: 50 ms, then 33 ms, over and
//! over. Every picture is there, once, and the average is an honest 24, so
//! a player shows it smoothly. A reader that asks "what is on screen at
//! 1/24 s?" is told the first picture is, still, for the second is stamped
//! 1/20 - and again at every other frame: 1, 1, 3, 3, 5, 5. Half the
//! pictures are never shown and the rest are shown twice.
//!
//! [`Even`] recognises such a stream by its container's index and puts each
//! stamp back on the instant its frame was made for. A stream that really
//! does hold still - a screen recording, a phone clip that dropped frames -
//! strays further from a straight line than half a frame, and is left as
//! it is.

use std::path::Path;

use concat_core::time::Rational;
use ffmpeg_the_third as ffmpeg;

use crate::decode::{DecodeOptions, Decoder, FrameSource};
use crate::error::Error;

/// Fewer frames than this say too little about a rate.
const ENOUGH: usize = 12;

/// The rates footage is made at, exactly, whole ones first: over a short
/// clip a clock's rounding hides the difference between 24 and 23.976, and
/// a generator makes 24.
const RATES: [(i64, i64); 10] = [
    (24, 1),
    (25, 1),
    (30, 1),
    (48, 1),
    (50, 1),
    (60, 1),
    (12, 1),
    (24_000, 1001),
    (30_000, 1001),
    (60_000, 1001),
];

/// The steady rate behind an unevenly stamped stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Even {
    rate: Rational,
}

impl Even {
    /// The rate behind `stamps`, a stream's timestamps in seconds in any
    /// order and from any origin, or `None` where they are even already or
    /// are not a steady rate at all.
    pub fn of(stamps: &[Rational]) -> Option<Self> {
        if stamps.len() < ENOUGH {
            return None;
        }
        let mut at: Vec<f64> = stamps.iter().map(|stamp| stamp.as_f64()).collect();
        at.sort_by(f64::total_cmp);
        let steps = (at.len() - 1) as f64;
        let first = at[0];
        let length = at[at.len() - 1] - first;
        if !(length.is_finite() && length > 0.0) {
            return None;
        }
        let measured = steps / length;
        // The rate the footage was made at: the first known one that stays
        // within a quarter of a frame of the measured one to the file's end.
        let rate = RATES
            .iter()
            .map(|&(num, den)| Rational::new(num, den))
            .find(|rate| (length * rate.as_f64() - steps).abs() <= 0.25)?;
        // How far the stamps stray from a straight line, in frames.
        let (mut early, mut late) = (0.0_f64, 0.0_f64);
        for (index, at) in at.iter().enumerate() {
            let stray = (at - first) * measured - index as f64;
            early = early.min(stray);
            late = late.max(stray);
        }
        let stray = late - early;
        (stray > 0.05 && stray < 0.45).then_some(Self { rate })
    }

    /// The rate the frames were made at.
    pub fn rate(self) -> Rational {
        self.rate
    }

    /// The instant the frame stamped `at` was made for, `at` counted from
    /// the stream's first frame.
    pub fn settle(self, at: Rational) -> Rational {
        let frame = (at.as_f64() * self.rate.as_f64()).round() as i64;
        Rational::from_int(frame) / self.rate
    }
}

/// How a written file moves: its frames, and those among them that repeat
/// the one before while the picture either side is moving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Smoothness {
    /// Frames in the file.
    pub frames: usize,
    /// Frames that stand still in the middle of movement. A held picture -
    /// a still, a pause - is a run of them and is not counted.
    pub repeats: usize,
}

impl Smoothness {
    /// Whether nobody would see a jerk: under one frame in a hundred.
    pub fn is_smooth(self) -> bool {
        self.repeats * 100 < self.frames.max(1)
    }

    /// Reads it out of how far each frame is from the one before.
    fn of(steps: &[f64]) -> Self {
        // Below this the picture either side is itself hardly moving, and
        // nothing can be said.
        const MOVING: f64 = 0.05;
        let repeats = steps
            .windows(3)
            .filter(|step| {
                let either = step[0].min(step[2]);
                either > MOVING && step[1] < either * 0.2
            })
            .count();
        Self {
            frames: steps.len() + 1,
            repeats,
        }
    }
}

/// How many frames the picture of the file at `path` has, by its
/// container's index.
pub fn frames(path: &Path) -> Result<usize, Error> {
    crate::ffi::init();
    let input =
        ffmpeg::format::input(path).map_err(|error| crate::ffi::fail("open", path, error))?;
    let stream = crate::ffi::picture(&input).ok_or_else(|| Error::NoVideoStream {
        path: path.to_path_buf(),
    })?;
    Ok(crate::ffi::index_stamps(&stream).len())
}

/// Reads the file at `path` frame by frame, small, and counts the repeats.
pub fn check(path: &Path) -> Result<Smoothness, Error> {
    let video = crate::probe::probe(path)?;
    let (width, height) = video
        .video
        .as_ref()
        .map_or((320, 320), |video| (video.width, video.height));
    let scale = (320.0 / f64::from(width.max(height).max(1))).min(1.0);
    let small = |side: u32| ((f64::from(side) * scale) as u32 / 2 * 2).max(2);
    let options = DecodeOptions::default().scaled_to(small(width), small(height));
    let mut decoder = Decoder::open(path, &options)?;
    let mut steps = Vec::new();
    let mut before: Option<concat_core::frame::Frame> = None;
    while let Some(frame) = decoder.next_frame()? {
        if let Some(before) = &before {
            let apart: u64 = before
                .pixels()
                .iter()
                .zip(frame.pixels())
                .map(|(a, b)| u64::from(a.abs_diff(*b)))
                .sum();
            steps.push(apart as f64 / frame.pixels().len().max(1) as f64);
        }
        before = Some(frame);
    }
    Ok(Smoothness::of(&steps))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 24 pictures a second on a clock of 60, as Dreamina writes them.
    fn sixtieths(count: i64) -> Vec<Rational> {
        (0..count)
            .map(|frame| Rational::new((frame * 5 + 1) / 2, 60))
            .collect()
    }

    #[test]
    fn twenty_four_on_a_clock_of_sixty_is_twenty_four() {
        let stamps = sixtieths(1081);
        assert_eq!(stamps[1], Rational::new(3, 60));
        assert_eq!(stamps[2], Rational::new(5, 60));
        let even = Even::of(&stamps).expect("uneven, and steady");
        assert_eq!(even.rate(), Rational::from_int(24));
        for (frame, stamp) in stamps.iter().enumerate() {
            assert_eq!(even.settle(*stamp), Rational::new(frame as i64, 24));
        }
    }

    /// Whatever its length, down to a clip of half a second.
    #[test]
    fn a_short_clip_is_twenty_four_too() {
        for count in 12..400 {
            let even = Even::of(&sixtieths(count)).expect("uneven, and steady");
            assert_eq!(even.rate(), Rational::from_int(24), "{count} frames");
        }
    }

    /// The index holds decode times, which start before zero and come in
    /// the container's order.
    #[test]
    fn the_origin_and_the_order_do_not_matter() {
        let mut stamps: Vec<Rational> = sixtieths(200)
            .into_iter()
            .map(|at| at - Rational::new(1, 12))
            .collect();
        stamps.swap(3, 5);
        assert!(Even::of(&stamps).is_some());
    }

    #[test]
    fn an_even_stream_is_left_alone() {
        let stamps: Vec<Rational> = (0..300).map(|frame| Rational::new(frame, 24)).collect();
        assert_eq!(Even::of(&stamps), None);
    }

    /// A recording that held still for a second is what it says it is.
    #[test]
    fn a_stream_that_holds_still_is_left_alone() {
        let stamps: Vec<Rational> = (0..300)
            .map(|frame| Rational::new(if frame < 150 { frame } else { frame + 30 }, 30))
            .collect();
        assert_eq!(Even::of(&stamps), None);
    }

    /// One picture missing is a hole, not a clock's rounding.
    #[test]
    fn a_dropped_frame_is_left_alone() {
        let stamps: Vec<Rational> = (0..300)
            .filter(|frame| *frame != 120)
            .map(|frame| Rational::new(frame, 24))
            .collect();
        assert_eq!(Even::of(&stamps), None);
    }

    #[test]
    fn a_few_frames_say_nothing() {
        assert_eq!(Even::of(&sixtieths(6)), None);
    }

    #[test]
    fn repeats_are_counted_and_a_held_picture_is_not() {
        let doubled: Vec<f64> = (0..100)
            .map(|i| if i % 2 == 0 { 0.02 } else { 3.0 })
            .collect();
        assert!(!Smoothness::of(&doubled).is_smooth());
        let mut held = vec![2.0; 100];
        held[40..60].fill(0.0);
        assert_eq!(Smoothness::of(&held).repeats, 0);
        assert!(Smoothness::of(&vec![0.001; 100]).is_smooth());
    }
}
