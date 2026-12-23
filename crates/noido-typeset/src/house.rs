//! The house style: how a page is set. Pocketbook's is a B-format book page.

use noido_engine::Size;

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
};

impl Style {
    pub(crate) fn pocketbook() -> Self {
        POCKETBOOK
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

    /// Between a list item's hung marker and its text.
    pub(crate) fn marker_gap(&self) -> f32 {
        0.5 * self.body
    }

    /// A length meant for 11 pt text, at this text size.
    pub(crate) fn scaled(&self, at_11: f32) -> f32 {
        at_11 * (self.body / 11.0)
    }
}

pub(crate) const CODE_SCALE: f32 = 0.85;
pub(crate) const INDENT_EM: f32 = 1.0;
pub(crate) const LAYOUT_KEY: &str = "b-format 11/14 images lists tables ragged headers signs emoji captions leads \
     table-markers figcaptions headings-split jpegs";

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
