// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Trial reels: versions of a finished clip (see [`crate::unique`]) that go
//! out on Instagram one after another, each under a description of its own,
//! and are shown to those first who do not follow the account.
//!
//! The person looks at what was prepared and agrees once; from then on the
//! versions go out at their times as long as the program runs. What became
//! of each is written down before and after it is sent, so that none goes
//! out twice, whenever the program ends.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use crate::eyes::{self, EyesError};
use crate::instagram::{self, Unsent};
use crate::unique;

/// How many versions can be asked for.
pub const COUNTS: [usize; 5] = [1, 2, 3, 5, 10];
/// How many minutes can lie between two.
pub const GAPS: [u64; 4] = [60, 180, 360, 1440];
/// How often one is sent before it is given up, and how many seconds later.
const TRIES: u32 = 3;
const LATER: u64 = 600;
const FILE: &str = "trials.json";

/// How far a version is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Standing {
    /// Its time has not come.
    #[default]
    Waiting,
    /// It is being sent. Found so when the program starts, nobody can say
    /// whether it is out.
    Sending,
    /// It is on Instagram.
    Out,
    /// It is not out.
    Failed,
    /// It may be out.
    Unsure,
}

/// One version, its description and its time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trial {
    /// Never given twice.
    pub id: u64,
    /// What the clip it was made of is called.
    pub film: String,
    /// Which of the film's versions it is, from one.
    pub place: u32,
    /// The version itself.
    pub file: PathBuf,
    /// Which change it has; see [`unique::change`].
    pub number: u32,
    /// What is written to it.
    pub caption: String,
    /// The second of the version that is its cover, and a picture of it.
    pub cover: f64,
    /// That picture.
    pub picture: PathBuf,
    /// When it goes out, in seconds since 1970; in a draft, how many seconds
    /// after the first.
    pub at: u64,
    /// Seconds from it to the one after.
    pub gap: u64,
    /// The account it goes out on.
    pub account: String,
    /// What that is called.
    pub account_name: String,
    /// Instagram shows it to the followers by itself when it does well.
    pub graduates: bool,
    /// How far it is.
    pub standing: Standing,
    /// How often it was sent.
    pub tries: u32,
    /// Where it is on Instagram.
    pub link: String,
    /// Why it is not out.
    pub why: String,
}

/// What was prepared and is not agreed to yet.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    /// What the clip is called.
    pub film: String,
    /// The clip itself.
    pub clip: PathBuf,
    /// What is said in it.
    pub words: String,
    /// Its versions.
    pub trials: Vec<Trial>,
}

/// All there is of them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trials {
    /// What is being looked through.
    pub draft: Option<Draft>,
    /// Agreed to, in the order they go out.
    pub queue: Vec<Trial>,
    /// How many versions are made next.
    pub count: usize,
    /// In minutes.
    pub gap: u64,
    /// As in [`Trial`], for the next ones.
    pub graduates: bool,
    /// The person has stopped the ones that wait.
    pub stopped: bool,
    /// The account they go out on.
    pub account: String,
    /// What that is called.
    pub account_name: String,
    last: u64,
}

impl Default for Trials {
    fn default() -> Trials {
        Trials {
            draft: None,
            queue: Vec::new(),
            count: 3,
            gap: 180,
            graduates: false,
            stopped: false,
            account: String::new(),
            account_name: String::new(),
            last: 0,
        }
    }
}

impl Trials {
    /// What is kept in `folder`. One that was being sent when the program
    /// ended may be out.
    pub fn open(folder: &Path) -> Result<Trials, String> {
        let file = folder.join(FILE);
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Trials::default());
            }
            Err(error) => return Err(format!("{}: {error}", file.display())),
        };
        let mut kept: Trials =
            serde_json::from_str(&text).map_err(|error| format!("{}: {error}", file.display()))?;
        for trial in &mut kept.queue {
            if trial.standing == Standing::Sending {
                trial.standing = Standing::Unsure;
            }
        }
        Ok(kept)
    }

    /// Writes it down, whole or not at all.
    pub fn save(&self, folder: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(folder)?;
        let aside = folder.join("trials.json.new");
        std::fs::write(&aside, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&aside, folder.join(FILE))
    }

    /// Takes over what was prepared, with the numbers that are its own.
    pub fn prepared(&mut self, mut draft: Draft) {
        for trial in &mut draft.trials {
            self.last += 1;
            trial.id = self.last;
        }
        self.draft = Some(draft);
    }

    /// When the first of the draft would go out: now, or after those that
    /// wait already.
    pub fn first(&self, now: u64) -> u64 {
        self.queue
            .iter()
            .filter(|trial| matches!(trial.standing, Standing::Waiting | Standing::Sending))
            .map(|trial| trial.at.max(now) + trial.gap)
            .fold(now, u64::max)
    }

    /// The person agrees to what is in the draft: it goes out from `now` on.
    /// Nothing happens without an account.
    pub fn agree(&mut self, now: u64) -> bool {
        if self.account.is_empty() {
            return false;
        }
        let first = self.first(now);
        let Some(draft) = self.draft.take() else {
            return false;
        };
        // What is over makes room.
        for over in self
            .queue
            .iter()
            .filter(|trial| trial.standing == Standing::Out)
        {
            discard(over);
        }
        self.queue.retain(|trial| trial.standing != Standing::Out);
        self.queue.extend(draft.trials.into_iter().map(|mut trial| {
            trial.at += first;
            trial.gap = self.gap * 60;
            trial.account.clone_from(&self.account);
            trial.account_name.clone_from(&self.account_name);
            trial.graduates = self.graduates;
            trial.standing = Standing::Waiting;
            trial
        }));
        self.queue.sort_by_key(|trial| trial.at);
        self.stopped = false;
        true
    }

    /// Those that wait.
    pub fn waiting(&self) -> impl Iterator<Item = &Trial> {
        let waits = |trial: &&Trial| trial.standing == Standing::Waiting;
        self.queue.iter().filter(waits)
    }

    /// The one to send now, marked as being sent. Those behind it that are
    /// late too, since the Mac was off, keep their distance from it.
    pub fn due(&mut self, now: u64) -> Option<Trial> {
        let busy = |trial: &Trial| trial.standing == Standing::Sending;
        if self.stopped || self.queue.iter().any(busy) {
            return None;
        }
        self.queue.sort_by_key(|trial| trial.at);
        let found = self
            .queue
            .iter_mut()
            .find(|trial| trial.standing == Standing::Waiting && trial.at <= now)?;
        found.standing = Standing::Sending;
        found.tries += 1;
        let sent = found.clone();
        let mut free = now + sent.gap;
        for trial in &mut self.queue {
            if trial.standing == Standing::Waiting && trial.at <= now {
                trial.at = free;
                free += trial.gap;
            }
        }
        Some(sent)
    }

    /// Writes down what became of the version `id`. True when there is
    /// nothing more to come of it, and it is not out for certain.
    pub fn sent(&mut self, id: u64, found: Result<String, Unsent>, now: u64) -> bool {
        let Some(trial) = self.queue.iter_mut().find(|trial| trial.id == id) else {
            return false;
        };
        match found {
            Ok(link) => {
                trial.standing = Standing::Out;
                trial.at = now;
                trial.link = link;
                trial.why.clear();
                false
            }
            Err(unsent) => {
                trial.why = unsent.why();
                trial.standing = match unsent {
                    Unsent::MaybeOut(_) => Standing::Unsure,
                    // Without a network now, it goes out a little later.
                    Unsent::Before(_) if trial.tries < TRIES => Standing::Waiting,
                    Unsent::Before(_) | Unsent::Refused(_) => Standing::Failed,
                };
                trial.at = now + LATER;
                trial.standing != Standing::Waiting
            }
        }
    }

    /// Sends the version in row `row` once more: the person has seen that it
    /// is not out.
    pub fn again(&mut self, row: usize, now: u64) {
        if let Some(trial) = self.queue.get_mut(row)
            && matches!(trial.standing, Standing::Failed | Standing::Unsure)
        {
            trial.standing = Standing::Waiting;
            trial.tries = 0;
            trial.at = now;
        }
    }

    /// Takes the version in row `row` off the list, unless it is being sent.
    pub fn remove(&mut self, row: usize) {
        if self
            .queue
            .get(row)
            .is_some_and(|trial| trial.standing != Standing::Sending)
        {
            discard(&self.queue.remove(row));
        }
    }
}

/// Deletes the files of `trial`, which are its own.
pub fn discard(trial: &Trial) {
    for file in [&trial.file, &trial.picture] {
        if !file.as_os_str().is_empty()
            && let Err(error) = std::fs::remove_file(file)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("trials: {}: {error}", file.display());
        }
    }
    // Its folder goes with the last of them.
    if let Some(folder) = trial.file.parent() {
        let _ = std::fs::remove_dir(folder);
    }
}

/// How far the preparing is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    /// The clip is brought here from Instagram.
    Fetching,
    /// The versions are made: how much of them, of a hundred.
    Making(u32),
    /// What is said in it is written down.
    Hearing,
    /// Claude writes the descriptions.
    Writing,
}

/// Why nothing was prepared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The person stopped it.
    Cancelled,
    /// The clip did not come from Instagram; its address holds a day or two.
    Fetch(String),
    /// Instagram takes clips from three seconds to fifteen minutes.
    Length,
    /// Something else, as it was said.
    Failed(String),
}

/// The second of the version that shows what is at `second` of the clip it
/// was made of, `length` seconds of it.
fn moved(second: f64, number: u32, length: f64) -> f64 {
    let change = unique::change(number);
    let speed = change.speed as f64 / 1000.0;
    ((second - change.head) / speed).clamp(0.0, (length / speed - 0.3).max(0.0))
}

/// Writes the cover of `trial` anew, from the second it is at.
pub fn picture(trial: &mut Trial) -> Result<(), String> {
    let frame = crate::media::still_at(&trial.file.to_string_lossy(), trial.cover, 360)?;
    let bytes = concat_media::jpeg(&frame, 3).map_err(crate::media::describe)?;
    // Under another name each time: a picture is read once by its name.
    let file = trial
        .file
        .with_extension(format!("{}.jpg", (trial.cover * 1000.0).round() as u64));
    std::fs::write(&file, bytes).map_err(|error| error.to_string())?;
    let old = std::mem::replace(&mut trial.picture, file);
    if old != trial.picture && !old.as_os_str().is_empty() {
        let _ = std::fs::remove_file(old);
    }
    Ok(())
}

/// Makes `count` versions of `clip` in a folder of their own under `root`,
/// `gap` minutes apart, and has Claude write to them. `hear` writes down what
/// is said. `owner` is whose versions are counted: the same one later gets
/// other changes. Without Claude the versions are there all the same, without a
/// description: that is what the second of the two says.
#[allow(clippy::too_many_arguments)]
pub fn prepare(
    clip: &Path,
    root: &Path,
    counter: PathBuf,
    owner: String,
    count: usize,
    gap: u64,
    language: &str,
    hear: impl FnOnce(&Path, f64) -> Result<String, String>,
    now: &dyn Fn(Stage),
    cancel: &AtomicBool,
) -> Result<(Draft, Option<EyesError>), Trouble> {
    use std::sync::atomic::Ordering;
    let failed = |error: std::io::Error| Trouble::Failed(error.to_string());
    let info = concat_media::probe(clip)
        .map_err(crate::media::describe)
        .map_err(Trouble::Failed)?;
    info.require_video()
        .map_err(crate::media::describe)
        .map_err(Trouble::Failed)?;
    let length = info.duration.map_or(0.0, |length| length.as_f64());
    if !(3.5..=880.0).contains(&length) {
        return Err(Trouble::Length);
    }
    now(Stage::Making(0));
    let folder = root.join(crate::steps::now().to_string());
    std::fs::create_dir_all(&folder).map_err(failed)?;
    let name = clip.file_name().unwrap_or_default();
    let batch = unique::plan(&folder.join(name), count, counter, owner);
    let undo = |trouble| {
        let _ = std::fs::remove_dir_all(&folder);
        trouble
    };
    unique::make(&clip.to_string_lossy(), &batch, cancel, &mut |step| {
        now(Stage::Making(
            (step.frame * 100 / step.total.max(1)).clamp(0, 100) as u32,
        ));
    })
    .map_err(|halt| match halt {
        concat_core::Halt::Failed(error) => Trouble::Failed(error),
        concat_core::Halt::Cancelled => Trouble::Cancelled,
    })
    .map_err(undo)?;
    let words = if info.audio.is_some() {
        now(Stage::Hearing);
        hear(clip, length).unwrap_or_else(|error| {
            log::warn!("trials: what is said is not known: {error}");
            String::new()
        })
    } else {
        String::new()
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(undo(Trouble::Cancelled));
    }
    now(Stage::Writing);
    let told = eyes::trial_texts(clip, &words, batch.copies.len(), &[], language, cancel);
    let (told, missing) = match told {
        Ok(told) => (told, None),
        Err(EyesError::Cancelled) => return Err(undo(Trouble::Cancelled)),
        Err(error) => (Vec::new(), Some(error)),
    };
    let film = clip
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let mut trials = Vec::new();
    for (index, copy) in batch.copies.iter().enumerate() {
        let told = told.get(index);
        // Each has another moment for its cover, whoever chooses.
        let second = told.map_or(
            length * (index as f64 + 0.5) / batch.copies.len() as f64,
            |told| told.cover,
        );
        let mut trial = Trial {
            film: film.clone(),
            place: index as u32 + 1,
            file: PathBuf::from(&copy.output),
            number: copy.number,
            caption: told.map(|told| told.caption.clone()).unwrap_or_default(),
            cover: moved(second, copy.number, length),
            at: index as u64 * gap * 60,
            ..Trial::default()
        };
        crate::dreamina::opens(&trial.file)
            .and_then(|()| picture(&mut trial))
            .map_err(Trouble::Failed)
            .map_err(undo)?;
        trials.push(trial);
    }
    let draft = Draft {
        film,
        clip: clip.to_owned(),
        words,
        trials,
    };
    Ok((draft, missing))
}

/// Sends `trial` out.
pub fn send(trial: &Trial, cancel: &AtomicBool) -> Result<String, Unsent> {
    let _awake = crate::awake::Awake::hold();
    let shown = if trial.graduates {
        instagram::Shown::TrialThenAll
    } else {
        instagram::Shown::Trial
    };
    instagram::publish_as(
        &trial.account,
        &trial.file,
        &trial.caption,
        trial.cover,
        shown,
        cancel,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(count: u64, gap: u64) -> Draft {
        Draft {
            trials: (0..count)
                .map(|index| Trial {
                    at: index * gap * 60,
                    caption: index.to_string(),
                    ..Trial::default()
                })
                .collect(),
            ..Draft::default()
        }
    }

    fn agreed(count: u64, now: u64) -> Trials {
        let mut kept = Trials {
            account: "1".into(),
            ..Trials::default()
        };
        kept.prepared(draft(count, kept.gap));
        assert!(kept.agree(now));
        kept
    }

    #[test]
    fn nothing_goes_out_before_the_person_agrees_or_without_an_account() {
        let mut kept = Trials::default();
        kept.prepared(draft(3, 180));
        assert_eq!(kept.due(u64::MAX / 2), None);
        assert!(!kept.agree(10), "no account");
        assert!(kept.draft.is_some() && kept.queue.is_empty());
    }

    #[test]
    fn they_go_out_one_by_one_at_their_times() {
        let mut kept = agreed(3, 1000);
        let first = kept.due(1000).expect("the first at once");
        assert_eq!(first.caption, "0");
        assert_eq!(kept.due(999_999), None, "one at a time");
        assert!(!kept.sent(first.id, Ok("https://x".into()), 1060));
        assert_eq!(kept.due(1060), None);
        let second = kept.due(1000 + 180 * 60).expect("the second");
        assert_eq!(second.caption, "1");
    }

    #[test]
    fn late_ones_do_not_go_out_all_at_once() {
        let mut kept = agreed(3, 0);
        let now = 100 * 3600;
        let first = kept.due(now).expect("one");
        kept.sent(first.id, Ok(String::new()), now);
        assert_eq!(kept.due(now), None);
        let times: Vec<u64> = kept.waiting().map(|trial| trial.at).collect();
        assert_eq!(times, [now + 180 * 60, now + 360 * 60]);
    }

    #[test]
    fn one_that_may_be_out_is_not_sent_again_by_itself() {
        let mut kept = agreed(2, 0);
        let first = kept.due(0).expect("one");
        assert!(kept.sent(first.id, Err(Unsent::MaybeOut(EyesError::TimedOut)), 5));
        assert_eq!(kept.queue[0].standing, Standing::Unsure);
        // The other goes on.
        let second = kept.due(180 * 60).expect("the other");
        assert_ne!(second.id, first.id);
        kept.sent(second.id, Ok(String::new()), 180 * 60);
        assert_eq!(kept.due(u64::MAX / 2), None);
        kept.again(0, 99);
        let again = kept.due(u64::MAX / 2).expect("asked for");
        assert!([first.id, second.id].contains(&again.id));
    }

    #[test]
    fn one_that_never_left_is_tried_again_and_then_given_up() {
        let mut kept = agreed(1, 0);
        let mut now = 0;
        for attempt in 1..=TRIES {
            let trial = kept.due(now).expect("tried");
            let over = kept.sent(trial.id, Err(Unsent::Before(EyesError::TimedOut)), now);
            assert_eq!(over, attempt == TRIES);
            assert_eq!(kept.due(now), None);
            now += LATER;
        }
        assert_eq!(kept.queue[0].standing, Standing::Failed);
    }

    #[test]
    fn a_refused_one_is_given_up_at_once() {
        let mut kept = agreed(1, 0);
        let trial = kept.due(0).expect("one");
        assert!(kept.sent(trial.id, Err(Unsent::Refused("not allowed".into())), 1));
        assert_eq!(kept.queue[0].standing, Standing::Failed);
        assert_eq!(kept.queue[0].why, "not allowed");
    }

    #[test]
    fn stopped_ones_stay_and_the_next_film_goes_behind() {
        let mut kept = agreed(2, 0);
        kept.stopped = true;
        assert_eq!(kept.due(u64::MAX / 2), None);
        kept.prepared(draft(1, 180));
        assert_eq!(kept.first(0), 360 * 60);
        assert!(kept.agree(0));
        assert_eq!(kept.queue.len(), 3);
        assert_eq!(kept.queue[2].at, 360 * 60);
        let mut ids: Vec<u64> = kept.queue.iter().map(|trial| trial.id).collect();
        ids.dedup();
        assert_eq!(ids, [1, 2, 3]);
    }

    #[test]
    fn what_was_being_sent_when_the_program_ended_may_be_out() {
        let dir = tempfile::tempdir().expect("a folder");
        let mut kept = agreed(2, 0);
        kept.due(0).expect("one");
        kept.save(dir.path()).expect("saved");
        let mut back = Trials::open(dir.path()).expect("read");
        assert_eq!(back.queue[0].standing, Standing::Unsure);
        assert_eq!(back.due(0), None);
        assert_eq!(back.waiting().count(), 1);
        std::fs::write(dir.path().join(FILE), "{").expect("written");
        assert!(Trials::open(dir.path()).is_err());
    }

    #[test]
    fn a_cover_is_found_in_the_version_too() {
        // Version 1 is a hundredth faster and 0.05 s shorter at its start.
        assert!((moved(10.15, 1, 30.0) - 10.0).abs() < 1e-9);
        assert_eq!(moved(0.0, 1, 30.0), 0.0);
        assert!(moved(30.0, 2, 30.0) < 30.0 / 0.98);
    }

    /// The whole preparing with a real clip, whose path is in
    /// `CONCAT_TRIAL`. It asks Claude for the descriptions.
    #[test]
    #[ignore = "needs a clip"]
    fn a_real_clip_is_prepared() {
        let clip = PathBuf::from(std::env::var_os("CONCAT_TRIAL").expect("a clip"));
        let dir = tempfile::tempdir().expect("a folder");
        let (draft, missing) = prepare(
            &clip,
            dir.path(),
            unique::counter(dir.path()),
            "a clip".to_owned(),
            2,
            180,
            "Russian",
            |_, _| Ok(std::env::var("CONCAT_TRIAL_WORDS").unwrap_or_default()),
            &|stage| println!("{stage:?}"),
            &AtomicBool::new(false),
        )
        .expect("prepared");
        println!("{draft:#?}\n{missing:?}");
        for trial in &draft.trials {
            assert!(trial.file.is_file() && trial.picture.is_file());
            discard(trial);
            assert!(!trial.file.exists() && !trial.picture.exists());
        }
    }
}
