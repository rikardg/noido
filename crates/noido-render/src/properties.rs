//! The properties thread: opens its own copy of the document, reads what
//! it says about itself and its fonts, sends that and stops. Started when
//! asked, so documents never inspected cost nothing, and renders never
//! wait for the walk over every page.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use noido_engine::{PdfBytes, PdfEngine, Properties};

/// Starts reading the document's properties; returns at once. One reply
/// arrives, then `waker` is called. A document that doesn't open has none.
/// A file that broke while read sends nothing: what it gave may be zeros.
/// If the thread panics, or can't start, the sender hangs up instead and
/// `waker` is called all the same; when the thread can't start, that
/// happens on the caller's thread before this returns, so the caller must
/// not hold a lock `waker` takes.
pub fn read_properties(
    engine: Arc<dyn PdfEngine>,
    bytes: PdfBytes,
    waker: Box<dyn Fn() + Send>,
) -> Receiver<Properties> {
    let (reply, replies) = mpsc::channel();
    let reply = Reply {
        reply: Some(reply),
        waker,
    };
    let _ = thread::Builder::new()
        .name("noido-properties".into())
        .spawn(move || {
            let properties = engine
                .open(bytes.clone())
                .map(|document| document.properties())
                .unwrap_or_default();
            if bytes.readable() {
                reply.send(properties);
            }
        });
    replies
}

/// The way back to the app. When dropped, after a reply or without one
/// (the file broke, or the thread panicked), it hangs up first and then
/// calls its waker, so the app, woken, finds the hang-up.
struct Reply {
    reply: Option<Sender<Properties>>,
    waker: Box<dyn Fn() + Send>,
}

impl Reply {
    fn send(self, properties: Properties) {
        if let Some(reply) = &self.reply {
            let _ = reply.send(properties);
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        drop(self.reply.take());
        (self.waker)();
    }
}
