//! Follows the document's file: when it changes on disk, the new version is
//! opened in the background and handed to the app.

use std::ffi::OsStr;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use noido_engine::{PdfBytes, PdfEngine};
use noido_render::{DocumentInfo, Linker, Renderer, TextSearcher, Thumbnailer, Transforms};
use noido_state::DocKey;
use notify::event::{AccessKind, AccessMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode};

use crate::load::{doc_key, load_document};

/// How long the file must stay unchanged before it is read: LaTeX tools
/// write the file in several steps.
const QUIET: Duration = Duration::from_millis(300);

/// How often the shown bytes are looked at, and a file that broke tried
/// again: file events don't come for a network share, nor when it comes
/// back.
const POLL: Duration = Duration::from_secs(3);

/// Wakes the UI.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// A new version of the document, opened and ready to show.
pub struct Reload {
    pub renderer: Renderer,
    pub thumbnailer: Thumbnailer,
    /// Renders the sidebar's thumbnails.
    pub sidebar: Renderer,
    pub searcher: TextSearcher,
    pub linker: Linker,
    pub info: DocumentInfo,
    pub key: DocKey,
    /// The new version's file contents, for reading its properties.
    pub bytes: PdfBytes,
}

/// The newest version not shown yet. A newer one replaces it, so versions
/// don't pile up while the window is hidden and the app isn't taking them.
#[derive(Clone, Default)]
pub struct Newest(Arc<Mutex<Option<Reload>>>);

impl Newest {
    pub fn put(&self, reload: Reload) {
        // The older version, and its threads, go.
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(reload);
    }

    pub fn take(&self) -> Option<Reload> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// Collapses a burst of file events into one read, once the file has been
/// quiet for a while.
pub struct Debounce {
    quiet: Duration,
    /// When the last event of the current burst arrived.
    last: Option<Instant>,
}

impl Debounce {
    pub fn new(quiet: Duration) -> Self {
        Self { quiet, last: None }
    }

    pub fn event(&mut self, now: Instant) {
        self.last = Some(now);
    }

    /// How long until the file may be read: `None` with no change pending.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        self.last
            .map(|last| (last + self.quiet).saturating_duration_since(now))
    }

    /// Whether the file may be read now; true once per burst.
    pub fn fire(&mut self, now: Instant) -> bool {
        let due = self.wait(now) == Some(Duration::ZERO);
        if due {
            self.last = None;
        }
        due
    }
}

/// Opens the file at `path` if its content differs from `current`, or with
/// `force` even if not. A missing, empty or unreadable file is no reload:
/// the shown version stays. Nor is a document without pages, which a file
/// cut short mid-write can open as; `Renderer::start` refuses that one.
fn open_new(
    engine: &Arc<dyn PdfEngine>,
    transforms: &Transforms,
    path: &Path,
    current: &DocKey,
    force: bool,
    waker: &Waker,
) -> Option<Reload> {
    let bytes = load_document(path).ok()?;
    let key = doc_key(&bytes, path);
    if !force && key.hex() == current.hex() {
        return None;
    }
    let boxed = |waker: &Waker| -> Box<dyn Fn() + Send> {
        let waker = waker.clone();
        Box::new(move || waker())
    };
    let (renderer, info) = Renderer::start(
        engine.clone(),
        bytes.clone(),
        transforms.clone(),
        boxed(waker),
    )
    .ok()?;
    let thumbnailer = Thumbnailer::start(
        engine.clone(),
        bytes.clone(),
        transforms.clone(),
        boxed(waker),
    );
    let sidebar = Renderer::start_background(
        engine.clone(),
        bytes.clone(),
        transforms.clone(),
        boxed(waker),
    );
    let linker = Linker::start(
        engine.clone(),
        bytes.clone(),
        transforms.clone(),
        boxed(waker),
    );
    let searcher = TextSearcher::start(
        engine.clone(),
        bytes.clone(),
        transforms.clone(),
        boxed(waker),
    );
    Some(Reload {
        renderer,
        thumbnailer,
        sidebar,
        searcher,
        linker,
        info,
        key,
        bytes,
    })
}

/// What the document's file looked like just before it was read. After the
/// watch is set up the file is looked at again, and read once more only if
/// it may have changed in between: a write in that gap gives no event.
///
/// The stamp is taken before the read, not after: a write during the read
/// then shows as a different stamp, where a stamp taken after it would
/// already include the write and hide it.
///
/// On Windows, with no stable file index here, a file replaced by one of
/// the same length and the very same modification time would not be
/// noticed: very unlikely.
#[derive(Clone, Copy, Debug)]
pub struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
    /// Which file: a new one renamed over the old one may have the same
    /// length and, on a coarse clock, the same time.
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    /// When the stamp was taken, by this machine's clock: not part of what
    /// the file looked like, so left out of comparing stamps.
    taken: SystemTime,
}

impl PartialEq for FileStamp {
    fn eq(&self, other: &FileStamp) -> bool {
        #[cfg(unix)]
        let same_file = (self.dev, self.ino) == (other.dev, other.ino);
        #[cfg(not(unix))]
        let same_file = true;
        (self.len, self.modified) == (other.len, other.modified) && same_file
    }
}

impl Eq for FileStamp {}

impl FileStamp {
    /// The stamp of the file at `path`, following links; `None` if it
    /// cannot be looked at.
    pub fn of(path: &Path) -> Option<FileStamp> {
        let meta = std::fs::metadata(path).ok()?;
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Some(FileStamp {
            len: meta.len(),
            modified: meta.modified().ok(),
            #[cfg(unix)]
            dev: meta.dev(),
            #[cfg(unix)]
            ino: meta.ino(),
            taken: SystemTime::now(),
        })
    }
}

/// How close to the first stamp a file's modification time must be to
/// count as just written: file systems with a coarse clock (FAT keeps 2 s,
/// HFS+ 1 s, some network shares as coarse) can give a write just after
/// the read the same time.
const JUST_WRITTEN: Duration = Duration::from_secs(2);

/// Whether the file may have changed between the stamps `before` and
/// `after`. A file that cannot be looked at may have; so may one written
/// just before `before` was taken, since its modification time may not
/// tell that write from a later one. That age is measured at the first
/// stamp, not the second: reading the document in between can take longer
/// than a coarse clock's tick.
fn may_have_changed(before: Option<FileStamp>, after: Option<FileStamp>) -> bool {
    let (Some(before), Some(after)) = (before, after) else {
        return true;
    };
    let just_written = after.modified.is_none_or(|m| {
        // A time ahead of the stamp (`Err`) is a clock off: nothing to go
        // by.
        before
            .taken
            .duration_since(m)
            .map_or(true, |age| age < JUST_WRITTEN)
    });
    before != after || just_written
}

/// Watches the document's file; dropping it stops watching.
pub struct Watcher {
    /// `None` for a fake.
    _watcher: Option<RecommendedWatcher>,
    newest: Newest,
    /// Whether the file was to be read when watching started.
    #[cfg(test)]
    changed: bool,
    /// The folder watched.
    #[cfg(test)]
    pub dir: std::path::PathBuf,
}

impl Watcher {
    /// Watches `path`, a real path, whose shown version is `current`, read from the file
    /// as stamped `before`. New versions are opened with `engine`, shown
    /// with the reader's `transforms`; `waker` is called when one is ready.
    pub fn start(
        path: &Path,
        current: DocKey,
        shown: PdfBytes,
        before: Option<FileStamp>,
        engine: Arc<dyn PdfEngine>,
        transforms: Transforms,
        waker: Waker,
    ) -> Result<Watcher, String> {
        let path = path.to_owned();
        let (dir, name) = match (path.parent(), path.file_name()) {
            (Some(dir), Some(name)) => (dir.to_path_buf(), name.to_owned()),
            _ => return Err("not a file".into()),
        };
        let (events_tx, events) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(events_tx).map_err(|e| e.to_string())?;
        // The directory, since many tools replace the file by renaming a new
        // one over it.
        notify::Watcher::watch(&mut watcher, &dir, RecursiveMode::NonRecursive)
            .map_err(|e| e.to_string())?;
        // Watched from here on: a write since the read either shows in the
        // stamp now or gives an event.
        let changed = may_have_changed(before, FileStamp::of(&path));
        let newest = Newest::default();
        let shared = Arc::downgrade(&newest.0);
        let concerns = move |event: &Event| concerns(event, &name);
        thread::Builder::new()
            .name("noido-watch".into())
            .spawn(move || {
                let open = |current: &DocKey, force| {
                    open_new(&engine, &transforms, &path, current, force, &waker)
                };
                run(
                    current, shown, changed, POLL, open, &waker, &events, &shared, concerns,
                );
            })
            .map_err(|e| e.to_string())?;
        Ok(Watcher {
            _watcher: Some(watcher),
            newest,
            #[cfg(test)]
            changed,
            #[cfg(test)]
            dir,
        })
    }

    pub fn try_recv(&self) -> Option<Reload> {
        self.newest.take()
    }

    /// A watcher that hands over what is sent to it, for tests.
    #[cfg(test)]
    pub fn fake() -> (Newest, Watcher) {
        let newest = Newest::default();
        let watcher = Watcher {
            _watcher: None,
            newest: newest.clone(),
            changed: false,
            dir: std::path::PathBuf::new(),
        };
        (newest, watcher)
    }
}

/// The watching thread: ends when the watcher or the app goes away. With
/// `changed`, the file may have changed before it was watched, and is read
/// once to begin with. `shown` is the shown version's bytes.
#[allow(clippy::too_many_arguments)]
fn run(
    mut current: DocKey,
    mut shown: PdfBytes,
    changed: bool,
    poll: Duration,
    open: impl Fn(&DocKey, bool) -> Option<Reload>,
    waker: &Waker,
    events: &Receiver<notify::Result<Event>>,
    newest: &Weak<Mutex<Option<Reload>>>,
    concerns: impl Fn(&Event) -> bool,
) {
    let mut debounce = Debounce::new(QUIET);
    // An unchanged hash is no reload, as for any event.
    if changed {
        debounce.event(Instant::now());
    }
    // Kept across events, which a busy directory may send more often.
    let mut poll_at = Instant::now() + poll;
    loop {
        let to_poll = poll_at.saturating_duration_since(Instant::now());
        let timeout = debounce
            .wait(Instant::now())
            .map_or(to_poll, |wait| wait.min(to_poll));
        match events.recv_timeout(timeout) {
            Ok(Ok(event)) if concerns(&event) => debounce.event(Instant::now()),
            Err(RecvTimeoutError::Disconnected) => return,
            _ => {}
        }
        let now = Instant::now();
        let polled = now >= poll_at;
        if polled {
            poll_at = now + poll;
        }
        // The shown bytes break with no event, so they are looked at every
        // `poll`; while broken the file is tried then, and reloaded even if
        // unchanged, since the broken mapping has to go.
        let broken = !shown.readable();
        if (debounce.fire(now) || polled && broken)
            && let Some(reload) = open(&current, broken)
        {
            current = reload.key.clone();
            shown = reload.bytes.clone();
            // The app has gone.
            let Some(slot) = newest.upgrade() else {
                return;
            };
            Newest(slot).put(reload);
            waker();
        }
    }
}

/// Whether `event` may have changed the file named `name`.
fn concerns(event: &Event, name: &OsStr) -> bool {
    // On Linux and macOS, the events lost when the watcher's queue
    // overflowed (notify on Windows reports no rescan): any of them may
    // have been a write, and the event names no file.
    if event.need_rescan() {
        return true;
    }
    // Reading the file ourselves causes access events; only a write
    // counts.
    is_change(&event.kind) && event.paths.iter().any(|p| p.file_name() == Some(name))
}

fn is_change(kind: &EventKind) -> bool {
    match kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => true,
        EventKind::Access(_) => false,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use noido_engine::{Document, EngineError, PdfBytes, PdfEngine, PixelRect, Rgba8Image, Size};
    use noido_state::DocKey;

    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// A document with as many pages as its file has bytes; files starting
    /// with "bad" don't open, and files starting with "none" have no pages.
    struct ByteEngine;

    struct ByteDocument(usize);

    impl PdfEngine for ByteEngine {
        fn open(&self, bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
            if bytes.starts_with(b"bad") {
                return Err(EngineError::Open("bad".into()));
            }
            if bytes.starts_with(b"none") {
                return Ok(Box::new(ByteDocument(0)));
            }
            Ok(Box::new(ByteDocument(bytes.len())))
        }
    }

    impl Document for ByteDocument {
        fn page_count(&self) -> usize {
            self.0
        }
        /// Page 0 is twice the size of the others.
        fn page_size(&self, page: usize) -> Result<Size, EngineError> {
            let side = if page == 0 { 200.0 } else { 100.0 };
            Ok(Size {
                width: side,
                height: side,
            })
        }
        fn render_tile(&self, _: usize, _: f32, _: PixelRect) -> Result<Rgba8Image, EngineError> {
            Ok(Rgba8Image::from_premultiplied(1, 1, vec![255; 4]).unwrap())
        }
    }

    fn engine() -> Arc<dyn PdfEngine> {
        Arc::new(ByteEngine)
    }

    fn no_waker() -> Waker {
        Arc::new(|| {})
    }

    #[test]
    fn events_within_quiet_period_fire_once() {
        let start = Instant::now();
        let mut debounce = Debounce::new(300 * MS);
        for at in [0, 100, 250] {
            debounce.event(start + at * MS);
        }
        assert!(!debounce.fire(start + 500 * MS));
        assert!(debounce.fire(start + 551 * MS));
        assert!(!debounce.fire(start + 600 * MS));
        assert_eq!(debounce.wait(start + 600 * MS), None);
    }

    #[test]
    fn wait_reports_time_left() {
        let start = Instant::now();
        let mut debounce = Debounce::new(300 * MS);
        assert_eq!(debounce.wait(start), None);
        debounce.event(start);
        assert_eq!(debounce.wait(start + 100 * MS), Some(200 * MS));
        assert_eq!(debounce.wait(start + 400 * MS), Some(Duration::ZERO));
    }

    #[test]
    fn debounce_rearms_after_fire() {
        let start = Instant::now();
        let mut debounce = Debounce::new(300 * MS);
        debounce.event(start);
        assert!(debounce.fire(start + 300 * MS));
        debounce.event(start + 400 * MS);
        assert!(!debounce.fire(start + 600 * MS));
        assert!(debounce.fire(start + 700 * MS));
    }

    #[test]
    fn unchanged_hash_is_not_a_reload() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"four").unwrap();
        let current = DocKey::new(b"four", &path);
        assert!(
            open_new(
                &engine(),
                &Transforms::default(),
                &path,
                &current,
                false,
                &no_waker()
            )
            .is_none()
        );
    }

    #[test]
    fn missing_file_is_not_a_reload() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        let current = DocKey::new(b"four", &path);
        assert!(
            open_new(
                &engine(),
                &Transforms::default(),
                &path,
                &current,
                false,
                &no_waker()
            )
            .is_none()
        );
    }

    #[test]
    fn unopenable_file_is_not_a_reload() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"bad pdf").unwrap();
        let current = DocKey::new(b"four", &path);
        assert!(
            open_new(
                &engine(),
                &Transforms::default(),
                &path,
                &current,
                false,
                &no_waker()
            )
            .is_none()
        );
    }

    /// While the window is hidden, versions wait unshown: only the newest
    /// is kept, each holding render threads and an open document.
    #[test]
    fn newest_replaces_unshown_version() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        let current = DocKey::new(b"one", &path);
        let newest = Newest::default();
        for bytes in [&b"three"[..], b"four!!"] {
            fs::write(&path, bytes).unwrap();
            newest.put(
                open_new(
                    &engine(),
                    &Transforms::default(),
                    &path,
                    &current,
                    false,
                    &no_waker(),
                )
                .unwrap(),
            );
        }
        assert_eq!(newest.take().unwrap().info.page_sizes.len(), 6);
        assert!(newest.take().is_none());
    }

    /// A file cut short can open with no pages at all.
    #[test]
    fn document_without_pages_is_not_a_reload() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"none yet").unwrap();
        let current = DocKey::new(b"four", &path);
        assert!(
            open_new(
                &engine(),
                &Transforms::default(),
                &path,
                &current,
                false,
                &no_waker()
            )
            .is_none()
        );
    }

    /// Opening a version that is then dropped leaves the shown document's
    /// transforms as they were.
    #[test]
    fn a_dropped_version_leaves_the_shared_transforms() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"none yet").unwrap();
        let current = DocKey::new(b"four", &path);
        let mut shown = noido_core::PageTransforms::default();
        shown.set_scale_to_fit(true);
        shown.set(
            1,
            noido_core::PageTransform {
                scale: 0.5,
                ..Default::default()
            },
        );
        let transforms = Transforms::new(shown.clone());
        assert!(open_new(&engine(), &transforms, &path, &current, false, &no_waker()).is_none());
        assert_eq!(transforms.snapshot(), shown);
    }

    /// A good version carries its fitted transforms; the shown ones wait
    /// for the app.
    #[test]
    fn a_reload_carries_its_fit_and_leaves_the_shared_transforms() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"seven!!").unwrap();
        let current = DocKey::new(b"four", &path);
        let transforms = Transforms::default();
        transforms.set_scale_to_fit(true);
        let reload = open_new(&engine(), &transforms, &path, &current, false, &no_waker()).unwrap();
        assert_eq!(reload.info.engine_sizes.len(), 7);
        assert!(reload.info.transforms.scale_to_fit());
        // The big first page is fitted in the reload's transforms...
        assert_eq!(reload.info.transforms.get(0).scale, 0.5);
        assert_eq!(reload.info.page_sizes[0].width, 100.0);
        // ...and the shared ones are left as they were.
        assert_eq!(transforms.snapshot().iter().count(), 0);
    }

    #[test]
    fn changed_file_reloads() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"seven!!").unwrap();
        let current = DocKey::new(b"four", &path);
        let reload = open_new(
            &engine(),
            &Transforms::default(),
            &path,
            &current,
            false,
            &no_waker(),
        )
        .unwrap();
        assert_ne!(reload.key.hex(), current.hex());
        assert_eq!(reload.key.hex(), DocKey::new(b"seven!!", &path).hex());
        assert_eq!(reload.info.page_sizes.len(), 7);
    }

    /// A broken mapping has to be replaced even when the content is the
    /// same.
    #[test]
    fn a_forced_open_reloads_an_unchanged_file() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"four").unwrap();
        let current = DocKey::new(b"four", &path);
        let open = |force| {
            open_new(
                &engine(),
                &Transforms::default(),
                &path,
                &current,
                force,
                &no_waker(),
            )
        };
        assert!(open(true).is_some());
        assert!(open(false).is_none());
    }

    /// Runs `run` on `shown`, the file being `a.pdf`, polling every
    /// `poll`, `open` answering the `n`th call (from 1) with `answer(n)`,
    /// until `until` returns, sending what events it likes; then the
    /// channel is dropped. Gives how often `open` was called.
    fn poll_run(
        shown: PdfBytes,
        poll: Duration,
        answer: impl Fn(usize) -> Option<Reload> + Send,
        until: impl FnOnce(&Newest, &mpsc::Sender<notify::Result<Event>>),
    ) -> usize {
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let newest = Newest::default();
        let (events_tx, events) = mpsc::channel();
        let weak = Arc::downgrade(&newest.0);
        let (calls_ref, weak_ref) = (&calls, &weak);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let open = |_: &DocKey, force: bool| {
                    assert!(force);
                    answer(calls_ref.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1)
                };
                let current = DocKey::new(b"one", Path::new("a.pdf"));
                run(
                    current,
                    shown,
                    false,
                    poll,
                    open,
                    &no_waker(),
                    &events,
                    weak_ref,
                    |event| concerns(event, std::ffi::OsStr::new("a.pdf")),
                );
            });
            until(&newest, &events_tx);
            drop(events_tx);
        });
        calls.into_inner()
    }

    /// File events don't come for a share coming back: while the shown
    /// version can't be read, the file is tried again and again, and
    /// reloaded even if its content is the same.
    #[test]
    fn a_broken_shown_version_is_reloaded_even_when_unchanged() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"one").unwrap();
        let current = DocKey::new(b"one", &path);
        let (shown, breaker) = PdfBytes::breakable(b"one".to_vec());
        breaker.break_now();
        let calls = poll_run(
            shown,
            MS,
            |n| {
                (n >= 3).then(|| {
                    open_new(
                        &engine(),
                        &Transforms::default(),
                        &path,
                        &current,
                        true,
                        &no_waker(),
                    )
                    .unwrap()
                })
            },
            |newest, _| assert!(wait_for_reload(newest).bytes.readable()),
        );
        assert_eq!(calls, 3);
    }

    /// The reload put in `newest` (30 s guard); then room for polls that
    /// should not come.
    fn wait_for_reload(newest: &Newest) -> Reload {
        let deadline = Instant::now() + Duration::from_secs(30);
        let reload = loop {
            if let Some(reload) = newest.take() {
                break reload;
            }
            assert!(Instant::now() < deadline, "never reloaded");
            std::thread::sleep(MS);
        };
        std::thread::sleep(50 * MS);
        reload
    }

    /// The bytes break while the watcher waits, with no file event: a
    /// share that goes away sends none.
    #[test]
    fn a_version_that_breaks_while_shown_is_reloaded() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"one").unwrap();
        let current = DocKey::new(b"one", &path);
        let (shown, breaker) = PdfBytes::breakable(b"one".to_vec());
        let calls = poll_run(
            shown,
            MS,
            |_| {
                open_new(
                    &engine(),
                    &Transforms::default(),
                    &path,
                    &current,
                    true,
                    &no_waker(),
                )
            },
            |newest, _| {
                // The watcher is waiting by now.
                std::thread::sleep(50 * MS);
                breaker.break_now();
                wait_for_reload(newest);
            },
        );
        assert_eq!(calls, 1);
    }

    /// A busy directory sends events, none for the file, more often than
    /// the poll: the broken file is still tried.
    #[test]
    fn unrelated_events_dont_hold_off_the_poll() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"one").unwrap();
        let current = DocKey::new(b"one", &path);
        let (shown, breaker) = PdfBytes::breakable(b"one".to_vec());
        breaker.break_now();
        let calls = poll_run(
            shown,
            20 * MS,
            |_| {
                open_new(
                    &engine(),
                    &Transforms::default(),
                    &path,
                    &current,
                    true,
                    &no_waker(),
                )
            },
            |newest, events| {
                let deadline = Instant::now() + Duration::from_secs(30);
                while newest.take().is_none() {
                    assert!(Instant::now() < deadline, "never reloaded");
                    let other = event(EventKind::Any, &["/d/b.pdf"]);
                    events.send(Ok(other)).unwrap();
                    std::thread::sleep(MS);
                }
            },
        );
        assert_eq!(calls, 1);
    }

    #[test]
    fn a_readable_shown_version_is_not_polled() {
        let calls = poll_run(
            PdfBytes::from(b"one".to_vec()),
            MS,
            |_| None,
            |_, _| {
                std::thread::sleep(50 * MS);
            },
        );
        assert_eq!(calls, 0);
    }

    fn event(kind: EventKind, paths: &[&str]) -> Event {
        paths
            .iter()
            .fold(Event::new(kind), |e, p| e.add_path(p.into()))
    }

    #[test]
    fn a_write_to_the_file_concerns_it() {
        use notify::event::{DataChange, ModifyKind};
        let name = OsStr::new("a.pdf");
        let write = EventKind::Modify(ModifyKind::Data(DataChange::Any));
        assert!(concerns(&event(write, &["/d/a.pdf"]), name));
        assert!(!concerns(&event(write, &["/d/b.pdf"]), name));
        let read = EventKind::Access(AccessKind::Close(AccessMode::Read));
        assert!(!concerns(&event(read, &["/d/a.pdf"]), name));
    }

    /// When the watcher's queue overflows, the events lost are reported as
    /// one rescan event naming no file: any of them may have been a write.
    #[test]
    fn a_rescan_concerns_the_file() {
        let rescan = Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan);
        assert!(concerns(&rescan, OsStr::new("a.pdf")));
    }

    /// Sets the file's time to long ago, as for a document not just
    /// written, and gives its stamp.
    fn aged(path: &Path) -> FileStamp {
        let long_ago = SystemTime::now() - Duration::from_secs(3600);
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
        FileStamp::of(path).unwrap()
    }

    /// A stamp of a file `len` long, written at `modified`, taken at
    /// `taken`.
    fn stamp(len: u64, modified: SystemTime, taken: SystemTime) -> FileStamp {
        FileStamp {
            len,
            modified: Some(modified),
            #[cfg(unix)]
            dev: 1,
            #[cfg(unix)]
            ino: 2,
            taken,
        }
    }

    /// Reading the document and setting up the watch can take longer than
    /// the coarse clock's tick: a file written just before the first
    /// stamp may have been written again unseen, however long ago the
    /// second stamp is.
    #[test]
    fn a_file_written_just_before_the_first_stamp_may_have_changed() {
        let written = SystemTime::now() - Duration::from_secs(60);
        let first = stamp(4, written, written + Duration::from_secs(1));
        let now = written + Duration::from_secs(11);
        let second = stamp(4, written, now);
        assert!(may_have_changed(Some(first), Some(second)));
    }

    #[test]
    fn an_unchanged_old_file_may_not_have_changed() {
        let now = SystemTime::now();
        let old = stamp(4, now - Duration::from_secs(60), now);
        assert!(!may_have_changed(Some(old), Some(old)));
    }

    #[test]
    fn a_changed_stamp_may_have_changed() {
        let now = SystemTime::now();
        let old = stamp(4, now - Duration::from_secs(60), now);
        let longer = stamp(5, now - Duration::from_secs(60), now);
        assert!(may_have_changed(Some(old), Some(longer)));
        let newer = stamp(4, now - Duration::from_secs(30), now);
        assert!(may_have_changed(Some(old), Some(newer)));
        #[cfg(unix)]
        assert!(may_have_changed(
            Some(old),
            Some(FileStamp { ino: 3, ..old })
        ));
    }

    /// A file system with a coarse clock (FAT keeps 2 s) may give a write
    /// just after the read the same time: a file written just now is read.
    #[test]
    fn a_file_written_just_now_may_have_changed() {
        let now = SystemTime::now();
        let recent = stamp(4, now - Duration::from_millis(1500), now);
        assert!(may_have_changed(Some(recent), Some(recent)));
        let ahead = stamp(4, now + Duration::from_secs(60), now);
        assert!(may_have_changed(Some(ahead), Some(ahead)));
    }

    #[test]
    fn a_file_not_looked_at_may_have_changed() {
        let now = SystemTime::now();
        let old = stamp(4, now - Duration::from_secs(60), now);
        assert!(may_have_changed(None, Some(old)));
        assert!(may_have_changed(Some(old), None));
    }

    /// An unchanged file, written long ago, is not read when watching
    /// starts: a document is read once on opening, not twice.
    #[test]
    fn watcher_does_not_read_an_unchanged_old_file() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"one").unwrap();
        let before = aged(&path);
        let watcher = Watcher::start(
            &path,
            DocKey::new(b"one", &path),
            PdfBytes::from(b"one".to_vec()),
            Some(before),
            engine(),
            Transforms::default(),
            no_waker(),
        )
        .unwrap();
        assert!(!watcher.changed);
    }

    /// A write after the document was read but before the watcher started
    /// gives no event: a changed stamp has the file read when watching
    /// starts.
    #[test]
    fn watcher_reloads_a_change_made_before_it_started() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"one").unwrap();
        let before = aged(&path);
        fs::write(&path, b"two!").unwrap();
        aged(&path);
        let watcher = Watcher::start(
            &path,
            DocKey::new(b"one", &path),
            PdfBytes::from(b"one".to_vec()),
            Some(before),
            engine(),
            Transforms::default(),
            no_waker(),
        )
        .unwrap();
        let reload = next_reload(&watcher, Duration::from_secs(30)).expect("missed change");
        assert_eq!(reload.info.page_sizes.len(), 4);
    }

    /// The next reload from `watcher` within `limit`.
    fn next_reload(watcher: &Watcher, limit: Duration) -> Option<Reload> {
        let deadline = Instant::now() + limit;
        while Instant::now() < deadline {
            if let Some(reload) = watcher.try_recv() {
                return Some(reload);
            }
            std::thread::sleep(10 * MS);
        }
        None
    }

    fn write_by_rename(path: &Path, bytes: &[u8]) {
        let temp = path.with_extension("tmp");
        fs::write(&temp, bytes).unwrap();
        fs::rename(&temp, path).unwrap();
    }

    #[test]
    fn watcher_follows_rename_over_and_recreate() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"one").unwrap();
        let before = aged(&path);
        let watcher = Watcher::start(
            &path,
            DocKey::new(b"one", &path),
            PdfBytes::from(b"one".to_vec()),
            Some(before),
            engine(),
            Transforms::default(),
            no_waker(),
        )
        .unwrap();
        // The unchanged file is not read when watching starts.
        assert!(!watcher.changed);

        write_by_rename(&path, b"two!");
        let reload = next_reload(&watcher, Duration::from_secs(30)).expect("rename over");
        assert_eq!(reload.info.page_sizes.len(), 4);
        assert!(next_reload(&watcher, 500 * MS).is_none(), "reloaded twice");

        fs::remove_file(&path).unwrap();
        assert!(
            next_reload(&watcher, 500 * MS).is_none(),
            "reloaded a missing file"
        );
        fs::write(&path, b"three").unwrap();
        let reload = next_reload(&watcher, Duration::from_secs(30)).expect("recreated");
        assert_eq!(reload.info.page_sizes.len(), 5);
    }
}
