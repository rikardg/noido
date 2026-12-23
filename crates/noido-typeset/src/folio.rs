//! The page's number in the bottom margin.

use std::collections::HashMap;

use hypher::Lang;

use crate::book::{ASCENT, DESCENT, drawn};
use crate::draw::PageInk;
use crate::lines::{SetLine, Shaper};
use crate::paragraphs::{Notes, Role};

/// The number's line, centered in the measure, and the top that puts its
/// baseline `folio_bottom` above the trim.
pub(crate) fn line(number: usize, shaper: &mut Shaper) -> (SetLine, f32) {
    let para = drawn(Role::Folio, &number.to_string());
    let mut set = shaper
        .set(&para, &Notes(HashMap::new()), Lang::English)
        .into_iter()
        .next()
        .unwrap_or_default();
    let style = shaper.style();
    let width = set.glyphs.last().map_or(0.0, |g| g.x + g.advance);
    for glyph in &mut set.glyphs {
        glyph.x += (style.measure - width) / 2.0;
    }
    let top = style.paper.height - style.folio_bottom - set.ascent;
    (set, top)
}

/// The number in the page's margin, if the page has room for it.
pub(crate) fn add(ink: &mut PageInk, number: usize, shaper: &mut Shaper) {
    let (set, top) = line(number, shaper);
    let baseline = top + set.ascent;
    let style = shaper.style();
    let (above, below) = (ASCENT * style.folio, DESCENT * style.folio);
    // A point of white on every side, so the number never crowds what is
    // already there.
    const CLEARANCE: f32 = 1.0;
    // A narrow margin has no room for it on any page, short ones too.
    let margin = style.paper.height - style.top - style.column();
    if baseline + below + CLEARANCE > style.paper.height
        || style.folio_bottom + above + CLEARANCE > margin
    {
        return;
    }
    if ink.free_between(baseline - above - CLEARANCE, baseline + below + CLEARANCE) {
        ink.add_line(style, &set, top);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::house::Style;
    use crate::house::{FOLIO, FOLIO_BOTTOM, MEASURE, PAPER};

    fn set(number: usize) -> (SetLine, f32) {
        line(number, &mut Shaper::new())
    }

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 0.5, "{a} is not {b}");
    }

    #[test]
    fn the_number_is_set_as_its_digits() {
        let (seven, _) = set(7);
        let text: String = seven.glyphs.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(text, "7");
        assert_eq!(seven.glyphs.len(), 1);
        let (forty_two, _) = set(42);
        let text: String = forty_two.glyphs.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(text, "42");
        assert_eq!(forty_two.glyphs.len(), 2);
    }

    #[test]
    fn the_number_is_centered_in_the_measure() {
        for number in [7, 42] {
            let (set, _) = set(number);
            let left = set.glyphs.first().unwrap().x;
            let right = set.glyphs.last().unwrap().x + set.glyphs.last().unwrap().advance;
            near((left + right) / 2.0, MEASURE / 2.0);
        }
    }

    #[test]
    fn a_number_does_not_hang_off_its_centre() {
        // 1, 4 and 7 hang at a margin; a centred number has none.
        for number in [1, 7, 147] {
            let (set, _) = set(number);
            let left = set.glyphs.first().unwrap().x;
            let right = set.glyphs.last().unwrap().x + set.glyphs.last().unwrap().advance;
            let centre = (left + right) / 2.0;
            assert!((centre - MEASURE / 2.0).abs() < 1e-3, "{number}: {centre}");
        }
    }

    #[test]
    fn the_number_is_set_in_the_body_face_at_folio_size() {
        let mut shaper = Shaper::new();
        let (number, _) = line(42, &mut shaper);
        let body = drawn(Role::Body { indent: false }, "42");
        let notes = Notes(HashMap::new());
        let body = shaper.set(&body, &notes, Lang::English);
        let face = body[0].glyphs[0].face;
        for glyph in &number.glyphs {
            assert_eq!(glyph.size, FOLIO);
            assert_eq!(glyph.face, face);
        }
    }

    #[test]
    fn the_baseline_sits_folio_bottom_above_the_trim() {
        let (number, top) = set(42);
        near(top + number.ascent, PAPER.height - FOLIO_BOTTOM);
    }

    #[test]
    fn a_margin_without_room_for_the_number_has_none() {
        for (bottom, drawn) in [(35.0, true), (10.0, true), (5.0, false), (0.0, false)] {
            let mut t = noido_core::Typography::a4();
            t.bottom = bottom;
            // Lines that end where the margin starts.
            t.top = t.height - bottom - 40.0 * t.leading / noido_core::POINTS_PER_MM;
            let mut ink = PageInk::default();
            add(&mut ink, 7, &mut Shaper::with_style(Style::from(&t)));
            assert_eq!(!ink.free_between(0.0, 1e6), drawn, "{bottom} mm");
        }
    }
}
