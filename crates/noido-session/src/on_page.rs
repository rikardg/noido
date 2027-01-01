//! Selecting text on a page, for an app that has no page layout from
//! `noido-core`. It gives a page and a point on it, in points of the page as
//! it is shown, from its top left corner with y downwards.

use std::ops::Range;

use noido_core::{Caret, DocPoint, PageTextState, Selection, Spot, spot_at};
use noido_engine::{Location, Rect, Size};
use noido_text::PageText;

use crate::Session;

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
    /// if there is none, or outside the page.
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

    /// The text between two carets, in either order, as it is copied. The page
    /// that it may miss is the first of them: ask for all pages from the one
    /// caret to the other.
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
    use noido_core::PageTransform;
    use noido_engine::Rotation;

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
}
