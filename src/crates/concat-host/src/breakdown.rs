// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! One clip taken apart, before a film is made after it: every frame it has,
//! where it is cut, what is said, how, and where nobody speaks.
//!
//! What can be measured is measured here: each frame is compared with the
//! one before it, and each phrase has its loudness, pace and pitch taken.
//! Claude is then shown every frame, a second to a sheet, and the shots
//! large, and says what it all does. It cannot hear, so the tone of a voice
//! is what the measures, the words and the faces make of it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use concat_core::Frame;
use concat_media::{AudioDecoder, AudioOptions, DecodeOptions, Decoder, FrameSource, SampleFormat};
use serde::{Deserialize, Serialize};

use crate::eyes::{self, EyesError};
use crate::trends::{self, Clip};

/// No more of a clip than this is taken apart, in seconds.
pub const MOST_SECONDS: f64 = 180.0;

/// The longest side of a sheet, which is what Claude is shown at most.
const SHEET: u32 = 1280;
/// How wide the picture of a shot is on the page.
const PICTURE: u32 = 360;
/// The sound is measured at so many samples a second.
const RATE: u32 = 16_000;
/// A silence between two phrases counts from here on, in seconds.
const PAUSE: f64 = 0.5;
/// And one inside what is said parts it into two phrases.
const BREATH: f64 = 0.35;

/// How a shot begins.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Joint {
    /// It is the first.
    #[default]
    First,
    /// From one frame to the next.
    Cut,
    /// Over several frames: a dissolve, a wipe, a whip of the camera.
    Soft,
}

/// A stretch of the clip between two cuts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shot {
    /// Seconds into the clip.
    pub start: f64,
    /// Seconds into the clip.
    pub end: f64,
    /// How it begins.
    pub joint: Joint,
    /// What it shows, in a few words.
    pub name: String,
    /// What happens in it.
    pub what: String,
    /// A frame of it.
    pub picture: PathBuf,
}

/// Something said, or a silence that matters.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    /// Seconds into the clip.
    pub start: f64,
    /// Seconds into the clip.
    pub end: f64,
    /// Nobody speaks.
    pub pause: bool,
    /// Who speaks.
    pub who: String,
    /// The words.
    pub text: String,
    /// How it is said, or what is seen meanwhile.
    pub how: String,
    /// What it does to whoever watches.
    pub why: String,
}

/// A clip taken apart.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Breakdown {
    /// Its page.
    pub link: String,
    /// Whose it is.
    pub owner: String,
    /// How long it is, and how much of it was taken apart.
    pub seconds: f64,
    /// See `seconds`.
    pub looked: f64,
    /// How many frames were looked at.
    pub frames: usize,
    /// How many there are to a second.
    pub rate: f64,
    /// What holds whoever watches.
    pub hold: String,
    /// The shots, in order.
    pub shots: Vec<Shot>,
    /// What is said, and the silences that matter, in order.
    pub lines: Vec<Line>,
    /// What to use in a film of one's own.
    pub take: Vec<String>,
    /// What has to be one's own.
    pub change: Vec<String>,
}

const FILE: &str = "breakdown.json";

impl Breakdown {
    /// How long a shot is, taken all together.
    pub fn usual(&self) -> f64 {
        self.looked / self.shots.len().max(1) as f64
    }

    /// When the first word is said.
    pub fn first_word(&self) -> Option<f64> {
        let first = self.lines.iter().find(|line| !line.pause);
        first.map(|line| line.start)
    }

    /// How long nobody speaks where it matters.
    pub fn silent(&self) -> f64 {
        let pauses = self.lines.iter().filter(|line| line.pause);
        pauses.map(|line| line.end - line.start).sum()
    }
}

/// A word heard in the clip, in seconds into it.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    /// Seconds into the clip.
    pub start: f64,
    /// Seconds into the clip.
    pub end: f64,
    /// With the punctuation that follows it.
    pub text: String,
}

/// What is being done, for whoever waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// The clip is brought here.
    Fetching,
    /// Every frame is read.
    Frames,
    /// What is said is written down.
    Speech,
    /// Claude looks at this part of so many.
    Watching(usize, usize),
    /// Claude says what it comes to.
    Concluding,
}

/// Why a clip was not taken apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Instagram no longer gives it.
    NotFetched,
    /// It would not open, or could not be kept: why.
    Failed(String),
    /// Claude did not manage.
    Eyes(EyesError),
}

impl From<EyesError> for Trouble {
    fn from(error: EyesError) -> Trouble {
        Trouble::Eyes(error)
    }
}

/// Where what is kept of `clip` is, under `root`.
fn place(root: &Path, clip: &Clip) -> Option<PathBuf> {
    trends::plain_code(&clip.link).map(|name| root.join(name))
}

/// What was made of `clip` before.
pub fn kept(root: &Path, clip: &Clip) -> Option<Breakdown> {
    let text = std::fs::read_to_string(place(root, clip)?.join(FILE)).ok()?;
    serde_json::from_str(&text)
        .inspect_err(|error| log::warn!("breakdown: {error}"))
        .ok()
}

/// Takes `clip` apart and keeps what comes of it under `root`. The clip
/// itself is brought here for as long as that takes. `hear` writes down what
/// is said in a file of so many seconds.
pub fn study(
    clip: &Clip,
    root: &Path,
    language: &str,
    hear: impl FnOnce(&Path, f64) -> Result<Vec<Word>, String>,
    now: &dyn Fn(Stage),
    cancel: &AtomicBool,
) -> Result<Breakdown, Trouble> {
    let folder = place(root, clip).ok_or(Trouble::NotFetched)?;
    let work = folder.join("work");
    // What a stopped run left.
    let _ = std::fs::remove_dir_all(&work);
    now(Stage::Fetching);
    let video = trends::fetch_video(clip, &work, cancel);
    let made = if video.is_file() {
        take_apart(&video, &folder, &work, language, hear, now, cancel)
    } else {
        Err(Trouble::NotFetched)
    };
    if let Err(error) = std::fs::remove_dir_all(&work)
        && work.exists()
    {
        log::warn!("breakdown: {}: {error}", work.display());
    }
    stopped(cancel)?;
    let mut made = made?;
    made.link.clone_from(&clip.link);
    made.owner.clone_from(&clip.owner);
    serde_json::to_vec_pretty(&made)
        .map_err(|error| error.to_string())
        .and_then(|text| std::fs::write(folder.join(FILE), text).map_err(|error| error.to_string()))
        .map_err(Trouble::Failed)?;
    Ok(made)
}

fn stopped(cancel: &AtomicBool) -> Result<(), Trouble> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Trouble::Eyes(EyesError::Cancelled));
    }
    Ok(())
}

/// [`study`] of the file `video`: the pictures of the shots go to `folder`,
/// what is only needed meanwhile to `work`.
fn take_apart(
    video: &Path,
    folder: &Path,
    work: &Path,
    language: &str,
    hear: impl FnOnce(&Path, f64) -> Result<Vec<Word>, String>,
    now: &dyn Fn(Stage),
    cancel: &AtomicBool,
) -> Result<Breakdown, Trouble> {
    now(Stage::Frames);
    let seen = read_frames(video, work, cancel)?;
    let mut shots = shots(&seen);

    now(Stage::Speech);
    let has_sound = concat_media::probe(video).is_ok_and(|info| info.audio.is_some());
    let mut beats = Vec::new();
    if has_sound {
        let words = hear(video, seen.looked).map_err(Trouble::Failed)?;
        stopped(cancel)?;
        let sound = sound(video, seen.looked).map_err(Trouble::Failed)?;
        beats = lay_out(&words, &sound, seen.looked);
    }

    let parts = parts(&shots, &seen.sheets);
    let mut told = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        now(Stage::Watching(index + 1, parts.len()));
        told.push(eyes::watch(
            video, &shots, part, &beats, seen.rate, language, cancel,
        )?);
    }
    let mut moments = Vec::new();
    let mut missed = Vec::new();
    let mut real = vec![true; shots.len()];
    for part in told {
        for about in part.shots {
            let Some(at) = about.number.checked_sub(1).filter(|at| *at < shots.len()) else {
                continue;
            };
            // The first has nothing before it to belong to.
            real[at] = about.real || at == 0;
            shots[at].name = about.name;
            shots[at].what = about.what;
        }
        missed.extend(part.missed);
        moments.extend(part.moments);
    }
    let mut shots = joined(shots, &real);
    for cut in missed {
        split(&mut shots, cut);
    }

    now(Stage::Concluding);
    let end = eyes::conclude(&shots, &moments, &beats, seen.looked, language, cancel)?;
    for (index, shot) in shots.iter_mut().enumerate() {
        let picture = folder.join(format!("{:03}.jpg", index + 1));
        let middle = (shot.start + shot.end) / 2.0;
        let made = crate::media::still_at(&video.to_string_lossy(), middle, PICTURE)
            .and_then(|frame| concat_media::jpeg(&frame, 3).map_err(crate::media::describe))
            .and_then(|bytes| std::fs::write(&picture, bytes).map_err(|error| error.to_string()));
        match made {
            Ok(()) => shot.picture = picture,
            Err(error) => log::warn!("breakdown: shot {}: {error}", index + 1),
        }
    }
    Ok(Breakdown {
        seconds: seen.seconds,
        looked: seen.looked,
        frames: seen.times.len(),
        rate: seen.rate,
        hold: end.hold,
        shots,
        lines: lines(&beats, end.beats),
        take: end.take,
        change: end.change,
        ..Breakdown::default()
    })
}

/// A sheet: frames one after another, row by row.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sheet {
    /// When its first and its last frame are shown.
    pub first: f64,
    /// See `first`.
    pub last: f64,
    pub frames: usize,
    pub columns: usize,
    pub file: PathBuf,
}

/// Every frame of a clip.
struct Seen {
    seconds: f64,
    looked: f64,
    rate: f64,
    times: Vec<f64>,
    marks: Vec<Vec<f32>>,
    sheets: Vec<Sheet>,
}

/// How `frames` of a picture `shape` times as wide as it is tall are laid on
/// a sheet: the columns, and how wide and tall each is.
fn layout(frames: usize, shape: f64) -> (usize, u32, u32) {
    let side = f64::from(SHEET);
    let (columns, width) = (1..=frames.max(1))
        .map(|columns| {
            let rows = frames.max(1).div_ceil(columns);
            let width = (side / columns as f64).min(side / rows as f64 * shape);
            (columns, width)
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or((1, side));
    let even = |length: f64| ((length as u32) & !1).max(2);
    (columns, even(width), even(width / shape))
}

/// Reads every frame of `video` and writes them to `work` as sheets, a
/// second to each.
fn read_frames(video: &Path, work: &Path, cancel: &AtomicBool) -> Result<Seen, Trouble> {
    let fail = |error| Trouble::Failed(crate::media::describe(error));
    let info = concat_media::probe(video).map_err(fail)?;
    let stream = info.require_video().map_err(fail)?;
    let rate = stream.frame_rate.fps().as_f64().clamp(1.0, 240.0);
    let shape = f64::from(stream.width.max(1)) / f64::from(stream.height.max(1));
    let (columns, width, height) = layout(rate.ceil() as usize, shape);
    let room = columns * (SHEET / height).max(1) as usize;
    let options = DecodeOptions::default().scaled_to(width, height);
    let mut decoder = Decoder::open(video, &options).map_err(fail)?;
    let mut seen = Seen {
        seconds: 0.0,
        looked: 0.0,
        rate,
        times: Vec::new(),
        marks: Vec::new(),
        sheets: Vec::new(),
    };
    let mut held: Vec<(f64, Frame)> = Vec::new();
    let mut begins = None;
    while let Some(frame) = decoder.next_frame().map_err(fail)? {
        stopped(cancel)?;
        let after = seen.times.last().map_or(0.0, |last| last + 1.0 / rate);
        let shown = decoder.position().map(|position| position.as_f64());
        // A clip's clock need not begin at nought.
        let begins = *begins.get_or_insert(shown.unwrap_or(0.0));
        let time = shown.map_or(after, |shown| (shown - begins).max(0.0));
        if time >= MOST_SECONDS {
            break;
        }
        let new = held
            .first()
            .is_some_and(|(first, _)| first.floor() != time.floor());
        if new || held.len() >= room {
            seen.sheets
                .push(sheet(&held, columns, work, seen.sheets.len())?);
            held.clear();
        }
        seen.times.push(time);
        seen.marks.push(marks(&frame));
        held.push((time, frame));
    }
    if !held.is_empty() {
        seen.sheets
            .push(sheet(&held, columns, work, seen.sheets.len())?);
    }
    let Some(last) = seen.times.last() else {
        return Err(Trouble::Failed("no frames".to_owned()));
    };
    seen.looked = last + 1.0 / rate;
    let whole = info.duration.map_or(0.0, |duration| duration.as_f64());
    seen.seconds = whole.max(seen.looked);
    Ok(seen)
}

/// Writes `held` to `work` as the sheet of number `at`.
fn sheet(held: &[(f64, Frame)], columns: usize, work: &Path, at: usize) -> Result<Sheet, Trouble> {
    let (wide, tall) = (held[0].1.width() as usize, held[0].1.height() as usize);
    let rows = held.len().div_ceil(columns);
    let stride = wide * columns * 4;
    let mut pixels = vec![0u8; stride * tall * rows];
    for (index, (_, frame)) in held.iter().enumerate() {
        let left = index % columns * wide * 4;
        let top = index / columns * tall;
        for (row, line) in frame.pixels().chunks_exact(wide * 4).enumerate() {
            let begin = (top + row) * stride + left;
            pixels[begin..begin + line.len()].copy_from_slice(line);
        }
    }
    let file = work.join(format!("sheet {:03}.jpg", at + 1));
    Frame::from_rgba((wide * columns) as u32, (tall * rows) as u32, pixels)
        .ok_or_else(|| "a sheet of no size".to_owned())
        .and_then(|frame| concat_media::jpeg(&frame, 3).map_err(crate::media::describe))
        .and_then(|bytes| std::fs::write(&file, bytes).map_err(|error| error.to_string()))
        .map_err(Trouble::Failed)?;
    Ok(Sheet {
        first: held[0].0,
        last: held[held.len() - 1].0,
        frames: held.len(),
        columns,
        file,
    })
}

/// How many steps of brightness a colour is counted in.
const STEPS: usize = 8;

/// How the colours of `frame` are spread, a quarter of the picture at a
/// time. All of it comes to one.
fn marks(frame: &Frame) -> Vec<f32> {
    let (wide, tall) = (frame.width() as usize, frame.height() as usize);
    let mut counts = vec![0u32; 4 * 3 * STEPS];
    for (y, line) in frame.pixels().chunks_exact(wide * 4).enumerate() {
        for (x, pixel) in line.chunks_exact(4).enumerate() {
            let quarter = usize::from(y * 2 >= tall) * 2 + usize::from(x * 2 >= wide);
            for (colour, value) in pixel[..3].iter().enumerate() {
                let step = usize::from(*value) * STEPS / 256;
                counts[(quarter * 3 + colour) * STEPS + step] += 1;
            }
        }
    }
    let all = (wide * tall * 3).max(1) as f32;
    counts.iter().map(|count| *count as f32 / all).collect()
}

/// How much of the picture is another one: 0 the same, 1 all of it.
fn apart(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f32>() / 2.0
}

fn median(mut values: Vec<f32>) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f32::total_cmp);
    values[values.len() / 2]
}

/// The frames a new shot begins at, and how. `rate` is how many frames there
/// are to a second.
fn joints(marks: &[Vec<f32>], rate: f64) -> Vec<(usize, Joint)> {
    /// The least a cut changes, and how much more than the frames around it.
    const CUT: f32 = 0.16;
    const ABOVE: f32 = 3.0;
    /// The least a slow change comes to.
    const SOFT: f32 = 0.30;
    let count = marks.len();
    // What changed on the way to each frame.
    let steps: Vec<f32> = (0..count)
        .map(|at| match at {
            0 => 0.0,
            at => apart(&marks[at - 1], &marks[at]),
        })
        .collect();
    let mut found: Vec<(usize, Joint)> = Vec::new();
    let mut flash_until = 0;
    for at in 1..count {
        let close = found.last().is_some_and(|(last, _)| at - last < 3);
        if steps[at] < CUT || close || at <= flash_until {
            continue;
        }
        let around = (at.saturating_sub(8)..(at + 9).min(count))
            .filter(|other| *other != at && *other > 0)
            .map(|other| steps[other])
            .collect();
        if steps[at] < median(around) * ABOVE {
            continue;
        }
        // A flash goes back to what was there before it.
        let back = (at + 1..(at + 5).min(count))
            .find(|later| apart(&marks[at - 1], &marks[*later]) < steps[at] * 0.4);
        match back {
            Some(later) => flash_until = later,
            None => found.push((at, Joint::Cut)),
        }
    }
    // What changes slowly: a stretch that ends far from where it began, went
    // there straight, and is still before and after.
    let cuts: Vec<usize> = found.iter().map(|(at, _)| *at).collect();
    let still = ((rate * 0.2).round() as usize).max(2);
    for length in [0.3, 0.6, 1.0].map(|seconds| ((rate * seconds).round() as usize).max(3)) {
        let mut at = still;
        while at + length + still < count {
            let (from, to) = (at, at + length);
            at += 1;
            let near = found
                .iter()
                .any(|(joint, _)| *joint + length > from && *joint <= to + length);
            if near || cuts.iter().any(|cut| *cut >= from && *cut <= to) {
                continue;
            }
            let whole = apart(&marks[from], &marks[to]);
            let way: f32 = steps[from + 1..=to].iter().sum();
            let before = apart(&marks[from - still], &marks[from]);
            let after = apart(&marks[to], &marks[to + still]);
            if whole > SOFT && whole > way * 0.6 && before.max(after) < whole * 0.25 {
                // It begins where half of it is over.
                let (old, new) = (&marks[from - still], &marks[to + still]);
                let half = (from..=to + still)
                    .find(|frame| apart(old, &marks[*frame]) >= apart(old, new) / 2.0);
                found.push((half.unwrap_or(from + length / 2), Joint::Soft));
                at = to;
            }
        }
    }
    found.sort_by_key(|(at, _)| *at);
    found
}

fn shots(seen: &Seen) -> Vec<Shot> {
    let mut begins = vec![(0, Joint::First)];
    begins.extend(joints(&seen.marks, seen.rate));
    let ends = begins
        .iter()
        .skip(1)
        .map(|(at, _)| seen.times[*at])
        .chain([seen.looked]);
    begins
        .iter()
        .zip(ends)
        .map(|((at, joint), end)| Shot {
            start: seen.times[*at],
            end,
            joint: *joint,
            ..Shot::default()
        })
        .collect()
}

/// `shots` with those that are not `real` put to the ones before them.
fn joined(shots: Vec<Shot>, real: &[bool]) -> Vec<Shot> {
    let mut out: Vec<Shot> = Vec::new();
    for (shot, real) in shots.into_iter().zip(real) {
        match out.last_mut() {
            Some(before) if !real => before.end = shot.end,
            _ => out.push(shot),
        }
    }
    out
}

/// Puts a cut that was not found into `shots`, unless there is one already
/// as good as there.
fn split(shots: &mut Vec<Shot>, cut: eyes::MissedCut) {
    const NEAR: f64 = 0.15;
    let within = |shot: &Shot| cut.second > shot.start + NEAR && cut.second < shot.end - NEAR;
    let Some(at) = shots.iter().position(within) else {
        return;
    };
    let after = Shot {
        start: cut.second,
        end: shots[at].end,
        joint: Joint::Cut,
        name: cut.name,
        what: cut.what,
        picture: PathBuf::new(),
    };
    shots[at].end = cut.second;
    shots.insert(at + 1, after);
}

/// What Claude is shown in one question.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Part {
    pub sheets: Vec<Sheet>,
    /// The seconds shown large, each with the row of its shot.
    pub large: Vec<(usize, f64)>,
    /// The rows of the shots that begin in it.
    pub shots: Vec<usize>,
}

/// The seconds of `shot` shown large.
fn large(shot: &Shot) -> Vec<f64> {
    let length = shot.end - shot.start;
    let mut seconds = match length {
        ..0.8 => vec![0.5],
        0.8..2.0 => vec![0.15, 0.85],
        _ => vec![0.08, 0.5, 0.92],
    };
    for share in &mut seconds {
        *share = shot.start + *share * length;
    }
    // What the first seconds do decides whether anybody stays.
    let early = [0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0];
    seconds.extend(
        early
            .into_iter()
            .filter(|second| (shot.start..shot.end - 0.05).contains(second)),
    );
    seconds.sort_by(f64::total_cmp);
    seconds.dedup_by(|a, b| (*a - *b).abs() < 0.2);
    seconds
}

/// Divides `sheets` and the shots into questions that Claude can look at
/// with care.
fn parts(shots: &[Shot], sheets: &[Sheet]) -> Vec<Part> {
    const MOST: usize = 45;
    let mut parts = vec![Part::default()];
    let mut next = 0;
    for sheet in sheets {
        let mut large_here = Vec::new();
        let mut shots_here = Vec::new();
        while let Some(shot) = shots.get(next).filter(|shot| shot.start <= sheet.last) {
            large_here.extend(large(shot).into_iter().map(|second| (next, second)));
            shots_here.push(next);
            next += 1;
        }
        let held = parts
            .last()
            .map_or(0, |part| part.sheets.len() + part.large.len());
        if held > 0 && held + 1 + large_here.len() > MOST {
            parts.push(Part::default());
        }
        if let Some(part) = parts.last_mut() {
            part.sheets.push(sheet.clone());
            part.large.extend(large_here);
            // A second of nothing but cuts could hold more than fits.
            part.large
                .truncate(eyes::MOST_PICTURES.saturating_sub(part.sheets.len()));
            part.shots.extend(shots_here);
        }
    }
    parts
}

/// A phrase or a silence, as it was measured.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Beat {
    pub start: f64,
    pub end: f64,
    /// Empty for a silence.
    pub text: String,
    /// Louder or quieter than the clip's speech usually is, in decibels.
    pub louder: f64,
    /// Letters a second.
    pub pace: f64,
    /// How high the voice is, in hertz; nothing where none was made out.
    pub pitch: Option<f64>,
    /// How far it rises from the phrase's beginning to its end, in
    /// semitones.
    pub rises: Option<f64>,
}

impl Beat {
    pub(crate) fn pause(&self) -> bool {
        self.text.is_empty()
    }
}

/// The sound of `video`, one voice of it, at [`RATE`].
fn sound(video: &Path, seconds: f64) -> Result<Vec<f32>, String> {
    let options = AudioOptions {
        duration: Some(seconds),
        rate: RATE,
        channels: 1,
        format: SampleFormat::F32,
        ..AudioOptions::default()
    };
    AudioDecoder::open(video, &options)
        .and_then(|mut decoder| decoder.collect_f32())
        .map_err(crate::media::describe)
}

/// The words as phrases with the silences between them, measured in `sound`.
fn lay_out(words: &[Word], sound: &[f32], seconds: f64) -> Vec<Beat> {
    let mut beats: Vec<Beat> = Vec::new();
    for word in words {
        let text = word.text.trim();
        if text.is_empty() || word.start >= seconds {
            continue;
        }
        let goes_on = beats.last().is_some_and(|beat| {
            word.start - beat.end < BREATH && !beat.text.ends_with(['.', '?', '!', '…'])
        });
        match beats.last_mut() {
            Some(beat) if goes_on => {
                beat.text.push(' ');
                beat.text.push_str(text);
                beat.end = word.end.clamp(beat.end, seconds.max(beat.end));
            }
            _ => beats.push(Beat {
                start: word.start,
                end: word.end.clamp(word.start, seconds),
                text: text.to_owned(),
                ..Beat::default()
            }),
        }
    }
    let cut = |from: f64, to: f64| {
        let at = |second: f64| ((second * f64::from(RATE)) as usize).min(sound.len());
        &sound[at(from)..at(to).max(at(from))]
    };
    let usual = median(
        beats
            .iter()
            .map(|beat| loudness(cut(beat.start, beat.end)) as f32)
            .collect(),
    );
    let mut out: Vec<Beat> = Vec::new();
    // The voice need not begin at once; that silence is one too.
    let mut last = 0.0;
    for mut beat in beats {
        if beat.start - last >= PAUSE {
            out.push(Beat {
                start: last,
                end: beat.start,
                louder: loudness(cut(last, beat.start)) - f64::from(usual),
                ..Beat::default()
            });
        }
        let heard = cut(beat.start, beat.end);
        beat.louder = loudness(heard) - f64::from(usual);
        let letters = beat.text.chars().filter(|letter| letter.is_alphabetic());
        beat.pace = letters.count() as f64 / (beat.end - beat.start).max(0.1);
        (beat.pitch, beat.rises) = melody(heard);
        last = beat.end;
        out.push(beat);
    }
    if !out.is_empty() && seconds - last >= PAUSE {
        out.push(Beat {
            start: last,
            end: seconds,
            louder: loudness(cut(last, seconds)) - f64::from(usual),
            ..Beat::default()
        });
    }
    out
}

/// How loud `sound` is, in decibels; never below -80.
fn loudness(sound: &[f32]) -> f64 {
    if sound.is_empty() {
        return -80.0;
    }
    let power: f64 = sound.iter().map(|sample| f64::from(*sample).powi(2)).sum();
    (10.0 * (power / sound.len() as f64).max(1e-8).log10()).max(-80.0)
}

/// How high the voice in `sound` is, in hertz, and how many semitones it
/// rises to its end.
fn melody(sound: &[f32]) -> (Option<f64>, Option<f64>) {
    /// Forty milliseconds, every twenty.
    const WINDOW: usize = 640;
    let heights: Vec<f32> = sound
        .windows(WINDOW)
        .step_by(WINDOW / 2)
        .filter_map(height)
        .collect();
    if heights.len() < 4 {
        return (None, None);
    }
    let third = heights.len() / 3;
    let rises = (third >= 3).then(|| {
        let first = f64::from(median(heights[..third].to_vec()));
        let last = f64::from(median(heights[heights.len() - third..].to_vec()));
        12.0 * (last / first).log2()
    });
    (Some(f64::from(median(heights))), rises)
}

/// How high the voice in `window` is, in hertz, when there is one: how far
/// the sound has to be moved to fall on itself again.
fn height(window: &[f32]) -> Option<f32> {
    // From 400 down to 70 hertz.
    let lags = RATE as usize / 400..=RATE as usize / 70;
    let kept = window.len().checked_sub(*lags.end())?;
    let energy = |part: &[f32]| part.iter().map(|sample| sample * sample).sum::<f32>();
    let own = energy(&window[..kept]);
    if own / (kept as f32) < 1e-5 {
        return None;
    }
    let alike: Vec<f32> = lags
        .clone()
        .map(|lag| {
            let moved = &window[lag..lag + kept];
            let both: f32 = window[..kept].iter().zip(moved).map(|(a, b)| a * b).sum();
            both / (own * energy(moved)).sqrt().max(1e-9)
        })
        .collect();
    let best = alike.iter().copied().fold(0.0, f32::max);
    if best < 0.6 {
        return None;
    }
    // Twice as far fits as well; the nearest that nearly does is the voice.
    // A peak, for right beside no move at all everything is alike.
    let at = (1..alike.len() - 1).find(|at| {
        alike[*at] > best * 0.9 && alike[*at] >= alike[at - 1] && alike[*at] >= alike[at + 1]
    })?;
    Some(RATE as f32 / (lags.start() + at) as f32)
}

/// The beats with what Claude said of them; a silence it finds nothing in is
/// left out.
fn lines(beats: &[Beat], told: Vec<eyes::ToldBeat>) -> Vec<Line> {
    let mut out: Vec<Line> = beats
        .iter()
        .map(|beat| Line {
            start: beat.start,
            end: beat.end,
            pause: beat.pause(),
            text: beat.text.clone(),
            ..Line::default()
        })
        .collect();
    let mut matters: Vec<bool> = beats.iter().map(|beat| !beat.pause()).collect();
    for about in told {
        let Some(at) = about.number.checked_sub(1).filter(|at| *at < out.len()) else {
            continue;
        };
        matters[at] |= about.matters;
        out[at].who = about.who;
        out[at].how = about.how;
        out[at].why = about.why;
    }
    let mut matters = matters.into_iter();
    out.retain(|_| matters.next().unwrap_or(true));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(value: u8) -> Vec<f32> {
        let pixels = [value, value, value, 255].repeat(16 * 16);
        marks(&Frame::from_rgba(16, 16, pixels).unwrap())
    }

    /// Something between two pictures, `share` of it the second.
    fn between(a: &[f32], b: &[f32], share: f32) -> Vec<f32> {
        a.iter()
            .zip(b)
            .map(|(a, b)| a * (1.0 - share) + b * share)
            .collect()
    }

    #[test]
    fn a_cut_is_found_and_a_flash_is_none() {
        let (dark, light) = (plain(10), plain(200));
        let mut marks = vec![dark.clone(); 30];
        marks[12] = light.clone();
        marks.extend(vec![light; 30]);
        assert_eq!(joints(&marks, 30.0), [(30, Joint::Cut)]);
    }

    #[test]
    fn a_dissolve_is_one_joint() {
        let (dark, light) = (plain(10), plain(200));
        let mut marks = vec![dark.clone(); 30];
        marks.extend((1..15).map(|at| between(&dark, &light, at as f32 / 15.0)));
        marks.extend(vec![light; 30]);
        let found = joints(&marks, 30.0);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].1, Joint::Soft);
        assert!((33..42).contains(&found[0].0), "{found:?}");
    }

    #[test]
    fn a_sheet_has_room_for_a_second() {
        for frames in [24, 25, 30, 50, 60] {
            for shape in [9.0 / 16.0, 1.0, 16.0 / 9.0] {
                let (columns, width, height) = layout(frames, shape);
                let rows = frames.div_ceil(columns) as u32;
                assert!(columns as u32 * width <= SHEET && rows * height <= SHEET);
                assert!(width >= 80, "{frames} {shape}: {width}");
            }
        }
    }

    #[test]
    fn every_shot_and_sheet_is_in_one_part() {
        let shots: Vec<Shot> = (0..40)
            .map(|at| Shot {
                start: f64::from(at) * 1.5,
                end: f64::from(at + 1) * 1.5,
                ..Shot::default()
            })
            .collect();
        let sheets: Vec<Sheet> = (0..60)
            .map(|at| Sheet {
                first: f64::from(at),
                last: f64::from(at) + 0.96,
                frames: 24,
                columns: 8,
                file: PathBuf::new(),
            })
            .collect();
        let parts = parts(&shots, &sheets);
        assert!(parts.len() > 1);
        let all: Vec<usize> = parts.iter().flat_map(|part| part.shots.clone()).collect();
        assert_eq!(all, (0..40).collect::<Vec<_>>());
        assert_eq!(
            parts.iter().map(|part| part.sheets.len()).sum::<usize>(),
            60
        );
        for part in &parts {
            assert!(part.sheets.len() + part.large.len() <= eyes::MOST_PICTURES);
        }
    }

    #[test]
    fn a_shot_that_is_none_goes_to_the_one_before() {
        let shot = |start, end| Shot {
            start,
            end,
            ..Shot::default()
        };
        let shots = joined(
            vec![shot(0.0, 1.0), shot(1.0, 2.0), shot(2.0, 3.0)],
            &[true, false, true],
        );
        assert_eq!(shots, [shot(0.0, 2.0), shot(2.0, 3.0)]);
    }

    #[test]
    fn a_missed_cut_parts_a_shot_once() {
        let mut shots = vec![Shot {
            end: 5.0,
            ..Shot::default()
        }];
        for second in [2.6, 2.65, 4.95, 7.0] {
            let (name, what) = (String::new(), String::new());
            split(&mut shots, eyes::MissedCut { second, name, what });
        }
        let ends: Vec<f64> = shots.iter().map(|shot| shot.end).collect();
        assert_eq!(ends, [2.6, 5.0]);
    }

    /// `seconds` of a voice at `pitch`, with its overtones.
    fn voice(pitch: f32, seconds: f32, loud: f32) -> Vec<f32> {
        (0..(seconds * RATE as f32) as usize)
            .map(|at| {
                let turn = at as f32 / RATE as f32 * pitch * std::f32::consts::TAU;
                loud * (turn.sin() + 0.5 * (turn * 2.0).sin() + 0.3 * (turn * 3.0).sin())
            })
            .collect()
    }

    #[test]
    fn words_become_phrases_with_their_silences() {
        let word = |start, end, text: &str| Word {
            start,
            end,
            text: text.to_owned(),
        };
        let mut sound = voice(200.0, 1.0, 0.2);
        sound.extend(vec![0.0; RATE as usize * 2]);
        sound.extend(voice(110.0, 1.0, 0.05));
        let words = [
            word(0.0, 0.4, "Wer"),
            word(0.45, 1.0, "ist das?"),
            word(3.0, 4.0, "Niemand."),
        ];
        let beats = lay_out(&words, &sound, 4.0);
        assert_eq!(beats.len(), 3);
        assert_eq!(beats[0].text, "Wer ist das?");
        assert!(beats[1].pause() && (beats[1].end - beats[1].start - 2.0).abs() < 1e-9);
        assert!((beats[0].pitch.unwrap() - 200.0).abs() < 5.0, "{beats:?}");
        assert!((beats[2].pitch.unwrap() - 110.0).abs() < 4.0, "{beats:?}");
        assert!((beats[0].louder - beats[2].louder - 12.0).abs() < 1.0);
    }

    #[test]
    fn a_silence_nothing_is_made_of_is_left_out() {
        let beats = [
            Beat {
                text: "Ja.".to_owned(),
                ..Beat::default()
            },
            Beat::default(),
            Beat::default(),
        ];
        let told = |number, matters| eyes::ToldBeat {
            number,
            matters,
            ..eyes::ToldBeat::default()
        };
        let lines = lines(&beats, vec![told(2, false), told(3, true), told(9, true)]);
        assert_eq!(lines.len(), 2);
        assert!(!lines[0].pause && lines[1].pause);
    }

    /// Takes the frames and the sound of `CONCAT_TEST_CLIP` apart and prints
    /// what was found; it needs FFmpeg.
    #[test]
    fn a_clip_of_ones_own_is_measured() {
        let Some(video) = std::env::var_os("CONCAT_TEST_CLIP").map(PathBuf::from) else {
            return;
        };
        let work = std::env::temp_dir().join(format!("breakdown-{}", std::process::id()));
        let work = std::env::var_os("CONCAT_TEST_OUT").map_or(work, PathBuf::from);
        std::fs::create_dir_all(&work).unwrap();
        let begun = std::time::Instant::now();
        let seen = read_frames(&video, &work, &AtomicBool::new(false)).unwrap();
        println!(
            "{} frames, {:.3} a second, {:.2} of {:.2} s, {} sheets, took {:?}",
            seen.times.len(),
            seen.rate,
            seen.looked,
            seen.seconds,
            seen.sheets.len(),
            begun.elapsed()
        );
        assert_eq!(
            seen.sheets.iter().map(|sheet| sheet.frames).sum::<usize>(),
            seen.times.len()
        );
        let shots = shots(&seen);
        for shot in &shots {
            println!("{:7.2} {:7.2} {:?}", shot.start, shot.end, shot.joint);
        }
        let sound = sound(&video, seen.looked).unwrap();
        println!("sound {:.2} s", sound.len() as f64 / f64::from(RATE));
        println!("parts {}", parts(&shots, &seen.sheets).len());
        if std::env::var_os("CONCAT_TEST_CLAUDE").is_some() {
            let words = std::env::var("CONCAT_TEST_WORDS").unwrap_or_default();
            let hear = |_: &Path, _: f64| {
                Ok(words
                    .lines()
                    .filter_map(|line| {
                        let mut cells = line.splitn(3, '\t');
                        Some(Word {
                            start: cells.next()?.parse().ok()?,
                            end: cells.next()?.parse().ok()?,
                            text: cells.next()?.to_owned(),
                        })
                    })
                    .collect())
            };
            let begun = std::time::Instant::now();
            let made = take_apart(
                &video,
                &work,
                &work,
                "Russian",
                hear,
                &|stage| println!("{stage:?} {:?}", begun.elapsed()),
                &AtomicBool::new(false),
            )
            .unwrap();
            println!("{}", serde_json::to_string_pretty(&made).unwrap());
        }
    }
}
