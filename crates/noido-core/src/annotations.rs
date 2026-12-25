//! Annotations on the page: coloured character ranges, and the undo and
//! redo history of changes to them.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::ops::{Range, RangeInclusive};

use noido_text::PageText;

use crate::selection::range_on_page;
use crate::{Caret, DocPoint, PageTextState};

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

/// Something the reader put on the document: a highlight, with or
/// without a note, or a note at a spot in the text.
#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    pub target: AnnotationTarget,
    /// Always there on a highlight; a note at a spot may have one.
    pub colour: Option<HighlightColour>,
    /// The reader's note on it; a spot always has one.
    pub note: Option<Note>,
    /// The text it was made over, to find it again if the text moves.
    pub quote: Option<Quote>,
    /// Whether it could not be found again: kept, but not drawn and not
    /// hit.
    pub orphaned: bool,
    /// Without a quote, whether its place is from contents that the document
    /// no longer has: it takes no quote from the text that is there now.
    /// Never set with a quote, which finds it in any contents.
    pub old_place: bool,
}

/// What an annotation is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnnotationTarget {
    /// A run of characters, from `start` (included) to `end` (excluded)
    /// in document order; `start < end`.
    Range { start: Location, end: Location },
    /// A spot in the text: the gap before `at`.
    Spot { at: Location },
}

/// The reader's words on an annotation, and how its card was last left.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// As the reader wrote it: Markdown, shown as written.
    pub text: String,
    /// The card's width and height in points, once resized.
    pub size: Option<[f32; 2]>,
    /// The card's place from its icon in points, once moved.
    pub offset: Option<[f32; 2]>,
}

impl Note {
    /// A note holding `text`, its card as it first comes.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            size: None,
            offset: None,
        }
    }
}

/// The text a highlight covers, with some around it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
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
            colour: Some(colour),
            note: None,
            quote: None,
            orphaned: false,
            old_place: false,
        }
    }

    /// A highlight between carets `a` and `b`, in document order, kept
    /// where `map` says their characters are; `None` when a caret isn't
    /// on the text, or in text that reflows nothing is between them. There
    /// it ends right after its last character, whatever comes before the
    /// next one in the source: what is written there later isn't in it.
    /// `text` gives the pages' text, by which a space that hangs at a line's
    /// end is told, and left out.
    pub fn from_carets<'a>(
        a: Caret,
        b: Caret,
        colour: HighlightColour,
        map: &LocationMap,
        text: impl Fn(usize) -> PageTextState<'a>,
    ) -> Option<Self> {
        let (start, end) = span_between(a, b, map, text)?;
        Some(Self::range(start, end, colour))
    }

    /// Whether there is anything between the carets `a` and `b` for a highlight
    /// to be on: see [`from_carets`](Self::from_carets).
    pub fn fits<'a>(
        a: Caret,
        b: Caret,
        map: &LocationMap,
        text: impl Fn(usize) -> PageTextState<'a>,
    ) -> bool {
        span_between(a, b, map, text).is_some_and(|(start, end)| start < end)
    }

    /// A note at the gap before `at`, with no colour or quote.
    pub fn spot(at: Location, note: Note) -> Self {
        Self {
            target: AnnotationTarget::Spot { at },
            colour: None,
            note: Some(note),
            quote: None,
            orphaned: false,
            old_place: false,
        }
    }

    /// Whether it is a highlight: on a run of characters.
    pub fn is_highlight(&self) -> bool {
        matches!(self.target, AnnotationTarget::Range { .. })
    }

    /// Where it starts and ends in the text; a spot starts and ends at
    /// its gap.
    pub fn span(&self) -> (Location, Location) {
        match self.target {
            AnnotationTarget::Range { start, end } => (start, end),
            AnnotationTarget::Spot { at } => (at, at),
        }
    }

    /// Puts it from `start` to `end`: a highlight on those characters, a
    /// spot at `start`.
    pub fn set_span(&mut self, start: Location, end: Location) {
        self.target = match self.target {
            AnnotationTarget::Range { .. } => AnnotationTarget::Range { start, end },
            AnnotationTarget::Spot { .. } => AnnotationTarget::Spot { at: start },
        };
    }

    /// Whether it may be kept: a highlight on some characters, a spot
    /// with a note.
    fn is_whole(&self) -> bool {
        match self.target {
            AnnotationTarget::Range { start, end } => start < end,
            AnnotationTarget::Spot { .. } => self.note.is_some(),
        }
    }

    /// Where its note's icon goes, as a caret on the pages `map` lays
    /// out: a spot's gap, a highlight's end.
    pub fn caret(&self, map: &LocationMap) -> Option<Caret> {
        let at = self.span().1;
        map.page_char(at).map(|(page, char)| Caret { page, char })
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
        if self.orphaned || !self.is_highlight() {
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

/// Where a highlight between the carets `a` and `b` starts and ends; `None`
/// when a caret isn't on the text, or in text that reflows nothing is
/// between them. See [`Annotation::from_carets`].
fn span_between<'a>(
    a: Caret,
    b: Caret,
    map: &LocationMap,
    text: impl Fn(usize) -> PageTextState<'a>,
) -> Option<(Location, Location)> {
    let (start, end) = (a.min(b), a.max(b));
    let start = map.location(start.page, start.char)?;
    let end = if map.reflows() {
        end_before(end, map, text)?
    } else {
        end.into()
    };
    (!map.reflows() || start < end).then_some((start, end))
}

/// One past the last character with a source that is before `caret` and has a
/// width, in text that reflows: the spaces a line is broken at have none. On
/// a page whose text isn't known, they count too. Something drawn that has a
/// place but no characters in the source, as a figure has, is before it too:
/// then the end is one past that place. Where a part or the document ends with
/// it, or text follows it at once, that is no place or the text's own, and the
/// end is where `caret` is.
fn end_before<'a>(
    caret: Caret,
    map: &LocationMap,
    text: impl Fn(usize) -> PageTextState<'a>,
) -> Option<Location> {
    let after = |at: Location, chars| Location {
        char: at.char + chars,
        ..at
    };
    for page in (0..=caret.page).rev() {
        let text = match text(page) {
            PageTextState::Known(text) => Some(text),
            PageTextState::Unknown => None,
        };
        let blank = |c: char| c.is_whitespace();
        // Of a turned line, the height is what a space doesn't have.
        let thin = |r: noido_text::Rect| r.width.min(r.height) < 0.1;
        let hangs = |text: &PageText, at: usize| {
            text.text().chars().nth(at).is_some_and(blank)
                && text.rects(at..at + 1).into_iter().all(thin)
        };
        let before = if page == caret.page {
            caret.char
        } else {
            usize::MAX
        };
        let runs: Vec<_> = (map.runs_on(page))
            .take_while(|(offset, _)| *offset < before)
            .collect();
        for (offset, run) in runs.into_iter().rev() {
            if run.chars == 0 {
                let drawn =
                    text.is_none_or(|t| t.text().chars().nth(offset).is_some_and(|c| !blank(c)));
                if !drawn {
                    continue;
                }
                // Where the text after it starts, if one past its place is
                // no place, or one in that text.
                let next = map.location(caret.page, caret.char);
                let own = after(run.start, 1);
                let same = |next| map.page_char(next) == map.page_char(own);
                let next = next.unwrap_or(run.start);
                return Some(if same(next) { own } else { next });
            }
            let last = (0..run.chars.min(before - offset))
                .rev()
                .find(|i| !text.is_some_and(|text| hangs(text, offset + i)));
            if let Some(last) = last {
                return Some(after(run.start, last + 1));
            }
        }
    }
    None
}

/// A document's highlights, with the snapshots its changes can be undone
/// and redone through: each change keeps the list as it was before it.
#[derive(Clone, Debug, Default, PartialEq)]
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
            items: items.into_iter().filter(Annotation::is_whole).collect(),
            ..Self::default()
        }
    }

    pub fn items(&self) -> &[Annotation] {
        &self.items
    }

    pub fn get(&self, index: usize) -> Option<&Annotation> {
        self.items.get(index)
    }

    /// Replaces the list with `items`, the same annotations as they were
    /// found in the text, without an undo step. With `drop_steps` there is
    /// nothing to undo or redo after it. Otherwise the lists to come back
    /// have what was found out here too: they are still a change apart, and
    /// what is in this one needn't be looked for again.
    pub fn anchored(&mut self, items: Vec<Annotation>, drop_steps: bool) {
        let asked = std::mem::replace(&mut self.items, items);
        if drop_steps {
            self.undo.clear();
            self.redo.clear();
            return;
        }
        type Place<'a> = (AnnotationTarget, Option<&'a Quote>, bool);
        let changed = |(a, b): &(&Annotation, &Annotation)| {
            (a.target, a.orphaned, &a.quote) != (b.target, b.orphaned, &b.quote)
        };
        let found: HashMap<Place, &Annotation> = asked
            .iter()
            .zip(&self.items)
            .filter(changed)
            .map(|(a, b)| ((a.target, a.quote.as_ref(), a.old_place), b))
            .collect();
        for item in self.undo.iter_mut().chain(&mut self.redo).flatten() {
            let place = (item.target, item.quote.as_ref(), item.old_place);
            if let Some(now) = found.get(&place).map(|&now| now.clone()) {
                item.target = now.target;
                item.quote = now.quote;
                item.orphaned = now.orphaned;
            }
        }
    }

    /// Gives those without a quote the one that `quote` finds at their place,
    /// if it does: not an undo step, and in the lists to undo and redo too.
    /// Those with an [`old_place`](Annotation::old_place) take none.
    pub fn fill_quotes(&mut self, quote: impl Fn(&Annotation) -> Option<Quote>) {
        for item in self.all_mut() {
            if item.quote.is_none() && !item.old_place {
                item.quote = quote(item);
            }
        }
    }

    /// The document has other contents now: those without a quote have an
    /// [`old_place`](Annotation::old_place), in the lists to undo and redo
    /// too.
    pub fn contents_changed(&mut self) {
        for item in self.all_mut() {
            item.old_place = item.quote.is_none();
        }
    }

    /// The annotations in every list there is.
    fn all_mut(&mut self) -> impl Iterator<Item = &mut Annotation> {
        let steps = self.undo.iter_mut().chain(&mut self.redo);
        self.items.iter_mut().chain(steps.flatten())
    }

    /// Adds `highlight` as one change, keeping its index; `None`, and no
    /// change, for an empty or backwards range, or a spot with no note.
    pub fn add(&mut self, highlight: Annotation) -> Option<usize> {
        if !highlight.is_whole() {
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
        if self.get(index).is_none_or(|h| h.colour == Some(colour)) {
            return false;
        }
        self.record();
        self.items[index].colour = Some(colour);
        true
    }

    /// Those with a note and a place, with their indices.
    pub fn notes(&self) -> impl Iterator<Item = (usize, &Annotation)> {
        self.items
            .iter()
            .enumerate()
            .filter(|(_, a)| a.note.is_some() && !a.orphaned)
    }

    /// Gives `index` the note `note`, as one change; `None` takes its
    /// note away, and a spot with it. `false`, and no change, when it is
    /// missing or already has that note.
    pub fn set_note(&mut self, index: usize, note: Option<Note>) -> bool {
        let Some(item) = self.get(index) else {
            return false;
        };
        if item.note == note {
            return false;
        }
        self.record();
        if note.is_none() && !self.items[index].is_highlight() {
            self.items.remove(index);
        } else {
            self.items[index].note = note;
        }
        true
    }

    /// Sets the text of `index`'s note, keeping its card; an empty text
    /// takes the note away (see [`Annotations::set_note`]).
    pub fn set_note_text(&mut self, index: usize, text: &str) -> bool {
        let Some(item) = self.get(index) else {
            return false;
        };
        let note = (!text.is_empty()).then(|| Note {
            text: text.to_owned(),
            ..item.note.clone().unwrap_or_else(|| Note::new(""))
        });
        self.set_note(index, note)
    }

    /// Sets where `index`'s card was left: its size and its offset from
    /// the icon; `false` without a note, or with no change. Not an undo
    /// step: where a card sits is the reader's arrangement, not an edit.
    pub fn set_card(
        &mut self,
        index: usize,
        size: Option<[f32; 2]>,
        offset: Option<[f32; 2]>,
    ) -> bool {
        let Some(note) = self.items.get_mut(index).and_then(|a| a.note.as_mut()) else {
            return false;
        };
        if note.size == size && note.offset == offset {
            return false;
        }
        note.size = size;
        note.offset = offset;
        true
    }

    /// Resizes highlight `index` to the range between `a` and `b`, as
    /// [`Annotation::from_carets`] has it; `false`, and no change, when it
    /// is missing, already that range, or the range holds nothing.
    pub fn set_range<'a>(
        &mut self,
        index: usize,
        a: Caret,
        b: Caret,
        map: &LocationMap,
        text: impl Fn(usize) -> PageTextState<'a>,
    ) -> bool {
        let Some(current) = self.get(index).filter(|a| a.is_highlight()) else {
            return false;
        };
        let Some((start, end)) = span_between(a, b, map, &text).filter(|(a, b)| a < b) else {
            return false;
        };
        // One saved before highlights ended at their last character may go
        // on to the next: its ends are on the page where they were.
        let same = |(a, b)| span_between(a, b, map, &text) == Some((start, end));
        if current.span() == (start, end) || current.carets(map).is_some_and(same) {
            return false;
        }
        self.record();
        let item = &mut self.items[index];
        item.set_span(start, end);
        item.quote = None;
        item.old_place = false;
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
        let now = std::mem::replace(&mut self.items, previous);
        keep_cards(&now, &mut self.items);
        self.redo.push(now);
        true
    }

    /// Steps forward one undone change; `false` with nothing left to
    /// redo.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let now = std::mem::replace(&mut self.items, next);
        keep_cards(&now, &mut self.items);
        self.undo.push(now);
        true
    }

    /// Whether there is a change to undo or redo.
    pub fn has_steps(&self) -> bool {
        !(self.undo.is_empty() && self.redo.is_empty())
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

/// Gives each note in `into` the card size and place it has in `from`: undo
/// and redo step through edits, and leave the cards where the reader put
/// them. The two lists are one change apart, and what it left alone is in
/// the same order in both: the n-th is the n-th when they are as long, and
/// otherwise counted from the start up to the one that came or went, and
/// from the end after it. Not matched by target: two notes may have one.
fn keep_cards(from: &[Annotation], into: &mut [Annotation]) {
    let alike = |a: &Annotation, b: &Annotation| {
        let same_text = match (&a.note, &b.note) {
            (Some(a), Some(b)) => a.text == b.text,
            (a, b) => a.is_none() && b.is_none(),
        };
        a.target == b.target && a.colour == b.colour && same_text
    };
    let (olds, news) = (from.len(), into.len());
    let before = if olds == news {
        news
    } else {
        from.iter()
            .zip(into.iter())
            .take_while(|(a, b)| alike(a, b))
            .count()
    };
    for (index, item) in into.iter_mut().enumerate() {
        let old = if index < before {
            Some(index)
        } else {
            (index + olds)
                .checked_sub(news)
                .filter(|&old| old >= before)
        };
        let card = old.and_then(|old| from[old].note.as_ref());
        if let (Some(note), Some(card)) = (item.note.as_mut(), card) {
            note.size = card.size;
            note.offset = card.offset;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use noido_text::testing::page;

    fn fixed() -> LocationMap {
        LocationMap::identity()
    }

    /// No page's text is at hand.
    fn unknown<'a>(_: usize) -> PageTextState<'a> {
        PageTextState::Unknown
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
        let h = Annotation::from_carets(
            at(1, 3),
            at(1, 10),
            HighlightColour::Green,
            &two_pages(),
            unknown,
        )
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
            Annotation::from_carets(
                at(1, 3),
                at(1, 10),
                HighlightColour::Green,
                &two_pages(),
                unknown,
            )
            .unwrap(),
        );
        assert!(highlights.set_range(0, at(0, 100), at(1, 10), &two_pages(), unknown));
        assert_eq!(
            highlights.items()[0].span().0,
            Location { part: 0, char: 100 }
        );
    }

    /// Two parts. Page 0 has "one two " (the space hangs at a line's end),
    /// "three" 3 characters further on in the source, and a figure. Page 1
    /// is a figure. Page 2 has the next part's "four".
    fn with_gaps() -> (Vec<PageText>, LocationMap) {
        let run = |part, char, chars| noido_engine::Run {
            start: Location { part, char },
            chars,
            top: 36.0,
            bottom: 46.0,
        };
        let mut first = page(&["one two ", "three[image]"]);
        // The space at the line's end hangs.
        let [start, _, _, top] = first[7].quad.corners;
        first[7].quad.corners = [start, start, top, top];
        let texts = vec![
            PageText::new(first),
            PageText::new(page(&["[image]"])),
            PageText::new(page(&["four"])),
        ];
        let map = LocationMap::from_placed(vec![
            vec![(0, run(0, 0, 8)), (9, run(0, 11, 5)), (14, run(0, 18, 0))],
            vec![(0, run(0, 20, 0))],
            vec![(0, run(1, 0, 4))],
        ]);
        (texts, map)
    }

    #[test]
    fn a_highlight_ends_after_the_last_character_drawn_in_it() {
        let (texts, map) = with_gaps();
        assert_eq!(texts[0].text(), "one two \nthree[image]");
        let known = |page: usize| match texts.get(page) {
            Some(text) => PageTextState::Known(text),
            None => PageTextState::Unknown,
        };
        let end = |b| {
            let made = Annotation::from_carets(at(0, 1), b, HighlightColour::Pink, &map, known);
            let end = made.unwrap().span().1;
            (end.part, end.char)
        };
        // Inside a line, a space counts as any character.
        assert_eq!((end(at(0, 3)), end(at(0, 4))), ((0, 3), (0, 4)));
        // At a line's end, before the space, after it, and where the next
        // line starts.
        for char in [7, 8, 9] {
            assert_eq!(end(at(0, char)), (0, 7), "{char}");
        }
        assert_eq!(end(at(0, 10)), (0, 12));
        // Before a figure, and over it to the next, which is on a page of its
        // own; over that, where the next part starts.
        assert_eq!((end(at(0, 14)), end(at(1, 0))), ((0, 16), (0, 19)));
        assert_eq!((end(at(1, 7)), end(at(2, 0))), ((0, 20), (1, 0)));
        assert_eq!(end(at(2, 4)), (1, 4));
        // Past the last page, the text ends.
        assert_eq!(end(at(3, 0)), (1, 4));
        // Only a hanging space is no highlight.
        let made = Annotation::from_carets(at(0, 7), at(0, 9), HighlightColour::Pink, &map, known);
        assert_eq!(made, None);
        // Without the page's text, the space can't be told.
        let made =
            Annotation::from_carets(at(0, 1), at(0, 9), HighlightColour::Pink, &map, unknown);
        assert_eq!(made.unwrap().span().1.char, 8);
    }

    #[test]
    fn a_highlight_is_resized_to_the_last_character_drawn_in_it() {
        let (texts, map) = with_gaps();
        let known = |page: usize| match texts.get(page) {
            Some(text) => PageTextState::Known(text),
            None => PageTextState::Unknown,
        };
        let place = |char| Location { part: 0, char };
        let mut list = Annotations::default();
        // As one was saved that went on to where the next line starts.
        list.add(Annotation::range(
            place(1),
            place(11),
            HighlightColour::Pink,
        ));
        let (start, end) = list.items()[0].carets(&map).unwrap();
        assert_eq!((start, end), (at(0, 1), at(0, 9)));
        // Its handles let go of where they were, or as near the words' end.
        for caret in [end, at(0, 8), at(0, 7)] {
            assert!(!list.set_range(0, start, caret, &map, known), "{caret:?}");
        }
        assert!(list.set_range(0, start, at(0, 3), &map, known));
        assert!(list.set_range(0, start, end, &map, known));
        assert_eq!(list.items()[0].span(), (place(1), place(7)));
        let (_, end) = list.items()[0].carets(&map).unwrap();
        assert!(!list.set_range(0, start, end, &map, known));
        // Not to a hanging space alone.
        assert!(!list.set_range(0, at(0, 7), at(0, 9), &map, known));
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
        assert_eq!(
            highlights.get(0).unwrap().colour,
            Some(HighlightColour::Green)
        );
        assert!(!highlights.set_colour(0, HighlightColour::Green));

        assert!(highlights.set_range(0, at(0, 9), at(0, 2), &fixed(), unknown));
        let green = highlight((0, 2), (0, 9), HighlightColour::Green);
        assert_eq!(highlights.get(0), Some(&green));

        assert!(!highlights.set_range(0, at(0, 4), at(0, 4), &fixed(), unknown));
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
        assert!(highlights.set_range(0, at(0, 1), at(0, 3), &fixed(), unknown));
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
        assert!(!highlights.set_range(0, at(0, 0), at(0, 5), &fixed(), unknown));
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

    /// A list that comes back later, maybe in other contents, has the quotes
    /// that were at hand when it was put aside.
    #[test]
    fn quotes_are_filled_in_the_lists_to_undo_and_redo_too() {
        let mut list = Annotations::default();
        for start in [0, 10, 20] {
            list.add(highlight((0, start), (0, start + 5), HighlightColour::Pink));
        }
        list.undo();
        list.fill_quotes(|h| Some(quote(&h.span().0.char.to_string())));
        let quotes = |list: &Annotations| -> Vec<Option<Quote>> {
            list.items().iter().map(|h| h.quote.clone()).collect()
        };
        let [a, b, c] = ["0", "10", "20"].map(|exact| Some(quote(exact)));
        assert!(list.redo());
        assert_eq!(quotes(&list), [a.clone(), b.clone(), c]);
        assert!(list.undo());
        assert_eq!(quotes(&list), [a.clone(), b]);
        assert!(list.undo());
        assert_eq!(quotes(&list), [a]);
    }

    /// The new range was chosen in the text there is now.
    #[test]
    fn a_resized_highlight_from_older_contents_gets_a_quote() {
        let old = highlight((0, 0), (0, 5), HighlightColour::Pink);
        let mut list = Annotations::from_items(vec![old]);
        list.contents_changed();
        let fill = |list: &mut Annotations| list.fill_quotes(|_| Some(quote("the cat")));
        fill(&mut list);
        assert_eq!(list.items()[0].quote, None, "in its old place");
        assert!(list.set_range(0, at(0, 0), at(0, 7), &fixed(), unknown));
        fill(&mut list);
        assert_eq!(list.items()[0].quote, Some(quote("the cat")));
    }

    #[test]
    fn set_range_drops_the_quote() {
        let mut h = highlight((0, 2), (0, 5), HighlightColour::Yellow);
        h.quote = Some(quote("llo"));
        let mut highlights = Annotations::from_items(vec![h]);
        assert!(highlights.set_range(0, at(0, 2), at(0, 9), &fixed(), unknown));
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

    /// Those that the lists around it share with it are where it has them.
    #[test]
    fn what_was_found_goes_for_the_steps_that_are_kept() {
        let quoted = |start, exact: &str, colour| Annotation {
            quote: Some(quote(exact)),
            ..highlight((0, start), (0, start + 3), colour)
        };
        let (cat, dog) = (
            quoted(0, "cat", HighlightColour::Yellow),
            quoted(5, "dog", HighlightColour::Green),
        );
        // In another colour in the list before, and without its quote.
        let bare = highlight((0, 9), (0, 12), HighlightColour::Pink);
        let mut highlights = Annotations::default();
        highlights.add(cat.clone());
        highlights.add(bare.clone());
        highlights.set_colour(0, HighlightColour::Blue);
        highlights.add(dog.clone());
        assert!(highlights.undo());

        let mut moved = highlights.items().to_vec();
        moved[0].set_span(at(1, 0).into(), at(1, 3).into());
        moved[0].orphaned = true;
        moved[1].quote = Some(quote("cow"));
        highlights.anchored(moved.clone(), false);
        assert!(highlights.redo());
        assert_eq!(highlights.items(), [&moved[..], &[dog]].concat());
        assert!(highlights.undo() && highlights.undo());
        let yellow = Annotation {
            colour: cat.colour,
            ..moved[0].clone()
        };
        assert_eq!(highlights.items(), [yellow, moved[1].clone()]);

        // Not for one at the same place in other contents.
        let mut highlights = Annotations::default();
        highlights.add(bare.clone());
        highlights.contents_changed();
        highlights.remove(0);
        highlights.add(bare.clone());
        let filled = Annotation {
            quote: Some(quote("cow")),
            ..bare
        };
        highlights.anchored(vec![filled], false);
        assert!(highlights.undo() && highlights.undo());
        assert_eq!(highlights.items()[0].quote, None);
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

    fn note(text: &str) -> Note {
        Note {
            text: text.into(),
            size: None,
            offset: None,
        }
    }

    fn spot(part: usize, char: usize, text: &str) -> Annotation {
        Annotation::spot(Location { part, char }, note(text))
    }

    #[test]
    fn a_spot_needs_a_note() {
        let mut list = Annotations::default();
        let bare = Annotation {
            note: None,
            ..spot(0, 4, "x")
        };
        assert_eq!(list.add(bare.clone()), None);
        assert_eq!(list.add(spot(0, 4, "x")), Some(0));
        let loaded = Annotations::from_items(vec![bare, spot(0, 4, "y")]);
        assert_eq!(loaded.items().len(), 1);
        assert_eq!(loaded.items()[0].note.as_ref().unwrap().text, "y");
    }

    #[test]
    fn emptying_a_spots_note_removes_it() {
        let mut list = Annotations::default();
        list.add(spot(0, 4, "keep me"));
        assert!(list.set_note_text(0, ""));
        assert!(list.items().is_empty());
        assert!(list.undo());
        assert_eq!(list.items()[0].note.as_ref().unwrap().text, "keep me");
    }

    #[test]
    fn emptying_a_highlights_note_keeps_the_highlight() {
        let mut list = Annotations::default();
        list.add(highlight((0, 0), (0, 7), HighlightColour::Yellow));
        assert!(list.set_note_text(0, "a thought"));
        assert!(list.set_note_text(0, ""));
        assert_eq!(list.items().len(), 1);
        assert!(list.items()[0].is_highlight());
        assert_eq!(list.items()[0].note, None);
    }

    #[test]
    fn note_edits_share_the_highlight_history() {
        let mut list = Annotations::default();
        list.add(highlight((0, 0), (0, 7), HighlightColour::Yellow));
        list.set_colour(0, HighlightColour::Green);
        assert!(list.set_note_text(0, "x"));
        assert!(!list.set_note_text(0, "x"), "the same text is no change");
        assert!(list.undo());
        assert_eq!(list.items()[0].note, None);
        assert!(list.undo());
        assert_eq!(list.items()[0].colour, Some(HighlightColour::Yellow));
        assert!(list.undo());
        assert!(list.items().is_empty());
        assert!(!list.undo());
    }

    #[test]
    fn a_cards_place_and_size_are_no_undo_step() {
        let mut list = Annotations::default();
        list.add(highlight((0, 0), (0, 7), HighlightColour::Yellow));
        list.set_note_text(0, "x");
        list.set_note_text(0, "y");
        assert!(list.set_card(0, Some([300.0, 120.0]), Some([10.0, 20.0])));
        let card = |list: &Annotations| {
            let note = list.items()[0].note.clone().unwrap();
            (note.text, note.size, note.offset)
        };
        assert!(list.undo(), "the text's edit");
        assert_eq!(
            card(&list),
            ("x".into(), Some([300.0, 120.0]), Some([10.0, 20.0])),
            "the card moved back with the text"
        );
        assert!(list.redo());
        assert_eq!(
            card(&list),
            ("y".into(), Some([300.0, 120.0]), Some([10.0, 20.0]))
        );
    }

    #[test]
    fn undoing_a_highlights_resize_keeps_its_card_where_it_was_moved() {
        let mut list = Annotations::from_items(vec![Annotation {
            note: Some(Note::new("x")),
            ..highlight((0, 0), (0, 7), HighlightColour::Yellow)
        }]);
        assert!(list.set_range(0, at(0, 0), at(0, 9), &fixed(), unknown));
        assert!(list.set_card(0, None, Some([10.0, 20.0])));
        assert!(list.undo());
        let note = list.items()[0].note.clone().unwrap();
        assert_eq!(note.offset, Some([10.0, 20.0]), "the card moved back");
        assert!(list.redo());
        let note = list.items()[0].note.clone().unwrap();
        assert_eq!(note.offset, Some([10.0, 20.0]));
    }

    /// Two highlights on the same text, each with a note: every card stays
    /// with its own, whatever is undone.
    #[test]
    fn undo_keeps_the_cards_of_two_notes_on_one_text_apart() {
        let noted = |text: &str| Annotation {
            note: Some(Note::new(text)),
            ..highlight((0, 0), (0, 7), HighlightColour::Yellow)
        };
        type Change = fn(&mut Annotations);
        let changes: [(&str, Change); 6] = [
            ("a colour", |list| {
                list.set_colour(1, HighlightColour::Pink);
            }),
            ("a text", |list| {
                list.set_note_text(0, "changed");
            }),
            ("the first removed", |list| {
                list.remove(0);
            }),
            ("the second removed", |list| {
                list.remove(1);
            }),
            ("another removed", |list| {
                list.remove(2);
            }),
            ("one added", |list| {
                list.add(spot(0, 4, "new"));
            }),
        ];
        for (what, change) in changes {
            let mut list = Annotations::from_items(vec![noted("a"), noted("b"), spot(0, 2, "c")]);
            for i in 0..3 {
                list.set_card(i, None, Some([10.0 * i as f32, 0.0]));
            }
            change(&mut list);
            // Moved after the change too: undo leaves them there.
            for i in 0..list.items().len() {
                let note = list.items()[i].note.clone().unwrap();
                let [x, _] = note.offset.unwrap_or([90.0, 0.0]);
                list.set_card(i, None, Some([x, 5.0]));
            }
            let across = |list: &Annotations| -> Vec<f32> {
                let offset = |a: &Annotation| a.note.as_ref().unwrap().offset.unwrap();
                list.items().iter().map(|a| offset(a)[0]).collect()
            };
            let changed = across(&list);
            assert!(list.undo(), "{what}");
            assert_eq!(across(&list), [0.0, 10.0, 20.0], "{what}: undone");
            assert!(list.redo(), "{what}");
            // One added is new again after a redo.
            assert_eq!(across(&list), changed, "{what}: redone");
        }
    }

    #[test]
    fn moving_a_card_alone_leaves_nothing_to_undo() {
        let mut list = Annotations::from_items(vec![Annotation {
            note: Some(Note::new("x")),
            ..highlight((0, 0), (0, 7), HighlightColour::Yellow)
        }]);
        assert!(list.set_card(0, None, Some([10.0, 20.0])));
        assert!(!list.undo(), "a move was an undo step");
    }

    #[test]
    fn removing_a_highlight_takes_its_note() {
        let mut list = Annotations::default();
        list.add(highlight((0, 0), (0, 7), HighlightColour::Yellow));
        list.set_note_text(0, "x");
        list.remove(0);
        assert!(list.items().is_empty());
        assert!(list.undo());
        assert!(list.items()[0].is_highlight());
        assert_eq!(list.items()[0].note.as_ref().unwrap().text, "x");
    }

    #[test]
    fn a_spot_takes_a_colour() {
        let mut list = Annotations::default();
        list.add(spot(0, 4, "x"));
        assert_eq!(list.items()[0].colour, None);
        assert!(list.set_colour(0, HighlightColour::Pink));
        assert_eq!(list.items()[0].colour, Some(HighlightColour::Pink));
    }

    #[test]
    fn spots_are_not_hit_or_filled() {
        let text = PageText::new(page(&["the cat sat", "on the mat"]));
        let mut list = Annotations::default();
        list.add(spot(0, 5, "x"));
        assert_eq!(
            list.items()[0].on_page(0, text.char_count(), &fixed()),
            None
        );
        assert_eq!(list.at_point(point(95.0, 95.0), &text, &fixed()), None);
        assert_eq!(
            list.items()[0].caret(&fixed()),
            Some(Caret { page: 0, char: 5 })
        );
    }

    #[test]
    fn notes_lists_only_those_with_a_note() {
        let mut list = Annotations::default();
        list.add(highlight((0, 0), (0, 7), HighlightColour::Yellow));
        list.add(spot(0, 5, "x"));
        let found: Vec<usize> = list.notes().map(|(i, _)| i).collect();
        assert_eq!(found, vec![1]);
    }
}
