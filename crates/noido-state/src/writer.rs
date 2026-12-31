//! The thread that writes a store's files, so the caller never waits for
//! the disk: its writes and renames are taken one at a time, in the order
//! they were made.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::lookup::Replaced;
use crate::names::{self, StateId};
use crate::{Unwritten, Work};

/// An open document: a number of its own for each time one is opened.
pub(crate) type DocId = u64;

/// An open document that a document's file is known to in full.
#[derive(Clone, Copy)]
struct Owner {
    document: DocId,
    /// Of the bytes that `document` read or wrote. It owns the file only
    /// while they are what is there: another process, a sync or an editor
    /// may have replaced them, and says nothing of it here.
    content: blake3::Hash,
}

impl Owner {
    /// Whether the file, which holds `bytes`, is `document`'s own.
    fn is(&self, document: DocId, bytes: &[u8]) -> bool {
        self.document == document && self.content == blake3::hash(bytes)
    }
}

/// Whether `document` is one of the `owners` of a file that holds `bytes`: it
/// was given all that is in it, or wrote it.
fn knows(owners: &[Owner], document: DocId, bytes: &[u8]) -> bool {
    owners.iter().any(|owner| owner.is(document, bytes))
}

/// The document that followed another, which was moved to its path.
#[derive(Clone, Debug)]
pub(crate) struct Follower {
    pub(crate) path: String,
    /// Which of the moves to that path it was, see [`crate::Entry::moves`].
    pub(crate) nth: u32,
}

/// What becomes of the file that a document's entry was read from, when it
/// isn't the document's own.
#[derive(Clone, Debug)]
pub(crate) struct Leave {
    pub(crate) file: PathBuf,
    pub(crate) id: StateId,
    /// Of its text, as it was read: with anything else in it, it stays as it
    /// is.
    pub(crate) content: blake3::Hash,
    /// The document as it is now, if it was moved: the file says so before
    /// that is saved.
    pub(crate) followed_by: Option<Follower>,
    /// Whether the file is to go once all that is in it was saved for the
    /// document.
    pub(crate) goes: bool,
}

/// What a document that was given the entry of another file has to see to,
/// each part until it is done: a save that fails leaves it to the next.
#[derive(Debug, Default)]
pub(crate) struct Given {
    /// The entry of its path that is to be kept aside before the save.
    pub(crate) replaced: Option<Replaced>,
    /// What becomes of the file that it started from.
    pub(crate) leave: Option<Leave>,
}

/// What a write of a document's file is for.
#[derive(Clone)]
pub(crate) struct ForDocument {
    pub(crate) id: StateId,
    pub(crate) document: DocId,
    /// What the text has of the reader's.
    pub(crate) work: Arc<Work>,
    /// Seen to with the write. Best effort: none of the document's work hangs
    /// on it, and what the write itself would lose it keeps.
    pub(crate) given: Arc<Mutex<Given>>,
}

/// What a write replaces.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Target {
    Document(StateId),
    /// One that is no document's.
    File(PathBuf),
}

impl Target {
    /// Of a write of `named`.
    fn of(named: &Path, document: Option<&ForDocument>) -> Self {
        match document {
            Some(document) => Self::Document(document.id.clone()),
            None => Self::File(named.to_path_buf()),
        }
    }
}

/// One piece of work for the writer.
#[derive(Clone)]
pub(crate) enum Job {
    /// Replaces the file `named` with `text` by way of `temp`. A document's
    /// is the one that has its id, or else `named`; what is there is kept
    /// first if need be, see [`keep_at_risk`].
    Write {
        named: PathBuf,
        temp: PathBuf,
        text: String,
        document: Option<ForDocument>,
    },
    /// Removes all that is kept for the document at `path`, whose file has
    /// the `id`, and says how that went.
    Forget {
        id: StateId,
        path: PathBuf,
        answer: Sender<Result<(), Unwritten>>,
    },
    /// Panics: for the tests of a job that goes wrong.
    #[cfg(test)]
    Panic,
}

impl Job {
    fn touches(&self, touched: &StateId) -> bool {
        match self {
            Job::Write { document, .. } => (document.as_ref()).is_some_and(|d| d.id == *touched),
            Job::Forget { id, .. } => id == touched,
            #[cfg(test)]
            Job::Panic => false,
        }
    }

    /// The document it is for.
    fn document(&self) -> Option<DocId> {
        match self {
            Job::Write { document, .. } => document.as_ref().map(|d| d.document),
            Job::Forget { .. } => None,
            #[cfg(test)]
            Job::Panic => None,
        }
    }

    /// Whether this is a write of the file that `other` writes, by the same
    /// document: whatever else is in it, only its content would be left.
    fn replaces(&self, other: &Job) -> bool {
        match (self, other) {
            (
                Job::Write {
                    named, document, ..
                },
                Job::Write {
                    named: old_named,
                    document: old,
                    ..
                },
            ) => {
                Target::of(named, document.as_ref()) == Target::of(old_named, old.as_ref())
                    && self.document() == other.document()
            }
            _ => false,
        }
    }

    /// Does the job, with what `shared` knows of the owners of its files: the
    /// hash of what a document's file holds now.
    fn run(&self, shared: &Shared) -> io::Result<Option<blake3::Hash>> {
        match self {
            Job::Write {
                named,
                temp,
                text,
                document,
            } => {
                if let Some(dir) = named.parent() {
                    fs::create_dir_all(dir)?;
                }
                if let Some(document) = document {
                    shared.make_way(document);
                }
                shared.step()?;
                write_atomically(temp, text, || match document {
                    Some(ForDocument { id, document, .. }) => {
                        keep_at_risk(id, named, &shared.owners(id), *document, text.as_bytes())
                    }
                    None => Ok(named.clone()),
                })?;
                Ok(document.as_ref().map(|document| {
                    shared.clear_up(document);
                    blake3::hash(text.as_bytes())
                }))
            }
            Job::Forget { id, path, .. } => shared.forget(id, path).map(|()| None),
            #[cfg(test)]
            Job::Panic => panic!("a job that goes wrong"),
        }
    }
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    /// The job under way: still pending, and what a read of its file sees.
    current: Option<Job>,
    /// Documents whose last write failed, until that is taken. Not by file:
    /// another document's may be the same.
    failed: HashSet<DocId>,
    /// Why the last write of each of these documents failed.
    errors: HashMap<DocId, (String, io::ErrorKind)>,
    /// What of the reader's is on disk for each document: what its last
    /// write to land had, or what was read. Nothing for one without a file.
    landed: HashMap<DocId, Arc<Work>>,
    /// The documents opened, each for as long as it is open. What `failed`,
    /// `errors` and `landed` have of one goes soon after it.
    open: HashMap<DocId, Weak<DocId>>,
    /// What wakes a document when it gets into `failed`, while it is open.
    wakers: HashMap<DocId, Weak<dyn Fn() + Send + Sync>>,
    /// What it was printed for that a write failed, until one lands.
    warned: HashSet<Target>,
    /// The documents that read each document's file in full or wrote it, the
    /// last one last, each once. Only those were made with all of the
    /// annotations in it, and only in the bytes they read or wrote.
    owners: HashMap<StateId, Vec<Owner>>,
    /// Which document followed that of a file, for one that is open still
    /// though its path is gone: what it saves from then on says so too.
    followed: HashMap<StateId, Follower>,
    /// The writer is being dropped: finish the queue, then stop.
    closing: bool,
    /// Nobody waits any more for the jobs that aren't done.
    given_up: bool,
    #[cfg(any(test, feature = "test-util"))]
    held: bool,
    /// How many more changes of files are done before all fail.
    #[cfg(any(test, feature = "test-util"))]
    fails_after: Option<usize>,
    #[cfg(test)]
    finished: usize,
    /// How often [`Waits`] were waited for.
    #[cfg(test)]
    waits: usize,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
}

impl Queue {
    fn busy(&self) -> bool {
        !self.jobs.is_empty() || self.current.is_some()
    }

    /// Whether a job that touches the file of `id` is queued or under way.
    fn touches(&self, id: &StateId) -> bool {
        self.jobs
            .iter()
            .chain(&self.current)
            .any(|job| job.touches(id))
    }

    /// Makes `owner` the last one of the file of `id`, in place of what it
    /// was to it before and of the owners that are gone.
    fn own(&mut self, id: &StateId, owner: Owner) {
        let owners = self.owners.entry(id.clone()).or_default();
        owners
            .retain(|old| old.document != owner.document && self.open.contains_key(&old.document));
        owners.push(owner);
    }

    /// Forgets the documents that were closed, but for those with a job to
    /// go, which would leave something of them here again.
    fn forget_closed(&mut self) {
        let jobs = || self.jobs.iter().chain(&self.current);
        let gone: Vec<DocId> = self
            .open
            .iter()
            .filter(|(_, slot)| slot.strong_count() == 0)
            .map(|(document, _)| *document)
            .filter(|document| jobs().all(|job| job.document() != Some(*document)))
            .collect();
        for document in gone {
            self.open.remove(&document);
            self.failed.remove(&document);
            self.errors.remove(&document);
            self.landed.remove(&document);
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn owners(&self, id: &StateId) -> Vec<Owner> {
        self.lock().owners.get(id).cloned().unwrap_or_default()
    }

    /// What has to be done of the document's [`Given`] before its write. A
    /// crash after any of it is as if the document had not been opened: what
    /// is put aside is still in its file as well, and [`crate::lookup`] takes
    /// a file that says the document followed it, and has no newer entry.
    fn make_way(&self, of: &ForDocument) {
        let mut given = lock_given(&of.given);
        if let Some(replaced) = &given.replaced {
            match self.step().and_then(|()| self.keep(replaced, of)) {
                Ok(()) => given.replaced = None,
                Err(e) => eprintln!(
                    "noido: the state {:?} cannot be kept under a name of its own: {e}",
                    of.id
                ),
            }
        }
        if let Some(leave) = &mut given.leave
            && let Some(by) = leave.followed_by.clone()
        {
            match self.step().and_then(|()| self.follow(leave, &by)) {
                Ok(()) if leave.goes => {}
                Ok(()) => given.leave = None,
                Err(e) => stays(leave, &e),
            }
        }
    }

    /// The rest of the document's [`Given`], once it was written.
    fn clear_up(&self, of: &ForDocument) {
        let mut given = lock_given(&of.given);
        // If it couldn't be put aside, the write has kept a copy.
        given.replaced = None;
        if let Some(leave) = given.leave.as_ref().filter(|leave| leave.goes) {
            match self.step().and_then(|()| self.remove(leave, &of.id)) {
                Ok(()) => given.leave = None,
                Err(e) => stays(leave, &e),
            }
        }
    }

    /// Keeps the entry that the document `of` takes the place of under a name
    /// of its own: from then on it may replace what was in the file.
    fn keep(&self, replaced: &Replaced, of: &ForDocument) -> io::Result<()> {
        let (file, contents) = match replaced {
            Replaced::Own => match names::find(&of.id)? {
                Some(found) => (found.file, None),
                // Never saved.
                None => return Ok(()),
            },
            Replaced::Old { file, contents } => (file.clone(), Some(contents.as_str())),
        };
        // Else another process has given it another name.
        let Some(bytes) = read_if_there(&file)? else {
            return Ok(());
        };
        let text = crate::replaced(&bytes, contents).ok_or(io::ErrorKind::InvalidData)?;
        let aside = names::aside(&file, &bytes);
        let temp = aside.with_extension(format!("tmp-{}", std::process::id()));
        write_atomically(&temp, &text, || Ok(aside))?;
        if contents.is_some() {
            return fs::remove_file(file);
        }
        let (document, content) = (of.document, blake3::hash(&bytes));
        self.lock().own(&of.id, Owner { document, content });
        Ok(())
    }

    /// Has the file of `leave` say that the document of `by` followed it,
    /// unless it was saved to since.
    fn follow(&self, leave: &mut Leave, by: &Follower) -> io::Result<()> {
        let Some(bytes) = read_if_there(&leave.file)? else {
            return Ok(());
        };
        if blake3::hash(&bytes) != leave.content {
            return Ok(());
        }
        // It may say so from a save that was cut short.
        if !crate::is_followed(&bytes, &by.path) {
            let Some(text) = crate::followed(&bytes, by) else {
                return Ok(());
            };
            self.replace(leave, &bytes, &text)?;
            leave.content = blake3::hash(text.as_bytes());
        }
        (self.lock().followed).insert(leave.id.clone(), by.clone());
        Ok(())
    }

    /// Removes the file of `leave` when all that is in it is in that of the id
    /// `to`, unless it was saved to since.
    fn remove(&self, leave: &Leave, to: &StateId) -> io::Result<()> {
        let Some(bytes) = read_if_there(&leave.file)? else {
            return Ok(());
        };
        if blake3::hash(&bytes) != leave.content {
            return Ok(());
        }
        let own = names::find(to)?
            .map(|found| fs::read(found.file))
            .transpose()?;
        // What couldn't be read of it is in no other file.
        if own.is_some_and(|own| crate::at_risk(&bytes, true, &own).is_none()) {
            fs::remove_file(&leave.file)?;
        }
        Ok(())
    }

    /// Removes all files with an entry for `path`, whose own has the `id`. That
    /// one goes last: until then the path is known.
    fn forget(&self, id: &StateId, path: &Path) -> io::Result<()> {
        let (own, others): (Vec<_>, Vec<_>) = (names::listed(id.docs())?.into_iter())
            .map(|found| (found.id == *id, found.file))
            .partition(|(is_own, _)| *is_own);
        let mut files = vec![];
        for (_, file) in others {
            let text = read_if_there(&file)?.and_then(|bytes| String::from_utf8(bytes).ok());
            let entry = text.and_then(|text| crate::read_text(&text));
            if entry.is_some_and(|entry| entry.is_of(path)) {
                files.push(file);
            }
        }
        match names::damaged(id) {
            // No document was ever saved.
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            copies => files.extend(copies?),
        }
        files.extend(own.into_iter().map(|(_, file)| file));
        for file in files {
            self.step()?;
            match fs::remove_file(file) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                removed => removed?,
            }
        }
        sync_folder(id.docs())
    }

    /// Comes before each change of a file: a test may have the disk fail, or
    /// noido crash, from there on.
    fn step(&self) -> io::Result<()> {
        #[cfg(any(test, feature = "test-util"))]
        if let Some(steps) = &mut self.lock().fails_after {
            *steps = (steps.checked_sub(1)).ok_or_else(|| io::Error::other("a full disk"))?;
        }
        Ok(())
    }

    /// Replaces `old` in the file of `leave` with `new`, which says the same
    /// of the reader's work; whoever knew all of the one knows all of the
    /// other. Not if it doesn't hold `old` any more: what another process has
    /// put there stays.
    fn replace(&self, leave: &Leave, old: &[u8], new: &str) -> io::Result<()> {
        let temp = (leave.file).with_extension(format!("tmp-{}", std::process::id()));
        write_atomically(&temp, new, || match fs::read(&leave.file)? == old {
            true => Ok(leave.file.clone()),
            false => Err(io::ErrorKind::AlreadyExists.into()),
        })?;
        let new = blake3::hash(new.as_bytes());
        if let Some(owners) = self.lock().owners.get_mut(&leave.id) {
            for owner in owners.iter_mut().filter(|o| o.content == leave.content) {
                owner.content = new;
            }
        }
        Ok(())
    }

    /// Records how `job` went, and wakes the document that is to hear of it:
    /// not under the lock, which it may want.
    fn finish(&self, job: &Job, result: io::Result<Option<blake3::Hash>>) {
        let wake = {
            let mut queue = self.lock();
            finish(&mut queue, job, result)
                .and_then(|document| queue.wakers.get(&document)?.upgrade())
        };
        if let Some(wake) = wake {
            wake();
        }
        // Last, so that whoever waited for the job finds all of it done.
        {
            let mut queue = self.lock();
            queue.current = None;
            queue.forget_closed();
        }
        self.changed.notify_all();
    }

    /// Waits until every job is done, but for no longer than `limit`;
    /// whether they are.
    fn flush_within(&self, limit: Duration) -> bool {
        let (_queue, waited) = self
            .changed
            .wait_timeout_while(self.lock(), limit, |queue| queue.busy())
            .unwrap_or_else(|e| e.into_inner());
        !waited.timed_out()
    }

    /// Waits until no job touches the file of `id`, but for no longer than
    /// `limit`; whether none does.
    fn wait_for(&self, id: &StateId, limit: Duration) -> bool {
        let (_queue, waited) = self
            .changed
            .wait_timeout_while(self.lock(), limit, |queue| queue.touches(id))
            .unwrap_or_else(|e| e.into_inner());
        !waited.timed_out()
    }

    fn wait<'a>(&self, queue: MutexGuard<'a, Queue>) -> MutexGuard<'a, Queue> {
        self.changed.wait(queue).unwrap_or_else(|e| e.into_inner())
    }
}

fn lock_given(given: &Mutex<Given>) -> MutexGuard<'_, Given> {
    given.lock().unwrap_or_else(|e| e.into_inner())
}

/// Waits until the names in `folder` are on disk: a file that was removed may
/// be back after a crash otherwise. Windows has no way to ask for that.
fn sync_folder(folder: &Path) -> io::Result<()> {
    if !cfg!(unix) {
        return Ok(());
    }
    match fs::File::open(folder)?.sync_all() {
        // A file system that can't do it for a folder.
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
            ) =>
        {
            Ok(())
        }
        synced => synced,
    }
}

/// What is in `file`; `None` if there is none.
fn read_if_there(file: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        bytes => bytes.map(Some),
    }
}

fn stays(leave: &Leave, e: &io::Error) {
    let file = leave.file.display();
    eprintln!("noido: the state file {file} stays as it was: {e}");
}

/// See [`Writer::waits`].
pub(crate) struct Waits(Arc<Shared>);

impl Waits {
    /// Whether a write that is still to be done may leave an entry for the
    /// contents `hex`: its own, or the one that it puts aside.
    pub(crate) fn may_leave_contents(&self, hex: &str) -> bool {
        let writes: Vec<_> = {
            let queue = self.0.lock();
            let jobs = queue.jobs.iter().chain(&queue.current);
            jobs.filter_map(|job| match job {
                Job::Write { text, document, .. } => {
                    Some((text.clone(), document.as_ref()?.given.clone()))
                }
                _ => None,
            })
            .collect()
        };
        writes.iter().any(|(text, given)| {
            // Held while it is seen to, which a disk may never end.
            let puts_aside = given
                .try_lock()
                .map_or(true, |given| given.replaced.is_some());
            let is_for = |entry: crate::Entry| entry.contents() == Some(hex);
            puts_aside || crate::read_text(text).is_some_and(is_for)
        })
    }

    pub(crate) fn flush_within(&self, limit: Duration) -> bool {
        #[cfg(test)]
        {
            self.0.lock().waits += 1;
        }
        self.0.flush_within(limit)
    }
}

/// A store's writer; its thread starts with the first job.
#[derive(Default)]
pub(crate) struct Writer {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Writer {
    /// Queues `job`. A write right behind another of the same file, by the
    /// same document, takes its place, text and work both.
    pub(crate) fn push(&self, job: Job) {
        if !self.start() {
            // Without a thread, the job is done here: nothing is lost.
            let result = job.run(&self.shared);
            self.shared.finish(&job, result);
            return;
        }
        let mut queue = self.shared.lock();
        match queue.jobs.back_mut() {
            Some(last) if job.replaces(last) => *last = job,
            _ => queue.jobs.push_back(job),
        }
        self.shared.changed.notify_all();
    }

    /// Waits until every job queued so far is done, or given up.
    pub(crate) fn flush(&self) {
        let mut queue = self.shared.lock();
        while queue.busy() && !queue.given_up {
            queue = self.shared.wait(queue);
        }
    }

    /// [`flush`](Self::flush) for no longer than `limit`; whether every job
    /// is done.
    pub(crate) fn flush_within(&self, limit: Duration) -> bool {
        self.shared.flush_within(limit)
    }

    /// Waits until no job touches the file of `id`, but for no longer than
    /// `limit`; whether none does.
    pub(crate) fn wait_for(&self, id: &StateId, limit: Duration) -> bool {
        self.shared.wait_for(id, limit)
    }

    /// To wait for the jobs by, on another thread: whoever has it doesn't
    /// keep the writer from being dropped, and its queue finished then.
    pub(crate) fn waits(&self) -> Waits {
        Waits(self.shared.clone())
    }

    /// Has nothing wait for the jobs that aren't done.
    pub(crate) fn give_up(&self) {
        self.shared.lock().given_up = true;
        self.shared.changed.notify_all();
    }

    /// Why the last write by `document` failed, until one lands.
    pub(crate) fn error(&self, document: DocId) -> Option<(String, io::ErrorKind)> {
        self.shared.lock().errors.get(&document).cloned()
    }

    /// A document is open for as long as its `id` is held.
    pub(crate) fn opened(&self, id: &Arc<DocId>) {
        let mut queue = self.shared.lock();
        queue.forget_closed();
        queue.open.insert(**id, Arc::downgrade(id));
    }

    /// `work` was read from disk for `document`.
    pub(crate) fn landed(&self, document: DocId, work: Work) {
        self.shared.lock().landed.insert(document, Arc::new(work));
    }

    /// Whether `work` is what is on disk for `document`.
    pub(crate) fn has_landed(&self, document: DocId, work: &Work) -> bool {
        let landed = self.shared.lock().landed.get(&document).cloned();
        landed.unwrap_or_default().is(work)
    }

    /// The content the newest queued or running write gives `file`, which is
    /// no document's.
    pub(crate) fn queued_text(&self, file: &Path) -> Option<String> {
        let queue = self.shared.lock();
        queue
            .jobs
            .iter()
            .rev()
            .chain(queue.current.iter())
            .find_map(|job| match job {
                Job::Write {
                    named,
                    text,
                    document: None,
                    ..
                } if named == file => Some(text.clone()),
                _ => None,
            })
    }

    /// The documents' files that are still to be written, each with the
    /// content its newest write gives it, the newest write first.
    pub(crate) fn queued_documents(&self) -> Vec<(StateId, String)> {
        let queue = self.shared.lock();
        let mut documents: Vec<(StateId, String)> = vec![];
        for job in queue.jobs.iter().rev().chain(queue.current.iter()) {
            if let Job::Write {
                text,
                document: Some(ForDocument { id, .. }),
                ..
            } = job
                && documents.iter().all(|(known, _)| known != id)
            {
                documents.push((id.clone(), text.clone()));
            }
        }
        documents
    }

    /// Whether a job that touches the file of `id` is queued or under way.
    pub(crate) fn pending(&self, id: &StateId) -> bool {
        self.shared.lock().touches(id)
    }

    /// Makes `document` an owner of the file of `id`, for as long as that
    /// holds what the document was given all of: bytes with the hash
    /// `content`.
    pub(crate) fn own(&self, id: &StateId, document: DocId, content: blake3::Hash) {
        let owner = Owner { document, content };
        self.shared.lock().own(id, owner);
    }

    /// Which document followed that of the file of `id`, if it is open still.
    pub(crate) fn followed(&self, id: &StateId) -> Option<Follower> {
        self.shared.lock().followed.get(id).cloned()
    }

    /// The document of the file of `id` is at its path.
    pub(crate) fn unfollow(&self, id: &StateId) {
        self.shared.lock().followed.remove(id);
    }

    /// Whether the last write by `document` failed; told once.
    pub(crate) fn take_failure(&self, document: DocId) -> bool {
        self.shared.lock().failed.remove(&document)
    }

    /// Calls `wake` when `document` gets something for
    /// [`take_failure`](Self::take_failure) to tell, as long as `wake` lives.
    pub(crate) fn wake_on_failure(&self, document: DocId, wake: &Arc<dyn Fn() + Send + Sync>) {
        let mut queue = self.shared.lock();
        queue.wakers.retain(|_, waker| waker.strong_count() > 0);
        queue.wakers.insert(document, Arc::downgrade(wake));
    }

    #[cfg(any(test, feature = "test-util"))]
    pub(crate) fn hold(&self, held: bool) {
        self.shared.lock().held = held;
        self.shared.changed.notify_all();
    }

    #[cfg(any(test, feature = "test-util"))]
    pub(crate) fn fail_after(&self, steps: Option<usize>) {
        self.shared.lock().fails_after = steps;
    }

    /// Whether a job was taken from the queue and isn't done.
    #[cfg(all(test, unix))]
    pub(crate) fn is_under_way(&self) -> bool {
        self.shared.lock().current.is_some()
    }

    #[cfg(test)]
    pub(crate) fn waits_made(&self) -> usize {
        self.shared.lock().waits
    }

    #[cfg(test)]
    pub(crate) fn finished(&self) -> usize {
        self.shared.lock().finished
    }

    /// How many documents something is known of.
    #[cfg(test)]
    pub(crate) fn remembered(&self) -> usize {
        let queue = self.shared.lock();
        let mut known: HashSet<&DocId> = queue.landed.keys().collect();
        known.extend(queue.errors.keys());
        known.extend(&queue.failed);
        known.len()
    }

    /// Starts the thread if it isn't running; says whether it is.
    fn start(&self) -> bool {
        let mut thread = self.thread.lock().unwrap_or_else(|e| e.into_inner());
        if thread.is_none() {
            let shared = self.shared.clone();
            *thread = std::thread::Builder::new()
                .name("noido-state".into())
                .spawn(move || work(&shared))
                .inspect_err(|e| eprintln!("noido: cannot start the state writer: {e}"))
                .ok();
        }
        thread.is_some()
    }
}

impl Drop for Writer {
    /// Finishes the queue: no save is lost when the last store goes, but
    /// for those given up.
    fn drop(&mut self) {
        let left = {
            let mut queue = self.shared.lock();
            queue.closing = true;
            #[cfg(any(test, feature = "test-util"))]
            {
                queue.held = false;
            }
            queue.given_up && queue.busy()
        };
        self.shared.changed.notify_all();
        let thread = self.thread.get_mut().unwrap_or_else(|e| e.into_inner());
        if let Some(thread) = thread.take()
            && !left
        {
            let _ = thread.join();
        }
    }
}

/// The writer thread: takes jobs until the writer closes with none left.
fn work(shared: &Shared) {
    loop {
        let job = {
            let mut queue = shared.lock();
            loop {
                #[cfg(any(test, feature = "test-util"))]
                if queue.held {
                    queue = shared.wait(queue);
                    continue;
                }
                if let Some(job) = queue.jobs.pop_front() {
                    queue.current = Some(job.clone());
                    break job;
                }
                if queue.closing {
                    return;
                }
                queue = shared.wait(queue);
            }
        };
        // A job that panics fails like one that errs: the thread carries
        // on, or every flush after it, the quit's too, would wait forever.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.run(shared)))
            .unwrap_or_else(|_| Err(io::Error::other("the write panicked")));
        shared.finish(&job, result);
    }
}

/// Records how `job` went: a failed write is printed once and kept for
/// [`Writer::take_failure`]; one that lands clears both. Returns the document
/// that is to hear of a failure.
fn finish(queue: &mut Queue, job: &Job, result: io::Result<Option<blake3::Hash>>) -> Option<DocId> {
    #[cfg(test)]
    {
        queue.finished += 1;
    }
    let (named, document) = match job {
        Job::Write {
            named, document, ..
        } => (named, document),
        Job::Forget { id, path, answer } => {
            let forgotten = result.map(|_| {
                queue.owners.remove(id);
                queue.followed.remove(id);
            });
            // Whoever asked may have stopped waiting.
            let _ = answer.send(forgotten.map_err(|e| Unwritten::Failed {
                why: reason(&e, &id.docs().join(names::file_name(path))),
                kind: e.kind(),
            }));
            return None;
        }
        #[cfg(test)]
        Job::Panic => return None,
    };
    let target = Target::of(named, document.as_ref());
    match result {
        Ok(content) => {
            queue.warned.remove(&target);
            if let Some((of, content)) = document.as_ref().zip(content) {
                let document = of.document;
                queue.failed.remove(&document);
                queue.errors.remove(&document);
                queue.landed.insert(document, of.work.clone());
                queue.own(&of.id, Owner { document, content });
            }
            None
        }
        Err(e) => {
            if queue.warned.insert(target) {
                eprintln!("noido: cannot save {}: {e}", named.display());
            }
            let document = document.as_ref()?.document;
            queue.failed.insert(document);
            queue.errors.insert(document, (reason(&e, named), e.kind()));
            Some(document)
        }
    }
}

/// Why `file` couldn't be written, for the reader: `e` in plain words where
/// they say what can be done about it.
fn reason(e: &io::Error, file: &Path) -> String {
    match e.kind() {
        io::ErrorKind::StorageFull => "the disk is full".to_owned(),
        io::ErrorKind::QuotaExceeded => "the disk space you may use is used up".to_owned(),
        io::ErrorKind::ReadOnlyFilesystem => "the disk is read-only".to_owned(),
        io::ErrorKind::PermissionDenied => {
            let folder = file.parent().unwrap_or(file);
            format!("noido may not write to {}", folder.display())
        }
        _ => e.to_string(),
    }
}

/// How many times one job keeps what is in the file that it replaces. Each
/// time past the first takes a save by another process within the few
/// milliseconds of the copy before it.
const KEEP_ROUNDS: usize = 4;

/// Gives the file to replace with `new`, which is by `document`: the one
/// that `id` stands for, or `named` when there is none. It is copied first
/// if annotations in it may be lost: see [`crate::at_risk`].
/// `owners` are those recorded for the id; each counts only while the file
/// holds the very bytes that owner read or wrote. The copy
/// is `<file>.damaged`, or `<file>.damaged.2` and on where other copies
/// have the names. An earlier copy with the same annotations will do; none
/// is ever replaced. A file that can't be read can't be judged or copied:
/// it is itself moved to such a name. An error means that neither could be
/// done, and the file must be left alone.
///
/// Writing a copy takes a while, and another process may save to the file
/// meanwhile, so it is looked up again after, until it holds what was just
/// kept. The last of [`KEEP_ROUNDS`] moves the file aside in place of a
/// copy: that takes along whatever is there by then, and the job goes ahead.
/// To go ahead after one more copy would lose what landed during it, and to
/// fail the job would leave this document's annotations unsaved for as long
/// as the other goes on. The first rounds copy all the same: from the move
/// until the job is done, a document that opens, or a crash, finds no file.
fn keep_at_risk(
    id: &StateId,
    named: &Path,
    owners: &[Owner],
    document: DocId,
    new: &[u8],
) -> io::Result<PathBuf> {
    let mut kept = None;
    for round in 1..=KEEP_ROUNDS {
        // Each time by the id: another process may have renamed it.
        let Some(found) = names::find(id)? else { break };
        let file = found.file.as_path();
        let bytes = match fs::read(file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                let aside = move_aside(file).map_err(|e| not_kept(&e))?;
                eprintln!(
                    "noido: {} could not be read ({e}); it is now {}",
                    file.display(),
                    aside.display()
                );
                #[cfg(test)]
                tests::after_keep();
                continue;
            }
        };
        if kept.as_ref() == Some(&bytes) {
            return Ok(file.to_path_buf());
        }
        let own = knows(owners, document, &bytes);
        let Some(why) = crate::at_risk(&bytes, own, new) else {
            return Ok(file.to_path_buf());
        };
        let copy = if round < KEEP_ROUNDS {
            copy_aside(&bytes, file)
        } else {
            move_aside(file).map(Some)
        };
        if let Some(copy) = copy.map_err(|e| not_kept(&e))? {
            eprintln!(
                "noido: {} {why}; it is kept as it was in {}",
                file.display(),
                copy.display()
            );
        }
        kept = Some(bytes);
        #[cfg(test)]
        tests::after_keep();
    }
    Ok(named.to_path_buf())
}

fn not_kept(e: &io::Error) -> io::Error {
    io::Error::new(
        e.kind(),
        format!("the file there may hold annotations of its own, and cannot be kept first: {e}"),
    )
}

/// The `number`th name for what is kept of `file`, from 1.
fn kept_name(file: &Path, number: u32) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(names::DAMAGED);
    if number > 1 {
        name.push(format!(".{number}"));
    }
    PathBuf::from(name)
}

/// Moves `file` to the first free name beside it, and gives that name. A
/// rename replaces what has the name, so the name is taken first, with an
/// empty file that is this call's own: no other file can get there between
/// a look and the rename.
fn move_aside(file: &Path) -> io::Result<PathBuf> {
    let mut number = 1;
    loop {
        let aside = kept_name(file, number);
        // Closed again before the rename.
        match fs::File::create_new(&aside).map(drop) {
            Ok(()) => {
                return fs::rename(file, &aside)
                    .inspect_err(|_| {
                        // Only the empty one: a rename over a network may
                        // be done and still err.
                        if fs::metadata(&aside).is_ok_and(|file| file.len() == 0) {
                            let _ = fs::remove_file(&aside);
                        }
                    })
                    .map(|()| aside);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Writes `bytes` to the first free name for a copy beside `file`, and
/// gives that name; `None` when a copy before it has all that is in them.
fn copy_aside(bytes: &[u8], file: &Path) -> io::Result<Option<PathBuf>> {
    let mut number = 1;
    loop {
        let copy = kept_name(file, number);
        match fs::File::create_new(&copy) {
            Ok(mut new) => {
                // On disk before the original goes. Half a copy is taken
                // away again: it is this call's own.
                return new
                    .write_all(bytes)
                    .and_then(|()| new.sync_data())
                    .inspect_err(|_| {
                        let _ = fs::remove_file(&copy);
                    })
                    .map(|()| Some(copy));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if fs::read(&copy)
                    .is_ok_and(|kept| kept == bytes || crate::has_all_of(&kept, bytes))
                {
                    return Ok(None);
                }
                number += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Writes `text` by way of `temp` to the file that `keep` gives, so a
/// reader sees the old file or the new one and never a half-written one.
/// The new copy is flushed before the rename: without that, a crash can
/// record the rename before the data, leaving an empty file where the entry
/// was. `keep` sees to the old file in between, when the new one is safe:
/// it may move it. A failure on any step takes the temp file with it.
fn write_atomically(
    temp: &Path,
    text: &str,
    keep: impl FnOnce() -> io::Result<PathBuf>,
) -> io::Result<()> {
    fs::File::create(temp)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_data()
        })
        .and_then(|()| keep())
        .and_then(|target| fs::rename(temp, target))
        .inspect_err(|_| {
            let _ = fs::remove_file(temp);
        })
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::fs;
    use std::io;
    use std::path::Path;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    use tempfile::TempDir;

    use crate::names::StateId;

    use super::{
        DocId, Follower, ForDocument, Given, Job, Leave, Replaced, Shared, Writer, reason,
    };

    thread_local! {
        /// What a job run on this thread is to do each time it has kept a
        /// file or marked one, before it goes on: what another process may
        /// do then.
        static AFTER_KEEP: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    }

    pub(super) fn after_keep() {
        AFTER_KEEP.with_borrow_mut(|run| {
            if let Some(run) = run {
                run();
            }
        });
    }

    #[test]
    fn a_reason_is_said_in_plain_words() {
        let file = Path::new("/state/docs/a.toml");
        for (kind, said) in [
            (io::ErrorKind::StorageFull, "the disk is full"),
            (
                io::ErrorKind::QuotaExceeded,
                "the disk space you may use is used up",
            ),
            (io::ErrorKind::ReadOnlyFilesystem, "the disk is read-only"),
            (
                io::ErrorKind::PermissionDenied,
                "noido may not write to /state/docs",
            ),
            (io::ErrorKind::Other, "the write went wrong"),
        ] {
            let error = io::Error::new(kind, "the write went wrong");
            assert_eq!(reason(&error, file), said);
        }
    }

    #[test]
    fn a_job_that_panics_leaves_the_writer_working() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("after.toml");
        let writer = Arc::new(Writer::default());
        writer.push(Job::Panic);
        writer.push(Job::Write {
            named: target.clone(),
            temp: dir.path().join("after.toml.tmp-1"),
            text: "written".into(),
            document: None,
        });
        // A flush that hung would hang the quit: the deadline only guards
        // against that, so it is generous.
        let (done, flushed) = mpsc::channel();
        let flushing = writer.clone();
        std::thread::spawn(move || {
            flushing.flush();
            let _ = done.send(());
        });
        assert!(
            flushed.recv_timeout(Duration::from_secs(30)).is_ok(),
            "the flush hung"
        );
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "written");
    }

    /// The document whose jobs the tests queue.
    const DOCUMENT: DocId = 1;

    /// Its file's name without the document's.
    const ID: &str = "0123456789abcdef.toml";

    /// What stands for the document's file `file`.
    fn id(file: &Path) -> StateId {
        StateId::at(file.with_file_name(ID))
    }

    /// A write by `document` of the file of `id`, with no work in it.
    fn by(document: DocId, id: StateId) -> Option<ForDocument> {
        Some(ForDocument {
            id,
            document,
            work: Arc::default(),
            given: Arc::default(),
        })
    }

    /// A name for the document's file, with no room for a copy's ending: 255
    /// bytes is the limit nearly everywhere.
    fn long_name() -> String {
        format!("{}-{ID}", "a".repeat(228))
    }

    /// Queues a write of `text` over `target`, a document's file, and says
    /// whether it failed.
    fn write_fails(writer: &Writer, target: &Path, text: &str) -> bool {
        writer.push(Job::Write {
            named: target.to_path_buf(),
            temp: target.with_file_name("temp"),
            text: text.into(),
            document: by(DOCUMENT, id(target)),
        });
        writer.flush();
        writer.take_failure(DOCUMENT)
    }

    #[test]
    fn a_save_is_held_while_the_copy_cannot_be_written() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join(long_name());
        // Damaged, and in good order but never read: also after a save that
        // fails, so the second is held too.
        for (text, own) in [("not toml {{", true), (HEALTHY, false)] {
            fs::write(&target, text).unwrap();
            let writer = Writer::default();
            if own {
                writer.own(&id(&target), DOCUMENT, blake3::hash(text.as_bytes()));
            }
            for _ in 0..2 {
                assert!(write_fails(&writer, &target, "new"), "{text}");
                assert_eq!(fs::read_to_string(&target).unwrap(), text);
            }
            let files = fs::read_dir(dir.path()).unwrap().count();
            assert_eq!(files, 1, "{text}: something was left behind");
        }
        // The healthy one is replaced by the document that read it.
        let writer = Writer::default();
        writer.own(&id(&target), DOCUMENT, blake3::hash(HEALTHY.as_bytes()));
        assert!(!write_fails(&writer, &target, "new"));
    }

    /// Makes `file` one that can't be read; `false` for root, who reads
    /// anything.
    #[cfg(unix)]
    fn lock(file: &Path) -> bool {
        use std::os::unix::fs::PermissionsExt;

        fs::set_permissions(file, fs::Permissions::from_mode(0o000)).unwrap();
        fs::read(file).is_err()
    }

    #[cfg(unix)]
    #[test]
    fn a_save_is_held_while_a_file_can_be_neither_read_nor_moved_aside() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join(long_name());
        fs::write(&target, "locked").unwrap();
        if !lock(&target) {
            return;
        }
        assert!(write_fails(&Writer::default(), &target, "new"));
        assert_eq!(fs::metadata(&target).unwrap().len(), 6, "replaced");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// The file is all there is of the entry until the new text is on disk.
    #[cfg(unix)]
    #[test]
    fn a_file_stays_when_what_would_replace_it_cannot_be_written() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join(format!("a-{ID}"));
        fs::write(&target, "locked").unwrap();
        if !lock(&target) {
            return;
        }
        let writer = Writer::default();
        writer.push(Job::Write {
            named: target.clone(),
            temp: dir.path().join("no such directory").join("temp"),
            text: "new".into(),
            document: by(DOCUMENT, id(&target)),
        });
        writer.flush();
        assert!(writer.take_failure(DOCUMENT));
        assert!(target.exists(), "moved aside for nothing");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// An entry in good order, with a pin to lose.
    const HEALTHY: &str = "version = 1\npath = \"/a.pdf\"\nsaved = 1\nzoom = \"custom\"\n\
         scale = 1.0\ncontinuous = false\ndual = false\nodd_left = false\n\
         page = 1\nx = 0.0\ny = 0.0\npins = [3]\n";

    fn pinned(pin: usize) -> String {
        HEALTHY.replace("[3]", &format!("[{pin}]"))
    }

    fn replacing(target: &Path) -> Job {
        Job::Write {
            named: target.to_path_buf(),
            temp: target.with_file_name("temp"),
            text: pinned(1),
            document: by(DOCUMENT, id(target)),
        }
    }

    /// Writing the copy takes long enough for a save by another process.
    /// The jobs run on the test's own thread, as the hook does.
    #[test]
    fn a_save_that_lands_while_a_file_is_kept_is_kept_too() {
        for unreadable in [false, true] {
            let case = format!("unreadable: {unreadable}");
            let dir = TempDir::new().unwrap();
            let target = dir.path().join(format!("a-{ID}"));
            fs::write(&target, pinned(4)).unwrap();
            #[cfg(unix)]
            if unreadable && !lock(&target) {
                continue;
            }
            if unreadable && cfg!(not(unix)) {
                continue;
            }
            let job = replacing(&target);
            let (file, mut landed) = (target.clone(), false);
            AFTER_KEEP.set(Some(Box::new(move || {
                if !std::mem::replace(&mut landed, true) {
                    // By way of a rename, as noido saves.
                    let temp = file.with_file_name("other");
                    fs::write(&temp, pinned(6)).unwrap();
                    fs::rename(&temp, &file).unwrap();
                }
            })));
            let done = job.run(&Shared::default());
            AFTER_KEEP.set(None);
            assert!(done.is_ok(), "{case}");
            assert_eq!(fs::read_to_string(&target).unwrap(), pinned(1), "{case}");
            let kept = fs::read_to_string(super::kept_name(&target, 2));
            assert_eq!(kept.ok(), Some(pinned(6)), "{case}: the save was lost");
            // The two that were kept, and what replaced them.
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3, "{case}");
        }
    }

    /// Another process that saves without pause doesn't hold a save up for
    /// ever, and loses nothing up to the moment its file is moved away.
    #[test]
    fn a_file_that_never_stops_changing_is_moved_aside_in_the_end() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join(format!("a-{ID}"));
        fs::write(&target, pinned(100)).unwrap();
        let job = replacing(&target);
        let (file, last) = (target.clone(), Rc::new(Cell::new(100)));
        let pin = last.clone();
        AFTER_KEEP.set(Some(Box::new(move || {
            // Once it is moved, only the job's own rename is left, and
            // what lands before that is the gap that stays.
            if file.exists() {
                pin.set(pin.get() + 1);
                assert!(pin.get() < 200, "the save is held for ever");
                fs::write(&file, pinned(pin.get())).unwrap();
            }
        })));
        let done = job.run(&Shared::default());
        AFTER_KEEP.set(None);
        assert!(done.is_ok());
        let there = fs::read_to_string(&target).unwrap();
        assert!(there.ends_with(&pinned(1)), "{there}");
        assert!(last.get() > 101, "looked again once at most");
        for (number, pin) in (1..).zip(100..=last.get()) {
            let kept = fs::read_to_string(super::kept_name(&target, number));
            assert_eq!(kept.ok(), Some(pinned(pin)), "lost");
        }
    }

    /// Another process renames the file while a save keeps what is in it:
    /// the save goes to where the file is, and there is still only one.
    #[test]
    fn a_file_renamed_while_it_is_kept_is_replaced_under_its_new_name() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join(format!("a-{ID}"));
        let renamed = dir.path().join(format!("b-{ID}"));
        fs::write(&target, pinned(4)).unwrap();
        let (from, to) = (target.clone(), renamed.clone());
        AFTER_KEEP.set(Some(Box::new(move || {
            let _ = fs::rename(&from, &to);
        })));
        let done = replacing(&target).run(&Shared::default());
        AFTER_KEEP.set(None);
        assert!(done.is_ok());
        assert!(!target.exists(), "a second file for the document");
        assert_eq!(fs::read_to_string(&renamed).unwrap(), pinned(1));
        let kept = fs::read_to_string(super::kept_name(&target, 1));
        assert_eq!(kept.ok(), Some(pinned(4)));
    }

    /// Renamed and saved to by another process at each look.
    #[test]
    fn a_file_that_never_keeps_its_name_loses_nothing() {
        let dir = TempDir::new().unwrap();
        let named = |n: usize| dir.path().join(format!("a{n}-{ID}"));
        fs::write(named(100), pinned(100)).unwrap();
        let (last, root) = (Rc::new(Cell::new(100)), dir.path().to_path_buf());
        let pin = last.clone();
        AFTER_KEEP.set(Some(Box::new(move || {
            let file = |n: usize| root.join(format!("a{n}-{ID}"));
            let n = pin.get();
            assert!(n < 200, "the save is held for ever");
            if fs::rename(file(n), file(n + 1)).is_ok() {
                fs::write(file(n + 1), pinned(n + 1)).unwrap();
                pin.set(n + 1);
            }
        })));
        let done = replacing(&named(100)).run(&Shared::default());
        AFTER_KEEP.set(None);
        assert!(done.is_ok());
        let files = fs::read_dir(dir.path()).unwrap();
        let texts: Vec<_> = files
            .map(|file| fs::read_to_string(file.unwrap().path()).unwrap())
            .collect();
        for pin in 100..=last.get() {
            assert!(texts.contains(&pinned(pin)), "{pin} was lost");
        }
        assert!(texts.contains(&pinned(1)));
    }

    /// What is to become of `source`, with `text` in it, that a document
    /// started from: one for the same path if `old`, or for one that is gone.
    fn left(source: &Path, text: &str, old: bool) -> Leave {
        Leave {
            file: source.to_path_buf(),
            id: id(source),
            content: blake3::hash(text.as_bytes()),
            followed_by: (!old).then(|| Follower {
                path: "/new \"one\".pdf".into(),
                nth: 2,
            }),
            goes: old,
        }
    }

    /// The write of a document that has `given` to see to.
    fn given(target: &Path, given: Given) -> Job {
        let mut job = replacing(target);
        if let Job::Write { text, document, .. } = &mut job {
            *text = HEALTHY.into();
            let document = document.as_mut().unwrap();
            document.given = Arc::new(Mutex::new(given));
            if target.ends_with(OWN) {
                document.id = StateId::at(target.to_path_buf());
            }
        }
        job
    }

    /// Whether nothing is left to do of what a document was given.
    fn is_done(job: &Job) -> bool {
        let Job::Write { document, .. } = job else {
            unreachable!()
        };
        let given = document.as_ref().unwrap().given.lock().unwrap();
        given.replaced.is_none() && given.leave.is_none()
    }

    /// The file of the document that started from another.
    const OWN: &str = "00000000000000ff.toml";

    #[test]
    fn a_file_that_a_document_started_from_says_so_or_goes() {
        for old in [true, false] {
            let dir = TempDir::new().unwrap();
            let source = dir.path().join(ID);
            fs::write(&source, HEALTHY).unwrap();
            let leave = Some(left(&source, HEALTHY, old));
            let job = given(
                &dir.path().join(OWN),
                Given {
                    leave,
                    replaced: None,
                },
            );
            assert!(job.run(&Shared::default()).is_ok());
            assert!(is_done(&job));
            assert_eq!(source.exists(), !old);
            if !old {
                let text = fs::read_to_string(&source).unwrap();
                let entry = crate::read_text(&text).unwrap();
                assert_eq!(entry.followed(), Some("/new \"one\".pdf"));
                assert_eq!(entry.followed_move(), Some(2));
                assert!(text.ends_with(HEALTHY));
            }
        }
    }

    /// It was saved to since, or the document's own file isn't there, or
    /// lacks what is in this one.
    #[test]
    fn a_file_that_a_document_started_from_stays_if_anything_is_amiss() {
        for amiss in ["saved to", "missing", "damaged"] {
            let dir = TempDir::new().unwrap();
            let source = dir.path().join(ID);
            let text = match amiss {
                "damaged" => HEALTHY.replace("[3]", "[3, \"x\"]"),
                _ => HEALTHY.to_owned(),
            };
            let there = match amiss {
                "saved to" => pinned(4),
                _ => text.clone(),
            };
            fs::write(&source, &there).unwrap();
            let own = dir.path().join(OWN);
            if amiss != "missing" {
                fs::write(&own, HEALTHY).unwrap();
            }
            let shared = Shared::default();
            assert!(
                shared
                    .remove(&left(&source, &text, true), &StateId::at(own))
                    .is_ok()
            );
            assert_eq!(fs::read_to_string(&source).unwrap(), there, "{amiss}");
            let mut leave = left(&source, &text, false);
            let by = leave.followed_by.clone().unwrap();
            assert!(shared.follow(&mut leave, &by).is_ok());
            let marked = fs::read_to_string(&source).unwrap();
            assert!(marked.ends_with(&there), "{amiss}");
            assert_eq!(marked == there, amiss == "saved to", "{amiss}");
        }
    }

    /// The entry that a document takes the place of is kept, whether or not
    /// it can be under a name of its own.
    #[test]
    fn an_entry_that_is_replaced_is_kept_one_way_or_the_other() {
        for (contents, blocked) in [(None, false), (Some("ff"), false), (None, true)] {
            let dir = TempDir::new().unwrap();
            let target = dir.path().join(format!("a-{ID}"));
            let text = match contents {
                None => format!("contents = \"ff\"\n{}", pinned(4)),
                Some(_) => pinned(4),
            };
            fs::write(&target, &text).unwrap();
            let aside = crate::names::aside(&target, text.as_bytes());
            if blocked {
                fs::create_dir(&aside).unwrap();
            }
            let replaced = Some(match contents {
                None => Replaced::Own,
                Some(contents) => Replaced::Old {
                    file: target.clone(),
                    contents: contents.into(),
                },
            });
            let job = given(
                &target,
                Given {
                    replaced,
                    leave: None,
                },
            );
            assert!(job.run(&Shared::default()).is_ok());
            assert!(is_done(&job), "what is there now would be put aside");
            assert_eq!(fs::read_to_string(&target).unwrap(), HEALTHY);
            let copy = super::kept_name(&target, 1);
            if blocked {
                assert_eq!(fs::read_to_string(copy).unwrap(), text);
                continue;
            }
            assert!(!copy.exists(), "kept twice");
            let kept = fs::read_to_string(aside).unwrap();
            assert!(kept.ends_with(&text), "{kept}");
            let entry = crate::read_text(&kept).unwrap();
            assert!(entry.is_replaced());
            assert_eq!(entry.contents(), Some("ff"));
        }
    }

    /// Those who knew all that was in it still do.
    #[test]
    fn a_file_that_says_it_was_followed_stays_its_owners() {
        let dir = TempDir::new().unwrap();
        let source = dir.path().join(ID);
        fs::write(&source, HEALTHY).unwrap();
        const OTHER: DocId = DOCUMENT + 1;
        let writer = Writer::default();
        let open = Arc::new(OTHER);
        writer.opened(&open);
        writer.own(&id(&source), OTHER, blake3::hash(HEALTHY.as_bytes()));
        let leave = Some(left(&source, HEALTHY, false));
        writer.push(given(
            &dir.path().join(OWN),
            Given {
                leave,
                replaced: None,
            },
        ));
        writer.push(Job::Write {
            named: source.clone(),
            temp: dir.path().join("temp"),
            text: HEALTHY.replace("[3]", "[]"),
            document: by(OTHER, id(&source)),
        });
        writer.flush();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2, "copied");
        assert!(writer.followed(&id(&source)).is_some());
    }
}
