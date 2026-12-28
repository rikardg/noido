//! Search state: the text thread, the hits of the current query, when to
//! search and where to jump, and the document's counts of words and
//! characters.

use eframe::egui::Color32;
use noido_core::{Anchored, Annotation, Hits};
use std::sync::Arc;

use noido_core::PageTransform;
use noido_render::{Counted, SearchUpdate, TextSearcher};
use noido_text::PageText;

/// What a search in a document without text says, and the short form of it
/// beside the search field.
pub const NO_TEXT: &str = "This document has no text to search";
const NO_TEXT_SHORT: &str = "No text";
/// What a search that could not read every page says, and the short form of
/// it beside the search field when it found nothing.
const UNREAD: &str = "Some pages couldn't be read";
const UNREAD_SHORT: &str = "Incomplete";

/// Seconds after the last change to the field before it is searched.
pub const DELAY: f64 = 0.2;
/// The alpha of the fill over a match, and over the current one.
const HIGHLIGHT_ALPHA: u8 = 90;
const CURRENT_ALPHA: u8 = 140;

/// The fill over a match on the page, from the theme's warning colour.
pub fn highlight_fill(warning: Color32) -> Color32 {
    Color32::from_rgba_unmultiplied(warning.r(), warning.g(), warning.b(), HIGHLIGHT_ALPHA)
}

/// The fill over the current match, from the theme's warning colour.
pub fn current_fill(warning: Color32) -> Color32 {
    Color32::from_rgba_unmultiplied(warning.r(), warning.g(), warning.b(), CURRENT_ALPHA)
}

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

/// What the app should do with a hit that arrived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrived {
    /// It is current now: go there.
    Jump,
    /// It is current now; the view stays.
    Selected,
}

pub struct Search {
    searcher: Option<TextSearcher>,
    /// Whether the counts were asked for, so a reload asks the new thread too.
    counting: bool,
    /// What the text thread has counted so far.
    counts: Option<Counted>,
    pub hits: Hits,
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
    first: First,
    /// The view is where the current hit put it: next and previous go from
    /// that hit rather than from the view.
    pub at_hit: bool,
    /// Pages' text that arrived, for [`Search::take_texts`].
    texts: Vec<(usize, Arc<PageText>, PageTransform)>,
    /// Anchoring answers that arrived, for [`Search::take_anchored`].
    anchored: Vec<(Vec<Annotation>, Anchored)>,
}

impl Search {
    pub fn new() -> Search {
        Search {
            searcher: None,
            counting: false,
            counts: None,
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
            first: First::Done,
            at_hit: false,
            texts: Vec::new(),
            anchored: Vec::new(),
        }
    }

    /// Searches with `searcher` from now on, as after a reload. The counts
    /// are the old document's: they go, and the new one is asked for them.
    /// So is its having no text.
    pub fn set_searcher(&mut self, searcher: TextSearcher) {
        if self.counting {
            searcher.count();
        }
        self.counts = None;
        self.no_text = false;
        // Answers of the old document's text thread do not apply.
        self.anchored.clear();
        self.searcher = Some(searcher);
    }

    /// Asks for the document's word and character counts, once: the text
    /// thread reads what it has not read yet and reports as it counts.
    pub fn count(&mut self) {
        if self.counting {
            return;
        }
        self.counting = true;
        if let Some(searcher) = &self.searcher {
            searcher.count();
        }
    }

    /// Whether the counts were asked for.
    #[cfg(test)]
    pub fn is_counting(&self) -> bool {
        self.counting
    }

    /// What the text thread has counted so far; `None` before it is asked.
    pub fn counts(&self) -> Option<Counted> {
        self.counts
    }

    /// Notes the field's `text` at time `now`. Returns the seconds until it
    /// should be searched, if a search is due: 0 or less means now.
    pub fn edited(&mut self, text: &str, now: f64) -> Option<f64> {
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

    /// Searches the field's text from `from_page`, or clears the search if
    /// it is empty; `first` says what to do with the first hit.
    pub fn start(&mut self, from_page: usize, first: First) {
        self.changed_at = None;
        self.hits.clear();
        self.pages_searched = 0;
        self.from_page = from_page;
        self.done = None;
        self.unread = false;
        self.at_hit = false;
        // Blank text finds nothing; it is no search, not one that never ends.
        if self.text.trim().is_empty() {
            self.searched = None;
            self.first = First::Done;
            if let Some(searcher) = &mut self.searcher {
                self.generation = searcher.search("", 0);
            }
            return;
        }
        self.searched = Some(self.text.clone());
        self.first = first;
        if let Some(searcher) = &mut self.searcher {
            self.generation = searcher.search(&self.text, from_page);
        }
    }

    /// Clears the search and forgets the text, as Esc does.
    pub fn clear(&mut self) {
        self.text.clear();
        self.start(0, First::Done);
    }

    /// Re-runs the search, if any, from `from_page`, keeping the current
    /// hit current once it is found again: a page turned, and its hits'
    /// places with it, but not which characters they are.
    pub fn rerun_keeping(&mut self, from_page: usize) {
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
        self.start(from_page, keep.unwrap_or(First::Done));
    }

    /// Re-runs the search, if any, with the text thread of a new version.
    /// The view stays, unless the text was edited during the typing delay
    /// or the search was still on its way to its first jump: then it jumps
    /// to its first hit, as the delay would have, or, for a step back
    /// still to come, to the hit before the page. Returns whether the text
    /// searched is new, a query of its own rather than the old one again.
    pub fn rerun(&mut self, from_page: usize) -> bool {
        let Some(searched) = &self.searched else {
            return false;
        };
        let new = *searched != self.text;
        let first = match self.first {
            _ if new => First::Jump,
            first @ (First::Jump | First::Back) => first,
            _ => First::Select,
        };
        self.start(from_page, first);
        new
    }

    /// Takes in the text thread's results. Returns what to do about the
    /// first hit, when it arrives.
    pub fn receive(&mut self) -> Option<Arrived> {
        let searcher = self.searcher.as_ref()?;
        let mut arrived = None;
        while let Some(update) = searcher.try_recv() {
            match update {
                SearchUpdate::Page {
                    generation,
                    page,
                    hits,
                } if generation == self.generation && self.searched.is_some() => {
                    self.pages_searched += 1;
                    if hits.is_empty() {
                        continue;
                    }
                    self.hits.add_page(page, hits);
                    // The pages before the start come last.
                    if self.first == First::Back {
                        continue;
                    }
                    if let First::Keep {
                        page: kept,
                        start,
                        end,
                        at_hit,
                    } = self.first
                    {
                        if kept == page {
                            let same = |hit: &noido_core::Hit| {
                                hit.page == kept && hit.text.range == (start..end)
                            };
                            if let Some(index) = self.hits.first_where(same) {
                                self.hits.set_current(Some(index));
                                self.at_hit = at_hit;
                            }
                            self.first = First::Done;
                        }
                        continue;
                    }
                    let Some(index) = self.hits.first_on(page) else {
                        continue;
                    };
                    // Made current at once: pages added later in this loop
                    // may come before it and move its index.
                    arrived = match std::mem::replace(&mut self.first, First::Done) {
                        First::Jump => Some(Arrived::Jump),
                        First::Select => Some(Arrived::Selected),
                        First::Done | First::Back | First::Keep { .. } => continue,
                    };
                    self.hits.set_current(Some(index));
                }
                SearchUpdate::Done {
                    generation,
                    cut_short,
                    no_text,
                    unread,
                } if generation == self.generation && self.searched.is_some() => {
                    self.done = Some(cut_short);
                    self.no_text = no_text;
                    self.unread = unread;
                    if self.first == First::Back {
                        self.first = First::Done;
                        let from = self.from_page;
                        if let Some(index) = self.hits.last_where(|hit| hit.page < from) {
                            self.hits.set_current(Some(index));
                            arrived = Some(Arrived::Jump);
                        }
                    }
                }
                SearchUpdate::Text {
                    page,
                    text,
                    transform,
                } => self.texts.push((page, text, transform)),
                SearchUpdate::Counts(counted) => self.counts = Some(counted),
                SearchUpdate::Anchored { asked, answer } => self.anchored.push((asked, answer)),
                _ => {}
            }
        }
        arrived
    }

    /// Asks the text thread for `page`'s text; it arrives through
    /// [`Search::receive`] and [`Search::take_texts`].
    pub fn request_text(&self, page: usize) {
        if let Some(searcher) = &self.searcher {
            searcher.request_text(page);
        }
    }

    /// Has the text thread read `page`'s text again: the page turned.
    pub fn forget(&self, page: usize) {
        if let Some(searcher) = &self.searcher {
            searcher.forget(page);
        }
    }

    /// Asks the text thread to give a quote to those of `highlights` that may
    /// take one; the answer comes through [`Search::take_anchored`]. `false`
    /// with no text thread.
    pub fn quote(&self, highlights: Vec<Annotation>) -> bool {
        let Some(searcher) = &self.searcher else {
            return false;
        };
        searcher.anchor(highlights, true, false);
        true
    }

    /// See [`TextSearcher::find_again`].
    pub fn find_again(
        &self,
        highlights: Vec<Annotation>,
        steps: Vec<Annotation>,
        unread: Vec<usize>,
    ) -> bool {
        let Some(searcher) = &self.searcher else {
            return false;
        };
        searcher.find_again(highlights, steps, unread);
        true
    }

    /// Whether the text thread has ended, so that no answer comes.
    pub fn is_gone(&self) -> bool {
        self.searcher.as_ref().is_none_or(TextSearcher::is_gone)
    }

    /// The anchoring answers that arrived since last asked, each with the
    /// list that was asked about.
    pub fn take_anchored(&mut self) -> Vec<(Vec<Annotation>, Anchored)> {
        std::mem::take(&mut self.anchored)
    }

    /// The pages' text that arrived since last asked, each with the
    /// transform its page had when read.
    pub fn take_texts(&mut self) -> Vec<(usize, Arc<PageText>, PageTransform)> {
        std::mem::take(&mut self.texts)
    }

    /// The reader moved the page view: a jump still to come is dropped, and
    /// next and previous go from the view.
    pub fn reader_moved(&mut self) {
        if matches!(self.first, First::Jump | First::Back) {
            self.first = First::Done;
        }
        self.at_hit = false;
    }

    /// The reader went to a hit: it stays current, whatever the search
    /// was still to do with its first hit.
    pub fn hit_picked(&mut self) {
        self.first = First::Done;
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
        } else if !self.unread {
            None
        } else if self.hits.is_empty() {
            Some(UNREAD.into())
        } else {
            let sentence = UNREAD.to_lowercase();
            Some(format!("{} ({sentence})", self.counter()))
        }
    }

    /// The match counter, shown beside the search field.
    pub fn counter(&self) -> String {
        if self.no_text() {
            return NO_TEXT_SHORT.into();
        }
        if self.unread && self.hits.is_empty() {
            return UNREAD_SHORT.into();
        }
        counter_text(
            self.searched.is_none(),
            self.hits.current(),
            self.hits.len(),
            self.done.map(|cut_short| cut_short || self.unread),
        )
    }

    /// The line above the results, for a document of `page_count` pages.
    pub fn status(&self, page_count: usize) -> String {
        if self.no_text() {
            return NO_TEXT.into();
        }
        if self.unread {
            return UNREAD.into();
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

    /// Whether the current query has been searched through.
    #[cfg(test)]
    pub fn finished(&self) -> bool {
        self.searched.is_some() && self.done.is_some()
    }

    #[cfg(test)]
    pub fn first(&self) -> First {
        self.first
    }
}

/// The match counter beside the search field: "3 of 41", "41 matches",
/// "No matches"; empty with no query (`blank`) or nothing found yet. A
/// search that is `done` with more to find (`Some(true)`) has a "+".
pub fn counter_text(blank: bool, current: Option<usize>, len: usize, done: Option<bool>) -> String {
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
pub fn status_text(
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

    #[test]
    fn hits_use_the_warning_colour() {
        let warning = Color32::from_rgb(0xe5, 0xa5, 0x0a);
        assert_eq!(
            highlight_fill(warning),
            Color32::from_rgba_unmultiplied(0xe5, 0xa5, 0x0a, 90)
        );
        assert_eq!(
            current_fill(warning),
            Color32::from_rgba_unmultiplied(0xe5, 0xa5, 0x0a, 140)
        );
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
