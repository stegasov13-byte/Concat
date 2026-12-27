// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The people and places kept for more than one film.
//!
//! Each is a folder with its picture and what belongs to it: the prompt it
//! was made from, and whose voice it is. A project takes a copy, so what is
//! changed or taken away here changes no film.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FILE: &str = "kept.json";

/// A person or a place.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// Its folder's name, which is its own.
    #[serde(skip)]
    pub id: String,
    /// What it is called.
    pub name: String,
    /// `character`, `location` or what else a card's kind may be.
    pub kind: String,
    /// The prompt it was made from.
    pub prompt: String,
    /// The voice that speaks it, by its name.
    pub voice: String,
    /// The picture's file, in the folder; [`Shelf::keep`] says which.
    pub picture: String,
}

/// All that is kept, in a folder of the program's.
#[derive(Clone, Debug)]
pub struct Shelf {
    folder: PathBuf,
}

impl Shelf {
    /// What is kept under `data`, the program's own folder.
    pub fn open(data: &Path) -> Shelf {
        Shelf {
            folder: data.join("library"),
        }
    }

    /// Everything there is, by its name.
    pub fn all(&self) -> Vec<Kept> {
        let mut all: Vec<Kept> = std::fs::read_dir(&self.folder)
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let text = std::fs::read_to_string(entry.path().join(FILE)).ok()?;
                let mut kept: Kept = serde_json::from_str(&text).ok()?;
                kept.id = entry.file_name().to_string_lossy().into_owned();
                self.picture(&kept).is_file().then_some(kept)
            })
            .collect();
        all.sort_by_key(|kept| (kept.name.to_lowercase(), kept.id.clone()));
        all
    }

    /// The picture of `kept`.
    pub fn picture(&self, kept: &Kept) -> PathBuf {
        // Only ever a file of its folder, whatever the text says.
        let name = Path::new(&kept.picture).file_name().unwrap_or_default();
        self.folder.join(&kept.id).join(name)
    }

    /// Keeps `kept` with a copy of `picture`.
    pub fn keep(&self, mut kept: Kept, picture: &Path) -> std::io::Result<()> {
        let stem = crate::projects::folder_name(&kept.name);
        std::fs::create_dir_all(&self.folder)?;
        let folder = (1..1000)
            .map(|number| match number {
                1 => self.folder.join(&stem),
                number => self.folder.join(format!("{stem} {number}")),
            })
            .find(|folder| !folder.exists())
            .ok_or_else(|| std::io::Error::other("no free name"))?;
        std::fs::create_dir(&folder)?;
        let extension = picture
            .extension()
            .map(|extension| extension.to_string_lossy().into_owned())
            .unwrap_or_else(|| "png".to_owned());
        kept.picture = format!("picture.{extension}");
        std::fs::copy(picture, folder.join(&kept.picture))
            .and_then(|_| {
                let text = serde_json::to_string_pretty(&kept)?;
                std::fs::write(folder.join(FILE), text)
            })
            .inspect_err(|_| {
                let _ = std::fs::remove_dir_all(&folder);
            })
    }

    /// Takes one away. The films it is in keep their copy.
    pub fn remove(&self, id: &str) -> std::io::Result<()> {
        // A name of a folder in ours, not a way out of it.
        let name = Path::new(id).file_name().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "no such folder")
        })?;
        let folder = self.folder.join(name);
        if !folder.join(FILE).is_file() {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        std::fs::remove_dir_all(folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_kept_is_there_until_it_is_taken_away() {
        let data = tempfile::tempdir().expect("a folder");
        let picture = data.path().join("mila.jpg");
        std::fs::write(&picture, "x").expect("written");
        let shelf = Shelf::open(data.path());
        let mila = Kept {
            name: "Mila".into(),
            kind: "character".into(),
            prompt: "28, brown hair".into(),
            voice: "Lena".into(),
            ..Kept::default()
        };
        shelf.keep(mila.clone(), &picture).expect("kept");
        shelf.keep(mila, &picture).expect("kept");
        let all = shelf.all();
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].id, "Mila 2");
        assert_eq!(all[0].voice, "Lena");
        assert!(shelf.picture(&all[0]).ends_with("Mila/picture.jpg"));
        assert!(shelf.remove("../library").is_err());
        shelf.remove("Mila").expect("gone");
        assert_eq!(shelf.all().len(), 1);
    }
}
