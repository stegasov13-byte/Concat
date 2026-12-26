// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! A scene's folder: what one generated clip is made from.
//!
//! The folder holds `prompt.txt`, the pictures `img1`, `img2`, ..., the
//! sounds `audio1_name`, `audio2_name`, ... and `scene.json` with the
//! model, length, shape and resolution. The prompt names the files by
//! number, `@Image1` and `@Audio2`, and a site numbers what it is given in
//! the order it is given: so every number up to the highest must have its
//! file, and one that is missing is named rather than counted past.
//!
//! A person's own files are never changed: a scene is put together from
//! copies, in a folder that was not there before.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The picture files a scene takes.
pub const IMAGES: &[&str] = &["png", "jpg", "jpeg", "webp"];

/// The sound files a scene takes.
pub const SOUNDS: &[&str] = &["wav", "mp3"];

/// The scene's prompt, by name.
const PROMPT: &str = "prompt.txt";

/// The scene's settings, by name.
const SETTINGS: &str = "scene.json";

/// How many files a folder is searched through before it is taken for the
/// wrong folder.
const MOST_FILES: usize = 20_000;

/// What stopped a scene from being read or made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SceneError {
    /// The folder has no prompt, or an empty one.
    NoPrompt,
    /// A folder of this name is there already; nothing is written over.
    Exists(String),
    /// The folder holds too many files to search.
    TooMany,
    /// A file could not be read or written: which, and why.
    File(String),
}

fn failed(path: &Path) -> impl FnOnce(std::io::Error) -> SceneError + '_ {
    move |error| SceneError::File(format!("{}: {error}", path.display()))
}

/// What a prompt's reference stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// `@Image1`: a file `img1`.
    Image,
    /// `@Audio1`: a file `audio1_name`.
    Audio,
}

impl Kind {
    /// Both, in the order they are listed.
    pub const ALL: [Kind; 2] = [Kind::Image, Kind::Audio];

    /// The word a prompt uses for it.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Image => "Image",
            Kind::Audio => "Audio",
        }
    }

    /// What the scene's files of this kind start with.
    pub fn stem(self) -> &'static str {
        match self {
            Kind::Image => "img",
            Kind::Audio => "audio",
        }
    }

    /// The files it can be.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Kind::Image => IMAGES,
            Kind::Audio => SOUNDS,
        }
    }

    /// Whether `path` is a file of this kind, by its extension.
    pub fn takes(self, path: &Path) -> bool {
        path.extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                self.extensions()
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(extension))
            })
    }
}

/// One of a prompt's references: `@Image2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Reference {
    /// A picture or a sound.
    pub kind: Kind,
    /// Its number, from one.
    pub number: u32,
}

impl std::fmt::Display for Reference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "@{}{}", self.kind.word(), self.number)
    }
}

/// A run of digits at the start of `text`, as a number from one.
fn number(text: &str) -> Option<u32> {
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok().filter(|number| *number > 0)
}

/// Every reference of `prompt`, each once, pictures first. `@Image 1` is
/// `@Image1`, as the sites read it.
pub fn references(prompt: &str) -> Vec<Reference> {
    let mut found = BTreeSet::new();
    for kind in Kind::ALL {
        let mark = format!("@{}", kind.word());
        for (at, _) in prompt.match_indices(&mark) {
            let rest = &prompt[at + mark.len()..];
            let rest = rest.strip_prefix(char::is_whitespace).unwrap_or(rest);
            if let Some(number) = number(rest) {
                found.insert(Reference { kind, number });
            }
        }
    }
    found.into_iter().collect()
}

fn shape() -> String {
    "9:16".to_owned()
}

fn resolution() -> String {
    "480P".to_owned()
}

/// What a scene is generated with: `scene.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// The network, by the name its site gives it. Empty until chosen: it
    /// is always the person's choice.
    #[serde(default)]
    pub model: String,
    /// The clip's length in seconds; zero until chosen.
    #[serde(default)]
    pub duration: u32,
    /// The picture's shape, `9:16`.
    #[serde(default = "shape")]
    pub ratio: String,
    /// The picture's size, `480P`.
    #[serde(default = "resolution")]
    pub resolution: String,
    /// Whether it may cost credits. Off, a clip with any price is not sent.
    #[serde(default)]
    pub paid: bool,
    /// The most credits it may cost when it may cost any.
    #[serde(default)]
    pub limit: u32,
    /// The clip on the timeline it was made to take the place of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
    /// What else the file says, kept as it is.
    #[serde(flatten)]
    pub rest: serde_json::Map<String, serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            model: String::new(),
            duration: 0,
            ratio: shape(),
            resolution: resolution(),
            paid: false,
            limit: 0,
            replaces: None,
            rest: serde_json::Map::new(),
        }
    }
}

impl Settings {
    /// Writes them into the scene at `folder`, whole or not at all.
    pub fn save(&self, folder: &Path) -> Result<(), SceneError> {
        let path = folder.join(SETTINGS);
        let text = serde_json::to_string_pretty(self)
            .map_err(|error| SceneError::File(error.to_string()))?;
        let aside = folder.join(".scene.json.new");
        std::fs::write(&aside, text).map_err(failed(&aside))?;
        std::fs::rename(&aside, &path).map_err(failed(&path))
    }
}

/// One number of a scene, and its file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// Which it is.
    pub reference: Reference,
    /// The scene's file for it; none when it is missing.
    pub file: Option<PathBuf>,
    /// Whether the prompt mentions it.
    pub asked: bool,
}

/// A scene as its folder holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    /// The folder.
    pub folder: PathBuf,
    /// The words of `prompt.txt`.
    pub prompt: String,
    /// The settings, the defaults where the folder has none yet.
    pub settings: Settings,
    /// Every number up to the highest used, pictures first.
    pub links: Vec<Link>,
}

impl Scene {
    /// Reads the scene in `folder`.
    pub fn open(folder: &Path) -> Result<Scene, SceneError> {
        let prompt = folder.join(PROMPT);
        let prompt = match std::fs::read_to_string(&prompt) {
            Ok(text) if text.trim().is_empty() => return Err(SceneError::NoPrompt),
            Ok(text) => text.trim().to_owned(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(SceneError::NoPrompt);
            }
            Err(error) => return Err(failed(&prompt)(error)),
        };
        let path = folder.join(SETTINGS);
        let settings = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|error| SceneError::File(format!("{SETTINGS}: {error}")))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(error) => return Err(failed(&path)(error)),
        };
        let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
            .map_err(failed(folder))?
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.is_file())
            .collect();
        files.sort();
        Ok(Scene {
            links: links(&prompt, &files),
            folder: folder.to_owned(),
            prompt,
            settings,
        })
    }

    /// The folder's own name.
    pub fn name(&self) -> String {
        self.folder
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// How many of its numbers have no file.
    pub fn missing(&self) -> usize {
        self.links.iter().filter(|link| link.file.is_none()).count()
    }

    /// Whether it can be generated: every file there, a model and a length
    /// chosen.
    pub fn ready(&self) -> bool {
        self.missing() == 0
            && !self.settings.model.is_empty()
            && self.settings.duration > 0
            && (!self.settings.paid || self.settings.limit > 0)
    }

    /// The scene's files of `kind`, with their numbers.
    pub fn files(&self, kind: Kind) -> Vec<(u32, PathBuf)> {
        self.links
            .iter()
            .filter(|link| link.reference.kind == kind)
            .filter_map(|link| Some((link.reference.number, link.file.clone()?)))
            .collect()
    }
}

/// Which number a scene's file is, by its name.
fn numbered(path: &Path) -> Option<Reference> {
    let stem = path.file_stem()?.to_str()?;
    Kind::ALL.into_iter().find_map(|kind| {
        let number = number(stem.strip_prefix(kind.stem())?)?;
        kind.takes(path).then_some(Reference { kind, number })
    })
}

/// Every number up to the highest the prompt or the files use, with its
/// file. The first by name where two files share a number.
fn links(prompt: &str, files: &[PathBuf]) -> Vec<Link> {
    let asked = references(prompt);
    let held: Vec<(Reference, &PathBuf)> = files
        .iter()
        .filter_map(|file| Some((numbered(file)?, file)))
        .collect();
    let mut links = Vec::new();
    for kind in Kind::ALL {
        let most = asked
            .iter()
            .chain(held.iter().map(|(reference, _)| reference))
            .filter(|reference| reference.kind == kind)
            .map(|reference| reference.number)
            .max()
            .unwrap_or(0)
            // A number typed wrong is not a list of a million rows.
            .min(99);
        links.extend((1..=most).map(|number| {
            let reference = Reference { kind, number };
            Link {
                reference,
                file: held
                    .iter()
                    .find(|(held, _)| *held == reference)
                    .map(|(_, file)| (*file).clone()),
                asked: asked.contains(&reference),
            }
        }));
    }
    links
}

/// The pictures and sounds in `folder` and the folders inside it, sorted
/// by path. A `.webp` beside a `.png` of the same name is the same picture
/// and is left out.
pub fn gather(folder: &Path) -> Result<(Vec<PathBuf>, Vec<PathBuf>), SceneError> {
    let mut files = Vec::new();
    let mut folders = vec![folder.to_owned()];
    let mut seen = 0;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).map_err(failed(&folder))? {
            let Ok(entry) = entry else { continue };
            seen += 1;
            if seen > MOST_FILES {
                return Err(SceneError::TooMany);
            }
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            // By the entry itself, so a link to a folder above is not
            // followed round and round.
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => folders.push(entry.path()),
                Ok(kind) if kind.is_file() => files.push(entry.path()),
                _ => {}
            }
        }
    }
    files.sort();
    let of = |kind: Kind| -> Vec<PathBuf> {
        files
            .iter()
            .filter(|file| kind.takes(file))
            .cloned()
            .collect()
    };
    let mut images = of(Kind::Image);
    let is = |file: &Path, extension: &str| {
        file.extension()
            .is_some_and(|held| held.eq_ignore_ascii_case(extension))
    };
    let pngs: BTreeSet<PathBuf> = images
        .iter()
        .filter(|file| is(file, "png"))
        .map(|file| file.with_extension(""))
        .collect();
    images.retain(|file| !is(file, "webp") || !pngs.contains(&file.with_extension("")));
    Ok((images, of(Kind::Audio)))
}

/// Makes the scene `name` in `parent` from copies of `files`, and reads it
/// back. A folder already there is left alone; one that could not be
/// finished is taken away again.
pub fn build(
    parent: &Path,
    name: &str,
    prompt: &str,
    settings: &Settings,
    files: &[(Reference, PathBuf)],
) -> Result<Scene, SceneError> {
    let folder = parent.join(crate::projects::folder_name(name));
    match std::fs::create_dir(&folder) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(SceneError::Exists(folder.display().to_string()));
        }
        Err(error) => return Err(failed(&folder)(error)),
    }
    let made = fill(&folder, prompt, settings, files).and_then(|()| Scene::open(&folder));
    if made.is_err()
        && let Err(error) = std::fs::remove_dir_all(&folder)
    {
        log::warn!(
            "scene: {} was not finished and could not be removed: {error}",
            folder.display()
        );
    }
    made
}

/// A piece of a clip that is to be made anew.
pub struct Piece<'a> {
    /// The clip's file.
    pub clip: &'a Path,
    /// The second of it the piece starts at.
    pub from: f64,
    /// And ends at.
    pub to: f64,
    /// What has to be different, in the person's words.
    pub note: &'a str,
    /// The piece on the timeline.
    pub item: &'a str,
}

/// The shortest clip the networks make, in seconds.
const SHORTEST: f64 = 4.0;

/// Makes a scene in `parent` for `piece` of the clip that `scene` made:
/// the same pictures and sounds, the frame the piece follows on from, and
/// a prompt that asks for the piece alone. The network is not chosen: that
/// is the person's to do.
pub fn build_piece(parent: &Path, scene: &Scene, piece: &Piece) -> Result<Scene, SceneError> {
    std::fs::create_dir_all(parent).map_err(failed(parent))?;
    let mut files: Vec<(Reference, PathBuf)> = Kind::ALL
        .into_iter()
        .flat_map(|kind| {
            scene
                .files(kind)
                .into_iter()
                .map(move |(number, file)| (Reference { kind, number }, file))
        })
        .collect();
    let mut follows = String::new();
    // Beside the scene, for as long as it takes to copy it in.
    let still = parent.join(format!(".before-{}.png", std::process::id()));
    if piece.from > 0.1 {
        let picture = |error: String| SceneError::File(format!("{}: {error}", still.display()));
        let frame = crate::media::still_at(&piece.clip.to_string_lossy(), piece.from - 0.05, 1080)
            .map_err(picture)?;
        let bytes = crate::media::encode_png(&frame).map_err(picture)?;
        std::fs::write(&still, bytes).map_err(failed(&still))?;
        let reference = Reference {
            kind: Kind::Image,
            number: scene.files(Kind::Image).len() as u32 + 1,
        };
        files.push((reference, still.clone()));
        follows = format!(
            " {reference} is the last frame before it: begin exactly there, with the same \
             people, clothes, place, light and camera."
        );
    }
    let length = (piece.to - piece.from).max(SHORTEST).ceil();
    let prompt = format!(
        "{}\n\nREPLACEMENT OF ONE PART. Everything above describes the whole scene. Generate only \
         what happens in it from second {:.1} to second {:.1}, as one clip of {length:.0} \
         seconds.{follows}\nWhat has to be different this time: {}",
        scene.prompt,
        piece.from,
        piece.to,
        piece.note.trim(),
    );
    let settings = Settings {
        duration: length as u32,
        ratio: scene.settings.ratio.clone(),
        resolution: scene.settings.resolution.clone(),
        replaces: Some(piece.item.to_owned()),
        ..Settings::default()
    };
    let mut number = 1;
    let made = loop {
        let name = format!("{} piece {number}", scene.name());
        match build(parent, &name, &prompt, &settings, &files) {
            Err(SceneError::Exists(_)) if number < 1000 => number += 1,
            made => break made,
        }
    };
    let _ = std::fs::remove_file(&still);
    made
}

fn fill(
    folder: &Path,
    prompt: &str,
    settings: &Settings,
    files: &[(Reference, PathBuf)],
) -> Result<(), SceneError> {
    for (reference, file) in files {
        let copy = folder.join(copied(*reference, file));
        std::fs::copy(file, &copy).map_err(failed(file))?;
    }
    let path = folder.join(PROMPT);
    std::fs::write(&path, prompt.trim()).map_err(failed(&path))?;
    settings.save(folder)
}

/// What the copy of `file` is called in a scene: `img2.png`, or
/// `audio1_leo.wav`, a sound keeping its name so its speaker can be read
/// off it.
fn copied(reference: Reference, file: &Path) -> String {
    let extension = file
        .extension()
        .map(|extension| extension.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let number = reference.number;
    match reference.kind {
        Kind::Image => format!("img{number}.{extension}"),
        Kind::Audio => {
            let stem = file
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            // A file from another scene has a number of its own already.
            let name = stem
                .strip_prefix("audio")
                .map(|rest| rest.trim_start_matches(|c: char| c.is_ascii_digit()))
                .and_then(|rest| rest.strip_prefix('_'))
                .unwrap_or(&stem);
            format!("audio{number}_{name}.{extension}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(number: u32) -> Reference {
        Reference {
            kind: Kind::Image,
            number,
        }
    }

    fn audio(number: u32) -> Reference {
        Reference {
            kind: Kind::Audio,
            number,
        }
    }

    fn folder(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a folder");
        for (name, text) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("made");
            std::fs::write(path, text).expect("written");
        }
        dir
    }

    #[test]
    fn references_are_read_once_each_and_in_order() {
        assert_eq!(
            references("Leo is @Image2, room @Image 1. @Audio1 speaks; @Image2 again, @Image, @me"),
            vec![image(1), image(2), audio(1)]
        );
        assert_eq!(references("@Image12"), vec![image(12)]);
        assert_eq!(references("@Image0 @Image99999999999"), vec![]);
    }

    #[test]
    fn a_missing_file_is_named() {
        let dir = folder(&[
            ("prompt.txt", "@Image1 @Image3 @Audio2"),
            ("img1.png", ""),
            ("img3.webp", ""),
            ("audio2_leo.wav", ""),
            ("notes.txt", ""),
        ]);
        let scene = Scene::open(dir.path()).expect("a scene");
        let missing: Vec<String> = scene
            .links
            .iter()
            .filter(|link| link.file.is_none())
            .map(|link| link.reference.to_string())
            .collect();
        // Neither gap is asked for, and both would shift what comes after.
        assert_eq!(missing, ["@Image2", "@Audio1"]);
        assert_eq!(scene.missing(), 2);
        assert!(!scene.ready());
    }

    #[test]
    fn ten_is_after_two() {
        let files: Vec<PathBuf> = ["img10.png", "img2.png"]
            .iter()
            .map(PathBuf::from)
            .collect();
        let links = links("", &files);
        assert_eq!(links.len(), 10);
        assert_eq!(links[1].file.as_deref(), Some(Path::new("img2.png")));
        assert_eq!(links[9].file.as_deref(), Some(Path::new("img10.png")));
    }

    #[test]
    fn a_folder_without_a_prompt_is_not_a_scene() {
        let dir = folder(&[("img1.png", "")]);
        assert_eq!(Scene::open(dir.path()), Err(SceneError::NoPrompt));
        std::fs::write(dir.path().join("prompt.txt"), " \n").expect("written");
        assert_eq!(Scene::open(dir.path()), Err(SceneError::NoPrompt));
    }

    #[test]
    fn settings_keep_what_they_do_not_know() {
        let dir = folder(&[
            ("prompt.txt", "a street"),
            (
                "scene.json",
                r#"{"model": "HappyWan", "duration": 27, "seed": 5}"#,
            ),
        ]);
        let mut scene = Scene::open(dir.path()).expect("a scene");
        assert!(scene.ready());
        assert_eq!(scene.settings.ratio, "9:16");
        assert!(!scene.settings.paid, "free until the person says otherwise");
        scene.settings.paid = true;
        scene.settings.save(dir.path()).expect("saved");
        let again = Scene::open(dir.path()).expect("a scene");
        assert_eq!(again.settings, scene.settings);
        assert_eq!(again.settings.rest["seed"], 5);
    }

    #[test]
    fn a_scene_is_built_from_copies() {
        let source = folder(&[
            ("faces/leo.PNG", "leo"),
            ("audio4_leo.wav", "words"),
            ("tarik.mp3", "more"),
        ]);
        let parent = tempfile::tempdir().expect("a folder");
        let files = vec![
            (image(1), source.path().join("faces/leo.PNG")),
            (audio(1), source.path().join("audio4_leo.wav")),
            (audio(2), source.path().join("tarik.mp3")),
        ];
        let settings = Settings::default();
        let prompt = "@Image1 @Audio1 @Audio2";
        let scene = build(parent.path(), "s1", prompt, &settings, &files).expect("built");
        assert_eq!(scene.missing(), 0);
        for name in ["img1.png", "audio1_leo.wav", "audio2_tarik.mp3"] {
            assert!(scene.folder.join(name).is_file(), "{name}");
        }
        assert!(source.path().join("faces/leo.PNG").is_file());
        assert!(matches!(
            build(parent.path(), "s1", prompt, &settings, &files),
            Err(SceneError::Exists(_))
        ));
        assert!(scene.folder.join("img1.png").is_file(), "left alone");
    }

    #[test]
    fn a_scene_that_fails_leaves_nothing() {
        let parent = tempfile::tempdir().expect("a folder");
        let files = vec![(image(1), parent.path().join("not there.png"))];
        assert!(build(parent.path(), "s1", "@Image1", &Settings::default(), &files).is_err());
        assert!(!parent.path().join("s1").exists());
    }

    #[test]
    fn a_picture_saved_twice_is_offered_once() {
        let dir = folder(&[
            ("a.png", ""),
            ("a.webp", ""),
            ("b.webp", ""),
            ("in/c.jpg", ""),
            ("in/d.wav", ""),
            (".hidden/e.png", ""),
        ]);
        let (images, sounds) = gather(dir.path()).expect("gathered");
        let names = |files: &[PathBuf]| -> Vec<String> {
            files
                .iter()
                .map(|file| {
                    file.strip_prefix(dir.path())
                        .expect("inside")
                        .to_string_lossy()
                        .replace('\\', "/")
                })
                .collect()
        };
        assert_eq!(names(&images), ["a.png", "b.webp", "in/c.jpg"]);
        assert_eq!(names(&sounds), ["in/d.wav"]);
    }
}
