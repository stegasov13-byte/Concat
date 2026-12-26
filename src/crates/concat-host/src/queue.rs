// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The clips and pictures to be generated, one after another.
//!
//! The list is a file, written before anything is sent and after every
//! change, so that a crash, a closed lid or a pulled plug costs nothing:
//! what was sent is waited for and never sent again, what was not is still
//! waiting. One order that fails is marked and the next goes on; only what
//! would fail every one of them the same way - no browser, nobody signed
//! in - stops the list.
//!
//! An account is a name and a browser profile of its own. The person signs
//! in to it in that browser; the program never sees with what.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::browser::Browser;
use crate::dreamina::{Dreamina, Made, Order, SiteError};

/// A person's account on Dreamina.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// What the person calls it.
    pub name: String,
    /// The folder of its browser profile, in ours.
    folder: String,
    /// The credits it had when last looked at.
    #[serde(default)]
    pub credits: Option<u32>,
}

/// How far an order has got.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Not sent.
    #[default]
    Waiting,
    /// Sent, or it cannot be told that it was not.
    Sent,
    /// Made and fetched.
    Done,
    /// It came to nothing: why.
    Failed(SiteError),
}

/// One order of the list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Job {
    /// Its number, never used twice.
    pub id: u64,
    /// What it is called: the scene, or what the pictures are.
    pub name: String,
    /// The account it goes to, by its name.
    pub account: String,
    /// What is asked.
    pub order: Order,
    /// Where the files go.
    pub folder: PathBuf,
    /// The project it is for.
    pub project: String,
    /// The clip on the timeline it takes the place of.
    #[serde(default)]
    pub replaces: Option<String>,
    /// How far it has got.
    #[serde(default)]
    pub state: State,
    /// What the library held before it was sent.
    #[serde(default)]
    pub known: Vec<String>,
    /// The page it was sent from.
    #[serde(default)]
    pub page: String,
    /// When it was sent, in seconds since 1970.
    #[serde(default)]
    pub sent: u64,
    /// What it cost.
    #[serde(default)]
    pub cost: u32,
    /// What came of it.
    #[serde(default)]
    pub files: Vec<PathBuf>,
    /// The files are in the project.
    #[serde(default)]
    pub placed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Book {
    #[serde(default)]
    accounts: Vec<Account>,
    #[serde(default)]
    jobs: Vec<Job>,
    #[serde(default)]
    last: u64,
}

/// What the list says while it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Report {
    /// Something changed; look again.
    Changed,
    /// This one is there.
    Done(u64),
    /// This one came to nothing.
    Failed(u64),
    /// The whole list is through.
    Finished,
    /// It stopped before its end: why.
    Stopped(SiteError),
}

/// The list, the accounts and their browsers.
pub struct Queue {
    folder: PathBuf,
    book: Mutex<Book>,
    browsers: Mutex<HashMap<String, Arc<Mutex<Option<Browser>>>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|held| held.into_inner())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Writes `text` to `path`, whole or not at all, and on the disk itself
/// before this returns: a "sent" that a crash undid is an order sent twice.
fn write(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;

    let aside = path.with_extension("new");
    let mut file = std::fs::File::create(&aside)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&aside, path)
}

impl Queue {
    /// The list kept in `folder`. One that cannot be read is put aside,
    /// not written over.
    pub fn open(folder: &Path) -> Queue {
        let path = folder.join("queue.json");
        let book = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
                log::error!("queue: {} is not a list: {error}", path.display());
                let _ = std::fs::rename(&path, path.with_extension(format!("{}.broken", now())));
                Book::default()
            }),
            Err(_) => Book::default(),
        };
        Queue {
            folder: folder.to_owned(),
            book: Mutex::new(book),
            browsers: Mutex::default(),
        }
    }

    /// Changes the list and writes it down; undone when it cannot be
    /// written.
    fn change<T>(&self, change: impl FnOnce(&mut Book) -> T) -> Result<T, SiteError> {
        let mut book = lock(&self.book);
        let before = book.clone();
        let made = change(&mut book);
        if *book != before {
            let path = self.folder.join("queue.json");
            let written = std::fs::create_dir_all(&self.folder)
                .and_then(|()| serde_json::to_string_pretty(&*book).map_err(std::io::Error::other))
                .and_then(|text| write(&path, &text));
            if let Err(error) = written {
                *book = before;
                return Err(SiteError::File(format!("{}: {error}", path.display())));
            }
        }
        Ok(made)
    }

    fn change_job(&self, id: u64, change: impl FnOnce(&mut Job)) -> Result<(), SiteError> {
        self.change(|book| {
            if let Some(job) = book.jobs.iter_mut().find(|job| job.id == id) {
                change(job);
            }
        })
    }

    /// The accounts, in the order they were added.
    pub fn accounts(&self) -> Vec<Account> {
        lock(&self.book).accounts.clone()
    }

    /// The orders, in the order they run.
    pub fn jobs(&self) -> Vec<Job> {
        lock(&self.book).jobs.clone()
    }

    /// Adds an account called `name`; one there already stays as it is.
    pub fn add_account(&self, name: &str) -> Result<(), SiteError> {
        let name = name.trim();
        self.change(|book| {
            if name.is_empty() || book.accounts.iter().any(|held| held.name == name) {
                return;
            }
            book.last += 1;
            book.accounts.push(Account {
                name: name.to_owned(),
                folder: format!("account-{}", book.last),
                credits: None,
            });
        })
    }

    /// Adds `job` at the end, and returns its number.
    pub fn add(&self, mut job: Job) -> Result<u64, SiteError> {
        self.change(|book| {
            book.last += 1;
            job.id = book.last;
            book.jobs.push(job);
            book.last
        })
    }

    /// Takes an order off the list. What it made stays where it is.
    pub fn remove(&self, id: u64) -> Result<(), SiteError> {
        self.change(|book| book.jobs.retain(|job| job.id != id))
    }

    /// Puts one that came to nothing back in the line, to be sent anew.
    pub fn again(&self, id: u64) -> Result<(), SiteError> {
        self.change_job(id, |job| {
            if matches!(job.state, State::Failed(_)) {
                job.state = State::Waiting;
                job.known.clear();
                job.page.clear();
                job.sent = 0;
            }
        })
    }

    /// Notes that the files of `id` are in its project.
    pub fn placed(&self, id: u64) -> Result<(), SiteError> {
        self.change_job(id, |job| job.placed = true)
    }

    /// The most credits the orders still to be sent may take.
    pub fn most(&self) -> u32 {
        lock(&self.book)
            .jobs
            .iter()
            .filter(|job| job.state == State::Waiting)
            .map(|job| job.order.limit)
            .sum()
    }

    /// Does `work` in the browser of `account`, opened if it is not. The
    /// window stays open afterwards.
    pub fn with_browser<T>(
        &self,
        account: &str,
        work: impl FnOnce(&mut Browser) -> Result<T, SiteError>,
    ) -> Result<T, SiteError> {
        let folder = lock(&self.book)
            .accounts
            .iter()
            .find(|held| held.name == account)
            .map(|held| held.folder.clone())
            .ok_or(SiteError::SignedOut)?;
        self.in_profile(&folder, &Dreamina::home(), work)
    }

    /// [`Queue::with_browser`] for a site whose accounts are not on the
    /// list, by the profile's folder.
    pub fn in_profile<T>(
        &self,
        folder: &str,
        url: &str,
        work: impl FnOnce(&mut Browser) -> Result<T, SiteError>,
    ) -> Result<T, SiteError> {
        let held = Arc::clone(lock(&self.browsers).entry(folder.to_owned()).or_default());
        let mut held = lock(&held);
        if held.as_mut().is_none_or(|browser| !browser.alive()) {
            // The old one first: two on one profile will not start.
            *held = None;
            *held = Some(Browser::open(&self.folder.join(folder), url)?);
        }
        match held.as_mut() {
            Some(browser) => work(browser),
            None => Err(SiteError::SignedOut),
        }
    }

    /// Looks up the credits of `account`, which is also how it is known
    /// that somebody is signed in to it.
    pub fn look(&self, account: &str, cancel: &AtomicBool) -> Result<Option<u32>, SiteError> {
        let credits =
            self.with_browser(account, |browser| Dreamina::new(browser, cancel).balance())?;
        self.change(|book| {
            if let Some(held) = book.accounts.iter_mut().find(|held| held.name == account) {
                held.credits = credits;
            }
        })?;
        Ok(credits)
    }

    /// Runs the list to its end: what is out is waited for first, then the
    /// rest goes one at a time. The computer is kept awake meanwhile.
    pub fn run(&self, cancel: &AtomicBool, report: &dyn Fn(Report)) {
        let _awake = crate::awake::Awake::hold();
        report(match self.go(cancel, report) {
            Ok(()) => Report::Finished,
            Err(error) => Report::Stopped(error),
        });
    }

    fn go(&self, cancel: &AtomicBool, report: &dyn Fn(Report)) -> Result<(), SiteError> {
        // Everything that could be asked of the person is asked now, not
        // in the middle of the night: every account it needs is signed in.
        let mut accounts: Vec<String> = Vec::new();
        for job in self.jobs() {
            if matches!(job.state, State::Waiting | State::Sent) && !accounts.contains(&job.account)
            {
                accounts.push(job.account);
            }
        }
        for account in &accounts {
            self.look(account, cancel)?;
            report(Report::Changed);
        }
        while let Some(job) = next(&self.jobs()) {
            match self.work(&job, cancel, report) {
                Ok(files) => {
                    self.change_job(job.id, |job| {
                        job.state = State::Done;
                        job.files = files;
                    })?;
                    report(Report::Done(job.id));
                }
                // What is out stays out, what is not stays in the line.
                Err(error) if error.stops_all() => return Err(error),
                Err(error) => {
                    self.change_job(job.id, |job| job.state = State::Failed(error))?;
                    report(Report::Failed(job.id));
                }
            }
        }
        // The credits after it all.
        for account in &accounts {
            let _ = self.look(account, cancel);
        }
        Ok(())
    }

    fn work(
        &self,
        job: &Job,
        cancel: &AtomicBool,
        report: &dyn Fn(Report),
    ) -> Result<Vec<PathBuf>, SiteError> {
        self.with_browser(&job.account, |browser| {
            let mut site = Dreamina::new(browser, cancel);
            if job.state == State::Waiting {
                let mut unwritten = None;
                let sent = site.send(&job.order, &mut |known| {
                    let written = self.change_job(job.id, |job| match known {
                        Some(known) => {
                            job.state = State::Sent;
                            job.known = known;
                            job.sent = now();
                        }
                        None => {
                            job.state = State::Waiting;
                            job.known.clear();
                            job.sent = 0;
                        }
                    });
                    let failed = written.is_err();
                    if let Err(error) = written {
                        unwritten = Some(error);
                    }
                    !failed
                });
                if let Some(error) = unwritten {
                    return Err(error);
                }
                let sent = sent?;
                self.change_job(job.id, |job| {
                    job.cost = sent.cost;
                    job.page = sent.page;
                })?;
                report(Report::Changed);
            }
            // As it was written down, not as it was handed over.
            let Some(job) = self.jobs().into_iter().find(|held| held.id == job.id) else {
                return Err(SiteError::Cancelled);
            };
            site.collect(
                &job.order,
                &job.known,
                &job.page,
                Duration::from_secs(now().saturating_sub(job.sent)),
                &job.folder,
                &crate::projects::folder_name(&job.name),
            )
        })
    }
}

/// The next order to work on: one that is out before one that waits, since
/// only one is out at a time.
fn next(jobs: &[Job]) -> Option<Job> {
    jobs.iter()
        .find(|job| job.state == State::Sent)
        .or_else(|| jobs.iter().find(|job| job.state == State::Waiting))
        .cloned()
}

/// Whether a picture or a clip is what `job` makes.
pub fn makes_clip(job: &Job) -> bool {
    job.order.made == Made::Video
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("tarvelo-queue-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder
    }

    fn job(name: &str) -> Job {
        Job {
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_list_is_there_after_a_restart() {
        let folder = folder("kept");
        let queue = Queue::open(&folder);
        queue.add_account("mine").expect("written");
        queue.add_account("mine").expect("written");
        let id = queue.add(job("one")).expect("written");
        queue
            .change_job(id, |job| job.state = State::Sent)
            .expect("written");
        let queue = Queue::open(&folder);
        assert_eq!(queue.accounts().len(), 1);
        assert_eq!(queue.jobs()[0].state, State::Sent);
        // One that is out is not to be sent anew.
        queue.again(id).expect("written");
        assert_eq!(queue.jobs()[0].state, State::Sent);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn what_is_out_comes_before_what_waits() {
        let mut out = job("out");
        out.state = State::Sent;
        let mut failed = job("failed");
        failed.state = State::Failed(SiteError::Never);
        let jobs = [failed.clone(), job("waits"), out];
        assert_eq!(next(&jobs).expect("one").name, "out");
        assert_eq!(next(&jobs[..2]).expect("one").name, "waits");
        assert!(next(&[failed]).is_none());
    }

    #[test]
    fn a_failure_is_kept_with_its_reason() {
        let mut held = job("one");
        held.state = State::Failed(SiteError::Costs(162, 0));
        let text = serde_json::to_string(&held).expect("text");
        assert_eq!(serde_json::from_str::<Job>(&text).expect("job"), held);
    }

    #[test]
    fn a_list_that_cannot_be_read_is_put_aside() {
        let folder = folder("broken");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("queue.json"), "{").expect("file");
        assert!(Queue::open(&folder).jobs().is_empty());
        let kept = std::fs::read_dir(&folder).expect("folder").count();
        assert_eq!(kept, 1);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
