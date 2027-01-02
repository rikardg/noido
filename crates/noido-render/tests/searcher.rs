use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use noido_core::{
    AllPages, Anchored, Annotation, AnnotationTarget, HighlightColour, Location, Quote,
};
use noido_engine::{
    Document, EngineError, Glyph, LocationMap, PdfBytes, PdfEngine, PixelRect, Point, Quad,
    Rgba8Image, Run, Size,
};
use noido_render::{Counted, MAX_HITS, SearchUpdate, TextSearcher};
use noido_text::PageText;

/// A passing test never waits for it: it only stops a hang.
const HANG: Duration = Duration::from_secs(30);

/// A document whose pages each hold one line of text.
#[derive(Clone)]
struct TextEngine {
    pages: Vec<String>,
    /// A page whose text fails.
    failing: Option<usize>,
    /// A page whose text cannot be read: extracting it panics.
    panicking: Option<usize>,
    /// How often `text` was called.
    calls: Arc<AtomicUsize>,
    /// A text read that waits until the gate opens.
    gate: Option<Arc<(Mutex<bool>, Condvar)>>,
    /// The pages are one text that reflows.
    flows: bool,
    /// A page of that whose text isn't in the order of the source.
    disordered: Option<usize>,
    /// How often it was opened.
    opens: Arc<AtomicUsize>,
    /// Shared by this, the thread and each document that is open.
    alive: Arc<()>,
    /// Whether it can't be opened now.
    refuses: Arc<AtomicBool>,
}

impl TextEngine {
    fn new(pages: &[&str]) -> TextEngine {
        TextEngine {
            pages: pages.iter().map(|&p| p.to_owned()).collect(),
            failing: None,
            panicking: None,
            calls: Arc::new(AtomicUsize::new(0)),
            gate: None,
            flows: false,
            disordered: None,
            opens: Arc::default(),
            alive: Arc::default(),
            refuses: Arc::default(),
        }
    }

    /// How many documents a running thread has open.
    fn open_documents(&self) -> usize {
        Arc::strong_count(&self.alive) - 2
    }

    fn opens(&self) -> usize {
        self.opens.load(Ordering::SeqCst)
    }

    fn gated(mut self) -> TextEngine {
        self.gate = Some(Arc::default());
        self
    }

    fn open_gate(&self) {
        if let Some(gate) = &self.gate {
            *gate.0.lock().unwrap() = true;
            gate.1.notify_all();
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl PdfEngine for TextEngine {
    fn open(&self, _: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        self.opens.fetch_add(1, Ordering::SeqCst);
        if self.refuses.load(Ordering::SeqCst) {
            return Err(EngineError::Open("not now".into()));
        }
        Ok(Box::new(self.clone()))
    }
}

impl Document for TextEngine {
    fn page_count(&self) -> usize {
        self.pages.len()
    }

    fn locations(&self) -> LocationMap {
        if !self.flows {
            return LocationMap::identity();
        }
        let mut char = 0;
        let runs = |(n, page): (usize, &String)| {
            let first = char;
            let chars = page.chars().count();
            char += chars;
            let run = |start, chars| Run {
                start: Location {
                    part: 0,
                    char: start,
                },
                chars,
                drawn: chars,
                top: 92.0,
                bottom: 102.0,
            };
            if self.disordered == Some(n) {
                // As if its second half was read first.
                let half = chars / 2;
                let second = run(first + chars - half, half);
                return vec![(0, second), (half, run(first, chars - half))];
            }
            vec![(0, run(first, chars))]
        };
        LocationMap::from_disordered(self.pages.iter().enumerate().map(runs).collect())
    }

    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        // Wide enough for the page's one line: text past the page's edge
        // is left out of its text.
        let chars = self.pages.get(page).map_or(0, |p| p.chars().count());
        Ok(Size {
            width: 612.0f32.max(144.0 + chars as f32 * 5.0),
            height: 792.0,
        })
    }

    fn render_tile(&self, _: usize, _: f32, _: PixelRect) -> Result<Rgba8Image, EngineError> {
        Err(EngineError::Render("no pixels here".into()))
    }

    fn text(&self, page: usize) -> Result<Vec<Glyph>, EngineError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(gate) = &self.gate {
            let mut open = gate.0.lock().unwrap();
            while !*open {
                open = gate.1.wait(open).unwrap();
            }
        }
        assert_ne!(self.panicking, Some(page), "the text that cannot be read");
        if self.failing == Some(page) {
            return Err(EngineError::Render("broken text".into()));
        }
        // One glyph per character, 5 pt wide, at 10 pt; after a `|`, a line
        // above the page's top edge.
        let mut parts = self.pages[page].split('|');
        let on_page = parts.next().unwrap_or_default();
        let above = parts.next().unwrap_or_default();
        let line = |text: &str, y: f32| -> Vec<Glyph> {
            text.chars()
                .enumerate()
                .map(|(i, c)| {
                    let x = 72.0 + i as f32 * 5.0;
                    let p = |x, y| Point { x, y };
                    Glyph {
                        text: c.to_string(),
                        origin: p(x, y),
                        size: 10.0,
                        quad: Quad {
                            corners: [
                                p(x, y + 2.0),
                                p(x + 5.0, y + 2.0),
                                p(x + 5.0, y - 8.0),
                                p(x, y - 8.0),
                            ],
                        },
                        invisible: false,
                        run: 0,
                    }
                })
                .collect()
        };
        let mut glyphs = line(on_page, 100.0);
        glyphs.extend(line(above, -30.0));
        Ok(glyphs)
    }
}

fn start(engine: &TextEngine) -> TextSearcher {
    TextSearcher::start(
        Arc::new(engine.clone()),
        PdfBytes::default(),
        noido_render::Transforms::default(),
        Box::new(|| {}),
    )
}

/// Updates until the `Done` of `generation`, skipping other generations'.
fn until_done(searcher: &TextSearcher, generation: u64) -> Vec<SearchUpdate> {
    let deadline = Instant::now() + HANG;
    let mut updates = Vec::new();
    loop {
        match searcher.try_recv() {
            Some(update) => {
                let done =
                    matches!(update, SearchUpdate::Done { generation: g, .. } if g == generation);
                updates.push(update);
                if done {
                    return updates;
                }
            }
            None => {
                assert!(
                    Instant::now() < deadline,
                    "no Done within {HANG:?}: {updates:?}"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

/// The pages searched, in order, and the hits on each.
fn pages(updates: &[SearchUpdate]) -> Vec<(usize, usize)> {
    updates
        .iter()
        .filter_map(|u| match u {
            SearchUpdate::Page { page, hits, .. } => Some((*page, hits.len())),
            _ => None,
        })
        .collect()
}

fn wait_for(condition: impl Fn() -> bool) {
    let deadline = Instant::now() + HANG;
    while !condition() {
        assert!(
            Instant::now() < deadline,
            "condition not met within {HANG:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The counts, once they arrive: one report per walk, never a partial one.
fn until_counted(searcher: &TextSearcher) -> Counted {
    let deadline = Instant::now() + HANG;
    loop {
        while let Some(update) = searcher.try_recv() {
            if let SearchUpdate::Counts(counted) = update {
                assert!(counted.done(), "a partial report: {counted:?}");
                return counted;
            }
        }
        assert!(
            Instant::now() < deadline,
            "counts not complete within {HANG:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn counts_arrive_for_every_page() {
    let engine = TextEngine::new(&["the cat sat", "a dog"]);
    let searcher = start(&engine);
    searcher.count();
    let counted = until_counted(&searcher);
    assert_eq!(counted.pages, 2);
    assert_eq!(counted.counted, 2);
    assert_eq!(
        counted.total,
        noido_text::Counts {
            words: 5,
            chars: 16,
            chars_no_spaces: 13
        }
    );
}

#[test]
fn reading_starts_only_when_counting_is_asked() {
    let engine = TextEngine::new(&["a", "b"]);
    let searcher = start(&engine);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(engine.calls(), 0);
    searcher.count();
    wait_for(|| engine.calls() == 2);
}

#[test]
fn a_document_searched_is_counted_without_reading_again() {
    // A walk reads every page anyway; counting it on the way means Document
    // info costs nothing in reads afterwards.
    let engine = TextEngine::new(&["a", "b"]);
    let mut searcher = start(&engine);
    let generation = searcher.search("a", 0);
    until_done(&searcher, generation);
    searcher.count();
    let counted = until_counted(&searcher);
    assert_eq!(counted.counted, 2);
    assert_eq!(engine.calls(), 2, "the pages were read again");
}

#[test]
fn a_page_read_for_a_search_is_not_kept() {
    let engine = TextEngine::new(&["the cat", "the cat sat"]);
    let mut searcher = start(&engine);
    let generation = searcher.search("cat", 0);
    until_done(&searcher, generation);
    assert_eq!(engine.calls(), 2);
    // Asking for a page the walk read reads it again: the walk holds
    // nothing, so a book does not stay in memory after a query.
    searcher.request_text(0);
    wait_for(|| engine.calls() == 3);
}

#[test]
fn a_page_the_app_asked_for_is_kept_through_a_search() {
    let engine = TextEngine::new(&["the cat", "the cat sat"]);
    let mut searcher = start(&engine);
    searcher.request_text(0);
    wait_for(|| engine.calls() == 1);
    let generation = searcher.search("cat", 0);
    until_done(&searcher, generation);
    assert_eq!(engine.calls(), 2, "the page on screen was read again");
    // And it is still there: the walk left what the app holds alone.
    searcher.request_text(0);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(engine.calls(), 2);
}

#[test]
fn a_second_search_reads_the_pages_again() {
    let engine = TextEngine::new(&["the cat", "the cat sat", "a cat"]);
    let mut searcher = start(&engine);
    let generation = searcher.search("cat", 0);
    until_done(&searcher, generation);
    assert_eq!(engine.calls(), 3);
    let generation = searcher.search("dog", 0);
    until_done(&searcher, generation);
    assert_eq!(engine.calls(), 6, "the walk kept what it read");
}

#[test]
fn a_page_read_again_keeps_its_counts() {
    // A reshape re-reads the page's text; it does not change what the page
    // says, so the counts stay and nothing is reported afresh.
    let engine = TextEngine::new(&["a b", "c"]);
    let searcher = start(&engine);
    searcher.count();
    until_counted(&searcher);
    assert_eq!(engine.calls(), 2);
    searcher.forget(0);
    searcher.request_text(0);
    wait_for(|| engine.calls() == 3);
    std::thread::sleep(Duration::from_millis(50));
    while let Some(update) = searcher.try_recv() {
        assert!(!matches!(update, SearchUpdate::Counts(_)), "counted again");
    }
}

#[test]
fn a_page_that_cannot_be_read_is_counted_as_empty() {
    let mut engine = TextEngine::new(&["a b", "c d"]);
    engine.failing = Some(1);
    let searcher = start(&engine);
    searcher.count();
    let counted = until_counted(&searcher);
    assert_eq!(counted.counted, 2);
    assert_eq!(counted.total.words, 2);
}

#[test]
fn a_panicking_page_is_counted_as_empty() {
    let mut engine = TextEngine::new(&["a b", "c d"]);
    engine.panicking = Some(1);
    let searcher = start(&engine);
    searcher.count();
    let counted = until_counted(&searcher);
    assert_eq!(counted.counted, 2);
    assert_eq!(counted.total.words, 2);
}

#[test]
fn a_page_with_no_text_counts_zero() {
    let engine = TextEngine::new(&["", "a"]);
    let searcher = start(&engine);
    searcher.count();
    let counted = until_counted(&searcher);
    assert_eq!(
        counted.total,
        noido_text::Counts {
            words: 1,
            chars: 1,
            chars_no_spaces: 1
        }
    );
}

#[test]
fn a_page_boundary_breaks_a_word() {
    // The hyphen at the foot of page 0 ends its word instead of joining
    // page 1's first: counts are kept per page.
    let engine = TextEngine::new(&["statis-", "tics"]);
    let searcher = start(&engine);
    searcher.count();
    let counted = until_counted(&searcher);
    assert_eq!(counted.total.words, 2);
    assert_eq!(counted.total.chars, 11);
}

#[test]
fn a_page_whose_read_is_asked_for_first_is_counted_too() {
    // Opening Document info asks for the counts while the visible page's
    // text — read on open, for picking — is still on its way.
    let engine = TextEngine::new(&["a b"]).gated();
    let searcher = start(&engine);
    searcher.count();
    searcher.request_text(0);
    std::thread::sleep(Duration::from_millis(20));
    engine.open_gate();
    let counted = until_counted(&searcher);
    assert_eq!(counted.total.words, 2);
}

#[test]
fn a_document_with_no_pages_is_counted_at_once() {
    let engine = TextEngine::new(&[]);
    let searcher = start(&engine);
    searcher.count();
    let counted = until_counted(&searcher);
    assert_eq!(counted.pages, 0);
    assert!(counted.done());
    assert_eq!(counted.total, noido_text::Counts::default());
}

#[test]
fn nothing_extracted_until_asked() {
    let engine = TextEngine::new(&["a", "b", "c"]);
    let _searcher = start(&engine);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(engine.calls(), 0);
}

#[test]
fn search_starts_at_from_page_and_wraps() {
    let engine = TextEngine::new(&["a", "b", "c", "d", "e"]);
    let mut searcher = start(&engine);
    let generation = searcher.search("x", 3);
    let updates = until_done(&searcher, generation);
    assert_eq!(
        pages(&updates).iter().map(|&(p, _)| p).collect::<Vec<_>>(),
        [3, 4, 0, 1, 2]
    );
    assert!(matches!(
        updates.last(),
        Some(SearchUpdate::Done {
            cut_short: false,
            ..
        })
    ));
}

/// Whether a search in `engine` says there is no text to search.
fn no_text(engine: &TextEngine) -> bool {
    let mut searcher = start(engine);
    let generation = searcher.search("cat", 0);
    match until_done(&searcher, generation).last() {
        Some(SearchUpdate::Done { no_text, .. }) => *no_text,
        other => panic!("not done: {other:?}"),
    }
}

#[test]
fn a_search_says_when_no_page_has_text() {
    assert!(no_text(&TextEngine::new(&["", " ", ""])));
    assert!(no_text(&TextEngine::new(&[])));
    assert!(!no_text(&TextEngine::new(&["", "", "3"])));
    assert!(!no_text(&TextEngine::new(&["a cat"])));
}

#[test]
fn a_page_that_fails_may_have_text() {
    let mut engine = TextEngine::new(&["", "", ""]);
    engine.failing = Some(1);
    assert!(!no_text(&engine));
    engine.failing = None;
    engine.panicking = Some(2);
    assert!(!no_text(&engine));
}

/// Whether the search for `query` says some page could not be read.
fn unread(searcher: &mut TextSearcher, query: &str) -> bool {
    let generation = searcher.search(query, 0);
    match until_done(searcher, generation).last() {
        Some(SearchUpdate::Done { unread, .. }) => *unread,
        other => panic!("not done: {other:?}"),
    }
}

#[test]
fn a_search_says_when_a_page_could_not_be_read() {
    let mut engine = TextEngine::new(&["cat", "", "cat"]);
    assert!(!unread(&mut start(&engine), "cat"));
    engine.failing = Some(1);
    let mut searcher = start(&engine);
    // Every search misses it, not only the one that tried it.
    assert!(unread(&mut searcher, "cat"));
    assert!(unread(&mut searcher, "dog"));
    // Also when it was tried before the search.
    let mut searcher = start(&engine);
    searcher.request_text(1);
    assert!(unread(&mut searcher, "cat"));
    engine.failing = None;
    engine.panicking = Some(2);
    assert!(unread(&mut start(&engine), "cat"));
}

#[test]
fn a_search_cut_short_has_found_text() {
    let page = "x".repeat(MAX_HITS + 1);
    assert!(!no_text(&TextEngine::new(&[&page.replace('x', "cat"), ""])));
}

/// Pages whose text the window holds, or that were counted before the
/// search, are known as well as those it reads.
#[test]
fn every_later_search_says_so_too() {
    let engine = TextEngine::new(&["", ""]);
    let mut searcher = start(&engine);
    searcher.request_text(1);
    searcher.count();
    for query in ["a", "b"] {
        let generation = searcher.search(query, 1);
        let updates = until_done(&searcher, generation);
        assert!(matches!(
            updates.last(),
            Some(SearchUpdate::Done { no_text: true, .. })
        ));
    }
}

#[test]
fn search_finds_hits_per_page() {
    let engine = TextEngine::new(&["dog", "a cat", "dog", "cat and cat", "dog"]);
    let mut searcher = start(&engine);
    let generation = searcher.search("cat", 0);
    let updates = until_done(&searcher, generation);
    assert_eq!(pages(&updates), [(0, 0), (1, 1), (2, 0), (3, 2), (4, 0)]);
    let SearchUpdate::Page { hits, .. } = &updates[1] else {
        panic!("{:?}", updates[1]);
    };
    assert_eq!(hits[0].context.text, "a cat");
    assert_eq!(hits[0].rects.len(), 1);
}

#[test]
fn newer_search_drops_older() {
    let pages: Vec<String> = (0..200).map(|i| format!("page {i} cat")).collect();
    let pages: Vec<&str> = pages.iter().map(String::as_str).collect();
    let engine = TextEngine::new(&pages);
    let mut searcher = start(&engine);
    let first = searcher.search("cat", 0);
    let second = searcher.search("page", 0);
    assert!(second > first);
    let updates = until_done(&searcher, second);
    let seen_second = updates
        .iter()
        .position(|u| matches!(u, SearchUpdate::Page { generation, .. } if *generation == second))
        .unwrap();
    for update in &updates[seen_second..] {
        let generation = match update {
            SearchUpdate::Page { generation, .. } | SearchUpdate::Done { generation, .. } => {
                *generation
            }
            SearchUpdate::Text { .. } | SearchUpdate::Counts(_) | SearchUpdate::Anchored { .. } => {
                continue;
            }
        };
        assert_eq!(generation, second);
    }
    assert_eq!(pages_of(&updates, second), 200);
}

fn pages_of(updates: &[SearchUpdate], generation: u64) -> usize {
    updates
        .iter()
        .filter(|u| matches!(u, SearchUpdate::Page { generation: g, .. } if *g == generation))
        .count()
}

#[test]
fn blank_query_sends_nothing() {
    let engine = TextEngine::new(&["a b c"]);
    let mut searcher = start(&engine);
    searcher.search("  ", 0);
    std::thread::sleep(Duration::from_millis(100));
    assert!(searcher.try_recv().is_none());
}

#[test]
fn blank_query_cancels_running_search() {
    let pages: Vec<String> = (0..2000).map(|i| format!("page {i}")).collect();
    let pages: Vec<&str> = pages.iter().map(String::as_str).collect();
    let engine = TextEngine::new(&pages);
    let mut searcher = start(&engine);
    searcher.search("page", 0);
    searcher.search("", 0);
    std::thread::sleep(Duration::from_millis(200));
    while searcher.try_recv().is_some() {}
    std::thread::sleep(Duration::from_millis(50));
    assert!(searcher.try_recv().is_none(), "search still running");
}

#[test]
fn failing_page_has_no_hits() {
    let mut engine = TextEngine::new(&["cat", "cat", "cat"]);
    engine.failing = Some(1);
    let mut searcher = start(&engine);
    let generation = searcher.search("cat", 0);
    let updates = until_done(&searcher, generation);
    assert_eq!(pages(&updates), [(0, 1), (1, 0), (2, 1)]);
}

#[test]
fn panicking_page_has_no_hits_and_is_not_extracted_again() {
    let mut engine = TextEngine::new(&["cat", "cat", "cat"]);
    engine.panicking = Some(1);

    let mut searcher = start(&engine);
    let generation = searcher.search("cat", 0);
    let updates = until_done(&searcher, generation);
    // The page's text could not be read, so it has no hits; the search went
    // on to the page after it.
    assert_eq!(pages(&updates), [(0, 1), (1, 0), (2, 1)]);

    // The failed page is remembered as having no text, so the next search
    // does not panic on it all over again: it reads the two pages it let go
    // and not the one that failed.
    let calls = engine.calls();
    let generation = searcher.search("cat", 0);
    let updates = until_done(&searcher, generation);
    assert_eq!(pages(&updates), [(0, 1), (1, 0), (2, 1)]);
    assert_eq!(
        engine.calls(),
        calls + 2,
        "the page that cannot be read was read again"
    );
}

#[test]
fn cap_cuts_short_mid_page() {
    let page = "a ".repeat(3000);
    let engine = TextEngine::new(&[&page, &page, &page]);
    let mut searcher = start(&engine);
    let generation = searcher.search("a", 0);
    let updates = until_done(&searcher, generation);
    let total: usize = pages(&updates).iter().map(|&(_, n)| n).sum();
    assert_eq!(total, MAX_HITS);
    assert_eq!(pages(&updates).len(), 2);
    assert!(matches!(
        updates.last(),
        Some(SearchUpdate::Done {
            cut_short: true,
            ..
        })
    ));
}

#[test]
fn from_page_past_end_clamps() {
    let engine = TextEngine::new(&["a", "b", "c"]);
    let mut searcher = start(&engine);
    let generation = searcher.search("b", 10);
    let updates = until_done(&searcher, generation);
    assert_eq!(pages(&updates), [(2, 0), (0, 0), (1, 1)]);
}

#[test]
fn empty_document_is_done_at_once() {
    let engine = TextEngine::new(&[]);
    let mut searcher = start(&engine);
    let generation = searcher.search("a", 0);
    let updates = until_done(&searcher, generation);
    assert_eq!(updates.len(), 1);
}

#[test]
fn a_page_asked_for_is_cached_across_searches() {
    let engine = TextEngine::new(&["a", "b", "c"]);
    let mut searcher = start(&engine);
    // The page on screen: read for the app, and kept for it.
    searcher.request_text(1);
    wait_for(|| engine.calls() == 1);
    let generation = searcher.search("a", 0);
    until_done(&searcher, generation);
    let generation = searcher.search("b", 1);
    until_done(&searcher, generation);
    assert_eq!(engine.calls(), 5, "page 1 was read again");
}

#[test]
fn wakes_per_update() {
    let engine = TextEngine::new(&["a", "b", "c"]);
    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = wakes.clone();
    let mut searcher = TextSearcher::start(
        Arc::new(engine.clone()),
        PdfBytes::default(),
        noido_render::Transforms::default(),
        Box::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }),
    );
    let generation = searcher.search("a", 0);
    let updates = until_done(&searcher, generation);
    wait_for(|| wakes.load(Ordering::SeqCst) >= updates.len());
    assert_eq!(wakes.load(Ordering::SeqCst), updates.len());
}

/// Updates until a `Text` for `page` arrives.
fn until_text(searcher: &TextSearcher, page: usize) -> Vec<SearchUpdate> {
    let deadline = Instant::now() + HANG;
    let mut updates = Vec::new();
    loop {
        match searcher.try_recv() {
            Some(update) => {
                let found = matches!(update, SearchUpdate::Text { page: p, .. } if p == page);
                updates.push(update);
                if found {
                    return updates;
                }
            }
            None => {
                assert!(Instant::now() < deadline, "no text within {HANG:?}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

#[test]
fn text_is_answered_on_request() {
    let engine = TextEngine::new(&["first", "second", "third"]);
    let searcher = start(&engine);
    searcher.request_text(2);
    let updates = until_text(&searcher, 2);
    let Some(SearchUpdate::Text { text, .. }) = updates.last() else {
        unreachable!()
    };
    assert_eq!(text.text(), "third");
    assert_eq!(engine.calls(), 1);
}

#[test]
fn text_request_jumps_ahead_of_search() {
    let pages: Vec<String> = (0..300).map(|i| format!("page {i}")).collect();
    let pages: Vec<&str> = pages.iter().map(String::as_str).collect();
    // Both are asked for before a page is read.
    let engine = TextEngine::new(&pages).gated();
    let mut searcher = start(&engine);
    let generation = searcher.search("nowhere", 0);
    searcher.request_text(299);
    engine.open_gate();
    let updates = until_done(&searcher, generation);
    let text = updates
        .iter()
        .position(|u| matches!(u, SearchUpdate::Text { page: 299, .. }))
        .expect("the text arrived");
    assert!(text < 10, "text came after {text} updates");
}

#[test]
fn text_shares_the_search_cache() {
    let engine = TextEngine::new(&["a cat", "a dog"]);
    let mut searcher = start(&engine);
    searcher.request_text(1);
    until_text(&searcher, 1);
    let generation = searcher.search("dog", 0);
    until_done(&searcher, generation);
    assert_eq!(engine.calls(), 2);
}

#[test]
fn text_request_out_of_range_is_ignored() {
    let engine = TextEngine::new(&["a"]);
    let searcher = start(&engine);
    searcher.request_text(5);
    searcher.request_text(0);
    let updates = until_text(&searcher, 0);
    assert_eq!(updates.len(), 1);
}

#[test]
fn text_leaves_out_glyphs_off_the_page() {
    let engine = TextEngine::new(&["body|printer's slug"]);
    let searcher = start(&engine);
    searcher.request_text(0);
    let updates = until_text(&searcher, 0);
    let Some(SearchUpdate::Text { text, .. }) = updates.last() else {
        unreachable!()
    };
    assert_eq!(text.text(), "body");
}

#[test]
fn forgotten_text_is_read_again_turned() {
    use noido_core::{PageTransform, Rotation};
    let bytes = PdfBytes::from(
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/text.pdf"
        ))
        .unwrap(),
    );
    let transforms = noido_render::Transforms::default();
    let searcher = TextSearcher::start(
        Arc::new(engine_hayro::HayroEngine::default()),
        bytes,
        transforms.clone(),
        Box::new(|| {}),
    );
    let text_of = |searcher: &TextSearcher| {
        let deadline = Instant::now() + HANG;
        loop {
            assert!(Instant::now() < deadline, "no text within {HANG:?}");
            match searcher.try_recv() {
                Some(SearchUpdate::Text {
                    page: 0,
                    text,
                    transform,
                }) => return (text, transform),
                _ => std::thread::sleep(Duration::from_millis(2)),
            }
        }
    };
    searcher.request_text(0);
    let (_, transform) = text_of(&searcher);
    assert_eq!(transform.rotation, Rotation::R0);
    transforms.set(
        0,
        PageTransform {
            rotation: Rotation::R90,
            ..PageTransform::default()
        },
    );
    searcher.forget(0);
    searcher.request_text(0);
    let (text, transform) = text_of(&searcher);
    assert_eq!(transform.rotation, Rotation::R90);
    let line = text.line_rect_of(0).unwrap();
    assert!(line.height > line.width, "{line:?}");
}

fn highlight(
    start: (usize, usize),
    end: (usize, usize),
    quote: Option<(&str, &str, &str)>,
) -> Annotation {
    Annotation {
        target: AnnotationTarget::Range {
            start: Location {
                part: start.0,
                char: start.1,
            },
            end: Location {
                part: end.0,
                char: end.1,
            },
        },
        colour: Some(HighlightColour::Green),
        note: None,
        quote: quote.map(|(exact, prefix, suffix)| Quote {
            exact: exact.into(),
            prefix: prefix.into(),
            suffix: suffix.into(),
        }),
        orphaned: false,
        old_place: false,
        record: noido_core::Record::default(),
    }
}

/// [`noido_core::anchor`] on fixed pages.
fn anchor(highlights: &[Annotation], texts: &[PageText], fill_missing: bool) -> Anchored {
    let locations = &LocationMap::identity();
    noido_core::anchor(
        highlights,
        &AllPages { locations, texts },
        fill_missing,
        true,
    )
}

/// The answer to the anchoring that was asked for, once it arrives.
fn until_anchored(searcher: &TextSearcher) -> (Vec<Annotation>, Anchored) {
    let deadline = Instant::now() + HANG;
    loop {
        while let Some(update) = searcher.try_recv() {
            if let SearchUpdate::Anchored { asked, answer } = update {
                return (asked, answer);
            }
        }
        assert!(Instant::now() < deadline, "no anchoring within {HANG:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// `count` pages, `page N text`, with `moved` on page 40.
fn numbered(count: usize, moved: Option<&str>) -> TextEngine {
    let mut pages: Vec<String> = (0..count).map(|i| format!("page {i} text")).collect();
    if let Some(moved) = moved {
        pages[40] = moved.into();
    }
    let pages: Vec<&str> = pages.iter().map(String::as_str).collect();
    TextEngine::new(&pages)
}

#[test]
fn anchor_answers_with_quotes_filled() {
    let engine = TextEngine::new(&["the cat sat", "a dog ran"]);
    let searcher = start(&engine);
    let asked = vec![highlight((0, 0), (0, 7), None)];
    searcher.anchor(asked.clone(), true, true);
    let (got, answer) = until_anchored(&searcher);
    assert_eq!(got, asked);
    assert_eq!(answer.items[0].quote.as_ref().unwrap().exact, "the cat");
    assert!(!answer.relocated);
}

/// Twenty pages of 18 characters each, as one text that reflows.
fn flowing() -> TextEngine {
    let pages: Vec<String> = (10..30).map(|i| format!("words of page {i}, ")).collect();
    let pages: Vec<&str> = pages.iter().map(String::as_str).collect();
    TextEngine {
        flows: true,
        ..TextEngine::new(&pages)
    }
}

/// On the characters `from..to` of a text that reflows.
fn in_flow(from: usize, to: usize, quote: Option<(&str, &str, &str)>) -> Annotation {
    highlight((0, from), (0, to), quote)
}

#[test]
fn highlights_in_text_that_reflows_take_a_quote_from_the_pages_around_them() {
    let engine = flowing();
    let searcher = start(&engine);
    // On page 10; and one that isn't asked to be checked, though its words
    // aren't there.
    let elsewhere = in_flow(0, 5, Some(("other", "", "")));
    let old = Annotation {
        old_place: true,
        ..in_flow(40, 45, None)
    };
    let asked = vec![elsewhere, old, in_flow(180, 185, None)];
    searcher.anchor(asked.clone(), true, false);
    let (_, answer) = until_anchored(&searcher);
    assert!(!answer.relocated);
    assert_eq!(answer.items[..2], asked[..2]);
    let quote = answer.items[2].quote.as_ref().unwrap();
    assert_eq!(quote.exact, "words");
    assert_eq!(quote.prefix, "s of page 18, words of page 19, ");
    assert_eq!(quote.suffix, " of page 20, words of page 21, w");
    assert!(engine.calls() <= 5, "{} page reads", engine.calls());
}

#[test]
fn no_quote_is_taken_beside_a_page_that_cannot_be_read() {
    let engine = TextEngine {
        failing: Some(9),
        ..flowing()
    };
    let searcher = start(&engine);
    let asked = vec![in_flow(180, 185, None), in_flow(270, 275, None)];
    searcher.anchor(asked, true, false);
    let (_, answer) = until_anchored(&searcher);
    assert_eq!(answer.items[0].quote, None);
    assert!(answer.items[1].quote.is_some());
}

/// The quote of "words" on page `n` of [`flowing`], if it is `words`.
fn on_flowing(n: usize, words: &str) -> Annotation {
    let prefix = format!("s of page {}, words of page {}, ", n + 8, n + 9);
    let suffix = format!(" of page {}, words of page {}, w", n + 10, n + 11);
    in_flow(n * 18, n * 18 + 5, Some((words, &prefix, &suffix)))
}

fn hidden(h: &Annotation) -> Annotation {
    Annotation {
        orphaned: true,
        ..h.clone()
    }
}

#[test]
fn a_highlight_in_text_that_reflows_goes_where_its_words_are() {
    let engine = flowing();
    let searcher = start(&engine);
    let here = on_flowing(10, "words");
    // Made when there was more before it, and on words that are gone.
    let mut moved = here.clone();
    moved.set_span(
        Location { part: 2, char: 7 },
        Location { part: 2, char: 12 },
    );
    let gone = on_flowing(5, "other");
    let bare = Annotation {
        old_place: true,
        ..in_flow(40, 45, None)
    };
    let asked = vec![
        here.clone(),
        gone.clone(),
        bare.clone(),
        hidden(&here),
        hidden(&moved),
    ];
    searcher.anchor(asked, true, true);
    let (_, answer) = until_anchored(&searcher);
    let other = Annotation {
        orphaned: true,
        ..moved
    };
    // The place is taken.
    let expected = [
        here.clone(),
        hidden(&gone),
        bare.clone(),
        here.clone(),
        other.clone(),
    ];
    assert_eq!(answer.items, expected);
    assert!(answer.relocated && !answer.unsettled);
    // What is nowhere in the text is searched for once.
    let read = engine.calls();
    searcher.anchor(vec![hidden(&gone)], true, true);
    let (_, answer) = until_anchored(&searcher);
    assert!(answer.items[0].orphaned && !answer.unsettled);
    assert_eq!(engine.calls(), read);
    // Nor for Undo, while the pages are read once for another.
    searcher.find_again(vec![other], vec![gone], Vec::new());
    let (_, answer) = until_anchored(&searcher);
    assert_eq!(answer.items, [here]);
    assert!(answer.steps[0].1.orphaned);
    let read = engine.calls() - read;
    // And the five around it for its new quote.
    assert!(read <= 20 + 5, "{read} page reads");
}

/// [`flowing`] with a page that can't be read, and one whose text isn't in
/// the order of the source.
fn flowing_without(unread: Option<usize>, disordered: Option<usize>) -> TextEngine {
    TextEngine {
        failing: unread,
        disordered,
        ..flowing()
    }
}

#[test]
fn while_text_is_missing_what_is_not_in_place_is_still_to_be_found() {
    for (unread, disordered) in [(Some(3), None), (None, Some(3)), (Some(3), Some(16))] {
        let case = format!("unread {unread:?}, disordered {disordered:?}");
        let engine = flowing_without(unread, disordered);
        let place = on_flowing(10, "words");
        let gone = on_flowing(12, "other");
        // On the page itself, and in place.
        let on_it = on_flowing(3, "words");
        let ask = |asked: &[Annotation]| {
            let searcher = start(&engine);
            searcher.anchor(asked.to_vec(), true, true);
            until_anchored(&searcher).1
        };
        let answer = ask(std::slice::from_ref(&place));
        assert_eq!(answer.items, std::slice::from_ref(&place), "{case}");
        assert!(!answer.unsettled, "{case}: all is in place");
        let answer = ask(&[place.clone(), gone.clone()]);
        assert_eq!(answer.items, [place.clone(), hidden(&gone)], "{case}");
        assert!(answer.unsettled, "{case}: it may be on that page");
        assert_eq!(answer.unread, [], "{case}: at another size it is another");
        let answer = ask(std::slice::from_ref(&on_it));
        assert_eq!(answer.items, [on_it], "{case}");
        assert!(answer.unsettled, "{case}: it wasn't checked");
        // Only where the neighbours agree on both sides.
        let mut moved = on_flowing(10, "words");
        moved.set_span(Location { part: 0, char: 1 }, Location { part: 0, char: 6 });
        let mut near = moved.clone();
        near.quote.as_mut().unwrap().suffix = " of another".into();
        assert_eq!(ask(std::slice::from_ref(&moved)).items, [place], "{case}");
        let answer = ask(std::slice::from_ref(&near));
        assert_eq!(answer.items, [hidden(&near)], "{case}");
        assert!(answer.unsettled, "{case}");
        // Without what is missing it is found.
        let searcher = start(&flowing());
        searcher.anchor(answer.items, true, true);
        let answer = until_anchored(&searcher).1;
        assert_eq!(answer.items[0].span(), on_flowing(10, "words").span());
        assert!(!answer.items[0].orphaned && !answer.unsettled);
    }
}

#[test]
fn many_highlights_in_text_that_reflows_read_each_page_once() {
    let engine = flowing();
    let searcher = start(&engine);
    // In no order, and several on a page.
    let asked: Vec<_> = (0..60)
        .map(|i| on_flowing(4 + i * 7 % 10, "words"))
        .collect();
    searcher.anchor(asked.clone(), true, true);
    let (_, answer) = until_anchored(&searcher);
    assert_eq!(answer.items, asked);
    // Two on either side.
    assert_eq!(engine.calls(), 14);
}

#[test]
fn a_page_that_cannot_be_read_hides_no_highlight_in_text_that_reflows() {
    let engine = TextEngine {
        failing: Some(9),
        ..flowing()
    };
    let searcher = start(&engine);
    // On the page, beside it, and away from it. What was hidden stays so, as
    // its words are nowhere else.
    let asked = vec![
        on_flowing(9, "words"),
        on_flowing(9, "other"),
        hidden(&on_flowing(9, "words")),
        on_flowing(10, "words"),
        on_flowing(10, "other"),
    ];
    searcher.anchor(asked.clone(), true, true);
    let (_, answer) = until_anchored(&searcher);
    assert_eq!(answer.items[..4], asked[..4]);
    assert_eq!(answer.items[4], hidden(&asked[4]));
    assert!(answer.unsettled);
    searcher.anchor(vec![asked[3].clone()], true, true);
    let (_, answer) = until_anchored(&searcher);
    assert!(answer.unsettled, "its quote is not all checked");
    searcher.anchor(vec![on_flowing(15, "words")], true, true);
    assert!(!until_anchored(&searcher).1.unsettled);
    // Undo doesn't bring back what is gone, but may what wasn't read. The
    // highlights that are listed are all in place in any case.
    for (step, gone) in [(on_flowing(15, "other"), true), (asked[0].clone(), false)] {
        searcher.find_again(vec![on_flowing(15, "words")], vec![step], Vec::new());
        let (_, answer) = until_anchored(&searcher);
        assert!(!answer.unsettled);
        assert_eq!(answer.steps[0].1.orphaned, gone);
    }
}

#[test]
fn unchanged_highlights_read_only_their_pages() {
    let engine = numbered(50, None);
    let searcher = start(&engine);
    let asked = vec![highlight((20, 0), (20, 4), Some(("page", "", " 20")))];
    searcher.anchor(asked, false, true);
    let (_, answer) = until_anchored(&searcher);
    assert!(!answer.relocated);
    assert!(engine.calls() <= 3, "{} page reads", engine.calls());
}

#[test]
fn anchoring_keeps_no_page_it_was_not_asked_for() {
    let engine = numbered(50, Some("see xyzzy now"));
    let searcher = start(&engine);
    let asked = vec![highlight((5, 0), (5, 5), Some(("xyzzy", "", "")))];
    searcher.anchor(asked, false, true);
    until_anchored(&searcher);
    let reads = engine.calls();
    searcher.request_text(7);
    wait_for(|| engine.calls() > reads);
}

#[test]
fn moved_text_is_found_by_the_walk() {
    let engine = numbered(50, Some("see xyzzy now"));
    let searcher = start(&engine);
    let asked = vec![highlight((5, 0), (5, 5), Some(("xyzzy", "", "")))];
    searcher.anchor(asked, false, true);
    let (_, answer) = until_anchored(&searcher);
    let h = &answer.items[0];
    assert_eq!(
        {
            let (s, e) = h.span();
            ((s.part, s.char), (e.part, e.char))
        },
        ((40, 4), (40, 9))
    );
    assert!(!h.orphaned);
    assert!(answer.relocated);
}

/// Its own page was read, and it isn't there: shown, it would be over other
/// text. It may be on the page that wasn't.
#[test]
fn a_highlight_that_may_be_on_an_unread_page_is_orphaned() {
    let mut engine = TextEngine::new(&["one", "two", "three"]);
    engine.failing = Some(1);
    let searcher = start(&engine);
    let asked = vec![highlight((0, 0), (0, 3), Some(("gone", "", "")))];
    searcher.anchor(asked.clone(), false, true);
    let (_, answer) = until_anchored(&searcher);
    let orphan = Annotation {
        orphaned: true,
        ..asked[0].clone()
    };
    assert_eq!(answer.items, [orphan]);
    assert_eq!(answer.unread, [1]);
}

/// Its text may well be there still, wherever else the same words are.
#[test]
fn a_highlight_on_an_unread_page_keeps_its_place() {
    let mut engine = numbered(50, Some("see xyzzy now"));
    engine.failing = Some(5);
    let searcher = start(&engine);
    let asked = vec![highlight((5, 0), (5, 5), Some(("xyzzy", "", "")))];
    searcher.anchor(asked.clone(), false, true);
    let (_, answer) = until_anchored(&searcher);
    assert_eq!(answer.items, asked);
    assert!(!answer.relocated);
    assert_eq!(answer.unread, [5]);
}

/// Its words are still there, and only its neighbours could not be read: the
/// same words with the same neighbours elsewhere don't take it away.
#[test]
fn a_highlight_beside_an_unread_page_keeps_its_place() {
    let mut engine = TextEngine::new(&["and see", "xyzzy now", "other", "and see", "xyzzy now"]);
    engine.failing = Some(0);
    let searcher = start(&engine);
    let asked = vec![highlight(
        (1, 0),
        (1, 5),
        Some(("xyzzy", "and see", " now")),
    )];
    searcher.anchor(asked.clone(), false, true);
    let (_, answer) = until_anchored(&searcher);
    assert_eq!(answer.items, asked);
    assert_eq!(answer.unread, [0]);
}

/// The page may end within a word, which the quote has whole. The hyphen
/// there is no other neighbour, unless the word went on to end otherwise.
#[test]
fn a_highlight_before_a_word_that_goes_on_on_an_unread_page_keeps_its_place() {
    let cases = [
        ("magis-", "trates", "magis-", true),
        ("magis\u{ad}", "trates", "magis\u{ad}", true),
        // The word's own hyphen, which the quote has too.
        ("Anglo-", "Saxon", "Anglo-", true),
        ("1990-", "2000", "1990-", true),
        ("well. Then", "it ran", "well-", false),
        ("magnets", "ran", "magis-", false),
    ];
    for (end, next, now, stays) in cases {
        let line = |end: &str| format!("the cat sat by {end}");
        let read = start(&TextEngine::new(&[&line(end), next]));
        read.anchor(vec![highlight((0, 4), (0, 7), None)], true, false);
        let asked = until_anchored(&read).1.items;
        assert_eq!(asked[0].quote.as_ref().unwrap().exact, "cat");

        let mut engine = TextEngine::new(&[&line(now), next]);
        engine.failing = Some(1);
        let searcher = start(&engine);
        searcher.anchor(asked.clone(), false, true);
        let (_, answer) = until_anchored(&searcher);
        assert_eq!(!answer.items[0].orphaned, stays, "{end:?}, now {now:?}");
        assert_eq!(answer.items[0].quote, asked[0].quote);
        assert_eq!(answer.unread, [1]);
    }
}

/// Both of its neighbours on its own page are others: the words that are
/// there now are another place's.
#[test]
fn the_same_words_beside_an_unread_page_are_not_enough() {
    let mut engine = TextEngine::new(&["see that one cat ran home", "gone"]);
    engine.failing = Some(1);
    let searcher = start(&engine);
    let asked = vec![highlight(
        (0, 13),
        (0, 16),
        Some(("cat", "first the ", " sat here")),
    )];
    searcher.anchor(asked, false, true);
    let (_, answer) = until_anchored(&searcher);
    assert!(answer.items[0].orphaned, "over other text");
}

#[test]
fn a_highlight_beside_an_unread_page_gets_its_quote() {
    let mut engine = TextEngine::new(&["one", "two", "three"]);
    engine.failing = Some(0);
    let searcher = start(&engine);
    searcher.anchor(vec![highlight((1, 0), (1, 3), None)], true, false);
    let (_, answer) = until_anchored(&searcher);
    assert_eq!(answer.items[0].quote.as_ref().unwrap().exact, "two");
}

/// An orphan isn't where it was: it is looked for on the pages there are.
#[test]
fn an_orphan_whose_page_cannot_be_read_is_found_elsewhere() {
    let mut engine = numbered(50, Some("see xyzzy now"));
    engine.failing = Some(5);
    let searcher = start(&engine);
    let mut orphan = highlight((5, 0), (5, 5), Some(("xyzzy", "", "")));
    orphan.orphaned = true;
    searcher.anchor(vec![orphan], false, true);
    let (_, answer) = until_anchored(&searcher);
    assert_eq!(answer.items[0].span().0.part, 40);
    assert!(!answer.items[0].orphaned);
}

/// The neighbours it had are what finds it again: none are taken from a page
/// that wasn't read.
#[test]
fn a_highlight_found_beside_an_unread_page_keeps_its_quote() {
    let mut engine = numbered(50, Some("here we see xyzzy now and again"));
    engine.failing = Some(39);
    let searcher = start(&engine);
    let asked = vec![highlight(
        (5, 0),
        (5, 5),
        Some(("xyzzy", "here we see ", " now and again")),
    )];
    searcher.anchor(asked.clone(), false, true);
    let (_, answer) = until_anchored(&searcher);
    let start = answer.items[0].span().0;
    assert_eq!((start.part, start.char), (40, 12));
    assert_eq!(answer.items[0].quote, asked[0].quote);
    assert_eq!(answer.unread, [39]);
}

/// The same words with other neighbours on one side do for a highlight whose
/// own place went. With a page that wasn't read, that place may be there.
#[test]
fn a_twin_does_not_take_a_highlight_that_may_be_on_an_unread_page() {
    let quotes = [
        ("xyzzy", "here we see ", " then"),
        ("xyzzy", "here we saw ", " now and again"),
        ("xyzzy", "here we see ", " now and again"),
        ("xyzzy", "here we see ", ""),
        ("xyzzy", "", " now and again"),
    ];
    for (broken, found) in [(true, [false, false, true, true, true]), (false, [true; 5])] {
        let mut engine = numbered(50, Some("here we see xyzzy now and again"));
        engine.failing = broken.then_some(20);
        let searcher = start(&engine);
        for (quote, found) in quotes.into_iter().zip(found) {
            let asked = vec![highlight((5, 0), (5, 5), Some(quote))];
            searcher.anchor(asked.clone(), false, true);
            let (_, answer) = until_anchored(&searcher);
            let item = &answer.items[0];
            assert_eq!(!item.orphaned, found, "{quote:?}, broken: {broken}");
            assert_eq!(item.span().0.part, if found { 40 } else { 5 });
            if !found {
                assert_eq!(item.quote, asked[0].quote);
            }
        }
    }
}

/// A page that is broken for good doesn't have the rest read each time.
#[test]
fn a_search_is_not_made_again_while_the_same_pages_cannot_be_read() {
    for broken in [true, false] {
        let mut engine = numbered(50, Some("see xyzzy now"));
        engine.failing = broken.then_some(40);
        let searcher = start(&engine);
        let mut orphan = highlight((5, 0), (5, 5), Some(("xyzzy", "", "")));
        orphan.orphaned = true;
        let asked = vec![orphan];
        searcher.find_again(asked.clone(), Vec::new(), vec![40]);
        let (_, answer) = until_anchored(&searcher);
        if broken {
            assert_eq!(answer.items, asked);
            assert_eq!(answer.unread, [40]);
            assert!(engine.calls() <= 4, "{} page reads", engine.calls());
            // One of the steps has not been searched for before.
            let step = highlight((5, 0), (5, 4), Some(("gone", "", "")));
            searcher.find_again(asked.clone(), vec![step], vec![40]);
            assert!(until_anchored(&searcher).1.steps[0].1.orphaned);
        } else {
            assert_eq!(answer.items[0].span().0.part, 40);
            assert!(answer.unread.is_empty());
        }
    }
}

/// What the text doesn't have it won't have later: only that is not looked
/// for again. A place that another highlight has may be free by then, and a
/// page that wasn't read may have it.
#[test]
fn what_is_nowhere_in_the_text_is_searched_for_once() {
    let gone = highlight((5, 0), (5, 5), Some(("gone", "", "")));
    let taken = highlight((5, 0), (5, 5), Some(("xyzzy", "", "")));
    let holder = highlight((40, 4), (40, 9), Some(("xyzzy", "see ", " now")));
    let mut engine = numbered(50, Some("see xyzzy now"));
    let searcher = start(&engine);
    let reads = |list: &[Annotation]| {
        let before = engine.calls();
        searcher.anchor(list.to_vec(), false, true);
        let (_, answer) = until_anchored(&searcher);
        (engine.calls() - before, answer.items)
    };
    let orphan = |h: &Annotation| Annotation {
        orphaned: true,
        ..h.clone()
    };
    let (read, items) = reads(&[gone.clone(), taken.clone(), holder.clone()]);
    assert!(read >= 50, "{read} page reads");
    assert_eq!(items, [orphan(&gone), orphan(&taken), holder.clone()]);
    // Orphaned already, or as it was in an older list.
    for list in [vec![gone.clone()], vec![orphan(&gone), holder]] {
        let (read, items) = reads(&list);
        assert!(read < 10, "{read} page reads");
        assert_eq!(items[0], orphan(&gone));
    }
    let (_, items) = reads(&[gone.clone(), taken]);
    assert_eq!(items[0], orphan(&gone));
    assert_eq!(items[1].span().0.part, 40, "the place is free");

    engine.failing = Some(30);
    let searcher = start(&engine);
    for _ in 0..2 {
        let before = engine.calls();
        searcher.anchor(vec![gone.clone()], false, true);
        assert_eq!(until_anchored(&searcher).1.unread, [30]);
        assert!(engine.calls() - before >= 49);
    }
}

/// They come back in the answer, with no say in where the others are.
#[test]
fn those_of_the_steps_are_looked_for_too() {
    let taken = highlight((5, 0), (5, 5), Some(("xyzzy", "", "")));
    let gone = highlight((6, 0), (6, 5), Some(("gone", "", "")));
    let stands = highlight((7, 0), (7, 4), Some(("page", "", " 7 text")));
    let apart = highlight(
        (9, 0),
        (9, 5),
        Some(("xyzzy", "here we see ", " now and again")),
    );
    let engine = numbered(50, Some("here we see xyzzy now and again"));
    let searcher = start(&engine);
    let steps = [
        &gone,
        &stands,
        &apart,
        &taken,
        &gone,
        &highlight((8, 0), (8, 4), None),
    ];
    let steps = steps.map(Annotation::clone).to_vec();
    searcher.find_again(vec![taken.clone()], steps, Vec::new());
    let (asked, answer) = until_anchored(&searcher);
    assert_eq!(asked, [taken]);
    assert_eq!(answer.items.len(), 1);
    assert_eq!(answer.items[0].span().0.part, 40);
    let [(a, no), (b, same), (c, moved)] = &answer.steps[..] else {
        panic!("not each once: {:?}", answer.steps);
    };
    assert_eq!([a, b, c], [&gone, &stands, &apart]);
    assert!(no.orphaned && !same.orphaned && !moved.orphaned);
    assert_eq!(same.span(), stands.span());
    assert_eq!(moved.span(), answer.items[0].span(), "the same words");
    // One time through the text, and the pages beside each before that.
    assert!(
        engine.calls() < 50 + 6 * 3 + 5,
        "{} page reads",
        engine.calls()
    );
}

/// Two highlights are not put on the same words, unless the neighbours
/// say that it is the place. One inside another is no reason to doubt.
#[test]
fn a_step_takes_no_place_from_one_on_the_same_words() {
    let before = "and there you see ";
    let engine = numbered(50, Some("and there you see xyzzy now for good"));
    let on = |to, words| highlight((40, 18), (40, to), Some((words, before, "")));
    let step = |after| highlight((5, 0), (5, 5), Some(("xyzzy", before, after)));
    let half = step(" later on that day");
    let full = step(" now for good");
    let hidden = |listed: Annotation| {
        let searcher = start(&engine);
        let steps = vec![half.clone(), full.clone()];
        searcher.find_again(vec![listed], steps, Vec::new());
        let steps = until_anchored(&searcher).1.steps;
        [steps[0].1.orphaned, steps[1].1.orphaned]
    };
    assert_eq!(hidden(on(23, "xyzzy")), [true, false]);
    assert_eq!(hidden(on(27, "xyzzy now")), [false, false]);
}

/// The step needs the page after those that the others are looked for on.
#[test]
fn a_step_over_more_pages_than_the_others_is_found() {
    let mut pages = vec!["filler here"; 9];
    (pages[5], pages[6], pages[7]) = ("start of it", "all of this", "and its end");
    let engine = TextEngine::new(&pages);
    let searcher = start(&engine);
    searcher.anchor(vec![highlight((5, 0), (7, 11), None)], true, false);
    let mut long = until_anchored(&searcher).1.items.remove(0);
    long.set_span(
        Location { part: 1, char: 0 },
        Location { part: 3, char: 11 },
    );
    let short = highlight((2, 0), (2, 4), Some(("nope", "", "")));
    searcher.find_again(vec![short], vec![long], Vec::new());
    let steps = until_anchored(&searcher).1.steps;
    assert!(!steps[0].1.orphaned);
    assert_eq!(steps[0].1.span().0.part, 5);
    assert_eq!(steps[0].1.span().1.part, 7);
}

#[test]
fn newer_anchor_replaces_one_under_way() {
    let engine = TextEngine::new(&["the cat sat", "a dog ran"]).gated();
    let searcher = start(&engine);
    let first = vec![highlight((0, 0), (0, 1), None)];
    let second = vec![highlight((0, 0), (0, 2), None)];
    searcher.anchor(first, true, true);
    searcher.anchor(second.clone(), true, true);
    engine.open_gate();
    let (asked, _) = until_anchored(&searcher);
    assert_eq!(asked, second);
    std::thread::sleep(Duration::from_millis(50));
    while let Some(update) = searcher.try_recv() {
        assert!(
            !matches!(update, SearchUpdate::Anchored { .. }),
            "a second answer"
        );
    }
}

#[test]
fn the_thread_agrees_with_anchoring_in_memory() {
    let engine = TextEngine::new(&[
        "so the cat sat on the mat. one",
        "other page",
        "gone entirely",
        "tail",
    ]);
    let searcher = start(&engine);
    let asked = vec![
        // Moved on its page.
        highlight((0, 0), (0, 7), Some(("the cat", "", " sat on the mat"))),
        // Not there any more.
        highlight((2, 2), (2, 9), Some(("the dog", "x ", " ran"))),
        // Where it was.
        highlight((1, 0), (1, 5), Some(("other", "", " page"))),
        // Without a quote.
        highlight((3, 0), (3, 2), None),
        // The same quote as the one kept where it was, from text now gone.
        highlight((3, 10), (3, 15), Some(("other", "", " page"))),
    ];
    searcher.anchor(asked.clone(), true, true);
    let (_, answer) = until_anchored(&searcher);
    let texts: Vec<PageText> = (0..engine.page_count())
        .map(|p| {
            let size = engine.page_size(p).unwrap();
            let glyphs = engine.text(p).unwrap();
            PageText::new(noido_text::on_page(glyphs, size.width, size.height))
        })
        .collect();
    let expected = anchor(&asked, &texts, true);
    assert_eq!(answer, expected);
    assert!(expected.relocated);
    assert!(expected.items[1].orphaned);
    assert!(!expected.items[0].orphaned);
    assert!(expected.items[4].orphaned);
}

/// A rebuild with a page more: the page number before the highlight's heading
/// and the sentence after it changed, and its text is there once.
#[test]
fn a_quote_found_once_is_found_again_after_a_rebuild() {
    const QUOTE: &str = "The pilots were right and the tables were wrong.";
    let before = TextEngine::new(&[
        "One. 1",
        "by its usual delay. 2",
        &format!("4. Conclusion {QUOTE} A correction that lives only in a head."),
    ]);
    let line = format!("4. Conclusion {QUOTE} Nobody asked. A correction that lives on.");
    let mut pages = ["One. 1", "New. 2", "by its usual delay. 3", &line, "end"];
    let read = start(&before);
    read.anchor(vec![highlight((2, 14), (2, 62), None)], true, false);
    let asked = until_anchored(&read).1.items;
    assert_eq!(asked[0].quote.as_ref().unwrap().exact, QUOTE);
    let anchored = |engine: &TextEngine, asked: &[Annotation]| {
        let searcher = start(engine);
        searcher.anchor(asked.to_vec(), false, true);
        until_anchored(&searcher).1
    };

    let mut engine = TextEngine::new(&pages);
    let answer = anchored(&engine, &asked);
    assert!(!answer.items[0].orphaned);
    let (start_at, end) = answer.items[0].span();
    assert_eq!((start_at.part, start_at.char), (3, 14));
    assert_eq!((end.part, end.char), (3, 62));
    let texts: Vec<PageText> = (0..pages.len())
        .map(|p| PageText::new(engine.text(p).unwrap()))
        .collect();
    assert_eq!(answer, anchor(&asked, &texts, false));

    // Another may be on a page that wasn't read, or is on one that was.
    engine.failing = Some(4);
    let answer = anchored(&engine, &asked);
    assert!(answer.items[0].orphaned);
    assert_eq!(answer.items[0].quote, asked[0].quote);
    pages[4] = QUOTE;
    assert!(anchored(&TextEngine::new(&pages), &asked).items[0].orphaned);

    // While another highlight has the place it is not taken to be nowhere.
    pages[4] = "end";
    let engine = TextEngine::new(&pages);
    let searcher = start(&engine);
    let holder = highlight((3, 0), (3, 70), None);
    searcher.anchor(vec![asked[0].clone(), holder], false, true);
    let items = until_anchored(&searcher).1.items;
    assert!(items[0].orphaned);
    searcher.anchor(vec![items[0].clone()], false, true);
    let items = until_anchored(&searcher).1.items;
    assert!(!items[0].orphaned, "the place is free");
}

#[test]
fn an_orphan_does_not_make_edits_walk() {
    let engine = numbered(50, None);
    let searcher = start(&engine);
    let mut orphan = highlight((3, 0), (3, 4), Some(("zzzz", "", "")));
    orphan.orphaned = true;
    let asked = vec![
        orphan,
        highlight((20, 0), (20, 4), Some(("page", "", " 20"))),
    ];
    searcher.anchor(asked.clone(), true, false);
    let (_, answer) = until_anchored(&searcher);
    assert_eq!(answer.items, asked);
    assert!(!answer.relocated);
    assert!(engine.calls() <= 6, "{} page reads", engine.calls());
}

#[test]
fn a_page_failing_mid_walk_is_told_beside_what_was_found() {
    let mut engine = numbered(50, Some("here we see xyzzy now and again"));
    engine.failing = Some(30);
    let searcher = start(&engine);
    let asked = vec![highlight(
        (5, 0),
        (5, 5),
        Some(("xyzzy", "here we see ", "")),
    )];
    searcher.anchor(asked, false, true);
    let (_, answer) = until_anchored(&searcher);
    let start = answer.items[0].span().0;
    assert_eq!((start.part, start.char), (40, 12));
    assert!(!answer.items[0].orphaned);
    assert_eq!(answer.unread, [30]);
}

/// The page may have had something else there: another word, or a figure.
#[test]
fn what_is_on_either_side_of_an_unread_page_is_not_joined() {
    for (broken, found) in [(true, false), (false, true)] {
        let mut engine = numbered(50, Some("then we see one"));
        engine.pages[41] = String::new();
        engine.pages[42] = "two and go".into();
        engine.failing = broken.then_some(41);
        let searcher = start(&engine);
        let quote = ("one two", "then we see ", " and go");
        searcher.anchor(vec![highlight((5, 0), (5, 7), Some(quote))], false, true);
        let (_, answer) = until_anchored(&searcher);
        assert_eq!(!answer.items[0].orphaned, found, "broken: {broken}");
    }
}

/// Also where the neighbours of what is on one page are many pages back.
#[test]
fn a_search_past_pages_without_text_reads_each_page_once() {
    let mut pages = vec![""; 60];
    (pages[3], pages[50], pages[59]) = ("we see the old harbour", "wall and", "cat ran");
    let engine = TextEngine::new(&pages);
    let searcher = start(&engine);
    let quote = ("cat", "we see the old harbour wall and ", " sat");
    searcher.anchor(vec![highlight((70, 0), (70, 3), Some(quote))], false, true);
    let (_, answer) = until_anchored(&searcher);
    assert!(!answer.items[0].orphaned);
    assert_eq!(answer.items[0].span().0.part, 59);
    // And then those before its place, for its new quote.
    assert!(engine.calls() <= 60 + 57, "{} page reads", engine.calls());
}

/// The same numbers every time.
struct Numbers(u64);

/// A document's text, all of it at hand but for what can't be read.
struct InMemory {
    texts: Vec<PageText>,
    locations: LocationMap,
    unread: Option<usize>,
}

impl noido_core::Pages for InMemory {
    fn count(&self) -> usize {
        self.texts.len()
    }

    fn locations(&self) -> &LocationMap {
        &self.locations
    }

    fn text(&self, page: usize) -> Option<&PageText> {
        self.texts.get(page).filter(|_| self.unread != Some(page))
    }

    fn is_unread(&self, page: usize) -> bool {
        self.unread == Some(page)
    }
}

/// As the thread is to do it: with quotes filled, and all looked for.
fn in_memory(asked: &[Annotation], engine: &TextEngine) -> Anchored {
    let whole = TextEngine {
        failing: None,
        ..engine.clone()
    };
    let pages = InMemory {
        texts: read_all(&whole),
        locations: engine.locations(),
        unread: engine.failing,
    };
    noido_core::anchor(asked, &pages, true, true)
}

impl Numbers {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }
}

/// `words` on pages of a few each, some of which are empty.
fn on_pages(words: &[&str], numbers: &mut Numbers) -> TextEngine {
    let mut pages = vec![String::new()];
    for word in words {
        while numbers.below(3) == 0 {
            pages.push(String::new());
        }
        let page = pages.last_mut().unwrap();
        *page = format!("{page} {word}").trim().to_owned();
    }
    let pages: Vec<&str> = pages.iter().map(String::as_str).collect();
    TextEngine::new(&pages)
}

fn read_all(engine: &TextEngine) -> Vec<PageText> {
    (0..engine.page_count())
        .map(|page| PageText::new(engine.text(page).unwrap()))
        .collect()
}

#[test]
fn the_thread_agrees_with_anchoring_in_memory_at_random() {
    let numbers = &mut Numbers(20_261_228);
    let mut moved = 0;
    for _ in 0..60 {
        let some = |numbers: &mut Numbers, n: usize| -> Vec<&str> {
            let all = ["one", "two", "three", "harbour-", "wall,", "ha"];
            (0..n).map(|_| all[numbers.below(all.len())]).collect()
        };
        let mut words = some(numbers, 30);
        let old = on_pages(&words, numbers);
        let texts = read_all(&old);
        let asked: Vec<Annotation> = (0..8)
            .filter_map(|_| {
                let from = (numbers.below(texts.len()), 0);
                let to = numbers.below(texts.len() - from.0) + from.0;
                let to = (to, texts[to].char_count());
                (from < to).then(|| highlight(from, to, None))
            })
            .collect();
        let asked = anchor(&asked, &texts, true).items;
        let at = numbers.below(words.len());
        let added = some(numbers, 3);
        words.splice(at..at + numbers.below(2), added);
        let new = on_pages(&words, numbers);
        let searcher = start(&new);
        searcher.anchor(asked.clone(), true, true);
        let expected = anchor(&asked, &read_all(&new), true);
        let found = expected.items.iter().zip(&asked);
        moved += found
            .filter(|(a, b)| !a.orphaned && a.span() != b.span())
            .count();
        assert_eq!(until_anchored(&searcher).1, expected);
    }
    assert!(moved > 50, "only {moved} moved");
}

#[test]
fn the_thread_agrees_with_anchoring_in_memory_in_text_that_reflows() {
    let numbers = &mut Numbers(20_261_230);
    let (mut moved, mut unsettled, mut settled) = (0, 0, 0);
    for _ in 0..120 {
        let all = ["one", "two", "three", "harbour", "wall,", "ha"];
        let some = |numbers: &mut Numbers, n: usize| -> Vec<&str> {
            (0..n).map(|_| all[numbers.below(all.len())]).collect()
        };
        let mut words = some(numbers, 40);
        let flowing = |words: &[&str], numbers: &mut Numbers| TextEngine {
            flows: true,
            ..on_pages(words, numbers)
        };
        let old = flowing(&words, numbers);
        let length: usize = old.pages.iter().map(|page| page.chars().count()).sum();
        let asked: Vec<Annotation> = (0..8)
            .map(|_| {
                let from = numbers.below(length);
                in_flow(from, from + 1 + numbers.below(20).min(length - from), None)
            })
            .collect();
        let mut asked = in_memory(&asked, &old).items;
        asked.retain(|h| h.quote.is_some());
        let at = numbers.below(words.len());
        let added = some(numbers, 3);
        words.splice(at..at + numbers.below(2), added);
        let mut new = flowing(&words, numbers);
        let pages = new.page_count();
        new.failing = (numbers.below(2) == 0).then(|| numbers.below(pages));
        new.disordered = (numbers.below(3) == 0).then(|| numbers.below(pages));
        let searcher = start(&new);
        searcher.anchor(asked.clone(), true, true);
        let expected = in_memory(&asked, &new);
        let found = expected.items.iter().zip(&asked);
        moved += found
            .filter(|(a, b)| !a.orphaned && a.span() != b.span())
            .count();
        *(if expected.unsettled {
            &mut unsettled
        } else {
            &mut settled
        }) += 1;
        assert_eq!(until_anchored(&searcher).1, expected);
    }
    let all = format!("{moved} moved, {unsettled} unsettled, {settled} settled");
    assert!(moved > 100 && unsettled > 20 && settled > 20, "{all}");
}

/// An engine that a document is too much for.
struct Fragile;

impl PdfEngine for Fragile {
    fn open(&self, _: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        panic!("too much");
    }
}

#[test]
fn an_engine_that_panics_on_opening_is_gone_after_a_wake() {
    let (woke, wakes) = std::sync::mpsc::channel();
    let searcher = TextSearcher::start(
        Arc::new(Fragile),
        PdfBytes::default(),
        noido_render::Transforms::default(),
        Box::new(move || woke.send(()).unwrap()),
    );
    searcher.request_text(0);
    wakes.recv_timeout(HANG).expect("not woken");
    assert!(searcher.try_recv().is_none());
    assert!(searcher.is_gone());
}

#[test]
fn a_released_document_is_closed_and_opened_for_the_next_request() {
    let engine = TextEngine::new(&["the cat", "a dog"]);
    let searcher = start(&engine);
    // There is nothing to close yet.
    searcher.release();
    searcher.request_text(0);
    until_text(&searcher, 0);
    assert_eq!((engine.opens(), engine.open_documents()), (1, 1));
    searcher.release();
    wait_for(|| engine.open_documents() == 0);
    searcher.request_text(0);
    let SearchUpdate::Text { text, .. } = until_text(&searcher, 0).pop().unwrap() else {
        panic!("it ends with the text");
    };
    assert_eq!(text.text(), "the cat");
    assert_eq!((engine.opens(), engine.open_documents()), (2, 1));
    assert_eq!(engine.calls(), 2, "the thread has let go of the text too");
}

#[test]
fn a_search_after_a_release_keeps_no_text() {
    let engine = TextEngine::new(&["the cat", "a dog"]);
    let mut searcher = start(&engine);
    searcher.request_text(0);
    until_text(&searcher, 0);
    searcher.release();
    wait_for(|| engine.open_documents() == 0);
    let generation = searcher.search("cat", 0);
    until_done(&searcher, generation);
    assert_eq!(engine.calls(), 3);
    // The app has let go of it, so the search does too.
    searcher.request_text(0);
    until_text(&searcher, 0);
    assert_eq!(engine.calls(), 4);
}

#[test]
fn what_needs_no_document_does_not_open_a_released_one() {
    let engine = TextEngine::new(&["the cat", "a dog"]);
    let mut searcher = start(&engine);
    searcher.count();
    until_counted(&searcher);
    searcher.release();
    wait_for(|| engine.open_documents() == 0);
    searcher.release();
    searcher.forget(0);
    searcher.search("", 0);
    // Counted already.
    searcher.count();
    until_counted(&searcher);
    assert_eq!(engine.opens(), 1);
}

#[test]
fn a_release_waits_for_the_search_under_way() {
    let engine = TextEngine::new(&["the cat", "a dog", "the cow"]).gated();
    let mut searcher = start(&engine);
    let generation = searcher.search("the", 0);
    wait_for(|| engine.calls() == 1);
    searcher.release();
    searcher.request_text(1);
    engine.open_gate();
    let updates = until_done(&searcher, generation);
    assert_eq!(pages(&updates), [(0, 1), (1, 0), (2, 1)]);
    let has_text = |u: &SearchUpdate| matches!(u, SearchUpdate::Text { page: 1, .. });
    assert!(updates.iter().any(has_text));
    wait_for(|| engine.open_documents() == 0);
    assert_eq!(engine.opens(), 1);
}

#[test]
fn counts_stay_when_memory_is_released() {
    let mut engine = TextEngine::new(&["the cat", "a dog", "a cow"]);
    engine.failing = Some(1);
    let mut searcher = start(&engine);
    searcher.count();
    let counted = until_counted(&searcher);
    assert_eq!(engine.calls(), 3);
    searcher.release();
    wait_for(|| engine.open_documents() == 0);
    searcher.count();
    assert_eq!(until_counted(&searcher), counted);
    assert_eq!(engine.calls(), 3);
    // The page that can't be read isn't tried again either.
    let generation = searcher.search("cow", 0);
    let updates = until_done(&searcher, generation);
    let Some(SearchUpdate::Done { unread: true, .. }) = updates.last() else {
        panic!("{updates:?}");
    };
    assert_eq!(engine.calls(), 5);
}

#[test]
fn a_document_that_cannot_be_opened_again_is_gone() {
    let engine = TextEngine::new(&["the cat"]);
    let (woke, wakes) = std::sync::mpsc::channel();
    let searcher = TextSearcher::start(
        Arc::new(engine.clone()),
        PdfBytes::default(),
        noido_render::Transforms::default(),
        Box::new(move || {
            let _ = woke.send(());
        }),
    );
    searcher.request_text(0);
    wakes.recv_timeout(HANG).unwrap();
    until_text(&searcher, 0);
    searcher.release();
    wait_for(|| engine.open_documents() == 0);
    assert!(searcher.try_recv().is_none() && !searcher.is_gone());
    engine.refuses.store(true, Ordering::SeqCst);
    searcher.request_text(0);
    wakes.recv_timeout(HANG).expect("woken to see it");
    assert!(searcher.try_recv().is_none() && searcher.is_gone());
}
