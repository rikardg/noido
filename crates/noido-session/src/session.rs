//! One open document, for an app to call.

use std::ops::Range;
use std::sync::Arc;

use noido_engine::{LocationMap, PdfBytes, PdfEngine, Size};
use noido_render::{Counted, SearchUpdate, TextSearcher, Transforms};
use noido_state::{DocKey, DocState};
#[cfg(any(test, feature = "test-util"))]
use noido_text::PageText;

use crate::highlights::Highlights;
use crate::saving::Saving;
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
    /// The size of each page, neither turned nor scaled. They have to be those
    /// that the app shows the pages by, also for a page whose own size can't be
    /// read: points on it would be off otherwise.
    pub page_sizes: Vec<Size>,
    /// Where the pages' characters sit in the document's parts.
    pub locations: Arc<LocationMap>,
    /// The key of the layout that the pages are in, from
    /// `Document::layout_key`.
    pub layout_key: Option<String>,
}

/// Why a session reads something else.
#[derive(Clone, Debug)]
pub enum Change {
    /// The same text on other pages. Highlights keep their places in it.
    LaidOut,
    /// Other text: the file was edited, and is known by this key now. The
    /// highlights are looked for in it.
    Edited(DocKey),
    /// Another document. The highlights, Undo and the note being written go:
    /// what isn't saved of them is lost, so call [`Session::save_and_wait`]
    /// first. Nothing is saved until [`Session::keep_in`] or
    /// [`Session::restore_moved`] takes those of the new one.
    Other,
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
    /// The document couldn't be written to the disk. That is tried again, but
    /// not told again before a save has landed.
    pub save_failed: bool,
}

/// The thread that reads the document's text, and the turns it reads by.
pub(crate) struct Reader {
    pub(crate) thread: TextSearcher,
    transforms: Transforms,
    /// See [`Source::page_sizes`].
    page_sizes: Vec<Size>,
}

/// One open document, without its pages on the screen.
///
/// It does nothing by itself: the reading is done on the text thread, and
/// there is no timer. Any thread may call it, one at a time. No call waits
/// for the text of a page: what isn't there yet is asked for, the app is woken
/// when it may have come, and [`receive`](Self::receive) takes it in. Only
/// [`save_and_wait`](Self::save_and_wait) and [`wait_saved`](Self::wait_saved)
/// wait for the disk.
///
/// Dropping it closes the document and saves nothing: call
/// [`save`](Self::save) or [`save_and_wait`](Self::save_and_wait) first. What
/// they have queued still reaches the disk. The app keeps a clone of the
/// [`Store`](noido_state::Store) for as long as it runs: dropping the last one
/// waits for all that is queued.
///
/// There is to be only one session at a time for a path that is saved: each
/// would write over what the other has saved.
pub struct Session {
    pub(crate) wake: Wake,
    /// `None` until there is something to read.
    pub(crate) reader: Option<Reader>,
    search: Search,
    pub(crate) texts: Texts,
    pub(crate) locations: Arc<LocationMap>,
    /// See [`Source::layout_key`].
    pub(crate) layout_key: Option<String>,
    pub(crate) highlights: Highlights,
    /// What the app has saved beside the highlights.
    pub(crate) state: Option<DocState>,
    /// `None` for a document that isn't saved.
    pub(crate) saving: Option<Saving>,
    /// Whether the counts were asked for, so that they are in a new version
    /// too.
    counting: bool,
    counts: Option<Counted>,
}

impl Session {
    /// A document of `page_count` pages, without anything to read. Call
    /// [`replace`](Self::replace) with [`Change::Other`] next, and then
    /// [`keep_in`](Self::keep_in) if it is to be saved.
    pub fn new(page_count: usize, locations: Arc<LocationMap>, wake: Wake) -> Session {
        Session {
            wake,
            reader: None,
            search: Search::new(),
            texts: Texts::new(page_count),
            locations,
            layout_key: None,
            highlights: Highlights::default(),
            state: None,
            saving: None,
            counting: false,
            counts: None,
        }
    }

    /// Reads `source` from now on. Page text, counts and answers of the old
    /// one go. Hits stay until [`rerun_search`](Self::rerun_search), which has
    /// to follow: a search under way ends here. What becomes of the highlights
    /// depends on [`change`](Change).
    pub fn replace(&mut self, source: Source, change: Change) {
        // While the old text is still at hand.
        let relocate = self.before_text(&change);
        self.before_saves(change);
        let Source {
            engine,
            bytes,
            transforms,
            page_sizes,
            locations,
            layout_key,
        } = source;
        let wake = self.wake.clone();
        let waker = Box::new(move || wake());
        let thread = TextSearcher::start(engine, bytes, transforms.clone(), waker);
        if self.counting {
            thread.count();
        }
        self.counts = None;
        self.texts.reset(page_sizes.len());
        self.search.document_changed();
        // With the old thread go its answers still on their way.
        self.reader = Some(Reader {
            thread,
            transforms,
            page_sizes,
        });
        self.locations = locations;
        self.layout_key = layout_key;
        if let Some(relocate) = relocate {
            self.look(relocate, Vec::new());
        }
    }

    /// Takes in what the text thread has answered, and whether a save failed.
    pub fn receive(&mut self) -> Received {
        let mut received = Received {
            save_failed: self.take_save_failure(),
            ..Received::default()
        };
        let Some(Reader {
            thread, transforms, ..
        }) = &self.reader
        else {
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
                SearchUpdate::Anchored { asked, answer } => {
                    self.highlights.answered(&asked, answer)
                }
            }
        }
        if thread.is_gone() && self.search.is_unfinished() {
            received.search = true;
            received.arrived = self.search.ended().or(received.arrived);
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

    /// The size of `page` as it is shown, turned and scaled.
    pub fn page_size(&self, page: usize) -> Option<Size> {
        let reader = self.reader.as_ref()?;
        let size = *reader.page_sizes.get(page)?;
        Some(reader.transforms.get(page).size(size))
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

    /// Lets go of page text but for the pages that are `needed`, and has the
    /// text thread close its document until it is needed again. Hits,
    /// highlights, counts and Undo stay. Call
    /// [`save_and_wait`](Self::save_and_wait) first: it takes the quotes of new
    /// highlights from the text at hand.
    ///
    /// Text that was asked for still comes. What was let go of comes again with
    /// [`want_text`](Self::want_text).
    pub fn release_memory(&mut self, needed: impl Fn(usize) -> bool) {
        self.texts.keep(needed);
        if let Some(reader) = &self.reader {
            reader.thread.release();
        }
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

    /// Whether no answer comes, as the last [`receive`](Self::receive) found
    /// out: the document couldn't be opened, or there is nothing to read. Ask
    /// after each `receive`, also one that took in nothing.
    pub fn is_gone(&self) -> bool {
        (self.reader.as_ref()).is_none_or(|reader| reader.thread.is_gone())
    }

    /// Where the pages' characters sit in the document's parts.
    pub fn locations(&self) -> &Arc<LocationMap> {
        &self.locations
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
    use std::sync::Mutex;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::thread;

    use noido_core::{Caret, HighlightColour, PageTextState, PageTransform};
    use noido_engine::Rotation;

    use super::*;
    use crate::Progress;
    use crate::testing::{
        Closed, HANG, Lines, Open, PAGE, an_edit, reading, session, source, until,
    };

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
        let at = |char| Caret { page: 0, char };
        s.add_highlight(at(2), at(5), HighlightColour::Yellow);
        // An answer that the app hasn't taken yet.
        until(&mut s, Session::has_found);
        // And others on their way.
        engine.reads.store(0, Ordering::SeqCst);
        engine.hold(true);
        search(&mut s, "cat");
        s.want_text(0);
        engine.until_reading();
        s.change_to(&Lines::new(&["a dog"]), Change::Other);
        engine.hold(false);

        assert!(!s.has_found());
        s.want_text(0);
        assert!(!s.rerun_search(0));
        until(&mut s, |s| finished(s) && text_of(s, 0).is_some());
        assert_eq!(text_of(&s, 0).unwrap(), "a dog");
        assert!(s.search().hits().is_empty());
        assert!(!s.has_found());
    }

    #[test]
    fn a_new_version_may_have_more_pages() {
        let mut s = session(&["a cat"]);
        s.change_to(&Lines::new(&["a cat", "a dog"]), an_edit());
        s.want_text(1);
        until(&mut s, |s| text_of(s, 1).is_some());
    }

    #[test]
    fn a_new_version_may_have_text_after_all() {
        let mut s = session(&[""]);
        search(&mut s, "cat");
        until(&mut s, finished);
        assert!(s.search().no_text());
        s.change_to(&Lines::new(&["a cat"]), an_edit());
        assert!(!s.search().no_text());
    }

    #[test]
    fn the_counts_are_asked_for_again_in_a_new_version() {
        let mut s = session(&["a cat"]);
        assert_eq!(s.counts(), None);
        s.count();
        until(&mut s, |s| s.counts().is_some());
        assert_eq!(s.counts().unwrap().total.words, 2);

        s.change_to(&Lines::new(&["not a dog"]), an_edit());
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

    #[test]
    fn a_document_that_cannot_be_opened_is_gone_after_a_wake() {
        let mut s = session(&["a cat"]);
        s.replace(
            Source {
                engine: Arc::new(Closed),
                bytes: PdfBytes::default(),
                transforms: Transforms::default(),
                page_sizes: vec![PAGE],
                locations: Arc::default(),
                layout_key: None,
            },
            an_edit(),
        );
        s.want_text(0);
        assert!(!s.is_gone());
        until(&mut s, Session::is_gone);
    }

    const UNREADABLE: &str = "The document couldn't be read";

    /// A search of a document that can't be opened again once it was closed
    /// to save memory.
    fn search_unreadable() -> Open {
        let mut s = shown(&["a cat", "a dog"]);
        s.release_memory(|_| false);
        until_closed(&s);
        s.lines.broken.store(true, Ordering::SeqCst);
        s.edit_query("cat", 0.0);
        s.start_search(1, First::Jump);
        let seen = until(&mut s, |s| s.search().progress().unwrap().finished);
        assert!(seen.search, "the app is told");
        assert!(s.is_gone());
        s
    }

    #[test]
    fn a_search_ends_when_the_document_cannot_be_opened_again() {
        let mut s = search_unreadable();
        let expected = crate::Progress {
            finished: true,
            unreadable: true,
            ..Default::default()
        };
        assert_eq!(s.search().progress(), Some(expected));
        assert_eq!(s.search().status(2), UNREADABLE);
        assert_eq!(s.search().counter(), "Incomplete");
        assert_eq!(s.search().counter_means().as_deref(), Some(UNREADABLE));
        // Once is enough.
        assert_eq!(s.receive(), Received::default());
    }

    /// No wake comes any more that would end it.
    #[test]
    fn a_search_after_that_ends_at_once() {
        let mut s = search_unreadable();
        s.edit_query("dog", 1.0);
        s.start_search(0, First::Jump);
        assert_eq!(s.search().status(2), UNREADABLE);
        s.edit_query("", 2.0);
        s.start_search(0, First::Jump);
        assert_eq!(s.search().progress(), None);
        assert_eq!(s.search().status(2), "");
        assert_eq!(s.search().counter_means(), None);
    }

    #[test]
    fn a_search_works_again_in_a_document_that_can_be_read() {
        let mut s = search_unreadable();
        s.change_to(&Lines::new(&["a cat", "a cat"]), an_edit());
        s.rerun_search(0);
        until(&mut s, |s| s.search().progress().unwrap().finished);
        assert!(!s.search().progress().unwrap().unreadable);
        assert_eq!(s.search().hits().len(), 2);
        assert_eq!(s.search().status(2), "");
    }

    #[test]
    fn a_page_has_the_size_it_is_shown_in() {
        let size = |width, height| Some(Size { width, height });
        let mut s = session(&["a cat", "a dog"]);
        assert_eq!(s.page_size(1), size(612.0, 792.0));
        assert_eq!(s.page_size(2), None);
        s.transforms.set(1, turned());
        assert_eq!(s.page_size(1), size(792.0, 612.0));
        let half = PageTransform {
            scale: 0.5,
            ..PageTransform::default()
        };
        s.transforms.set(1, half);
        assert_eq!(s.page_size(1), size(306.0, 396.0));

        let engine = Lines::new(&["a cat"]);
        let other = Source {
            page_sizes: vec![Size {
                width: 300.0,
                height: 400.0,
            }],
            ..source(&engine, &Transforms::default())
        };
        s.replace(other, an_edit());
        assert_eq!(s.page_size(0), size(300.0, 400.0));
        assert_eq!(s.page_size(1), None);
    }

    fn known(s: &Session) -> Vec<usize> {
        let is_known = |page: &usize| matches!(s.texts().get(*page), PageTextState::Known(_));
        (0..s.texts().page_count()).filter(is_known).collect()
    }

    /// Waits until the text thread has closed its document.
    fn until_closed(s: &Open) {
        let start = std::time::Instant::now();
        // What the test has, the one in `Open` and that of the thread.
        while Arc::strong_count(&s.lines.alive) > 2 {
            assert!(start.elapsed() < HANG, "the document is still open");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn shown(pages: &[&str]) -> Open {
        let mut s = session(pages);
        for page in 0..pages.len() {
            s.want_text(page);
        }
        until(&mut s, |s| known(s).len() == pages.len());
        s
    }

    #[test]
    fn released_text_is_read_again_when_wanted() {
        let mut s = shown(&["a cat", "a dog"]);
        s.release_memory(|_| false);
        assert!(known(&s).is_empty());
        until_closed(&s);
        s.want_text(1);
        until(&mut s, |s| !known(s).is_empty());
        assert_eq!(known(&s), [1]);
        assert_eq!(s.lines.opened.load(Ordering::SeqCst), 2);
        assert!(!s.is_gone());
    }

    #[test]
    fn pages_that_are_needed_keep_their_text() {
        let mut s = shown(&["a cat", "a dog", "a cow"]);
        let read = s.lines.reads.load(Ordering::SeqCst);
        s.release_memory(|page| page == 1);
        until_closed(&s);
        assert_eq!(known(&s), [1]);
        s.want_text(1);
        s.receive();
        assert_eq!(known(&s), [1]);
        assert_eq!(s.lines.reads.load(Ordering::SeqCst), read);
        assert_eq!(s.lines.opened.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn releasing_twice_is_releasing_once() {
        let mut s = shown(&["a cat"]);
        s.release_memory(|_| false);
        until_closed(&s);
        s.release_memory(|_| false);
        s.want_text(0);
        until(&mut s, |s| known(s) == [0]);
        assert_eq!(s.lines.opened.load(Ordering::SeqCst), 2);
        // Without a document there is nothing to let go of.
        let mut none = Session::new(0, Arc::default(), Arc::new(|| {}));
        none.release_memory(|_| false);
    }

    #[test]
    fn text_on_its_way_at_a_release_still_comes() {
        let engine = Lines::new(&["a cat", "a dog"]);
        engine.hold(true);
        let mut s = reading(&engine);
        s.want_text(0);
        engine.until_reading();
        s.release_memory(|_| false);
        // It is on its way: this doesn't ask for it again.
        s.want_text(0);
        engine.hold(false);
        until(&mut s, |s| known(s) == [0]);
        assert_eq!(engine.reads.load(Ordering::SeqCst), 1);
        s.release_memory(|_| false);
        assert!(known(&s).is_empty());
        s.want_text(0);
        until(&mut s, |s| known(s) == [0]);
    }

    #[test]
    fn a_session_without_anything_to_read_answers_nothing() {
        let mut s = Session::new(2, Arc::default(), Arc::new(|| panic!("woke")));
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
        let session = Mutex::new(Session::new(1, Arc::default(), Arc::new(wake)));
        let mut locked = session.lock().unwrap();
        locked.replace(source(&engine, &Transforms::default()), Change::Other);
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
