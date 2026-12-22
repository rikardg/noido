//! The thread that writes a store's files, so the caller never waits for
//! the disk: its writes and renames are taken one at a time, in the order
//! they were made.

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;

/// One piece of work for the writer.
#[derive(Clone)]
pub(crate) enum Job {
    /// Replaces `target` with `text` by way of `temp`. An `entry` is a
    /// document's file: one with annotations that `text` was made without
    /// is kept first, see [`keep_at_risk`].
    Write {
        target: PathBuf,
        temp: PathBuf,
        text: String,
        entry: bool,
    },
    /// Moves the file of `document`, a path; best effort, as a missing one
    /// is fine. A file at `to` that is damaged or another document's is
    /// copied first; the one moved loses nothing, and needs no copy until
    /// it is replaced in its turn.
    Rename {
        from: PathBuf,
        to: PathBuf,
        document: PathBuf,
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

    /// The file the job puts another in the place of.
    fn replaces(&self) -> Option<&Path> {
        match self {
            Job::Write { target, .. } => Some(target),
            Job::Rename { to, .. } => Some(to),
            #[cfg(test)]
            Job::Panic => None,
        }
    }

    /// Does the job. `unread` says that the file it replaces is marked, see
    /// [`Queue::unread`].
    fn run(&self, unread: bool) -> io::Result<()> {
        match self {
            Job::Write {
                target,
                temp,
                text,
                entry,
            } => {
                if let Some(dir) = target.parent() {
                    fs::create_dir_all(dir)?;
                }
                write_atomically(target, temp, text, || {
                    if *entry {
                        keep_at_risk(target, unread, None)?;
                    }
                    Ok(())
                })
            }
            Job::Rename { from, to, document } => {
                // Without its copy a file stays where it is: the next save
                // under the new name goes by the same rule. That save is
                // why there is a copy even with nothing to move.
                keep_at_risk(to, unread, Some(document))?;
                if !from.exists() {
                    return Ok(());
                }
                fs::rename(from, to)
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
    /// Files whose last write failed, until the failure is taken.
    failed: HashSet<PathBuf>,
    /// Files whose failure was printed, until a write of them lands.
    warned: HashSet<PathBuf>,
    /// Documents' files that weren't given in full to the document they
    /// were read for: what replaces them was made without some of their
    /// annotations. A mark goes when a job replaces its file, and with the
    /// file when that is moved.
    unread: HashSet<PathBuf>,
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
    /// Queues `job`. A write right behind another of the same file takes
    /// its place: only the newer content would be left.
    pub(crate) fn push(&self, job: Job) {
        if !self.start() {
            // Without a thread, the job is done here: nothing is lost.
            let unread = take_mark(&mut self.shared.lock(), &job);
            let result = job.run(unread);
            finish(&mut self.shared.lock(), &job, unread, result);
            return;
        }
        let mut queue = self.shared.lock();
        match (queue.jobs.back_mut(), &job) {
            (
                Some(Job::Write {
                    target: queued,
                    text: old,
                    ..
                }),
                Job::Write { target, text, .. },
            ) if queued == target => old.clone_from(text),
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

    /// Marks `file` as not given in full to the document it was read for.
    pub(crate) fn mark_unread(&self, file: &Path) {
        self.shared.lock().unread.insert(file.to_path_buf());
    }

    /// Whether the last write of `target` failed; told once.
    pub(crate) fn take_failure(&self, target: &Path) -> bool {
        self.shared.lock().failed.remove(target)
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
        let (unread, job) = {
            let mut queue = shared.lock();
            loop {
                #[cfg(test)]
                if queue.held {
                    queue = shared.wait(queue);
                    continue;
                }
                if let Some(job) = queue.jobs.pop_front() {
                    queue.current = Some(job.clone());
                    break (take_mark(&mut queue, &job), job);
                }
                if queue.closing {
                    return;
                }
                queue = shared.wait(queue);
            }
        };
        // A job that panics fails like one that errs: the thread carries
        // on, or every flush after it, the quit's too, would wait forever.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.run(unread)))
            .unwrap_or_else(|_| Err(io::Error::other("the write panicked")));
        let mut queue = shared.lock();
        queue.current = None;
        finish(&mut queue, &job, unread, result);
        drop(queue);
        shared.changed.notify_all();
    }
}

/// Takes the mark of the file `job` is about to replace, and says whether
/// there was one. [`finish`] puts it back if the job fails; one set while
/// the job runs is for the file that comes after it, and stays.
fn take_mark(queue: &mut Queue, job: &Job) -> bool {
    job.replaces().is_some_and(|file| queue.unread.remove(file))
}

/// Records how `job` went: a failed write is printed once and kept for
/// [`Writer::take_failure`]; one that lands clears both. A move takes
/// both along, so a failed write of a file that was then moved is told,
/// and saved again, under its new name. `unread` is what [`take_mark`]
/// gave.
fn finish(queue: &mut Queue, job: &Job, unread: bool, result: io::Result<()>) {
    #[cfg(test)]
    {
        queue.finished += 1;
    }
    let target = match job {
        Job::Write { target, .. } => target,
        Job::Rename { from, to, .. } => {
            if queue.failed.remove(from) {
                queue.failed.insert(to.clone());
            }
            if queue.warned.remove(from) {
                queue.warned.insert(to.clone());
            }
            match result {
                Ok(()) => {
                    if queue.unread.remove(from) {
                        queue.unread.insert(to.clone());
                    }
                }
                Err(e) => {
                    eprintln!("noido: not moving {}: {e}", from.display());
                    // The document is saved there next, without having
                    // read what is there.
                    queue.unread.insert(to.clone());
                }
            }
            return;
        }
        #[cfg(test)]
        Job::Panic => return,
    };
    match result {
        Ok(()) => {
            queue.failed.remove(target);
            queue.warned.remove(target);
        }
        Err(e) => {
            if unread {
                queue.unread.insert(target.clone());
            }
            if queue.warned.insert(target.clone()) {
                eprintln!("noido: cannot save {}: {e}", target.display());
            }
            queue.failed.insert(target.clone());
        }
    }
}

/// Copies `file`, a document's entry, if what comes next, which replaces
/// it, may lose annotations in it: see [`crate::at_risk`]. The copy is
/// `<file>.damaged`, or `<file>.damaged.2` and on where other copies have
/// the names. A copy with the same contents will do; none is ever
/// replaced. A file that can't be read can't be judged or copied: it is
/// itself moved to such a name. An error means that neither could be done,
/// and the file must be left alone.
fn keep_at_risk(file: &Path, unread: bool, moving_in: Option<&Path>) -> io::Result<()> {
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
            return Ok(());
        }
    };
    let Some(why) = crate::at_risk(&bytes, unread, moving_in) else {
        return Ok(());
    };
    if let Some(copy) = copy_aside(&bytes, file).map_err(|e| not_kept(&e))? {
        eprintln!(
            "noido: {} {why}; it is kept as it was in {}",
            file.display(),
            copy.display()
        );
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
/// gives that name; `None` when a copy before it holds the same.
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
                if fs::read(&copy).is_ok_and(|kept| kept == bytes) {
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
    use std::fs;
    use std::path::Path;
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use tempfile::TempDir;

    use super::{Job, Writer};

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
            entry: false,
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
            entry: true,
        });
        writer.flush();
        writer.take_failure(target)
    }

    #[test]
    fn a_save_is_held_while_the_copy_cannot_be_written() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join(long_name());
        // Damaged, and in good order but never read. The mark for that
        // outlives a save that fails: the second is held too.
        for (text, unread) in [("not toml {{", false), (HEALTHY, true)] {
            fs::write(&target, text).unwrap();
            let writer = Writer::default();
            if unread {
                writer.mark_unread(&target);
            }
            for _ in 0..2 {
                assert!(write_fails(&writer, &target, "new"), "{text}");
                assert_eq!(fs::read_to_string(&target).unwrap(), text);
            }
            let files = fs::read_dir(dir.path()).unwrap().count();
            assert_eq!(files, 1, "{text}: something was left behind");
        }
        // The healthy one is replaced when it isn't marked.
        assert!(!write_fails(&Writer::default(), &target, "new"));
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
            entry: true,
        });
        writer.flush();
        assert!(writer.take_failure(&target));
        assert!(target.exists(), "moved aside for nothing");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// An entry in good order, with a pin to lose.
    const HEALTHY: &str = "version = 1\npath = \"/a.pdf\"\nsaved = 1\nzoom = \"custom\"\n\
         scale = 1.0\ncontinuous = false\ndual = false\nodd_left = false\n\
         page = 1\nx = 0.0\ny = 0.0\npins = [3]\n";

    #[test]
    fn a_move_is_held_while_the_copy_cannot_be_written_and_so_is_the_save_after_it() {
        // Damaged, and in good order: a save would replace that one, but for
        // the move that failed before it.
        for text in ["not toml {{", HEALTHY] {
            let dir = TempDir::new().unwrap();
            let (from, to) = (dir.path().join("from"), dir.path().join(long_name()));
            fs::write(&from, "moved").unwrap();
            fs::write(&to, text).unwrap();
            let writer = Writer::default();
            writer.push(Job::Rename {
                from: from.clone(),
                to: to.clone(),
                document: "/b.pdf".into(),
            });
            for _ in 0..2 {
                assert!(write_fails(&writer, &to, "new"), "{text}");
                assert_eq!(fs::read_to_string(&from).unwrap(), "moved");
                assert_eq!(fs::read_to_string(&to).unwrap(), text);
            }
        }
    }
}
