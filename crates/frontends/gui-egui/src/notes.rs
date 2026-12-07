//! Notes on the page: where a note's icon stands, and how it is drawn.

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use noido_core::{Annotation, Annotations, HighlightColour, Location, LocationMap, Note};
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

/// How long a peeked card stays after the pointer leaves its icon and
/// card, in seconds: time to cross from one to the other.
pub const PEEK_GRACE: f64 = 0.3;
/// A card's size before the reader resizes it, in points: its width, and
/// the most it grows to before its text scrolls.
pub const CARD_SIZE: Vec2 = vec2(280.0, 200.0);
/// Between an icon and the card hanging from it, in points.
pub const CARD_GAP: f32 = 4.0;

/// The note cards on screen: the one peeked at, those opened, and the
/// text being written in one.
#[derive(Debug, Default)]
pub struct Cards {
    /// The note whose card shows while the pointer is near.
    pub peek: Option<usize>,
    /// When the pointer left the peeked card and icon.
    pub peek_left: Option<f64>,
    /// The notes whose cards stay until closed, in the order opened.
    pub open: Vec<usize>,
    /// The text being written, not yet in the document.
    pub draft: Option<Draft>,
    /// The note whose icon the primary button went down on.
    pub pressed: Option<usize>,
    /// Each card's parts as last drawn.
    pub controls: Vec<(usize, Controls)>,
    /// The note whose card or icon the pointer was over last frame: its
    /// icon is drawn in full.
    pub lit: Option<usize>,
    /// A card being moved or resized: its note, which, and how far so far.
    pub dragging: Option<(usize, Drag, Vec2)>,
    /// The card's size, as drawn, when its resize began.
    pub resize_from: Vec2,
}

/// What dragging a card does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    /// Its header moves an open card.
    Move,
    /// Its corner grip resizes it, open or peeked.
    Resize,
}

/// The smallest a card is resized to, in points.
pub const CARD_MIN: Vec2 = vec2(160.0, 80.0);
/// The side of a card's resize grip, in points.
pub const GRIP_SIZE: f32 = 12.0;

/// Where a card's parts were drawn, on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Controls {
    pub card: Rect,
    pub text: Rect,
    pub delete: Rect,
    pub close: Rect,
    pub swatches: [Rect; 5],
    /// The corner that resizes the card.
    pub grip: Rect,
}

/// Text being written in a card: what the document gets when writing ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub target: DraftTarget,
    pub text: String,
    pub colour: Option<HighlightColour>,
}

/// Where a draft goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DraftTarget {
    /// The note of annotation `index`, made if it has none.
    Note(usize),
    /// A new note at a spot, made when its text isn't empty.
    // Made by Add note, which comes next.
    #[allow(dead_code)]
    NewSpot(Location),
}

impl Cards {
    /// The note whose card, as last drawn, holds `pos`; the one on top.
    pub fn card_at(&self, pos: Pos2) -> Option<usize> {
        self.controls
            .iter()
            .rev()
            .find(|(_, c)| c.card.contains(pos))
            .map(|(index, _)| *index)
    }

    /// `items` with the draft written in: what a save keeps, so text
    /// being written isn't lost to a quit. Only the items are copied, not
    /// the history to undo.
    pub fn written(&self, items: &[Annotation]) -> Vec<Annotation> {
        let Some(draft) = &self.draft else {
            return items.to_vec();
        };
        let mut list = Annotations::from_items(items.to_vec());
        let mut cards = Cards {
            draft: Some(draft.clone()),
            ..Cards::default()
        };
        cards.commit(&mut list);
        list.items().to_vec()
    }

    /// The cards to draw: those open, then the peeked one.
    pub fn shown(&self) -> Vec<usize> {
        let mut shown = self.open.clone();
        if let Some(peek) = self.peek.filter(|p| !self.open.contains(p)) {
            shown.push(peek);
        }
        shown
    }

    /// Opens `index`'s card, or closes it when open.
    pub fn toggle(&mut self, index: usize, annotations: &mut Annotations) {
        if self.open.contains(&index) {
            self.close(index, annotations);
        } else {
            self.open.push(index);
            if self.peek == Some(index) {
                self.peek = None;
            }
        }
    }

    /// Closes `index`'s card, writing its draft first.
    pub fn close(&mut self, index: usize, annotations: &mut Annotations) {
        if self.draft_on() == Some(index) {
            self.commit(annotations);
        }
        self.open.retain(|&i| i != index);
        if self.peek == Some(index) {
            self.peek = None;
        }
    }

    /// The annotation the draft is on, if it is on one.
    pub fn draft_on(&self) -> Option<usize> {
        match self.draft.as_ref()?.target {
            DraftTarget::Note(index) => Some(index),
            DraftTarget::NewSpot(_) => None,
        }
    }

    /// Writes the draft into `annotations` as one change, and drops it:
    /// a note's new text (an empty one takes the note away), or a new
    /// spot with its text (an empty one leaves nothing). Whether the
    /// document changed.
    pub fn commit(&mut self, annotations: &mut Annotations) -> bool {
        let Some(draft) = self.draft.take() else {
            return false;
        };
        match draft.target {
            DraftTarget::Note(index) => {
                let before = annotations.items().len();
                let changed = annotations.set_note_text(index, &draft.text);
                if annotations.items().len() < before {
                    self.removed(index);
                }
                changed
            }
            DraftTarget::NewSpot(at) if !draft.text.is_empty() => {
                let spot = Annotation {
                    colour: draft.colour,
                    ..Annotation::spot(at, Note::new(draft.text))
                };
                annotations.add(spot).is_some()
            }
            DraftTarget::NewSpot(_) => false,
        }
    }

    /// Forgets annotation `index`, which was removed: the indices after
    /// it move down one.
    pub fn removed(&mut self, index: usize) {
        let shift = |i: usize| (i != index).then(|| if i > index { i - 1 } else { i });
        self.peek = self.peek.and_then(shift);
        self.open = self.open.iter().filter_map(|&i| shift(i)).collect();
        self.pressed = self.pressed.and_then(shift);
        self.dragging = self
            .dragging
            .and_then(|(i, drag, by)| shift(i).map(|i| (i, drag, by)));
        if let Some(draft) = &mut self.draft
            && let DraftTarget::Note(i) = draft.target
        {
            match shift(i) {
                Some(i) => draft.target = DraftTarget::Note(i),
                None => self.draft = None,
            }
        }
    }

    /// Closes every card, as after an undo, when no index can be trusted.
    /// The draft must have been written first.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Where a card of `size` goes for an icon at `icon`: hanging below it,
/// or at `offset` from its corner once moved; kept inside `view`.
pub fn card_rect(icon: Rect, size: Vec2, offset: Option<Vec2>, view: Rect) -> Rect {
    let min = match offset {
        Some(offset) => icon.min + offset,
        None => pos2(icon.min.x, icon.max.y + CARD_GAP),
    };
    let x = min.x.min(view.max.x - size.x).max(view.min.x);
    let y = min.y.min(view.max.y - size.y).max(view.min.y);
    Rect::from_min_size(pos2(x, y), size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))
    }

    #[test]
    fn a_card_hangs_below_its_icon() {
        let icon = Rect::from_min_size(pos2(100.0, 100.0), vec2(ICON_SIZE, ICON_SIZE));
        let card = card_rect(icon, CARD_SIZE, None, view());
        assert_eq!(card.min, pos2(100.0, 116.0 + CARD_GAP));
        assert_eq!(card.size(), CARD_SIZE);
    }

    #[test]
    fn a_moved_card_keeps_its_offset() {
        let icon = Rect::from_min_size(pos2(100.0, 100.0), vec2(ICON_SIZE, ICON_SIZE));
        let card = card_rect(icon, CARD_SIZE, Some(vec2(40.0, -30.0)), view());
        assert_eq!(card.min, pos2(140.0, 70.0));
    }

    #[test]
    fn a_card_stays_in_the_view() {
        let corner = Rect::from_min_size(pos2(780.0, 590.0), vec2(ICON_SIZE, ICON_SIZE));
        let card = card_rect(corner, CARD_SIZE, None, view());
        assert!(view().contains_rect(card), "{card:?}");
        assert_eq!(card.max, pos2(800.0, 600.0));
    }

    fn list_of(n: usize) -> Annotations {
        let mut list = Annotations::default();
        for i in 0..n {
            let at = Location { part: 0, char: i };
            list.add(Annotation::spot(at, Note::new(format!("{i}"))));
        }
        list
    }

    #[test]
    fn a_removal_moves_the_later_cards_down() {
        let mut cards = Cards {
            open: vec![0, 2, 3],
            peek: Some(3),
            draft: Some(Draft {
                target: DraftTarget::Note(3),
                text: "x".into(),
                colour: None,
            }),
            ..Cards::default()
        };
        cards.removed(2);
        assert_eq!(cards.open, vec![0, 2]);
        assert_eq!(cards.peek, Some(2));
        assert_eq!(cards.draft_on(), Some(2));
        cards.removed(2);
        assert_eq!(cards.open, vec![0]);
        assert_eq!(cards.peek, None);
        assert_eq!(cards.draft, None);
    }

    #[test]
    fn committing_an_emptied_spot_forgets_its_card() {
        let mut list = list_of(3);
        let mut cards = Cards {
            open: vec![1, 2],
            draft: Some(Draft {
                target: DraftTarget::Note(1),
                text: String::new(),
                colour: None,
            }),
            ..Cards::default()
        };
        assert!(cards.commit(&mut list));
        assert_eq!(list.items().len(), 2);
        assert_eq!(cards.open, vec![1]);
    }

    #[test]
    fn an_empty_new_spot_leaves_nothing() {
        let mut list = list_of(0);
        let mut cards = Cards {
            draft: Some(Draft {
                target: DraftTarget::NewSpot(Location { part: 0, char: 3 }),
                text: String::new(),
                colour: None,
            }),
            ..Cards::default()
        };
        assert!(!cards.commit(&mut list));
        assert!(list.items().is_empty());
        assert!(!list.undo(), "nothing to undo");
    }

    #[test]
    fn what_a_save_keeps_has_the_draft_written_in() {
        let list = list_of(2);
        let cards = Cards {
            draft: Some(Draft {
                target: DraftTarget::Note(1),
                text: "being written".into(),
                colour: None,
            }),
            ..Cards::default()
        };
        // From the items alone: the undo history isn't copied for a save.
        let kept = cards.written(list.items());
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].note.as_ref().unwrap().text, "0");
        assert_eq!(kept[1].note.as_ref().unwrap().text, "being written");
        assert_eq!(list.items()[1].note.as_ref().unwrap().text, "1");
    }
}
