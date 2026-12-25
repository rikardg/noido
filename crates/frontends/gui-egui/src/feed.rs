//! A file of the reader's choices, the settings or the presets, as every
//! window of the process has them.
//!
//! A thread of the feed's own reads and writes the file, one thing at a
//! time in the order asked, so no window waits for a disk. What the reader
//! changes holds at once and for this run, even when it can't be saved, and
//! is saved with the next change that can.

use std::collections::VecDeque;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use noido_settings::{LoadError, SaveError};

use crate::leave::Unsaved;
use crate::watch::Waker;

/// How long a document that opens waits for what another noido may have
/// saved. Past that it opens with what is known.
pub const READ_WAIT: Duration = Duration::from_secs(if cfg!(test) { 30 } else { 1 });

/// The file. Its methods run on the feed's thread, and may take long.
pub trait Kept: Send + Sync + 'static {
    type Value: Clone + Default + PartialEq + Send + Sync;
    type Change: Clone + Send;

    /// What is kept, to follow "the latest changes to".
    const NAME: &'static str;

    fn path(&self) -> &Path;

    fn load(&self) -> Result<Self::Value, LoadError>;

    /// Makes `change` in the file as it is now, which another noido may have
    /// written, and gives what it then holds. `all` is what the windows
    /// have, for where there is nothing to make it in.
    fn save(&self, change: &Self::Change, all: &Self::Value) -> Result<Self::Value, SaveError>;

    /// Writes `value` over whatever is in the file.
    fn replace(&self, value: &Self::Value) -> io::Result<()>;

    fn apply(change: &Self::Change, value: &mut Self::Value);

    /// What the page says of a file that can't be used, for the reason
    /// `error`, and isn't written over unasked; `None` if it is.
    fn trouble(&self, error: &LoadError) -> Option<String>;

    /// What is left of a `change` that failed to save, once the page is
    /// opened anew.
    fn outlives_page(change: &Self::Change) -> Option<Self::Change> {
        Some(change.clone())
    }
}

/// What the windows have, and the thread that has the file.
pub struct Feed<K: Kept> {
    shared: Arc<Shared<K>>,
    /// Started for the first job.
    thread: Mutex<Option<JoinHandle<()>>>,
    /// Tells the thread that watches the file, if one does; it ends with
    /// this.
    pub(crate) watcher: Mutex<Option<notify::RecommendedWatcher>>,
}

struct Shared<K: Kept> {
    file: Option<K>,
    /// Never held while the file is read or written.
    state: Mutex<State<K>>,
    changed: Condvar,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Read(Read),
    /// Saves all that isn't saved, for the change with this number.
    Save(u64),
    /// Writes all that the windows have over the file.
    Replace,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Read {
    /// A file that can't be used is said.
    Said,
    /// It is not: things stay as they are then.
    Quiet,
    /// The page opened, when `tried` and `failures` were as in [`State`].
    ForPage { tried: u64, failures: u64 },
}

impl Job {
    fn writes(self) -> bool {
        !matches!(self, Job::Read(_))
    }
}

struct State<K: Kept> {
    version: u64,
    /// What the file holds, with the `unsaved` changes made in it.
    value: Arc<K::Value>,
    /// Why the file isn't used.
    trouble: Option<String>,
    /// Why the last write failed, until one lands or the page is opened.
    error: Option<String>,
    /// How many writes failed.
    failures: u64,
    /// Changes that aren't in the file, by number.
    unsaved: Vec<(u64, K::Change)>,
    /// The number of the last change.
    last: u64,
    /// Up to this one, what is unsaved has failed; what comes after is on
    /// its way.
    tried: u64,
    jobs: VecDeque<Job>,
    running: Option<Job>,
    /// What was said on stderr last of a file that can't be read.
    said: Option<String>,
    wakers: Vec<Weak<dyn Fn() + Send + Sync>>,
    /// The feed is gone: finish the writes, then stop.
    closing: bool,
    /// Nobody waits any more for the jobs that aren't done.
    given_up: bool,
    #[cfg(test)]
    held: bool,
    /// How many writes landed.
    #[cfg(test)]
    saves: usize,
}

/// How a change went.
enum Outcome {
    OnItsWay,
    Saved,
    Failed(String),
}

impl<K: Kept> State<K> {
    /// Takes what the file holds.
    fn take(&mut self, mut value: K::Value) {
        for (_, change) in &self.unsaved {
            K::apply(change, &mut value);
        }
        if value != *self.value {
            self.value = Arc::new(value);
        }
        self.trouble = None;
    }

    /// A write for the changes up to `change` failed.
    fn fail(&mut self, change: u64, error: String) {
        if self.error.as_ref() != Some(&error) {
            eprintln!("noido: cannot save {}: {error}", K::NAME);
        }
        self.error = Some(error);
        self.failures += 1;
        self.tried = self.tried.max(change);
    }

    fn is_writing(&self) -> bool {
        (self.jobs.iter().chain(&self.running)).any(|job| job.writes())
    }

    fn is_idle(&self) -> bool {
        self.jobs.is_empty() && self.running.is_none()
    }

    /// Why what is unsaved is.
    fn why(&self) -> String {
        let why = self.error.as_ref().or(self.trouble.as_ref());
        why.cloned().unwrap_or_else(|| "it failed".to_owned())
    }

    fn outcome(&self, change: u64) -> Outcome {
        if self.unsaved.iter().all(|(number, _)| *number != change) {
            Outcome::Saved
        } else if change <= self.tried {
            Outcome::Failed(self.why())
        } else {
            Outcome::OnItsWay
        }
    }

    /// See [`Feed::failed`].
    fn failed(&self, change: &mut Option<u64>) -> Option<String> {
        match self.outcome((*change)?) {
            Outcome::OnItsWay => None,
            Outcome::Saved => {
                *change = None;
                None
            }
            Outcome::Failed(why) => {
                *change = None;
                Some(why)
            }
        }
    }
}

impl<K: Kept> Shared<K> {
    fn lock(&self) -> MutexGuard<'_, State<K>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Changes the state, and wakes the windows if there is something new
    /// for them: not under the lock, which they may want.
    fn update<T>(&self, change: impl FnOnce(&mut State<K>) -> T) -> T {
        let (result, wakers) = {
            let mut state = self.lock();
            let before = (
                state.value.clone(),
                state.trouble.clone(),
                state.error.clone(),
                state.failures,
            );
            let result = change(&mut state);
            let (value, trouble, error, failures) = before;
            let mut wakers = Vec::new();
            if value != state.value
                || trouble != state.trouble
                || error != state.error
                || failures != state.failures
            {
                state.version += 1;
                state.wakers.retain(|waker| {
                    let waker = waker.upgrade();
                    let there = waker.is_some();
                    wakers.extend(waker);
                    there
                });
            }
            (result, wakers)
        };
        for wake in wakers {
            wake();
        }
        result
    }

    fn run(&self, file: &K, job: Job) {
        match job {
            Job::Read(how) => self.read(file, how),
            Job::Save(change) => self.save(file, change),
            Job::Replace => {
                let (value, last) = {
                    let state = self.lock();
                    (state.value.clone(), state.last)
                };
                let replaced = file.replace(&value);
                self.update(|state| match replaced {
                    Ok(()) => {
                        state.unsaved.retain(|(number, _)| *number > last);
                        (state.trouble, state.error) = (None, None);
                        state.landed();
                    }
                    Err(e) => state.fail(last, e.to_string()),
                });
            }
        }
    }

    fn read(&self, file: &K, how: Read) {
        let read = file.load();
        if read.is_err() && how == Read::Quiet {
            return;
        }
        self.update(|state| {
            let had_trouble = state.trouble.is_some();
            // What failed after the page opened, it is to tell.
            if let Read::ForPage { failures, .. } = how
                && failures == state.failures
            {
                state.error = None;
            }
            match read {
                Ok(value) => {
                    if let Read::ForPage { tried, .. } = how
                        && !had_trouble
                    {
                        state.unsaved = std::mem::take(&mut state.unsaved)
                            .into_iter()
                            .filter_map(|(number, change)| {
                                let left = if number <= tried {
                                    K::outlives_page(&change)
                                } else {
                                    Some(change)
                                };
                                Some((number, left?))
                            })
                            .collect();
                    }
                    state.said = None;
                    state.take(value);
                    // The file couldn't be used when they were made. If a
                    // write is asked for, they go along with it.
                    if had_trouble && !state.unsaved.is_empty() && !state.is_writing() {
                        state.jobs.push_back(Job::Save(state.last));
                    }
                }
                Err(e) => {
                    state.trouble = file.trouble(&e);
                    let said = Some(e.to_string());
                    if state.said != said {
                        let path = file.path().display();
                        eprintln!("noido: cannot read {} ({path}): {e}", K::NAME);
                        state.said = said;
                    }
                }
            }
        });
    }

    /// Saves the changes that aren't in the file, one at a time, until one
    /// fails.
    fn save(&self, file: &K, last: u64) {
        loop {
            let (change, all) = {
                let state = self.lock();
                // Only this thread takes any away.
                let Some((_, change)) = state.unsaved.first() else {
                    return;
                };
                (change.clone(), state.value.clone())
            };
            let saved = file.save(&change, &all);
            let failed = saved.is_err();
            self.update(|state| match saved {
                Ok(value) => {
                    state.unsaved.remove(0);
                    state.take(value);
                    state.error = None;
                    state.landed();
                }
                Err(e) => {
                    let trouble = match &e {
                        SaveError::Load(e) => file.trouble(e),
                        SaveError::Write(_) => None,
                    };
                    if trouble.is_some() {
                        state.trouble = trouble;
                        state.error = None;
                        state.failures += 1;
                        state.tried = state.tried.max(last);
                    } else {
                        state.fail(last, e.to_string());
                    }
                }
            });
            if failed {
                return;
            }
        }
    }

    /// The feed's thread: does the jobs until the feed is gone and none is
    /// left.
    fn work(&self) {
        loop {
            let job = {
                let mut state = self.lock();
                loop {
                    if !state.is_held()
                        && let Some(job) = state.jobs.pop_front()
                    {
                        state.running = Some(job);
                        break job;
                    }
                    if state.closing {
                        return;
                    }
                    state = self.changed.wait(state).unwrap_or_else(|e| e.into_inner());
                }
            };
            self.finish(job);
        }
    }

    fn finish(&self, job: Job) {
        let Some(file) = &self.file else { return };
        // One that panics fails like one that errs: the thread goes on, or
        // whoever waits for it would for ever, a quit too.
        if catch_unwind(AssertUnwindSafe(|| self.run(file, job))).is_err() && job.writes() {
            self.update(|state| state.fail(state.last, "the write panicked".to_owned()));
        }
        self.lock().running = None;
        self.changed.notify_all();
    }
}

impl<K: Kept> State<K> {
    #[cfg(not(test))]
    fn is_held(&self) -> bool {
        false
    }

    #[cfg(test)]
    fn is_held(&self) -> bool {
        self.held && !self.closing
    }

    /// A write landed, which the tests count.
    fn landed(&mut self) {
        #[cfg(test)]
        {
            self.saves += 1;
        }
    }
}

impl<K: Kept> Feed<K> {
    /// What is in `file`, once it is read; without one, changes hold for
    /// this run only.
    pub fn load(file: Option<K>) -> Arc<Self> {
        let feed = Self::with(file, K::Value::default());
        feed.refresh();
        feed
    }

    /// `value`, until `file` is read.
    pub(crate) fn with(file: Option<K>, value: K::Value) -> Arc<Self> {
        let state = State {
            version: 0,
            value: Arc::new(value),
            trouble: None,
            error: None,
            failures: 0,
            unsaved: Vec::new(),
            last: 0,
            tried: 0,
            jobs: VecDeque::new(),
            running: None,
            said: None,
            wakers: Vec::new(),
            closing: false,
            given_up: false,
            #[cfg(test)]
            held: false,
            #[cfg(test)]
            saves: 0,
        };
        Arc::new(Self {
            shared: Arc::new(Shared {
                file,
                state: Mutex::new(state),
                changed: Condvar::new(),
            }),
            thread: Mutex::default(),
            watcher: Mutex::default(),
        })
    }

    pub(crate) fn file(&self) -> Option<&K> {
        self.shared.file.as_ref()
    }

    /// What the windows have, and a number that goes up when that, the
    /// trouble or the error changes.
    pub fn latest(&self) -> (u64, Arc<K::Value>) {
        let state = self.shared.lock();
        (state.version, state.value.clone())
    }

    /// Why the file isn't used, if it can't be.
    pub fn trouble(&self) -> Option<String> {
        self.shared.lock().trouble.clone()
    }

    /// Why the last change isn't in the file, unless the
    /// [`trouble`](Self::trouble) is why.
    pub fn error(&self) -> Option<String> {
        self.shared.lock().error.clone()
    }

    /// Whether there are changes that aren't in the file, and the
    /// [`trouble`](Self::trouble) or the [`error`](Self::error) is why.
    pub fn is_failing(&self) -> bool {
        let state = self.shared.lock();
        !state.unsaved.is_empty() && (state.trouble.is_some() || state.error.is_some())
    }

    /// Calls `waker` at each new version, for as long as its owner has it.
    pub fn wake(&self, waker: &Waker) {
        self.shared.lock().wakers.push(Arc::downgrade(waker));
    }

    /// Makes the change, for every window now and in the file soon. Gives
    /// its number, for [`failed`](Self::failed).
    pub fn change(&self, change: K::Change) -> u64 {
        let number = self.shared.update(|state| {
            let mut value = (*state.value).clone();
            K::apply(&change, &mut value);
            state.value = Arc::new(value);
            state.last += 1;
            state.unsaved.push((state.last, change));
            if self.shared.file.is_none() {
                state.fail(state.last, "there is no folder to save in".to_owned());
            }
            state.last
        });
        self.ask(Job::Save(number));
        number
    }

    /// Why the `change` isn't in the file, once it has failed. Then, or once
    /// it is saved, `change` is `None`: it is told once.
    pub fn failed(&self, change: &mut Option<u64>) -> Option<String> {
        self.shared.lock().failed(change)
    }

    pub fn is_on_its_way(&self, change: u64) -> bool {
        matches!(self.shared.lock().outcome(change), Outcome::OnItsWay)
    }

    /// Writes what the windows have over a file that can't be used.
    pub fn replace_file(&self) {
        self.ask(Job::Replace);
    }

    /// Reads the file again as the page opens: that shows what is in the
    /// file. Of the changes that have failed to save, only those are kept
    /// that [aren't on it](Kept::outlives_page), or all if the file couldn't
    /// be used until now: they are saved then.
    /// One still on its way is not dropped, whether it fails or not.
    ///
    /// Gives why the change `left` has failed, as [`failed`](Self::failed)
    /// does: it can't be asked once that is dropped.
    pub fn page_opens(&self, left: &mut Option<u64>) -> Option<String> {
        let (failed, read) = {
            let state = self.shared.lock();
            let read = Read::ForPage {
                tried: state.tried,
                failures: state.failures,
            };
            (state.failed(left), read)
        };
        self.ask(Job::Read(read));
        failed
    }

    /// [`refresh`](Self::refresh), but if the file can't be used, all stays
    /// as it is, and nothing is said.
    pub fn look_again(&self) {
        self.ask(Job::Read(Read::Quiet));
    }

    /// Reads the file again, which another noido may have written.
    pub fn refresh(&self) {
        self.ask(Job::Read(Read::Said));
    }

    /// Queues `job`, unless it would do nothing more than the last one.
    fn ask(&self, job: Job) {
        if self.shared.file.is_none() {
            return;
        }
        {
            let mut state = self.shared.lock();
            match (state.jobs.back_mut(), job) {
                (Some(last), _) if *last == job => {}
                (Some(last @ Job::Save(_)), Job::Save(_)) => *last = job,
                _ => state.jobs.push_back(job),
            }
        }
        if self.start() {
            self.shared.changed.notify_all();
            return;
        }
        // Without a thread, it is done here: nothing is lost.
        loop {
            let mut state = self.shared.lock();
            let Some(job) = state.jobs.pop_front() else {
                return;
            };
            state.running = Some(job);
            drop(state);
            self.shared.finish(job);
        }
    }

    /// Starts the thread if it isn't running; says whether it is.
    fn start(&self) -> bool {
        let mut thread = self.thread.lock().unwrap_or_else(|e| e.into_inner());
        if thread.is_none() {
            let shared = self.shared.clone();
            *thread = thread::Builder::new()
                .name("noido-choices".into())
                .spawn(move || shared.work())
                .inspect_err(|e| eprintln!("noido: cannot start a thread for {}: {e}", K::NAME))
                .ok();
        }
        thread.is_some()
    }

    /// Waits until `done`, or what isn't is given up, for no longer than
    /// `limit`; whether it is done.
    fn wait(&self, limit: Option<Duration>, done: impl Fn(&State<K>) -> bool) -> bool {
        let end = limit.map(|limit| Instant::now() + limit);
        let mut state = self.shared.lock();
        while !done(&state) && !state.given_up {
            let left = end.map(|end| end.saturating_duration_since(Instant::now()));
            let changed = &self.shared.changed;
            state = match left {
                Some(Duration::ZERO) => return false,
                Some(left) => {
                    let waited = changed.wait_timeout(state, left);
                    waited.unwrap_or_else(|e| e.into_inner()).0
                }
                None => changed.wait(state).unwrap_or_else(|e| e.into_inner()),
            };
        }
        done(&state)
    }

    #[cfg(test)]
    pub(crate) fn hold(&self, held: bool) {
        self.shared.lock().held = held;
        self.shared.changed.notify_all();
    }

    /// Waits until all that was asked for is done, but for a feed on
    /// [`hold`](Self::hold).
    #[cfg(test)]
    pub(crate) fn settle(&self) {
        self.wait(None, |state| state.held || state.is_idle());
    }

    /// How many writes have landed since this was last asked.
    #[cfg(test)]
    pub(crate) fn take_saves(&self) -> usize {
        std::mem::take(&mut self.shared.lock().saves)
    }

    #[cfg(test)]
    pub(crate) fn has_unsaved(&self) -> bool {
        !self.shared.lock().unsaved.is_empty()
    }
}

impl<K: Kept> Drop for Feed<K> {
    /// Finishes the writes, so that no change is lost but those given up. A
    /// read is of no use any more, and may hang.
    fn drop(&mut self) {
        let writes = {
            let mut state = self.shared.lock();
            state.closing = true;
            state.jobs.retain(|job| job.writes());
            state.is_writing() && !state.given_up
        };
        self.shared.changed.notify_all();
        let thread = self.thread.get_mut().unwrap_or_else(|e| e.into_inner());
        if let Some(thread) = thread.take()
            && writes
        {
            let _ = thread.join();
        }
    }
}

/// Reads both files again, and waits for them no longer than `limit` in all.
pub fn read_both<A: Kept, B: Kept>(a: &Feed<A>, b: &Feed<B>, limit: Duration) {
    let end = Instant::now() + limit;
    let left = || Some(end.saturating_duration_since(Instant::now()));
    a.refresh();
    b.refresh();
    a.wait(left(), State::is_idle);
    b.wait(left(), State::is_idle);
}

/// The last change made on a page, and who says so if it isn't saved: the
/// page, or a notice once that has closed.
#[derive(Default)]
pub struct LastChange {
    /// Its number, until the open page has told how it went.
    on_page: Option<u64>,
    /// Its number once the page has closed without telling.
    left: Option<u64>,
    /// Why it failed, if the file was read anew for the page before anyone
    /// could tell.
    dropped: Option<String>,
}

impl LastChange {
    /// The page opens: it tells what no one has yet.
    pub fn page_opens(&mut self) {
        self.on_page = self.left.take();
    }

    /// [`page_opens`](Self::page_opens), for a page that shows what is in
    /// the file: see [`Feed::page_opens`].
    pub fn page_rereads<K: Kept>(&mut self, feed: &Feed<K>) {
        self.dropped = feed.page_opens(&mut self.left);
        self.page_opens();
    }

    /// The change with this `number` was made on the page.
    pub fn made(&mut self, number: u64) {
        self.on_page = Some(number);
    }

    /// What the open page is to say now: why the last change to the file
    /// isn't in it.
    pub fn page_says<K: Kept>(&mut self, feed: &Feed<K>) -> Option<String> {
        // Asked first: the error is there by then.
        self.on_page = self.on_page.filter(|change| feed.is_on_its_way(*change));
        feed.error()
    }

    pub fn page_closes<K: Kept>(&mut self, feed: &Feed<K>) {
        let untold = self.on_page.take();
        // With trouble, the page has said already that nothing is saved.
        self.left = untold.filter(|_| feed.trouble().is_none());
    }

    /// Why a change made on the page couldn't be saved, if that came out
    /// after it had closed; told once.
    pub fn failed_since<K: Kept>(&mut self, feed: &Feed<K>) -> Option<String> {
        (self.dropped.take()).or_else(|| feed.failed(&mut self.left))
    }
}

/// A feed as quitting knows it.
pub trait Quitting: Send + Sync {
    /// Waits until the changes made so far are written or have failed, or
    /// `end` has come.
    fn flush(&self, end: Instant);
    /// Tries once more to save what failed.
    fn retry(&self);
    /// What isn't in the file once the write under way is done, or `end`
    /// has come.
    fn unsaved_by(&self, end: Instant) -> Option<Unsaved>;
    /// Has nothing wait any more for what isn't written.
    fn give_up(&self);
}

impl<K: Kept> Quitting for Feed<K> {
    fn flush(&self, end: Instant) {
        let left = end.saturating_duration_since(Instant::now());
        self.wait(Some(left), |state| !state.is_writing());
    }

    fn retry(&self) {
        let last = {
            let state = self.shared.lock();
            if state.unsaved.is_empty() || state.is_writing() {
                return;
            }
            state.last
        };
        self.ask(Job::Save(last));
    }

    fn unsaved_by(&self, end: Instant) -> Option<Unsaved> {
        let left = end.saturating_duration_since(Instant::now());
        let written = self.wait(Some(left), |state| !state.is_writing());
        let state = self.shared.lock();
        if written && state.unsaved.is_empty() {
            return None;
        }
        Some(Unsaved {
            name: K::NAME.to_owned(),
            why: if written {
                state.why()
            } else {
                "the disk does not answer".to_owned()
            },
            // Not worth a question: it is quickly chosen again.
            lost: false,
        })
    }

    fn give_up(&self) {
        self.shared.lock().given_up = true;
        self.shared.changed.notify_all();
    }
}

/// The feeds of the process, for quitting.
#[derive(Clone, Default)]
pub struct Feeds(pub Vec<Arc<dyn Quitting>>);

impl Feeds {
    /// Waits for the writes and tries once more what failed, until `end` at
    /// most: what isn't saved even so.
    pub fn save_by(&self, end: Instant) -> Vec<Unsaved> {
        for feed in &self.0 {
            feed.flush(end);
        }
        for feed in &self.0 {
            feed.retry();
        }
        (self.0.iter())
            .filter_map(|feed| feed.unsaved_by(end))
            .collect()
    }

    pub fn give_up(&self) {
        for feed in &self.0 {
            feed.give_up();
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::mpsc;

    use super::*;

    /// A disk whose every access waits until the test answers it.
    struct Disk {
        /// What it was asked: a change saved, or `None` for a read.
        asked: mpsc::Sender<Option<u32>>,
        answers: Mutex<mpsc::Receiver<Result<(), &'static str>>>,
        /// Bits, each of them a choice; another noido sets some too.
        holds: Arc<Mutex<u32>>,
    }

    impl Disk {
        fn answer(&self, asked: Option<u32>) -> Result<(), io::Error> {
            let _ = self.asked.send(asked);
            let answer = lock(&self.answers).recv_timeout(Duration::from_secs(30));
            answer.expect("no answer").map_err(io::Error::other)
        }
    }

    fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(|e| e.into_inner())
    }

    impl Kept for Disk {
        type Value = u32;
        /// The bits to set.
        type Change = u32;

        const NAME: &'static str = "the bits";

        fn path(&self) -> &Path {
            Path::new("the disk")
        }

        fn load(&self) -> Result<u32, LoadError> {
            // As of before the answer: a slow disk gives old news.
            let holds = *lock(&self.holds);
            self.answer(None).map_err(LoadError::Io)?;
            Ok(holds)
        }

        fn save(&self, change: &u32, _all: &u32) -> Result<u32, SaveError> {
            self.answer(Some(*change)).map_err(SaveError::Write)?;
            let mut holds = lock(&self.holds);
            *holds |= change;
            Ok(*holds)
        }

        fn replace(&self, value: &u32) -> io::Result<()> {
            self.answer(Some(*value))?;
            *lock(&self.holds) = *value;
            Ok(())
        }

        fn apply(change: &u32, value: &mut u32) {
            *value |= change;
        }

        fn trouble(&self, error: &LoadError) -> Option<String> {
            Some(error.to_string())
        }

        /// Only the lowest bit isn't on the page.
        fn outlives_page(change: &u32) -> Option<u32> {
            (change & 1 != 0).then_some(1)
        }
    }

    struct Rig {
        feed: Arc<Feed<Disk>>,
        asked: mpsc::Receiver<Option<u32>>,
        answer: mpsc::Sender<Result<(), &'static str>>,
        holds: Arc<Mutex<u32>>,
    }

    impl Rig {
        fn new() -> Self {
            let (asked_tx, asked) = mpsc::channel();
            let (answer, answers) = mpsc::channel();
            let holds = Arc::default();
            let disk = Disk {
                asked: asked_tx,
                answers: Mutex::new(answers),
                holds: Arc::clone(&holds),
            };
            Self {
                feed: Feed::with(Some(disk), 0),
                asked,
                answer,
                holds,
            }
        }

        /// What the disk is asked next, for which the feed's thread waits.
        fn next(&self) -> Option<u32> {
            self.asked.recv_timeout(Duration::from_secs(30)).unwrap()
        }

        fn shown(&self) -> u32 {
            *self.feed.latest().1
        }

        fn holds(&self) -> u32 {
            *lock(&self.holds)
        }
    }

    /// Writes down what quitting asks of it, and can't save.
    #[derive(Default)]
    pub(crate) struct Failing(Mutex<Vec<&'static str>>);

    impl Failing {
        pub(crate) fn feeds() -> (Feeds, Arc<Self>) {
            let failing = Arc::new(Self::default());
            (Feeds(vec![failing.clone()]), failing)
        }

        /// What was asked since this was last called.
        pub(crate) fn asked(&self) -> Vec<&'static str> {
            std::mem::take(&mut *lock(&self.0))
        }
    }

    impl Quitting for Failing {
        fn flush(&self, _end: Instant) {
            lock(&self.0).push("flush");
        }

        fn retry(&self) {
            lock(&self.0).push("retry");
        }

        fn unsaved_by(&self, _end: Instant) -> Option<Unsaved> {
            lock(&self.0).push("unsaved");
            Some(Unsaved {
                name: "the settings".to_owned(),
                why: "full".to_owned(),
                lost: false,
            })
        }

        fn give_up(&self) {
            lock(&self.0).push("give up");
        }
    }

    #[test]
    fn a_change_holds_at_once_and_is_saved_in_its_turn() {
        let rig = Rig::new();
        rig.feed.change(1);
        assert_eq!(rig.next(), Some(1));
        // The first hangs, and the window goes on.
        let mut second = Some(rig.feed.change(2));
        assert_eq!(rig.shown(), 3);
        assert_eq!(rig.holds(), 0);
        assert!(rig.feed.is_on_its_way(second.unwrap()));
        // Another noido's comes in between.
        *lock(&rig.holds) |= 8;
        rig.answer.send(Ok(())).unwrap();
        assert_eq!(rig.next(), Some(2));
        rig.answer.send(Ok(())).unwrap();
        rig.feed.settle();
        assert_eq!((rig.shown(), rig.holds()), (11, 11));
        assert_eq!(rig.feed.failed(&mut second), None);
        assert_eq!(second, None);
    }

    #[test]
    fn a_read_does_not_undo_a_change_on_its_way() {
        let rig = Rig::new();
        rig.feed.refresh();
        assert_eq!(rig.next(), None);
        // While the old is read, and while the change waits.
        rig.feed.change(2);
        rig.feed.refresh();
        rig.answer.send(Ok(())).unwrap();
        assert_eq!(rig.next(), Some(2));
        assert_eq!(rig.shown(), 2);
        rig.answer.send(Ok(())).unwrap();
        assert_eq!(rig.next(), None);
        assert_eq!(rig.shown(), 2);
        rig.answer.send(Ok(())).unwrap();
        rig.feed.settle();
        assert_eq!(rig.shown(), 2);
    }

    #[test]
    fn a_failure_is_told_and_goes_along_with_the_next_change() {
        let rig = Rig::new();
        let woken = Arc::new(Mutex::new(0));
        let count = woken.clone();
        let waker: Waker = Arc::new(move || *lock(&count) += 1);
        rig.feed.wake(&waker);
        let mut first = Some(rig.feed.change(1));
        assert_eq!(*lock(&woken), 1);
        rig.answer.send(Err("full")).unwrap();
        rig.feed.settle();
        assert_eq!(*lock(&woken), 2);
        assert_eq!(rig.feed.error().as_deref(), Some("full"));
        assert_eq!(rig.feed.failed(&mut first).as_deref(), Some("full"));
        assert_eq!(rig.feed.failed(&mut first), None, "told twice");
        assert_eq!(rig.shown(), 1, "not kept for this run");
        rig.feed.change(2);
        for _ in 0..2 {
            rig.answer.send(Ok(())).unwrap();
        }
        rig.feed.settle();
        let asked: Vec<_> = rig.asked.try_iter().collect();
        assert_eq!(asked, [Some(1), Some(1), Some(2)]);
        assert_eq!(rig.feed.error(), None);
        assert_eq!(rig.holds(), 3);
    }

    /// Whether it is read for the page or not.
    #[test]
    fn changes_are_saved_once_a_file_that_could_not_be_used_can_be() {
        for for_page in [false, true] {
            let rig = Rig::new();
            rig.answer.send(Err("damaged")).unwrap();
            rig.feed.refresh();
            rig.feed.settle();
            assert_eq!(rig.feed.trouble().as_deref(), Some("damaged"));
            rig.feed.change(2);
            fail(&rig);
            // Still damaged: nothing more is tried.
            rig.answer.send(Err("damaged")).unwrap();
            rig.feed.refresh();
            rig.feed.settle();
            assert_eq!(rig.shown(), 2);
            let _: Vec<_> = rig.asked.try_iter().collect();
            *lock(&rig.holds) = 8;
            for _ in 0..2 {
                rig.answer.send(Ok(())).unwrap();
            }
            if for_page {
                rig.feed.page_opens(&mut None);
            } else {
                rig.feed.refresh();
            }
            rig.feed.settle();
            let asked: Vec<_> = rig.asked.try_iter().collect();
            assert_eq!(asked, [None, Some(2)], "{for_page}");
            assert_eq!((rig.shown(), rig.holds()), (10, 10));
            assert_eq!((rig.feed.trouble(), rig.feed.error()), (None, None));
        }
    }

    #[test]
    fn a_page_drops_what_failed_before_it_opened_and_nothing_else() {
        let rig = Rig::new();
        for change in [1, 2] {
            rig.answer.send(Err("full")).unwrap();
            rig.feed.change(change);
            rig.feed.settle();
        }
        assert_eq!(rig.shown(), 3);
        let _: Vec<_> = rig.asked.try_iter().collect();
        rig.feed.page_opens(&mut None);
        assert_eq!(rig.next(), None);
        // Made on the page, before the disk has answered.
        rig.feed.change(4);
        for _ in 0..3 {
            rig.answer.send(Ok(())).unwrap();
        }
        rig.feed.settle();
        assert_eq!((rig.shown(), rig.holds()), (5, 5));
    }

    #[test]
    fn a_change_that_fails_after_its_page_was_opened_anew_stays_and_is_told() {
        let rig = Rig::new();
        let mut change = left(&rig, 2);
        change.page_rereads(&rig.feed);
        rig.answer.send(Err("full")).unwrap();
        assert_eq!(rig.next(), None);
        rig.answer.send(Ok(())).unwrap();
        rig.feed.settle();
        assert_eq!(rig.shown(), 2, "dropped, though it had not failed");
        assert_eq!(change.failed_since(&rig.feed), None, "told twice");
        assert_eq!(change.page_says(&rig.feed).as_deref(), Some("full"));
        // The next time, it has failed.
        change.page_closes(&rig.feed);
        rig.answer.send(Ok(())).unwrap();
        change.page_rereads(&rig.feed);
        rig.feed.settle();
        assert_eq!(rig.shown(), 0);
        assert_eq!(change.page_says(&rig.feed), None);
    }

    /// Before its window could say so.
    #[test]
    fn a_failure_that_the_page_drops_is_told() {
        let rig = Rig::new();
        let mut change = left(&rig, 2);
        fail(&rig);
        rig.answer.send(Ok(())).unwrap();
        change.page_rereads(&rig.feed);
        rig.feed.settle();
        assert_eq!(rig.shown(), 0);
        assert_eq!(change.page_says(&rig.feed), None);
        assert_eq!(change.failed_since(&rig.feed).as_deref(), Some("full"));
        assert_eq!(change.failed_since(&rig.feed), None);
    }

    /// Two files that hang take no longer than one.
    #[test]
    fn both_files_are_read_side_by_side() {
        let (a, b) = (Rig::new(), Rig::new());
        thread::scope(|scope| {
            let reads = scope.spawn(|| read_both(&a.feed, &b.feed, READ_WAIT));
            assert_eq!((a.next(), b.next()), (None, None));
            assert!(!reads.is_finished());
            assert!(!a.feed.shared.lock().is_idle(), "one after the other");
            for rig in [&a, &b] {
                rig.answer.send(Ok(())).unwrap();
            }
        });
        a.feed.refresh();
        b.feed.refresh();
        read_both(&a.feed, &b.feed, Duration::ZERO);
        for rig in [&a, &b] {
            rig.answer.send(Ok(())).unwrap();
        }
    }

    #[test]
    fn quitting_waits_for_the_write_and_tries_a_failed_one_once_more() {
        let rig = Rig::new();
        let feeds = Feeds(vec![rig.feed.clone()]);
        rig.feed.change(1);
        assert_eq!(rig.next(), Some(1));
        let quit = thread::spawn({
            let feeds = feeds.clone();
            move || feeds.save_by(Instant::now() + Duration::from_secs(30))
        });
        rig.answer.send(Err("full")).unwrap();
        assert_eq!(rig.next(), Some(1), "not tried again");
        rig.answer.send(Ok(())).unwrap();
        assert_eq!(quit.join().unwrap(), []);
        assert_eq!(rig.holds(), 1);
    }

    #[test]
    fn quitting_says_what_is_not_saved_and_does_not_wait_for_ever() {
        let rig = Rig::new();
        let feeds = Feeds(vec![rig.feed.clone()]);
        let unsaved = |why: &str| {
            [Unsaved {
                name: "the bits".to_owned(),
                why: why.to_owned(),
                lost: false,
            }]
        };
        rig.feed.change(1);
        for why in ["full", "still full"] {
            rig.answer.send(Err(why)).unwrap();
        }
        let soon = Instant::now() + Duration::from_secs(30);
        assert_eq!(feeds.save_by(soon), unsaved("still full"));
        // This one doesn't answer.
        rig.feed.change(2);
        assert_eq!(rig.next(), Some(1));
        assert_eq!(rig.next(), Some(1));
        assert_eq!(rig.next(), Some(1));
        assert_eq!(
            feeds.save_by(Instant::now()),
            unsaved("the disk does not answer")
        );
        assert_eq!(rig.asked.try_iter().next(), None, "waited for the disk");
        feeds.give_up();
        assert_eq!(rig.holds(), 0);
        rig.answer.send(Ok(())).unwrap();
    }

    #[test]
    fn a_read_that_hangs_does_not_hold_up_quitting_with_a_change() {
        let rig = Rig::new();
        rig.feed.refresh();
        assert_eq!(rig.next(), None);
        rig.feed.change(1);
        let feeds = Feeds(vec![rig.feed.clone()]);
        let unsaved = feeds.save_by(Instant::now());
        assert_eq!(unsaved.len(), 1);
        assert_eq!(unsaved[0].why, "the disk does not answer");
        assert_eq!(rig.asked.try_iter().next(), None, "waited for the disk");
        feeds.give_up();
        drop(feeds);
        let Rig { feed, answer, .. } = rig;
        drop(feed);
        answer.send(Ok(())).expect("waited for the read");
    }

    /// Nothing of the reader's hangs on what is only read.
    #[test]
    fn quitting_does_not_wait_for_a_read() {
        let rig = Rig::new();
        rig.feed.refresh();
        assert_eq!(rig.next(), None);
        let feeds = Feeds(vec![rig.feed.clone()]);
        assert_eq!(feeds.save_by(Instant::now()), []);
        drop(feeds);
        let Rig { feed, answer, .. } = rig;
        drop(feed);
        // Nobody takes the answer once the read has been waited for in vain.
        answer.send(Ok(())).expect("waited for the read");
    }

    #[test]
    fn a_feed_that_goes_has_nothing_more_read() {
        let Rig {
            feed,
            asked,
            answer,
            ..
        } = Rig::new();
        feed.change(1);
        assert_eq!(asked.recv_timeout(Duration::from_secs(30)), Ok(Some(1)));
        feed.refresh();
        let shared = feed.shared.clone();
        let going = thread::spawn(move || drop(feed));
        // The disk answers once the feed is going, or the read could begin
        // before that.
        let guard = Instant::now() + Duration::from_secs(30);
        while !shared.lock().closing {
            assert!(Instant::now() < guard, "never went");
            thread::sleep(Duration::from_millis(1));
        }
        answer.send(Ok(())).unwrap();
        drop(answer);
        going.join().unwrap();
        assert_eq!(asked.try_iter().next(), None);
    }

    /// A change of `bits` made on a page, which closes before the disk answers.
    fn left(rig: &Rig, bits: u32) -> LastChange {
        let mut change = LastChange::default();
        change.page_opens();
        change.made(rig.feed.change(bits));
        assert_eq!(rig.next(), Some(bits));
        assert_eq!(change.page_says(&rig.feed), None);
        change.page_closes(&rig.feed);
        assert_eq!(change.failed_since(&rig.feed), None);
        change
    }

    fn fail(rig: &Rig) {
        rig.answer.send(Err("full")).unwrap();
        rig.feed.settle();
    }

    #[test]
    fn a_change_that_fails_after_its_page_closed_is_told_once() {
        let rig = Rig::new();
        let mut change = left(&rig, 1);
        fail(&rig);
        assert_eq!(change.failed_since(&rig.feed).as_deref(), Some("full"));
        assert_eq!(change.failed_since(&rig.feed), None);
    }

    #[test]
    fn what_the_page_has_told_is_not_told_again() {
        let rig = Rig::new();
        let mut change = LastChange::default();
        change.page_opens();
        change.made(rig.feed.change(1));
        fail(&rig);
        assert_eq!(change.page_says(&rig.feed).as_deref(), Some("full"));
        assert_eq!(change.page_says(&rig.feed).as_deref(), Some("full"));
        change.page_closes(&rig.feed);
        assert_eq!(change.failed_since(&rig.feed), None);
    }

    #[test]
    fn a_page_opened_anew_tells_of_a_change_still_on_its_way() {
        let rig = Rig::new();
        let mut change = left(&rig, 1);
        change.page_opens();
        fail(&rig);
        assert_eq!(change.failed_since(&rig.feed), None, "told twice");
        assert_eq!(change.page_says(&rig.feed).as_deref(), Some("full"));
        change.page_closes(&rig.feed);
        assert_eq!(change.failed_since(&rig.feed), None);
    }

    #[test]
    fn a_page_opened_and_closed_in_between_does_not_hide_a_failure() {
        let rig = Rig::new();
        let mut change = left(&rig, 1);
        change.page_opens();
        assert_eq!(change.page_says(&rig.feed), None);
        change.page_closes(&rig.feed);
        fail(&rig);
        assert_eq!(change.failed_since(&rig.feed).as_deref(), Some("full"));
    }

    #[test]
    fn what_was_asked_for_is_written_when_the_feed_goes() {
        let Rig {
            feed,
            asked: _asked,
            answer,
            holds,
        } = Rig::new();
        feed.change(1);
        feed.change(2);
        for _ in 0..2 {
            answer.send(Ok(())).unwrap();
        }
        drop(feed);
        assert_eq!(*lock(&holds), 3);
    }
}
