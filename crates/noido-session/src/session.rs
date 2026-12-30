//! One open document, for an app to call.

use std::ops::Range;
use std::sync::Arc;

use noido_core::{Anchored, Annotation};
use noido_engine::{PdfBytes, PdfEngine};
use noido_render::{Counted, SearchUpdate, TextSearcher, Transforms};
#[cfg(any(test, feature = "test-util"))]
use noido_text::PageText;

use crate::search::{Arrived, First, Search};
use crate::texts::Texts;

/// Says that there may be something to take in. It may be called while the
/// app holds its lock around the session, so it must only post a message.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// What a session reads. The same engine and bytes as the threads that draw,
/// so that the file is opened or laid out once.
pub struct Source {
    pub engine: Arc<dyn PdfEngine>,
    pub bytes: PdfBytes,
    pub transforms: Transforms,
    pub page_count: usize,
}

/// What [`Session::receive`] took in.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Received {
    /// What to do about the first hit of a query, if it came.
    pub arrived: Option<Arrived>,
    /// The hits, or how far the search has come, changed.
    pub search: bool,
    /// The pages whose text came.
    pub pages: Vec<usize>,
    /// The counts of words and characters came.
    pub counts: bool,
}

/// The thread that reads the document's text, and the turns it reads by.
struct Reader {
    thread: TextSearcher,
    transforms: Transforms,
}

/// One open document, without its pages on the screen.
///
/// It does nothing by itself: the reading is done on the text thread, and
/// there is no timer. Any thread may call it, one at a time. No call waits
/// for the disk or for the text of a page: what isn't there yet is asked for,
/// the app is woken when it may have come, and [`receive`](Self::receive)
/// takes it in.
pub struct Session {
    wake: Wake,
    /// `None` until there is something to read.
    reader: Option<Reader>,
    search: Search,
    texts: Texts,
    /// Whether the counts were asked for, so that they are in a new version
    /// too.
    counting: bool,
    counts: Option<Counted>,
    /// Answers for [`take_anchored`](Self::take_anchored).
    anchored: Vec<(Vec<Annotation>, Anchored)>,
}

impl Session {
    /// A document of `page_count` pages, without anything to read until
    /// [`replace`](Self::replace).
    pub fn new(page_count: usize, wake: Wake) -> Session {
        Session {
            wake,
            reader: None,
            search: Search::new(),
            texts: Texts::new(page_count),
            counting: false,
            counts: None,
            anchored: Vec::new(),
        }
    }

    /// Reads `source` from now on. Page text, counts and answers of the old
    /// one go. Hits stay until [`rerun_search`](Self::rerun_search), which has
    /// to follow: a search under way ends here.
    pub fn replace(&mut self, source: Source) {
        let Source {
            engine,
            bytes,
            transforms,
            page_count,
        } = source;
        let wake = self.wake.clone();
        let waker = Box::new(move || wake());
        let thread = TextSearcher::start(engine, bytes, transforms.clone(), waker);
        if self.counting {
            thread.count();
        }
        self.counts = None;
        self.anchored.clear();
        self.texts.reset(page_count);
        self.search.document_changed();
        // With the old thread go its answers still on their way.
        self.reader = Some(Reader { thread, transforms });
    }

    /// Takes in what the text thread has answered.
    pub fn receive(&mut self) -> Received {
        let mut received = Received::default();
        let Some(Reader { thread, transforms }) = &self.reader else {
            return received;
        };
        while let Some(update) = thread.try_recv() {
            match update {
                SearchUpdate::Page {
                    generation,
                    page,
                    hits,
                } if self.search.is_under_way(generation) => {
                    received.search = true;
                    let arrived = self.search.page_searched(page, hits);
                    received.arrived = arrived.or(received.arrived);
                }
                SearchUpdate::Done {
                    generation,
                    cut_short,
                    no_text,
                    unread,
                } if self.search.is_under_way(generation) => {
                    received.search = true;
                    let arrived = self.search.done(cut_short, no_text, unread);
                    received.arrived = arrived.or(received.arrived);
                }
                // Of an earlier query.
                SearchUpdate::Page { .. } | SearchUpdate::Done { .. } => {}
                SearchUpdate::Text {
                    page,
                    text,
                    transform,
                } => {
                    // Else read before the page last turned.
                    if transform == transforms.get(page) {
                        self.texts.insert(page, text);
                        received.pages.push(page);
                    }
                }
                SearchUpdate::Counts(counted) => {
                    self.counts = Some(counted);
                    received.counts = true;
                }
                SearchUpdate::Anchored { asked, answer } => self.anchored.push((asked, answer)),
            }
        }
        received
    }

    pub fn search(&self) -> &Search {
        &self.search
    }

    /// Notes the `text` of the search field at the time `now`: seconds by any
    /// clock that never goes back. Returns the seconds until it is to be
    /// searched, if it is. The app then calls this again with the same text,
    /// and [`start_search`](Self::start_search) once that says 0 or less.
    pub fn edit_query(&mut self, text: &str, now: f64) -> Option<f64> {
        self.search.edited(text, now)
    }

    /// Searches the noted text from `from_page`, or clears the search if it
    /// is empty; `first` says what to do with the first hit.
    pub fn start_search(&mut self, from_page: usize, first: First) {
        self.search
            .start(from_page, first, thread_of(&mut self.reader));
    }

    /// Clears the search and forgets the text, as Esc does.
    pub fn clear_search(&mut self) {
        self.search.clear(thread_of(&mut self.reader));
    }

    /// Runs the search again, if there is one, in a new version. The view
    /// stays, unless the text was edited during the typing delay or the search
    /// was still on its way to its first jump: then it jumps to its first hit,
    /// as the delay would have, or, for a step back still to come, to the hit
    /// before the page. Returns whether the text searched is new, a query of
    /// its own rather than the old one again.
    pub fn rerun_search(&mut self, from_page: usize) -> bool {
        self.search.rerun(from_page, thread_of(&mut self.reader))
    }

    /// Makes hit `index` current, whatever the search was still to do with
    /// its first hit; [`hit_shown`](Self::hit_shown) then says that the view
    /// is where that put it.
    pub fn pick_hit(&mut self, index: usize) {
        self.search.pick(index);
    }

    /// The view is where the current hit put it: next and previous go from
    /// that hit rather than from the view.
    pub fn hit_shown(&mut self) {
        self.search.shown();
    }

    /// The reader moved the page view: a jump still to come is dropped, and
    /// next and previous go from the view.
    pub fn reader_moved(&mut self) {
        self.search.reader_moved();
    }

    /// Asks for the document's word and character counts, once: a new version
    /// is counted too.
    pub fn count(&mut self) {
        if self.counting {
            return;
        }
        self.counting = true;
        if let Some(reader) = &self.reader {
            reader.thread.count();
        }
    }

    /// What has been counted; `None` until that has come.
    pub fn counts(&self) -> Option<Counted> {
        self.counts
    }

    /// The text of the pages in use.
    pub fn texts(&self) -> &Texts {
        &self.texts
    }

    /// Asks for `page`'s text unless it was asked for already, and notes that
    /// the reader can reach it: what was wanted longest ago is let go first.
    pub fn want_text(&mut self, page: usize) {
        self.texts.want(page, |page| {
            if let Some(reader) = &self.reader {
                reader.thread.request_text(page);
            }
        });
    }

    /// Lets go of text over the limit, but not of pages in view or `pinned`.
    pub fn trim_texts(&mut self, in_view: Range<usize>, pinned: impl Fn(usize) -> bool) {
        for page in self.texts.evict(in_view, pinned) {
            self.reread(page);
        }
    }

    /// Keeps at most `bytes` of page text beyond what is in use, instead of
    /// [`TEXT_BUDGET`](crate::TEXT_BUDGET).
    pub fn set_text_budget(&mut self, bytes: usize) {
        self.texts.set_budget(bytes);
    }

    /// The pages `turned` have other transforms now, already changed in what
    /// [`Source::transforms`] shares: their text is read again
    /// and, if one had hits, so is the search, from `from_page`.
    pub fn pages_turned(&mut self, turned: &[usize], from_page: usize) {
        for &page in turned {
            self.texts.forget(page);
            self.reread(page);
        }
        let had_hits = |&page: &usize| !self.search.hits().on_page(page).is_empty();
        if turned.iter().any(had_hits) {
            (self.search).rerun_keeping(from_page, thread_of(&mut self.reader));
        }
    }

    /// Asks the text thread to give a quote to those of `highlights` that may
    /// take one; the answer comes through
    /// [`take_anchored`](Self::take_anchored). `false` without anything to
    /// read.
    pub fn quote(&self, highlights: Vec<Annotation>) -> bool {
        let Some(reader) = &self.reader else {
            return false;
        };
        reader.thread.anchor(highlights, true, false);
        true
    }

    /// See [`TextSearcher::find_again`].
    pub fn find_again(
        &self,
        highlights: Vec<Annotation>,
        steps: Vec<Annotation>,
        unread: Vec<usize>,
    ) -> bool {
        let Some(reader) = &self.reader else {
            return false;
        };
        reader.thread.find_again(highlights, steps, unread);
        true
    }

    /// The answers about highlights that came since last asked, each with the
    /// list that was asked about.
    pub fn take_anchored(&mut self) -> Vec<(Vec<Annotation>, Anchored)> {
        std::mem::take(&mut self.anchored)
    }

    /// Whether no answer comes, as the last [`receive`](Self::receive) found
    /// out: the document couldn't be opened, or there is nothing to read. Ask
    /// after each `receive`, also one that took in nothing.
    pub fn is_gone(&self) -> bool {
        (self.reader.as_ref()).is_none_or(|reader| reader.thread.is_gone())
    }

    /// Has the text thread read `page`'s text again when next asked.
    fn reread(&self, page: usize) {
        if let Some(reader) = &self.reader {
            reader.thread.forget(page);
        }
    }
}

/// For the tests of the apps.
#[cfg(any(test, feature = "test-util"))]
impl Session {
    pub fn put_text(&mut self, page: usize, text: Arc<PageText>) {
        self.texts.insert(page, text);
    }

    pub fn forget_texts(&mut self) {
        self.texts.reset(self.texts.page_count());
    }

    /// Only the text thread forgets it.
    pub fn forget_on_thread(&self, page: usize) {
        self.reread(page);
    }

    /// Whether the counts were asked for.
    pub fn is_counting(&self) -> bool {
        self.counting
    }
}

fn thread_of(reader: &mut Option<Reader>) -> Option<&mut TextSearcher> {
    reader.as_mut().map(|reader| &mut reader.thread)
}

#[cfg(test)]
mod tests {
    use std::ops::{Deref, DerefMut};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{self, Receiver};
    use std::sync::{Condvar, Mutex};
    use std::thread;
    use std::time::Duration;

    use noido_core::{Caret, HighlightColour, PageTextState, PageTransform};
    use noido_engine::{Document, EngineError, Glyph, PixelRect, Rgba8Image, Rotation, Size};
    use noido_text::testing;

    use super::*;
    use crate::Progress;

    /// A passing test never waits for it: it only stops a hang.
    const HANG: Duration = Duration::from_secs(30);

    /// A document of lines of text. While it is held, no text is read.
    #[derive(Clone, Default)]
    struct Lines {
        pages: Vec<Vec<String>>,
        unreadable: Option<usize>,
        held: Arc<(Mutex<bool>, Condvar)>,
        /// How many times a page's text was asked for.
        reads: Arc<AtomicUsize>,
    }

    impl Lines {
        fn new(pages: &[&str]) -> Self {
            let lines = |page: &&str| page.lines().map(str::to_owned).collect();
            Self {
                pages: pages.iter().map(lines).collect(),
                ..Self::default()
            }
        }

        fn hold(&self, held: bool) {
            *self.held.0.lock().unwrap() = held;
            self.held.1.notify_all();
        }

        /// Waits until the text thread is at a page's text.
        fn until_reading(&self) {
            let start = std::time::Instant::now();
            while self.reads.load(Ordering::SeqCst) == 0 {
                assert!(start.elapsed() < HANG, "nothing was read");
                thread::sleep(Duration::from_millis(1));
            }
        }
    }

    impl PdfEngine for Lines {
        fn open(&self, _: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
            Ok(Box::new(self.clone()))
        }
    }

    impl Document for Lines {
        fn page_count(&self) -> usize {
            self.pages.len()
        }

        fn page_size(&self, _: usize) -> Result<Size, EngineError> {
            Ok(Size {
                width: 612.0,
                height: 792.0,
            })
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

    /// A session with what wakes its app.
    struct Open {
        session: Session,
        transforms: Transforms,
        wakes: Receiver<()>,
    }

    impl Open {
        fn change_to(&mut self, engine: &Lines) {
            self.session.replace(source(engine, &self.transforms));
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

    fn source(engine: &Lines, transforms: &Transforms) -> Source {
        Source {
            engine: Arc::new(engine.clone()),
            bytes: PdfBytes::default(),
            transforms: transforms.clone(),
            page_count: engine.pages.len(),
        }
    }

    fn reading(engine: &Lines) -> Open {
        let (woke, wakes) = mpsc::channel();
        let wake = move || {
            // The test may be over.
            let _ = woke.send(());
        };
        let mut session = Session::new(engine.pages.len(), Arc::new(wake));
        let transforms = Transforms::default();
        session.replace(source(engine, &transforms));
        Open {
            session,
            transforms,
            wakes,
        }
    }

    fn session(pages: &[&str]) -> Open {
        reading(&Lines::new(pages))
    }

    /// Takes in answers until `done`, and returns all there was to say.
    fn until(s: &mut Open, done: impl Fn(&Session) -> bool) -> Received {
        let mut all = Received::default();
        loop {
            let new = s.receive();
            all.arrived = new.arrived.or(all.arrived);
            all.search |= new.search;
            all.pages.extend(new.pages);
            all.counts |= new.counts;
            if done(s) {
                return all;
            }
            s.wakes.recv_timeout(HANG).expect("not woken");
        }
    }

    fn finished(s: &Session) -> bool {
        s.search().progress().is_some_and(|p| p.finished)
    }

    /// The text of `page`, if it is there.
    fn text_of(s: &Session, page: usize) -> Option<String> {
        match s.texts().get(page) {
            PageTextState::Known(text) => Some(text.text().to_owned()),
            PageTextState::Unknown => None,
        }
    }

    fn search(s: &mut Session, text: &str) {
        s.edit_query(text, 0.0);
        s.start_search(0, First::Jump);
    }

    fn turned() -> PageTransform {
        PageTransform {
            rotation: Rotation::R90,
            ..PageTransform::default()
        }
    }

    fn is_send<T: Send>() {}

    #[test]
    fn a_session_can_go_to_another_thread() {
        is_send::<Session>();
    }

    #[test]
    fn a_search_finds_its_hits() {
        let mut s = session(&["a cat", "a dog", "the cat"]);
        search(&mut s, "cat");
        let seen = until(&mut s, finished);
        assert_eq!(seen.arrived, Some(Arrived::Jump));
        assert!(seen.search);
        assert_eq!(s.search().hits().len(), 2);
        let all = Progress {
            pages_searched: 3,
            finished: true,
            ..Progress::default()
        };
        assert_eq!(s.search().progress(), Some(all));
    }

    #[test]
    fn progress_says_why_there_may_be_more() {
        let mut s = session(&["a cat"]);
        assert_eq!(s.search().progress(), None);
        let searched = |engine: &Lines| {
            let mut s = reading(engine);
            search(&mut s, "a");
            until(&mut s, finished);
            let p = s.search().progress().unwrap();
            (p.cut_short, p.unread, p.no_text)
        };
        assert_eq!(searched(&Lines::new(&["a cat"])), (false, false, false));

        // More than `MAX_HITS`.
        let full = vec!["a".repeat(70); 40].join("\n");
        assert_eq!(
            searched(&Lines::new(&[full.as_str(); 3])),
            (true, false, false)
        );

        let mut broken = Lines::new(&["a cat", "a dog"]);
        broken.unreadable = Some(1);
        assert_eq!(searched(&broken), (false, true, false));

        assert_eq!(searched(&Lines::new(&["", ""])), (false, false, true));

        search(&mut s, "a");
        s.clear_search();
        assert_eq!(s.search().progress(), None);
    }

    #[test]
    fn text_that_came_is_told_by_its_page() {
        let mut s = session(&["a cat", "a dog"]);
        s.want_text(1);
        assert_eq!(text_of(&s, 1), None);
        let seen = until(&mut s, |s| text_of(s, 1).is_some());
        assert_eq!(seen.pages, [1]);
        assert!(!seen.search && !seen.counts);
        assert_eq!(text_of(&s, 1).unwrap(), "a dog");
    }

    #[test]
    fn text_of_a_page_that_has_turned_since_is_not_kept() {
        let mut s = session(&["a cat"]);
        s.want_text(0);
        // It is read, and on its way, before the page turns.
        s.wakes.recv_timeout(HANG).expect("not woken");
        s.transforms.set(0, turned());
        s.pages_turned(&[0], 0);
        assert_eq!(s.receive(), Received::default());
        assert_eq!(text_of(&s, 0), None);

        s.want_text(0);
        let seen = until(&mut s, |s| text_of(s, 0).is_some());
        assert_eq!(seen.pages, [0]);
        let PageTextState::Known(text) = s.texts().get(0) else {
            panic!("no text");
        };
        // The first letter was at 72 from the left and 92 from the top.
        let first = text.rects(0..1)[0];
        assert!((first.y - 72.0).abs() < 1.0, "{first:?}");
        assert!((first.x + first.width - 700.0).abs() < 1.0, "{first:?}");
    }

    #[test]
    fn nothing_of_the_old_version_turns_up_in_the_new_one() {
        let engine = Lines::new(&["a cat"]);
        let mut s = reading(&engine);
        let cat = Annotation::new(
            Caret { page: 0, char: 2 },
            Caret { page: 0, char: 5 },
            HighlightColour::Yellow,
        );
        // An answer that the app hasn't taken yet.
        assert!(s.quote(vec![cat]));
        until(&mut s, |s| !s.anchored.is_empty());
        // And others on their way.
        engine.reads.store(0, Ordering::SeqCst);
        engine.hold(true);
        search(&mut s, "cat");
        s.want_text(0);
        engine.until_reading();
        s.change_to(&Lines::new(&["a dog"]));
        engine.hold(false);

        assert!(s.take_anchored().is_empty());
        s.want_text(0);
        assert!(!s.rerun_search(0));
        until(&mut s, |s| finished(s) && text_of(s, 0).is_some());
        assert_eq!(text_of(&s, 0).unwrap(), "a dog");
        assert!(s.search().hits().is_empty());
        assert!(s.take_anchored().is_empty());
    }

    #[test]
    fn a_new_version_may_have_more_pages() {
        let mut s = session(&["a cat"]);
        s.change_to(&Lines::new(&["a cat", "a dog"]));
        s.want_text(1);
        until(&mut s, |s| text_of(s, 1).is_some());
    }

    #[test]
    fn a_new_version_may_have_text_after_all() {
        let mut s = session(&[""]);
        search(&mut s, "cat");
        until(&mut s, finished);
        assert!(s.search().no_text());
        s.change_to(&Lines::new(&["a cat"]));
        assert!(!s.search().no_text());
    }

    #[test]
    fn the_counts_are_asked_for_again_in_a_new_version() {
        let mut s = session(&["a cat"]);
        assert_eq!(s.counts(), None);
        s.count();
        until(&mut s, |s| s.counts().is_some());
        assert_eq!(s.counts().unwrap().total.words, 2);

        s.change_to(&Lines::new(&["not a dog"]));
        assert_eq!(s.counts(), None);
        loop {
            let seen = s.receive();
            assert_eq!(seen.counts, s.counts().is_some());
            if seen.counts {
                break;
            }
            s.wakes.recv_timeout(HANG).expect("not woken");
        }
        assert_eq!(s.counts().unwrap().total.words, 3);
        assert!(!s.receive().counts);
    }

    struct Closed;

    impl PdfEngine for Closed {
        fn open(&self, _: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
            Err(EngineError::Open("no".into()))
        }
    }

    #[test]
    fn a_document_that_cannot_be_opened_is_gone_after_a_wake() {
        let mut s = session(&["a cat"]);
        s.replace(Source {
            engine: Arc::new(Closed),
            bytes: PdfBytes::default(),
            transforms: Transforms::default(),
            page_count: 1,
        });
        s.want_text(0);
        assert!(!s.is_gone());
        until(&mut s, Session::is_gone);
    }

    #[test]
    fn a_session_without_anything_to_read_answers_nothing() {
        let mut s = Session::new(2, Arc::new(|| panic!("woke")));
        s.want_text(0);
        s.want_text(9);
        search(&mut s, "cat");
        assert_eq!(s.receive(), Received::default());
        assert!(s.is_gone());
    }

    #[test]
    fn a_page_that_is_not_there_has_no_text() {
        let mut s = session(&["a cat"]);
        s.want_text(9);
        s.want_text(0);
        let seen = until(&mut s, |s| text_of(s, 0).is_some());
        assert_eq!(seen.pages, [0]);
    }

    #[test]
    fn a_wake_comes_from_another_thread_and_may_come_under_the_lock() {
        let (woke, wakes) = mpsc::channel();
        let wake = move || {
            let _ = woke.send(thread::current().id());
        };
        let engine = Lines::new(&["a cat"]);
        let session = Mutex::new(Session::new(1, Arc::new(wake)));
        let mut locked = session.lock().unwrap();
        locked.replace(source(&engine, &Transforms::default()));
        locked.want_text(0);
        let by = wakes.recv_timeout(HANG).expect("not woken");
        assert_ne!(by, thread::current().id());
        assert_eq!(locked.receive().pages, [0]);
        assert_eq!(text_of(&locked, 0).unwrap(), "a cat");
        drop(locked);
        assert!(wakes.try_iter().all(|by| by != thread::current().id()));
    }

    #[test]
    fn text_over_the_limit_is_let_go_and_asked_for_again() {
        let engine = Lines::new(&["a cat", "a dog"]);
        let mut s = reading(&engine);
        s.set_text_budget(1);
        s.want_text(0);
        s.want_text(1);
        until(&mut s, |s| {
            text_of(s, 0).is_some() && text_of(s, 1).is_some()
        });
        s.trim_texts(1..2, |_| false);
        assert_eq!(text_of(&s, 0), None);
        assert!(text_of(&s, 1).is_some());
        s.want_text(0);
        until(&mut s, |s| text_of(s, 0).is_some());
        // The thread had let go of it too.
        assert_eq!(engine.reads.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn a_turned_page_keeps_the_current_hit() {
        let mut s = session(&["a cat", "the cat"]);
        search(&mut s, "cat");
        until(&mut s, finished);
        s.pick_hit(1);
        s.hit_shown();
        let flat = s.search().hits().get(1).unwrap().text.rects[0];
        s.transforms.set(1, turned());
        s.pages_turned(&[1], 0);
        assert!(!finished(&s), "not searched again");
        let seen = until(&mut s, finished);
        assert_eq!(seen.arrived, None);
        assert_eq!(s.search().hits().current(), Some(1));
        assert!(s.search().at_hit());
        assert_ne!(s.search().hits().get(1).unwrap().text.rects[0], flat);
    }

    #[test]
    fn a_turned_page_without_hits_leaves_the_search_alone() {
        let mut s = session(&["a cat", "a dog"]);
        search(&mut s, "cat");
        until(&mut s, finished);
        s.transforms.set(1, turned());
        s.pages_turned(&[1], 0);
        assert!(finished(&s));
    }
}
