// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! What Claude goes by: the person's own instruction, and the skills -
//! longer texts of rules, each for one kind of work.
//!
//! The skills are files of the person's in a folder of the program's. They
//! come from the Claude app on this computer, where the person keeps them,
//! or are written in the chat; none are built in. A film is made with a set
//! of them, and every step is given only the parts it needs: all of them
//! with every question would be a book each time.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::steps::Step;

/// The most of the skills one question carries, in characters.
pub const MOST: usize = 160_000;

/// A part of a skill: its name, and which of its sections by their numbers;
/// none for all of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    /// The skill.
    pub skill: &'static str,
    /// Its sections: "4", "5.10".
    pub sections: &'static [&'static str],
}

const fn part(skill: &'static str, sections: &'static [&'static str]) -> Part {
    Part { skill, sections }
}

/// The sets there are, by the names the projects keep.
pub const SETS: &[&str] = &["film", "music", "series", "narrator", "none"];

/// What `step` is given of the skills in `set`. `wan` is whether the clips
/// are made with HappyWan, which has rules of its own.
pub fn parts(set: &str, step: Step, wan: bool) -> Vec<Part> {
    let own: &[Part] = match (set, step) {
        ("none", _) => return Vec::new(),
        ("music", Step::Montage | Step::Publish) => &[],
        ("music", _) => &[part("music-clip-creator", &[])],
        ("series", Step::Story | Step::Board | Step::Video) => &[part("seedance-series", &[])],
        ("narrator", Step::Story | Step::People | Step::Board | Step::Video) => {
            &[part("film-creator-narrator", &[])]
        }
        _ => &[],
    };
    let shared: &[Part] = match step {
        Step::Story if set == "film" || set.is_empty() => &[
            part("scenario", &[]),
            part("film-creator", &["2", "3.0", "3"]),
            part("film-creator-story-intake", &["2.15", "2.16", "2.19"]),
        ],
        Step::Story => &[part("scenario", &[])],
        Step::People => &[
            part("film-creator", &["4.7", "5.10"]),
            part("film-creator-production-prep", &["3.2", "3.2a", "3.3"]),
        ],
        Step::Board => &[
            part("film-creator", &["4"]),
            part(
                "film-creator-production-prep",
                &["4.10", "4.13", "4.14", "4.16"],
            ),
            part("film-creator-acting-edit-gates", &["4.20", "4.21"]),
        ],
        Step::Voice => &[part("film-creator-audio-release-control", &["5.5"])],
        Step::Video if wan => &[part(
            "film-creator",
            &["4.1", "4.2", "4.3", "5.11", "5.11b", "6"],
        )],
        Step::Video => &[part("film-creator", &["4.1", "4.2", "4.3", "5.0", "6"])],
        Step::Montage => &[part("reel-subtitles", &[]), part("film-creator", &["4.9"])],
        Step::Publish => &[
            part("film-creator-audio-release-control", &["9"]),
            part("unikalizator", &[]),
        ],
    };
    // A music clip is made by its own rules, but for the cut and after.
    if set == "music" && own.len() == 1 {
        return own.to_vec();
    }
    own.iter().chain(shared).copied().collect()
}

/// How deep a heading is, and its text; nothing for any other line.
fn heading(line: &str) -> Option<(usize, &str)> {
    let deep = line.chars().take_while(|letter| *letter == '#').count();
    let text = line.get(deep..)?.strip_prefix(' ')?;
    (deep > 0 && deep < 7).then_some((deep, text.trim()))
}

/// The number a heading begins with: "4" of "4. Camera", "5.11a".
fn number(heading: &str) -> &str {
    let first = heading.split_whitespace().next().unwrap_or_default();
    let first = first
        .trim_start_matches('§')
        .trim_end_matches(['.', ')', ':']);
    if first.starts_with(|letter: char| letter.is_ascii_digit()) {
        first
    } else {
        ""
    }
}

/// The sections of `text` whose headings bear one of `numbers`, each to the
/// next heading as high as its own. "5.0" is the section 5 without those
/// under it that are another network's.
pub fn sections(text: &str, numbers: &[&str]) -> String {
    if numbers.is_empty() {
        return text.to_owned();
    }
    let mut kept = String::new();
    let mut within: Option<usize> = None;
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if !fenced && let Some((deep, title)) = heading(line) {
            let numbered = number(title);
            if within.is_some_and(|held| deep <= held) {
                within = None;
            }
            let general = numbers.contains(&"5.0");
            if general && numbered.starts_with("5.11") {
                within = None;
                continue;
            }
            if within.is_none()
                && !numbered.is_empty()
                && (numbers.contains(&numbered)
                    || general && (numbered == "5" || numbered.starts_with("5.")))
            {
                within = Some(deep);
            }
        }
        if within.is_some() {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    kept
}

/// The front matter's end: what a skill's file says about itself is not
/// part of its rules.
fn body(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---") else {
        return text;
    };
    rest.find("\n---")
        .and_then(|at| rest[at + 4..].split_once('\n'))
        .map_or(text, |(_, body)| body)
}

/// A name a file can have, and nothing outside its folder.
fn plain(name: &str) -> String {
    crate::projects::folder_name(name.trim())
}

/// The person's skills, in a folder of the program's.
#[derive(Clone, Debug)]
pub struct Skills {
    folder: PathBuf,
}

impl Skills {
    /// Those kept under `data`, the program's own folder.
    pub fn open(data: &Path) -> Skills {
        Skills {
            folder: data.join("skills"),
        }
    }

    /// Where they are, for the person to look at.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Their names, in order.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.folder)
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
            .filter_map(|path| Some(path.file_stem()?.to_string_lossy().into_owned()))
            .collect();
        names.sort();
        names
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.join(format!("{}.md", plain(name)))
    }

    /// The text of the skill `name`; none when there is no such one.
    pub fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.path(name)).ok()
    }

    /// Writes the skill `name` as the person wants it. What was there is
    /// kept, so that it can be had back.
    pub fn edit(&self, name: &str, text: &str) -> std::io::Result<()> {
        match self.read(name) {
            Some(held) if held == text => return Ok(()),
            Some(held) => self.beside("before").write(name, &held)?,
            None => {}
        }
        self.write(name, text)
    }

    /// The text of the skill `name` before it was changed last.
    pub fn earlier(&self, name: &str) -> Option<String> {
        self.beside("before").read(name)
    }

    /// Texts of the same skills, kept beside them: `before` is what was
    /// there before the last change, `fetched` what the Claude app had.
    fn beside(&self, folder: &str) -> Skills {
        Skills {
            folder: self.folder.join(folder),
        }
    }

    /// What each skill is for, as the Claude app says it.
    pub fn notes(&self) -> BTreeMap<String, String> {
        std::fs::read_to_string(self.folder.join("notes.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Writes the skill `name`, whole or not at all.
    fn write(&self, name: &str, text: &str) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.folder)?;
        let path = self.path(name);
        let aside = path.with_extension("new");
        std::fs::write(&aside, text)?;
        std::fs::rename(aside, path)
    }

    /// Takes the skill `name` away. What came from the Claude app is still
    /// there.
    pub fn remove(&self, name: &str) -> std::io::Result<()> {
        std::fs::remove_file(self.path(name))
    }

    /// Changes the skill `name` as Claude asks: `old` replaced by `text`,
    /// or without it `text` added at the end, or a new skill. Returns the
    /// whole text there is then; none when `old` is not in it once.
    pub fn changed(&self, name: &str, old: &str, text: &str) -> Option<String> {
        match self.read(name) {
            Some(held) if !old.is_empty() => {
                (held.matches(old).count() == 1).then(|| held.replacen(old, text, 1))
            }
            Some(held) => Some(format!("{}\n\n{}\n", held.trim_end(), text.trim())),
            None if old.is_empty() => Some(format!("{}\n", text.trim())),
            None => None,
        }
    }

    /// The skills the Claude app on this computer keeps: the newest file of
    /// each name.
    fn kept_by_claude() -> BTreeMap<String, PathBuf> {
        let Some(home) = std::env::home_dir() else {
            return BTreeMap::new();
        };
        let kept = [
            home.join("Library/Application Support/Claude/local-agent-mode-sessions"),
            home.join(".claude/skills"),
        ];
        let mut found: Vec<PathBuf> = Vec::new();
        for folder in &kept {
            find_skills(folder, 8, &mut found);
        }
        // The newest of a name last, so that it is the one that stays.
        found.sort_by_key(|path| {
            std::fs::metadata(path)
                .and_then(|held| held.modified())
                .ok()
        });
        found
            .into_iter()
            .filter_map(|path| {
                let name = path.parent()?.file_name()?.to_string_lossy().into_owned();
                Some((name, path))
            })
            .collect()
    }

    /// Copies the skills the Claude app on this computer keeps, over those
    /// of the same name when `anew`. One the person changed here is left as
    /// it is, and named.
    pub fn fetch(&self, anew: bool) -> std::io::Result<Fetched> {
        self.take_over(&Skills::kept_by_claude(), anew, None)
    }

    /// Learns what the skills there are for, and which of them are as the
    /// Claude app has them. None is changed, and none comes.
    pub fn learn(&self) -> std::io::Result<Fetched> {
        let held = self.names();
        let mut found = Skills::kept_by_claude();
        found.retain(|name, _| held.contains(&plain(name)));
        self.take_over(&found, false, None)
    }

    /// Copies the Claude app's skill `name` over the one the person changed.
    pub fn fetch_over(&self, name: &str) -> std::io::Result<Fetched> {
        let mut found = Skills::kept_by_claude();
        found.retain(|held, _| plain(held) == plain(name));
        self.take_over(&found, true, Some(name))
    }

    fn take_over(
        &self,
        found: &BTreeMap<String, PathBuf>,
        anew: bool,
        over: Option<&str>,
    ) -> std::io::Result<Fetched> {
        let last = self.beside("fetched");
        let mut notes = self.notes();
        let mut done = Fetched::default();
        for (name, path) in found {
            let text = std::fs::read_to_string(path)?;
            if let Some(note) = described(&text) {
                notes.insert(plain(name), note);
            }
            let text = body(&text).trim_start();
            if let Some(held) = self.read(name) {
                if held == text {
                    last.write(name, text)?;
                    done.came += usize::from(anew);
                    continue;
                }
                if !anew {
                    continue;
                }
                // Not what came from there the last time: it is the
                // person's, or nobody knows.
                if over.is_none() && last.read(name).as_deref() != Some(held.as_str()) {
                    done.own.push(plain(name));
                    continue;
                }
            }
            self.edit(name, text)?;
            last.write(name, text)?;
            done.came += 1;
        }
        std::fs::create_dir_all(&self.folder)?;
        std::fs::write(
            self.folder.join("notes.json"),
            serde_json::to_string_pretty(&notes)?,
        )?;
        Ok(done)
    }

    /// How many of the skills `names` one question has no room for.
    pub fn too_many(&self, names: &[String]) -> usize {
        let mut room = MOST;
        names
            .iter()
            .filter_map(|name| self.read(name))
            .filter(|text| {
                let length = text.trim().chars().count();
                let fits = length <= room;
                if fits {
                    room -= length;
                }
                !fits
            })
            .count()
    }

    /// The rules `step` is given: the parts of the project's `set`, and
    /// `more`, whole, by their names. The names of the skills used, and
    /// whether something had to be left out, go with it.
    pub fn rules(&self, set: &str, step: Step, wan: bool, more: &[String]) -> Rules {
        let mut rules = Rules::default();
        let mut add = |name: &str, text: &str| {
            let text = text.trim();
            if text.is_empty() {
                return;
            }
            if rules.text.chars().count() + text.chars().count() > MOST {
                rules.cut = true;
                return;
            }
            rules.text.push_str(&format!("# Skill: {name}\n{text}\n\n"));
            if !rules.used.iter().any(|held| held == name) {
                rules.used.push(name.to_owned());
            }
        };
        for name in more {
            if let Some(text) = self.read(name) {
                add(name, &text);
            }
        }
        for part in parts(set, step, wan) {
            if more.iter().any(|held| held == part.skill) {
                continue;
            }
            if let Some(text) = self.read(part.skill) {
                add(part.skill, &sections(&text, part.sections));
            }
        }
        rules
    }
}

/// The skills' files under `folder`: each is called SKILL.md in a folder of
/// the skill's name, in one called "skills".
fn find_skills(folder: &Path, deep: usize, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let inside_skills = folder.file_name().is_some_and(|name| name == "skills");
    for entry in entries.flatten() {
        let path = entry.path();
        // Not through a link: it could lead round in a circle.
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        if inside_skills {
            let file = path.join("SKILL.md");
            if file.is_file() {
                found.push(file);
            }
        } else if deep > 0 {
            find_skills(&path, deep - 1, found);
        }
    }
}

/// What a skill's file says it is for: the first sentence.
fn described(text: &str) -> Option<String> {
    let front = text.strip_prefix("---")?;
    let front = &front[..front.find("\n---")?];
    let mut lines = front
        .lines()
        .skip_while(|line| !line.starts_with("description:"));
    let mut said = lines.next()?["description:".len()..].trim().to_owned();
    if matches!(said.as_str(), "" | "|" | ">" | "|-" | ">-") {
        said = lines
            .take_while(|line| line.starts_with(' '))
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(" ");
    }
    let said = said.trim_matches(['"', '\'']);
    let first = said
        .find(". ")
        .map_or(said, |end| &said[..end])
        .trim_end_matches('.');
    (!first.is_empty()).then(|| first.to_owned())
}

/// What came from the Claude app.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fetched {
    /// How many.
    pub came: usize,
    /// Those that stayed as the person changed them.
    pub own: Vec<String>,
}

/// What a step is given to go by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    /// The text.
    pub text: String,
    /// The skills it is from.
    pub used: Vec<String>,
    /// There was more than one question carries.
    pub cut: bool,
}

/// What the person set down for all their projects.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Personal {
    /// Their instruction, in their own words.
    pub instruction: String,
    /// Which of Claude's models does what.
    pub models: crate::eyes::Models,
    /// What a step is to come to, for those they wrote anew.
    pub steps: BTreeMap<usize, String>,
    /// Skills given on top of a project's set, whole: to the step counted
    /// from 1, or with 0 to every one.
    pub placed: BTreeMap<String, usize>,
    /// Whether somebody was signed in to Flow when it was last looked at.
    pub flow_signed: Option<bool>,
}

impl Personal {
    /// What is kept under `config`; nothing set down when there is none.
    pub fn open(config: &Path) -> Personal {
        std::fs::read_to_string(config.join("claude.json"))
            .ok()
            .and_then(|text| {
                serde_json::from_str(&text)
                    .inspect_err(|error| log::error!("claude.json: {error}"))
                    .ok()
            })
            .unwrap_or_default()
    }

    /// Keeps it under `config`, whole or not at all.
    pub fn save(&self, config: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(config)?;
        let aside = config.join("claude.json.new");
        std::fs::write(&aside, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(aside, config.join("claude.json"))
    }

    /// Has Claude go by it from now on.
    pub fn take_effect(&self) {
        crate::eyes::use_models(self.models.clone());
        crate::eyes::use_instructions(
            self.steps
                .iter()
                .map(|(step, text)| (*step, text.clone()))
                .collect(),
        );
    }

    /// The skills placed on `step`, or on all of them.
    pub fn placed_on(&self, step: Step) -> Vec<String> {
        self.placed
            .iter()
            .filter(|(_, at)| **at == 0 || **at == step as usize + 1)
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// Adds `line` to the instruction, unless it is in it.
    pub fn remember(&mut self, line: &str) {
        self.instruction = with_line(&self.instruction, line);
    }
}

/// `text` with `line` at its end, unless it has it already.
pub fn with_line(text: &str, line: &str) -> String {
    let line = line.trim().trim_start_matches("- ").trim();
    if line.is_empty() || text.contains(line) {
        return text.to_owned();
    }
    let before = text.trim_end();
    if before.is_empty() {
        format!("- {line}\n")
    } else {
        format!("{before}\n- {line}\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "---\nname: x\n---\n# Film\n## 4. Board\nb\n### 4.1 Camera\nc\n\
                        ```\n# not a heading\n```\n### 4.10 Blocks\nd\n## 5. Prompt\ne\n\
                        ### 5.8 Order\nf\n### 5.11 Wan\ng\n### 5.11b Two\nh\n### 5.9 Sound\ni\n\
                        ## 6. After\nj\n";

    #[test]
    fn a_section_goes_to_the_next_as_high_as_it() {
        let text = body(TEXT);
        assert_eq!(
            sections(text, &["4.1"]),
            "### 4.1 Camera\nc\n```\n# not a heading\n```\n"
        );
        assert!(sections(text, &["4"]).contains("4.10 Blocks"));
        assert!(!sections(text, &["4"]).contains("5. Prompt"));
        assert_eq!(sections(text, &["7"]), "");
        assert_eq!(sections(text, &[]), text);
    }

    #[test]
    fn the_general_rules_come_without_another_networks() {
        let general = sections(body(TEXT), &["5.0"]);
        assert!(general.contains("5. Prompt") && general.contains("5.9 Sound"));
        assert!(!general.contains("5.11") && !general.contains("6. After"));
        let wan = sections(body(TEXT), &["5.11", "5.11b"]);
        assert_eq!(wan, "### 5.11 Wan\ng\n### 5.11b Two\nh\n");
    }

    #[test]
    fn a_skill_is_written_added_to_and_corrected() {
        let folder = tempfile::tempdir().expect("a folder");
        let skills = Skills::open(folder.path());
        let new = skills.changed("Titles", "", "Short.").expect("new");
        skills.write("Titles", &new).expect("written");
        assert_eq!(skills.names(), ["Titles"]);
        let more = skills.changed("Titles", "", "Red.").expect("added");
        assert_eq!(more, "Short.\n\nRed.\n");
        skills.write("Titles", &more).expect("written");
        assert_eq!(
            skills.changed("Titles", "Red.", "Blue."),
            Some("Short.\n\nBlue.\n".to_owned())
        );
        assert_eq!(skills.changed("Titles", "Green.", "Blue."), None);
        assert_eq!(skills.changed("Other", "x", "y"), None);
        // Nothing gets out of the folder by its name.
        skills.write("../../out", "x").expect("written");
        assert!(!folder.path().join("../out.md").exists());
        assert_eq!(skills.names().len(), 2);
    }

    #[test]
    fn a_step_is_given_its_part_and_no_more_than_fits() {
        let folder = tempfile::tempdir().expect("a folder");
        let skills = Skills::open(folder.path());
        skills.write("film-creator", body(TEXT)).expect("written");
        skills.write("mine", &"x".repeat(MOST)).expect("written");
        let rules = skills.rules("film", Step::Board, false, &[]);
        assert!(rules.text.contains("4.1 Camera") && !rules.text.contains("5. Prompt"));
        assert_eq!(rules.used, ["film-creator"]);
        assert!(!rules.cut);
        let rules = skills.rules("film", Step::Board, false, &["mine".to_owned()]);
        assert!(rules.cut);
        assert_eq!(skills.rules("none", Step::Board, false, &[]).text, "");
    }

    #[test]
    fn what_the_person_changed_is_not_fetched_over() {
        let folder = tempfile::tempdir().expect("a folder");
        let skills = Skills::open(folder.path());
        let file = folder.path().join("SKILL.md");
        let found = BTreeMap::from([("Titles".to_owned(), file.clone())]);
        let claude = |text: &str| {
            let text = format!("---\nname: x\ndescription: \"For titles. And more.\"\n---\n{text}");
            std::fs::write(&file, text).expect("written");
        };
        let fetch = |anew, over| skills.take_over(&found, anew, over).expect("fetched");

        claude("One");
        assert_eq!(fetch(false, None).came, 1);
        assert_eq!(skills.notes()["Titles"], "For titles");
        claude("Two");
        assert_eq!(fetch(true, None).came, 1);
        assert_eq!(skills.read("Titles").as_deref(), Some("Two"));

        skills.edit("Titles", "Mine").expect("written");
        assert_eq!(skills.earlier("Titles").as_deref(), Some("Two"));
        claude("Three");
        assert_eq!(fetch(true, None).own, ["Titles"]);
        assert_eq!(skills.read("Titles").as_deref(), Some("Mine"));
        assert_eq!(fetch(true, Some("Titles")).came, 1);
        assert_eq!(skills.read("Titles").as_deref(), Some("Three"));
        assert_eq!(skills.earlier("Titles").as_deref(), Some("Mine"));
        // What is beside them is not among them.
        assert_eq!(skills.names(), ["Titles"]);
    }

    #[test]
    fn skills_that_do_not_fit_are_counted() {
        let folder = tempfile::tempdir().expect("a folder");
        let skills = Skills::open(folder.path());
        skills.edit("a", &"x".repeat(MOST - 5)).expect("written");
        skills.edit("b", "123456").expect("written");
        skills.edit("c", "12345").expect("written");
        let names = ["a", "b", "c"].map(str::to_owned);
        assert_eq!(skills.too_many(&names), 1);
        assert_eq!(skills.too_many(&names[1..]), 0);
    }

    #[test]
    fn a_line_is_remembered_once() {
        assert_eq!(with_line("", "Short."), "- Short.\n");
        assert_eq!(with_line("- Short.\n", "- Short."), "- Short.\n");
        assert_eq!(with_line("A", "B"), "A\n- B\n");
    }
}
