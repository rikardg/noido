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
    /// Replaces `target` with `text` by way of `temp`.
    Write {
        target: PathBuf,
        temp: PathBuf,
        text: String,
    },
    /// Moves a file; best effort, as a missing one is fine.
    Rename { from: PathBuf, to: PathBuf },
    /// Panics: for the tests of a job that goes wrong.
    #[cfg(test)]
    Panic,
}

impl Job {
    fn touches(&self, path: &Path) -> bool {
        match self {
            Job::Write { target, .. } => target == path,
            Job::Rename { from, to } => from == path || to == path,
            #[cfg(test)]
            Job::Panic => false,
        }
    }

    fn run(&self) -> io::Result<()> {
        match self {
            Job::Write { target, temp, text } => {
                if let Some(dir) = target.parent() {
                    fs::create_dir_all(dir)?;
                }
                write_atomically(target, temp, text)
            }
            Job::Rename { from, to } => {
                let _ = fs::rename(from, to);
                Ok(())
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
            let result = job.run();
            finish(&mut self.shared.lock(), &job, result);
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
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.run()))
            .unwrap_or_else(|_| Err(io::Error::other("the write panicked")));
        let mut queue = shared.lock();
        queue.current = None;
        finish(&mut queue, &job, result);
        drop(queue);
        shared.changed.notify_all();
    }
}

/// Records how `job` went: a failed write is printed once and kept for
/// [`Writer::take_failure`]; one that lands clears both. A move takes
/// both along, so a failed write of a file that was then moved is told,
/// and saved again, under its new name.
fn finish(queue: &mut Queue, job: &Job, result: io::Result<()>) {
    #[cfg(test)]
    {
        queue.finished += 1;
    }
    let target = match job {
        Job::Write { target, .. } => target,
        Job::Rename { from, to } => {
            if queue.failed.remove(from) {
                queue.failed.insert(to.clone());
            }
            if queue.warned.remove(from) {
                queue.warned.insert(to.clone());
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
            if queue.warned.insert(target.clone()) {
                eprintln!("noido: cannot save {}: {e}", target.display());
            }
            queue.failed.insert(target.clone());
        }
    }
}

/// Writes `text` to `target` by way of `temp`, so a reader sees the old
/// file or the new one and never a half-written one. The new copy is
/// flushed before the rename: without that, a crash can record the rename
/// before the data, leaving an empty file where the entry was. A failure
/// on any step takes the temp file with it.
pub(crate) fn write_atomically(target: &Path, temp: &Path, text: &str) -> io::Result<()> {
    fs::File::create(temp)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_data()
        })
        .and_then(|()| fs::rename(temp, target))
        .inspect_err(|_| {
            let _ = fs::remove_file(temp);
        })
}

#[cfg(test)]
mod tests {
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
}
