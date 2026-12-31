//! The house style: how a page is set. Pocketbook's is a B-format book page.

use noido_core::{POINTS_PER_MM, Typography};
use noido_engine::Size;

use crate::fonts::Faces;

#[cfg(test)]
pub(crate) use pocketbook::*;

/// The lengths and sizes a book is set by, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Style {
    pub paper: Size,
    /// The width of the text block, and its left and top on the paper.
    pub measure: f32,
    pub left: f32,
    pub top: f32,
    pub leading: f32,
    /// How many lines a page has.
    pub lines: usize,
    /// The size of the text.
    pub body: f32,
    /// The page number: its size, and its baseline's height above the trim.
    pub folio: f32,
    pub folio_bottom: f32,
    /// The size of each level of heading.
    pub heading: [f32; 6],
    pub faces: Faces,
}

impl From<&Typography> for Style {
    /// Lengths are worked out in f64 and rounded last, so that Pocketbook's
    /// come out as they are above.
    fn from(t: &Typography) -> Self {
        let points = |mm: f64| (mm * POINTS_PER_MM) as f32;
        let column = (t.height - t.top - t.bottom) * POINTS_PER_MM;
        // Rounding doesn't cost a line.
        let lines = (column / t.leading + 1e-3).floor().max(1.0);
        let house = POCKETBOOK;
        let margin = f64::from(house.paper.height)
            - f64::from(house.top)
            - house.lines as f64 * f64::from(house.leading);
        let scaled = |at_11: f32| (f64::from(at_11) * t.size / 11.0) as f32;
        Style {
            paper: Size {
                width: points(t.width),
                height: points(t.height),
            },
            measure: points(t.width - t.left - t.right),
            left: points(t.left),
            top: points(t.top),
            leading: t.leading as f32,
            lines: lines as usize,
            body: t.size as f32,
            folio: scaled(house.folio),
            folio_bottom: (t.bottom * POINTS_PER_MM * f64::from(house.folio_bottom) / margin)
                as f32,
            heading: house.heading.map(scaled),
            faces: Faces::named(&t.text, &t.headings),
        }
    }
}

/// B-format, 129 x 198 mm.
const POCKETBOOK: Style = Style {
    paper: Size {
        width: 365.67,
        height: 561.26,
    },
    measure: 270.0,
    left: (365.67 - 270.0) / 2.0,
    top: 56.0,
    leading: 14.0,
    lines: 31,
    body: 11.0,
    folio: 9.0,
    folio_bottom: 36.0,
    heading: [18.0, 14.0, 12.0, 11.0, 11.0, 11.0],
    faces: Faces::POCKETBOOK,
};

impl Style {
    pub(crate) fn pocketbook() -> Self {
        POCKETBOOK
    }

    /// Whether this is Pocketbook as it always was. Its layout key hasn't
    /// changed, so its pages must not have either: what came with the
    /// presets and would move its text is left out for it.
    pub(crate) fn is_pocketbook(&self) -> bool {
        *self == POCKETBOOK
    }

    /// The height of the text block; the width of a turned page's frame,
    /// which is that block turned a quarter.
    pub(crate) fn column(&self) -> f32 {
        self.lines as f32 * self.leading
    }

    /// A point of a turned page's frame (x from the measure's left, y down
    /// the frame, both as a page would have them with `left` added to x) on
    /// the page: turned counter-clockwise, the frame's top at the left.
    pub(crate) fn turn(&self, x: f32, y: f32) -> (f32, f32) {
        (self.left + y, self.top + self.column() - (x - self.left))
    }

    /// How far a block quote is indented, on each side.
    pub(crate) fn step(&self) -> f32 {
        1.5 * self.body
    }

    /// Between a list item's hung marker and its text.
    pub(crate) fn marker_gap(&self) -> f32 {
        0.5 * self.body
    }

    /// Names everything that moves text: the typesetter's own version, after
    /// the values if they aren't Pocketbook's.
    pub(crate) fn key(&self) -> String {
        if self.is_pocketbook() {
            return LAYOUT_KEY.to_owned();
        }
        let version = LAYOUT_KEY.trim_start_matches(POCKETBOOK_VALUES);
        let Style {
            paper,
            measure,
            left,
            top,
            leading,
            lines,
            body,
            folio: _,
            folio_bottom,
            heading: _,
            faces,
        } = self;
        format!(
            "{}x{} {left}+{measure} {top}+{lines} {body}/{leading} {folio_bottom} {:?} {:?}{version}",
            paper.width, paper.height, faces.text, faces.headings
        )
    }

    /// A length meant for 11 pt text, at this text size.
    pub(crate) fn scaled(&self, at_11: f32) -> f32 {
        at_11 * (self.body / 11.0)
    }
}

pub(crate) const CODE_SCALE: f32 = 0.85;
pub(crate) const INDENT_EM: f32 = 1.0;
/// How the layout key starts for Pocketbook; the rest changes with the
/// typesetter.
const POCKETBOOK_VALUES: &str = "b-format 11/14";
pub(crate) const LAYOUT_KEY: &str = "b-format 11/14 images lists tables ragged headers signs emoji captions leads \
     table-markers figcaptions headings-split jpegs note-numbers quotes css-emphasis css-blocks";

/// Pocketbook's, for the tests.
#[cfg(test)]
mod pocketbook {
    use super::{POCKETBOOK, Size};

    pub(crate) const PAPER: Size = POCKETBOOK.paper;
    pub(crate) const MEASURE: f32 = POCKETBOOK.measure;
    pub(crate) const LEFT: f32 = POCKETBOOK.left;
    pub(crate) const TOP: f32 = POCKETBOOK.top;
    pub(crate) const LEADING: f32 = POCKETBOOK.leading;
    pub(crate) const LINES: usize = POCKETBOOK.lines;
    pub(crate) const TURNED_WIDTH: f32 = LINES as f32 * LEADING;
    pub(crate) const BODY: f32 = POCKETBOOK.body;
    pub(crate) const FOLIO: f32 = POCKETBOOK.folio;
    pub(crate) const FOLIO_BOTTOM: f32 = POCKETBOOK.folio_bottom;
    pub(crate) const MARKER_GAP: f32 = 0.5 * BODY;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pocketbook_is_todays_page() {
        assert_eq!(Style::from(&Typography::pocketbook()), Style::pocketbook());
        assert_eq!((LINES, MEASURE), (31, 270.0));
    }

    #[test]
    fn a4_has_its_lines() {
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.01, "{a} is not {b}");
        let style = Style::from(&Typography::a4());
        near(style.paper.width, 595.28);
        near(style.paper.height, 841.89);
        near(style.left, 113.39);
        near(style.measure, 368.5);
        near(style.top, 85.04);
        assert_eq!((style.lines, style.leading, style.body), (43, 15.0, 12.0));
        near(style.folio, 9.0 * 12.0 / 11.0);
        near(style.heading[0], 18.0 * 12.0 / 11.0);
        assert_eq!(style.heading[5], 12.0);
        // As much of the bottom margin is under the number as Pocketbook has.
        let share = FOLIO_BOTTOM / (PAPER.height - TOP - TURNED_WIDTH);
        near(style.folio_bottom, share * 35.0 * 72.0 / 25.4);
    }

    #[test]
    fn a_page_has_a_line_whatever_it_is_given() {
        let mut t = Typography::a4();
        t.top = 290.0;
        assert_eq!(Style::from(&t).lines, 1);
    }
}
