//! Follows the document's file: when it changes on disk, the new version is
//! opened in the background and handed to the app.

use std::ffi::OsStr;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use noido_engine::{EngineError, PdfBytes, PdfEngine};
use noido_render::{DocumentInfo, Linker, Renderer, TextSearcher, Thumbnailer, Transforms};
use noido_state::{DocKey, Finder, Moved};
use notify::event::{AccessKind, AccessMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode};

use crate::load::{doc_key, load_document};

/// How long the file must stay unchanged before it is read: LaTeX tools
/// write the file in several steps.
pub const QUIET: Duration = Duration::from_millis(300);

/// How often the shown bytes and the file's stamp are looked at, and a file
/// that broke tried again: file events don't come for what another computer
/// writes on a network share, nor when the share comes back.
const POLL: Duration = Duration::from_secs(3);

/// Wakes the UI.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// The document's file as it is now, opened and ready to show.
pub struct Reload {
    pub version: Version,
    pub key: DocKey,
    /// What is kept for the document, if it is another that was moved here.
    pub moved: Option<Moved>,
}

impl Reload {
    /// This one in place of `unshown`, which the window never showed: if that
    /// was another document that was moved here, so is this.
    pub fn in_place_of(mut self, unshown: Option<Reload>) -> Self {
        self.moved = self.moved.or_else(|| unshown?.moved);
        self
    }
}

/// The document opened, with the threads that read it: another file's
/// contents, or the same laid out anew.
pub struct Version {
    pub renderer: Renderer,
    pub thumbnailer: Thumbnailer,
    /// Renders the sidebar's thumbnails.
    pub sidebar: Renderer,
    pub searcher: TextSearcher,
    pub linker: Linker,
    pub info: DocumentInfo,
    /// What it was opened with.
    pub engine: Arc<dyn PdfEngine>,
    /// The file's contents, for reading its properties.
    pub bytes: PdfBytes,
}

impl Version {
    /// Opens `bytes` with `engine` and starts the threads that read them.
    /// The renderer comes first: the others have nothing to do for bytes that
    /// can't be opened.
    pub fn start(
        engine: &Arc<dyn PdfEngine>,
        transforms: &Transforms,
        bytes: PdfBytes,
        waker: &Waker,
    ) -> Result<Self, EngineError> {
        let engine = || engine.clone();
        let read = || bytes.clone();
        let turned = || transforms.clone();
        let wake = || -> Box<dyn Fn() + Send> {
            let waker = waker.clone();
            Box::new(move || waker())
        };
        let (renderer, info) = Renderer::start(engine(), read(), turned(), wake())?;
        Ok(Self {
            renderer,
            thumbnailer: Thumbnailer::start(engine(), read(), turned(), wake()),
            sidebar: Renderer::start_background(engine(), read(), turned(), wake()),
            searcher: TextSearcher::start(engine(), read(), turned(), wake()),
            linker: Linker::start(engine(), read(), turned(), wake()),
            info,
            engine: engine(),
            bytes,
        })
    }
}

/// The newest version not shown yet. A newer one replaces it, so versions
/// don't pile up while the window is hidden and the app isn't taking them.
#[derive(Clone, Default)]
pub struct Newest(Arc<Mutex<Option<Reload>>>);

impl Newest {
    pub fn put(&self, reload: Reload) {
        // The older version, and its threads, go.
        let mut newest = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *newest = Some(reload.in_place_of(newest.take()));
    }

    /// Whether the app has taken all there was.
    fn is_taken(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).is_none()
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

/// Why a file gave no new version to show.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum NoReload {
    /// Its key is the shown version's.
    Same,
    /// It was read, and is no document that can be shown.
    Refused,
    /// It couldn't be read: missing, locked, or its share is away.
    Unread,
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
) -> Result<Reload, NoReload> {
    let bytes = load_document(path).map_err(|_| NoReload::Unread)?;
    let key = doc_key(&bytes, path);
    if !force && key.hex() == current.hex() {
        return Err(NoReload::Same);
    }
    let version = open_bytes(engine, transforms, bytes, waker)?;
    Ok(Reload {
        version,
        key,
        moved: None,
    })
}

/// Opens `bytes` with `engine` and starts the threads that read them.
pub fn open_bytes(
    engine: &Arc<dyn PdfEngine>,
    transforms: &Transforms,
    bytes: PdfBytes,
    waker: &Waker,
) -> Result<Version, NoReload> {
    Version::start(engine, transforms, bytes.clone(), waker).map_err(|_| match bytes.readable() {
        true => NoReload::Refused,
        false => NoReload::Unread,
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
    /// Whether the file was written since `other`, by its length and its
    /// time. Not by its inode: some shares make those up anew.
    fn written_since(&self, other: &FileStamp) -> bool {
        (self.len, self.modified) != (other.len, other.modified)
    }

    /// Whether the file had just been written: another write may have given
    /// it the same time since. A time ahead of the stamp is a clock off, and
    /// would stay so for long.
    fn just_written(&self) -> bool {
        self.modified
            .and_then(|m| self.taken.duration_since(m).ok())
            .is_some_and(|age| age < JUST_WRITTEN)
    }

    /// The stamp of the file at `path`, following links; `None` if it
    /// cannot be looked at.
    #[allow(
        clippy::disallowed_methods,
        reason = "on the thread of the watcher, or that loads the document"
    )]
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

/// Takes the events of a watched folder.
type OnEvent = Box<dyn Fn(notify::Result<Event>) + Send>;

/// Watches `folder`, not what is in its folders, telling `on_event`.
fn watch_folder(folder: &Path, on_event: OnEvent) -> notify::Result<RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(on_event)?;
    notify::Watcher::watch(&mut watcher, folder, RecursiveMode::NonRecursive)?;
    Ok(watcher)
}

/// Watches the document's file; dropping it stops watching, and waits for
/// nothing.
pub struct Watcher {
    /// Where the watched folder's events go: the thread ends, and takes the
    /// watch down, when this is gone. `None` for a fake.
    _events: Option<Arc<mpsc::Sender<notify::Result<Event>>>>,
    newest: Newest,
    /// What new versions are opened with.
    engine: Arc<Mutex<Arc<dyn PdfEngine>>>,
    /// Whether the file was to be read when watching started, once it has.
    #[cfg(test)]
    changed: Receiver<bool>,
    /// The folder watched.
    #[cfg(test)]
    pub dir: std::path::PathBuf,
}

impl Watcher {
    /// Watches `path`, a real path, whose shown version is `current`, read from the file
    /// as stamped `before`. New versions are opened with `engine`, shown
    /// with the reader's `transforms`; `finder` says whether one is another
    /// document that was moved here, and `waker` is called when it is ready.
    /// This asks nothing of the file system: the watch is set up on a thread.
    /// If that fails, the thread says so, and only looks at the file every
    /// [`POLL`].
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        path: &Path,
        current: DocKey,
        shown: PdfBytes,
        before: Option<FileStamp>,
        engine: Arc<dyn PdfEngine>,
        transforms: Transforms,
        finder: Option<Finder>,
        waker: Waker,
    ) -> Result<Watcher, String> {
        Self::start_with(
            path,
            current,
            shown,
            before,
            engine,
            transforms,
            finder,
            waker,
            POLL,
            watch_folder,
        )
    }

    /// [`start`](Self::start), looking at the file every `poll`, with `set_up`
    /// watching the folder it is given and handing the events on for as long as
    /// what it returns is there.
    #[allow(clippy::too_many_arguments)]
    fn start_with<W>(
        path: &Path,
        current: DocKey,
        shown: PdfBytes,
        before: Option<FileStamp>,
        engine: Arc<dyn PdfEngine>,
        transforms: Transforms,
        finder: Option<Finder>,
        waker: Waker,
        poll: Duration,
        set_up: impl FnOnce(&Path, OnEvent) -> notify::Result<W> + Send + 'static,
    ) -> Result<Watcher, String> {
        let engine = Arc::new(Mutex::new(engine));
        let opened_with = engine.clone();
        let path = path.to_owned();
        let (dir, name) = match (path.parent(), path.file_name()) {
            (Some(dir), Some(name)) => (dir.to_path_buf(), name.to_owned()),
            _ => return Err("not a file".into()),
        };
        let (events_tx, events) = mpsc::channel();
        // The watcher has it, so that the thread ends when that goes, though
        // the watch is the thread's.
        let events_tx = Arc::new(events_tx);
        let to_thread = Arc::downgrade(&events_tx);
        let on_event: OnEvent = Box::new(move |event| {
            if let Some(events) = to_thread.upgrade() {
                let _ = events.send(event);
            }
        });
        #[cfg(test)]
        let (changed_tx, changed_rx) = mpsc::channel();
        #[cfg(test)]
        let folder = dir.clone();
        let newest = Newest::default();
        let shared = Arc::downgrade(&newest.0);
        let concerns = move |event: &Event| concerns(event, &name);
        thread::Builder::new()
            .name("noido-watch".into())
            .spawn(move || {
                // Here, since a share can take its time over it. The
                // directory, since many tools replace the file by renaming
                // a new one over it.
                // Without a watch, as when the share is away, the poll alone
                // follows the file: a watch would only tell sooner.
                let _watch = set_up(&dir, on_event)
                    .inspect_err(|e| eprintln!("noido: cannot watch {}: {e}", path.display()))
                    .ok();
                // Watched from here on: a write since the read either shows
                // in the stamp now or gives an event.
                let changed = may_have_changed(before, FileStamp::of(&path));
                #[cfg(test)]
                let _ = changed_tx.send(changed);
                let open = |current: &DocKey, force| {
                    // Not locked while it opens, which can take long.
                    let engine = lock(&opened_with).clone();
                    let mut new = open_new(&engine, &transforms, &path, current, force, &waker)?;
                    if new.key.hex() != current.hex() {
                        new.moved = finder.as_ref().and_then(|f| f.moved_here(&new.key));
                    }
                    Ok(new)
                };
                let look = || FileStamp::of(&path);
                run(
                    current, shown, changed, before, poll, look, open, &waker, &events, &shared,
                    concerns,
                );
            })
            .map_err(|e| e.to_string())?;
        Ok(Watcher {
            _events: Some(events_tx),
            newest,
            engine,
            #[cfg(test)]
            changed: changed_rx,
            #[cfg(test)]
            dir: folder,
        })
    }

    /// Opens new versions with `engine` from now on.
    pub fn set_engine(&self, engine: Arc<dyn PdfEngine>) {
        *lock(&self.engine) = engine;
    }

    /// What new versions are opened with.
    #[cfg(test)]
    pub fn engine(&self) -> Arc<dyn PdfEngine> {
        lock(&self.engine).clone()
    }

    /// Whether the file was to be read when watching started: asked once.
    #[cfg(test)]
    fn changed(&self) -> bool {
        let changed = self.changed.recv_timeout(Duration::from_secs(30));
        changed.expect("not watching")
    }

    pub fn try_recv(&self) -> Option<Reload> {
        self.newest.take()
    }

    /// A watcher that hands over what is sent to it, for tests.
    #[cfg(test)]
    pub fn fake() -> (Newest, Watcher) {
        let newest = Newest::default();
        let watcher = Watcher {
            _events: None,
            newest: newest.clone(),
            engine: Arc::new(Mutex::new(Arc::new(noido_session::AnyEngine::default()))),
            changed: mpsc::channel().1,
            dir: std::path::PathBuf::new(),
        };
        (newest, watcher)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The watching thread: ends when the watcher or the app goes away. With
/// `changed`, the file may have changed before it was watched, and is read
/// once to begin with. `shown` is the shown version's bytes, read from the
/// file as stamped `before`; `look` stamps the file.
#[allow(clippy::too_many_arguments)]
fn run(
    mut current: DocKey,
    mut shown: PdfBytes,
    changed: bool,
    before: Option<FileStamp>,
    poll: Duration,
    look: impl Fn() -> Option<FileStamp>,
    open: impl Fn(&DocKey, bool) -> Result<Reload, NoReload>,
    waker: &Waker,
    events: &Receiver<notify::Result<Event>>,
    newest: &Weak<Mutex<Option<Reload>>>,
    concerns: impl Fn(&Event) -> bool,
) {
    let mut debounce = Debounce::new(QUIET);
    let mut shown_as = before;
    // What the app took last: `current` is that only once it is taken.
    let mut taken = current.hex();
    // As the file was last tried, whether it opened or not.
    let mut tried = before;
    // A change found by the poll, until the next one finds it the same: no
    // event says when another computer is done writing, and half a file can
    // open.
    let mut found: Option<FileStamp> = None;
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
            // Not with a read due already, which this would put off.
            if debounce.wait(now).is_none() {
                let last = found.take();
                found = look().filter(|stamp| {
                    tried.is_none_or(|tried| stamp.written_since(&tried) || tried.just_written())
                });
                if matches!((found, last), (Some(f), Some(l)) if !f.written_since(&l)) {
                    debounce.event(now);
                }
            }
        }
        // The shown bytes break with no event, so they are looked at every
        // `poll`; while broken the file is tried then, and reloaded even if
        // unchanged, since the broken mapping has to go.
        let broken = !shown.readable();
        if !(debounce.fire(now) || polled && broken) {
            continue;
        }
        // Before the read: see `FileStamp`. A written file is reloaded even
        // if its key is the same: a sampled one doesn't see every change.
        let stamp = look();
        let written = matches!((stamp, shown_as), (Some(s), Some(b)) if s.written_since(&b));
        let opened = open(&current, broken || written);
        // What couldn't be read is tried again at a later poll.
        if !matches!(opened, Err(NoReload::Unread)) {
            tried = stamp.or(tried);
        }
        if matches!(opened, Err(NoReload::Same)) {
            shown_as = shown_as.or(stamp);
        }
        if let Ok(reload) = opened {
            shown_as = stamp;
            // The app has gone.
            let Some(newest) = newest.upgrade().map(Newest) else {
                return;
            };
            if newest.is_taken() {
                taken = current.hex();
            }
            current = reload.key.clone();
            shown = reload.version.bytes.clone();
            if current.hex() == taken {
                // Nothing was moved here after all.
                newest.take();
            }
            newest.put(reload);
            waker();
        }
    }
}

/// Whether `event` may have changed the file named `name`.
pub fn concerns(event: &Event, name: &OsStr) -> bool {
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
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
        assert_eq!(
            open_new(
                &engine(),
                &Transforms::default(),
                &path,
                &current,
                false,
                &no_waker()
            )
            .err(),
            Some(NoReload::Same)
        );
    }

    #[test]
    fn missing_file_is_not_a_reload() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        let current = DocKey::new(b"four", &path);
        assert_eq!(
            open_new(
                &engine(),
                &Transforms::default(),
                &path,
                &current,
                false,
                &no_waker()
            )
            .err(),
            Some(NoReload::Unread)
        );
    }

    #[test]
    fn unopenable_file_is_not_a_reload() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"bad pdf").unwrap();
        let current = DocKey::new(b"four", &path);
        assert_eq!(
            open_new(
                &engine(),
                &Transforms::default(),
                &path,
                &current,
                false,
                &no_waker()
            )
            .err(),
            Some(NoReload::Refused)
        );
    }

    /// An image is no version of its own: it is read again with the next
    /// one of the markdown file.
    #[test]
    fn a_new_version_shows_the_images_as_they_are_now() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.md");
        let image = dir.path().join("a.bmp");
        // A BMP's header and no rows: enough for its size.
        let bmp = |width: i32, height: i32| {
            let mut data = b"BM".to_vec();
            for n in [54, 0, 54, 40, width, height, 1 | 24 << 16, 0, 0, 0, 0, 0, 0] {
                data.extend(i32::to_le_bytes(n));
            }
            data
        };
        let engine: Arc<dyn PdfEngine> = Arc::new(noido_session::AnyEngine::new(
            path.parent().map(Path::to_owned),
            &noido_core::Typography::pocketbook(),
        ));
        let version = |source: &str, current: &DocKey| {
            fs::write(&path, source).unwrap();
            open_new(
                &engine,
                &Transforms::default(),
                &path,
                current,
                false,
                &no_waker(),
            )
        };
        let text = "![alt](a.bmp)\n\n".repeat(20);
        fs::write(&image, bmp(40, 20)).unwrap();
        let first = version(&text, &DocKey::new(b"", &path)).unwrap();
        fs::write(&image, bmp(40, 400)).unwrap();
        assert_eq!(version(&text, &first.key).err(), Some(NoReload::Same));
        let second = version(&format!("{text}More.\n"), &first.key).unwrap();
        assert!(second.version.info.page_sizes.len() > first.version.info.page_sizes.len());
        assert_ne!(
            second.version.info.layout_key,
            first.version.info.layout_key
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
        assert_eq!(newest.take().unwrap().version.info.page_sizes.len(), 6);
        assert!(newest.take().is_none());
    }

    /// A file cut short can open with no pages at all.
    #[test]
    fn document_without_pages_is_not_a_reload() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"none yet").unwrap();
        let current = DocKey::new(b"four", &path);
        assert_eq!(
            open_new(
                &engine(),
                &Transforms::default(),
                &path,
                &current,
                false,
                &no_waker()
            )
            .err(),
            Some(NoReload::Refused)
        );
    }

    #[test]
    fn a_file_that_cannot_be_opened_starts_no_other_threads() {
        /// Counts how often it is asked to open a file.
        struct Counting(Arc<AtomicUsize>);

        impl PdfEngine for Counting {
            fn open(&self, bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
                self.0.fetch_add(1, Ordering::SeqCst);
                ByteEngine.open(bytes)
            }
        }

        let opened = Arc::new(AtomicUsize::new(0));
        let engine: Arc<dyn PdfEngine> = Arc::new(Counting(opened.clone()));
        let bytes = PdfBytes::from(b"bad pdf".to_vec());
        let version = Version::start(&engine, &Transforms::default(), bytes, &no_waker());
        assert!(version.is_err());
        // Each thread has the engine until it is done.
        wait_for(|| Arc::strong_count(&engine) == 1);
        assert_eq!(opened.load(Ordering::SeqCst), 1, "the renderer alone");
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
        assert!(open_new(&engine(), &transforms, &path, &current, false, &no_waker()).is_err());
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
        assert_eq!(reload.version.info.engine_sizes.len(), 7);
        assert!(reload.version.info.transforms.scale_to_fit());
        // The big first page is fitted in the reload's transforms...
        assert_eq!(reload.version.info.transforms.get(0).scale, 0.5);
        assert_eq!(reload.version.info.page_sizes[0].width, 100.0);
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
        assert_eq!(reload.version.info.page_sizes.len(), 7);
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
        assert!(open(true).is_ok());
        assert_eq!(open(false).err(), Some(NoReload::Same));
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
        let old = long_ago(4);
        let answer = move |n: usize, force: bool| {
            assert!(force);
            answer(n).ok_or(NoReload::Refused)
        };
        stamped_run(shown, poll, Some(old), move || Some(old), answer, until)
    }

    /// The stamp of a file `len` long, written long ago.
    fn long_ago(len: u64) -> FileStamp {
        let now = SystemTime::now();
        stamp(len, now - Duration::from_secs(3600), now)
    }

    /// [`poll_run`], the shown version being read from the file as stamped
    /// `before`, and the file looking as `look` says; `answer` is told
    /// whether to open it even if its key is the same.
    fn stamped_run(
        shown: PdfBytes,
        poll: Duration,
        before: Option<FileStamp>,
        look: impl Fn() -> Option<FileStamp> + Send,
        answer: impl Fn(usize, bool) -> Result<Reload, NoReload> + Send,
        until: impl FnOnce(&Newest, &mpsc::Sender<notify::Result<Event>>),
    ) -> usize {
        let calls = AtomicUsize::new(0);
        let newest = Newest::default();
        let (events_tx, events) = mpsc::channel();
        let weak = Arc::downgrade(&newest.0);
        let (calls_ref, weak_ref) = (&calls, &weak);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let open = |_: &DocKey, force: bool| {
                    answer(calls_ref.fetch_add(1, Ordering::SeqCst) + 1, force)
                };
                let current = DocKey::new(b"one", Path::new("a.pdf"));
                run(
                    current,
                    shown,
                    false,
                    before,
                    poll,
                    look,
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
            |newest, _| assert!(wait_for_reload(newest).version.bytes.readable()),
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
                .ok()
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
                .ok()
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

    /// Opens a file holding "one", the shown version's content.
    fn open_one(force: bool) -> Result<Reload, NoReload> {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"one").unwrap();
        let current = DocKey::new(b"one", &path);
        let transforms = Transforms::default();
        open_new(&engine(), &transforms, &path, &current, force, &no_waker())
    }

    /// Waits for `done` (30 s guard).
    fn wait_for(done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done() {
            assert!(Instant::now() < deadline, "never came");
            std::thread::sleep(MS);
        }
    }

    /// Room for a read that should not come.
    const ROOM: Duration = Duration::from_millis(400);

    /// `stamp`, written half an hour later.
    fn half_an_hour_on(stamp: FileStamp) -> FileStamp {
        let modified = stamp.modified.map(|m| m + Duration::from_secs(1800));
        FileStamp { modified, ..stamp }
    }

    /// No event comes for a change made from another computer on a share,
    /// and a sampled key doesn't see every change. Once shown, the version
    /// is judged by its key again.
    #[test]
    fn a_changed_stamp_is_a_reload_even_with_the_same_key() {
        for with_event in [false, true] {
            let old = long_ago(3);
            let file = Mutex::new(old);
            let forced = Mutex::new(Vec::new());
            let poll = if with_event { 30_000 * MS } else { MS };
            stamped_run(
                PdfBytes::from(b"one".to_vec()),
                poll,
                Some(old),
                || Some(*file.lock().unwrap()),
                |_, force| {
                    forced.lock().unwrap().push(force);
                    open_one(force)
                },
                |newest, events| {
                    let write = || Ok(event(EventKind::Any, &["/d/a.pdf"]));
                    std::thread::sleep(50 * MS);
                    assert!(forced.lock().unwrap().is_empty(), "read unchanged");
                    *file.lock().unwrap() = half_an_hour_on(old);
                    if with_event {
                        events.send(write()).unwrap();
                    }
                    wait_for_reload(newest);
                    events.send(write()).unwrap();
                    wait_for(|| forced.lock().unwrap().len() == 2);
                    std::thread::sleep(ROOM);
                    assert!(newest.take().is_none(), "reloaded again");
                },
            );
            assert_eq!(*forced.lock().unwrap(), [true, false]);
        }
    }

    /// The file couldn't be looked at when the shown version was read: the
    /// first look that finds the same key stands in.
    #[test]
    fn a_shown_version_without_a_stamp_gets_one() {
        let old = long_ago(3);
        let file = Mutex::new(old);
        let forced = Mutex::new(Vec::new());
        stamped_run(
            PdfBytes::from(b"one".to_vec()),
            MS,
            None,
            || Some(*file.lock().unwrap()),
            |_, force| {
                forced.lock().unwrap().push(force);
                open_one(force)
            },
            |newest, _| {
                wait_for(|| forced.lock().unwrap().len() == 1);
                *file.lock().unwrap() = half_an_hour_on(old);
                wait_for_reload(newest);
            },
        );
        assert_eq!(*forced.lock().unwrap(), [false, true]);
    }

    /// Tried once for each change, not at every poll: a build that failed
    /// can leave a file that doesn't open. The shown version stays.
    #[test]
    fn a_changed_file_that_does_not_open_is_tried_once() {
        let old = long_ago(3);
        let tries = AtomicUsize::new(0);
        stamped_run(
            PdfBytes::from(b"one".to_vec()),
            MS,
            Some(old),
            move || Some(half_an_hour_on(old)),
            |n, _| {
                tries.store(n, Ordering::SeqCst);
                Err(NoReload::Refused)
            },
            |_, _| {
                wait_for(|| tries.load(Ordering::SeqCst) == 1);
                std::thread::sleep(ROOM);
            },
        );
        assert_eq!(tries.into_inner(), 1);
    }

    /// Locked by the program that wrote it, or on a share that is away for
    /// a moment.
    #[test]
    fn a_changed_file_that_cannot_be_read_is_tried_again() {
        let old = long_ago(3);
        stamped_run(
            PdfBytes::from(b"one".to_vec()),
            MS,
            Some(old),
            move || Some(half_an_hour_on(old)),
            |n, force| match n {
                1 => Err(NoReload::Unread),
                _ => open_one(force),
            },
            |newest, _| {
                wait_for_reload(newest);
            },
        );
    }

    /// Another computer copies a new version over the file, for as long as
    /// that takes: half of one can open, with pages missing, and what the
    /// reader has on those would be lost.
    #[test]
    fn a_file_still_growing_is_not_read() {
        let old = long_ago(3);
        let (looks, whole) = (AtomicUsize::new(4), AtomicBool::new(false));
        let read_whole = Mutex::new(Vec::new());
        stamped_run(
            PdfBytes::from(b"one".to_vec()),
            20 * MS,
            Some(old),
            || {
                if !whole.load(Ordering::SeqCst) {
                    looks.fetch_add(1, Ordering::SeqCst);
                }
                let len = looks.load(Ordering::SeqCst) as u64;
                Some(FileStamp { len, ..old })
            },
            |_, force| {
                let whole = whole.load(Ordering::SeqCst);
                read_whole.lock().unwrap().push(whole);
                open_one(force)
            },
            |newest, _| {
                std::thread::sleep(QUIET + ROOM);
                whole.store(true, Ordering::SeqCst);
                wait_for_reload(newest);
            },
        );
        assert_eq!(*read_whole.lock().unwrap(), [true]);
    }

    /// A share with a coarse clock gives a write just after the look the
    /// same time: a file written just then is read once more.
    #[test]
    fn a_file_seen_just_written_is_read_once_more() {
        let now = SystemTime::now();
        let new = stamp(3, now, now);
        let reads = AtomicUsize::new(0);
        stamped_run(
            PdfBytes::from(b"one".to_vec()),
            MS,
            Some(long_ago(3)),
            || {
                let later = now + 3 * JUST_WRITTEN;
                let taken = [now, later][reads.load(Ordering::SeqCst).min(1)];
                Some(FileStamp { taken, ..new })
            },
            |n, _| {
                reads.store(n, Ordering::SeqCst);
                Err(NoReload::Refused)
            },
            |_, _| {
                wait_for(|| reads.load(Ordering::SeqCst) == 2);
                std::thread::sleep(ROOM);
            },
        );
        assert_eq!(reads.into_inner(), 2);
    }

    #[test]
    fn a_missing_file_is_not_tried_at_the_poll() {
        let calls = stamped_run(
            PdfBytes::from(b"one".to_vec()),
            MS,
            Some(long_ago(3)),
            || None,
            |_, _| Err(NoReload::Unread),
            |_, _| std::thread::sleep(QUIET + 100 * MS),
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
            None,
            no_waker(),
        )
        .unwrap();
        assert!(!watcher.changed());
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
            None,
            no_waker(),
        )
        .unwrap();
        let reload = next_reload(&watcher, Duration::from_secs(30)).expect("missed change");
        assert_eq!(reload.version.info.page_sizes.len(), 4);
    }

    /// A watch that can't be set up until the test says so, as on a share
    /// that doesn't answer, and which gives no events.
    struct Hung {
        begun: mpsc::Receiver<()>,
        go_on: mpsc::Sender<()>,
        taken_down: mpsc::Receiver<()>,
    }

    /// Tells that the watch is taken down. Until then it has what it tells of
    /// events, as a real one does.
    struct Watch(mpsc::Sender<()>, #[expect(dead_code)] OnEvent);

    impl Drop for Watch {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }

    const GUARD: Duration = Duration::from_secs(30);

    /// A watcher of `path`, whose shown version is "one", as stamped
    /// `before`, with its watch still being set up.
    fn hung_watcher(path: &Path, before: FileStamp) -> (Watcher, Hung) {
        let (begun_tx, begun) = mpsc::channel();
        let (go_on, went_on) = mpsc::channel();
        let (down_tx, taken_down) = mpsc::channel();
        let watcher = Watcher::start_with(
            path,
            DocKey::new(b"one", path),
            PdfBytes::from(b"one".to_vec()),
            Some(before),
            engine(),
            Transforms::default(),
            None,
            no_waker(),
            POLL,
            move |_, on_event| {
                let _ = begun_tx.send(());
                went_on.recv_timeout(GUARD).expect("waited for the watch");
                Ok(Watch(down_tx, on_event))
            },
        );
        let hung = Hung {
            begun,
            go_on,
            taken_down,
        };
        (watcher.unwrap(), hung)
    }

    /// The document shows without the watch, and what is written until that
    /// is there gives no event, but is not missed.
    #[test]
    fn a_change_made_while_the_watch_is_set_up_is_reloaded() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"one").unwrap();
        let (watcher, hung) = hung_watcher(&path, aged(&path));
        hung.begun.recv_timeout(GUARD).unwrap();
        fs::write(&path, b"two!").unwrap();
        aged(&path);
        assert!(watcher.try_recv().is_none());
        hung.go_on.send(()).unwrap();
        assert!(watcher.changed(), "left to the poll");
        let reload = next_reload(&watcher, GUARD).expect("missed change");
        assert_eq!(reload.version.info.page_sizes.len(), 4);
    }

    #[test]
    fn a_window_closes_without_its_watch_which_is_taken_down_later() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"one").unwrap();
        for hangs in [true, false] {
            let (watcher, hung) = hung_watcher(&path, aged(&path));
            hung.begun.recv_timeout(GUARD).unwrap();
            if hangs {
                drop(watcher);
                // Nobody would take this if the drop had waited in vain.
                hung.go_on.send(()).expect("waited for the watch");
            } else {
                hung.go_on.send(()).unwrap();
                assert!(!watcher.changed());
                assert!(hung.taken_down.try_recv().is_err());
                drop(watcher);
            }
            let down = hung.taken_down.recv_timeout(GUARD);
            down.expect("still watched, though closed");
        }
    }

    /// A watcher of `path` whose folder can't be watched, and which looks at
    /// it every millisecond. The shown version is `shown`, as stamped
    /// `before`.
    fn unwatched(
        path: &Path,
        shown: PdfBytes,
        before: FileStamp,
        engine: Arc<dyn PdfEngine>,
        waker: Waker,
    ) -> Watcher {
        let fails = |_: &Path, _| Err::<(), _>(notify::Error::generic("no such folder"));
        Watcher::start_with(
            path,
            DocKey::new(b"one", path),
            shown,
            Some(before),
            engine,
            Transforms::default(),
            None,
            waker,
            MS,
            fails,
        )
        .unwrap()
    }

    /// The document is opened as its share goes away: the folder isn't there
    /// to be watched, nor the file to be read, until the share is back.
    #[test]
    fn a_file_that_cannot_be_watched_is_reloaded_when_it_is_back() {
        let dir = tempfile::TempDir::new().unwrap();
        let share = dir.path().join("share");
        let away = dir.path().join("away");
        let path = share.join("a.pdf");
        fs::create_dir(&share).unwrap();
        fs::write(&path, b"one").unwrap();
        let before = aged(&path);
        fs::rename(&share, &away).unwrap();
        let (shown, breaker) = PdfBytes::breakable(b"one".to_vec());
        breaker.break_now();
        let watcher = unwatched(&path, shown, before, engine(), no_waker());
        assert!(watcher.changed(), "looked at before it was away");
        assert!(watcher.try_recv().is_none());
        fs::rename(&away, &share).unwrap();
        let reload = next_reload(&watcher, GUARD).expect("not reloaded");
        assert!(reload.version.bytes.readable());
        assert_eq!(reload.version.info.page_sizes.len(), 3);
    }

    /// What is written to it later gives no event either.
    #[test]
    fn a_file_that_cannot_be_watched_is_reloaded_when_it_is_written() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"one").unwrap();
        let before = aged(&path);
        let woken = Arc::new(AtomicUsize::new(0));
        let waker: Waker = {
            let woken = woken.clone();
            Arc::new(move || {
                woken.fetch_add(1, Ordering::SeqCst);
            })
        };
        let shown = PdfBytes::from(b"one".to_vec());
        let watcher = unwatched(&path, shown, before, engine(), waker);
        assert!(!watcher.changed());
        // Room for looks, which find the file as it was.
        std::thread::sleep(50 * MS);
        assert!(watcher.try_recv().is_none());
        assert_eq!(woken.load(Ordering::SeqCst), 0, "woke an idle window");
        // At once: a look between a write and its time would see two.
        let new = dir.path().join("new");
        fs::write(&new, b"two!").unwrap();
        aged(&new);
        fs::rename(&new, &path).unwrap();
        let reload = next_reload(&watcher, GUARD).expect("not reloaded");
        assert_eq!(reload.version.info.page_sizes.len(), 4);
    }

    /// The thread has the engine for as long as it goes on.
    #[test]
    fn a_file_that_cannot_be_watched_is_left_alone_once_closed() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, b"one").unwrap();
        let before = aged(&path);
        let engine = engine();
        let shown = PdfBytes::from(b"one".to_vec());
        let watcher = unwatched(&path, shown, before, engine.clone(), no_waker());
        assert!(!watcher.changed());
        std::thread::sleep(20 * MS);
        assert!(Arc::strong_count(&engine) > 1, "gave up");
        drop(watcher);
        wait_for(|| Arc::strong_count(&engine) == 1);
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

    /// What is kept for another document comes with it.
    #[test]
    fn a_document_moved_here_brings_what_is_kept_for_it() {
        for moved in [true, false] {
            let dir = tempfile::TempDir::new().unwrap();
            let [path, other] = ["a.pdf", "b.pdf"].map(|name| dir.path().join(name));
            fs::write(&path, b"one").unwrap();
            fs::write(&other, b"two!").unwrap();
            let before = aged(&path);
            let store = noido_state::Store::at(&dir.path().join("state"));
            let (slot, _) = store.load(DocKey::new(b"two!", &other));
            let mut state = crate::app::tests::remembered(0);
            state.pins = noido_core::Pins::from_sorted([3]);
            store.save(&slot, &state).unwrap();
            if moved {
                fs::rename(&other, &path).unwrap();
            } else {
                fs::copy(&other, &path).unwrap();
            }
            aged(&path);
            let watcher = Watcher::start(
                &path,
                DocKey::new(b"one", &path),
                PdfBytes::from(b"one".to_vec()),
                Some(before),
                engine(),
                Transforms::default(),
                Some(store.finder()),
                no_waker(),
            )
            .unwrap();
            let reload = next_reload(&watcher, GUARD).expect("missed change");
            assert_eq!(reload.moved.is_some(), moved);
        }
    }

    /// While the window is hidden, say. Only a file that is back to what the
    /// window shows has none of it.
    #[test]
    fn a_second_write_keeps_what_was_moved_here_before_it() {
        for (second, keeps) in [(&b"two!"[..], true), (b"edited", true), (b"one", false)] {
            let dir = tempfile::TempDir::new().unwrap();
            let [path, other] = ["a.pdf", "b.pdf"].map(|name| dir.path().join(name));
            fs::write(&path, b"one").unwrap();
            fs::write(&other, b"two!").unwrap();
            aged(&other);
            let before = aged(&path);
            let store = noido_state::Store::at(&dir.path().join("state"));
            let (slot, _) = store.load(DocKey::new(b"two!", &other));
            let mut state = crate::app::tests::remembered(0);
            state.pins = noido_core::Pins::from_sorted([3]);
            store.save(&slot, &state).unwrap();
            let woken = Arc::new(AtomicUsize::new(0));
            let wakes = woken.clone();
            let watcher = Watcher::start(
                &path,
                DocKey::new(b"one", &path),
                PdfBytes::from(b"one".to_vec()),
                Some(before),
                engine(),
                Transforms::default(),
                Some(store.finder()),
                Arc::new(move || {
                    wakes.fetch_add(1, Ordering::SeqCst);
                }),
            )
            .unwrap();
            assert!(!watcher.changed());
            fs::rename(&other, &path).unwrap();
            wait_for(|| woken.load(Ordering::SeqCst) == 1);
            // In place: a rename may have the time that is known already.
            fs::write(&path, second).unwrap();
            wait_for(|| woken.load(Ordering::SeqCst) == 2);
            let reload = watcher.try_recv().unwrap();
            assert_eq!(reload.key.hex(), DocKey::new(second, &path).hex());
            assert_eq!(reload.moved.is_some(), keeps, "{second:?}");
        }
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
            None,
            no_waker(),
        )
        .unwrap();
        // The unchanged file is not read when watching starts.
        assert!(!watcher.changed());

        write_by_rename(&path, b"two!");
        let reload = next_reload(&watcher, Duration::from_secs(30)).expect("rename over");
        assert_eq!(reload.version.info.page_sizes.len(), 4);
        assert!(next_reload(&watcher, 500 * MS).is_none(), "reloaded twice");

        fs::remove_file(&path).unwrap();
        assert!(
            next_reload(&watcher, 500 * MS).is_none(),
            "reloaded a missing file"
        );
        fs::write(&path, b"three").unwrap();
        let reload = next_reload(&watcher, Duration::from_secs(30)).expect("recreated");
        assert_eq!(reload.version.info.page_sizes.len(), 5);
    }
}
