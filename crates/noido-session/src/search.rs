//! A search: the hits of the current query, how far it has come, when to
//! search and where to jump.

use noido_core::Hits;
use noido_render::TextSearcher;
use noido_text::TextHit;

/// What a search in a document without text says, and the short form of it
/// beside the search field.
pub const NO_TEXT: &str = "This document has no text to search";
const NO_TEXT_SHORT: &str = "No text";
/// What a search that could not read every page says, and the short form of
/// it beside the search field when it found nothing.
const UNREAD: &str = "Some pages couldn't be read";
const UNREAD_SHORT: &str = "Incomplete";
/// What one says that ended as the document couldn't be opened; its short form
/// is the same.
const UNREADABLE: &str = "The document couldn't be read";

/// Seconds after the last change to the field before it is searched.
const DELAY: f64 = 0.2;

/// What to do with the first hit of a query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum First {
    /// Go there: the reader just typed the query.
    Jump,
    /// Once the search is done, go to the last hit before the page it
    /// started from, else the last: the reader stepped back while typing.
    Back,
    /// Make it current without moving: the query was re-run on a reload.
    Select,
    /// Nothing: done, or the reader moved first.
    Done,
    /// Make this hit current again when it arrives, without moving: the
    /// query was re-run after a page turned. `at_hit` is restored with it.
    Keep {
        page: usize,
        start: usize,
        end: usize,
        at_hit: bool,
    },
}

/// What the app is to do with a hit that arrived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrived {
    /// It is current now: go there.
    Jump,
    /// It is current now; the view stays.
    Selected,
}

/// How far a search has come, for an app with its own words for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub pages_searched: usize,
    /// Every page was searched, or the search ended before that.
    pub finished: bool,
    /// It stopped at the most hits a search finds; there may be more.
    pub cut_short: bool,
    /// Some pages couldn't be read; there may be more on them.
    pub unread: bool,
    /// The document has no text to search.
    pub no_text: bool,
    /// The document couldn't be opened to read it, so the search ended.
    pub unreadable: bool,
}

/// The query, its hits and which one is current. The session changes it.
pub struct Search {
    hits: Hits,
    /// The field's text as last seen, and when it last changed.
    text: String,
    changed_at: Option<f64>,
    /// The query being searched; `None` with no search.
    searched: Option<String>,
    generation: u64,
    /// The page the current query was searched from.
    from_page: usize,
    /// Pages searched so far for this query.
    pages_searched: usize,
    /// Set when the search finished: whether it was cut short.
    done: Option<bool>,
    /// A search read every page and found no text on any: so will the next.
    no_text: bool,
    /// The search that finished could not read every page.
    unread: bool,
    /// The search ended as the document couldn't be opened.
    unreadable: bool,
    first: First,
    /// The view is where the current hit put it: next and previous go from
    /// that hit rather than from the view.
    at_hit: bool,
}

impl Search {
    pub(crate) fn new() -> Search {
        Search {
            hits: Hits::new(),
            text: String::new(),
            changed_at: None,
            searched: None,
            generation: 0,
            from_page: 0,
            pages_searched: 0,
            done: None,
            no_text: false,
            unread: false,
            unreadable: false,
            first: First::Done,
            at_hit: false,
        }
    }

    /// The next search is in another text, which may have some.
    pub(crate) fn document_changed(&mut self) {
        self.no_text = false;
    }

    /// The hits so far, and which one is current.
    pub fn hits(&self) -> &Hits {
        &self.hits
    }

    /// Whether the view is where the current hit put it: next and previous go
    /// from that hit rather than from the view.
    pub fn at_hit(&self) -> bool {
        self.at_hit
    }

    /// How far the search has come; `None` without one.
    pub fn progress(&self) -> Option<Progress> {
        self.searched.as_ref()?;
        Some(Progress {
            pages_searched: self.pages_searched,
            finished: self.done.is_some(),
            cut_short: self.done == Some(true),
            unread: self.unread,
            no_text: self.no_text,
            unreadable: self.unreadable,
        })
    }

    /// Notes the field's `text` at time `now`. Returns the seconds until it
    /// should be searched, if a search is due: 0 or less means now.
    pub(crate) fn edited(&mut self, text: &str, now: f64) -> Option<f64> {
        if text != self.text {
            text.clone_into(&mut self.text);
            self.changed_at = Some(now);
        }
        if self.searched.as_deref() == Some(text) || (text.is_empty() && self.searched.is_none()) {
            self.changed_at = None;
            return None;
        }
        // An emptied field clears at once.
        if text.is_empty() {
            return Some(0.0);
        }
        self.changed_at.map(|at| at + DELAY - now)
    }

    /// Searches the field's text on `thread` from `from_page`, or clears the
    /// search if it is empty; `first` says what to do with the first hit.
    pub(crate) fn start(
        &mut self,
        from_page: usize,
        first: First,
        thread: Option<&mut TextSearcher>,
    ) {
        self.changed_at = None;
        self.hits.clear();
        self.pages_searched = 0;
        self.from_page = from_page;
        self.done = None;
        self.unread = false;
        self.unreadable = false;
        self.at_hit = false;
        // Blank text finds nothing; it is no search, not one that never ends.
        if self.text.trim().is_empty() {
            self.searched = None;
            self.first = First::Done;
            if let Some(thread) = thread {
                self.generation = thread.search("", 0);
            }
            return;
        }
        self.searched = Some(self.text.clone());
        self.first = first;
        if let Some(thread) = thread {
            self.generation = thread.search(&self.text, from_page);
            // No wake comes any more that would lead to its end.
            if thread.is_gone() {
                self.ended();
            }
        }
    }

    /// Clears the search and forgets the text, as Esc does.
    pub(crate) fn clear(&mut self, thread: Option<&mut TextSearcher>) {
        self.text.clear();
        self.start(0, First::Done, thread);
    }

    /// Re-runs the search, if any, from `from_page`, keeping the current
    /// hit current once it is found again: a page turned, and its hits'
    /// places with it, but not which characters they are.
    pub(crate) fn rerun_keeping(&mut self, from_page: usize, thread: Option<&mut TextSearcher>) {
        if self.searched.is_none() {
            return;
        }
        let at_hit = self.at_hit;
        let keep = self
            .hits
            .current()
            .and_then(|index| self.hits.get(index))
            .map(|hit| First::Keep {
                page: hit.page,
                start: hit.text.range.start,
                end: hit.text.range.end,
                at_hit,
            });
        self.start(from_page, keep.unwrap_or(First::Done), thread);
    }

    /// See [`Session::rerun_search`](crate::Session::rerun_search).
    pub(crate) fn rerun(&mut self, from_page: usize, thread: Option<&mut TextSearcher>) -> bool {
        let Some(searched) = &self.searched else {
            return false;
        };
        let new = *searched != self.text;
        let first = match self.first {
            _ if new => First::Jump,
            first @ (First::Jump | First::Back) => first,
            _ => First::Select,
        };
        self.start(from_page, first, thread);
        new
    }

    /// Whether `generation` is that of the search under way, not of an
    /// earlier one.
    pub(crate) fn is_under_way(&self, generation: u64) -> bool {
        generation == self.generation && self.searched.is_some()
    }

    /// Takes in the `hits` of `page`. Returns what to do about the first hit,
    /// if it is among them.
    pub(crate) fn page_searched(&mut self, page: usize, hits: Vec<TextHit>) -> Option<Arrived> {
        self.pages_searched += 1;
        if hits.is_empty() {
            return None;
        }
        self.hits.add_page(page, hits);
        let arrived = match self.first {
            First::Jump => Arrived::Jump,
            First::Select => Arrived::Selected,
            // The pages before the start come last.
            First::Back | First::Done => return None,
            First::Keep {
                page: kept,
                start,
                end,
                at_hit,
            } => {
                if kept == page {
                    let same =
                        |hit: &noido_core::Hit| hit.page == kept && hit.text.range == (start..end);
                    if let Some(index) = self.hits.first_where(same) {
                        self.hits.set_current(Some(index));
                        self.at_hit = at_hit;
                    }
                    self.first = First::Done;
                }
                return None;
            }
        };
        // Made current at once: pages added later may come before it and move
        // its index.
        let index = self.hits.first_on(page)?;
        self.first = First::Done;
        self.hits.set_current(Some(index));
        Some(arrived)
    }

    /// The search has ended. Returns what to do about the first hit, if it was
    /// to be the last one found.
    pub(crate) fn done(&mut self, cut_short: bool, no_text: bool, unread: bool) -> Option<Arrived> {
        self.no_text = no_text;
        self.unread = unread;
        self.finish(cut_short)
    }

    fn finish(&mut self, cut_short: bool) -> Option<Arrived> {
        self.done = Some(cut_short);
        if self.first != First::Back {
            return None;
        }
        self.first = First::Done;
        let from = self.from_page;
        let index = self.hits.last_where(|hit| hit.page < from)?;
        self.hits.set_current(Some(index));
        Some(Arrived::Jump)
    }

    /// Nothing more comes, as the document couldn't be opened: a search under
    /// way ends with what it has found. Returns what [`done`](Self::done)
    /// does.
    pub(crate) fn ended(&mut self) -> Option<Arrived> {
        if !self.is_unfinished() {
            return None;
        }
        self.unreadable = true;
        self.finish(false)
    }

    /// Whether there is a search that hasn't ended.
    pub(crate) fn is_unfinished(&self) -> bool {
        self.searched.is_some() && self.done.is_none()
    }

    /// Why there may be more than was found, other than that there is too much.
    fn misses(&self) -> Option<&'static str> {
        if self.unreadable {
            Some(UNREADABLE)
        } else {
            self.unread.then_some(UNREAD)
        }
    }

    /// The reader moved the page view: a jump still to come is dropped, and
    /// next and previous go from the view.
    pub(crate) fn reader_moved(&mut self) {
        if matches!(self.first, First::Jump | First::Back) {
            self.first = First::Done;
        }
        self.at_hit = false;
    }

    /// The reader went to hit `index`: it stays current, whatever the search
    /// was still to do with its first hit.
    pub(crate) fn pick(&mut self, index: usize) {
        self.first = First::Done;
        self.hits.set_current(Some(index));
    }

    /// The view is where the current hit put it.
    pub(crate) fn shown(&mut self) {
        self.at_hit = true;
    }

    /// Whether there is something to search for and known to be no text to
    /// search.
    pub fn no_text(&self) -> bool {
        self.no_text && self.wanted()
    }

    /// What the match counter is short for, if it is.
    pub fn counter_means(&self) -> Option<String> {
        if self.no_text() {
            Some(NO_TEXT.into())
        } else {
            let misses = self.misses()?;
            if self.hits.is_empty() {
                Some(misses.into())
            } else {
                let sentence = misses.to_lowercase();
                Some(format!("{} ({sentence})", self.counter()))
            }
        }
    }

    /// The match counter, shown beside the search field.
    pub fn counter(&self) -> String {
        if self.no_text() {
            return NO_TEXT_SHORT.into();
        }
        if self.misses().is_some() && self.hits.is_empty() {
            return UNREAD_SHORT.into();
        }
        counter_text(
            self.searched.is_none(),
            self.hits.current(),
            self.hits.len(),
            self.done
                .map(|cut_short| cut_short || self.misses().is_some()),
        )
    }

    /// The line above the results, for a document of `page_count` pages.
    pub fn status(&self, page_count: usize) -> String {
        if self.no_text() {
            return NO_TEXT.into();
        }
        if let Some(misses) = self.misses() {
            return misses.into();
        }
        status_text(
            self.wanted().then_some(self.pages_searched),
            page_count,
            self.hits.len(),
            self.done,
        )
    }

    /// Tells one query's results from the next's.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The field's text as last seen.
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn searched(&self) -> Option<&str> {
        self.searched.as_deref()
    }

    /// Whether there are results to show, or to come: a query was searched,
    /// or the field has text that will be once it has rested.
    pub fn wanted(&self) -> bool {
        self.searched.is_some() || !self.text.trim().is_empty()
    }

    #[cfg(any(test, feature = "test-util"))]
    pub fn first(&self) -> First {
        self.first
    }
}

/// The match counter beside the search field: "3 of 41", "41 matches",
/// "No matches"; empty with no query (`blank`) or nothing found yet. A
/// search that is `done` with more to find (`Some(true)`) has a "+".
fn counter_text(blank: bool, current: Option<usize>, len: usize, done: Option<bool>) -> String {
    let more = if done == Some(true) { "+" } else { "" };
    match (blank, current, len) {
        (true, _, _) => String::new(),
        (false, Some(i), _) => format!("{} of {len}{more}", i + 1),
        (false, None, 0) if done.is_some() => "No matches".into(),
        (false, None, 0) => String::new(),
        (false, None, 1) if more.is_empty() => "1 match".into(),
        (false, None, _) => format!("{len}{more} matches"),
    }
}

/// The line above the results: progress while searching, "No matches" when
/// done with none, else nothing. `searched` is `None` without a query.
fn status_text(
    searched: Option<usize>,
    page_count: usize,
    hits: usize,
    done: Option<bool>,
) -> String {
    match (searched, done) {
        (None, _) => String::new(),
        (Some(pages), None) => format!("Searching… page {pages} of {page_count}"),
        (Some(_), Some(_)) if hits == 0 => "No matches".into(),
        (Some(_), Some(_)) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit() -> TextHit {
        let context = noido_text::Context {
            text: "cat".into(),
            bold: 0..3,
        };
        TextHit {
            range: 0..3,
            rects: Vec::new(),
            context,
        }
    }

    #[test]
    fn a_search_that_cannot_go_on_keeps_its_hits() {
        for (first, arrived) in [(First::Back, Some(Arrived::Jump)), (First::Jump, None)] {
            let mut search = Search::new();
            search.edited("cat", 0.0);
            search.start(1, first, None);
            search.page_searched(1, vec![]);
            search.page_searched(0, vec![hit(), hit()]);
            assert_eq!(search.ended(), arrived);
            assert_eq!(search.hits().len(), 2);
            let current = if first == First::Back { 2 } else { 1 };
            let counter = format!("{current} of 2+");
            assert_eq!(search.counter(), counter);
            let means = format!("{counter} (the document couldn't be read)");
            assert_eq!(search.counter_means(), Some(means));
            assert_eq!(search.ended(), None, "it has already");
        }
    }

    #[test]
    fn a_search_that_was_done_is_not_cut_off() {
        let mut search = Search::new();
        assert_eq!(search.ended(), None);
        assert_eq!(search.progress(), None);
        search.edited("cat", 0.0);
        search.start(0, First::Jump, None);
        search.done(false, false, false);
        search.ended();
        assert!(!search.progress().unwrap().unreadable);
        assert_eq!(search.status(2), "No matches");
    }

    #[test]
    fn counter_text_cases() {
        assert_eq!(counter_text(false, Some(2), 41, None), "3 of 41");
        assert_eq!(counter_text(false, None, 41, Some(false)), "41 matches");
        assert_eq!(counter_text(false, None, 1, Some(false)), "1 match");
        assert_eq!(counter_text(false, Some(2), 5000, Some(true)), "3 of 5000+");
        assert_eq!(counter_text(false, None, 5000, Some(true)), "5000+ matches");
        assert_eq!(counter_text(false, None, 1, Some(true)), "1+ matches");
        assert_eq!(counter_text(false, None, 0, Some(false)), "No matches");
        assert_eq!(counter_text(false, None, 0, None), "");
        assert_eq!(counter_text(true, None, 0, None), "");
    }

    #[test]
    fn status_text_cases() {
        assert_eq!(
            status_text(Some(12), 600, 4, None),
            "Searching… page 12 of 600"
        );
        assert_eq!(status_text(Some(600), 600, 0, Some(false)), "No matches");
        assert_eq!(status_text(Some(600), 600, 3, Some(false)), "");
        assert_eq!(status_text(None, 600, 0, None), "");
    }
}
