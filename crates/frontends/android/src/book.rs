//! An open document, for callers on any thread.
//!
//! An engine's document can't leave the thread that opened it, so a book has
//! threads of its own, each with a document. A caller hands them a job and
//! waits for the answer.

use std::collections::VecDeque;
use std::fs::File;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};

use memmap2::Mmap;
use noido_core::Typography;
use noido_engine::{Document, EngineError, LocationMap, PdfBytes, PixelRect, Rgba8Image, Size};
use noido_session::AnyEngine;

use crate::engine::Engine;

/// How many pages are drawn at once.
const WORKERS: usize = 2;

/// The size of a page that doesn't have one: US Letter, as on the desktop.
const LETTER: Size = Size {
    width: 612.0,
    height: 792.0,
};

/// Work for whichever thread is free, with its document or why it has none.
type Job = Box<dyn FnOnce(Result<&dyn Document, &str>) + Send>;

struct Queue {
    jobs: VecDeque<Job>,
    /// How many times the documents were let go of.
    releases: usize,
    closed: bool,
}

/// What the threads of a book share.
struct Desk {
    engine: Box<dyn Engine>,
    bytes: PdfBytes,
    queue: Mutex<Queue>,
    changed: Condvar,
}

impl Desk {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the queue and wakes the threads.
    fn change(&self, change: impl FnOnce(&mut Queue)) {
        change(&mut self.queue());
        self.changed.notify_all();
    }

    /// A thread's whole life. It opens its document for its first job, and
    /// again after a release or a panic.
    fn work(&self) {
        let mut document: Option<Box<dyn Document>> = None;
        let mut releases = 0;
        loop {
            let mut queue = self.queue();
            let job = loop {
                if queue.closed {
                    return;
                }
                if queue.releases != releases {
                    releases = queue.releases;
                    break None;
                }
                if let Some(job) = queue.jobs.pop_front() {
                    break Some(job);
                }
                queue = (self.changed.wait(queue)).unwrap_or_else(PoisonError::into_inner);
            };
            drop(queue);
            let Some(job) = job else {
                document = None;
                // Each thread does this once it has drawn its last page, so
                // nothing of that page is left either.
                self.engine.release_memory();
                continue;
            };
            let done = catch_unwind(AssertUnwindSafe(|| {
                if document.is_none() {
                    match self.engine.open(self.bytes.clone()) {
                        Ok(opened) => document = Some(opened),
                        Err(why) => return job(Err(&why.to_string())),
                    }
                }
                if let Some(document) = &document {
                    job(Ok(document.as_ref()));
                }
            }));
            // Its caches may be half written.
            if done.is_err() {
                document = None;
            }
        }
    }
}

/// An open document. Closed when it is dropped.
///
/// Questions are answered in the order they are asked, two at a time, and
/// can't be taken back. So an app that wants the page in view first should
/// ask for few at once.
pub struct Book {
    desk: Arc<Desk>,
    page_sizes: Vec<Size>,
    /// Where the text is on the pages.
    pub(crate) locations: LocationMap,
    /// What the text was laid out by; `None` for a document that has pages
    /// of its own.
    pub(crate) layout_key: Option<String>,
}

impl Book {
    /// Opens the file at `path`, with text laid out by `typography`. The
    /// file must be the app's own copy: it is mapped, so it may be replaced
    /// by another file, but never written to.
    pub fn open(path: &Path, typography: &Typography) -> Result<Self, String> {
        // Markdown has no images: the app has a copy of the file alone, not
        // of its folder.
        let engine = AnyEngine::new(None, typography);
        Self::start(Box::new(engine), map(path)?)
    }

    fn start(engine: Box<dyn Engine>, bytes: PdfBytes) -> Result<Self, String> {
        let desk = Arc::new(Desk {
            engine,
            bytes,
            queue: Mutex::new(Queue {
                jobs: VecDeque::new(),
                releases: 0,
                closed: false,
            }),
            changed: Condvar::new(),
        });
        // Made first: dropping it ends the threads there are, whatever fails.
        let mut book = Self {
            desk,
            page_sizes: Vec::new(),
            locations: LocationMap::default(),
            layout_key: None,
        };
        for _ in 0..WORKERS {
            let desk = book.desk.clone();
            std::thread::Builder::new()
                .name("noido-page".into())
                .spawn(move || desk.work())
                .map_err(|why| why.to_string())?;
        }
        (book.page_sizes, book.locations, book.layout_key) = book.ask(|document| {
            let sizes = (0..document.page_count())
                .map(|page| document.page_size(page).unwrap_or(LETTER))
                .collect();
            Ok((sizes, document.locations(), document.layout_key()))
        })?;
        if book.page_sizes.is_empty() {
            return Err("no pages".into());
        }
        Ok(book)
    }

    /// Has one of the threads answer `question`, and waits for it.
    pub(crate) fn ask<T: Send + 'static>(
        &self,
        question: impl FnOnce(&dyn Document) -> Result<T, EngineError> + Send + 'static,
    ) -> Result<T, String> {
        let (answer, answered) = mpsc::sync_channel(1);
        self.desk.change(|queue| {
            // No thread would take it. Dropped, it gives no answer.
            if queue.closed {
                return;
            }
            queue.jobs.push_back(Box::new(move |document| {
                let _ = answer.send(match document {
                    Ok(document) => question(document).map_err(|why| why.to_string()),
                    Err(why) => Err(why.to_owned()),
                });
            }));
        });
        // Without an answer, the book was closed or the engine panicked.
        (answered.recv()).unwrap_or_else(|_| {
            let closed = self.desk.queue().closed;
            Err(match closed {
                true => "the document is closed",
                false => "the file can't be read",
            }
            .into())
        })
    }

    /// The size of each page, in points. There is at least one.
    pub fn page_sizes(&self) -> &[Size] {
        &self.page_sizes
    }

    /// Whether the reader turns the pages, until they choose: in books and
    /// comics. Other documents are scrolled.
    pub fn is_turned(&self) -> bool {
        // Both are ZIP archives, and nothing else that opens is.
        self.desk.bytes.starts_with(b"PK\x03\x04")
    }

    /// The title the document gives itself. Slow for a long PDF.
    pub fn title(&self) -> Option<String> {
        self.ask(|document| Ok(document.properties().title))
            .ok()
            .flatten()
    }

    /// The whole of `page`, filling `width` × `height` pixels. A page that
    /// is an image may have fewer, if it is smaller itself.
    pub fn draw_page(&self, page: usize, width: u32, height: u32) -> Result<Rgba8Image, String> {
        self.ask(move |document| document.render_page(page, width, height))
    }

    /// `part` of `page` at `scale` pixels per point. The image is smaller
    /// where the part of a comic goes over the edge of its page.
    pub fn draw_part(
        &self,
        page: usize,
        scale: f32,
        part: PixelRect,
    ) -> Result<Rgba8Image, String> {
        self.ask(move |document| document.render_tile(page, scale, part))
    }

    /// Closes the document without waiting for a page that is being drawn.
    /// Whoever waits for another gets an error, as does anyone who asks
    /// from now on.
    pub fn close(&self) {
        self.desk.change(|queue| {
            queue.closed = true;
            queue.jobs.clear();
        });
    }

    /// Lets go of what can be made again quickly, for an app in the
    /// background. The layout of a long text stays, as it takes seconds.
    pub fn release_memory(&self) {
        self.desk.change(|queue| queue.releases += 1);
    }
}

impl Drop for Book {
    fn drop(&mut self) {
        self.close();
    }
}

/// The file at `path`, mapped, so that a large one takes no memory.
pub(crate) fn map(path: &Path) -> Result<PdfBytes, String> {
    let file = File::open(path).map_err(|why| why.to_string())?;
    if file.metadata().map_err(|why| why.to_string())?.len() == 0 {
        return Err("the file is empty".into());
    }
    // SAFETY: a mapping must not change under us. The file is the app's own
    // copy, in a folder no other app can reach. A new version is written
    // beside it and moved over it, which leaves the mapped file as it is.
    #[allow(unsafe_code)]
    let map = unsafe { Mmap::map(&file) }.map_err(|why| why.to_string())?;
    Ok(PdfBytes::Mapped(Arc::new(map)))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    use noido_engine::{Document, EngineError, PdfEngine};

    use super::*;

    /// Only keeps a broken test from hanging.
    const LONG: Duration = Duration::from_secs(30);

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures")
            .join(name)
    }

    fn open(name: &str) -> Result<Book, String> {
        Book::open(&fixture(name), &Typography::pocketbook())
    }

    fn why(opened: Result<Book, String>) -> String {
        opened.err().expect("it opened")
    }

    /// Whether the page has anything but white on it.
    fn has_ink(image: &Rgba8Image) -> bool {
        image.pixels().iter().any(|&byte| byte != 255)
    }

    #[test]
    fn every_format_opens_and_is_drawn() {
        for name in ["text.pdf", "book.epub", "sample.md", "comic.cbz"] {
            let book = open(name).unwrap_or_else(|why| panic!("{name}: {why}"));
            let size = book.page_sizes()[0];
            assert!(size.width > 0.0 && size.height > 0.0, "{name}");
            let page = book.draw_page(0, 200, 300).unwrap();
            assert!(has_ink(&page), "{name} is blank");
        }
    }

    #[test]
    fn books_and_comics_are_turned_and_the_rest_is_scrolled() {
        for name in ["book.epub", "comic.cbz"] {
            assert!(open(name).unwrap().is_turned(), "{name}");
        }
        for name in ["text.pdf", "sample.md"] {
            assert!(!open(name).unwrap().is_turned(), "{name}");
        }
    }

    #[test]
    fn text_is_laid_out_on_the_page_it_is_given() {
        let mut typography = Typography::pocketbook();
        typography.set_paper(80.0, 160.0);
        let book = Book::open(&fixture("sample.md"), &typography).unwrap();
        let size = book.page_sizes()[0];
        assert!((size.height / size.width - 2.0).abs() < 0.01, "{size:?}");
    }

    #[test]
    fn a_page_without_a_whole_number_of_points_fills_its_image() {
        let book = open("black.pdf").unwrap();
        let page = book.draw_page(0, 101, 77).unwrap();
        assert_eq!((page.width(), page.height()), (101, 77));
        assert_eq!(page.pixel(100, 76), [0, 0, 0, 255]);
    }

    #[test]
    fn a_part_is_what_the_whole_page_has_there() {
        let book = open("text.pdf").unwrap();
        let size = book.page_sizes()[0];
        let (width, height) = (size.width as u32, size.height as u32);
        let whole = book
            .draw_part(
                0,
                1.0,
                PixelRect {
                    x: 0,
                    y: 0,
                    width,
                    height,
                },
            )
            .unwrap();
        let (x, y) = (60, 60);
        let part = book
            .draw_part(
                0,
                1.0,
                PixelRect {
                    x,
                    y,
                    width: 200,
                    height: 40,
                },
            )
            .unwrap();
        assert!(has_ink(&part));
        for row in 0..40 {
            for column in 0..200 {
                assert_eq!(
                    part.pixel(column, row),
                    whole.pixel(x + column, y + row),
                    "{column}, {row}"
                );
            }
        }
    }

    #[test]
    fn a_page_past_the_end_is_an_error() {
        let book = open("text.pdf").unwrap();
        let past = book.page_sizes().len();
        assert!(book.draw_page(past, 10, 10).is_err());
        assert!(book.draw_page(0, 10, 10).is_ok());
    }

    #[test]
    fn a_title_is_the_one_in_the_document() {
        assert!(open("properties.pdf").unwrap().title().is_some());
        assert_eq!(open("two-pages.pdf").unwrap().title(), None);
    }

    #[test]
    fn files_that_cannot_be_opened_say_why() {
        assert_eq!(why(open("zero-pages.pdf")), "no pages");
        assert!(!why(open("truncated.pdf")).is_empty());
        assert!(!why(open("drm.epub")).is_empty());
        assert!(!why(open("no such file")).is_empty());
        assert!(!why(open("pics")).is_empty(), "a folder");
        let empty = tempfile::NamedTempFile::new().unwrap();
        let opened = Book::open(empty.path(), &Typography::pocketbook());
        assert_eq!(why(opened), "the file is empty");
    }

    /// What the fake documents have been through.
    #[derive(Default)]
    struct Seen {
        opened: AtomicUsize,
        dropped: AtomicUsize,
        released: AtomicUsize,
        drawing: Mutex<usize>,
        more: Condvar,
        held: Mutex<bool>,
        freed: Condvar,
    }

    impl Seen {
        fn left(&self) -> usize {
            self.opened.load(Ordering::SeqCst) - self.dropped.load(Ordering::SeqCst)
        }

        /// Until `count` pages were begun that are held or drawn together.
        fn wait_for_drawing(&self, count: usize) {
            let drawing = self.drawing.lock().unwrap();
            let (_drawing, waited) = (self.more)
                .wait_timeout_while(drawing, LONG, |drawing| *drawing < count)
                .unwrap();
            assert!(!waited.timed_out());
        }

        fn begin(&self) {
            *self.drawing.lock().unwrap() += 1;
            self.more.notify_all();
        }

        fn let_go(&self) {
            *self.held.lock().unwrap() = true;
            self.freed.notify_all();
        }

        /// Until `count` documents are open.
        fn wait_for(&self, count: usize) {
            let start = Instant::now();
            while self.left() != count {
                assert!(start.elapsed() < LONG, "{} are open", self.left());
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    const DRAWS: usize = 0;
    const PANICS: usize = 1;
    /// Is drawn once another thread draws it as well.
    const TOGETHER: usize = 2;
    const UNSIZED: usize = 3;
    /// Is being drawn until [`Seen::let_go`].
    const HELD: usize = 4;

    /// Runs `test` on a thread of its own, so that one that never ends
    /// fails.
    fn within_reason(test: impl FnOnce() + Send + 'static) {
        let (done, ended) = mpsc::channel();
        std::thread::spawn(move || {
            test();
            let _ = done.send(());
        });
        ended.recv_timeout(LONG).expect("it failed or never ended");
    }

    struct FakeEngine(Arc<Seen>);
    struct FakeDocument(Arc<Seen>);

    impl PdfEngine for FakeEngine {
        fn open(&self, _: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
            self.0.opened.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(FakeDocument(self.0.clone())))
        }
    }

    impl Engine for FakeEngine {
        fn release_memory(&self) {
            self.0.released.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl Drop for FakeDocument {
        fn drop(&mut self) {
            self.0.dropped.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl Document for FakeDocument {
        fn page_count(&self) -> usize {
            5
        }

        fn page_size(&self, page: usize) -> Result<Size, EngineError> {
            if page == UNSIZED {
                return Err(EngineError::Render("no size".into()));
            }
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
            if page == PANICS {
                panic!("a page that panics, on purpose");
            }
            if page == TOGETHER {
                self.0.begin();
                self.0.wait_for_drawing(2);
            }
            if page == HELD {
                self.0.begin();
                let free = self.0.held.lock().unwrap();
                drop(self.0.freed.wait_timeout_while(free, LONG, |free| !*free));
            }
            let pixels = vec![0; rect.width as usize * rect.height as usize * 4];
            Ok(Rgba8Image::from_premultiplied(rect.width, rect.height, pixels).unwrap())
        }
    }

    fn fake() -> (Book, Arc<Seen>) {
        let seen = Arc::new(Seen::default());
        let engine = Box::new(FakeEngine(seen.clone()));
        let book = Book::start(engine, PdfBytes::from(vec![1])).unwrap();
        (book, seen)
    }

    #[test]
    fn a_page_without_a_size_is_shown_as_letter() {
        let (book, _) = fake();
        let size = book.page_sizes()[UNSIZED];
        assert_eq!((size.width, size.height), (612.0, 792.0));
    }

    #[test]
    fn a_panic_is_an_error_and_later_pages_are_drawn() {
        within_reason(|| {
            let (book, _) = fake();
            for _ in 0..2 * WORKERS {
                assert!(book.draw_page(PANICS, 10, 10).is_err());
            }
            assert!(book.draw_page(DRAWS, 10, 10).is_ok());
        });
    }

    #[test]
    fn two_pages_are_drawn_at_once() {
        let (book, _) = fake();
        std::thread::scope(|scope| {
            let other = scope.spawn(|| book.draw_page(TOGETHER, 10, 10));
            book.draw_page(TOGETHER, 10, 10).unwrap();
            other.join().unwrap().unwrap();
        });
    }

    #[test]
    fn released_memory_is_made_again_for_the_next_page() {
        let (book, seen) = fake();
        std::thread::scope(|scope| {
            scope.spawn(|| book.draw_page(TOGETHER, 10, 10));
            book.draw_page(TOGETHER, 10, 10).unwrap();
        });
        assert_eq!(seen.left(), WORKERS);
        book.release_memory();
        seen.wait_for(0);
        assert!(book.draw_page(DRAWS, 10, 10).is_ok());
    }

    #[test]
    fn what_the_engine_keeps_is_released_after_the_last_page() {
        within_reason(|| {
            let (book, seen) = fake();
            std::thread::scope(|scope| {
                scope.spawn(|| book.draw_page(HELD, 10, 10));
                seen.wait_for_drawing(1);
                book.release_memory();
                // The other thread is free, but this page is still drawn.
                let released = || seen.released.load(Ordering::SeqCst);
                while released() == 0 {
                    std::thread::sleep(Duration::from_millis(1));
                }
                seen.let_go();
                while released() < WORKERS {
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
        });
    }

    #[test]
    fn closing_a_book_answers_those_who_wait() {
        within_reason(|| {
            let (book, seen) = fake();
            std::thread::scope(|scope| {
                // Both threads are busy until the end of the test.
                let busy: Vec<_> = (0..WORKERS)
                    .map(|_| scope.spawn(|| book.draw_page(HELD, 10, 10)))
                    .collect();
                seen.wait_for_drawing(WORKERS);
                let waits = scope.spawn(|| book.draw_page(DRAWS, 10, 10));
                while book.desk.queue().jobs.is_empty() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                book.close();
                assert_eq!(waits.join().unwrap().unwrap_err(), "the document is closed");
                seen.let_go();
                for page in busy {
                    assert!(page.join().unwrap().is_ok(), "it was being drawn");
                }
            });
            seen.wait_for(0);
        });
    }

    #[test]
    fn a_closed_book_answers_at_once() {
        within_reason(|| {
            let (book, _) = fake();
            book.close();
            let answer = book.draw_page(DRAWS, 10, 10);
            assert_eq!(answer.unwrap_err(), "the document is closed");
        });
    }

    #[test]
    fn a_closed_book_lets_go_of_its_documents() {
        let (book, seen) = fake();
        assert!(book.draw_page(DRAWS, 10, 10).is_ok());
        drop(book);
        seen.wait_for(0);
    }
}
