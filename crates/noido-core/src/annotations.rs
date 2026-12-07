//! Annotations on the page: coloured character ranges, and the undo and
//! redo history of changes to them.

use std::cmp::Reverse;
use std::ops::{Range, RangeInclusive};

use noido_text::PageText;

use crate::selection::range_on_page;
use crate::{Caret, DocPoint};

pub use noido_engine::{Location, LocationMap};

/// How many changes [`Annotations::undo`] can step back through.
pub const UNDO_LIMIT: usize = 100;

/// The colours a highlight can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HighlightColour {
    Yellow,
    Green,
    Blue,
    Pink,
    Purple,
}

impl HighlightColour {
    /// Every colour, in the order the bar offers them.
    pub const ALL: [HighlightColour; 5] = [
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Pink,
        Self::Purple,
    ];
}

/// Something the reader put on the document: a highlight, for now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Annotation {
    pub target: AnnotationTarget,
    pub colour: HighlightColour,
    /// The text it was made over, to find it again if the text moves.
    pub quote: Option<Quote>,
    /// Whether it could not be found again: kept, but not drawn and not
    /// hit.
    pub orphaned: bool,
}

/// What an annotation is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnotationTarget {
    /// A run of characters, from `start` (included) to `end` (excluded)
    /// in document order; `start < end`.
    Range { start: Location, end: Location },
}

/// The text a highlight covers, with some around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quote {
    pub exact: String,
    pub prefix: String,
    pub suffix: String,
}

impl Annotation {
    /// A highlight from `start` to `end`, with no quote, not orphaned. On
    /// fixed pages only, where a caret is its location; in text that
    /// reflows, use [`Annotation::from_carets`].
    pub fn new(start: Caret, end: Caret, colour: HighlightColour) -> Self {
        Self::range(start.into(), end.into(), colour)
    }

    /// A highlight from `start` to `end`, with no quote, not orphaned.
    pub fn range(start: Location, end: Location, colour: HighlightColour) -> Self {
        Self {
            target: AnnotationTarget::Range { start, end },
            colour,
            quote: None,
            orphaned: false,
        }
    }

    /// A highlight between carets `a` and `b`, in document order, kept
    /// where `map` says their characters are; `None` when a caret isn't
    /// on the text.
    pub fn from_carets(
        a: Caret,
        b: Caret,
        colour: HighlightColour,
        map: &LocationMap,
    ) -> Option<Self> {
        let (start, end) = (a.min(b), a.max(b));
        Some(Self::range(
            map.location(start.page, start.char)?,
            map.location(end.page, end.char)?,
            colour,
        ))
    }

    /// Where it starts and ends in the text.
    pub fn span(&self) -> (Location, Location) {
        match self.target {
            AnnotationTarget::Range { start, end } => (start, end),
        }
    }

    /// Puts it on the characters from `start` to `end`.
    pub fn set_span(&mut self, start: Location, end: Location) {
        self.target = AnnotationTarget::Range { start, end };
    }

    /// The highlighted characters on `page`, given its char count, with
    /// characters where `map` says; none for an orphaned highlight, or one
    /// off the text.
    pub fn on_page(
        &self,
        page: usize,
        char_count: usize,
        map: &LocationMap,
    ) -> Option<Range<usize>> {
        if self.orphaned {
            return None;
        }
        let (start, end) = self.carets(map)?;
        range_on_page(start, end, page, char_count)
    }

    /// The pages from start to end, as `map` lays them out; empty off the
    /// text.
    #[allow(clippy::reversed_empty_ranges)]
    pub fn pages(&self, map: &LocationMap) -> RangeInclusive<usize> {
        match self.carets(map) {
            Some((start, end)) => start.page..=end.page,
            None => 1..=0,
        }
    }

    /// Its ends as carets on the pages `map` lays out; `None` off the
    /// text.
    pub fn carets(&self, map: &LocationMap) -> Option<(Caret, Caret)> {
        let caret = |at: Location| map.page_char(at).map(|(page, char)| Caret { page, char });
        let (start, end) = self.span();
        Some((caret(start)?, caret(end)?))
    }
}

/// A document's highlights, with the snapshots its changes can be undone
/// and redone through: each change keeps the list as it was before it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Annotations {
    items: Vec<Annotation>,
    undo: Vec<Vec<Annotation>>,
    redo: Vec<Vec<Annotation>>,
}

impl Annotations {
    /// The highlights in `items`, less any whose end is not after its
    /// start; no history to undo.
    pub fn from_items(items: Vec<Annotation>) -> Self {
        Self {
            items: items
                .into_iter()
                .filter(|h| h.span().0 < h.span().1)
                .collect(),
            ..Self::default()
        }
    }

    pub fn items(&self) -> &[Annotation] {
        &self.items
    }

    pub fn get(&self, index: usize) -> Option<&Annotation> {
        self.items.get(index)
    }

    /// Replaces the list with `items` without an undo step; with
    /// `relocated`, the old history no longer fits and is cleared.
    pub fn anchored(&mut self, items: Vec<Annotation>, relocated: bool) {
        self.items = items;
        if relocated {
            self.undo.clear();
            self.redo.clear();
        }
    }

    /// Adds `highlight` as one change, keeping its index; `None`, and no
    /// change, for an empty or backwards range.
    pub fn add(&mut self, highlight: Annotation) -> Option<usize> {
        if highlight.span().0 >= highlight.span().1 {
            return None;
        }
        let index = self.items.len();
        self.record();
        self.items.push(highlight);
        Some(index)
    }

    /// Gives highlight `index` the colour `colour`; `false`, and no
    /// change, when it is missing or already that colour.
    pub fn set_colour(&mut self, index: usize, colour: HighlightColour) -> bool {
        if self.get(index).is_none_or(|h| h.colour == colour) {
            return false;
        }
        self.record();
        self.items[index].colour = colour;
        true
    }

    /// Resizes highlight `index` to the range between `a` and `b`, in
    /// document order; `false`, and no change, when it is missing,
    /// already that range, or the range holds nothing.
    pub fn set_range(&mut self, index: usize, a: Caret, b: Caret, map: &LocationMap) -> bool {
        let (start, end) = (a.min(b), a.max(b));
        let Some(current) = self.get(index) else {
            return false;
        };
        let (Some(start), Some(end)) = (
            map.location(start.page, start.char),
            map.location(end.page, end.char),
        ) else {
            return false;
        };
        if start >= end || current.span() == (start, end) {
            return false;
        }
        self.record();
        let item = &mut self.items[index];
        item.set_span(start, end);
        item.quote = None;
        true
    }

    /// Removes highlight `index`, returning it; `None` when there is no
    /// such highlight.
    pub fn remove(&mut self, index: usize) -> Option<Annotation> {
        if index >= self.items.len() {
            return None;
        }
        self.record();
        Some(self.items.remove(index))
    }

    /// Steps back one change, keeping it for [`redo`](Self::redo);
    /// `false` with nothing left to undo.
    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(&mut self.items, previous));
        true
    }

    /// Steps forward one undone change; `false` with nothing left to
    /// redo.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(&mut self.items, next));
        true
    }

    /// The index of the highlight covering the point `p` on its page: of
    /// those covering it, the one spanning fewest pages and then fewest
    /// characters, the newest of equals.
    pub fn at_point(&self, p: DocPoint, text: &PageText, map: &LocationMap) -> Option<usize> {
        let covers = |h: &Annotation| {
            let Some(range) = h.on_page(p.page, text.char_count(), map) else {
                return false;
            };
            let inside = |r: &noido_text::Rect| {
                r.x <= p.x && p.x <= r.x + r.width && r.y <= p.y && p.y <= r.y + r.height
            };
            text.rects(range).iter().any(inside)
        };
        // Parts, not pages: the same on fixed pages. In text that reflows,
        // highlights in one part tie and characters decide, and one that
        // crosses into the next chapter counts as wider whatever the
        // layout; close enough for picking among overlapping highlights.
        let span = |h: &Annotation| {
            let (start, end) = h.span();
            (end.part - start.part, end.char.saturating_sub(start.char))
        };
        self.items
            .iter()
            .enumerate()
            .filter(|(_, h)| covers(h))
            .min_by_key(|&(index, h)| (span(h), Reverse(index)))
            .map(|(index, _)| index)
    }

    /// Keeps the list as it is for undo, within [`UNDO_LIMIT`] steps, and
    /// drops what could have been redone.
    fn record(&mut self) {
        let items = self.items.clone();
        if self.undo.len() >= UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(items);
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use noido_text::testing::page;

    fn fixed() -> LocationMap {
        LocationMap::identity()
    }

    /// Part 0 over two pages, page 1's text starting at char 120.
    fn two_pages() -> LocationMap {
        let run = |char, chars| noido_engine::Run {
            start: Location { part: 0, char },
            chars,
            top: 36.0,
            bottom: 46.0,
        };
        LocationMap::from_lines(vec![vec![run(0, 120)], vec![run(120, 30)]])
    }

    #[test]
    fn a_highlight_draws_where_the_map_puts_it() {
        let h = Annotation {
            target: AnnotationTarget::Range {
                start: Location { part: 0, char: 123 },
                end: Location { part: 0, char: 130 },
            },
            ..highlight((0, 0), (0, 1), HighlightColour::Yellow)
        };
        assert_eq!(h.on_page(0, 120, &two_pages()), None);
        assert_eq!(h.on_page(1, 30, &two_pages()), Some(3..10));
        assert_eq!(h.pages(&two_pages()), 1..=1);
    }

    #[test]
    fn a_highlight_made_in_text_keeps_locations() {
        let h = Annotation::from_carets(at(1, 3), at(1, 10), HighlightColour::Green, &two_pages())
            .unwrap();
        assert_eq!(
            h.span(),
            (
                Location { part: 0, char: 123 },
                Location { part: 0, char: 130 }
            )
        );
    }

    #[test]
    fn a_highlight_resized_in_text_keeps_locations() {
        let mut highlights = Annotations::default();
        highlights.add(
            Annotation::from_carets(at(1, 3), at(1, 10), HighlightColour::Green, &two_pages())
                .unwrap(),
        );
        assert!(highlights.set_range(0, at(0, 100), at(1, 10), &two_pages()));
        assert_eq!(
            highlights.items()[0].span().0,
            Location { part: 0, char: 100 }
        );
    }

    #[test]
    fn a_highlight_past_the_text_is_on_no_page() {
        let h = Annotation {
            target: AnnotationTarget::Range {
                start: Location { part: 0, char: 900 },
                end: Location { part: 0, char: 910 },
            },
            ..highlight((0, 0), (0, 1), HighlightColour::Yellow)
        };
        assert_eq!(h.on_page(1, 30, &two_pages()), None);
        assert!(h.pages(&two_pages()).is_empty());
    }

    fn at(page: usize, char: usize) -> Caret {
        Caret { page, char }
    }

    fn point(x: f32, y: f32) -> DocPoint {
        DocPoint { page: 0, x, y }
    }

    fn highlight(
        start: (usize, usize),
        end: (usize, usize),
        colour: HighlightColour,
    ) -> Annotation {
        Annotation::new(at(start.0, start.1), at(end.0, end.1), colour)
    }

    fn quote(exact: &str) -> Quote {
        Quote {
            exact: exact.into(),
            prefix: String::new(),
            suffix: String::new(),
        }
    }

    fn orphan(mut h: Annotation) -> Annotation {
        h.orphaned = true;
        h
    }

    #[test]
    fn add_and_on_page_across_pages() {
        let spanning = highlight((0, 4), (2, 3), HighlightColour::Yellow);
        assert_eq!(spanning.on_page(0, 11, &fixed()), Some(4..11));
        assert_eq!(spanning.on_page(1, 5, &fixed()), Some(0..5));
        assert_eq!(spanning.on_page(2, 5, &fixed()), Some(0..3));
        assert_eq!(spanning.on_page(3, 5, &fixed()), None);
        assert_eq!(spanning.pages(&fixed()), 0..=2);

        let empty = highlight((0, 4), (0, 4), HighlightColour::Yellow);
        let backwards = highlight((2, 3), (0, 4), HighlightColour::Yellow);
        let mut highlights =
            Annotations::from_items(vec![spanning.clone(), empty.clone(), backwards.clone()]);
        assert_eq!(highlights.items(), std::slice::from_ref(&spanning));
        assert_eq!(highlights.add(empty.clone()), None);
        assert_eq!(highlights.add(backwards.clone()), None);
        assert_eq!(highlights.items(), std::slice::from_ref(&spanning));
    }

    #[test]
    fn set_colour_set_range_and_remove() {
        let yellow = HighlightColour::Yellow;
        let mut highlights = Annotations::from_items(vec![highlight((0, 2), (0, 5), yellow)]);

        assert!(highlights.set_colour(0, HighlightColour::Green));
        assert_eq!(highlights.get(0).unwrap().colour, HighlightColour::Green);
        assert!(!highlights.set_colour(0, HighlightColour::Green));

        assert!(highlights.set_range(0, at(0, 9), at(0, 2), &fixed()));
        let green = highlight((0, 2), (0, 9), HighlightColour::Green);
        assert_eq!(highlights.get(0), Some(&green));

        assert!(!highlights.set_range(0, at(0, 4), at(0, 4), &fixed()));
        assert_eq!(highlights.get(0), Some(&green));

        assert_eq!(highlights.remove(0), Some(green.clone()));
        assert!(highlights.items().is_empty());
        assert_eq!(highlights.remove(0), None);
    }

    #[test]
    fn undo_and_redo_lifecycle() {
        let mut highlights = Annotations::default();
        assert!(!highlights.undo());
        assert!(!highlights.redo());

        let added = highlight((0, 0), (0, 5), HighlightColour::Yellow);
        let blue = highlight((0, 0), (0, 5), HighlightColour::Blue);
        let resized = highlight((0, 1), (0, 3), HighlightColour::Blue);
        assert_eq!(highlights.add(added.clone()), Some(0));
        assert!(highlights.set_colour(0, HighlightColour::Blue));
        assert!(highlights.set_range(0, at(0, 1), at(0, 3), &fixed()));
        assert_eq!(highlights.remove(0), Some(resized.clone()));
        assert!(highlights.items().is_empty());

        // Back through the remove, the resize, the recolour and the add.
        assert!(highlights.undo());
        assert_eq!(highlights.items(), std::slice::from_ref(&resized));
        assert!(highlights.undo());
        assert_eq!(highlights.items(), std::slice::from_ref(&blue));
        assert!(highlights.undo());
        assert_eq!(highlights.items(), std::slice::from_ref(&added));
        assert!(highlights.undo());
        assert!(highlights.items().is_empty());
        assert!(!highlights.undo());

        // And forward through them again.
        assert!(highlights.redo());
        assert_eq!(highlights.items(), std::slice::from_ref(&added));
        assert!(highlights.redo());
        assert_eq!(highlights.items(), std::slice::from_ref(&blue));
        assert!(highlights.redo());
        assert_eq!(highlights.items(), std::slice::from_ref(&resized));
        assert!(highlights.redo());
        assert!(highlights.items().is_empty());
        assert!(!highlights.redo());

        // A new change after an undo drops what could have been redone.
        assert!(highlights.undo());
        let pink = highlight((1, 0), (1, 2), HighlightColour::Pink);
        assert_eq!(highlights.add(pink.clone()), Some(1));
        assert!(!highlights.redo());
        assert_eq!(highlights.items(), &[resized.clone(), pink.clone()]);

        // Changes that change nothing record no step.
        let mut highlights = Annotations::from_items(vec![blue.clone()]);
        assert!(!highlights.set_colour(0, HighlightColour::Blue));
        assert!(!highlights.set_range(0, at(0, 0), at(0, 5), &fixed()));
        assert!(!highlights.undo());
    }

    #[test]
    fn undo_limit_caps_history() {
        let mut highlights = Annotations::default();
        for char in 0..UNDO_LIMIT + 10 {
            let step = highlight((0, char), (0, char + 1), HighlightColour::Yellow);
            assert_eq!(highlights.add(step), Some(char));
        }
        let mut steps = 0;
        while highlights.undo() {
            steps += 1;
        }
        assert_eq!(steps, UNDO_LIMIT);
        assert_eq!(highlights.items().len(), 10);
    }

    #[test]
    fn at_point_picks_shorter_then_newer() {
        let text = PageText::new(page(&["the cat sat", "on the mat"]));
        let mut highlights = Annotations::default();
        let line = highlight((0, 0), (0, 11), HighlightColour::Yellow);
        let word = highlight((0, 4), (0, 7), HighlightColour::Green);
        assert_eq!(highlights.add(line.clone()), Some(0));
        assert_eq!(highlights.add(word.clone()), Some(1));

        assert_eq!(
            highlights.at_point(point(95.0, 95.0), &text, &fixed()),
            Some(1)
        );
        assert_eq!(
            highlights.at_point(point(75.0, 95.0), &text, &fixed()),
            Some(0)
        );
        assert_eq!(
            highlights.at_point(point(300.0, 400.0), &text, &fixed()),
            None
        );

        // Two equal ranges: the newer wins.
        let twins = Annotations::from_items(vec![line.clone(), word.clone(), word.clone()]);
        assert_eq!(twins.at_point(point(95.0, 95.0), &text, &fixed()), Some(2));
    }

    #[test]
    fn orphaned_highlight_is_not_on_any_page() {
        let h = orphan(highlight((0, 0), (0, 7), HighlightColour::Yellow));
        assert_eq!(h.on_page(0, 20, &fixed()), None);
        assert_eq!(h.pages(&fixed()), 0..=0);
    }

    #[test]
    fn orphaned_highlight_is_not_hit() {
        let text = PageText::new(page(&["the cat sat", "on the mat"]));
        let h = orphan(highlight((0, 4), (0, 7), HighlightColour::Green));
        let highlights = Annotations::from_items(vec![h]);
        assert_eq!(
            highlights.at_point(point(95.0, 95.0), &text, &fixed()),
            None
        );
    }

    #[test]
    fn set_range_drops_the_quote() {
        let mut h = highlight((0, 2), (0, 5), HighlightColour::Yellow);
        h.quote = Some(quote("llo"));
        let mut highlights = Annotations::from_items(vec![h]);
        assert!(highlights.set_range(0, at(0, 2), at(0, 9), &fixed()));
        assert_eq!(highlights.get(0).unwrap().quote, None);
    }

    #[test]
    fn relocation_clears_undo() {
        let new = PageText::new(page(&["so the cat"]));
        let mut h = highlight((0, 0), (0, 7), HighlightColour::Yellow);
        h.quote = Some(quote("the cat"));
        let mut highlights = Annotations::default();
        highlights.add(h);
        highlights.add(highlight((0, 8), (0, 9), HighlightColour::Green));
        assert!(highlights.undo());
        assert!(highlights.redo());
        let result = crate::anchor(highlights.items(), &[&new], false, true);
        assert!(result.relocated);
        highlights.anchored(result.items, result.relocated);
        assert!(!highlights.undo());
    }

    #[test]
    fn anchored_keeps_history_unless_relocated() {
        let mut highlights = Annotations::default();
        highlights.add(highlight((0, 0), (0, 3), HighlightColour::Yellow));
        highlights.add(highlight((0, 5), (0, 8), HighlightColour::Green));
        let mut with_quotes = highlights.items().to_vec();
        for h in &mut with_quotes {
            h.quote = Some(quote("x"));
        }
        highlights.anchored(with_quotes.clone(), false);
        assert_eq!(highlights.items(), with_quotes.as_slice());
        assert!(highlights.undo());

        let moved = vec![highlight((0, 1), (0, 4), HighlightColour::Yellow)];
        highlights.anchored(moved.clone(), true);
        assert_eq!(highlights.items(), moved.as_slice());
        assert!(!highlights.undo());
        assert!(!highlights.redo());
    }
}
