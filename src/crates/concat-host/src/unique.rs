//! Copies of a finished export that differ in speed and size: the
//! "uniquifier" beside the export's own settings.
//!
//! A copy is the written file played a little faster or slower and drawn a
//! little larger or smaller, on black, and nothing else: colour, picture
//! and pitch are left alone. Every frame of the file is in every copy
//! exactly once: the copy's rate follows its speed, where keeping the rate
//! would drop frames from a faster copy and repeat them in a slower one.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use concat_core::Halt;
use concat_core::time::Rational;
use concat_export::{ClipKind, ExportClip, ExportRequest};
use concat_render::WgpuCompositor;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::export::{Progress, VideoCodec, run_on};

/// The stage a copy reports under.
pub const COPYING: &str = "copying";

/// Speed and size of each copy, in hundredths, in the order they are made.
const SHAPES: [(i64, i64); 5] = [(105, 96), (96, 102), (96, 90), (103, 93), (98, 104)];

/// The most copies one export makes.
pub const MOST: usize = SHAPES.len();

/// One copy to make.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Copy {
    /// The file to write.
    pub output: String,
    /// Its speed, in hundredths.
    pub speed: i64,
    /// Its size, in hundredths; under a hundred there is black round it.
    pub zoom: i64,
}

/// The first `count` copies of the export at `original`, beside it, each
/// under a name no file has yet.
pub fn plan(original: &Path, count: usize) -> Vec<Copy> {
    let stem = original
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let free = |number: usize| -> PathBuf {
        let named =
            |tail: String| original.with_file_name(format!("{stem}_unik{number}{tail}.mp4"));
        std::iter::once(named(String::new()))
            .chain((2..).map(|again| named(format!("-{again}"))))
            .find(|path| !path.exists())
            .unwrap_or_else(|| named(String::new()))
    };
    SHAPES
        .iter()
        .take(count)
        .enumerate()
        .map(|(index, &(speed, zoom))| Copy {
            output: free(index + 1).to_string_lossy().into_owned(),
            speed,
            zoom,
        })
        .collect()
}

/// The render that makes `copy` of `original`, which `export` wrote and
/// which holds `frames` frames.
fn request(export: &ExportRequest, original: &str, frames: usize, copy: &Copy) -> ExportRequest {
    let speed = Rational::new(copy.speed, 100);
    let rate = Rational::new(export.rate_num, export.rate_den.max(1)) * speed;
    let length = Rational::from_int(frames as i64) / rate;
    let mut clip = ExportClip::blank(ClipKind::Video, 0.0, length.as_f64(), 0);
    clip.path = original.to_owned();
    clip.speed = speed.as_f64();
    clip.scale = copy.zoom as f64 / 100.0;
    clip.media_width = Some(export.width);
    clip.media_height = Some(export.height);
    ExportRequest {
        output: copy.output.clone(),
        rate_num: rate.numerator(),
        rate_den: rate.denominator(),
        codec: VideoCodec::H264,
        ten_bit: false,
        hdr: false,
        happy_one: false,
        color_space: concat_export::ColorSpace::Sdr,
        effect_time_offset: 0.0,
        canvas: [0, 0, 0, 255],
        clips: vec![clip],
        resume: None,
        ..export.clone()
    }
}

/// Makes `copies` of `original`, which `export` wrote, one after another.
/// `lend` gives a device to draw each on, where there is one to lend.
pub fn make(
    export: &ExportRequest,
    original: &str,
    copies: &[Copy],
    mut lend: impl FnMut() -> Option<WgpuCompositor>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<(), Halt> {
    if copies.is_empty() {
        return Ok(());
    }
    let frames = concat_media::even::frames(Path::new(original))
        .map_err(|error| Halt::Failed(error.to_string()))?;
    let all = (frames * copies.len()) as i64;
    for (index, copy) in copies.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(Halt::Cancelled);
        }
        let before = (index * frames) as i64;
        run_on(
            &request(export, original, frames, copy),
            lend(),
            cancel,
            |step| {
                progress(Progress {
                    frame: before + step.frame.clamp(0, frames as i64),
                    total: all,
                    stage: COPYING,
                });
            },
        )
        .map_err(|halt| match halt {
            Halt::Failed(error) => Halt::Failed(format!("_unik{}: {error}", index + 1)),
            cancelled => cancelled,
        })?;
    }
    Ok(())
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

    #[test]
    fn copies_are_named_beside_the_export_and_over_nothing() {
        let dir = tempfile::tempdir().expect("a folder");
        let original = dir.path().join("Rolik.mp4");
        std::fs::write(dir.path().join("Rolik_unik1.mp4"), b"there").expect("written");
        let copies = plan(&original, 9);
        assert_eq!(copies.len(), MOST);
        assert!(copies[0].output.ends_with("Rolik_unik1-2.mp4"));
        assert!(copies[1].output.ends_with("Rolik_unik2.mp4"));
        let mut shapes: Vec<_> = copies.iter().map(|copy| (copy.speed, copy.zoom)).collect();
        shapes.sort_unstable();
        shapes.dedup();
        assert_eq!(shapes.len(), MOST, "no two alike");
    }
}
