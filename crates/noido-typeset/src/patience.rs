//! Reading from a disk that may never answer: on a thread of its own,
//! which is waited for so long and no longer.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// How long a read is waited for.
#[derive(Clone, Copy)]
pub(crate) struct Patience {
    /// Until it gives anything: a disk that slept has to spin up first.
    pub(crate) first: Duration,
    /// While it gives nothing more: this long at least, and less than twice
    /// as long.
    pub(crate) quiet: Duration,
    /// In all.
    pub(crate) in_all: Duration,
}

/// A read under way, as the thread that makes it and the one that waits
/// share it.
#[derive(Default)]
pub(crate) struct Reading {
    pieces: Arc<AtomicU64>,
    given_up: AtomicBool,
}

impl Reading {
    /// Says that the disk gave something. Whether to read on: not when
    /// nobody waits any more.
    pub(crate) fn go_on(&self) -> bool {
        self.pieces.fetch_add(1, Ordering::Relaxed);
        !self.given_up.load(Ordering::Relaxed)
    }
}

/// That a disk gave nothing more, for as long as a read of it was waited
/// for.
pub(crate) struct Silence {
    pieces: Arc<AtomicU64>,
    /// How many there were.
    were: u64,
}

impl Silence {
    /// Whether the disk has answered since.
    pub(crate) fn is_broken(&self) -> bool {
        self.pieces.load(Ordering::Relaxed) != self.were
    }
}

/// The most threads left behind in reads, before none is begun anywhere.
const MOST_STUCK: usize = 16;

/// The threads left behind in reads that were given up on. Each ends when
/// its disk answers, which may be never.
pub(crate) struct Stuck(Mutex<Vec<Left>>);

/// A thread left behind.
struct Left {
    /// Where the file is that it reads.
    folder: PathBuf,
    /// From when the disk has been silent for so long that it hangs.
    hangs: Instant,
    reading: Weak<Reading>,
}

/// Those of the whole program: a document that is opened again, or another
/// one, finds the same disk.
pub(crate) static STUCK: Stuck = Stuck::none();

impl Stuck {
    pub(crate) const fn none() -> Self {
        Stuck(Mutex::new(Vec::new()))
    }

    /// Whether no read should be begun in `folder`: one there has no answer
    /// yet, or too many have none.
    pub(crate) fn bars(&self, folder: &Path) -> bool {
        self.any_bars(|left| left.folder == folder)
    }

    /// [`bars`](Self::bars), but not for a read whose disk may still be
    /// about to answer at `now`.
    pub(crate) fn hangs(&self, folder: &Path, now: Instant) -> bool {
        self.any_bars(|left| left.folder == folder && now >= left.hangs)
    }

    fn any_bars(&self, bars: impl Fn(&Left) -> bool) -> bool {
        let mut left = self.0.lock().unwrap_or_else(|e| e.into_inner());
        left.retain(|left| left.reading.strong_count() > 0);
        left.len() >= MOST_STUCK || left.iter().any(bars)
    }

    /// Notes that the thread that holds `reading` was left behind, and from
    /// when on its disk `hangs`.
    pub(crate) fn leave(&self, folder: &Path, reading: &Arc<Reading>, hangs: Instant) {
        reading.given_up.store(true, Ordering::Relaxed);
        let mut left = self.0.lock().unwrap_or_else(|e| e.into_inner());
        left.push(Left {
            folder: folder.to_path_buf(),
            hangs,
            reading: Arc::downgrade(reading),
        });
    }
}

/// When to give up on a read.
struct Wait {
    first: Duration,
    quiet: Duration,
    until: Instant,
    /// The pieces read when it was last asked.
    pieces: u64,
    /// How long it was waited for since the last of them.
    silent: Duration,
}

impl Wait {
    /// How long to wait before asking again; `None` to give up.
    fn more(&mut self, pieces: u64, now: Instant) -> Option<Duration> {
        if pieces != self.pieces {
            self.pieces = pieces;
            self.silent = Duration::ZERO;
        }
        let time = self
            .silence_left()
            .min(self.until.saturating_duration_since(now));
        self.silent += time;
        (!time.is_zero()).then_some(time)
    }

    /// How long the disk may still say nothing, up to `quiet` at a time.
    fn silence_left(&self) -> Duration {
        let most = if self.pieces == 0 {
            self.first
        } else {
            self.quiet
        };
        most.saturating_sub(self.silent).min(self.quiet)
    }
}

/// What `read` gives, made on a thread of its own; an error when it is given
/// up on, with the silence of the disk if that was why, or fails by a panic.
/// `folder` is where it reads.
pub(crate) fn read_within<T: Send + 'static>(
    patience: Patience,
    now: &dyn Fn() -> Instant,
    stuck: &Stuck,
    folder: &Path,
    read: impl FnOnce(&Reading) -> T + Send + 'static,
) -> Result<T, Option<Silence>> {
    let reading = Arc::new(Reading::default());
    let (told, answer) = mpsc::sync_channel(1);
    let mut wait = Wait {
        first: patience.first,
        quiet: patience.quiet,
        until: now() + patience.in_all,
        pieces: 0,
        silent: Duration::ZERO,
    };
    let its = reading.clone();
    std::thread::Builder::new()
        .name("noido-image-read".into())
        .spawn(move || {
            // Nobody waits any more for one that took too long.
            let _ = told.send(read(&its));
        })
        .map_err(|_| None)?;
    while let Some(time) = wait.more(reading.pieces.load(Ordering::Relaxed), now()) {
        match answer.recv_timeout(time) {
            Ok(read) => return Ok(read),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err(None),
        }
    }
    // Before it is left behind: it may have answered just now.
    if let Ok(read) = answer.try_recv() {
        return Ok(read);
    }
    stuck.leave(folder, &reading, now());
    Err(wait.silence_left().is_zero().then(|| Silence {
        pieces: reading.pieces.clone(),
        were: wait.pieces,
    }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Only stops a hang.
    const HANG: Duration = Duration::from_secs(30);

    const SECOND: Duration = Duration::from_secs(1);

    fn wait(now: Instant) -> Wait {
        Wait {
            first: 11 * SECOND,
            quiet: 5 * SECOND,
            until: now + 12 * SECOND,
            pieces: 0,
            silent: Duration::ZERO,
        }
    }

    #[test]
    fn a_read_that_gives_nothing_more_is_given_up_on() {
        let start = Instant::now();
        let mut wait = wait(start);
        assert_eq!(wait.more(0, start), Some(5 * SECOND));
        assert_eq!(wait.more(3, start + 5 * SECOND), Some(5 * SECOND));
        assert_eq!(wait.more(3, start + 10 * SECOND), None);
    }

    #[test]
    fn a_read_that_takes_too_long_in_all_is_given_up_on() {
        let start = Instant::now();
        let mut wait = wait(start);
        assert_eq!(wait.more(0, start), Some(5 * SECOND));
        assert_eq!(wait.more(1, start + 5 * SECOND), Some(5 * SECOND));
        assert_eq!(wait.more(2, start + 10 * SECOND), Some(2 * SECOND));
        assert_eq!(wait.more(3, start + 12 * SECOND), None);
    }

    #[test]
    fn the_first_piece_is_waited_for_longer() {
        let start = Instant::now();
        let mut wait = wait(start);
        assert_eq!(wait.more(0, start), Some(5 * SECOND));
        assert_eq!(wait.more(0, start + 5 * SECOND), Some(5 * SECOND));
        assert_eq!(wait.more(0, start + 10 * SECOND), Some(SECOND));
        assert_eq!(wait.more(0, start + 11 * SECOND), None);
    }

    /// A read in `folder` that hangs until what it returns is dropped, and
    /// is given up on at once.
    fn hangs(stuck: &'static Stuck, folder: &'static str) -> mpsc::Sender<()> {
        let (release, released) = mpsc::channel::<()>();
        let (told, answer) = mpsc::channel();
        std::thread::spawn(move || {
            let patience = Patience {
                first: Duration::from_millis(10),
                quiet: Duration::from_millis(10),
                in_all: HANG,
            };
            let folder = Path::new(folder);
            let _ = told.send(read_within(
                patience,
                &Instant::now,
                stuck,
                folder,
                move |_| {
                    let _ = released.recv();
                },
            ));
        });
        let read = answer.recv_timeout(HANG).expect("the read is waited for");
        assert!(read.is_err());
        release
    }

    /// Waits until `stuck` lets `folder` be read.
    pub(crate) fn wait_for(stuck: &Stuck, folder: &str) {
        let start = Instant::now();
        while stuck.bars(Path::new(folder)) {
            assert!(start.elapsed() < HANG, "the thread did not end");
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_folder_is_barred_while_a_read_hangs_there() {
        let stuck: &Stuck = Box::leak(Box::new(Stuck::none()));
        let release = hangs(stuck, "/away");
        assert!(stuck.bars(Path::new("/away")));
        assert!(!stuck.bars(Path::new("/here")));
        drop(release);
        wait_for(stuck, "/away");
    }

    #[test]
    fn no_more_than_so_many_threads_are_left_behind() {
        let stuck: &Stuck = Box::leak(Box::new(Stuck::none()));
        let mut held: Vec<_> = (0..MOST_STUCK)
            .map(|n| {
                assert!(!stuck.bars(Path::new("/here")), "after {n}");
                hangs(stuck, "/away")
            })
            .collect();
        assert!(stuck.bars(Path::new("/here")));
        held.pop();
        wait_for(stuck, "/here");
        assert!(stuck.bars(Path::new("/away")));
    }

    #[test]
    fn a_read_given_up_on_is_told_to_stop() {
        let (told, answer) = mpsc::channel();
        let stuck: &Stuck = Box::leak(Box::new(Stuck::none()));
        // A disk that gives a piece for each second of the clock.
        let start = Instant::now();
        let clock = Arc::new(AtomicU64::new(0));
        let seconds = clock.clone();
        std::thread::spawn(move || {
            // A look at the clock takes until the disk has given another
            // piece, but for the first: the read starts after it.
            let looked = std::cell::Cell::new(false);
            let now = move || {
                let seen = clock.load(Ordering::SeqCst);
                while looked.get() && clock.load(Ordering::SeqCst) < seen + 2 {
                    std::thread::yield_now();
                }
                looked.set(true);
                start + SECOND * clock.load(Ordering::SeqCst) as u32
            };
            let patience = Patience {
                first: Duration::from_millis(10),
                quiet: Duration::from_millis(10),
                in_all: 30 * SECOND,
            };
            let ended = told.clone();
            let read = read_within(patience, &now, stuck, Path::new("/slow"), move |reading| {
                while reading.go_on() {
                    seconds.fetch_add(1, Ordering::SeqCst);
                    std::thread::yield_now();
                }
                let _ = ended.send("ended");
            });
            // The disk was not silent, only slow.
            assert!(matches!(read, Err(None)));
            let _ = told.send("given up");
        });
        let mut both = [(); 2].map(|()| answer.recv_timeout(HANG).expect("it reads on"));
        both.sort_unstable();
        assert_eq!(both, ["ended", "given up"]);
    }

    #[test]
    fn a_read_that_answers_is_not_left_behind() {
        let stuck = Stuck::none();
        let patience = Patience {
            first: HANG,
            quiet: HANG,
            in_all: HANG,
        };
        let folder = Path::new("/here");
        let read = read_within(patience, &Instant::now, &stuck, folder, |_| 7);
        assert!(matches!(read, Ok(7)));
        assert!(!stuck.bars(folder));
        let panics = |_: &Reading| -> u8 { panic!("a panic for the test") };
        let read = read_within(patience, &Instant::now, &stuck, folder, panics);
        assert!(matches!(read, Err(None)));
        assert!(!stuck.bars(folder));
    }
}
