// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The clips and pictures to be generated, one after another.
//!
//! The list is a file, written before anything is sent and after every
//! change, so that a crash, a closed lid or a pulled plug costs nothing:
//! what was sent is waited for and never sent again, what was not is still
//! waiting. One is out at a time, but for pictures that are paid for, which
//! the site makes side by side. One order that fails is marked and the next goes on; only what
//! would fail every one of them the same way - no browser, nobody signed
//! in - stops the list.
//!
//! An account is a name and a browser profile of its own. The person signs
//! in to it in that browser; the program never sees with what.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::browser::{Browser, SignIn};
use crate::dreamina::{Dreamina, Found, Made, Order, SiteError};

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
    /// Somebody was signed in to it when last looked at.
    #[serde(default)]
    pub signed: bool,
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
    /// What the site calls that.
    #[serde(default)]
    pub made: Vec<String>,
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

/// How many paid pictures are out at once.
const ABREAST: usize = 8;

/// How long one is waited for before it is given up.
const PATIENCE: u64 = 6 * 3600;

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
                ..Account::default()
            });
        })
    }

    /// A name for the next account that none has.
    pub fn free_account(&self) -> String {
        let accounts = self.accounts();
        (1..)
            .map(|number| format!("Dreamina {number}"))
            .find(|name| accounts.iter().all(|held| held.name != *name))
            .unwrap_or_default()
    }

    /// Whether an order of `account` is still to be sent or is out.
    pub fn busy(&self, account: &str) -> bool {
        self.jobs()
            .iter()
            .any(|job| job.account == account && matches!(job.state, State::Waiting | State::Sent))
    }

    /// Takes `account` off the list, and what its browser kept with it. The
    /// account on the site itself stays as it is. Refused while one of its
    /// orders is under way.
    pub fn remove_account(&self, account: &str) -> Result<bool, SiteError> {
        if self.busy(account) {
            return Ok(false);
        }
        let Some(folder) = self.profile(account) else {
            return Ok(false);
        };
        // Its window first: it writes into the folder on its way out.
        let held = lock(&self.browsers).remove(&folder);
        if let Some(held) = held {
            *lock(&held) = None;
        }
        self.change(|book| book.accounts.retain(|held| held.name != account))?;
        // Only ever a folder made for an account.
        if folder.starts_with("account-") && !folder.contains(['/', '\\']) {
            let _ = std::fs::remove_dir_all(self.folder.join(folder));
        }
        Ok(true)
    }

    /// Calls `account` `name` from now on; nothing happens when another is
    /// called that.
    pub fn rename_account(&self, account: &str, name: &str) -> Result<(), SiteError> {
        let name = name.trim();
        self.change(|book| {
            if name.is_empty() || book.accounts.iter().any(|held| held.name == name) {
                return;
            }
            for held in &mut book.accounts {
                if held.name == account {
                    held.name = name.to_owned();
                }
            }
            for job in &mut book.jobs {
                if job.account == account {
                    job.account = name.to_owned();
                }
            }
        })
    }

    fn profile(&self, account: &str) -> Option<String> {
        lock(&self.book)
            .accounts
            .iter()
            .find(|held| held.name == account)
            .map(|held| held.folder.clone())
    }

    /// Opens an ordinary window for the person to sign in to `account`,
    /// and waits until they close it or `done` is raised. The window that
    /// does the work is on the same profile and opens signed in.
    pub fn sign_in(&self, account: &str, done: &AtomicBool) -> Result<(), SiteError> {
        let folder = self.profile(account).ok_or(SiteError::SignedOut)?;
        self.sign_in_to(&folder, &Dreamina::home(), done)
    }

    /// [`Queue::sign_in`] by the profile's folder.
    pub fn sign_in_to(&self, folder: &str, url: &str, done: &AtomicBool) -> Result<(), SiteError> {
        let held = Arc::clone(lock(&self.browsers).entry(folder.to_owned()).or_default());
        let mut held = lock(&held);
        // Two on one profile will not start.
        *held = None;
        let mut window = SignIn::open(&self.folder.join(folder), url)?;
        while !window.closed() && !done.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(300));
        }
        Ok(())
    }

    /// Closes every window there is, those at work excepted.
    pub fn close_windows(&self) {
        for held in lock(&self.browsers).values() {
            if let Ok(mut browser) = held.try_lock() {
                *browser = None;
            }
        }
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
        let folder = self.profile(account).ok_or(SiteError::SignedOut)?;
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
            self.with_browser(account, |browser| Dreamina::new(browser, cancel).balance());
        let signed = match &credits {
            Ok(_) => Some(true),
            Err(SiteError::SignedOut) => Some(false),
            // A page that did not load says nothing about it.
            Err(_) => None,
        };
        self.change(|book| {
            if let Some(held) = book.accounts.iter_mut().find(|held| held.name == account)
                && let Some(signed) = signed
            {
                held.signed = signed;
                held.credits = credits.clone().unwrap_or_default();
            }
        })?;
        credits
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
        let mut round = 0_u32;
        loop {
            match next(&self.jobs()) {
                Move::Send(job) => {
                    let sent = self.send(&job, cancel);
                    self.settle(job.id, sent, report)?;
                }
                Move::Look(jobs) => {
                    round += 1;
                    for job in jobs {
                        let found = self.look_for(&job, round, cancel);
                        self.settle(job.id, found, report)?;
                    }
                    // Whatever is still out needs its time; what was added
                    // meanwhile is sent on the next turn.
                    if self.jobs().iter().any(|job| job.state == State::Sent) {
                        wait(Duration::from_secs(25), cancel)?;
                    }
                }
                Move::Rest => break,
            }
        }
        // The credits after it all.
        for account in &accounts {
            let _ = self.look(account, cancel);
        }
        Ok(())
    }

    /// Notes how it went with an order: what is out stays out, what is not
    /// stays in the line, and only what stops them all is returned.
    fn settle(
        &self,
        id: u64,
        came: Result<Option<Found>, SiteError>,
        report: &dyn Fn(Report),
    ) -> Result<(), SiteError> {
        match came {
            Ok(None) => report(Report::Changed),
            Ok(Some(found)) => {
                self.change_job(id, |job| {
                    job.state = State::Done;
                    job.files = found.files;
                    job.made = found.ids;
                })?;
                report(Report::Done(id));
            }
            Err(error) if error.stops_all() => return Err(error),
            Err(error) => {
                self.change_job(id, |job| job.state = State::Failed(error))?;
                report(Report::Failed(id));
            }
        }
        Ok(())
    }

    fn send(&self, job: &Job, cancel: &AtomicBool) -> Result<Option<Found>, SiteError> {
        self.with_browser(&job.account, |browser| {
            let mut unwritten = None;
            let sent = Dreamina::new(browser, cancel).send(&job.order, &mut |known| {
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
            Ok(None)
        })
    }

    /// Looks once whether what `job` asked for is there.
    fn look_for(
        &self,
        job: &Job,
        round: u32,
        cancel: &AtomicBool,
    ) -> Result<Option<Found>, SiteError> {
        // What came of the other orders is not this one's, even when it was
        // asked for in the same words.
        let taken: Vec<String> = self
            .jobs()
            .into_iter()
            .filter(|held| held.id != job.id)
            .flat_map(|held| held.made)
            .collect();
        let found = self.with_browser(&job.account, |browser| {
            let mut site = Dreamina::new(browser, cancel);
            // What the site says of it is on the page it was sent from, and
            // going there each time would only wear it out.
            if round.is_multiple_of(5)
                && let Some(why) = site.refused(&job.page)?
            {
                return Err(SiteError::Rejected(why));
            }
            let mut others = taken;
            site.collect(
                &job.order,
                &job.known,
                &mut others,
                &job.folder,
                &crate::projects::folder_name(&job.name),
            )
        });
        match found {
            Ok(None) if now().saturating_sub(job.sent) > PATIENCE => Err(SiteError::Never),
            Err(error @ (SiteError::Rejected(_) | SiteError::File(_) | SiteError::Damaged(_))) => {
                Err(error)
            }
            Err(error) if !error.stops_all() => {
                // The network gone for a while does not lose what is made.
                log::info!("queue: the library did not open: {error:?}");
                if now().saturating_sub(job.sent) > PATIENCE {
                    return Err(SiteError::Never);
                }
                Ok(None)
            }
            found => found,
        }
    }
}

fn wait(length: Duration, cancel: &AtomicBool) -> Result<(), SiteError> {
    let until = std::time::Instant::now() + length;
    while std::time::Instant::now() < until {
        if cancel.load(Ordering::Relaxed) {
            return Err(SiteError::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// What the list does next.
#[derive(Debug, PartialEq)]
enum Move {
    /// Send this one.
    Send(Box<Job>),
    /// Look whether these are there.
    Look(Vec<Job>),
    /// Nothing is left.
    Rest,
}

/// Whether `job` need not wait for the one before it: pictures that are
/// paid for are made at once, however many are out.
fn swift(job: &Job) -> bool {
    job.order.made == Made::Image && job.order.pays()
}

/// The next thing to do. One order is out at a time, but for the pictures
/// that are paid for.
fn next(jobs: &[Job]) -> Move {
    let out: Vec<&Job> = jobs.iter().filter(|job| job.state == State::Sent).collect();
    let mut waiting = jobs.iter().filter(|job| job.state == State::Waiting);
    let send = if out.is_empty() {
        waiting.next()
    } else if out.len() < ABREAST && out.iter().all(|job| swift(job)) {
        waiting.find(|job| swift(job))
    } else {
        None
    };
    match send {
        Some(job) => Move::Send(Box::new(job.clone())),
        None if out.is_empty() => Move::Rest,
        None => Move::Look(out.into_iter().cloned().collect()),
    }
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
        let jobs = [failed.clone(), job("waits"), out.clone()];
        assert_eq!(next(&jobs), Move::Look(vec![out]));
        assert_eq!(next(&jobs[..2]), Move::Send(Box::new(job("waits"))));
        assert_eq!(next(&[failed]), Move::Rest);
    }

    #[test]
    fn paid_pictures_go_out_together_and_nothing_else_does() {
        let paid = |name: &str| {
            let mut job = job(name);
            job.order.made = Made::Image;
            job.order.limit = 40;
            job.order.fast = true;
            job
        };
        let mut out = paid("out");
        out.state = State::Sent;
        let jobs = [out.clone(), job("free"), paid("paid")];
        assert_eq!(next(&jobs), Move::Send(Box::new(paid("paid"))));
        assert_eq!(next(&jobs[..2]), Move::Look(vec![out.clone()]));
        let mut free = job("free");
        free.state = State::Sent;
        let jobs = [free, out, paid("paid")];
        assert!(matches!(next(&jobs), Move::Look(jobs) if jobs.len() == 2));
        let mut many: Vec<Job> = (0..ABREAST).map(|_| jobs[1].clone()).collect();
        many.push(paid("one more"));
        assert!(matches!(next(&many), Move::Look(_)));
    }

    #[test]
    fn an_account_is_renamed_with_its_orders_and_removed_without_any() {
        let folder = folder("accounts");
        let queue = Queue::open(&folder);
        queue.add_account("one").expect("written");
        let mut order = job("clip");
        order.account = "one".into();
        let id = queue.add(order).expect("written");
        queue.rename_account("one", "two").expect("written");
        assert_eq!(queue.jobs()[0].account, "two");
        assert!(!queue.remove_account("two").expect("written"));
        queue.remove(id).expect("written");
        std::fs::create_dir_all(folder.join("account-1")).expect("folder");
        assert!(queue.remove_account("two").expect("written"));
        assert!(queue.accounts().is_empty() && !folder.join("account-1").exists());
        assert_eq!(queue.free_account(), "Dreamina 1");
        let _ = std::fs::remove_dir_all(&folder);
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
