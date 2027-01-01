// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Dictation: what is said is written down while it is being said.
//!
//! The window records into a WAV file as it always did. A worker of its own
//! reads that file as it grows, cuts it where the speaker pauses and writes
//! each piece down at once, so that after the last word only the last piece
//! is left to do. The model is read in while the first words are spoken.
//! The fast model hears two languages in one sentence; whisper, without it,
//! is told the language it heard first.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use concat_core::Halt;
use concat_host::AppDirs;
use concat_worker::{Context, Event, Policy};
use serde::{Deserialize, Serialize};

use crate::transcribe::{Transcriber, read_16k};

/// Into so many pieces a second the sound is cut to see how loud it is.
const FRAMES: usize = 50;
/// A pause as long as this ends a piece.
const PAUSE: usize = FRAMES / 2;
/// Of the pause, so much stays with the piece.
const TAIL: usize = FRAMES / 4;
/// Less speech than this is not yet a piece.
const LEAST: usize = FRAMES * 4 / 10;
/// Who never pauses is cut after so long all the same, where it is
/// quietest.
const LONGEST: usize = FRAMES * 12;
/// Silence this long before the first word is let go.
const SILENCE: usize = FRAMES * 2;
/// Quieter than this is never speech.
const QUIET: f32 = 0.004;
/// The header the recorder writes before the sound.
const HEADER: u64 = 44;

/// The dictation job, as the worker table names it.
pub struct Dictate;

/// What a worker needs for it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Order {
    /// [`AppDirs::config`].
    pub config: PathBuf,
    /// [`AppDirs::data`], where the models are.
    pub data: PathBuf,
    /// The recording, which grows; it is over once [`ended`] is there.
    pub path: PathBuf,
    /// The model chosen in Settings, for when the fast one is not here.
    pub model: String,
}

impl concat_worker::Job for Dictate {
    const NAME: &'static str = "dictate";
    type Request = Order;
    /// A piece of what was said.
    type Progress = String;
    type Output = ();

    fn run(order: Order, context: &Context<String>) -> Result<(), Halt> {
        let report = context.reporter();
        listen(&order, &context.cancel_handle(), &mut |said| report(&said))
    }

    /// Nothing is said for as long as the person thinks.
    fn quiet(_last: Option<&String>) -> Duration {
        Duration::from_secs(60 * 60)
    }
}

/// The file whose being there says that `recording` is whole.
pub fn ended(recording: &Path) -> PathBuf {
    recording.with_extension("end")
}

/// Writes down what is said into `path` until it has [`ended`], telling
/// `hear` each piece; in a worker of `program` where there can be one.
pub fn dictate(
    program: Option<&Path>,
    dirs: &AppDirs,
    path: &Path,
    model: &str,
    cancel: &AtomicBool,
    hear: &mut dyn FnMut(String),
) -> Result<(), Halt> {
    let order = Order {
        config: dirs.config.clone(),
        data: dirs.data.clone(),
        path: path.to_owned(),
        model: model.to_owned(),
    };
    let apart = program.and_then(|program| {
        concat_worker::run::<Dictate>(program, &order, &Policy::once(), cancel, |event| {
            if let Event::Progress(said) = event {
                hear(said);
            }
        })
    });
    match apart {
        Some(done) => done,
        None => listen(&order, cancel, hear),
    }
}

/// What writes the pieces down.
enum Engine {
    #[cfg(feature = "parakeet")]
    Fast(Box<crate::parakeet::Parakeet>),
    Whisper(Box<Transcriber>),
}

impl Engine {
    fn open(dirs: &AppDirs) -> Result<Engine, Halt> {
        #[cfg(feature = "parakeet")]
        if crate::parakeet::installed(dirs) {
            let model = crate::parakeet::Parakeet::open(dirs, &mut || ())?;
            return Ok(Engine::Fast(Box::new(model)));
        }
        let _ = dirs;
        Ok(Engine::Whisper(Box::default()))
    }

    /// The words of the sound in `piece`, a file of `seconds`.
    fn write_down(
        &mut self,
        dirs: &AppDirs,
        model: &str,
        piece: &Path,
        seconds: f64,
        cancel: &AtomicBool,
    ) -> Result<String, Halt> {
        let path = piece.to_string_lossy().into_owned();
        match self {
            #[cfg(feature = "parakeet")]
            Engine::Fast(fast) => {
                use crate::words::Recogniser;
                let samples = read_16k(&path, 0.0, None, None)?;
                let words = fast.recognise(&samples, None, cancel, &mut |_| ())?;
                let words: Vec<&str> = words.iter().map(|word| word.text.trim()).collect();
                Ok(words.join(" "))
            }
            Engine::Whisper(whisper) => {
                let _ = cancel;
                whisper.piece(dirs, model, path, seconds)
            }
        }
    }
}

fn listen(order: &Order, cancel: &AtomicBool, hear: &mut dyn FnMut(String)) -> Result<(), Halt> {
    let dirs = AppDirs {
        config: order.config.clone(),
        data: order.data.clone(),
    };
    let mut engine = Engine::open(&dirs)?;
    let failed = |error: std::io::Error| Halt::Failed(format!("the recording: {error}"));
    let mut file = std::fs::File::open(&order.path).map_err(failed)?;
    // The recorder holds back what it writes for a moment, its header too.
    let begun = std::time::Instant::now();
    while file.metadata().map_err(failed)?.len() < HEADER
        && begun.elapsed() < Duration::from_secs(10)
        && !cancel.load(Ordering::Relaxed)
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut rate = [0u8; 4];
    file.seek(SeekFrom::Start(24)).map_err(failed)?;
    file.read_exact(&mut rate).map_err(failed)?;
    let rate = u32::from_le_bytes(rate);
    let frame = (rate as usize / FRAMES).max(1);
    file.seek(SeekFrom::Start(HEADER)).map_err(failed)?;

    let end = ended(&order.path);
    let piece = order.path.with_extension("piece.wav");
    // What was read and not yet written down, and a byte of half a sample.
    let mut held: Vec<i16> = Vec::new();
    let mut bytes: Vec<u8> = Vec::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Halt::Cancelled);
        }
        // Looked for before reading: what is read after it is all there is.
        let over = end.exists();
        file.read_to_end(&mut bytes).map_err(failed)?;
        let whole = bytes.len() / 2 * 2;
        held.extend(
            bytes[..whole]
                .chunks_exact(2)
                .map(|pair| i16::from_le_bytes([pair[0], pair[1]])),
        );
        bytes.drain(..whole);
        while let Some(cut) = cut(&loudness(&held, frame), over) {
            let (until, spoken) = match cut {
                Cut::Piece(frames) => (frames * frame, true),
                Cut::Silence(frames) => (frames * frame, false),
            };
            let taken: Vec<i16> = held.drain(..until.min(held.len())).collect();
            if !spoken {
                continue;
            }
            write_wav(&piece, rate, &taken).map_err(failed)?;
            let seconds = taken.len() as f64 / f64::from(rate.max(1));
            let begun = std::time::Instant::now();
            let said = engine.write_down(&dirs, &order.model, &piece, seconds, cancel);
            let _ = std::fs::remove_file(&piece);
            let said = said?;
            log::info!(
                "dictate: {seconds:.1} s of speech written down in {:.1} s",
                begun.elapsed().as_secs_f64()
            );
            if !said.trim().is_empty() {
                hear(said.trim().to_owned());
            }
        }
        if over {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

/// How loud each whole frame of `samples` is, `0..=1`.
fn loudness(samples: &[i16], frame: usize) -> Vec<f32> {
    samples
        .chunks_exact(frame)
        .map(|frame| {
            let sum: f64 = frame.iter().map(|one| f64::from(*one).powi(2)).sum();
            ((sum / frame.len() as f64).sqrt() / 32_768.0) as f32
        })
        .collect()
}

/// What to do with so many frames from the front.
#[derive(Debug, PartialEq)]
enum Cut {
    Piece(usize),
    Silence(usize),
}

/// Where `frames` may be cut, if anywhere yet; `over` when no more come.
fn cut(frames: &[f32], over: bool) -> Option<Cut> {
    if frames.is_empty() {
        return None;
    }
    let mut sorted = frames.to_vec();
    sorted.sort_by(f32::total_cmp);
    // The room's own sound is what the quietest tenth is. Somebody who
    // speaks without a breath has none, so the loud ones have a say too.
    let room = sorted[sorted.len() / 10] * 3.0;
    let voice = sorted[sorted.len() * 9 / 10] * 0.3;
    let least = room.min(voice).max(QUIET);
    let loud = |level: &f32| *level > least;
    let speech = frames.iter().filter(|level| loud(level)).count();
    let last = frames.iter().rposition(loud);
    let Some(last) = last.filter(|_| speech >= if over { 4 } else { LEAST }) else {
        // A click is no word; a word may have just begun, so its front stays.
        return if over {
            Some(Cut::Silence(frames.len()))
        } else {
            (last.is_none() && frames.len() > SILENCE).then(|| Cut::Silence(frames.len() - TAIL))
        };
    };
    // The first pause counts, not the last: while the model was read in,
    // more was said after it.
    let (mut said, mut quiet) = (0, 0);
    for (at, level) in frames[..=last].iter().enumerate() {
        if !loud(level) {
            quiet += 1;
            continue;
        }
        if quiet > PAUSE && said >= LEAST {
            return Some(Cut::Piece(at - quiet + TAIL));
        }
        quiet = 0;
        said += 1;
    }
    if frames.len() - last > PAUSE {
        return Some(Cut::Piece(last + 1 + TAIL));
    }
    if frames.len() >= LONGEST {
        let quietest = (LONGEST / 2..LONGEST - TAIL).min_by(|a, b| {
            let around = |at: usize| frames[at - 3..at + 3].iter().sum::<f32>();
            around(*a).total_cmp(&around(*b))
        })?;
        return Some(Cut::Piece(quietest));
    }
    over.then_some(Cut::Piece(frames.len()))
}

/// A WAV file of 16-bit mono sound.
fn write_wav(path: &Path, rate: u32, samples: &[i16]) -> std::io::Result<()> {
    let size = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(samples.len() * 2 + HEADER as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + size).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&size.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `seconds` at `level` each.
    fn sound(parts: &[(f64, f32)]) -> Vec<f32> {
        parts
            .iter()
            .flat_map(|(seconds, level)| {
                std::iter::repeat_n(*level, (seconds * FRAMES as f64) as usize)
            })
            .collect()
    }

    #[test]
    fn a_pause_ends_a_piece() {
        let speaking = sound(&[(0.5, 0.001), (2.0, 0.08)]);
        assert_eq!(cut(&speaking, false), None);
        let short = sound(&[(0.5, 0.001), (2.0, 0.08), (0.4, 0.001)]);
        assert_eq!(cut(&short, false), None);
        let paused = sound(&[(0.5, 0.001), (2.0, 0.08), (0.8, 0.001)]);
        assert_eq!(cut(&paused, false), Some(Cut::Piece(125 + TAIL)));
        let went_on = sound(&[(0.5, 0.001), (2.0, 0.08), (0.8, 0.001), (1.0, 0.08)]);
        assert_eq!(cut(&went_on, false), Some(Cut::Piece(125 + TAIL)));
        assert_eq!(cut(&went_on, true), Some(Cut::Piece(125 + TAIL)));
    }

    #[test]
    fn the_end_takes_what_is_left() {
        let speaking = sound(&[(0.2, 0.001), (1.0, 0.08)]);
        assert_eq!(cut(&speaking, true), Some(Cut::Piece(60)));
        assert_eq!(cut(&[], true), None);
    }

    #[test]
    fn silence_is_no_piece() {
        let silent = sound(&[(3.0, 0.001)]);
        assert_eq!(cut(&silent, false), Some(Cut::Silence(150 - TAIL)));
        assert_eq!(cut(&silent, true), Some(Cut::Silence(150)));
        // A loud room is still only a room.
        let fan = sound(&[(3.0, 0.02)]);
        assert!(!matches!(cut(&fan, false), Some(Cut::Silence(_))));
    }

    #[test]
    fn who_never_pauses_is_cut_where_it_is_quietest() {
        let endless = sound(&[(8.0, 0.08), (0.2, 0.01), (5.0, 0.08)]);
        let Some(Cut::Piece(at)) = cut(&endless, false) else {
            panic!("no piece");
        };
        assert!((400..=412).contains(&at), "{at}");
    }

    /// The model of this computer on a real recording, as it would grow:
    /// `DICTATE_DATA` holds the models, `DICTATE_WAV` is 16-bit mono.
    #[test]
    #[ignore = "needs a model and a recording"]
    fn a_recording_is_written_down_as_it_grows() {
        let data = PathBuf::from(std::env::var_os("DICTATE_DATA").expect("DICTATE_DATA"));
        let source = std::env::var_os("DICTATE_WAV").expect("DICTATE_WAV");
        let sound = std::fs::read(source).expect("the recording");
        let rate = u32::from_le_bytes([sound[24], sound[25], sound[26], sound[27]]);
        let folder = std::env::temp_dir().join(format!("dictate-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let path = folder.join("take.wav");
        std::fs::write(&path, &sound[..HEADER as usize]).expect("the header");
        let begun = std::time::Instant::now();
        let growing = path.clone();
        let writer = std::thread::spawn(move || {
            use std::io::Write;
            let mut out = std::fs::OpenOptions::new()
                .append(true)
                .open(&growing)
                .expect("the take");
            for some in sound[HEADER as usize..].chunks(rate as usize / 5) {
                std::thread::sleep(Duration::from_millis(100));
                out.write_all(some).expect("more of it");
            }
            std::fs::write(ended(&growing), b"").expect("the end");
            std::time::Instant::now()
        });
        let order = Order {
            config: folder.clone(),
            data,
            path,
            model: "base".to_owned(),
        };
        let mut said = Vec::new();
        listen(&order, &AtomicBool::new(false), &mut |piece| {
            eprintln!("{:.1} s: {piece}", begun.elapsed().as_secs_f64());
            said.push(piece);
        })
        .expect("written down");
        let over = writer.join().expect("the writer");
        eprintln!("done {:.1} s after the end", over.elapsed().as_secs_f64());
        let _ = std::fs::remove_dir_all(&folder);
        assert!(!said.is_empty());
    }
}
