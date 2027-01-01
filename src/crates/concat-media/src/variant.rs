// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! A finished file written again a little differently: its tempo, the size
//! of its picture on black, its contrast and colour, its loudness, and
//! where it starts.
//!
//! Every frame that is kept is written exactly once. The rate is measured
//! from the frames' own stamps, not read off the header, and the new
//! file's rate is that rate times the tempo, where keeping the old rate
//! would drop frames from a faster file and repeat them in a slower one.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use concat_core::animate::Track;
use concat_core::time::{FrameRate, Rational};
use ffmpeg_the_third as ffmpeg;

use crate::audio::{self, AudioClip};
use crate::decode::{DecodeOptions, Decoder, FrameSource};
use crate::encode::{EncodeOptions, Encoder, FrameSink};
use crate::error::{Error, Result};
use crate::ffi;

/// What to change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    /// The tempo, in thousandths: 1010 is a hundredth faster. The voice
    /// keeps its pitch.
    pub speed: i64,
    /// The picture's size against the frame's; the rest is black.
    pub zoom: f64,
    /// Contrast, one being unchanged.
    pub contrast: f64,
    /// Colour, one being unchanged.
    pub saturation: f64,
    /// Loudness, in decibels.
    pub gain_db: f64,
    /// Seconds cut off the start.
    pub head: f64,
    /// Seconds cut off the end.
    pub tail: f64,
    /// Where the smaller picture sits in the black: 0 is left or top, 1
    /// right or bottom.
    pub place: (f64, f64),
}

/// When each frame of a file is shown, and how long the file is.
#[derive(Clone, Debug, PartialEq)]
pub struct Clock {
    /// Each frame's moment in seconds from the first, in order.
    stamps: Vec<f64>,
    /// The file's length, in seconds.
    length: f64,
    /// Frames a second, measured over all of them.
    rate: Rational,
    /// No frame strays further than [`STRAY`] from a straight line.
    even: bool,
}

/// How far a frame may be from where a steady rate would put it, in
/// seconds, before the file counts as an uneven one.
const STRAY: f64 = 0.05;

/// What is left of a file once a [`Change`] has cut it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    /// The first frame kept.
    pub first: usize,
    /// How many frames are kept.
    pub frames: usize,
    /// Seconds really cut off the start: where the first kept frame is
    /// shown. The sound is cut there too, so the two stay together.
    pub head: f64,
    /// Where the rest ends, in seconds of the original: with the last
    /// whole frame before the cut, picture and sound together.
    pub end: f64,
}

impl Clock {
    /// Reads the clock of the file at `path`.
    pub fn read(path: &Path) -> Result<Self> {
        ffi::init();
        let mut input =
            ffmpeg::format::input(path).map_err(|error| ffi::fail("open", path, error))?;
        let (index, time_base) = {
            let stream = ffi::picture(&input).ok_or_else(|| Error::NoVideoStream {
                path: path.to_path_buf(),
            })?;
            (stream.index(), stream.time_base())
        };
        let length = input.duration() as f64 / f64::from(ffmpeg::sys::AV_TIME_BASE);
        let mut stamps = Vec::new();
        loop {
            let mut packet = ffmpeg::Packet::empty();
            match packet.read(&mut input) {
                Ok(()) if packet.stream() == index => {
                    if let Some(at) = packet
                        .pts()
                        .or(packet.dts())
                        .and_then(|ticks| ffi::seconds(ticks, time_base))
                    {
                        stamps.push(at);
                    }
                }
                Ok(()) => {}
                Err(ffmpeg::Error::Eof) => break,
                Err(error) => return Err(ffi::fail("read", path, error)),
            }
        }
        Self::of(stamps, length).ok_or_else(|| Error::Probe {
            path: path.to_path_buf(),
            detail: "its frames do not say when they are shown".to_owned(),
        })
    }

    /// The clock of frames stamped `stamps`, in any order.
    fn of(mut stamps: Vec<Rational>, length: f64) -> Option<Self> {
        stamps.sort_unstable();
        let (first, last) = (*stamps.first()?, *stamps.last()?);
        let steps = stamps.len() as i64 - 1;
        if steps < 1 || last <= first {
            return None;
        }
        let span = last - first;
        let rate = Rational::checked_new(
            i128::from(steps) * i128::from(span.denominator()),
            i128::from(span.numerator()),
        )?;
        let stamps: Vec<f64> = stamps
            .into_iter()
            .map(|stamp| (stamp - first).as_f64())
            .collect();
        let step = 1.0 / rate.as_f64();
        let even = stamps
            .iter()
            .enumerate()
            .all(|(index, at)| (at - index as f64 * step).abs() <= STRAY);
        let shown = stamps[stamps.len() - 1] + step;
        Some(Self {
            stamps,
            length: if length > 0.0 { length } else { shown },
            rate,
            even,
        })
    }

    /// The file's length, in seconds.
    pub fn length(&self) -> f64 {
        self.length
    }

    /// Its real rate: frames over time.
    pub fn rate(&self) -> f64 {
        self.rate.as_f64()
    }

    /// Frames in the file.
    pub fn frames(&self) -> usize {
        self.stamps.len()
    }

    /// When frame `index` is shown: on the steady rate's line where the
    /// file has one.
    fn at(&self, index: usize) -> f64 {
        if self.even {
            index as f64 / self.rate.as_f64()
        } else {
            self.stamps[index]
        }
    }

    /// What `change` keeps, or `None` when nothing is left.
    pub fn cut(&self, change: &Change) -> Option<Cut> {
        // A hair, so a frame on the very edge falls on its own side.
        const HAIR: f64 = 1e-6;
        let end = self.length - change.tail;
        let step = if self.even {
            1.0 / self.rate.as_f64()
        } else {
            0.0
        };
        let kept = |index: &usize| {
            let at = self.at(*index);
            at >= change.head - HAIR && at < end - HAIR && at + step <= end + HAIR
        };
        let first = (0..self.frames()).find(kept)?;
        let frames = (first..self.frames()).take_while(kept).count();
        Some(Cut {
            first,
            frames,
            head: self.at(first),
            end: if self.even {
                self.at(first + frames)
            } else {
                end
            },
        })
    }

    /// The rate the changed file is written at, and how many times each
    /// kept frame is shown in it: once, always, for an even file. One with
    /// holes in its clock keeps its rate, and a frame is held over a hole.
    fn pace(&self, change: &Change, cut: &Cut) -> Option<(FrameRate, Vec<u32>)> {
        let speed = Rational::new(change.speed, 1000);
        if self.even {
            return Some((rate_of(self.rate * speed)?, vec![1; cut.frames]));
        }
        let rate = rate_of(self.rate)?;
        let fps = rate.fps().as_f64();
        let slot = |at: f64| ((at - cut.head) / speed.as_f64() * fps).round() as i64;
        let held = (cut.first..cut.first + cut.frames)
            .map(|index| {
                let until = if index + 1 < cut.first + cut.frames {
                    self.at(index + 1)
                } else {
                    cut.end
                };
                (slot(until) - slot(self.at(index))).max(0) as u32
            })
            .collect();
        Some((rate, held))
    }
}

/// `rate` as one a file can be written at.
fn rate_of(rate: Rational) -> Option<FrameRate> {
    FrameRate::checked(rate.numerator(), rate.denominator())
        .or_else(|| FrameRate::approximated(rate.as_f64()))
}

/// The picture's filters: smaller, its contrast and colour changed, and on
/// black in a frame `width` by `height`.
///
/// Contrast turns luma about its middle and colour turns both chroma planes
/// about theirs, which is all FFmpeg's `eq` does with the two; `eq` itself
/// is GPL and not in the libraries the program ships.
fn picture(change: &Change, width: u32, height: u32) -> String {
    let side = |side: u32| ((f64::from(side) * change.zoom / 2.0).round() as u32 * 2).max(2);
    let about = |by: f64| format!("clip((val-128)*{by}+128,0,255)");
    format!(
        "scale={}:{},format=yuv420p,lutyuv=y='{}':u='{}':v='{}',\
         pad={width}:{height}:(ow-iw)*{}:(oh-ih)*{}:black,setsar=1",
        side(width),
        side(height),
        about(change.contrast),
        about(change.saturation),
        about(change.saturation),
        change.place.0,
        change.place.1,
    )
}

/// Files that are gone again when this is, however the work ended.
struct Scratch(Vec<PathBuf>);

impl Scratch {
    /// `count` names beside `output`, hidden, that no file has.
    fn beside(output: &Path, endings: &[&str]) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let stem = output
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self(
            endings
                .iter()
                .map(|ending| {
                    output
                        .with_file_name(format!(".{stem}.{}.{number}.{ending}", std::process::id()))
                })
                .collect(),
        )
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Writes `original` to `output` with `change` made to it and `tags` as its
/// only metadata. `output` appears once it is whole and is never written
/// over a file already there. `progress` hears of every frame taken from
/// the original, and the work stops when `cancelled` says so, leaving
/// nothing behind.
pub fn write(
    original: &Path,
    output: &Path,
    change: &Change,
    tags: &[(&str, &str)],
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(usize),
) -> Result<()> {
    let refused = |detail: &str| Error::Probe {
        path: original.to_path_buf(),
        detail: detail.to_owned(),
    };
    let clock = Clock::read(original)?;
    let cut = clock
        .cut(change)
        .ok_or_else(|| refused("it is too short to cut"))?;
    let (rate, held) = clock
        .pace(change, &cut)
        .ok_or_else(|| refused("its rate is not one a file can have"))?;
    let info = crate::probe::probe(original)?;
    let sounds = info.audio.is_some();
    let size = info.require_video()?;
    // H.264 takes even sides only, and an export's are.
    let (width, height) = (size.width / 2 * 2, size.height / 2 * 2);

    let scratch = Scratch::beside(
        output,
        &["video.mp4", "tempo.wav", "audio.m4a", "whole.mp4"],
    );
    let [silent, tempo, sound, whole] = &scratch.0[..] else {
        unreachable!("four were asked for");
    };

    let options = DecodeOptions::default()
        .scaled_to(width, height)
        .filtered(picture(change, width, height))
        .in_software();
    let mut decoder = Decoder::open(original, &options)?;
    let mut encoder = Encoder::create(silent, width, height, rate, &EncodeOptions::default())?;
    let mut index = 0;
    while index < cut.first + cut.frames {
        if cancelled() {
            return Err(Error::Cancelled);
        }
        let Some(frame) = decoder.next_frame()? else {
            break;
        };
        if let Some(times) = index.checked_sub(cut.first).map(|kept| held[kept]) {
            for _ in 0..times {
                encoder.write_frame(&frame)?;
            }
        }
        index += 1;
        progress(index);
    }
    let written = encoder.written();
    encoder.finish()?;
    drop(encoder);

    if sounds {
        let speed = change.speed as f64 / 1000.0;
        let length = (written as f64 / rate.fps().as_f64()).min((cut.end - cut.head) / speed);
        let part = |path: &Path, from: f64, seconds: f64, chain: String| AudioClip {
            path: path.to_path_buf(),
            stream: None,
            start: 0.0,
            duration: seconds,
            source_start: from,
            speed: 1.0,
            tempo: Vec::new(),
            preserve_pitch: true,
            volume: 1.0,
            volume_curve: Track::default(),
            fade_in: 0.0,
            fade_out: 0.0,
            filter_chain: chain,
        };
        // The mixer takes no more in than it gives out, and a faster sound
        // needs more: it is made to its full length first, and cut to the
        // picture's from there.
        let taken = length * speed.max(1.0) + 0.5;
        let chain = format!("atempo={speed},volume={}dB", change.gain_db);
        let faster = part(original, cut.head, taken, chain);
        audio::mix_to_file_until(&[faster], &[], taken, tempo, cancelled)?;
        let fitting = part(tempo, 0.0, length, String::new());
        audio::mix_to_file_until(&[fitting], &[], length, sound, cancelled)?;
    }
    if cancelled() {
        return Err(Error::Cancelled);
    }
    audio::mux_tagged(silent, sounds.then_some(sound.as_path()), whole, tags)?;
    settle(whole, output).map_err(|source| Error::Io {
        path: output.to_path_buf(),
        source,
    })
}

/// Gives the finished file its name, unless another file has it.
fn settle(whole: &Path, output: &Path) -> std::io::Result<()> {
    match std::fs::hard_link(whole, output) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Err(error),
        // A disk without links: a memory stick's.
        Err(_) if output.exists() => Err(std::io::ErrorKind::AlreadyExists.into()),
        Err(_) => std::fs::rename(whole, output),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: Change = Change {
        speed: 1010,
        zoom: 0.96,
        contrast: 1.01,
        saturation: 1.02,
        gain_db: -0.4,
        head: 0.05,
        tail: 0.04,
        place: (0.1, 0.17),
    };

    fn steady(frames: i64, fps: i64) -> Clock {
        let stamps = (0..frames).map(|at| Rational::new(at, fps)).collect();
        Clock::of(stamps, frames as f64 / fps as f64).expect("a clock")
    }

    #[test]
    fn a_cut_between_two_frames_starts_at_the_next_one() {
        let cut = steady(240, 24).cut(&FIRST).expect("something left");
        assert_eq!((cut.first, cut.frames), (2, 237));
        assert!((cut.head - 2.0 / 24.0).abs() < 1e-9);
        assert!((cut.end - 239.0 / 24.0).abs() < 1e-9);
    }

    #[test]
    fn an_even_file_shows_every_kept_frame_once_at_the_rate_times_the_tempo() {
        let clock = steady(240, 24);
        let cut = clock.cut(&FIRST).expect("something left");
        let (rate, held) = clock.pace(&FIRST, &cut).expect("a rate");
        assert_eq!(rate.fps(), Rational::new(2424, 100));
        assert!(held.len() == 237 && held.iter().all(|times| *times == 1));
    }

    /// Dreamina's 24 on a clock of 60 strays 8 ms and is an even file.
    #[test]
    fn a_rounded_clock_is_even_and_a_hole_is_not() {
        let rounded = (0..240).map(|at| Rational::new((at * 5 + 1) / 2, 60));
        assert!(Clock::of(rounded.collect(), 10.0).expect("a clock").even);
        let hole = (0..240).map(|at| Rational::new(if at < 120 { at } else { at + 24 }, 24));
        let clock = Clock::of(hole.collect(), 11.0).expect("a clock");
        assert!(!clock.even);
        let cut = clock.cut(&FIRST).expect("something left");
        let (_, held) = clock.pace(&FIRST, &cut).expect("a rate");
        let longest = held.iter().max().copied().unwrap_or(0);
        assert!(longest > 15, "the hole is held: {longest}");
    }

    #[test]
    fn nothing_is_left_of_a_file_shorter_than_its_cuts() {
        assert_eq!(
            steady(2, 24).cut(&Change {
                head: 0.06,
                ..FIRST
            }),
            None
        );
    }

    #[test]
    fn a_name_already_taken_is_not_written_over() {
        let dir = tempfile_dir("variant-settle");
        let (whole, output) = (dir.join("whole"), dir.join("there"));
        std::fs::write(&whole, b"new").expect("written");
        std::fs::write(&output, b"old").expect("written");
        assert!(settle(&whole, &output).is_err());
        assert_eq!(std::fs::read(&output).expect("read"), b"old");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn tempfile_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("concat-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        dir
    }
}
