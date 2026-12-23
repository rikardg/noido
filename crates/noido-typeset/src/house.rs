//! The house style: a B-format book page.

use noido_engine::Size;

/// B-format, 129 x 198 mm, in points.
pub(crate) const PAPER: Size = Size {
    width: 365.67,
    height: 561.26,
};
pub(crate) const MEASURE: f32 = 270.0;
pub(crate) const LEFT: f32 = (PAPER.width - MEASURE) / 2.0;
pub(crate) const TOP: f32 = 56.0;
pub(crate) const LEADING: f32 = 14.0;
pub(crate) const LINES: usize = 31;
/// A turned page's frame: the text block turned a quarter, its width the
/// block's height.
pub(crate) const TURNED_WIDTH: f32 = LINES as f32 * LEADING;

/// A point of a turned page's frame (x from the measure's left, y down
/// the frame, both as a page would have them with `LEFT` added to x) on
/// the page: turned counter-clockwise, the frame's top at the left.
pub(crate) fn turn(x: f32, y: f32) -> (f32, f32) {
    (LEFT + y, TOP + TURNED_WIDTH - (x - LEFT))
}
pub(crate) const BODY: f32 = 11.0;
/// The page number: its size, and its baseline's height above the trim.
pub(crate) const FOLIO: f32 = 9.0;
pub(crate) const FOLIO_BOTTOM: f32 = 36.0;
pub(crate) const HEADING: [f32; 6] = [18.0, 14.0, 12.0, 11.0, 11.0, 11.0];
pub(crate) const CODE_SCALE: f32 = 0.85;
pub(crate) const INDENT_EM: f32 = 1.0;
/// Between a list item's hung marker and its text.
pub(crate) const MARKER_GAP: f32 = 0.5 * BODY;
pub(crate) const LAYOUT_KEY: &str = "b-format 11/14 images lists tables ragged headers signs emoji captions leads \
     table-markers figcaptions headings-split jpegs";
