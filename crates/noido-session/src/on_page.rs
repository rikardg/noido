//! What is at a point on a page, for selecting text and placing notes, and
//! what to draw on a page. No page layout from `noido-core` is needed. A point
//! is in points of the page as it is shown, from its top left corner with y
//! downwards.
//!
//! Characters are counted as Rust's `char`, not in bytes or UTF-16 units.

use std::ops::Range;

use noido_core::{
    Annotation, AnnotationId, Caret, DocPoint, HighlightColour, PageTextState, Selection, Spot,
    spot_at,
};
use noido_engine::{Location, Rect, Size};
use noido_text::PageText;

use crate::{Draft, DraftTarget, Session};

/// A highlight or a note, as it is drawn on one page.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub id: AnnotationId,
    /// `None` for a note without a colour.
    pub colour: Option<HighlightColour>,
    /// A rectangle for each highlighted line; none for a note at a spot.
    pub areas: Vec<Rect>,
    /// The caret that the icon of its note belongs to, without a width; `None`
    /// if it has no note, or if the icon is on another page. A note that is
    /// being written counts.
    pub icon: Option<Rect>,
}

/// A line of text on a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// As on the page, but without a soft hyphen at its end.
    pub text: String,
    /// Its characters on the page, to make carets of.
    pub chars: Range<usize>,
    pub area: Rect,
}

/// The text of this page isn't at hand. Ask for it with
/// [`Session::want_text`]; the app is woken when it has come. A page that
/// can't be read comes as one without text. Nothing comes any more once
/// [`Session::is_gone`] says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unread(pub usize);

impl Session {
    /// The caret nearest to `p`: for an end of a selection. Above or left of
    /// the page it is the start of the page, below or right of it the end.
    ///
    /// Carets hold until the next [`replace`](Self::replace).
    pub fn caret_at(&self, p: DocPoint) -> Result<Caret, Unread> {
        match spot_at(self.page_size(p.page), p, self.texts.get(p.page)) {
            Spot::At(caret) => Ok(caret),
            Spot::Waiting(p) => Err(Unread(p.page)),
        }
    }

    /// The word at `p`, or else the nearest one within `reach` points; `None`
    /// if there is none, or outside the page. A punctuation mark counts as a
    /// word, a space doesn't.
    pub fn word_at(&self, p: DocPoint, reach: f32) -> Result<Option<(Caret, Caret)>, Unread> {
        let word = (self.text_at(p)?).and_then(|text| text.word_near(p.x, p.y, reach));
        let caret = |char| Caret { page: p.page, char };
        Ok(word.map(|word| (caret(word.start), caret(word.end))))
    }

    /// Where a note put at `p` goes, for
    /// [`begin_note_at`](Self::begin_note_at): the nearest place in the text.
    /// `None` outside the page, or on a page without text.
    pub fn note_place_at(&self, p: DocPoint) -> Result<Option<Location>, Unread> {
        let char = self.text_at(p)?.and_then(|text| text.caret_at(p.x, p.y));
        Ok(char.and_then(|char| self.locations.location(p.page, char)))
    }

    /// The text between two carets, in either order, as it is copied.
    /// [`Unread`] names only the first page that is missing: ask for all pages
    /// from the one caret to the other.
    pub fn text_between(&self, a: Caret, b: Caret) -> Result<String, Unread> {
        let mut pieces = Vec::new();
        for page in a.page.min(b.page)..=a.page.max(b.page) {
            if let Some(piece) = self.between(a, b, page)? {
                pieces.push(piece);
            }
        }
        Ok(noido_text::copy_text(&pieces))
    }

    /// What is on `page` of the text between two carets, in either order: a
    /// rectangle for each line.
    pub fn areas_between(&self, a: Caret, b: Caret, page: usize) -> Result<Vec<Rect>, Unread> {
        let piece = self.between(a, b, page)?;
        Ok(piece.map_or_else(Vec::new, |(text, range)| text.rects(range)))
    }

    /// The highlights and notes on `page`, in the order they are drawn: a
    /// later one is on top. Those whose text is gone aren't on any page. Where
    /// there are none, the text of the page isn't needed to say so.
    pub fn marks_on(&self, page: usize) -> Result<Vec<Mark>, Unread> {
        let Some(text) = self.marked_text(page)? else {
            return Ok(Vec::new());
        };
        let being_written = self.draft().map(|draft| draft.target);
        let mark = |(id, item): (_, &Annotation)| {
            let noted = item.note.is_some() || being_written == Some(DraftTarget::Note(id));
            let range = item.on_page(page, text.char_count(), &self.locations);
            let mark = Mark {
                id,
                colour: item.colour,
                areas: range.map_or_else(Vec::new, |range| text.rects(range)),
                icon: (self.icon_page(item) == Some(page) && noted)
                    .then(|| self.icon(item, text))
                    .flatten(),
            };
            (!mark.areas.is_empty() || mark.icon.is_some()).then_some(mark)
        };
        Ok(self.annotations().iter().filter_map(mark).collect())
    }

    /// The caret for the icon of the new note being written, if it is on
    /// `page`. It isn't in the document yet, and has no id. Needs no text if
    /// it isn't on `page`.
    pub fn new_note_on(&self, page: usize) -> Result<Option<Rect>, Unread> {
        let spot = self.draft().and_then(Draft::spot);
        let Some(spot) = spot.filter(|spot| self.icon_page(spot) == Some(page)) else {
            return Ok(None);
        };
        Ok(self.text_of(page)?.and_then(|text| self.icon(&spot, text)))
    }

    /// The highlight under `p`: of several the shortest, and of those the
    /// newest. If there is none, the nearest within `reach` points; only among
    /// equally near ones does the shortest win. Where the page has no
    /// highlights or notes, its text isn't needed.
    ///
    /// An app finds the icon of a note by itself, as it knows how large that
    /// is: see [`Mark::icon`].
    pub fn mark_at(&self, p: DocPoint, reach: f32) -> Result<Option<AnnotationId>, Unread> {
        let text = self.marked_text(p.page)?;
        let at = |text| (self.annotations()).at_point(p, reach, text, &self.locations);
        Ok(text.and_then(at))
    }

    /// The lines of `page` in the order they are read and selected, for
    /// screen readers.
    pub fn lines_on(&self, page: usize) -> Result<Vec<Line>, Unread> {
        let Some(text) = self.text_of(page)? else {
            return Ok(Vec::new());
        };
        let all: Vec<char> = text.text().chars().collect();
        let line = |chars: Range<usize>| {
            let shown: String = all[chars.clone()].iter().collect();
            Some(Line {
                text: shown.trim_end_matches('\u{ad}').to_owned(),
                area: *text.rects(chars.clone()).first()?,
                chars,
            })
        };
        Ok(text.line_ranges().filter_map(line).collect())
    }

    /// The text of `page`, if a highlight or a note is on it.
    fn marked_text(&self, page: usize) -> Result<Option<&PageText>, Unread> {
        // The start of a highlight can be off the text when its end isn't.
        let on_page = |item: &Annotation| {
            item.pages(&self.locations).contains(&page) || self.icon_page(item) == Some(page)
        };
        let mut shown = self.annotations().iter().filter(|(_, a)| !a.orphaned);
        if shown.any(|(_, item)| on_page(item)) {
            self.text_of(page)
        } else {
            Ok(None)
        }
    }

    /// The page that the icon of the note of `item` is on; `None` if its text
    /// is gone.
    fn icon_page(&self, item: &Annotation) -> Option<usize> {
        let caret = item.caret(&self.locations).filter(|_| !item.orphaned)?;
        Some(caret.page)
    }

    /// The caret that the icon belongs to, on its page, which has this `text`.
    fn icon(&self, item: &Annotation, text: &PageText) -> Option<Rect> {
        text.caret_rect(item.caret(&self.locations)?.char)
    }

    /// The characters on `page` between two carets, in either order. Its text
    /// isn't needed if there can be none.
    fn between(
        &self,
        a: Caret,
        b: Caret,
        page: usize,
    ) -> Result<Option<(&PageText, Range<usize>)>, Unread> {
        let selection = Selection {
            anchor: Spot::At(a),
            focus: Spot::At(b),
        };
        // However long the page is.
        if selection.on_page(page, usize::MAX).is_none() {
            return Ok(None);
        }
        let Some(text) = self.text_of(page)? else {
            return Ok(None);
        };
        let range = selection.on_page(page, text.char_count());
        Ok(range.map(|range| (text, range)))
    }

    /// The text of the page that `p` is on; `None` outside it.
    fn text_at(&self, p: DocPoint) -> Result<Option<&PageText>, Unread> {
        let inside =
            |size: Size| (0.0..=size.width).contains(&p.x) && (0.0..=size.height).contains(&p.y);
        match self.page_size(p.page) {
            Some(size) if inside(size) => self.text_of(p.page),
            _ => Ok(None),
        }
    }

    /// `None` if there is no such page.
    fn text_of(&self, page: usize) -> Result<Option<&PageText>, Unread> {
        match self.texts.get(page) {
            PageTextState::Known(text) => Ok(Some(text)),
            PageTextState::Unknown if page < self.texts.page_count() => Err(Unread(page)),
            PageTextState::Unknown => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    use noido_core::HighlightColour::{Blue, Green, Yellow};
    use noido_core::{AnnotationTarget, Note, PageTransform};
    use noido_engine::{LocationMap, Rotation, Run};

    use super::*;
    use crate::testing::{Lines, Open, reading, session, until};

    fn point(page: usize, x: f32, y: f32) -> DocPoint {
        DocPoint { page, x, y }
    }

    fn caret(page: usize, char: usize) -> Caret {
        Caret { page, char }
    }

    /// Asks for the text of all pages, and waits for it.
    fn read(s: &mut Open) {
        let pages = s.lines.pages.len();
        for page in 0..pages {
            s.want_text(page);
        }
        let known = |s: &Session, page| matches!(s.texts().get(page), PageTextState::Known(_));
        until(s, |s| (0..pages).all(|page| known(s, page)));
    }

    /// A letter is 5 points wide. The first line goes from 72 to 127, 92 to
    /// 102 from the top, and the next one is 14 further down.
    const CAT: &str = "the cat sat\non the mat";

    fn shown(pages: &[&str]) -> Open {
        let mut s = session(pages);
        read(&mut s);
        s
    }

    fn turned(rotation: Rotation) -> PageTransform {
        PageTransform {
            rotation,
            ..PageTransform::default()
        }
    }

    #[test]
    fn a_point_finds_the_nearest_text() {
        let s = shown(&[CAT]);
        let at = |x, y| s.caret_at(point(0, x, y));
        assert_eq!(at(93.0, 97.0), Ok(caret(0, 4)), "on a letter");
        assert_eq!(at(93.0, 103.0), Ok(caret(0, 4)), "between the lines");
        assert_eq!(at(10.0, 110.0), Ok(caret(0, 12)), "in the left margin");
        assert_eq!(at(600.0, 97.0), Ok(caret(0, 11)), "in the right margin");
    }

    #[test]
    fn a_point_off_the_page_is_its_start_or_end() {
        // Not even the text is needed.
        let s = session(&["a cat", "a dog"]);
        for page in 0..2 {
            assert_eq!(s.caret_at(point(page, 90.0, -1.0)), Ok(caret(page, 0)));
            assert_eq!(s.caret_at(point(page, -1.0, 97.0)), Ok(caret(page, 0)));
            let end = caret(page + 1, 0);
            assert_eq!(s.caret_at(point(page, 90.0, 793.0)), Ok(end));
            assert_eq!(s.caret_at(point(page, 613.0, 97.0)), Ok(end));
        }
    }

    #[test]
    fn a_point_on_a_turned_page_finds_the_text_shown_there() {
        let mut s = session(&[CAT]);
        s.transforms.set(0, turned(Rotation::R90));
        read(&mut s);
        // Where (93, 97) is now.
        let p = point(0, 792.0 - 97.0, 93.0);
        assert_eq!(s.caret_at(p), Ok(caret(0, 4)));
        assert_eq!(s.word_at(p, 0.0), Ok(Some((caret(0, 4), caret(0, 7)))));
        // The page is wider than high.
        let below = point(0, 300.0, 700.0);
        assert_eq!(s.caret_at(below), Ok(caret(1, 0)));
    }

    #[test]
    fn a_page_without_text_has_nothing_to_select() {
        let s = shown(&["a cat", "", "a dog"]);
        let p = point(1, 90.0, 97.0);
        assert_eq!(s.word_at(p, f32::INFINITY), Ok(None));
        assert_eq!(s.note_place_at(p), Ok(None));
        let above = s.caret_at(point(1, 90.0, -1.0)).unwrap();
        let below = s.caret_at(point(1, 90.0, 793.0)).unwrap();
        assert_eq!(s.text_between(above, below), Ok(String::new()));
        assert_eq!(s.areas_between(above, below, 1), Ok(vec![]));
    }

    #[test]
    fn a_long_press_finds_the_word() {
        let s = shown(&[CAT]);
        let word = |x, y, reach| {
            let word = s.word_at(point(0, x, y), reach).unwrap();
            word.map(|(a, b)| s.text_between(a, b).unwrap())
        };
        assert_eq!(word(118.0, 97.0, 0.0).as_deref(), Some("sat"));
        // 30 points from the end of the line.
        assert_eq!(word(157.0, 97.0, 10.0), None);
        assert_eq!(word(157.0, 97.0, 40.0).as_deref(), Some("sat"));
        // 20 below the last line.
        assert_eq!(word(74.0, 136.0, 10.0), None);
        assert_eq!(word(74.0, 136.0, 40.0).as_deref(), Some("on"));
        assert_eq!(word(74.0, 793.0, f32::INFINITY), None, "off the page");
    }

    #[test]
    fn a_long_press_between_two_words_takes_the_nearer() {
        let s = shown(&[CAT]);
        let word = |x, reach| {
            let word = s.word_at(point(0, x, 97.0), reach).unwrap();
            word.map(|(a, b)| s.text_between(a, b).unwrap())
        };
        // The space goes from 107 to 112.
        assert_eq!(word(108.0, 2.0).as_deref(), Some("cat"));
        assert_eq!(word(111.0, 2.0).as_deref(), Some("sat"));
        assert_eq!(word(109.0, 1.0), None);
    }

    #[test]
    fn text_that_is_not_there_is_said_so() {
        let mut s = session(&["a cat", "a dog"]);
        let p = point(1, 83.0, 97.0);
        let (a, b) = (caret(1, 0), caret(1, 5));
        assert_eq!(s.caret_at(p), Err(Unread(1)));
        assert_eq!(s.word_at(p, 0.0), Err(Unread(1)));
        assert_eq!(s.note_place_at(p), Err(Unread(1)));
        assert_eq!(s.text_between(a, b), Err(Unread(1)));
        assert_eq!(s.areas_between(a, b, 1), Err(Unread(1)));
        s.want_text(1);
        until(&mut s, |s| s.caret_at(p).is_ok());
        assert_eq!(s.caret_at(p), Ok(caret(1, 2)));
        assert_eq!(s.word_at(p, 0.0), Ok(Some((caret(1, 2), b))));
        let place = Location { part: 1, char: 2 };
        assert_eq!(s.note_place_at(p), Ok(Some(place)));
        assert_eq!(s.text_between(a, b).as_deref(), Ok("a dog"));
        assert_eq!(s.areas_between(a, b, 1).unwrap().len(), 1);
    }

    #[test]
    fn a_page_that_is_not_there_is_not_waited_for() {
        let s = shown(&["a cat"]);
        let p = point(7, 90.0, 97.0);
        let caret_there = s.caret_at(p).unwrap();
        assert_eq!(s.word_at(p, f32::INFINITY), Ok(None));
        assert_eq!(s.note_place_at(p), Ok(None));
        let all = s.text_between(caret(0, 2), caret_there);
        assert_eq!(all.as_deref(), Ok("cat"));
        assert_eq!(s.areas_between(caret(0, 2), caret_there, 7), Ok(vec![]));
    }

    #[test]
    fn text_over_three_pages_names_the_one_that_is_missing() {
        let mut s = shown(&["a cat", "a dog", "a cow"]);
        let (a, b) = (caret(0, 2), caret(2, 1));
        assert_eq!(s.text_between(a, b).as_deref(), Ok("cat a dog a"));
        assert_eq!(s.text_between(b, a).as_deref(), Ok("cat a dog a"));
        s.set_text_budget(1);
        s.trim_texts(0..1, |page| page == 2);
        assert_eq!(s.text_between(a, b), Err(Unread(1)));
        // The end is before the first character of page 1.
        assert_eq!(s.text_between(a, caret(1, 0)).as_deref(), Ok("cat"));
    }

    #[test]
    fn a_selection_has_an_area_for_each_line() {
        let s = shown(&[CAT, "a dog"]);
        let cat_to_on = [
            Rect {
                x: 92.0,
                y: 92.0,
                width: 35.0,
                height: 10.0,
            },
            Rect {
                x: 72.0,
                y: 106.0,
                width: 10.0,
                height: 10.0,
            },
        ];
        let (a, b) = (caret(0, 4), caret(0, 14));
        assert_eq!(s.areas_between(a, b, 0).unwrap(), cat_to_on);
        assert_eq!(s.areas_between(b, a, 0).unwrap(), cat_to_on);
        assert_eq!(s.areas_between(a, b, 1), Ok(vec![]));
        assert_eq!(s.areas_between(a, a, 0), Ok(vec![]));
        assert_eq!(s.areas_between(a, caret(1, 1), 1).unwrap().len(), 1);
    }

    #[test]
    fn a_place_for_a_note_is_where_its_icon_goes() {
        let lines = ["the cat sat", "on the mat", "a dog"];
        let flowing = Lines::flowing(&lines, 2);
        let fixed = Lines::new(&[CAT, "a dog"]);
        for engine in [flowing, fixed] {
            let mut s = reading(&engine);
            read(&mut s);
            let p = point(1, 83.0, 97.0);
            let place = s.note_place_at(p).unwrap().unwrap();
            s.begin_note_at(place);
            s.write_text("here");
            s.finish_note();
            let (_, note) = s.annotations().iter().next().unwrap();
            assert_eq!(note.caret(s.locations()), Some(caret(1, 2)));
            assert_eq!(s.caret_at(p), Ok(caret(1, 2)));
        }
    }

    fn highlight(s: &mut Open, a: Caret, b: Caret) -> AnnotationId {
        s.add_highlight(a, b, Yellow).unwrap()
    }

    fn area(x: f32, y: f32, width: f32) -> Rect {
        Rect {
            x,
            y,
            width,
            height: 10.0,
        }
    }

    #[test]
    fn a_highlight_over_two_pages_has_areas_on_both() {
        let mut s = shown(&[CAT, "a dog", "a cow"]);
        let id = highlight(&mut s, caret(0, 15), caret(1, 1));
        s.begin_note(id);
        s.write_text("here");
        s.finish_note();
        let mark = |areas, icon| Mark {
            id,
            colour: Some(Yellow),
            areas,
            icon,
        };
        let first = mark(vec![area(87.0, 106.0, 35.0)], None);
        let last = mark(vec![area(72.0, 92.0, 5.0)], Some(area(77.0, 92.0, 0.0)));
        assert_eq!(s.marks_on(0), Ok(vec![first]));
        assert_eq!(s.marks_on(1), Ok(vec![last]));
        assert_eq!(s.marks_on(2), Ok(vec![]));
        assert_eq!(s.marks_on(7), Ok(vec![]));
    }

    #[test]
    fn marks_come_in_the_order_they_are_drawn() {
        let mut s = shown(&[CAT]);
        let on_mat = highlight(&mut s, caret(0, 19), caret(0, 22));
        let on_cat = highlight(&mut s, caret(0, 4), caret(0, 7));
        let place = s.note_place_at(point(0, 72.0, 97.0)).unwrap().unwrap();
        s.begin_note_at(place);
        s.write_text("here");
        s.finish_note();
        s.set_colour(on_cat, Green);
        let marks = s.marks_on(0).unwrap();
        let ids: Vec<_> = marks.iter().map(|mark| mark.id).collect();
        assert_eq!(ids, s.annotations().ids());
        assert_eq!(ids[..2], [on_mat, on_cat]);
        let colours: Vec<_> = marks.iter().map(|mark| mark.colour).collect();
        assert_eq!(colours, [Some(Yellow), Some(Green), None]);
        assert!(marks[2].areas.is_empty());
        assert_eq!(marks[2].icon, Some(area(72.0, 92.0, 0.0)));
    }

    #[test]
    fn a_highlight_whose_text_is_gone_is_on_no_page() {
        let mut s = shown(&["the cat sat", "on the mat"]);
        let id = highlight(&mut s, caret(0, 4), caret(0, 7));
        s.begin_note(id);
        s.write_text("here");
        s.finish_note();
        until(&mut s, Session::has_found);
        s.apply_found();
        s.edit_to(&Lines::new(&["nothing of it", "on the mat"]));
        // One that is there, so that the page has something to draw.
        let other = s.add_highlight(caret(0, 11), caret(0, 13), Green).unwrap();
        until(&mut s, Session::has_found);
        s.apply_found();
        read(&mut s);
        assert!(s.annotations().get(id).unwrap().orphaned);
        let marks = s.marks_on(0).unwrap();
        assert_eq!(
            marks.iter().map(|mark| mark.id).collect::<Vec<_>>(),
            [other]
        );
        assert_eq!(s.mark_at(point(0, 95.0, 97.0), 10.0), Ok(None));
    }

    /// For a moment after an edit, before it is looked for.
    #[test]
    fn a_note_whose_highlight_starts_off_the_text_has_its_icon() {
        let run = |part, top| Run {
            start: Location { part, char: 0 },
            chars: 3,
            drawn: 3,
            top,
            bottom: top + 10.0,
        };
        let map = LocationMap::from_placed(vec![vec![(0, run(0, 92.0)), (4, run(1, 106.0))]]);
        let mut s = reading(&Lines {
            locations: Arc::new(map),
            ..Lines::new(&["cat\ndog"])
        });
        read(&mut s);
        let mut item = Annotation::new(caret(0, 0), caret(0, 1), Blue);
        item.target = AnnotationTarget::Range {
            start: Location { part: 0, char: 9 },
            end: Location { part: 1, char: 2 },
        };
        item.note = Some(Note::new("here"));
        s.annotations_mut().add(item);
        let marks = s.marks_on(0).unwrap();
        assert_eq!(marks[0].icon, Some(area(82.0, 106.0, 0.0)));
    }

    #[test]
    fn a_page_without_highlights_needs_no_text() {
        let engine = Lines::new(&["a cat", "a dog"]);
        let mut s = reading(&engine);
        assert_eq!(s.marks_on(1), Ok(vec![]));
        let item = Annotation::new(caret(1, 2), caret(1, 5), Blue);
        s.annotations_mut().add(item);
        let p = |page| point(page, 83.0, 97.0);
        assert_eq!(s.marks_on(0), Ok(vec![]));
        assert_eq!(s.new_note_on(0), Ok(None));
        assert_eq!(s.mark_at(p(0), 10.0), Ok(None));
        assert_eq!(s.marks_on(1), Err(Unread(1)));
        assert_eq!(s.mark_at(p(1), 10.0), Err(Unread(1)));
        s.begin_note_at(Location { part: 1, char: 0 });
        assert_eq!(s.new_note_on(0), Ok(None));
        assert_eq!(s.new_note_on(1), Err(Unread(1)));
    }

    /// Nothing is read for a reader who only reads.
    #[test]
    fn a_document_without_highlights_is_not_read() {
        let engine = Lines::new(&["a cat", "a dog"]);
        let s = reading(&engine);
        for page in 0..2 {
            assert_eq!(s.marks_on(page), Ok(vec![]));
            assert_eq!(s.new_note_on(page), Ok(None));
            assert_eq!(s.mark_at(point(page, 83.0, 97.0), 10.0), Ok(None));
        }
        drop(s);
        assert_eq!(engine.opened.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_first_note_being_written_has_its_icon() {
        let mut s = shown(&[CAT]);
        let id = highlight(&mut s, caret(0, 4), caret(0, 7));
        let other = highlight(&mut s, caret(0, 8), caret(0, 11));
        let icons = |s: &Open| -> Vec<_> {
            let marks = s.marks_on(0).unwrap();
            marks.iter().map(|mark| (mark.id, mark.icon)).collect()
        };
        assert_eq!(icons(&s), [(id, None), (other, None)]);
        s.begin_note(id);
        let at = Some(area(107.0, 92.0, 0.0));
        assert_eq!(icons(&s), [(id, at), (other, None)]);
        s.drop_note();
        assert_eq!(icons(&s), [(id, None), (other, None)]);
    }

    #[test]
    fn a_new_note_has_its_icon_before_it_is_finished() {
        let mut s = shown(&["a cat", CAT]);
        assert_eq!(s.new_note_on(1), Ok(None));
        let place = s.note_place_at(point(1, 93.0, 97.0)).unwrap().unwrap();
        s.begin_note_at(place);
        assert_eq!(s.new_note_on(1), Ok(Some(area(92.0, 92.0, 0.0))));
        assert_eq!(s.new_note_on(0), Ok(None));
        assert_eq!(s.marks_on(1), Ok(vec![]));
        s.write_text("here");
        s.finish_note();
        assert_eq!(s.new_note_on(1), Ok(None));
        assert_eq!(s.marks_on(1).unwrap().len(), 1);
    }

    #[test]
    fn a_finger_beside_a_highlight_finds_it() {
        let mut s = shown(&[CAT]);
        // From 92 to 107, and from 72 to 127.
        let cat = highlight(&mut s, caret(0, 4), caret(0, 7));
        let at = |s: &Open, x, y, reach| s.mark_at(point(0, x, y), reach).unwrap();
        assert_eq!(at(&s, 115.0, 97.0, 10.0), Some(cat));
        assert_eq!(at(&s, 119.0, 97.0, 10.0), None);
        assert_eq!(at(&s, 108.0, 97.0, 0.0), None);
        assert_eq!(at(&s, 100.0, 97.0, 0.0), Some(cat));
        let line = highlight(&mut s, caret(0, 0), caret(0, 11));
        assert_eq!(at(&s, 115.0, 97.0, 10.0), Some(line), "it is under it");
        assert_eq!(at(&s, 100.0, 97.0, 10.0), Some(cat), "the shorter one");
        // Equally near.
        assert_eq!(at(&s, 100.0, 90.0, 10.0), Some(cat));
        let again = highlight(&mut s, caret(0, 4), caret(0, 7));
        assert_eq!(at(&s, 100.0, 97.0, 10.0), Some(again), "the newer one");
    }

    #[test]
    fn the_lines_of_a_page_are_those_shown() {
        let s = shown(&["the exam\u{ad}\nple sat", ""]);
        let line = |text: &str, chars, area| Line {
            text: text.to_owned(),
            chars,
            area,
        };
        let lines = [
            line("the exam", 0..9, area(72.0, 92.0, 45.0)),
            line("ple sat", 10..17, area(72.0, 106.0, 35.0)),
        ];
        assert_eq!(s.lines_on(0).unwrap(), lines);
        let chars = &lines[1].chars;
        let (a, b) = (caret(0, chars.start), caret(0, chars.end));
        assert_eq!(s.text_between(a, b).as_deref(), Ok("ple sat"));
        assert_eq!(s.lines_on(1), Ok(vec![]));
        assert_eq!(s.lines_on(7), Ok(vec![]));
        assert_eq!(session(&["a cat"]).lines_on(0), Err(Unread(0)));
    }
}
