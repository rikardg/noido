//! Laying an open document out again: in the background, while the pages it
//! has stay on the screen.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use noido_core::{PresetId, Presets, TextKind, Typography};
use noido_engine::{PdfBytes, PdfEngine};
use noido_render::Transforms;

use crate::presets::PresetsFeed;
use crate::watch::{Version, Waker, open_bytes};

/// Makes the engine that typesets the document by a typography.
pub type EngineFor = Box<dyn Fn(&Typography) -> Arc<dyn PdfEngine> + Send + Sync>;

/// How the document is typeset, and how it is to be: they differ from when
/// the reader changes something until the new pages are ready.
pub struct Typesetting {
    presets: Arc<PresetsFeed>,
    pub kind: TextKind,
    /// The preset the document names, which may be gone.
    pub preset: PresetId,
    engine_for: EngineFor,
    /// By the preset as it is now.
    wanted: Laid,
    /// By which the pages on the screen last were.
    shown: Laid,
    /// What the worker is laying out, and with which engine.
    asked: Option<(Arc<dyn PdfEngine>, PdfBytes)>,
    relayout: Relayout,
}

#[derive(Clone)]
struct Laid {
    typography: Typography,
    engine: Arc<dyn PdfEngine>,
}

impl Typesetting {
    /// For a document of this `kind` that names `preset`; `waker` wakes its
    /// window.
    pub fn new(
        presets: Arc<PresetsFeed>,
        kind: TextKind,
        preset: PresetId,
        engine_for: EngineFor,
        waker: Waker,
    ) -> Self {
        presets.wake(&waker);
        let typography = presets
            .latest()
            .1
            .resolve(kind, Some(&preset))
            .typography
            .clone();
        let engine = engine_for(&typography);
        let shown = Laid { typography, engine };
        Self {
            presets,
            kind,
            preset,
            engine_for,
            wanted: shown.clone(),
            shown,
            asked: None,
            relayout: Relayout::new(waker),
        }
    }

    /// The presets there are.
    pub fn presets(&self) -> Arc<Presets> {
        self.presets.latest().1
    }

    /// The preset the document is typeset by: the default for its kind if
    /// the one it names is gone.
    pub fn in_use(&self) -> PresetId {
        let presets = self.presets();
        presets.resolve(self.kind, Some(&self.preset)).id.clone()
    }

    /// The presets where they are changed.
    pub fn feed(&self) -> &PresetsFeed {
        &self.presets
    }

    /// The engine for the preset as it is now.
    pub fn engine(&self) -> Arc<dyn PdfEngine> {
        self.wanted.engine.clone()
    }

    /// Asks for new pages if those shown, `bytes` opened with `shown`, are
    /// not by the preset as it is now. Gives the engine for that when it is
    /// another than it was.
    pub fn follow(
        &mut self,
        shown: &Arc<dyn PdfEngine>,
        bytes: &PdfBytes,
        transforms: &Transforms,
    ) -> Option<Arc<dyn PdfEngine>> {
        let presets = self.presets.latest().1;
        let typography = &presets.resolve(self.kind, Some(&self.preset)).typography;
        let changed = *typography != self.wanted.typography;
        if changed {
            let back =
                *typography == self.shown.typography && Arc::ptr_eq(&self.shown.engine, shown);
            self.wanted = if back {
                self.shown.clone()
            } else {
                Laid {
                    typography: typography.clone(),
                    engine: (self.engine_for)(typography),
                }
            };
        }
        let wanted = &self.wanted.engine;
        if Arc::ptr_eq(wanted, shown) {
            self.shown = self.wanted.clone();
            if self.asked.take().is_some() {
                self.relayout.cancel();
            }
        } else if !(self.asked.as_ref())
            .is_some_and(|(engine, of)| Arc::ptr_eq(engine, wanted) && of.is_same_read(bytes))
        {
            // Also when the file has changed meanwhile, or was read again
            // by an engine from before the last change.
            self.asked = Some((wanted.clone(), bytes.clone()));
            self.relayout
                .ask(wanted.clone(), bytes.clone(), transforms.clone());
        }
        changed.then(|| self.wanted.engine.clone())
    }

    /// The new pages, once they are ready: those last asked for, and to be
    /// shown now. Comes after [`Self::follow`] in a frame.
    pub fn take(&mut self) -> Option<Version> {
        let version = self.relayout.take()?;
        self.asked = None;
        self.shown = self.wanted.clone();
        Some(version)
    }
}

struct Request {
    number: u64,
    engine: Arc<dyn PdfEngine>,
    bytes: PdfBytes,
    transforms: Transforms,
}

type Done = Arc<Mutex<Option<(u64, Version)>>>;

/// The thread that lays out, started at the first request.
struct Relayout {
    requests: Option<Sender<Request>>,
    /// The number of the last request.
    last: u64,
    done: Done,
    waker: Waker,
}

impl Relayout {
    fn new(waker: Waker) -> Self {
        Self {
            requests: None,
            last: 0,
            done: Done::default(),
            waker,
        }
    }

    /// Lays `bytes` out with `engine`, instead of what was asked for before.
    fn ask(&mut self, engine: Arc<dyn PdfEngine>, bytes: PdfBytes, transforms: Transforms) {
        self.last += 1;
        let requests = self.requests.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            let (done, waker) = (self.done.clone(), self.waker.clone());
            let started = thread::Builder::new()
                .name("noido-relayout".into())
                .spawn(move || run(&rx, &done, &waker));
            if let Err(e) = started {
                eprintln!("noido: cannot lay the document out again: {e}");
            }
            tx
        });
        let _ = requests.send(Request {
            number: self.last,
            engine,
            bytes,
            transforms,
        });
    }

    /// What was asked for isn't wanted any more.
    fn cancel(&mut self) {
        self.last += 1;
    }

    fn take(&self) -> Option<Version> {
        let done = self.done.lock().unwrap_or_else(|e| e.into_inner()).take();
        done.filter(|(number, _)| *number == self.last)
            .map(|(_, version)| version)
    }
}

/// Lays out what is asked for, the last first and only, until the window
/// goes. What can't be opened gives nothing: the pages shown stay.
fn run(requests: &Receiver<Request>, done: &Done, waker: &Waker) {
    while let Ok(first) = requests.recv() {
        let request = requests.try_iter().last().unwrap_or(first);
        let Request {
            number,
            engine,
            bytes,
            transforms,
        } = request;
        if let Ok(version) = open_bytes(&engine, &transforms, bytes, waker) {
            *done.lock().unwrap_or_else(|e| e.into_inner()) = Some((number, version));
            waker();
        }
    }
}
