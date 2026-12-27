//! What a drawing thread does when it runs out of work.

use std::sync::mpsc::{Receiver, RecvError, RecvTimeoutError};
use std::time::Duration;

use noido_engine::{Document, give_back_memory};

/// How long a drawing thread waits for work before it releases what its
/// engine keeps to draw the next page.
const PAUSE: Duration = Duration::from_secs(10);

/// Releases what a drawing thread doesn't need in a pause: once after it
/// has drawn, so an idle window doesn't wake up again.
pub(crate) struct Idle {
    pause: Duration,
    /// Gives what was released back to the system.
    give_back: fn(),
    /// Whether anything was drawn since the last release.
    drawn: bool,
}

impl Default for Idle {
    fn default() -> Self {
        Idle::new(PAUSE, give_back_memory)
    }
}

impl Idle {
    pub(crate) fn new(pause: Duration, give_back: fn()) -> Self {
        Idle {
            pause,
            give_back,
            drawn: false,
        }
    }

    pub(crate) fn drew(&mut self) {
        self.drawn = true;
    }

    /// The next message, waited for as long as it takes.
    pub(crate) fn wait<T>(
        &mut self,
        messages: &Receiver<T>,
        document: &dyn Document,
    ) -> Result<T, RecvError> {
        if self.drawn {
            match messages.recv_timeout(self.pause) {
                Ok(message) => return Ok(message),
                Err(RecvTimeoutError::Disconnected) => return Err(RecvError),
                Err(RecvTimeoutError::Timeout) => {
                    self.drawn = false;
                    document.release_caches();
                    (self.give_back)();
                }
            }
        }
        messages.recv()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RenderRequest, Renderer, Thumbnailer, Transforms};
    use noido_core::Direction;
    use noido_engine::{EngineError, PdfBytes, PdfEngine, PixelRect, Rgba8Image, Size};
    use std::sync::Arc;
    use std::sync::mpsc::{Sender, channel};

    /// Only against a hang.
    const GUARD: Duration = Duration::from_secs(30);

    #[derive(Debug, PartialEq)]
    enum Did {
        Drew(usize),
        Released,
        GaveBack,
    }

    /// Two pages; says what is done with it.
    struct Told(Sender<Did>);

    impl Document for Told {
        fn page_count(&self) -> usize {
            2
        }

        fn page_size(&self, _: usize) -> Result<Size, EngineError> {
            Ok(Size {
                width: 10.0,
                height: 10.0,
            })
        }

        fn render_tile(
            &self,
            page: usize,
            _: f32,
            rect: PixelRect,
        ) -> Result<Rgba8Image, EngineError> {
            let _ = self.0.send(Did::Drew(page));
            let pixels = vec![255; rect.width as usize * rect.height as usize * 4];
            Ok(Rgba8Image::from_premultiplied(rect.width, rect.height, pixels).unwrap())
        }

        fn release_caches(&self) {
            let _ = self.0.send(Did::Released);
        }
    }

    struct Telling(Sender<Did>);

    impl PdfEngine for Telling {
        fn open(&self, _: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
            Ok(Box::new(Told(self.0.clone())))
        }
    }

    thread_local! {
        /// Where a test's own thread says that it gave memory back.
        static TELL: std::cell::RefCell<Option<Sender<Did>>> = const { std::cell::RefCell::new(None) };
    }

    fn tell() {
        TELL.with_borrow(|to| {
            if let Some(to) = to {
                let _ = to.send(Did::GaveBack);
            }
        });
    }

    /// A pause that is over at once. What it does is the next message, so a
    /// wait that releases ends by itself.
    fn at_once() -> (Idle, Told, Sender<Did>, Receiver<Did>) {
        let (did, done) = channel();
        TELL.set(Some(did.clone()));
        (
            Idle::new(Duration::ZERO, tell),
            Told(did.clone()),
            did,
            done,
        )
    }

    /// Sends `did` after a while, so that a wait which releases nothing ends.
    fn later(to: &Sender<Did>, did: Did, after: Duration) {
        let to = to.clone();
        std::thread::spawn(move || {
            std::thread::sleep(after);
            let _ = to.send(did);
        });
    }

    #[test]
    fn a_pause_after_drawing_releases_then_gives_back() {
        let (mut idle, document, did, done) = at_once();
        idle.drew();
        later(&did, Did::Drew(0), GUARD);
        assert_eq!(idle.wait(&done, &document), Ok(Did::Released));
        assert_eq!(done.try_recv(), Ok(Did::GaveBack));
    }

    #[test]
    fn waiting_work_goes_before_a_release() {
        let (mut idle, document, did, done) = at_once();
        idle.drew();
        did.send(Did::Drew(0)).unwrap();
        assert_eq!(idle.wait(&done, &document), Ok(Did::Drew(0)));
        assert!(done.try_recv().is_err(), "released with work waiting");
    }

    #[test]
    fn a_pause_releases_only_once() {
        let (mut idle, document, did, done) = at_once();
        TELL.set(None);
        idle.drew();
        later(&did, Did::Drew(0), GUARD);
        assert_eq!(idle.wait(&done, &document), Ok(Did::Released));
        // Nothing drawn since: the next wait is for work alone.
        later(&did, Did::Drew(1), Duration::from_millis(50));
        assert_eq!(idle.wait(&done, &document), Ok(Did::Drew(1)));
    }

    #[test]
    fn the_page_thread_releases_after_it_has_drawn() {
        let (did, done) = channel();
        let renderer = Renderer::spawn(
            Arc::new(Telling(did)),
            PdfBytes::default(),
            Transforms::default(),
            Box::new(|| {}),
            None,
            Idle::new(Duration::ZERO, || {}),
        )
        .unwrap();
        for page in [0, 1] {
            renderer.request(RenderRequest { page, scale: 1.0 });
            assert_eq!(done.recv_timeout(GUARD), Ok(Did::Drew(page)));
            assert_eq!(done.recv_timeout(GUARD), Ok(Did::Released));
        }
        drop(renderer);
        // The thread ends, and hasn't released again.
        let ended = Err(RecvTimeoutError::Disconnected);
        assert_eq!(done.recv_timeout(GUARD), ended);
    }

    #[test]
    fn the_thumbnail_thread_releases_after_its_last_thumbnail() {
        let (did, done) = channel();
        let thumbnailer = Thumbnailer::spawn(
            Arc::new(Telling(did)),
            PdfBytes::default(),
            Transforms::default(),
            Box::new(|| {}),
            Idle::new(Duration::ZERO, || {}),
        );
        thumbnailer.set_focus(0, Direction::Forward);
        let next = || done.recv_timeout(GUARD);
        assert_eq!(next(), Ok(Did::Drew(0)));
        assert_eq!(next(), Ok(Did::Drew(1)));
        assert_eq!(next(), Ok(Did::Released));
        // Both thumbnails are there: nothing is drawn, and nothing released.
        thumbnailer.set_focus(1, Direction::Forward);
        thumbnailer.refresh(1);
        assert_eq!(next(), Ok(Did::Drew(1)));
        assert_eq!(next(), Ok(Did::Released));
    }
}
