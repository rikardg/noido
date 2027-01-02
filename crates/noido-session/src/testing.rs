//! A document of lines of text, for the tests of the session.

use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use noido_engine::{
    Document, EngineError, Glyph, Location, LocationMap, PdfBytes, PdfEngine, PixelRect,
    Rgba8Image, Run, Size,
};
use noido_render::Transforms;
use noido_state::{DocKey, Store};
use noido_text::testing;
use tempfile::TempDir;

use crate::{Change, Received, Session, Source};

/// A passing test never waits for it: it only stops a hang.
pub(crate) const HANG: Duration = Duration::from_secs(30);

/// The size of every page.
pub(crate) const PAGE: Size = Size {
    width: 612.0,
    height: 792.0,
};

/// A document of lines of text. While it is held, no text is read.
#[derive(Clone, Default)]
pub(crate) struct Lines {
    pub(crate) pages: Vec<Vec<String>>,
    pub(crate) unreadable: Option<usize>,
    pub(crate) held: Arc<(Mutex<bool>, Condvar)>,
    /// Shared by this, the source and each document that is open.
    pub(crate) alive: Arc<()>,
    /// Whether it can no longer be opened.
    pub(crate) broken: Arc<AtomicBool>,
    /// How many times it was opened.
    pub(crate) opened: Arc<AtomicUsize>,
    /// How many times a page's text was asked for.
    pub(crate) reads: Arc<AtomicUsize>,
    /// Where its pages are in the text: each its own part, unless it flows.
    pub(crate) locations: Arc<LocationMap>,
    /// The key of the layout, for text that flows.
    pub(crate) layout_key: Option<String>,
}

impl Lines {
    pub(crate) fn new(pages: &[&str]) -> Self {
        let lines = |page: &&str| page.lines().map(str::to_owned).collect();
        Self {
            pages: pages.iter().map(lines).collect(),
            ..Self::default()
        }
    }

    /// One text of `lines`, laid out with so many on a page.
    pub(crate) fn flowing(lines: &[&str], on_page: usize) -> Self {
        let mut at = 0;
        let mut pages = Vec::new();
        for page in lines.chunks(on_page) {
            let first = at;
            let mut runs = Vec::new();
            for (i, line) in page.iter().enumerate() {
                let chars = line.chars().count();
                let top = 92.0 + 14.0 * i as f32;
                let run = Run {
                    start: Location { part: 0, char: at },
                    chars,
                    drawn: chars,
                    top,
                    bottom: top + 10.0,
                };
                runs.push((at - first, run));
                // The line's end.
                at += chars + 1;
            }
            pages.push(runs);
        }
        let to_owned = |page: &[&str]| page.iter().map(|&line| line.to_owned()).collect();
        Self {
            pages: lines.chunks(on_page).map(to_owned).collect(),
            locations: Arc::new(LocationMap::from_placed(pages)),
            layout_key: Some(format!("{on_page} on a page")),
            ..Self::default()
        }
    }

    pub(crate) fn key(&self) -> DocKey {
        DocKey::of(format!("{:?}", self.pages).as_bytes(), Path::new(PATH))
    }

    pub(crate) fn hold(&self, held: bool) {
        *self.held.0.lock().unwrap() = held;
        self.held.1.notify_all();
    }

    /// Waits until the text thread is at a page's text.
    pub(crate) fn until_reading(&self) {
        let start = std::time::Instant::now();
        while self.reads.load(Ordering::SeqCst) == 0 {
            assert!(start.elapsed() < HANG, "nothing was read");
            thread::sleep(Duration::from_millis(1));
        }
    }
}

impl PdfEngine for Lines {
    fn open(&self, _: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        if self.broken.load(Ordering::SeqCst) {
            return Err(EngineError::Open("broken".into()));
        }
        self.opened.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(self.clone()))
    }
}

impl Document for Lines {
    fn page_count(&self) -> usize {
        self.pages.len()
    }

    fn locations(&self) -> LocationMap {
        (*self.locations).clone()
    }

    fn page_size(&self, _: usize) -> Result<Size, EngineError> {
        Ok(PAGE)
    }

    fn render_tile(&self, _: usize, _: f32, _: PixelRect) -> Result<Rgba8Image, EngineError> {
        Err(EngineError::Render("no pixels here".into()))
    }

    fn text(&self, page: usize) -> Result<Vec<Glyph>, EngineError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let (held, changed) = &*self.held;
        drop(changed.wait_while(held.lock().unwrap(), |held| *held));
        if self.unreadable == Some(page) {
            return Err(EngineError::Render("broken text".into()));
        }
        let lines: Vec<_> = self.pages[page].iter().map(String::as_str).collect();
        Ok(testing::page(&lines))
    }
}

/// A session with what it reads and what wakes its app.
pub(crate) struct Open {
    pub(crate) session: Session,
    pub(crate) lines: Lines,
    pub(crate) transforms: Transforms,
    pub(crate) wakes: Receiver<()>,
}

impl Open {
    pub(crate) fn change_to(&mut self, engine: &Lines, change: Change) {
        self.lines = engine.clone();
        self.session
            .replace(source(engine, &self.transforms), change);
    }

    /// The file is edited, and is `engine` now.
    pub(crate) fn edit_to(&mut self, engine: &Lines) {
        self.change_to(engine, Change::Edited(engine.key()));
    }
}

impl Deref for Open {
    type Target = Session;
    fn deref(&self) -> &Session {
        &self.session
    }
}

impl DerefMut for Open {
    fn deref_mut(&mut self) -> &mut Session {
        &mut self.session
    }
}

pub(crate) fn source(engine: &Lines, transforms: &Transforms) -> Source {
    Source {
        engine: Arc::new(engine.clone()),
        bytes: PdfBytes::default(),
        transforms: transforms.clone(),
        page_sizes: vec![PAGE; engine.pages.len()],
        locations: engine.locations.clone(),
        layout_key: engine.layout_key.clone(),
    }
}

pub(crate) fn reading(engine: &Lines) -> Open {
    let (woke, wakes) = mpsc::channel();
    let wake = move || {
        // The test may be over.
        let _ = woke.send(());
    };
    let mut session = Session::new(engine.pages.len(), engine.locations.clone(), Arc::new(wake));
    let transforms = Transforms::default();
    session.replace(source(engine, &transforms), Change::Other);
    Open {
        session,
        lines: engine.clone(),
        transforms,
        wakes,
    }
}

pub(crate) fn session(pages: &[&str]) -> Open {
    reading(&Lines::new(pages))
}

/// Takes in answers until `done`, and returns all there was to say.
pub(crate) fn until(s: &mut Open, done: impl Fn(&Session) -> bool) -> Received {
    let mut all = Received::default();
    loop {
        let new = s.receive();
        all.arrived = new.arrived.or(all.arrived);
        all.search |= new.search;
        all.pages.extend(new.pages);
        all.counts |= new.counts;
        all.save_failed |= new.save_failed;
        if done(s) {
            return all;
        }
        s.wakes.recv_timeout(HANG).expect("not woken");
    }
}

/// Where the document is, for its state: no file is there.
const PATH: &str = "/papers/a.md";

/// An edit of a document that isn't saved.
pub(crate) fn an_edit() -> Change {
    Change::Edited(DocKey::of(b"edited", Path::new(PATH)))
}

/// Where the state of the documents is kept.
pub(crate) struct Kept {
    pub(crate) dir: TempDir,
    pub(crate) store: Store,
}

impl Kept {
    pub(crate) fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        Self { dir, store }
    }

    /// Opens `engine` with what is kept for it.
    pub(crate) fn open(&self, engine: &Lines) -> Open {
        open_in(&self.store, engine)
    }

    /// Opens `engine` as the next start of the app does: from what is on disk
    /// now, without a wait for the store.
    pub(crate) fn next_start(&self, engine: &Lines) -> Open {
        open_in(&Store::at(self.dir.path()), engine)
    }
}

fn open_in(store: &Store, engine: &Lines) -> Open {
    let mut open = reading(engine);
    let (slot, saved) = store.load(engine.key());
    open.session.keep_in(store.clone(), slot, saved);
    open
}

/// A document that can't be opened.
pub(crate) struct Closed;

impl PdfEngine for Closed {
    fn open(&self, _: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Err(EngineError::Open("no".into()))
    }
}
