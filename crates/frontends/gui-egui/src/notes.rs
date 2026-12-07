//! Notes on the page: where a note's icon stands, and how it is drawn.

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, pos2, vec2};
use noido_core::{Annotation, LocationMap};
use noido_text::PageText;

/// A note icon's side, in points: the same at every zoom.
pub const ICON_SIZE: f32 = 16.0;
/// How much of an icon shows while nothing points at it: enough to see,
/// little enough to read the text it stands over.
pub const ICON_ALPHA: f32 = 0.55;

/// The caret a note's icon stands on, in page points on `page`: a spot's
/// gap, or a highlight's end; `None` when it isn't on this page.
pub fn icon_anchor(
    annotation: &Annotation,
    page: usize,
    text: &PageText,
    map: &LocationMap,
) -> Option<noido_text::Rect> {
    let caret = annotation.caret(map)?;
    if caret.page != page {
        return None;
    }
    text.caret_rect(caret.char)
}

/// The icon's rect on screen for a caret at `anchor` on screen: its
/// bottom-left corner at the caret's top, standing above the line.
pub fn icon_rect(anchor: Rect) -> Rect {
    Rect::from_min_size(
        pos2(anchor.min.x, anchor.min.y - ICON_SIZE),
        vec2(ICON_SIZE, ICON_SIZE),
    )
}

/// Draws a note icon in `rect`: a small folded sheet with lines of text,
/// in `colour`, at `alpha`.
pub fn paint_icon(painter: &egui::Painter, rect: Rect, colour: Color32, ink: Color32, alpha: f32) {
    let fill = colour.gamma_multiply(alpha);
    let line = ink.gamma_multiply(alpha);
    let sheet = rect.shrink(1.5);
    painter.rect_filled(sheet, 2.0, fill);
    painter.rect_stroke(sheet, 2.0, Stroke::new(1.0, line), egui::StrokeKind::Inside);
    let left = sheet.min.x + 3.0;
    let right = sheet.max.x - 3.0;
    for (i, share) in [1.0_f32, 1.0, 0.6].into_iter().enumerate() {
        let y = sheet.min.y + 4.0 + 3.0 * i as f32;
        let end = left + (right - left) * share;
        painter.line_segment([pos2(left, y), pos2(end, y)], Stroke::new(1.0, line));
    }
}

/// The note whose icon is at `pos`: of `icons`, in the order drawn, the
/// last (on top) that holds it.
pub fn note_at(icons: &[(usize, Rect)], pos: Pos2) -> Option<usize> {
    icons
        .iter()
        .rev()
        .find(|(_, rect)| rect.contains(pos))
        .map(|(index, _)| *index)
}
