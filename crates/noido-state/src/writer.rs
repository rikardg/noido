//! The thread that writes a store's files, so the caller never waits for
//! the disk: its writes and renames are taken one at a time, in the order
//! they were made.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::Work;
use crate::names::{self, StateId};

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

/// A file's owners, as they are for one document's job.
#[derive(Default)]
struct Owners {
    /// Each document that read the file or wrote it, with what it held then:
    /// one that opens the file later takes nothing from the others.
    all: Vec<Owner>,
    /// The last of them that is open still, or that the job is for; the last
    /// of all where there is none. The file is where that one finds it.
    last: Option<Owner>,
}

impl Owners {
    /// Whether `document` was given all that is in the file, `bytes`, or
    /// wrote it.
    fn know(&self, document: DocId, bytes: &[u8]) -> bool {
        self.all.iter().any(|owner| owner.is(document, bytes))
    }
}

/// What a job that didn't fail has done.
enum Done {
    /// The file written holds bytes with this hash; `None` for a file that
    /// is no document's.
    Written(Option<blake3::Hash>),
    Moved,
    /// There was no file of the document's own to move.
    NotMoved,
}

/// What a write of a document's file is for.
#[derive(Clone)]
pub(crate) struct ForDocument {
    pub(crate) id: StateId,
    pub(crate) document: DocId,
    /// What the text has of the reader's.
    pub(crate) work: Arc<Work>,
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
    /// is the one that has its id, or else `named`, and `named` after if it
    /// had an old name; what is there is kept first if need be, see
    /// [`keep_at_risk`].
    Write {
        named: PathBuf,
        temp: PathBuf,
        text: String,
        document: Option<ForDocument>,
    },
    /// Moves the file of `document` from one id to another; best effort. A
    /// missing one is not moved, nor one that another document, or another
    /// process, put there since: that stays for the other to find. A file
    /// at `to` is kept first if need be; the one moved loses nothing, and
    /// needs no copy until it is replaced in its turn, under the name it
    /// has; without one, or if that is an old name, the file is called
    /// `named`. An entry that doesn't
    /// say which contents its places are for is made to, or it stays where
    /// it is: see [`crate::marked_to_move`].
    Rename {
        from: StateId,
        /// The file that the document was given, if it was looked for by its
        /// path. Another with the id of `from` may go before it, which is
        /// not to be moved in its place: it can be another document's.
        file: Option<PathBuf>,
        to: StateId,
        named: PathBuf,
        document: DocId,
    },
    /// Has the file of `id` called `named`; best effort. An entry with an
    /// old name that doesn't say which contents its places are for is made
    /// to first, as by a [`Job::Rename`]; one that can't be read keeps its
    /// name, and so does one that [goes by it](crate::goes_by_name). Nothing
    /// of the document's work hangs on it, so none is told.
    Name { id: StateId, named: PathBuf },
    /// Panics: for the tests of a job that goes wrong.
    #[cfg(test)]
    Panic,
}

impl Job {
    fn touches(&self, touched: &StateId) -> bool {
        match self {
            Job::Write { document, .. } => (document.as_ref()).is_some_and(|d| d.id == *touched),
            Job::Rename { from, to, .. } => from == touched || to == touched,
            Job::Name { id, .. } => id == touched,
            #[cfg(test)]
            Job::Panic => false,
        }
    }

    /// The document it is for.
    fn document(&self) -> Option<DocId> {
        match self {
            Job::Write { document, .. } => document.as_ref().map(|d| d.document),
            Job::Rename { document, .. } => Some(*document),
            Job::Name { .. } => None,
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

    /// Does the job, with what `shared` knows of the owners of its files.
    fn run(&self, shared: &Shared) -> io::Result<Done> {
        let owners = |id: &StateId| shared.owners(id, self.document());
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
                let file = write_atomically(temp, text, || match document {
                    Some(ForDocument { id, document, .. }) => {
                        keep_at_risk(id, named, &owners(id), *document, text.as_bytes())
                    }
                    None => Ok(named.clone()),
                })?;
                let Some(document) = document else {
                    return Ok(Done::Written(None));
                };
                give_up_old_name(&document.id, &file, named);
                Ok(Done::Written(Some(blake3::hash(text.as_bytes()))))
            }
            Job::Rename {
                from,
                file: given,
                to,
                named,
                document,
            } => {
                // An entry behind a damaged one of the same id is found by its
                // path: the damaged one is what the next save replaces.
                let found = if from == to { None } else { names::find(from)? };
                let given = |file: &PathBuf| given.as_ref().is_none_or(|given| given == file);
                let Some(file) = found.map(|found| found.file).filter(given) else {
                    return Ok(Done::NotMoved);
                };
                // One that can't be read now isn't known to be the owner's.
                let moving_in = fs::read(&file).unwrap_or_default();
                let last = owners(from).last;
                if last.is_some_and(|owner| !owner.is(*document, &moving_in)) {
                    return Ok(Done::NotMoved);
                }
                // Without its copy a file stays where it is: the next save
                // under the new name goes by the same rule.
                let to_file = keep_at_risk(to, named, &owners(to), *document, &moving_in)?;
                if let Some(marked) = crate::marked_to_move(&file, Some(to), &moving_in)
                    && !shared.mark(from, &file, &moving_in, &marked)?
                {
                    return Ok(Done::NotMoved);
                }
                go_first(&file, to, &to_file);
                fs::rename(file, &to_file)?;
                give_up_old_name(to, &to_file, named);
                Ok(Done::Moved)
            }
            Job::Name { id, named } => {
                // With more than one, another may have the name.
                let only = || names::only(id);
                let Some(file) = only()?.filter(|file| file != named) else {
                    return Ok(Done::Moved);
                };
                // Only an old name says more than the new one will. Any
                // other file is renamed without a read.
                if crate::hash_of_name(&file).is_some() {
                    let bytes = fs::read(&file)?;
                    // Its first save names it.
                    if crate::goes_by_name(&bytes) {
                        return Ok(Done::Moved);
                    }
                    if let Some(marked) = crate::marked_to_move(&file, None, &bytes) {
                        // Looked for again: writing it takes a while.
                        if !shared.mark(id, &file, &bytes, &marked)?
                            || only()? != Some(file.clone())
                        {
                            return Ok(Done::Moved);
                        }
                    } else if !crate::is_marked(&bytes) {
                        return Ok(Done::Moved);
                    }
                }
                fs::rename(&file, named)?;
                Ok(Done::Moved)
            }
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
    /// Documents whose last write failed, or whose file was not moved,
    /// until that is taken. Not by file: another document's may be the same.
    failed: HashSet<DocId>,
    /// Why the last write of each of these documents failed.
    errors: HashMap<DocId, String>,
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
    /// annotations in it, and only in the bytes they read or wrote. Of a
    /// file that is moved, only the one that moves it goes along; one that
    /// can't move it is no owner of it any more.
    owners: HashMap<StateId, Vec<Owner>>,
    /// The writer is being dropped: finish the queue, then stop.
    closing: bool,
    /// Nobody waits any more for the jobs that aren't done.
    given_up: bool,
    #[cfg(test)]
    held: bool,
    #[cfg(test)]
    finished: usize,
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

    /// Makes `owner` the last one of the file of `id`, in place of what it
    /// was to it before and of the owners that are gone.
    fn own(&mut self, id: &StateId, owner: Owner) {
        let owners = self.owners.entry(id.clone()).or_default();
        owners
            .retain(|old| old.document != owner.document && self.open.contains_key(&old.document));
        owners.push(owner);
    }

    fn is_open(&self, document: DocId) -> bool {
        self.open
            .get(&document)
            .is_some_and(|slot| slot.strong_count() > 0)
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

    /// The owners of the file of `id` for a job by `document`.
    fn owners(&self, id: &StateId, document: Option<DocId>) -> Owners {
        let queue = self.lock();
        let all = queue.owners.get(id).cloned().unwrap_or_default();
        let here =
            |owner: &&Owner| Some(owner.document) == document || queue.is_open(owner.document);
        let last = all.iter().rfind(here).or(all.last()).copied();
        Owners { all, last }
    }

    /// Replaces `old` in `file`, the one that `id` stands for, with `marked`:
    /// the same entry, made to say which contents its places are for. This
    /// goes before a rename, as under its old name the mark is right too:
    /// neither a crash after any step nor a full disk leaves the file under
    /// the new name without it. `false` when it doesn't hold `old` any more:
    /// what another process has put there is not to be moved or replaced.
    fn mark(&self, id: &StateId, file: &Path, old: &[u8], marked: &str) -> io::Result<bool> {
        let temp = file.with_extension(format!("tmp-{}", std::process::id()));
        let mut replaced = false;
        let written = write_atomically(&temp, marked, || {
            replaced = !fs::read(file).is_ok_and(|now| now == old);
            if replaced {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            Ok(file.to_path_buf())
        });
        if replaced {
            return Ok(false);
        }
        written?;
        #[cfg(test)]
        tests::after_keep();
        self.remarked(id, old, marked.as_bytes());
        Ok(true)
    }

    /// The file of `id` holds `new` in place of `old`, which says the same:
    /// whoever knew all of the one knows all of the other.
    fn remarked(&self, id: &StateId, old: &[u8], new: &[u8]) {
        let (old, new) = (blake3::hash(old), blake3::hash(new));
        if let Some(owners) = self.lock().owners.get_mut(id) {
            for owner in owners.iter_mut().filter(|owner| owner.content == old) {
                owner.content = new;
            }
        }
    }

    /// Records how `job` went, and wakes the document that is to hear of it:
    /// not under the lock, which it may want.
    fn finish(&self, job: &Job, result: io::Result<Done>) {
        // Looked at before the lock, which the window may be waiting for.
        let hidden = result.is_err()
            && match job {
                // Also when it can't be told.
                Job::Rename { to, .. } => !matches!(names::find(to), Ok(None)),
                _ => false,
            };
        let wake = {
            let mut queue = self.lock();
            finish(&mut queue, job, result, hidden)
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

    fn wait<'a>(&self, queue: MutexGuard<'a, Queue>) -> MutexGuard<'a, Queue> {
        self.changed.wait(queue).unwrap_or_else(|e| e.into_inner())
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
        #[cfg(test)]
        {
            drop(queue);
            tests::after_push(self);
        }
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
        let (_queue, waited) = self
            .shared
            .changed
            .wait_timeout_while(self.shared.lock(), limit, |queue| queue.busy())
            .unwrap_or_else(|e| e.into_inner());
        !waited.timed_out()
    }

    /// Has nothing wait for the jobs that aren't done.
    pub(crate) fn give_up(&self) {
        self.shared.lock().given_up = true;
        self.shared.changed.notify_all();
    }

    /// Why the last write by `document` failed, until one lands.
    pub(crate) fn error(&self, document: DocId) -> Option<String> {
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
        let queue = self.shared.lock();
        queue
            .jobs
            .iter()
            .chain(queue.current.iter())
            .any(|job| job.touches(id))
    }

    /// Makes `document` an owner of the file of `id`, for as long as that
    /// holds what the document was given all of: bytes with the hash
    /// `content`.
    pub(crate) fn own(&self, id: &StateId, document: DocId, content: blake3::Hash) {
        let owner = Owner { document, content };
        self.shared.lock().own(id, owner);
    }

    /// Leaves the file of `id` without the owners that are closed: it wasn't
    /// given in full to the document it was read for, which may move it all
    /// the same. Those that are open know what they were given.
    pub(crate) fn disown(&self, id: &StateId) {
        let mut queue = self.shared.lock();
        let Some(mut owners) = queue.owners.remove(id) else {
            return;
        };
        owners.retain(|owner| queue.is_open(owner.document));
        if !owners.is_empty() {
            queue.owners.insert(id.clone(), owners);
        }
    }

    /// Whether the last write by `document` failed, or a move left it
    /// without a file; told once.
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

    #[cfg(test)]
    pub(crate) fn hold(&self, held: bool) {
        self.shared.lock().held = held;
        self.shared.changed.notify_all();
    }

    /// Whether a job was taken from the queue and isn't done.
    #[cfg(all(test, unix))]
    pub(crate) fn is_under_way(&self) -> bool {
        self.shared.lock().current.is_some()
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
            #[cfg(test)]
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
                #[cfg(test)]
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
/// [`Writer::take_failure`]; one that lands clears both. That it was
/// printed goes along with a move. A move that doesn't happen is told too:
/// the document may have nothing new to save, and no file there. `hidden`
/// says that a file not moved has another under its new name, which is what
/// would be found. Returns the document that is to hear of a failure.
fn finish(queue: &mut Queue, job: &Job, result: io::Result<Done>, hidden: bool) -> Option<DocId> {
    #[cfg(test)]
    {
        queue.finished += 1;
    }
    let (named, document) = match job {
        Job::Write {
            named, document, ..
        } => (named, document),
        Job::Rename {
            from,
            to,
            named,
            document,
            ..
        } => {
            if queue.warned.remove(&Target::Document(from.clone())) {
                queue.warned.insert(Target::Document(to.clone()));
            }
            if let Err(e) = &result {
                eprintln!("noido: cannot move the state to {}: {e}", named.display());
            }
            if matches!(result, Ok(Done::Moved)) {
                // Without the claims of others: they go on under the old
                // name, and know nothing of what comes to be in this one.
                let mut owners = queue.owners.remove(from).unwrap_or_default();
                owners.retain(|owner| owner.document == *document);
                queue.owners.insert(to.clone(), owners);
                return None;
            }
            // It goes on under the new name, and what it drops there, it
            // drops for itself: the old file may be another's too. Back on
            // it, the document is as good as one that never read it.
            if let Some(owners) = queue.owners.get_mut(from) {
                owners.retain(|owner| owner.document != *document);
            }
            // One that failed is still where it was, and the next start
            // finds it by its path, unless a file has the new name already:
            // that is looked for first, and the work isn't in it.
            if hidden || matches!(result, Ok(Done::NotMoved)) {
                queue.landed.remove(document);
            }
            queue.failed.insert(*document);
            return Some(*document);
        }
        Job::Name { named, .. } => {
            if let Err(e) = result {
                not_named(named, &e);
            }
            return None;
        }
        #[cfg(test)]
        Job::Panic => return None,
    };
    let target = Target::of(named, document.as_ref());
    match result {
        Ok(done) => {
            queue.warned.remove(&target);
            if let (Some(of), Done::Written(Some(content))) = (document, done) {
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
            queue.errors.insert(document, reason(&e, named));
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
    owners: &Owners,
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
        let own = owners.know(document, &bytes);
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

/// Has `file`, which was just written or moved to as the one of `id`, called
/// `named` if it has an old name. With that it would go behind the file of an
/// earlier version that has a new name, when the document has changed and is
/// looked for by its path: see `Store::find_by_path`. What is in it says by
/// now which contents its places are for. Best effort, as by a
/// [`Job::Name`], and done once: two open copies of a document don't rename
/// their file in turns.
fn give_up_old_name(id: &StateId, file: &Path, named: &Path) {
    if crate::hash_of_name(file).is_none()
        || !names::only(id).is_ok_and(|only| only.as_deref() == Some(file))
    {
        return;
    }
    if let Err(e) = fs::rename(file, named) {
        not_named(named, &e);
    }
}

/// Sees to it that `file`, which is to replace `to_file`, is the one that is
/// used of the files of the id `to`, as `to_file` is now. Of several the
/// newest is, and a move leaves a file's time as it was. Best effort, as for
/// a file that is read-only: the time only tells several apart, and is no
/// reason not to move it.
fn go_first(file: &Path, to: &StateId, to_file: &Path) {
    let set_time = || {
        let files = names::of(to)?;
        let [.., _, first] = &files[..] else {
            return Ok(());
        };
        if first.file == to_file && fs::metadata(file)?.modified()? < first.modified {
            let file = fs::File::options().write(true).open(file)?;
            file.set_modified(first.modified)?;
        }
        io::Result::Ok(())
    };
    let _ = set_time();
}

fn not_named(named: &Path, e: &io::Error) {
    eprintln!(
        "noido: a state file can't be called {}: {e}",
        named.display()
    );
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
    name.push(".damaged");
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
/// it may move it. Gives the file written. A failure on any step takes the temp file with it.
fn write_atomically(
    temp: &Path,
    text: &str,
    keep: impl FnOnce() -> io::Result<PathBuf>,
) -> io::Result<PathBuf> {
    fs::File::create(temp)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_data()
        })
        .and_then(|()| keep())
        .and_then(|target| fs::rename(temp, &target).map(|()| target))
        .inspect_err(|_| {
            let _ = fs::remove_file(temp);
        })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::{Cell, RefCell};
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, UNIX_EPOCH};

    use tempfile::TempDir;

    use crate::names::{self, StateId};

    use super::{DocId, Done, ForDocument, Job, Shared, Work, Writer, reason};

    thread_local! {
        /// What a job run on this thread is to do each time it has kept a
        /// file or marked one, before it goes on: what another process may
        /// do then.
        static AFTER_KEEP: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    }

    thread_local! {
        /// Whether a job pushed on this thread is done before the push
        /// returns, as it may be when the disk is fast.
        pub(crate) static AT_ONCE: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn after_push(writer: &Writer) {
        if AT_ONCE.get() {
            writer.flush();
        }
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

    #[test]
    fn a_move_is_held_while_the_copy_cannot_be_written_and_so_is_the_save_after_it() {
        // Damaged, and in good order but never read.
        for text in ["not toml {{", HEALTHY] {
            let dir = TempDir::new().unwrap();
            let (from, to) = (dir.path().join(FROM), dir.path().join(long_name()));
            fs::write(&from, "moved").unwrap();
            fs::write(&to, text).unwrap();
            let writer = Writer::default();
            writer.push(Job::Rename {
                from: StateId::at(from.clone()),
                file: None,
                to: id(&to),
                named: to.clone(),
                document: DOCUMENT,
            });
            for _ in 0..2 {
                assert!(write_fails(&writer, &to, "new"), "{text}");
                assert_eq!(fs::read_to_string(&from).unwrap(), "moved");
                assert_eq!(fs::read_to_string(&to).unwrap(), text);
            }
        }
    }

    /// Held back by a file that has the new name already, the document's own
    /// is not what the next start finds: it looks under that name first.
    #[test]
    fn work_is_not_on_disk_once_its_file_cannot_move_over_another() {
        for taken in [true, false] {
            let dir = TempDir::new().unwrap();
            let from = dir.path().join(FROM);
            fs::write(&from, "moved").unwrap();
            let to = if taken {
                let to = dir.path().join(long_name());
                fs::write(&to, HEALTHY).unwrap();
                to
            } else {
                dir.path().join("no such directory").join(ID)
            };
            let writer = Writer::default();
            let work = Work {
                pins: noido_core::Pins::from_sorted([4]),
                ..Work::default()
            };
            writer.landed(DOCUMENT, work.clone());
            writer.push(Job::Rename {
                from: StateId::at(from.clone()),
                file: None,
                to: id(&to),
                named: to,
                document: DOCUMENT,
            });
            writer.flush();
            assert!(from.exists(), "moved, taken: {taken}");
            assert_eq!(writer.has_landed(DOCUMENT, &work), !taken, "{taken}");
        }
    }

    /// What stands for the file `old`, which has an old name.
    fn id_of_old(old: &Path) -> StateId {
        let name = old.file_name().unwrap().to_str().unwrap();
        StateId::at(old.with_file_name(format!("{}.toml", &name[..16])))
    }

    /// A file for an unmarked entry, and one to move it to, in `dir`: both
    /// with old names.
    fn hashed(dir: &Path) -> (PathBuf, PathBuf) {
        let name = |c: &str| dir.join(format!("{}.toml", c.repeat(64)));
        fs::write(name("a"), HEALTHY).unwrap();
        (name("a"), name("b"))
    }

    /// As on a full disk: under its old name it still says what it is for.
    #[test]
    fn an_entry_that_cannot_be_marked_stays_where_it_is() {
        let dir = TempDir::new().unwrap();
        let (from, to) = hashed(dir.path());
        let temp = from.with_extension(format!("tmp-{}", std::process::id()));
        fs::create_dir(&temp).unwrap();
        let writer = Writer::default();
        let rename = Job::Rename {
            from: id_of_old(&from),
            file: None,
            to: id_of_old(&to),
            named: to.clone(),
            document: DOCUMENT,
        };
        writer.push(rename.clone());
        writer.flush();
        assert!(writer.take_failure(DOCUMENT));
        assert_eq!(fs::read_to_string(&from).unwrap(), HEALTHY);
        assert!(!to.exists(), "moved without a mark");
        fs::remove_dir(&temp).unwrap();
        writer.push(rename);
        writer.flush();
        assert!(!from.exists());
        assert!(fs::read_to_string(&to).unwrap().ends_with(HEALTHY));
    }

    /// Marked under its old name, it is as it was to those who know it.
    #[test]
    fn an_entry_that_was_marked_and_not_moved_stays_its_owners() {
        const OTHER: DocId = DOCUMENT + 1;
        let dir = TempDir::new().unwrap();
        let (from, to) = hashed(dir.path());
        let writer = Writer::default();
        let open = [Arc::new(OTHER), Arc::new(DOCUMENT)];
        for id in &open {
            writer.opened(id);
            writer.own(&id_of_old(&from), **id, blake3::hash(HEALTHY.as_bytes()));
        }
        writer.push(Job::Rename {
            from: id_of_old(&from),
            file: None,
            to: StateId::at(dir.path().join("none").join(ID)),
            named: dir.path().join("none").join(to.file_name().unwrap()),
            document: DOCUMENT,
        });
        writer.flush();
        assert!(writer.take_failure(DOCUMENT));
        let marked = fs::read_to_string(&from).unwrap();
        assert!(marked.contains(&"a".repeat(64)), "{marked}");
        // The other drops the pin.
        writer.push(Job::Write {
            named: from.clone(),
            temp: dir.path().join("temp"),
            text: HEALTHY.replace("[3]", "[]"),
            document: by(OTHER, id_of_old(&from)),
        });
        writer.flush();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "copied");
    }

    /// Only its name was to change: it is as much its owners' as before, and
    /// none of them has anything to save again.
    #[test]
    fn an_entry_that_was_marked_and_not_renamed_stays_its_owners() {
        const OTHER: DocId = DOCUMENT + 1;
        let dir = TempDir::new().unwrap();
        let (file, _) = hashed(dir.path());
        let id = id_of_old(&file);
        let writer = Writer::default();
        let open = [Arc::new(OTHER), Arc::new(DOCUMENT)];
        let work = Work {
            pins: noido_core::Pins::from_sorted([3]),
            ..Work::default()
        };
        for document in &open {
            writer.opened(document);
            writer.own(&id, **document, blake3::hash(HEALTHY.as_bytes()));
            writer.landed(**document, work.clone());
        }
        writer.push(Job::Name {
            id: id.clone(),
            named: dir.path().join("none").join(ID),
        });
        writer.flush();
        let marked = fs::read_to_string(&file).unwrap();
        assert!(marked.contains(&"a".repeat(64)), "{marked}");
        for document in [OTHER, DOCUMENT] {
            assert!(!writer.take_failure(document));
            assert!(writer.has_landed(document, &work));
            // Each drops the pin, and the first has it back before the next.
            writer.push(Job::Write {
                named: file.clone(),
                temp: dir.path().join("temp"),
                text: HEALTHY.replace("[3]", "[]"),
                document: by(document, id.clone()),
            });
            writer.flush();
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "copied");
            fs::write(&file, &marked).unwrap();
        }
    }

    /// All of the hash is in its old name, and nowhere else.
    #[test]
    fn an_old_entry_that_cannot_be_read_keeps_its_name() {
        for text in [
            "not toml {{",
            &HEALTHY.replace("version = 1", "version = 2"),
        ] {
            let dir = TempDir::new().unwrap();
            let (file, _) = hashed(dir.path());
            fs::write(&file, text).unwrap();
            let id = id_of_old(&file);
            let named = file.with_file_name(format!("{}.toml", "a".repeat(16)));
            let done = Job::Name { id, named }.run(&Shared::default());
            assert!(done.is_ok());
            assert_eq!(fs::read_to_string(&file).unwrap(), text);
        }
    }

    /// Another process saves the document while its old entry is marked, in
    /// a file that has the name this one was to get.
    #[test]
    fn an_entry_is_not_renamed_over_one_that_came_as_it_was_marked() {
        let dir = TempDir::new().unwrap();
        let (file, _) = hashed(dir.path());
        let id = id_of_old(&file);
        let named = file.with_file_name(format!("a-{}.toml", "a".repeat(16)));
        let other = named.clone();
        AFTER_KEEP.set(Some(Box::new(move || {
            fs::write(&other, pinned(6)).unwrap();
        })));
        let done = Job::Name {
            id,
            named: named.clone(),
        }
        .run(&Shared::default());
        AFTER_KEEP.set(None);
        assert!(done.is_ok());
        assert_eq!(fs::read_to_string(&named).unwrap(), pinned(6));
        assert!(fs::read_to_string(&file).unwrap().ends_with(HEALTHY));
    }

    /// Opening a document that was renamed reads its file only the once.
    #[cfg(unix)]
    #[test]
    fn a_file_with_a_new_name_is_renamed_without_a_read() {
        let dir = TempDir::new().unwrap();
        let (file, named) = (dir.path().join(format!("a-{ID}")), dir.path().join(ID));
        fs::write(&file, HEALTHY).unwrap();
        if !lock(&file) {
            return;
        }
        let id = id(&file);
        let job = Job::Name {
            id,
            named: named.clone(),
        };
        assert!(job.run(&Shared::default()).is_ok());
        assert!(named.exists() && !file.exists());
    }

    /// Another process saves to the file while the one in the way is kept.
    #[test]
    fn an_entry_saved_to_as_it_is_marked_is_left_alone() {
        let dir = TempDir::new().unwrap();
        let (from, to) = hashed(dir.path());
        fs::write(&to, pinned(4)).unwrap();
        let file = from.clone();
        AFTER_KEEP.set(Some(Box::new(move || fs::write(&file, pinned(6)).unwrap())));
        let job = Job::Rename {
            from: id_of_old(&from),
            file: None,
            to: id_of_old(&to),
            named: to.clone(),
            document: DOCUMENT,
        };
        let done = job.run(&Shared::default());
        AFTER_KEEP.set(None);
        assert!(matches!(done, Ok(Done::NotMoved)));
        assert_eq!(fs::read_to_string(&from).unwrap(), pinned(6));
        assert_eq!(fs::read_to_string(&to).unwrap(), pinned(4));
    }

    /// Gives a file to move, older than the two with [`ID`]: `b`, and `a`,
    /// which goes first.
    fn one_to_move_to_two(dir: &TempDir) -> PathBuf {
        let file = |name: &str| dir.path().join(format!("{name}-{ID}"));
        let from = dir.path().join(FROM);
        for (file, pin, seconds) in [(&from, 1, 10), (&file("b"), 2, 20), (&file("a"), 3, 30)] {
            // With a mark, so that it isn't written again as it moves.
            fs::write(file, format!("anchored_in = \"\"\n{}", pinned(pin))).unwrap();
            let time = UNIX_EPOCH + Duration::from_secs(seconds);
            let file = fs::File::options().write(true).open(file).unwrap();
            file.set_modified(time).unwrap();
        }
        from
    }

    /// Of two files with an id the newer one is used, and what is moved over
    /// that is no newer for it: it has to go first all the same.
    #[test]
    fn a_file_moved_over_the_first_of_two_is_the_one_that_is_found() {
        let dir = TempDir::new().unwrap();
        let file = |name: &str| dir.path().join(format!("{name}-{ID}"));
        let from = one_to_move_to_two(&dir);
        let id = id(&from);
        let first = || names::find(&id).unwrap().unwrap().file;
        assert_eq!(first(), file("a"));
        let job = Job::Rename {
            from: StateId::at(from),
            file: None,
            to: id.clone(),
            named: file("c"),
            document: DOCUMENT,
        };
        assert!(matches!(job.run(&Shared::default()), Ok(Done::Moved)));
        assert!(fs::read_to_string(first()).unwrap().contains("pins = [1]"));
    }

    /// Its time can't be set, which is no reason to leave it where the document
    /// is no longer looked for.
    #[test]
    fn a_read_only_file_is_moved_over_the_first_of_two() {
        let dir = TempDir::new().unwrap();
        let file = |name: &str| dir.path().join(format!("{name}-{ID}"));
        let from = one_to_move_to_two(&dir);
        let mut permissions = fs::metadata(&from).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&from, permissions).unwrap();
        let job = Job::Rename {
            to: id(&from),
            from: StateId::at(from),
            file: None,
            named: file("c"),
            document: DOCUMENT,
        };
        assert!(matches!(job.run(&Shared::default()), Ok(Done::Moved)));
        let moved = fs::read_to_string(file("a")).unwrap();
        assert!(moved.contains("pins = [1]"));
    }

    /// The name of a file that is moved: an id, so it stands for itself.
    const FROM: &str = "00000000000000ff.toml";

    fn pinned(pin: usize) -> String {
        HEALTHY.replace("[3]", &format!("[{pin}]"))
    }

    /// A job by [`DOCUMENT`] that puts an entry with pin 1 in `target`: a
    /// save, or a move.
    fn replacing(target: &Path, moves: bool) -> Job {
        if moves {
            let from = target.with_file_name(FROM);
            fs::write(&from, pinned(1)).unwrap();
            return Job::Rename {
                from: StateId::at(from),
                file: None,
                to: id(target),
                named: target.to_path_buf(),
                document: DOCUMENT,
            };
        }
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
        for (moves, unreadable) in [(false, false), (true, false), (false, true), (true, true)] {
            let case = format!("moves: {moves}, unreadable: {unreadable}");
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
            let job = replacing(&target, moves);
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
            // One that is moved gets a mark, before all that was in it.
            let there = fs::read_to_string(&target).unwrap();
            assert!(there.ends_with(&pinned(1)), "{case}: {there}");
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
        for moves in [false, true] {
            let dir = TempDir::new().unwrap();
            let target = dir.path().join(format!("a-{ID}"));
            fs::write(&target, pinned(100)).unwrap();
            let job = replacing(&target, moves);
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
            assert!(done.is_ok(), "moves: {moves}");
            let there = fs::read_to_string(&target).unwrap();
            assert!(there.ends_with(&pinned(1)), "moves: {moves}: {there}");
            assert!(
                last.get() > 101,
                "moves: {moves}: looked again once at most"
            );
            for (number, pin) in (1..).zip(100..=last.get()) {
                let kept = fs::read_to_string(super::kept_name(&target, number));
                assert_eq!(kept.ok(), Some(pinned(pin)), "moves: {moves}: lost");
            }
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
        let done = replacing(&target, false).run(&Shared::default());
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
        let done = replacing(&named(100), false).run(&Shared::default());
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
}
