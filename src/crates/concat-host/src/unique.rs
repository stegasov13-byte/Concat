// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Versions of a finished clip that differ from it a little: the
//! "uniquifier" beside the export's own settings.
//!
//! Each version is made of the finished file itself, never of another
//! version. What changes in version `k` is the `k`th of each list below,
//! the lists going round; their lengths share no factor for tempo and
//! size, so no two of ninety versions have the same pair.

use std::collections::BTreeMap;
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use concat_core::Halt;
use concat_media::variant::{self, Change, Clock};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::export::Progress;

/// The stage a version reports under.
pub const COPYING: &str = "copying";

/// The most versions one export makes.
pub const MOST: usize = 10;

/// Tempo, in thousandths.
const SPEED: [i64; 10] = [1010, 980, 1020, 990, 1030, 970, 1015, 985, 1025, 975];
/// The picture's size in the frame.
const ZOOM: [f64; 9] = [0.96, 0.975, 0.945, 0.97, 0.95, 0.98, 0.955, 0.965, 0.94];
const CONTRAST: [f64; 7] = [1.01, 0.985, 1.02, 0.99, 1.015, 0.98, 1.005];
const SATURATION: [f64; 5] = [1.02, 0.975, 1.03, 0.985, 1.01];
/// Loudness, in decibels.
const GAIN: [f64; 6] = [-0.4, -0.7, -0.3, -0.9, -0.5, -0.2];
/// Seconds cut off the start.
const HEAD: [f64; 7] = [0.05, 0.1, 0.03, 0.08, 0.12, 0.06, 0.04];
/// Where the smaller picture sits, across and down.
const PLACE: [(f64, f64); 4] = [(0.1, 0.17), (0.9, 0.17), (0.1, 0.83), (0.9, 0.83)];
/// Seconds cut off the end.
const TAIL: f64 = 0.04;

/// What version `number` changes, the first being 1.
pub fn change(number: u32) -> Change {
    fn at<T: std::marker::Copy>(list: &[T], number: u32) -> T {
        list[(number.max(1) as usize - 1) % list.len()]
    }
    Change {
        speed: at(&SPEED, number),
        zoom: at(&ZOOM, number),
        contrast: at(&CONTRAST, number),
        saturation: at(&SATURATION, number),
        gain_db: at(&GAIN, number),
        head: at(&HEAD, number),
        tail: TAIL,
        place: at(&PLACE, number),
    }
}

/// One version to make.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Copy {
    /// The file to write.
    pub output: String,
    /// Which version it is; see [`change`].
    pub number: u32,
}

/// The versions to make of one clip, and where the last number is kept.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Batch {
    /// In the order they are made.
    pub copies: Vec<Copy>,
    /// The file the numbers are kept in.
    pub counter: PathBuf,
    /// What the numbers belong to: the project's folder, or a clip's own
    /// name where there is no project.
    pub owner: String,
}

/// The file the numbers are kept in, in the program's own folder: a
/// project is not touched by what is made of its export.
pub fn counter(config: &Path) -> PathBuf {
    config.join("versions.json")
}

fn numbers(counter: &Path) -> BTreeMap<String, u32> {
    std::fs::read_to_string(counter)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Writes down that version `number` of `owner` is there.
fn count(counter: &Path, owner: &str, number: u32) -> std::io::Result<()> {
    let mut numbers = numbers(counter);
    let last = numbers.entry(owner.to_owned()).or_default();
    *last = number.max(*last);
    if let Some(folder) = counter.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let aside = counter.with_extension("json.new");
    std::fs::write(&aside, serde_json::to_vec_pretty(&numbers)?)?;
    std::fs::rename(&aside, counter)
}

/// The next `count` versions of the clip at `original`, into the same
/// folder, each under a name no file has yet.
pub fn plan(original: &Path, count: usize, counter: PathBuf, owner: String) -> Batch {
    let stem = original
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let free = |number: u32| -> PathBuf {
        let named =
            |tail: String| original.with_file_name(format!("{stem}_unik{number}{tail}.mp4"));
        std::iter::once(named(String::new()))
            .chain((2..).map(|again| named(format!("-{again}"))))
            .find(|path| !path.exists())
            .unwrap_or_else(|| named(String::new()))
    };
    let last = numbers(&counter).get(&owner).copied().unwrap_or(0);
    let copies = (1..=count.min(MOST) as u32)
        .map(|ahead| last.saturating_add(ahead))
        .map(|number| Copy {
            output: free(number).to_string_lossy().into_owned(),
            number,
        })
        .collect();
    Batch {
        copies,
        counter,
        owner,
    }
}

/// Sixteen hexadecimal digits nobody has chosen.
fn token() -> String {
    // Seeded afresh by the standard library for every one.
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(
        std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0, |since| since.as_nanos()),
    );
    format!("{:016x}", hasher.finish())
}

/// Makes the versions `batch` names of `original`, one after another. The
/// ones finished before a stop stay and are counted; the one under way
/// leaves nothing behind.
pub fn make(
    original: &str,
    batch: &Batch,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<(), Halt> {
    if batch.copies.is_empty() {
        return Ok(());
    }
    let original = Path::new(original);
    let frames = Clock::read(original)?.frames();
    let total = (frames * batch.copies.len()) as i64;
    for (index, copy) in batch.copies.iter().enumerate() {
        let before = (index * frames) as i64;
        let (now, token) = (concat_log::stamp(), token());
        let tags = [
            ("creation_time", now.as_str()),
            ("comment", &*format!("copy {token}")),
        ];
        variant::write(
            original,
            Path::new(&copy.output),
            &change(copy.number),
            &tags,
            &|| cancel.load(Ordering::Relaxed),
            &mut |done| {
                progress(Progress {
                    frame: before + done.min(frames) as i64,
                    total,
                    stage: COPYING,
                });
            },
        )
        .map_err(|error| match Halt::from(error) {
            Halt::Failed(error) => Halt::Failed(format!("_unik{}: {error}", copy.number)),
            cancelled => cancelled,
        })?;
        if let Err(error) = count(&batch.counter, &batch.owner, copy.number) {
            log::warn!("unique: {}: {error}", batch.counter.display());
        }
    }
    Ok(())
}

/// What became of one version, as its file has it.
#[derive(Clone, Debug)]
pub struct Made {
    /// The file's name.
    pub name: String,
    /// What was changed.
    pub change: Change,
    /// Seconds really cut off the start and the end.
    pub cut: (f64, f64),
    /// Fingerprint of the original and of the version.
    pub hash: (String, String),
    /// Frames a second, before and after.
    pub rate: (f64, f64),
    /// Seconds, before and after.
    pub length: (f64, f64),
}

/// Reads back the versions of `original` that are there.
pub fn report(original: &Path, copies: &[Copy]) -> Result<Vec<Made>, String> {
    if copies.is_empty() {
        return Ok(Vec::new());
    }
    let read = |path: &Path| Clock::read(path).map_err(|error| error.to_string());
    let hash = |path: &Path| fingerprint(path).map_err(|error| error.to_string());
    let (before, hashed) = (read(original)?, hash(original)?);
    copies
        .iter()
        .map(|copy| {
            let path = Path::new(&copy.output);
            let (after, change) = (read(path)?, change(copy.number));
            let cut = before.cut(&change).map_or((0.0, 0.0), |cut| {
                (cut.head, (before.length() - cut.end).max(0.0))
            });
            Ok(Made {
                name: path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                change,
                cut,
                hash: (hashed.clone(), hash(path)?),
                rate: (before.rate(), after.rate()),
                length: (before.length(), after.length()),
            })
        })
        .collect()
}

/// The first sixteen digits of the file's SHA-256.
pub fn fingerprint(path: &Path) -> std::io::Result<String> {
    let mut hasher = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut hasher)?;
    let digest = hasher.finalize();
    Ok(digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The person's own table of the first five.
    #[test]
    fn the_first_five_are_the_ones_asked_for() {
        let table = [
            (1010, 0.96, 1.01, 1.02, -0.4, 0.05, (0.1, 0.17)),
            (980, 0.975, 0.985, 0.975, -0.7, 0.10, (0.9, 0.17)),
            (1020, 0.945, 1.02, 1.03, -0.3, 0.03, (0.1, 0.83)),
            (990, 0.97, 0.99, 0.985, -0.9, 0.08, (0.9, 0.83)),
            (1030, 0.95, 1.015, 1.01, -0.5, 0.12, (0.1, 0.17)),
        ];
        for (number, (speed, zoom, contrast, saturation, gain_db, head, place)) in (1..).zip(table)
        {
            let wanted = Change {
                speed,
                zoom,
                contrast,
                saturation,
                gain_db,
                head,
                tail: 0.04,
                place,
            };
            assert_eq!(change(number), wanted, "version {number}");
        }
    }

    #[test]
    fn tempo_and_size_do_not_come_together_twice_in_ninety() {
        let mut pairs: Vec<_> = (1..=90)
            .map(change)
            .map(|change| (change.speed, change.zoom.to_bits()))
            .collect();
        pairs.sort_unstable();
        pairs.dedup();
        assert_eq!(pairs.len(), 90);
    }

    #[test]
    fn versions_are_named_beside_the_clip_go_on_counting_and_take_no_name() {
        let dir = tempfile::tempdir().expect("a folder");
        let original = dir.path().join("Rolik.mp4");
        let kept = counter(dir.path());
        std::fs::write(dir.path().join("Rolik_unik1.mp4"), b"there").expect("written");
        let first = plan(&original, 5, kept.clone(), "a".into());
        assert_eq!(first.copies.len(), 5);
        assert!(first.copies[0].output.ends_with("Rolik_unik1-2.mp4"));
        assert!(first.copies[1].output.ends_with("Rolik_unik2.mp4"));
        // Nothing is counted until it is there.
        assert_eq!(plan(&original, 5, kept.clone(), "a".into()), first);
        for number in 1..=5 {
            count(&kept, "a", number).expect("counted");
        }
        let second = plan(&original, 5, kept.clone(), "a".into());
        let numbers: Vec<u32> = second.copies.iter().map(|copy| copy.number).collect();
        assert_eq!(numbers, [6, 7, 8, 9, 10]);
        assert_eq!(plan(&original, 1, kept, "b".into()).copies[0].number, 1);
    }

    #[test]
    fn every_token_is_its_own() {
        assert_eq!(token().len(), 16);
        assert_ne!(token(), token());
    }

    /// The whole way with a real clip, whose path is in `CONCAT_UNIQUE`:
    /// five versions into a folder of their own, then one that is stopped.
    #[test]
    #[ignore = "needs a clip"]
    fn a_real_clip_goes_the_whole_way() {
        let clip = PathBuf::from(std::env::var_os("CONCAT_UNIQUE").expect("a clip"));
        let dir = clip.parent().expect("a folder").to_path_buf();
        let count = std::env::var("CONCAT_UNIQUE_COUNT")
            .ok()
            .and_then(|count| count.parse().ok())
            .unwrap_or(5);
        let batch = plan(&clip, count, counter(&dir), "test".into());
        let go = AtomicBool::new(false);
        make(&clip.to_string_lossy(), &batch, &go, &mut |_| {}).expect("made");
        for made in report(&clip, &batch.copies).expect("read back") {
            println!("{made:?}");
        }
        let next = plan(&clip, 1, counter(&dir), "test".into());
        println!("next {:?}", next.copies);
        let stopped = make(&clip.to_string_lossy(), &next, &go, &mut |step| {
            if step.frame == 40 {
                go.store(true, Ordering::Relaxed);
            }
        });
        assert!(matches!(stopped, Err(Halt::Cancelled)), "{stopped:?}");
        assert!(!Path::new(&next.copies[0].output).exists());
        let after = plan(&clip, 1, counter(&dir), "test".into());
        assert_eq!(after, next, "a stopped version is not counted");
    }
}
