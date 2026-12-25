//! The links thread: answers a page's links and where to flash a link's
//! target, on its own copy of the document so links never wait for
//! renders or searches.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use noido_core::PageTransform;
use noido_engine::{
    Destination, Document, EngineError, Link, OutlineEntry, PdfBytes, PdfEngine, Rect,
};
use noido_text::PageText;

use crate::{Transformed, Transforms, open_transformed};

/// The height, in points, of the bar flashed where a target has no line.
pub const FLASH_BAR_HEIGHT: f32 = 2.0;

#[derive(Debug)]
pub enum LinkReply {
    /// The links on `page`; none if they couldn't be read.
    /// The transform is the page's when they were read.
    Links {
        page: usize,
        links: Vec<Link>,
        transform: PageTransform,
    },
    /// Where to flash `target`: its line, else a bar at its height, else
    /// nothing.
    Flash {
        target: Destination,
        area: Option<Rect>,
    },
    /// Where the place named `name` is; `None` if the document has none.
    /// Here and below, an error says that the file can't be read now, so
    /// nothing is known.
    Named {
        name: String,
        target: Result<Option<Destination>, EngineError>,
    },
    /// Each page's label; empty if there are none, or the engine panicked.
    Labels(Result<Vec<Option<String>>, EngineError>),
    /// The document's outline; empty if there is none, or the engine
    /// panicked.
    Outline(Result<Vec<OutlineEntry>, EngineError>),
}

enum Command {
    Links(usize),
    Flash(Destination),
    Named(String),
    Labels,
    Outline,
}

/// Handle to the links thread. Dropping it stops the thread.
pub struct Linker {
    commands: Sender<Command>,
    replies: Receiver<LinkReply>,
}

impl Linker {
    /// Starts the thread, which opens the document itself; returns at once.
    /// If the document fails to open, the thread stops and nothing arrives.
    pub fn start(
        engine: Arc<dyn PdfEngine>,
        bytes: PdfBytes,
        transforms: Transforms,
        waker: Box<dyn Fn() + Send>,
    ) -> Linker {
        let (commands, command_rx) = mpsc::channel();
        let (reply_tx, replies) = mpsc::channel();
        // Without a thread there are no links; pages still show.
        let _ = thread::Builder::new()
            .name("noido-links".into())
            .spawn(move || {
                if let Ok(document) = open_transformed(engine.as_ref(), bytes, &transforms) {
                    run(&document, &command_rx, &reply_tx, &*waker);
                }
            });
        Linker { commands, replies }
    }

    /// Asks for the links on `page`.
    pub fn request_links(&self, page: usize) {
        // A send error means the thread is gone; there is nothing to report to.
        let _ = self.commands.send(Command::Links(page));
    }

    /// Asks where to flash `target`.
    pub fn request_flash(&self, target: Destination) {
        let _ = self.commands.send(Command::Flash(target));
    }

    /// Asks where the place named `name` is.
    pub fn request_named(&self, name: String) {
        let _ = self.commands.send(Command::Named(name));
    }

    /// Asks for the pages' labels.
    pub fn request_labels(&self) {
        let _ = self.commands.send(Command::Labels);
    }

    /// Asks for the document's outline.
    pub fn request_outline(&self) {
        let _ = self.commands.send(Command::Outline);
    }

    pub fn try_recv(&self) -> Option<LinkReply> {
        self.replies.try_recv().ok()
    }
}

fn run(
    document: &Transformed,
    commands: &Receiver<Command>,
    replies: &Sender<LinkReply>,
    waker: &dyn Fn(),
) {
    for command in commands {
        let reply = match command {
            Command::Links(page) => LinkReply::Links {
                page,
                transform: document.transform(page),
                links: crate::caught(|| document.links(page)).unwrap_or_else(|e| {
                    eprintln!("noido: links of page {}: {e}", page + 1);
                    Vec::new()
                }),
            },
            Command::Flash(target) => LinkReply::Flash {
                target,
                area: crate::caught_none(|| flash_area(document, target)),
            },
            Command::Named(name) => LinkReply::Named {
                target: answered(document, || document.named_destination(&name)),
                name,
            },
            Command::Labels => LinkReply::Labels(
                answered(document, || Some(document.page_labels())).map(Option::unwrap_or_default),
            ),
            Command::Outline => LinkReply::Outline(
                answered(document, || Some(document.outline())).map(Option::unwrap_or_default),
            ),
        };
        if replies.send(reply).is_err() {
            return;
        }
        waker();
    }
}

/// What `ask` gets from `document`, `None` if it panics; an error if the
/// file couldn't be read by then, whatever was got from it.
fn answered<T>(
    document: &Transformed,
    ask: impl FnOnce() -> Option<T>,
) -> Result<Option<T>, EngineError> {
    let answer = crate::caught_none(ask);
    document.checked(Ok(answer))
}

/// The line at `target`; without one, a bar across the text (or most of
/// the page) at its height; without a height either, nothing.
fn flash_area(document: &dyn Document, target: Destination) -> Option<Rect> {
    let glyphs = crate::glyphs_on_page(document, target.page).unwrap_or_else(|e| {
        eprintln!("noido: text of page {}: {e}", target.page + 1);
        Vec::new()
    });
    let text = PageText::new(glyphs);
    if let Some(line) = text.line_near(target.x, target.y) {
        return Some(line);
    }
    if let Some(bar) = text.bar_across(target.x, target.y, FLASH_BAR_HEIGHT) {
        return Some(bar);
    }
    // No text: across most of the page.
    let y = target.y?;
    let width = document.page_size(target.page).ok()?.width;
    let (left, right) = (width * 0.1, width * 0.9);
    Some(Rect {
        x: left,
        y: y - FLASH_BAR_HEIGHT / 2.0,
        width: right - left,
        height: FLASH_BAR_HEIGHT,
    })
}
