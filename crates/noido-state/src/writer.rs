//! The thread that writes a store's files, so the caller never waits for
//! the disk: its writes and renames are taken one at a time, in the order
//! they were made.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread::JoinHandle;

/// An open document: a number of its own for each time one is opened.
pub(crate) type DocId = u64;

/// Who a document's file is from.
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

/// What a job that didn't fail has done.
enum Done {
    /// The file written holds bytes with this hash; `None` for a file that
    /// is no document's.
    Written(Option<blake3::Hash>),
    Moved,
    /// There was no file of the document's own to move.
    NotMoved,
}

/// One piece of work for the writer.
#[derive(Clone)]
pub(crate) enum Job {
    /// Replaces `target` with `text` by way of `temp`. For a `document`'s
    /// file, what is there is kept first if need be, see [`keep_at_risk`].
    Write {
        target: PathBuf,
        temp: PathBuf,
        text: String,
        document: Option<DocId>,
    },
    /// Moves the file of `document`; best effort. A missing one is not
    /// moved, nor one that another document, or another process, put there
    /// since: that stays for the other to find. A file at `to` is kept first
    /// if need be; the one moved loses nothing, and needs no copy until it
    /// is replaced in its turn.
    Rename {
        from: PathBuf,
        to: PathBuf,
        document: DocId,
    },
    /// Panics: for the tests of a job that goes wrong.
    #[cfg(test)]
    Panic,
}

impl Job {
    fn touches(&self, path: &Path) -> bool {
        match self {
            Job::Write { target, .. } => target == path,
            Job::Rename { from, to, .. } => from == path || to == path,
            #[cfg(test)]
            Job::Panic => false,
        }
    }

    /// Does the job; `owner` gives [`Queue::owners`].
    fn run(&self, owner: impl Fn(&Path) -> Option<Owner>) -> io::Result<Done> {
        match self {
            Job::Write {
                target,
                temp,
                text,
                document,
            } => {
                if let Some(dir) = target.parent() {
                    fs::create_dir_all(dir)?;
                }
                write_atomically(target, temp, text, || {
                    document.map_or(Ok(()), |document| {
                        keep_at_risk(target, owner(target), document, text.as_bytes())
                    })
                })?;
                Ok(Done::Written(
                    document.map(|_| blake3::hash(text.as_bytes())),
                ))
            }
            Job::Rename { from, to, document } => {
                if !from.exists() {
                    return Ok(Done::NotMoved);
                }
                // One that can't be read now isn't known to be the owner's.
                let moving_in = fs::read(from).unwrap_or_default();
                if owner(from).is_some_and(|owner| !owner.is(*document, &moving_in)) {
                    return Ok(Done::NotMoved);
                }
                // Without its copy a file stays where it is: the next save
                // under the new name goes by the same rule.
                keep_at_risk(to, owner(to), *document, &moving_in)?;
                fs::rename(from, to)?;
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
    /// What wakes a document when it gets into `failed`, while it is open.
    wakers: HashMap<DocId, Weak<dyn Fn() + Send + Sync>>,
    /// Files whose failure was printed, until a write of them lands.
    warned: HashSet<PathBuf>,
    /// The open document that each document's file is from: the last that
    /// read it in full or wrote it. Only that one was made with all of the
    /// annotations in it, and only in the bytes it read or wrote. The owner
    /// goes along when the file is moved.
    owners: HashMap<PathBuf, Owner>,
    /// The writer is being dropped: finish the queue, then stop.
    closing: bool,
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

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn owner(&self, file: &Path) -> Option<Owner> {
        self.lock().owners.get(file).copied()
    }

    /// Records how `job` went, and wakes the document that is to hear of it:
    /// not under the lock, which it may want.
    fn finish(&self, job: &Job, result: io::Result<Done>) {
        let wake = {
            let mut queue = self.lock();
            finish(&mut queue, job, result)
                .and_then(|document| queue.wakers.get(&document)?.upgrade())
        };
        if let Some(wake) = wake {
            wake();
        }
        // Last, so that whoever waited for the job finds all of it done.
        self.lock().current = None;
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
    /// same document, takes its place: only the newer content would be left.
    pub(crate) fn push(&self, job: Job) {
        if !self.start() {
            // Without a thread, the job is done here: nothing is lost.
            let result = job.run(|file| self.shared.owner(file));
            self.shared.finish(&job, result);
            return;
        }
        let mut queue = self.shared.lock();
        match (queue.jobs.back_mut(), &job) {
            (
                Some(Job::Write {
                    target: queued,
                    text: old,
                    document: by,
                    ..
                }),
                Job::Write {
                    target,
                    text,
                    document,
                    ..
                },
            ) if queued == target && by == document => old.clone_from(text),
            _ => queue.jobs.push_back(job),
        }
        self.shared.changed.notify_all();
    }

    /// Waits until every job queued so far is done.
    pub(crate) fn flush(&self) {
        let mut queue = self.shared.lock();
        while !queue.jobs.is_empty() || queue.current.is_some() {
            queue = self.shared.wait(queue);
        }
    }

    /// The content the newest queued or running write gives `target`.
    pub(crate) fn queued_text(&self, target: &Path) -> Option<String> {
        let queue = self.shared.lock();
        queue
            .jobs
            .iter()
            .rev()
            .chain(queue.current.iter())
            .find_map(|job| match job {
                Job::Write {
                    target: queued,
                    text,
                    ..
                } if queued == target => Some(text.clone()),
                _ => None,
            })
    }

    /// Whether a job that touches `path` is queued or under way.
    pub(crate) fn pending(&self, path: &Path) -> bool {
        let queue = self.shared.lock();
        queue
            .jobs
            .iter()
            .chain(queue.current.iter())
            .any(|job| job.touches(path))
    }

    /// Makes `document` the owner of `file`, for as long as that holds what
    /// the document was given all of: bytes with the hash `content`.
    pub(crate) fn own(&self, file: &Path, document: DocId, content: blake3::Hash) {
        let owner = Owner { document, content };
        self.shared.lock().owners.insert(file.to_path_buf(), owner);
    }

    /// Leaves `file` without an owner: it wasn't given in full to the
    /// document it was read for.
    pub(crate) fn disown(&self, file: &Path) {
        self.shared.lock().owners.remove(file);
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

    #[cfg(test)]
    pub(crate) fn finished(&self) -> usize {
        self.shared.lock().finished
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
    /// Finishes the queue: no save is lost when the last store goes.
    fn drop(&mut self) {
        {
            let mut queue = self.shared.lock();
            queue.closing = true;
            #[cfg(test)]
            {
                queue.held = false;
            }
        }
        self.shared.changed.notify_all();
        let thread = self.thread.get_mut().unwrap_or_else(|e| e.into_inner());
        if let Some(thread) = thread.take() {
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
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            job.run(|file| shared.owner(file))
        }))
        .unwrap_or_else(|_| Err(io::Error::other("the write panicked")));
        shared.finish(&job, result);
    }
}

/// Records how `job` went: a failed write is printed once and kept for
/// [`Writer::take_failure`]; one that lands clears both. That it was
/// printed goes along with a move. A move that doesn't happen is told too:
/// the document may have nothing new to save, and no file there. Returns
/// the document that is to hear of a failure.
fn finish(queue: &mut Queue, job: &Job, result: io::Result<Done>) -> Option<DocId> {
    #[cfg(test)]
    {
        queue.finished += 1;
    }
    let (target, document) = match job {
        Job::Write {
            target, document, ..
        } => (target, document),
        Job::Rename { from, to, document } => {
            if queue.warned.remove(from) {
                queue.warned.insert(to.clone());
            }
            if let Err(e) = &result {
                eprintln!("noido: not moving {}: {e}", from.display());
            }
            if matches!(result, Ok(Done::Moved)) {
                match queue.owners.remove(from) {
                    Some(owner) => queue.owners.insert(to.clone(), owner),
                    None => queue.owners.remove(to),
                };
                return None;
            }
            queue.failed.insert(*document);
            return Some(*document);
        }
        #[cfg(test)]
        Job::Panic => return None,
    };
    match result {
        Ok(done) => {
            queue.warned.remove(target);
            if let (Some(document), Done::Written(Some(content))) = (*document, done) {
                queue.failed.remove(&document);
                let owner = Owner { document, content };
                queue.owners.insert(target.clone(), owner);
            }
            None
        }
        Err(e) => {
            if queue.warned.insert(target.clone()) {
                eprintln!("noido: cannot save {}: {e}", target.display());
            }
            queue.failed.extend(*document);
            *document
        }
    }
}

/// How many times one job keeps what is in the file that it replaces. Each
/// time past the first takes a save by another process within the few
/// milliseconds of the copy before it.
const KEEP_ROUNDS: usize = 4;

/// Copies `file`, a document's entry, if replacing it with `new`, which is
/// by `document`, may lose annotations in it: see [`crate::at_risk`].
/// `owner` is the last one recorded for the file, if any; it counts only
/// while the file holds the very bytes that owner read or wrote. The copy
/// is `<file>.damaged`, or `<file>.damaged.2` and on where other copies
/// have the names. An earlier copy with the same annotations will do; none
/// is ever replaced. A file that can't be read can't be judged or copied:
/// it is itself moved to such a name. An error means that neither could be
/// done, and the file must be left alone.
///
/// Writing a copy takes a while, and another process may save to the file
/// meanwhile, so it is looked at again after, until it holds what was just
/// kept. The last of [`KEEP_ROUNDS`] moves the file aside in place of a
/// copy: that takes along whatever is there by then, and the job goes ahead.
/// To go ahead after one more copy would lose what landed during it, and to
/// fail the job would leave this document's annotations unsaved for as long
/// as the other goes on. The first rounds copy all the same: from the move
/// until the job is done, a document that opens, or a crash, finds no file.
fn keep_at_risk(file: &Path, owner: Option<Owner>, document: DocId, new: &[u8]) -> io::Result<()> {
    let mut kept = None;
    for round in 1..=KEEP_ROUNDS {
        let bytes = match fs::read(file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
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
            return Ok(());
        }
        let own = owner.is_some_and(|owner| owner.is(document, &bytes));
        let Some(why) = crate::at_risk(&bytes, own, new) else {
            return Ok(());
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
    Ok(())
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

/// Writes `text` to `target` by way of `temp`, so a reader sees the old
/// file or the new one and never a half-written one. The new copy is
/// flushed before the rename: without that, a crash can record the rename
/// before the data, leaving an empty file where the entry was. `keep` sees
/// to the old file in between, when the new one is safe: it may move it. A
/// failure on any step takes the temp file with it.
fn write_atomically(
    target: &Path,
    temp: &Path,
    text: &str,
    keep: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    fs::File::create(temp)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_data()
        })
        .and_then(|()| keep())
        .and_then(|()| fs::rename(temp, target))
        .inspect_err(|_| {
            let _ = fs::remove_file(temp);
        })
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::fs;
    use std::path::Path;
    use std::rc::Rc;
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use tempfile::TempDir;

    use super::{DocId, Job, Writer};

    thread_local! {
        /// What a job run on this thread is to do each time it has kept a
        /// file, before it goes on: what another process may do then.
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
    fn a_job_that_panics_leaves_the_writer_working() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("after.toml");
        let writer = Arc::new(Writer::default());
        writer.push(Job::Panic);
        writer.push(Job::Write {
            target: target.clone(),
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

    /// A name with room for `.toml` or a temp file's ending, and none for a
    /// copy's: 255 bytes is the limit nearly everywhere.
    fn long_name() -> String {
        "a".repeat(250)
    }

    /// Queues a write of `text` over `target`, a document's file, and says
    /// whether it failed.
    fn write_fails(writer: &Writer, target: &Path, text: &str) -> bool {
        writer.push(Job::Write {
            target: target.to_path_buf(),
            temp: target.with_file_name("temp"),
            text: text.into(),
            document: Some(DOCUMENT),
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
                writer.own(&target, DOCUMENT, blake3::hash(text.as_bytes()));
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
        writer.own(&target, DOCUMENT, blake3::hash(HEALTHY.as_bytes()));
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
        let target = dir.path().join("a.toml");
        fs::write(&target, "locked").unwrap();
        if !lock(&target) {
            return;
        }
        let writer = Writer::default();
        writer.push(Job::Write {
            target: target.clone(),
            temp: dir.path().join("no such directory").join("temp"),
            text: "new".into(),
            document: Some(DOCUMENT),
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
            let (from, to) = (dir.path().join("from"), dir.path().join(long_name()));
            fs::write(&from, "moved").unwrap();
            fs::write(&to, text).unwrap();
            let writer = Writer::default();
            writer.push(Job::Rename {
                from: from.clone(),
                to: to.clone(),
                document: DOCUMENT,
            });
            for _ in 0..2 {
                assert!(write_fails(&writer, &to, "new"), "{text}");
                assert_eq!(fs::read_to_string(&from).unwrap(), "moved");
                assert_eq!(fs::read_to_string(&to).unwrap(), text);
            }
        }
    }

    fn pinned(pin: usize) -> String {
        HEALTHY.replace("[3]", &format!("[{pin}]"))
    }

    /// A job by [`DOCUMENT`] that puts an entry with pin 1 in `target`: a
    /// save, or a move.
    fn replacing(target: &Path, moves: bool) -> Job {
        if moves {
            let from = target.with_file_name("from");
            fs::write(&from, pinned(1)).unwrap();
            return Job::Rename {
                from,
                to: target.to_path_buf(),
                document: DOCUMENT,
            };
        }
        Job::Write {
            target: target.to_path_buf(),
            temp: target.with_file_name("temp"),
            text: pinned(1),
            document: Some(DOCUMENT),
        }
    }

    /// Writing the copy takes long enough for a save by another process.
    /// The jobs run on the test's own thread, as the hook does.
    #[test]
    fn a_save_that_lands_while_a_file_is_kept_is_kept_too() {
        for (moves, unreadable) in [(false, false), (true, false), (false, true), (true, true)] {
            let case = format!("moves: {moves}, unreadable: {unreadable}");
            let dir = TempDir::new().unwrap();
            let target = dir.path().join("a.toml");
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
            let done = job.run(|_| None);
            AFTER_KEEP.set(None);
            assert!(done.is_ok(), "{case}");
            assert_eq!(fs::read_to_string(&target).unwrap(), pinned(1), "{case}");
            let kept = fs::read_to_string(dir.path().join("a.toml.damaged.2"));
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
            let target = dir.path().join("a.toml");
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
            let done = job.run(|_| None);
            AFTER_KEEP.set(None);
            assert!(done.is_ok(), "moves: {moves}");
            assert_eq!(fs::read_to_string(&target).unwrap(), pinned(1));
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
}
