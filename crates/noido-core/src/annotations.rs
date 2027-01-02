//! Annotations on the page: coloured character ranges, and the undo and
//! redo history of changes to them.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::{Range, RangeInclusive};

use noido_text::PageText;

use crate::selection::range_on_page;
use crate::{Caret, DocPoint, PageTextState, Record, Seconds};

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
    /// Which one it is, for good, and its dates.
    pub record: Record,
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
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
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
            record: Record::default(),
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
            record: Record::default(),
        }
    }

    /// Whether it is a highlight: on a run of characters.
    pub fn is_highlight(&self) -> bool {
        matches!(self.target, AnnotationTarget::Range { .. })
    }

    /// Whether it is on the same text as `other`, which it was or will be
    /// itself. In a file that has changed, one text may have moved to just
    /// where another was: the place alone doesn't tell.
    fn is_on_text_of(&self, other: &Annotation) -> bool {
        let is_other = |(a, b)| a != b;
        self.target == other.target
            && !(self.quote.as_ref().zip(other.quote.as_ref())).is_some_and(is_other)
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
        let (start, end) = self.span();
        match self.target {
            AnnotationTarget::Range { .. } => range_end(start, end, map),
            AnnotationTarget::Spot { .. } => caret_at(end, map),
        }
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

    /// Its ends as carets on the pages `map` lays out, a highlight's right
    /// before its first character and right after its last; `None` off the
    /// text.
    pub fn carets(&self, map: &LocationMap) -> Option<(Caret, Caret)> {
        Some((caret_at(self.span().0, map)?, self.caret(map)?))
    }
}

/// The caret before the character at `at`.
fn caret_at(at: Location, map: &LocationMap) -> Option<Caret> {
    map.page_char(at).map(|(page, char)| Caret { page, char })
}

/// The caret after the last character of a highlight from `start` to `end`.
/// Without any that is drawn, it is where the highlight starts.
fn range_end(start: Location, end: Location, map: &LocationMap) -> Option<Caret> {
    let (page, char) = map.page_end(end)?;
    let end = Caret { page, char };
    Some(caret_at(start, map).map_or(end, |start| end.max(start)))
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

/// Which highlight or note of a list one is, whatever is added, removed or
/// undone around it. One added later has a greater id. Not saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AnnotationId(u64);

impl AnnotationId {
    /// The id as a number, for an app that can only keep those. It is only
    /// good while the document is open: the next time it is opened, the same
    /// number may be another highlight.
    pub fn to_u64(self) -> u64 {
        self.0
    }

    /// The id that [`to_u64`](Self::to_u64) gave. With one that isn't in the
    /// list, no change does anything.
    pub fn from_u64(id: u64) -> Self {
        Self(id)
    }
}

/// A document's highlights, with the steps that undo and redo its changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Annotations {
    items: Vec<Annotation>,
    /// Which highlight each of `items` is: ascending, and never given to
    /// another.
    ids: Vec<AnnotationId>,
    /// The id of the next highlight made. It only goes up.
    next_id: u64,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The presses of Undo, and of Redo as `false`, that wait until it is
    /// known which changes the reader can see.
    waiting: VecDeque<bool>,
    /// Those changed since the last [`stamp`](Self::stamp), and whether that
    /// was being made.
    touched: Vec<(AnnotationId, bool)>,
}

/// One change of one highlight. Those of others don't matter to it, so it
/// can be undone while later ones of theirs are not.
#[derive(Clone, Debug, PartialEq)]
struct Step {
    id: AnnotationId,
    /// The highlight on the other side of the change: before it in the steps
    /// to undo, after it in those to redo. `None` where there was none.
    other: Option<Annotation>,
}

impl Annotations {
    /// The highlights in `items`, less any whose end is not after its
    /// start; no history to undo.
    pub fn from_items(items: Vec<Annotation>) -> Self {
        let mut list = Self::default();
        list.replace(items);
        list
    }

    /// Has the highlights in `items` instead, as
    /// [`from_items`](Self::from_items) does. None of them gets the id of one
    /// there was.
    pub fn replace(&mut self, items: Vec<Annotation>) {
        let items: Vec<_> = items.into_iter().filter(Annotation::is_whole).collect();
        let next_id = self.next_id + items.len() as u64;
        *self = Self {
            ids: (self.next_id..next_id).map(AnnotationId).collect(),
            next_id,
            items,
            ..Self::default()
        };
    }

    /// These highlights, by the same ids, with nothing to undo.
    pub fn without_steps(&self) -> Self {
        Self {
            items: self.items.clone(),
            ids: self.ids.clone(),
            next_id: self.next_id,
            ..Self::default()
        }
    }

    pub fn items(&self) -> &[Annotation] {
        &self.items
    }

    /// The ids of [`items`](Self::items), in the same order: the newest last.
    pub fn ids(&self) -> &[AnnotationId] {
        &self.ids
    }

    /// Gives those that the reader has changed since the last call their
    /// record: `now` as the date of the change, and a new one an id by
    /// `new_id` and the date it was made too. What a new one came with stays.
    pub fn stamp(&mut self, now: Seconds, mut new_id: impl FnMut() -> String) {
        for (id, is_new) in std::mem::take(&mut self.touched) {
            let Ok(index) = self.index_of(id) else {
                continue;
            };
            let record = &mut self.items[index].record;
            record.id.get_or_insert_with(&mut new_id);
            if is_new {
                record.created.get_or_insert(now);
                record.changed.get_or_insert(now);
            } else {
                record.changed = Some(now);
            }
        }
    }

    /// Gives an id by `new_id` to those without one, and to the later of two
    /// with the same. No change by the reader, so their dates stay.
    pub fn give_ids(&mut self, mut new_id: impl FnMut() -> String) {
        let mut taken: HashSet<String> = HashSet::new();
        let mut without = Vec::new();
        for (index, item) in self.items.iter().enumerate() {
            match &item.record.id {
                Some(id) if !taken.contains(id) => {
                    taken.insert(id.clone());
                }
                _ => without.push(index),
            }
        }
        for index in without {
            let id = std::iter::repeat_with(&mut new_id)
                .find(|id| taken.insert(id.clone()))
                .expect("it repeats without end");
            self.items[index].record.id = Some(id);
        }
    }

    /// The highlights with their ids, the newest last.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (AnnotationId, &Annotation)> {
        self.ids.iter().copied().zip(&self.items)
    }

    /// The highlight `id`, if it is in the list.
    pub fn get(&self, id: AnnotationId) -> Option<&Annotation> {
        self.index_of(id).ok().map(|index| &self.items[index])
    }

    pub fn has(&self, id: AnnotationId) -> bool {
        self.index_of(id).is_ok()
    }

    /// Replaces the list with `items`, the same annotations in the same
    /// order, as they were found in the text, without an undo step. The steps
    /// have what was found out here too, and in `steps`: pairs of one of
    /// [`in_steps`](Self::in_steps), and that as it was found.
    pub fn anchored(&mut self, items: Vec<Annotation>, steps: &[(Annotation, Annotation)]) {
        debug_assert_eq!(items.len(), self.ids.len(), "not the same ones");
        let asked = std::mem::replace(&mut self.items, items);
        type Place<'a> = (AnnotationTarget, Option<&'a Quote>, bool);
        let changed = |(a, b): &(&Annotation, &Annotation)| {
            (a.target, a.orphaned, &a.quote) != (b.target, b.orphaned, &b.quote)
        };
        let steps = steps.iter().map(|(asked, found)| (asked, found));
        // What was found of the list itself goes before.
        let found: HashMap<Place, &Annotation> = steps
            .chain(asked.iter().zip(&self.items))
            .filter(changed)
            .map(|(a, b)| ((a.target, a.quote.as_ref(), a.old_place), b))
            .collect();
        for item in steps_mut(&mut self.undo, &mut self.redo) {
            let place = (item.target, item.quote.as_ref(), item.old_place);
            if let Some(now) = found.get(&place).map(|&now| now.clone()) {
                item.target = now.target;
                item.quote = now.quote;
                item.orphaned = now.orphaned;
            }
        }
    }

    /// Gives those without a quote the one that `quote` finds at their place,
    /// if it does: not an undo step, and in the steps to undo and redo too.
    /// Those with an [`old_place`](Annotation::old_place) take none.
    pub fn fill_quotes(&mut self, quote: impl Fn(&Annotation) -> Option<Quote>) {
        for item in self.all_mut() {
            if item.quote.is_none() && !item.old_place {
                item.quote = quote(item);
            }
        }
    }

    /// The document has other contents now: those without a quote have an
    /// [`old_place`](Annotation::old_place), in the steps to undo and redo
    /// too. What was not at its place may be now: the steps are to be looked
    /// for along with the list.
    pub fn contents_changed(&mut self) {
        for item in self.all_mut() {
            item.old_place = item.quote.is_none();
        }
    }

    /// The annotations in the list and in every step.
    fn all_mut(&mut self) -> impl Iterator<Item = &mut Annotation> {
        let steps = steps_mut(&mut self.undo, &mut self.redo);
        self.items.iter_mut().chain(steps)
    }

    /// Adds `highlight` as one change, and returns its id; `None`, and no
    /// change, for an empty or backwards range, or a spot with no note.
    pub fn add(&mut self, highlight: Annotation) -> Option<AnnotationId> {
        if !highlight.is_whole() {
            return None;
        }
        let id = AnnotationId(self.next_id);
        self.next_id += 1;
        self.record(id, None);
        self.touched.push((id, true));
        self.ids.push(id);
        self.items.push(highlight);
        Some(id)
    }

    /// Gives highlight `id` the colour `colour`; `false`, and no
    /// change, when it is missing or already that colour.
    pub fn set_colour(&mut self, id: AnnotationId, colour: HighlightColour) -> bool {
        let Ok(index) = self.index_of(id) else {
            return false;
        };
        if self.items[index].colour == Some(colour) {
            return false;
        }
        self.record_change(index);
        self.items[index].colour = Some(colour);
        true
    }

    /// Those with a note and a place, with their ids.
    pub fn notes(&self) -> impl Iterator<Item = (AnnotationId, &Annotation)> {
        self.iter().filter(|(_, a)| a.note.is_some() && !a.orphaned)
    }

    /// Gives `id` the note `note`, as one change; `None` takes its
    /// note away, and a spot with it. `false`, and no change, when it is
    /// missing or already has that note.
    pub fn set_note(&mut self, id: AnnotationId, note: Option<Note>) -> bool {
        let Ok(index) = self.index_of(id) else {
            return false;
        };
        if self.items[index].note == note {
            return false;
        }
        self.record_change(index);
        if note.is_none() && !self.items[index].is_highlight() {
            self.take_out(index);
        } else {
            self.items[index].note = note;
        }
        true
    }

    /// Sets the text of `id`'s note, keeping its card; an empty text
    /// takes the note away (see [`Annotations::set_note`]).
    pub fn set_note_text(&mut self, id: AnnotationId, text: &str) -> bool {
        let Some(item) = self.get(id) else {
            return false;
        };
        let note = (!text.is_empty()).then(|| Note {
            text: text.to_owned(),
            ..item.note.clone().unwrap_or_else(|| Note::new(""))
        });
        self.set_note(id, note)
    }

    /// Sets where `id`'s card was left: its size and its offset from
    /// the icon; `false` without a note, or with no change. Not an undo
    /// step: where a card sits is the reader's arrangement, not an edit.
    pub fn set_card(
        &mut self,
        id: AnnotationId,
        size: Option<[f32; 2]>,
        offset: Option<[f32; 2]>,
    ) -> bool {
        let Ok(index) = self.index_of(id) else {
            return false;
        };
        let Some(note) = &mut self.items[index].note else {
            return false;
        };
        if note.size == size && note.offset == offset {
            return false;
        }
        note.size = size;
        note.offset = offset;
        true
    }

    /// Resizes highlight `id` to the range between `a` and `b`, as
    /// [`Annotation::from_carets`] has it; `false`, and no change, when it
    /// is missing, already that range, or the range holds nothing.
    pub fn set_range<'a>(
        &mut self,
        id: AnnotationId,
        a: Caret,
        b: Caret,
        map: &LocationMap,
        text: impl Fn(usize) -> PageTextState<'a>,
    ) -> bool {
        let Ok(index) = self.index_of(id) else {
            return false;
        };
        let current = &self.items[index];
        if !current.is_highlight() {
            return false;
        }
        let Some((start, end)) = span_between(a, b, map, &text).filter(|(a, b)| a < b) else {
            return false;
        };
        // One saved before highlights ended at their last character may go
        // on to the next: its ends are on the page where they were.
        let same = |(a, b)| span_between(a, b, map, &text) == Some((start, end));
        if current.span() == (start, end) || current.carets(map).is_some_and(same) {
            return false;
        }
        self.record_change(index);
        let item = &mut self.items[index];
        item.set_span(start, end);
        item.quote = None;
        item.old_place = false;
        true
    }

    /// Removes highlight `id`, returning it; `None` when there is no
    /// such highlight.
    pub fn remove(&mut self, id: AnnotationId) -> Option<Annotation> {
        let index = self.index_of(id).ok()?;
        self.record_change(index);
        Some(self.take_out(index))
    }

    /// Steps back the latest change that the reader can see, keeping it for
    /// [`redo`](Self::redo); `false` with none left. Those of highlights that
    /// are hidden, or that it would bring back hidden, are passed over: they
    /// stay, for when the text is there again.
    pub fn undo(&mut self) -> bool {
        self.step(true)
    }

    /// Steps forward the next undone change that the reader can see, as
    /// [`undo`](Self::undo) steps back; `false` with none left.
    pub fn redo(&mut self) -> bool {
        self.step(false)
    }

    /// Has a press of Undo, or of Redo if not `back`, wait until the text has
    /// been searched. A change made before that drops it: the press is not to
    /// undo what came after it.
    pub fn hold(&mut self, back: bool) {
        self.waiting.push_back(back);
    }

    /// Whether a press [waits](Self::hold).
    pub fn holds(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Drops the presses that [wait](Self::hold): the reader has begun
    /// something since, which they are not to undo.
    pub fn forget_waiting(&mut self) {
        self.waiting.clear();
    }

    /// The first press that waits, which is to be carried out now.
    pub fn release(&mut self) -> Option<bool> {
        self.waiting.pop_front()
    }

    /// Which highlight [`undo`](Self::undo) would change now, or
    /// [`redo`](Self::redo) if not `back`; `None` if it would do nothing.
    pub fn next_step(&self, back: bool) -> Option<AnnotationId> {
        let steps = if back { &self.undo } else { &self.redo };
        self.next_index(back).map(|index| steps[index].id)
    }

    /// Where the last change that the reader can see is in the steps to undo,
    /// or in those to redo if not `back`.
    fn next_index(&self, back: bool) -> Option<usize> {
        let steps = if back { &self.undo } else { &self.redo };
        // A highlight's own changes are only undone in turn.
        let mut passed = HashSet::new();
        steps.iter().rposition(|step| {
            let there = self.get(step.id);
            let is_hidden = |a: Option<&Annotation>| a.is_some_and(|a| a.orphaned);
            let hidden = is_hidden(there) || is_hidden(step.other.as_ref());
            if hidden {
                passed.insert(step.id);
            }
            !passed.contains(&step.id)
        })
    }

    /// Undoes the last change that the reader can see, or redoes one if not
    /// `back`.
    fn step(&mut self, back: bool) -> bool {
        let Some(from) = self.next_index(back) else {
            return false;
        };
        let (steps, others) = if back {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        let Step { id, mut other } = steps.remove(from);
        let now = match self.ids.binary_search(&id) {
            Ok(index) => {
                self.ids.remove(index);
                Some(self.items.remove(index))
            }
            Err(_) => None,
        };
        if let (Some(now), Some(other)) = (&now, &mut other) {
            // What isn't an edit stays: where the card is, and what was found
            // out about the text it is on.
            if let (Some(from), Some(into)) = (&now.note, &mut other.note) {
                (into.size, into.offset) = (from.size, from.offset);
            }
            if now.is_on_text_of(other) {
                other.quote.clone_from(&now.quote);
                (other.orphaned, other.old_place) = (now.orphaned, now.old_place);
            }
        }
        if let Some(other) = other {
            let index = self.ids.partition_point(|there| *there < id);
            self.ids.insert(index, id);
            self.items.insert(index, other);
            self.touched.push((id, false));
        }
        others.push(Step { id, other: now });
        true
    }

    /// Where the highlight `id` is in the list, or would be.
    fn index_of(&self, id: AnnotationId) -> Result<usize, usize> {
        self.ids.binary_search(&id)
    }

    fn take_out(&mut self, index: usize) -> Annotation {
        self.ids.remove(index);
        self.items.remove(index)
    }

    /// The highlights that undoing and redoing may bring back, as they
    /// would be then: to be looked for along with the list.
    pub fn in_steps(&self) -> impl Iterator<Item = &Annotation> {
        (self.undo.iter().chain(&self.redo)).filter_map(|step| step.other.as_ref())
    }

    /// Whether there is a change to undo or redo.
    pub fn has_steps(&self) -> bool {
        !(self.undo.is_empty() && self.redo.is_empty())
    }

    /// The highlight covering the point `p` on its page, or else the nearest
    /// within `reach` points. Of several it is the one spanning fewest pages
    /// and then fewest characters, the newest of equals.
    pub fn at_point(
        &self,
        p: DocPoint,
        reach: f32,
        text: &PageText,
        map: &LocationMap,
    ) -> Option<AnnotationId> {
        let distance = |h: &Annotation| {
            let range = h.on_page(p.page, text.char_count(), map)?;
            let areas = text.rects(range).into_iter();
            areas.map(|r| r.distance(p.x, p.y)).min_by(f32::total_cmp)
        };
        // Parts, not pages: the same on fixed pages. In text that reflows,
        // highlights in one part tie and characters decide, and one that
        // crosses into the next chapter counts as wider whatever the
        // layout; close enough for picking among overlapping highlights.
        let span = |h: &Annotation| {
            let (start, end) = h.span();
            (end.part - start.part, end.char.saturating_sub(start.char))
        };
        self.iter()
            .filter_map(|(id, h)| Some((id, h, distance(h)?)))
            .filter(|(.., away)| *away <= reach)
            .min_by(|(a, h, near), (b, i, far)| {
                let key = |id, h| (span(h), Reverse(id));
                near.total_cmp(far)
                    .then_with(|| key(*a, h).cmp(&key(*b, i)))
            })
            .map(|(id, ..)| id)
    }

    /// Keeps highlight `index` as it is, for undo of the change to come.
    fn record_change(&mut self, index: usize) {
        self.touched.push((self.ids[index], false));
        self.record(self.ids[index], Some(self.items[index].clone()));
    }

    /// Keeps `before`, which the highlight `id` is, for undo, within
    /// [`UNDO_LIMIT`] steps, and drops what could have been redone, and the
    /// presses that wait.
    fn record(&mut self, id: AnnotationId, before: Option<Annotation>) {
        if self.undo.len() >= UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(Step { id, other: before });
        self.redo.clear();
        self.forget_waiting();
    }
}

/// The highlights kept in the steps.
fn steps_mut<'a>(
    undo: &'a mut [Step],
    redo: &'a mut [Step],
) -> impl Iterator<Item = &'a mut Annotation> {
    let steps = undo.iter_mut().chain(redo);
    steps.filter_map(|step| step.other.as_mut())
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
            drawn: chars,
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
        assert!(highlights.set_range(
            highlights.ids()[0],
            at(0, 100),
            at(1, 10),
            &two_pages(),
            unknown
        ));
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
            drawn: chars,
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
        assert_eq!((start, end), (at(0, 1), at(0, 8)));
        // Its handles let go of where they were, or as near the words' end.
        for caret in [end, at(0, 9), at(0, 7)] {
            assert!(
                !list.set_range(list.ids()[0], start, caret, &map, known),
                "{caret:?}"
            );
        }
        assert!(list.set_range(list.ids()[0], start, at(0, 3), &map, known));
        assert!(list.set_range(list.ids()[0], start, end, &map, known));
        assert_eq!(list.items()[0].span(), (place(1), place(7)));
        let (_, end) = list.items()[0].carets(&map).unwrap();
        assert!(!list.set_range(list.ids()[0], start, end, &map, known));
        // Not to a hanging space alone.
        assert!(!list.set_range(list.ids()[0], at(0, 7), at(0, 9), &map, known));
    }

    /// A list on two pages, "• one\n• two" and "• six", of which the source
    /// has no place for the bullets.
    fn list_items() -> LocationMap {
        let run = |char| noido_engine::Run {
            start: Location { part: 0, char },
            chars: 3,
            drawn: 3,
            top: 36.0,
            bottom: 46.0,
        };
        LocationMap::from_placed(vec![vec![(2, run(2)), (8, run(8))], vec![(2, run(14))]])
    }

    fn over(start: usize, end: usize) -> Annotation {
        let place = |char| Location { part: 0, char };
        Annotation::range(place(start), place(end), HighlightColour::Yellow)
    }

    #[test]
    fn a_highlight_on_a_list_item_leaves_the_next_bullet_out() {
        let map = list_items();
        // To its last character, and as saved before, to the next item.
        for end in [5, 6, 8] {
            let item = over(2, end);
            assert_eq!(item.on_page(0, 11, &map), Some(2..5), "{end}");
        }
        let last = over(8, 11);
        assert_eq!(last.on_page(0, 11, &map), Some(8..11));
        assert_eq!(last.on_page(1, 5, &map), None);
        assert_eq!(last.pages(&map), 0..=0);
        // A bullet between two highlighted items is coloured.
        let all = over(3, 16);
        assert_eq!(all.on_page(0, 11, &map), Some(3..11));
        assert_eq!(all.on_page(1, 5, &map), Some(0..4));
    }

    #[test]
    fn a_note_on_a_list_item_has_its_icon_at_the_items_end() {
        let map = list_items();
        assert_eq!(over(2, 5).caret(&map), Some(at(0, 5)));
        assert_eq!(over(8, 11).caret(&map), Some(at(0, 11)));
        assert_eq!(over(8, 99).caret(&map), None);
        // A note between characters is before the one that comes next.
        let spot = |char| Annotation::spot(Location { part: 0, char }, Note::new("n"));
        for (char, caret) in [(5, at(0, 8)), (8, at(0, 8)), (11, at(1, 2))] {
            assert_eq!(spot(char).caret(&map), Some(caret), "{char}");
            assert_eq!(spot(char).carets(&map), Some((caret, caret)), "{char}");
        }
    }

    #[test]
    fn a_highlight_on_nothing_drawn_covers_nothing() {
        let map = list_items();
        // Its characters are none of those drawn: it ends where it starts.
        for (from, to, caret) in [(5, 7, at(0, 8)), (11, 13, at(1, 2))] {
            let hidden = over(from, to);
            assert_eq!(hidden.carets(&map), Some((caret, caret)));
            assert_eq!(hidden.caret(&map), Some(caret));
            assert_eq!(hidden.on_page(caret.page, [11, 5][caret.page], &map), None);
        }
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

        assert!(highlights.set_colour(highlights.ids()[0], HighlightColour::Green));
        assert_eq!(highlights.items()[0].colour, Some(HighlightColour::Green));
        assert!(!highlights.set_colour(highlights.ids()[0], HighlightColour::Green));

        assert!(highlights.set_range(highlights.ids()[0], at(0, 9), at(0, 2), &fixed(), unknown));
        let green = highlight((0, 2), (0, 9), HighlightColour::Green);
        assert_eq!(highlights.items(), std::slice::from_ref(&green));

        assert!(!highlights.set_range(highlights.ids()[0], at(0, 4), at(0, 4), &fixed(), unknown));
        assert_eq!(highlights.items(), std::slice::from_ref(&green));

        let id = highlights.ids()[0];
        assert_eq!(highlights.remove(id), Some(green.clone()));
        assert!(highlights.items().is_empty());
        assert_eq!(highlights.remove(id), None);
        assert!(!highlights.set_colour(id, HighlightColour::Pink));
    }

    #[test]
    fn undo_and_redo_lifecycle() {
        let mut highlights = Annotations::default();
        assert!(!highlights.undo());
        assert!(!highlights.redo());

        let added = highlight((0, 0), (0, 5), HighlightColour::Yellow);
        let blue = highlight((0, 0), (0, 5), HighlightColour::Blue);
        let resized = highlight((0, 1), (0, 3), HighlightColour::Blue);
        assert_eq!(highlights.add(added.clone()), Some(AnnotationId(0)));
        assert!(highlights.set_colour(highlights.ids()[0], HighlightColour::Blue));
        assert!(highlights.set_range(highlights.ids()[0], at(0, 1), at(0, 3), &fixed(), unknown));
        assert_eq!(
            highlights.remove(highlights.ids()[0]),
            Some(resized.clone())
        );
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
        assert_eq!(highlights.add(pink.clone()), Some(AnnotationId(1)));
        assert!(!highlights.redo());
        assert_eq!(highlights.items(), &[resized.clone(), pink.clone()]);

        // Changes that change nothing record no step.
        let mut highlights = Annotations::from_items(vec![blue.clone()]);
        assert!(!highlights.set_colour(highlights.ids()[0], HighlightColour::Blue));
        assert!(!highlights.set_range(highlights.ids()[0], at(0, 0), at(0, 5), &fixed(), unknown));
        assert!(!highlights.undo());
    }

    #[test]
    fn undo_limit_caps_history() {
        let mut highlights = Annotations::default();
        for char in 0..UNDO_LIMIT + 10 {
            let step = highlight((0, char), (0, char + 1), HighlightColour::Yellow);
            assert_eq!(highlights.add(step), Some(AnnotationId(char as u64)));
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
        assert_eq!(highlights.add(line.clone()), Some(AnnotationId(0)));
        assert_eq!(highlights.add(word.clone()), Some(AnnotationId(1)));

        assert_eq!(
            highlights.at_point(point(95.0, 95.0), 0.0, &text, &fixed()),
            Some(AnnotationId(1))
        );
        assert_eq!(
            highlights.at_point(point(75.0, 95.0), 0.0, &text, &fixed()),
            Some(AnnotationId(0))
        );
        assert_eq!(
            highlights.at_point(point(300.0, 400.0), 0.0, &text, &fixed()),
            None
        );

        // Two equal ranges: the newer wins.
        let twins = Annotations::from_items(vec![line.clone(), word.clone(), word.clone()]);
        assert_eq!(
            twins.at_point(point(95.0, 95.0), 0.0, &text, &fixed()),
            Some(AnnotationId(2))
        );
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
            highlights.at_point(point(95.0, 95.0), 0.0, &text, &fixed()),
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
        assert!(list.set_range(list.ids()[0], at(0, 0), at(0, 7), &fixed(), unknown));
        fill(&mut list);
        assert_eq!(list.items()[0].quote, Some(quote("the cat")));
    }

    #[test]
    fn set_range_drops_the_quote() {
        let mut h = highlight((0, 2), (0, 5), HighlightColour::Yellow);
        h.quote = Some(quote("llo"));
        let mut highlights = Annotations::from_items(vec![h]);
        assert!(highlights.set_range(highlights.ids()[0], at(0, 2), at(0, 9), &fixed(), unknown));
        assert_eq!(highlights.items()[0].quote, None);
    }

    #[test]
    fn a_step_after_the_text_has_moved_goes_to_where_it_is() {
        let new = PageText::new(page(&["so the cat"]));
        let mut h = highlight((0, 0), (0, 7), HighlightColour::Yellow);
        h.quote = Some(quote("the cat"));
        let mut highlights = Annotations::default();
        highlights.add(h);
        highlights.add(highlight((0, 8), (0, 9), HighlightColour::Green));
        assert!(highlights.undo());
        assert!(highlights.redo());
        assert!(highlights.set_colour(highlights.ids()[0], HighlightColour::Pink));
        let pages = crate::AllPages {
            locations: &LocationMap::identity(),
            texts: &[new],
        };
        let result = crate::anchor(highlights.items(), &pages, false, true);
        assert!(result.relocated);
        highlights.anchored(result.items, &[]);
        assert!(highlights.undo());
        let item = &highlights.items()[0];
        assert_eq!(item.colour, Some(HighlightColour::Yellow));
        assert_eq!(item.span(), (at(0, 3).into(), at(0, 10).into()));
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
        highlights.set_colour(highlights.ids()[0], HighlightColour::Blue);
        highlights.add(dog.clone());
        assert!(highlights.undo());

        let mut moved = highlights.items().to_vec();
        moved[0].set_span(at(1, 0).into(), at(1, 3).into());
        moved[1].quote = Some(quote("cow"));
        highlights.anchored(moved.clone(), &[]);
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
        highlights.remove(highlights.ids()[0]);
        highlights.add(bare.clone());
        let filled = Annotation {
            quote: Some(quote("cow")),
            ..bare
        };
        highlights.anchored(vec![filled], &[]);
        assert!(highlights.undo() && highlights.undo());
        assert_eq!(highlights.items()[0].quote, None);
    }

    /// Has the text looked for again: those of `list` at `hidden` are not at
    /// their place.
    fn hide(list: &mut Annotations, gone: impl Fn(&Annotation) -> bool) {
        answer(list, |a| a.orphaned = gone(a));
    }

    /// The text's answer, for the list and the steps, `find` putting each
    /// where it is.
    fn answer(list: &mut Annotations, find: impl Fn(&mut Annotation)) {
        let found = |a: &Annotation| {
            let mut a = a.clone();
            find(&mut a);
            a
        };
        let items = list.items().iter().map(found).collect();
        let steps: Vec<_> = list.in_steps().map(|a| (a.clone(), found(a))).collect();
        list.anchored(items, &steps);
    }

    fn colours(list: &Annotations) -> Vec<HighlightColour> {
        list.items().iter().filter_map(|a| a.colour).collect()
    }

    #[test]
    fn undo_and_redo_pass_over_steps_on_what_is_hidden() {
        use HighlightColour::{Blue, Green, Pink, Purple, Yellow};
        let mut list = Annotations::from_items(vec![highlight((0, 0), (0, 3), Yellow)]);
        list.add(highlight((1, 0), (1, 3), Yellow));
        list.set_colour(list.ids()[0], Blue);
        list.set_colour(list.ids()[1], Green);
        list.set_note_text(list.ids()[1], "kept");
        hide(&mut list, |a| a.span().0.part == 1);
        assert!(list.undo());
        assert_eq!(colours(&list), [Yellow, Green]);
        assert!(!list.undo(), "changed something hidden");
        assert!(list.redo());
        assert!(!list.redo());
        assert_eq!(colours(&list), [Blue, Green]);
        // Shown again, its steps are there still, with the other's first.
        assert!(list.undo());
        hide(&mut list, |_| false);
        assert_eq!(list.items()[1].note.as_ref().unwrap().text, "kept");
        assert!(list.undo());
        assert_eq!(list.items()[1].note, None);
        assert!(list.undo());
        assert_eq!(colours(&list), [Yellow, Yellow]);
        assert!(list.undo());
        assert_eq!(colours(&list), [Yellow]);
        assert!(!list.undo());
        // A new change leaves nothing to redo, and what is hidden alone.
        for _ in 0..3 {
            assert!(list.redo());
        }
        hide(&mut list, |a| a.span().0.part == 1);
        assert!(list.set_colour(list.ids()[0], Pink));
        assert!(!list.redo());
        assert_eq!(colours(&list), [Pink, Green]);
        assert_eq!(list.items()[1].note.as_ref().unwrap().text, "kept");
        list.add(highlight((0, 5), (0, 7), Purple));
        assert!(list.undo() && list.undo());
        assert!(!list.undo());
        assert_eq!(colours(&list), [Yellow, Green]);
    }

    #[test]
    fn the_next_step_is_the_one_that_undo_takes() {
        use HighlightColour::{Blue, Green, Yellow};
        let mut list = Annotations::from_items(vec![
            highlight((0, 0), (0, 3), Yellow),
            highlight((1, 0), (1, 3), Yellow),
        ]);
        let [first, second] = list.ids()[..] else {
            panic!("not two");
        };
        let next = |list: &Annotations| (list.next_step(true), list.next_step(false));
        assert_eq!(next(&list), (None, None));
        list.set_colour(first, Blue);
        list.set_colour(second, Green);
        assert_eq!(next(&list), (Some(second), None));
        hide(&mut list, |a| a.span().0.part == 1);
        assert_eq!(next(&list), (Some(first), None), "one that is hidden");
        assert!(list.undo());
        assert_eq!(
            next(&list),
            (None, Some(first)),
            "only a hidden one is left"
        );
        hide(&mut list, |_| false);
        assert_eq!(next(&list), (Some(second), Some(first)));
        assert!(list.undo());
        hide(&mut list, |_| true);
        assert_eq!(next(&list), (None, None));
    }

    /// An app that keeps numbers may ask about one that is gone.
    #[test]
    fn an_id_that_is_not_in_the_list_changes_nothing() {
        let mut list =
            Annotations::from_items(vec![highlight((0, 0), (0, 3), HighlightColour::Yellow)]);
        let id = list.ids()[0];
        assert_eq!(AnnotationId::from_u64(id.to_u64()), id);
        let before = list.clone();
        let other = AnnotationId::from_u64(id.to_u64() + 7);
        assert!(!list.has(other));
        assert!(!list.set_colour(other, HighlightColour::Blue));
        assert!(!list.set_note_text(other, "x"));
        assert!(!list.set_card(other, Some([1.0, 1.0]), None));
        assert_eq!(list.remove(other), None);
        assert_eq!(list, before);
    }

    /// It goes back among those there are, not to its old number.
    #[test]
    fn undoing_a_removal_out_of_turn_keeps_the_order() {
        use HighlightColour::{Blue, Green, Yellow};
        let one = |part, colour| highlight((part, 0), (part, 3), colour);
        let mut list = Annotations::from_items(vec![one(0, Yellow), one(1, Green)]);
        list.remove(list.ids()[0]);
        list.add(one(2, Blue));
        hide(&mut list, |a| a.span().0.part == 2);
        assert!(list.undo());
        assert_eq!(colours(&list), [Yellow, Green, Blue]);
        hide(&mut list, |_| false);
        assert!(list.undo());
        assert_eq!(colours(&list), [Yellow, Green]);
        assert!(list.redo() && list.redo());
        assert_eq!(colours(&list), [Green, Blue]);
    }

    /// The step before it is what the reader sees undone.
    #[test]
    fn a_step_that_would_bring_back_what_is_hidden_is_passed() {
        use HighlightColour::{Blue, Green, Yellow};
        let mut list = Annotations::from_items(vec![
            highlight((0, 0), (0, 3), Yellow),
            highlight((1, 0), (1, 3), Yellow),
        ]);
        list.set_colour(list.ids()[0], Blue);
        list.set_colour(list.ids()[1], Green);
        list.remove(list.ids()[1]);
        list.contents_changed();
        hide(&mut list, |a| a.span().0.part == 1);
        assert!(list.undo());
        assert_eq!(colours(&list), [Yellow], "not the one before it");
        assert!(!list.undo());
        assert!(list.redo());
        assert_eq!(colours(&list), [Blue]);
        assert!(!list.redo(), "removed what is not there");
        // The text is back.
        list.contents_changed();
        hide(&mut list, |_| false);
        assert!(list.undo());
        assert_eq!(colours(&list), [Yellow]);
        assert!(list.undo());
        assert_eq!(colours(&list), [Yellow, Green]);
        assert!(list.undo());
        assert_eq!(colours(&list), [Yellow, Yellow]);
    }

    /// Undo steps go by them.
    #[test]
    fn no_highlight_gets_the_id_of_one_there_was() {
        use HighlightColour::{Blue, Green, Yellow};
        let mut list = Annotations::from_items(vec![highlight((0, 0), (0, 3), Yellow)]);
        list.add(highlight((1, 0), (1, 3), Yellow));
        let first = list.ids[1];
        assert!(list.undo());
        list.set_colour(list.ids()[0], Blue);
        list.add(highlight((2, 0), (2, 3), Green));
        assert_ne!(list.ids[1], first);
        // Nor once the steps are gone that knew of it.
        let second = list.ids[1];
        list.remove(list.ids()[1]);
        for n in 0..=UNDO_LIMIT {
            list.set_colour(list.ids()[0], [Yellow, Blue][n % 2]);
        }
        list.add(highlight((2, 0), (2, 3), Green));
        assert!(list.ids[1] > second);
    }

    #[test]
    fn no_highlight_in_a_new_list_gets_the_id_of_one_there_was() {
        let one = |part| highlight((part, 0), (part, 3), HighlightColour::Yellow);
        let mut list = Annotations::from_items(vec![one(0), one(1)]);
        list.remove(list.ids()[1]);
        let before = AnnotationId(1);
        list.replace(vec![one(2), one(3)]);
        assert_eq!(list.items(), [one(2), one(3)]);
        assert!(list.ids().iter().all(|id| *id > before));
        assert!(!list.undo(), "undid a change of the other list");
        let added = list.add(one(4)).unwrap();
        assert!(added > list.ids()[1]);
    }

    #[test]
    fn a_change_is_of_the_highlight_it_was_meant_for_whatever_goes_before_it() {
        let one = |part| highlight((part, 0), (part, 3), HighlightColour::Yellow);
        let mut list = Annotations::from_items(vec![one(0), one(1), one(2)]);
        let [first, second, third] = list.ids()[..] else {
            panic!("not three");
        };
        list.remove(first);
        assert!(list.set_note_text(second, "second"));
        assert!(!list.set_note_text(first, "first"), "it is gone");
        assert!(list.undo() && list.undo());
        assert!(list.set_note_text(first, "first"));
        let texts: Vec<_> = (list.notes())
            .map(|(id, a)| (id, a.note.as_ref().unwrap().text.as_str()))
            .collect();
        assert_eq!(texts, [(first, "first")]);
        assert_eq!(list.ids(), [first, second, third]);
    }

    /// Resized from "cat" to "dog", which then moved to just where "cat" was.
    #[test]
    fn a_resize_is_undone_when_the_new_text_has_moved_to_the_old_place() {
        let on = |from, to, text| Annotation {
            quote: Some(quote(text)),
            ..highlight((0, from), (0, to), HighlightColour::Yellow)
        };
        let mut list = Annotations::from_items(vec![on(0, 3, "cat")]);
        assert!(list.set_range(list.ids()[0], at(0, 5), at(0, 8), &fixed(), unknown));
        list.fill_quotes(|_| Some(quote("dog")));
        list.contents_changed();
        let steps = [(on(0, 3, "cat"), on(5, 8, "cat"))];
        list.anchored(vec![on(0, 3, "dog")], &steps);
        assert!(list.undo());
        assert_eq!(list.items(), [on(5, 8, "cat")]);
        assert!(list.redo());
        assert_eq!(list.items(), [on(0, 3, "dog")]);
    }

    /// To a range that has changed, from one that has not.
    #[test]
    fn a_resize_is_not_undone_onto_text_that_is_gone() {
        let range = |to| highlight((0, 0), (0, to), HighlightColour::Yellow);
        let mut list = Annotations::from_items(vec![range(9)]);
        assert!(list.set_range(list.ids()[0], at(0, 0), at(0, 3), &fixed(), unknown));
        list.contents_changed();
        hide(&mut list, |a| a.span().1.char > 3);
        assert!(!list.undo());
        assert_eq!(list.items()[0].span(), range(3).span());
        assert!(!list.items()[0].orphaned);
    }

    /// A press of Undo, or Redo, as the window takes it: it waits while the
    /// text is `asked`.
    fn press(list: &mut Annotations, back: bool, asked: bool) {
        if asked {
            list.hold(back);
        } else if back {
            list.undo();
        } else {
            list.redo();
        }
    }

    /// Carries out the presses that waited for the answer.
    fn release(list: &mut Annotations) {
        while let Some(back) = list.release() {
            press(list, back, false);
        }
    }

    /// Random changes, undos and redos, with edits of the file in between
    /// that hide some highlights and show others again. The text answers at
    /// once, or after more of them.
    #[test]
    fn whatever_is_done_nothing_hidden_changes_and_nothing_is_lost() {
        /// The highlights without their cards and what was found out.
        fn made(list: &Annotations) -> Vec<Annotation> {
            let mut items = list.items().to_vec();
            for item in &mut items {
                (item.orphaned, item.old_place) = (false, false);
            }
            items
        }
        fn with(list: &Annotations, orphaned: bool) -> Vec<(AnnotationId, Annotation)> {
            let all = list.ids.iter().copied().zip(list.items.iter().cloned());
            all.filter(|(_, a)| a.orphaned == orphaned).collect()
        }
        /// Whose step is to be taken next: the latest that is seen on both
        /// sides, and has no later one of its highlight's that isn't.
        fn next_seen(list: &Annotations, back: bool, gone: [bool; 4]) -> Option<AnnotationId> {
            let steps = if back { &list.undo } else { &list.redo };
            let unseen = |a: &Annotation| gone[a.span().1.part];
            let mut passed = Vec::new();
            for Step { id, other } in steps.iter().rev() {
                let there = list.get(*id);
                if there.is_some_and(unseen) || other.as_ref().is_some_and(unseen) {
                    passed.push(*id);
                }
                if !passed.contains(id) {
                    return Some(*id);
                }
            }
            None
        }
        let mut late = 0;
        for seed in 0..600_u32 {
            let mut random = seed.wrapping_mul(2_654_435_761).wrapping_add(12345);
            let mut next = |below: usize| {
                random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (random >> 16) as usize % below
            };
            let colour = |n| HighlightColour::ALL[n];
            let mut list = Annotations::from_items(vec![
                highlight((0, 0), (0, 3), colour(0)),
                spot(1, 2, "a spot"),
                highlight((2, 0), (3, 3), colour(1)),
            ]);
            let first = made(&list);
            let mut gone = [false; 4];
            let mut asked = false;
            // As it was when last all was known, and what was done since:
            // presses, changes, the highlights put somewhere, and edits.
            let mut known = list.clone();
            let mut presses = Vec::new();
            let (mut changed, mut edited) = (false, false);
            let mut placed = Vec::new();
            for n in 0..60 {
                let at_all = format!("seed {seed}, {n}");
                let shown: Vec<_> = (0..list.items.len())
                    .filter(|i| !list.items[*i].orphaned)
                    .collect();
                let (part, char) = (next(4), next(20));
                match next(9) {
                    0 => {
                        list.add(highlight((part, char), (part, char + 3), colour(next(5))));
                        placed.extend(list.ids.last());
                        changed = true;
                    }
                    did @ 1..=4 if !shown.is_empty() => {
                        let index = shown[next(shown.len())];
                        let id = list.ids[index];
                        let did_change = match did {
                            1 => list.remove(id).is_some(),
                            2 => list.set_colour(id, colour(next(5))),
                            3 => list.set_note_text(id, ["", "x", "y"][next(3)]),
                            _ => {
                                let ends = (at(part, char), at(part, char + 5));
                                placed.push(id);
                                list.set_range(id, ends.0, ends.1, &fixed(), unknown)
                            }
                        };
                        assert!(!(did_change && list.holds()), "{at_all}: would undo it");
                        changed |= did_change;
                    }
                    1..=4 => {}
                    did @ 5..=7 => {
                        let back = did < 7;
                        presses.push(back);
                        press(&mut list, back, asked);
                    }
                    _ => {
                        if !asked {
                            // A step before an edit is not hidden by it.
                            known = list.clone();
                            placed.clear();
                        }
                        gone = [(); 4].map(|()| next(3) == 0);
                        list.contents_changed();
                        (asked, edited) = (true, true);
                    }
                }
                if next(2) == 0 {
                    late += usize::from(asked);
                    continue;
                }
                // Also with nothing to ask: the reader may have put some on
                // text that is gone, in this test.
                hide(&mut list, |a| gone[a.span().1.part]);
                release(&mut list);
                asked = false;
                for (id, item) in list.ids.iter().zip(&list.items) {
                    let was = known.index_of(*id).ok().map(|i| &known.items[i]);
                    assert!(
                        !gone[item.span().1.part]
                            || placed.contains(id)
                            || was.is_some_and(|was| gone[was.span().1.part]),
                        "{at_all}: hidden by a step: {item:?}"
                    );
                }
                if !edited {
                    let now = with(&list, true);
                    for item in with(&known, true) {
                        assert!(now.contains(&item), "{at_all}: changed unseen: {item:?}");
                    }
                }
                if !edited && !changed {
                    // As with an answer after each, and the latest first.
                    let mut prompt = known.clone();
                    for &back in &presses {
                        let expected = next_seen(&prompt, back, gone);
                        let before = made(&prompt);
                        press(&mut prompt, back, false);
                        if let Some(id) = expected {
                            let taken = if back { &prompt.redo } else { &prompt.undo };
                            assert_eq!(taken.last().unwrap().id, id, "{at_all}: not the latest");
                        } else {
                            assert_eq!(made(&prompt), before, "{at_all}");
                        }
                    }
                    assert_eq!(list.items, prompt.items, "{at_all}: {presses:?}");
                }
                known = list.clone();
                (changed, edited) = (false, false);
                presses.clear();
                placed.clear();
            }
            // With all shown again, every step is there, and in order.
            list.contents_changed();
            hide(&mut list, |_| false);
            while list.redo() {}
            let last = made(&list);
            assert!(list.undo.len() < UNDO_LIMIT);
            while list.undo() {}
            assert_eq!(made(&list), first, "seed {seed}");
            while list.redo() {}
            assert_eq!(made(&list), last, "seed {seed}");
        }
        assert!(late > 1000, "{late}");
    }

    /// Random changes, undos and redos, with edits of the file in between
    /// that move the words about and take some away. Each highlight is on one
    /// word, and is where that word is once the text has answered.
    #[test]
    fn whatever_moves_each_step_finds_its_own_words() {
        const WORDS: usize = 8;
        /// Where each word is, if it is there.
        type Text = [Option<usize>; WORDS];
        fn place(at: usize) -> (usize, usize) {
            (at / 4, at % 4 * 5)
        }
        fn word(a: &Annotation) -> usize {
            a.quote.as_ref().unwrap().exact.parse().unwrap()
        }
        /// Gives those just made the word they are on.
        fn read(list: &mut Annotations, text: &Text) {
            list.fill_quotes(|a| {
                let at = a.span().0.part * 4 + a.span().0.char / 5;
                let word = text.iter().position(|&there| there == Some(at));
                Some(quote(&word.unwrap().to_string()))
            });
        }
        let made = |list: &Annotations| -> Vec<_> {
            (list.iter())
                .map(|(id, a)| (id, word(a), a.colour))
                .collect()
        };
        /// The text's answer: each is where its word is, or hidden. Of a step
        /// on the same text as one in the list, it says nothing.
        fn find(list: &mut Annotations, text: &Text) {
            let found = |a: &Annotation| {
                let at = text[word(a)].map(place);
                let mut a = a.clone();
                a.orphaned = at.is_none();
                if let Some((part, char)) = at {
                    let end = char + 3;
                    a.set_span(Location { part, char }, Location { part, char: end });
                }
                a
            };
            let items: Vec<_> = list.items().iter().map(found).collect();
            let is_listed = |a: &Annotation| {
                (list.items().iter()).any(|b| (a.target, &a.quote) == (b.target, &b.quote))
            };
            let steps: Vec<_> = (list.in_steps().filter(|a| !is_listed(a)))
                .map(|a| (a.clone(), found(a)))
                .collect();
            list.anchored(items, &steps);
        }
        // Steps that brought one to another place than it had in the text
        // before, and those with one hidden.
        let (mut followed, mut hidden) = (0, 0);
        for seed in 0..600_u32 {
            let mut random = seed.wrapping_mul(2_654_435_761).wrapping_add(12345);
            let mut next = |below: usize| {
                random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (random >> 16) as usize % below
            };
            let mut text: Text = std::array::from_fn(Some);
            let mut list = Annotations::from_items(vec![
                highlight((0, 0), (0, 3), HighlightColour::ALL[0]),
                highlight((1, 5), (1, 8), HighlightColour::ALL[1]),
            ]);
            read(&mut list, &text);
            let first = made(&list);
            let mut asked = false;
            for n in 0..60 {
                let shown: Vec<_> = (list.iter())
                    .filter(|(_, a)| !a.orphaned)
                    .map(|(id, _)| id)
                    .collect();
                let there: Vec<_> = text.iter().flatten().map(|&at| place(at)).collect();
                let on = (!there.is_empty()).then(|| there[next(there.len())]);
                let did = next(9);
                match (did, on) {
                    (0, Some((part, char))) => {
                        let colour = HighlightColour::ALL[next(5)];
                        list.add(highlight((part, char), (part, char + 3), colour));
                    }
                    (1..=3, Some((part, char))) if !shown.is_empty() => {
                        let id = shown[next(shown.len())];
                        match did {
                            1 => drop(list.remove(id)),
                            2 => drop(list.set_colour(id, HighlightColour::ALL[next(5)])),
                            _ => {
                                let ends = (at(part, char), at(part, char + 3));
                                list.set_range(id, ends.0, ends.1, &fixed(), unknown);
                            }
                        }
                    }
                    (4..=7, _) => press(&mut list, did < 7, asked),
                    (8, _) => {
                        // Shuffled over more places than there are words.
                        let mut places: Vec<_> = (0..2 * WORDS).collect();
                        text = std::array::from_fn(|_| {
                            let at = places.swap_remove(next(places.len()));
                            (next(4) > 0).then_some(at)
                        });
                        list.contents_changed();
                        asked = true;
                    }
                    _ => {}
                }
                read(&mut list, &text);
                if next(2) == 0 {
                    continue;
                }
                if std::mem::take(&mut asked) {
                    let steps: Vec<_> = list.in_steps().cloned().collect();
                    find(&mut list, &text);
                    for (was, now) in steps.iter().zip(list.in_steps()) {
                        followed += usize::from(!now.orphaned && was.span() != now.span());
                        hidden += usize::from(now.orphaned);
                    }
                }
                release(&mut list);
                for item in list.items() {
                    let start = (item.span().0.part, item.span().0.char);
                    let is_at = (!item.orphaned).then_some(start);
                    let word_at = text[word(item)].map(place);
                    assert_eq!(is_at, word_at, "seed {seed}, {n}: {item:?}");
                }
            }
            // With every word there again, so is every step, and in order.
            text = std::array::from_fn(|n| Some(2 * WORDS - 1 - n));
            list.contents_changed();
            find(&mut list, &text);
            let all = |list: &mut Annotations, back| {
                while if back { list.undo() } else { list.redo() } {}
                made(list)
            };
            let last = all(&mut list, false);
            assert!(list.undo.len() < UNDO_LIMIT);
            assert_eq!(all(&mut list, true), first, "seed {seed}");
            assert_eq!(all(&mut list, false), last, "seed {seed}");
        }
        assert!(
            followed > 1000 && hidden > 1000,
            "{followed} followed, {hidden} hidden"
        );
    }

    #[test]
    fn anchored_keeps_history() {
        let mut highlights = Annotations::default();
        highlights.add(highlight((0, 0), (0, 3), HighlightColour::Yellow));
        highlights.add(highlight((0, 5), (0, 8), HighlightColour::Green));
        let mut with_quotes = highlights.items().to_vec();
        for h in &mut with_quotes {
            h.quote = Some(quote("x"));
        }
        highlights.anchored(with_quotes.clone(), &[]);
        assert_eq!(highlights.items(), with_quotes.as_slice());
        assert!(highlights.undo());

        let moved = vec![highlight((0, 1), (0, 4), HighlightColour::Yellow)];
        highlights.anchored(moved.clone(), &[]);
        assert_eq!(highlights.items(), moved.as_slice());
        assert!(highlights.redo());
        assert_eq!(highlights.items(), [&moved[..], &with_quotes[1..]].concat());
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
        assert_eq!(list.add(spot(0, 4, "x")), Some(AnnotationId(0)));
        let loaded = Annotations::from_items(vec![bare, spot(0, 4, "y")]);
        assert_eq!(loaded.items().len(), 1);
        assert_eq!(loaded.items()[0].note.as_ref().unwrap().text, "y");
    }

    #[test]
    fn emptying_a_spots_note_removes_it() {
        let mut list = Annotations::default();
        list.add(spot(0, 4, "keep me"));
        assert!(list.set_note_text(list.ids()[0], ""));
        assert!(list.items().is_empty());
        assert!(list.undo());
        assert_eq!(list.items()[0].note.as_ref().unwrap().text, "keep me");
    }

    #[test]
    fn emptying_a_highlights_note_keeps_the_highlight() {
        let mut list = Annotations::default();
        list.add(highlight((0, 0), (0, 7), HighlightColour::Yellow));
        assert!(list.set_note_text(list.ids()[0], "a thought"));
        assert!(list.set_note_text(list.ids()[0], ""));
        assert_eq!(list.items().len(), 1);
        assert!(list.items()[0].is_highlight());
        assert_eq!(list.items()[0].note, None);
    }

    #[test]
    fn note_edits_share_the_highlight_history() {
        let mut list = Annotations::default();
        list.add(highlight((0, 0), (0, 7), HighlightColour::Yellow));
        list.set_colour(list.ids()[0], HighlightColour::Green);
        assert!(list.set_note_text(list.ids()[0], "x"));
        assert!(
            !list.set_note_text(list.ids()[0], "x"),
            "the same text is no change"
        );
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
        list.set_note_text(list.ids()[0], "x");
        list.set_note_text(list.ids()[0], "y");
        assert!(list.set_card(list.ids()[0], Some([300.0, 120.0]), Some([10.0, 20.0])));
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
        assert!(list.set_range(list.ids()[0], at(0, 0), at(0, 9), &fixed(), unknown));
        assert!(list.set_card(list.ids()[0], None, Some([10.0, 20.0])));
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
                list.set_colour(list.ids()[1], HighlightColour::Pink);
            }),
            ("a text", |list| {
                list.set_note_text(list.ids()[0], "changed");
            }),
            ("the first removed", |list| {
                list.remove(list.ids()[0]);
            }),
            ("the second removed", |list| {
                list.remove(list.ids()[1]);
            }),
            ("another removed", |list| {
                list.remove(list.ids()[2]);
            }),
            ("one added", |list| {
                list.add(spot(0, 4, "new"));
            }),
        ];
        for (what, change) in changes {
            let mut list = Annotations::from_items(vec![noted("a"), noted("b"), spot(0, 2, "c")]);
            for i in 0..3 {
                list.set_card(list.ids()[i], None, Some([10.0 * i as f32, 0.0]));
            }
            change(&mut list);
            // Moved after the change too: undo leaves them there.
            for i in 0..list.items().len() {
                let note = list.items()[i].note.clone().unwrap();
                let [x, _] = note.offset.unwrap_or([90.0, 0.0]);
                list.set_card(list.ids()[i], None, Some([x, 5.0]));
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
        assert!(list.set_card(list.ids()[0], None, Some([10.0, 20.0])));
        assert!(!list.undo(), "a move was an undo step");
    }

    #[test]
    fn removing_a_highlight_takes_its_note() {
        let mut list = Annotations::default();
        list.add(highlight((0, 0), (0, 7), HighlightColour::Yellow));
        list.set_note_text(list.ids()[0], "x");
        list.remove(list.ids()[0]);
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
        assert!(list.set_colour(list.ids()[0], HighlightColour::Pink));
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
        assert_eq!(list.at_point(point(95.0, 95.0), 0.0, &text, &fixed()), None);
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
        let found: Vec<_> = list.notes().map(|(id, _)| id).collect();
        assert_eq!(found, list.ids()[1..]);
    }
}
