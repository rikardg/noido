//! Notes on the page: where a note's icon stands, and how it is drawn.

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use noido_core::note_layout::{MARGIN_MIN, Margins};
use noido_core::{Annotation, Annotations, HighlightColour, Location, LocationMap, Note, Quote};
use noido_text::PageText;

/// A note icon's side, in points: the same at every zoom.
pub const ICON_SIZE: f32 = 22.0;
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

/// Draws a note icon in `rect`: a small sheet with lines of text, in
/// `colour`, at `alpha`, outlined in black so it shows on a highlight of
/// its own colour.
pub fn paint_icon(painter: &egui::Painter, rect: Rect, colour: Color32, ink: Color32, alpha: f32) {
    let fill = colour.gamma_multiply(alpha);
    let line = ink.gamma_multiply(alpha);
    let sheet = rect.shrink(1.0);
    painter.rect_filled(sheet, 2.5, fill);
    painter.rect_stroke(
        sheet,
        2.5,
        Stroke::new(1.5, Color32::BLACK),
        egui::StrokeKind::Inside,
    );
    let left = sheet.min.x + 4.5;
    let right = sheet.max.x - 4.5;
    for (i, share) in [1.0_f32, 1.0, 0.6].into_iter().enumerate() {
        let y = sheet.min.y + sheet.height() * (0.3 + 0.2 * i as f32);
        let end = left + (right - left) * share;
        painter.line_segment([pos2(left, y), pos2(end, y)], Stroke::new(1.2, line));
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

/// The notes of `icons` whose icons stand where `index`'s does, itself
/// among them, the newest first: one icon is all that shows of them.
pub fn at_spot_of(icons: &[(usize, Rect)], index: usize) -> Vec<usize> {
    let Some((_, spot)) = icons.iter().find(|(i, _)| *i == index) else {
        return Vec::new();
    };
    let same = |icon: &Rect| (icon.min - spot.min).length() < 1.0;
    icons
        .iter()
        .rev()
        .filter(|(i, icon)| *i != NEW && same(icon))
        .map(|(i, _)| *i)
        .collect()
}

/// The key of the card for a note not yet made: a draft at a spot.
pub const NEW: usize = usize::MAX;

/// The id of the text field of the card with `key`.
fn text_id_of(key: u64) -> egui::Id {
    egui::Id::unique("note-text").with(key)
}

/// How long a peeked card stays after the pointer leaves its icon and
/// card, in seconds: time to cross from one to the other.
pub const PEEK_GRACE: f64 = 0.3;
/// A card's size before the reader resizes it, in points: its width, and
/// the most it grows to before its text scrolls.
pub const CARD_SIZE: Vec2 = vec2(330.0, 200.0);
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
    /// The notes at the spot whose last card a click on the icon closed, while
    /// the pointer stays on that icon: none of them is peeked at. Empty once
    /// the click took the only one away: then it is those at the icon that
    /// was under it.
    pub closed_at: Option<Vec<usize>>,
    /// The notes whose cards stay until closed, in the order opened.
    pub open: Vec<usize>,
    /// The text being written, not yet in the document.
    pub draft: Option<Draft>,
    /// The note whose icon the primary button went down on; [`NEW`] for the
    /// one being made.
    pub pressed: Option<usize>,
    /// Each card's parts as last drawn.
    pub controls: Vec<(usize, Controls)>,
    /// The note whose card or icon the pointer was over last frame: its
    /// icon is drawn in full.
    pub lit: Option<usize>,
    /// The text field that the primary button went down in, until the pointer
    /// has moved.
    pub still: Option<egui::Id>,
    /// A card being moved or resized: its note, which, and how far so far.
    pub dragging: Option<(usize, Drag, Vec2)>,
    /// The card's size, as drawn, when its resize began.
    pub resize_from: Vec2,
    /// The card whose field takes focus once it is drawn.
    pub focus: Option<usize>,
    /// Annotations a commit (an emptied spot) or a card's Delete took
    /// away, in order, for the rest of the window to forget.
    pub gone: Vec<usize>,
    /// A new note was begun, or made by a commit: it is to be anchored. Once
    /// for each, as text that can't be read would be asked for forever.
    pub added: bool,
    /// The draft's field let go: written once every card is drawn, so a
    /// spot it takes away moves no index under a card still to come.
    pub commit_later: bool,
    /// Each card's key, which its widgets' ids are made from: it stays
    /// with the note while indices before it are removed, so a click
    /// under way still finds its field.
    keys: Vec<(usize, u64)>,
    /// The key the next card is given; 0 is [`NEW`]'s.
    next_key: u64,
    /// With every card shown: the notes whose cards were hidden one by
    /// one, by a click on the icon, the card's × or Esc.
    pub hidden: Vec<usize>,
    /// With every card shown: the card being written, and where it was
    /// from its icon when writing began. The layout keeps it there, so it
    /// doesn't move under the cursor.
    pub pinned: Option<(usize, Vec2)>,
    /// The card being written, kept on the screen where it was while its
    /// icon has no place in view: the document's text is being read again,
    /// its own is gone, or the pages are laid out another way.
    pub held: Option<(usize, Stand)>,
    /// How each card drawn was placed by its icon, by the card's key.
    pub hung: Vec<(u64, Hung)>,
    /// How the pages were laid out when the cards were last drawn.
    pub arranged: Option<Arranged>,
    /// Whether the reader has gone to another page since the pages were laid
    /// out in another way.
    pub went_on: bool,
    /// The line being written, as last drawn.
    pub line: Option<Line>,
}

/// What puts a note's icon and card at another place in the window, but for
/// the reader's own moves. So the scale isn't in it where the zoom fits the
/// pages: it can be another one for each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arranged {
    /// The room for the pages and the bars beside them.
    pub area: Rect,
    /// The room for the pages.
    pub view: Rect,
    pub zoom: noido_core::ZoomMode,
    pub scale: Option<f32>,
    pub mode: noido_core::ViewMode,
    pub odd_left: bool,
    pub gapless: bool,
    /// How many times pages have been turned or scaled, or fitted again.
    pub reshaped: usize,
    /// Whether every card shows.
    pub all_shown: bool,
    /// The page in the middle of the view.
    pub page: Option<usize>,
}

/// The line that the cursor is on in a card's text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    /// The card's key.
    pub key: u64,
    /// The size of the card.
    pub card: Vec2,
    /// Whether the card's text is scrolled to where the line shows.
    pub shows: bool,
}

/// What places a card on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stand {
    pub icon: Rect,
    /// Where the layout put it; without one it is placed by its icon.
    pub place: Option<Rect>,
    pub in_margin: bool,
}

/// Where a card is from its icon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Below,
    Above,
    /// In a view with too little room on either side: at the top, with only
    /// its text over the icon.
    Over,
    /// Where the reader moved it.
    Moved,
}

/// How a card was placed by its icon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hung {
    pub side: Side,
    pub icon: Rect,
    pub view: Rect,
}

impl Hung {
    /// Whether the icon and the view are still where they were.
    pub fn is_at(&self, icon: Rect, view: Rect) -> bool {
        let same = |a: Rect, b: Rect| {
            let off = (a.min - b.min).abs().max((a.max - b.max).abs());
            off.max_elem() < 0.5
        };
        same(self.icon, icon) && same(self.view, view)
    }
}

/// What dragging a card does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    /// Its header moves an open card.
    Move,
    /// Its corner grip resizes it, open or peeked.
    Resize,
}

/// The smallest a card is resized to, in points: wide enough for its
/// buttons on a row of their own.
pub const CARD_MIN: Vec2 = vec2(200.0, 80.0);
/// The side of a card's resize grip, in points.
pub const GRIP_SIZE: f32 = 12.0;
/// How far from where it stood, or from the size it had, a drag has to
/// leave a card to have moved or resized it, in points: less than a pixel,
/// more than rounding adds up to.
pub const CARD_MOVED: f32 = 0.1;

/// The size of a card resized from `from` by `by`, each axis by itself: one
/// not dragged stays as it was. A card fitting its text can be lower than
/// `min`; it stays that high until it is dragged past `min`, or the wobble
/// in a sideways drag would have it jump there.
pub fn resized(from: Vec2, by: Vec2, min: Vec2) -> Vec2 {
    let axis = |from: f32, by: f32, min: f32| {
        let to = from + by;
        if by.abs() < CARD_MOVED {
            from
        } else if to < min {
            min.min(from)
        } else {
            to
        }
    };
    vec2(axis(from.x, by.x, min.x), axis(from.y, by.y, min.y))
}

/// The size a card keeps when a drag by `by` from the size it was shown at,
/// `from`, ends: only an axis dragged changes. The other keeps the size it
/// was `given`, or is kept as shown if it had none.
pub fn kept_size(given: Option<[f32; 2]>, from: Vec2, by: Vec2, min: Vec2) -> Vec2 {
    let resized = resized(from, by, min);
    let given = given.map_or(from, Vec2::from);
    let still = |axis: f32| axis.abs() < CARD_MOVED;
    let moved = resized - from;
    vec2(
        if still(moved.x) { given.x } else { resized.x },
        if still(moved.y) { given.y } else { resized.y },
    )
}

/// Where a card's parts were drawn, on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Controls {
    pub card: Rect,
    pub text: Rect,
    pub delete: Rect,
    pub close: Rect,
    pub swatches: [Rect; 5],
    pub stand: Stand,
    /// The corner that resizes the card.
    pub grip: Rect,
    /// Whether the text is longer than the card shows, so the wheel over the
    /// card scrolls it; otherwise the wheel scrolls the document.
    pub scrolls: bool,
    /// The card's layer: the wheel goes to it only where it is on top.
    pub layer: egui::LayerId,
    /// The button putting the card back in its automatic place and size,
    /// and whether it is lit (the card is there); none in a margin.
    pub auto: Option<(Rect, bool)>,
    /// Whether its field had the focus once it was drawn.
    pub focused: bool,
}

/// Text being written in a card: what the document gets when writing ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub target: DraftTarget,
    pub text: String,
    pub colour: Option<HighlightColour>,
    /// A new spot's quote, and what is known of its place, as the annotation
    /// made of it gets them.
    quote: Option<Quote>,
    orphaned: bool,
    old_place: bool,
}

impl Draft {
    pub fn new(target: DraftTarget, text: String) -> Self {
        Self {
            target,
            text,
            colour: None,
            quote: None,
            orphaned: false,
            old_place: false,
        }
    }

    /// The new spot this is for, to be looked for in the document's text with
    /// the annotations there are. Without the text and the colour, which can
    /// change while the answer is on its way.
    pub fn spot(&self) -> Option<Annotation> {
        let DraftTarget::NewSpot(at) = self.target else {
            return None;
        };
        Some(Annotation {
            quote: self.quote.clone(),
            orphaned: self.orphaned,
            old_place: self.old_place,
            ..Annotation::spot(at, Note::new(""))
        })
    }

    /// Takes in where [`spot`](Self::spot) was found.
    pub fn found(&mut self, spot: Annotation) {
        self.target = DraftTarget::NewSpot(spot.span().0);
        self.quote = spot.quote;
        self.orphaned = spot.orphaned;
        self.old_place = spot.old_place;
    }
}

/// Where a draft goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DraftTarget {
    /// The note of annotation `index`, made if it has none.
    Note(usize),
    /// A new note at a spot, made when its text isn't empty.
    NewSpot(Location),
}

impl Cards {
    /// The key of `index`'s card, given one if it has none.
    pub fn key(&mut self, index: usize) -> u64 {
        if index == NEW {
            return 0;
        }
        if let Some((_, key)) = self.keys.iter().find(|(i, _)| *i == index) {
            return *key;
        }
        self.next_key += 1;
        self.keys.push((index, self.next_key));
        self.next_key
    }

    /// The id of `index`'s text field, as last given; `None` before its
    /// card was first drawn. For tests: the window asks by key.
    #[cfg(test)]
    pub fn text_id(&self, index: usize) -> Option<egui::Id> {
        if index == NEW {
            return Some(text_id_of(0));
        }
        self.keys
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, key)| text_id_of(*key))
    }

    /// The id of `index`'s text field, given a key if it has none.
    pub fn field_id(&mut self, index: usize) -> egui::Id {
        text_id_of(self.key(index))
    }

    /// The note whose card, as last drawn, holds `pos`; the one on top.
    pub fn card_at(&self, pos: Pos2) -> Option<usize> {
        self.controls
            .iter()
            .rev()
            .find(|(_, c)| c.card.contains(pos))
            .map(|(index, _)| *index)
    }

    /// What a save keeps of `annotations`: with the draft written in, so
    /// text being written isn't lost to a quit, and with a highlight put
    /// back that a step of Undo or Redo brought where its text may not be,
    /// or a quit before that is known could leave it hidden. The history to
    /// undo is only copied in that case.
    pub fn written(&self, annotations: &Annotations) -> Vec<Annotation> {
        let unsure = annotations.is_unsure();
        if self.draft.is_none() && !unsure {
            return annotations.items().to_vec();
        }
        let mut list = if unsure {
            annotations.clone()
        } else {
            Annotations::from_items(annotations.items().to_vec())
        };
        let mut cards = Cards {
            draft: self.draft.clone(),
            ..Cards::default()
        };
        cards.commit(&mut list);
        list.put_back();
        list.items().to_vec()
    }

    /// The cards to draw: those open, the peeked one, and a note being
    /// made ([`NEW`]).
    pub fn shown(&self) -> Vec<usize> {
        let mut shown = self.open.clone();
        if let Some(peek) = self.peek.filter(|p| !self.open.contains(p)) {
            shown.push(peek);
        }
        if self
            .draft
            .as_ref()
            .is_some_and(|d| matches!(d.target, DraftTarget::NewSpot(_)))
        {
            shown.push(NEW);
        }
        // One card each: two would both take the field's keys.
        let mut seen = Vec::new();
        shown.retain(|i| {
            let first = !seen.contains(i);
            seen.push(*i);
            first
        });
        shown
    }

    /// Whether the draft is what `index`'s card writes; [`NEW`]'s is a
    /// note being made.
    pub fn draft_is(&self, index: usize) -> bool {
        self.draft_card() == Some(index)
    }

    /// The card that the draft is written in; [`NEW`]'s for a note being made.
    pub fn draft_card(&self) -> Option<usize> {
        self.draft.as_ref().map(|draft| match draft.target {
            DraftTarget::Note(index) => index,
            DraftTarget::NewSpot(_) => NEW,
        })
    }

    /// Has the layout keep `index`'s card where it was drawn, if it placed it.
    pub fn pin(&mut self, index: usize) {
        if let Some((_, c)) = self.controls.iter().find(|(i, _)| *i == index)
            && c.stand.place.is_some()
        {
            self.pinned = Some((index, c.card.min - c.stand.icon.min));
        }
    }

    /// Whether the pages are laid out in another way than when this was last
    /// asked. Solid bars take room from the view as the page in the middle
    /// needs them, sometimes frames later: that is another way too, but not
    /// after the reader's own move to that page.
    pub fn rearranged(&mut self, now: Arranged) -> bool {
        let Some(before) = self.arranged.replace(now) else {
            return false;
        };
        let but_for_bars = Arranged {
            view: now.view,
            page: now.page,
            ..before
        };
        if but_for_bars != now {
            self.went_on = false;
            return true;
        }
        self.went_on |= before.page != now.page;
        before.view != now.view && !self.went_on
    }

    /// The key of `index`'s card, if it has one.
    fn known_key(&self, index: usize) -> Option<u64> {
        if index == NEW {
            return Some(0);
        }
        let mut keys = self.keys.iter();
        keys.find(|(i, _)| *i == index).map(|(_, key)| *key)
    }

    /// How `index`'s card was placed by its icon when last drawn, if it was.
    pub fn hung(&self, index: usize) -> Option<Hung> {
        let key = self.known_key(index)?;
        let mut hung = self.hung.iter();
        hung.find(|(k, _)| *k == key).map(|(_, hung)| *hung)
    }

    /// Remembers how the card with `key` was placed by its icon, or that it
    /// wasn't.
    pub fn set_hung(&mut self, key: u64, hung: Option<Hung>) {
        self.hung.retain(|(k, _)| *k != key);
        self.hung.extend(hung.map(|hung| (key, hung)));
    }

    /// Forgets how the cards were placed that aren't drawn any more.
    pub fn forget_hung(&mut self) {
        let drawn = self.controls.iter().map(|(index, _)| *index);
        let keys: Vec<u64> = drawn.filter_map(|index| self.known_key(index)).collect();
        self.hung.retain(|(key, _)| keys.contains(key));
    }

    /// Where the card being written is held, if it is.
    pub fn held(&self) -> Option<(usize, Stand)> {
        self.held.filter(|(index, _)| self.draft_is(*index))
    }

    /// Starts writing annotation `index`'s note, its card open: the draft
    /// starts from the note's text. A draft on another note is written
    /// first, which may take a spot away: `index` as it is after that, or
    /// `None` if it was the one taken.
    pub fn write(&mut self, index: usize, annotations: &mut Annotations) -> Option<usize> {
        let mut index = index;
        if self.draft_on() != Some(index) {
            let before = annotations.items().len();
            let other = self.draft_on();
            self.commit(annotations);
            if annotations.items().len() < before
                && let Some(gone) = other
            {
                if gone == index {
                    return None;
                }
                if gone < index {
                    index -= 1;
                }
            }
            let text = annotations
                .get(index)?
                .note
                .as_ref()
                .map(|n| n.text.clone())
                .unwrap_or_default();
            self.draft = Some(Draft::new(DraftTarget::Note(index), text));
        }
        if !self.open.contains(&index) {
            self.open.push(index);
        }
        if self.peek == Some(index) {
            self.peek = None;
        }
        Some(index)
    }

    /// Starts a new note at `at`, its card open and its field to take
    /// focus; a draft on another note is written first. Its quote is asked for
    /// now: the text can change while it is written.
    pub fn write_new(&mut self, at: Location, annotations: &mut Annotations) {
        self.commit(annotations);
        self.added = true;
        self.draft = Some(Draft::new(DraftTarget::NewSpot(at), String::new()));
        self.focus = Some(NEW);
    }

    /// Opens `index`'s card, or closes it when open.
    pub fn toggle(&mut self, index: usize, annotations: &mut Annotations) {
        if self.open.contains(&index) {
            self.close(index, annotations);
        } else {
            self.closed_at = None;
            self.open.push(index);
            if self.peek == Some(index) {
                self.peek = None;
            }
        }
    }

    /// Whether the spot of an icon under the pointer, that of the notes
    /// `spot`, may be peeked at: not where a click just closed the last card.
    /// Asked for each frame, with no notes where there is no icon.
    pub fn may_peek(&mut self, spot: &[usize]) -> bool {
        let Some(closed) = &mut self.closed_at else {
            return true;
        };
        if closed.is_empty() {
            closed.extend(spot);
        }
        if spot.iter().any(|i| closed.contains(i)) {
            return false;
        }
        self.closed_at = None;
        true
    }

    /// Opens the first of `spot`, the notes under one icon; or, with one of
    /// them open, closes that and opens the one after it, if there is one. If
    /// not, none is peeked at until the pointer has left the icon.
    pub fn step(&mut self, spot: &[usize], annotations: &mut Annotations) {
        let Some(at) = spot.iter().position(|i| self.open.contains(i)) else {
            if let Some(&first) = spot.first() {
                self.toggle(first, annotations);
            }
            return;
        };
        let closing = spot[at];
        let before = annotations.items().len();
        if at + 1 == spot.len() {
            // Before closing, which may take the note away.
            self.closed_at = Some(spot.to_vec());
        }
        self.close(closing, annotations);
        let Some(&next) = spot.get(at + 1) else {
            return;
        };
        // Emptied, the closed one was taken away, and those after it moved.
        let gone = annotations.items().len() < before;
        let next = if gone && next > closing {
            next - 1
        } else {
            next
        };
        if !self.open.contains(&next) {
            self.toggle(next, annotations);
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
        let spot = draft.spot();
        match draft.target {
            DraftTarget::Note(index) => {
                let before = annotations.items().len();
                let changed = annotations.set_note_text(index, &draft.text);
                if annotations.items().len() < before {
                    self.removed(index);
                    self.gone.push(index);
                }
                changed
            }
            DraftTarget::NewSpot(_) => {
                let Some(spot) = spot.filter(|_| !draft.text.is_empty()) else {
                    return false;
                };
                let added = annotations.add(Annotation {
                    colour: draft.colour,
                    note: Some(Note::new(draft.text)),
                    ..spot
                });
                self.added |= added.is_some();
                added.is_some()
            }
        }
    }

    /// Forgets annotation `index`, which was removed: the indices after
    /// it move down one.
    pub fn removed(&mut self, index: usize) {
        let shift = |i: usize| (i != index).then(|| if i > index { i - 1 } else { i });
        self.peek = self.peek.and_then(shift);
        if let Some(closed) = &mut self.closed_at {
            *closed = closed.iter().filter_map(|&i| shift(i)).collect();
        }
        self.open = self.open.iter().filter_map(|&i| shift(i)).collect();
        self.hidden = self.hidden.iter().filter_map(|&i| shift(i)).collect();
        self.pinned = self.pinned.and_then(|(i, at)| shift(i).map(|i| (i, at)));
        self.held = self.held.and_then(|(i, stand)| {
            let i = if i == NEW { Some(NEW) } else { shift(i) };
            i.map(|i| (i, stand))
        });
        self.pressed = self
            .pressed
            .and_then(|i| if i == NEW { Some(NEW) } else { shift(i) });
        self.focus = self
            .focus
            .and_then(|i| if i == NEW { Some(NEW) } else { shift(i) });
        self.controls = std::mem::take(&mut self.controls)
            .into_iter()
            .filter_map(|(i, c)| {
                let i = if i == NEW { Some(NEW) } else { shift(i) };
                i.map(|i| (i, c))
            })
            .collect();
        self.keys = self
            .keys
            .iter()
            .filter_map(|&(i, key)| shift(i).map(|i| (i, key)))
            .collect();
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
    /// The draft must have been written first. Keys go on from where they
    /// were, so no new card takes an old one's widgets.
    pub fn reset(&mut self) {
        let next_key = self.next_key;
        *self = Self {
            next_key,
            ..Self::default()
        };
    }
}

/// How tall a card `width` wide is drawn for `text` when it fits its
/// text: its frame, header and text, at least two rows, at most the
/// default height. Measured as the window lays the card out.
pub fn card_height(ctx: &egui::Context, text: &str, width: f32, with_auto: bool) -> f32 {
    let rows = if header_fits(ctx, width, with_auto) {
        1.0
    } else {
        2.0
    };
    // Resolved before the fonts are borrowed: nested locks deadlock.
    let style = ctx.global_style();
    let spacing = &style.spacing;
    let frame = spacing.menu_margin.sum() + Vec2::splat(4.0);
    let font = egui::TextStyle::Body.resolve(&style);
    let button_font = egui::TextStyle::Button.resolve(&style);
    // The text field's own margin, and a little slack.
    let wrap = (width - frame.x - 8.0).max(1.0);
    let (body, row, label) = ctx.fonts_mut(|f| {
        let galley = f.layout(text.to_owned(), font.clone(), Color32::WHITE, wrap);
        (
            galley.size().y,
            f.row_height(&font),
            f.row_height(&button_font),
        )
    });
    // The header's buttons, sized as egui sizes a button, or its swatches.
    let button = (label + 2.0 * spacing.button_padding.y).max(spacing.interact_size.y);
    let header = rows * (button.max(18.0) + spacing.item_spacing.y);
    let text = body.max(2.0 * row) + 8.0;
    (frame.y + header + text).clamp(CARD_MIN.y, CARD_SIZE.y)
}

/// The least height of a card `width` wide that the layout places: room for
/// its header, in one row or two, and two rows of text.
pub fn card_least_height(ctx: &egui::Context, width: f32, with_auto: bool) -> f32 {
    card_height(ctx, "", width, with_auto)
}

/// How much of [`card_least_height`] the two lines take.
pub fn two_lines(ctx: &egui::Context) -> f32 {
    let style = ctx.global_style();
    2.0 * ctx.fonts_mut(|f| f.row_height(&egui::TextStyle::Body.resolve(&style)))
}

/// Whether a card `width` wide has room for its colours and its buttons
/// (×, Delete, and A `with_auto`) on one row; if not, the buttons go on a
/// second row, so that none lies over a colour.
pub fn header_fits(ctx: &egui::Context, width: f32, with_auto: bool) -> bool {
    header_swatches(ctx) + header_buttons(ctx, with_auto) <= header_inner(ctx, width)
}

/// How wide a card is before the reader resizes it: the default, or
/// wider where the interface's text leaves its colours and buttons no
/// room on one row there.
pub fn card_width(ctx: &egui::Context) -> f32 {
    let one_row = header_swatches(ctx) + header_buttons(ctx, true);
    // On whole points, as egui puts a card: one kept at the view's edge
    // stays inside it.
    CARD_SIZE.x.max((one_row + header_frame(ctx)).ceil())
}

/// The smallest a card is resized to: `CARD_MIN`, or wider where the
/// interface's text needs it for its buttons on a row of their own.
pub fn card_min(ctx: &egui::Context) -> Vec2 {
    let gap = ctx.global_style().spacing.item_spacing.x;
    // The last button has no gap after it.
    let buttons = header_buttons(ctx, true) - gap;
    vec2(
        CARD_MIN.x.max((buttons + header_frame(ctx)).ceil()),
        CARD_MIN.y,
    )
}

/// The margins of `view`, whose least room is the layout's, or more where
/// the interface's text needs it for × and Delete, the buttons of a card
/// there, on a row of their own.
pub fn margins(ctx: &egui::Context, view: Rect) -> Margins {
    let gap = ctx.global_style().spacing.item_spacing.x;
    let buttons = header_buttons(ctx, false) - gap;
    Margins {
        view_x: (view.min.x, view.max.x),
        least: MARGIN_MIN.max((buttons + header_frame(ctx)).ceil()),
    }
}

/// The width of the colours, with the gaps between and after them.
fn header_swatches(ctx: &egui::Context) -> f32 {
    let gap = ctx.global_style().spacing.item_spacing.x;
    5.0 * 18.0 + 5.0 * gap - gap
}

/// The width of the buttons (×, Delete, and A `with_auto`), each with a
/// gap before the next.
fn header_buttons(ctx: &egui::Context, with_auto: bool) -> f32 {
    // Resolved before the fonts are borrowed: nested locks deadlock.
    let style = ctx.global_style();
    let spacing = &style.spacing;
    let font = egui::TextStyle::Button.resolve(&style);
    let labels: &[&str] = if with_auto {
        &["×", "Delete", "A"]
    } else {
        &["×", "Delete"]
    };
    let texts: Vec<f32> = ctx.fonts_mut(|f| {
        labels
            .iter()
            .map(|l| {
                f.layout_no_wrap((*l).to_owned(), font.clone(), Color32::WHITE)
                    .size()
                    .x
            })
            .collect()
    });
    let gap = spacing.item_spacing.x;
    // Sized as egui sizes a button: its text padded, at least the width
    // of anything one interacts with.
    texts
        .iter()
        .map(|t| (t + 2.0 * spacing.button_padding.x).max(spacing.interact_size.x) + gap)
        .sum()
}

/// What a card's frame takes of its width: the frame's margin and a
/// coloured stroke, and a little slack.
fn header_frame(ctx: &egui::Context) -> f32 {
    ctx.global_style().spacing.menu_margin.sum().x + 4.0 + 4.0
}

/// The width inside a card `width` wide that its header has.
fn header_inner(ctx: &egui::Context, width: f32) -> f32 {
    width - header_frame(ctx)
}

/// Where a card of `size` hangs from the icon at `icon`: off it, so that a
/// click on the icon hits no button of the card. It is lower than `size` where
/// `view` has no room for all of it, but no lower than `least`, the height of
/// its header and two lines, of which `lines` are the lines. It stays on the
/// side it was on `last`, or it would jump as it is typed in; once the icon or
/// the view has moved it goes back below if all of it has room there.
pub fn hang(
    icon: Rect,
    size: Vec2,
    least: f32,
    lines: f32,
    last: Option<Hung>,
    view: Rect,
) -> (Hung, Rect) {
    let top = (icon.max.y + CARD_GAP).max(view.min.y);
    let bottom = (icon.min.y - CARD_GAP).min(view.max.y);
    let room = |side: Side| match side {
        Side::Below => view.max.y - top,
        Side::Above => bottom - view.min.y,
        Side::Over | Side::Moved => 0.0,
    };
    let either = [Side::Below, Side::Above];
    let still = last.is_some_and(|last| last.is_at(icon, view));
    let roomier = if room(Side::Below) >= room(Side::Above) {
        Side::Below
    } else {
        Side::Above
    };
    let side = (last.map(|last| last.side))
        .filter(|_| still || room(Side::Below) < size.y)
        .filter(|&side| room(side) >= least)
        .or_else(|| either.into_iter().find(|&side| room(side) >= size.y))
        .or_else(|| Some(roomier).filter(|&side| room(side) >= least))
        .unwrap_or(Side::Over);
    let (y, height) = match side {
        Side::Below => (top, size.y.min(room(side))),
        Side::Above => {
            let height = size.y.min(room(side));
            (bottom - height, height)
        }
        Side::Over if bottom - view.min.y >= least - lines => {
            (view.min.y, size.y.min(view.height()).max(least))
        }
        // Cut off by the bottom of the view rather than over the icon.
        Side::Over | Side::Moved => (top, least),
    };
    let x = (icon.min.x.min(view.max.x - size.x)).max(view.min.x);
    let hung = Hung { side, icon, view };
    (hung, Rect::from_min_size(pos2(x, y), vec2(size.x, height)))
}

/// A card that belongs to an icon, and is placed by it.
#[derive(Clone, Copy, Debug)]
pub struct ByIcon {
    pub icon: Rect,
    /// Its size where there is room for all of it.
    pub size: Vec2,
    /// The height of its header and two lines, the least it gets.
    pub least: f32,
    /// How much of `least` the two lines take.
    pub lines: f32,
    /// From the icon's corner to the card's, once the reader has moved it.
    pub offset: Option<Vec2>,
    /// Whether it only shows while the pointer is near.
    pub peek: bool,
}

impl ByIcon {
    /// Where the card goes in `view`, having been placed as `last` says:
    /// where the reader moved it, or [hanging](hang) from its icon. One that
    /// was moved hangs too while the edge of the view would push it over its
    /// icon, as far to the side as it was moved; and while it is peeked at
    /// where the reader put it over the icon, until the pages move.
    pub fn place(&self, last: Option<Hung>, view: Rect) -> (Hung, Rect) {
        let Self { icon, size, .. } = *self;
        let hang = |last| hang(icon, size, self.least, self.lines, last, view);
        let Some(offset) = self.offset else {
            return hang(last.filter(|last| last.side != Side::Moved));
        };
        let own = Rect::from_min_size(icon.min + offset, size);
        let fits = vec2(size.x, size.y.min(view.height()).max(self.least));
        let kept = card_rect(icon, fits, Some(offset), view);
        let header = |card: Rect| {
            let height = self.least - self.lines;
            Rect::from_min_size(card.min, vec2(size.x, height)).intersects(icon)
        };
        let pushed = kept.intersects(icon)
            && (self.peek || !own.intersects(icon) || header(kept) && kept.min != own.min);
        let stays = last.is_some_and(|last| last.side != Side::Moved && last.is_at(icon, view));
        if !pushed && !stays {
            let side = Side::Moved;
            return (Hung { side, icon, view }, kept);
        }
        // Pushed from the side it was moved to, it stays there if it can.
        let last = last.map(|last| match last.side {
            Side::Moved if own.center().y >= icon.center().y => Hung {
                side: Side::Below,
                ..last
            },
            Side::Moved => Hung {
                side: Side::Above,
                ..last
            },
            _ => last,
        });
        let (hung, card) = hang(last);
        let min = pos2(kept.min.x, card.min.y);
        (hung, Rect::from_min_size(min, card.size()))
    }

    /// Where the card would be on the side it is on, `view` being endless up
    /// and down.
    pub fn unbounded(&self, side: Option<Side>, view: Rect) -> Rect {
        let aside = self.offset.map_or(0.0, |offset| offset.x);
        let offset = match side {
            Some(Side::Above) => Some(vec2(aside, -CARD_GAP - self.size.y)),
            Some(Side::Below | Side::Over) => Some(vec2(aside, self.icon.height() + CARD_GAP)),
            Some(Side::Moved) | None => self.offset,
        };
        let endless = Rect::from_x_y_ranges(view.x_range(), f32::NEG_INFINITY..=f32::INFINITY);
        card_rect(self.icon, self.size, offset, endless)
    }
}

/// Where a card of `size` goes for an icon at `icon`: below it, or at `offset`
/// from its corner once moved; kept inside `view`, over the icon if need be.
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

    /// A context whose buttons use `size`-point text: 11 is what the
    /// test theme gives on macOS, 14.67 what it gives on Linux.
    fn button_text(size: f32) -> egui::Context {
        let ctx = egui::Context::default();
        crate::theme::Theme::preset("adwaita")
            .expect("the bundled preset")
            .install(&ctx);
        let mut style = (*ctx.global_style()).clone();
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(size));
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(size));
        ctx.set_global_style(style);
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        ctx
    }

    #[test]
    fn a_default_card_has_its_buttons_beside_its_colours_at_any_text_size() {
        for size in [11.0, 14.67, 20.0] {
            let ctx = button_text(size);
            let width = card_width(&ctx);
            assert!(width >= CARD_SIZE.x, "{size}: {width}");
            assert!(header_fits(&ctx, width, true), "{size}: {width}");
            // On whole points, as egui puts the card: kept in view.
            assert_eq!(width.fract(), 0.0, "{size}: {width}");
        }
    }

    #[test]
    fn the_default_card_width_is_kept_where_the_header_fits_in_it() {
        assert_eq!(card_width(&button_text(11.0)), CARD_SIZE.x);
    }

    #[test]
    fn the_narrowest_card_holds_its_buttons_at_any_text_size() {
        for size in [11.0, 14.67, 20.0] {
            let ctx = button_text(size);
            let min = card_min(&ctx);
            assert!(
                min.x >= CARD_MIN.x && min.y == CARD_MIN.y,
                "{size}: {min:?}"
            );
            let spacing = ctx.global_style().spacing.clone();
            let buttons = header_buttons(&ctx, true) - spacing.item_spacing.x;
            let inner = min.x - spacing.menu_margin.sum().x - 4.0 - 4.0;
            assert!(buttons <= inner, "{size}: {buttons} in {inner}");
            assert_eq!(min.x.fract(), 0.0, "{size}: {min:?}");
        }
    }

    #[test]
    fn the_narrowest_card_is_the_least_where_its_buttons_fit_in_it() {
        assert_eq!(card_min(&button_text(11.0)), CARD_MIN);
    }

    fn view() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))
    }

    #[test]
    fn a_card_hangs_below_its_icon() {
        let icon = Rect::from_min_size(pos2(100.0, 100.0), vec2(ICON_SIZE, ICON_SIZE));
        let card = card_rect(icon, CARD_SIZE, None, view());
        assert_eq!(card.min, pos2(100.0, 100.0 + ICON_SIZE + CARD_GAP));
        assert_eq!(card.size(), CARD_SIZE);
    }

    #[test]
    fn a_moved_card_keeps_its_offset() {
        let icon = Rect::from_min_size(pos2(100.0, 100.0), vec2(ICON_SIZE, ICON_SIZE));
        let card = card_rect(icon, CARD_SIZE, Some(vec2(40.0, -30.0)), view());
        assert_eq!(card.min, pos2(140.0, 70.0));
    }

    const LEAST: f32 = 80.0;
    const LINES: f32 = 30.0;

    fn icon_at(x: f32, y: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), Vec2::splat(ICON_SIZE))
    }

    fn hung(y: f32, height: f32, last: Option<Side>, view: Rect) -> (Side, Rect) {
        let icon = icon_at(100.0, y);
        let last = last.map(|side| Hung { side, icon, view });
        let size = vec2(330.0, height);
        let (hung, card) = hang(icon, size, LEAST, LINES, last, view);
        (hung.side, card)
    }

    #[test]
    fn a_card_above_its_icon_goes_below_once_that_moves_to_where_it_has_room() {
        let size = vec2(330.0, 150.0);
        let at = |y: f32, last| hang(icon_at(100.0, y), size, LEAST, LINES, last, view()).0;
        let above = at(500.0, None);
        assert_eq!(above.side, Side::Above);
        assert_eq!(at(450.0, Some(above)).side, Side::Above);
        assert_eq!(at(400.0, Some(above)).side, Side::Below);
    }

    #[test]
    fn a_card_hangs_above_its_icon_where_there_is_no_room_below() {
        for height in [80.0, 150.0, 200.0] {
            // Below as long as all of it has room there.
            let lowest = 600.0 - height - CARD_GAP - ICON_SIZE;
            let (side, card) = hung(lowest, height, None, view());
            assert_eq!((side, card.max.y), (Side::Below, 600.0));
            let (side, card) = hung(lowest + 1.0, height, None, view());
            assert_eq!(side, Side::Above);
            assert_eq!(card.max.y, lowest + 1.0 - CARD_GAP);
            assert_eq!(card.size(), vec2(330.0, height));
        }
    }

    #[test]
    fn a_card_too_high_for_either_side_is_as_high_as_the_roomier_one() {
        let (side, card) = hung(300.0, 700.0, None, view());
        assert_eq!((side, card.min.y, card.max.y), (Side::Above, 0.0, 296.0));
        let (side, card) = hung(200.0, 700.0, None, view());
        assert_eq!((side, card.min.y, card.max.y), (Side::Below, 226.0, 600.0));
    }

    #[test]
    fn a_growing_card_stays_on_its_side() {
        for (last, y) in [(Side::Below, 490.0), (Side::Above, 90.0)] {
            for height in [80.0, 120.0, 200.0] {
                let (side, card) = hung(y, height, Some(last), view());
                assert_eq!(side, last);
                assert!(view().contains_rect(card), "{card:?}");
                assert!(!card.intersects(icon_at(100.0, y)), "{card:?}");
            }
        }
        // Until it has no room there for two lines.
        assert_eq!(hung(510.0, 200.0, Some(Side::Below), view()).0, Side::Above);
        assert_eq!(hung(80.0, 200.0, Some(Side::Above), view()).0, Side::Below);
    }

    #[test]
    fn a_card_in_a_low_view_has_only_text_over_its_icon() {
        let low = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 150.0));
        for y in 0..128 {
            let icon = icon_at(100.0, y as f32);
            let (_, card) = hung(icon.min.y, 100.0, None, low);
            let header = Rect::from_min_size(card.min, vec2(330.0, LEAST - LINES));
            assert!(!header.intersects(icon), "{card:?} on {icon:?}");
            assert!(low.contains_rect(header), "{card:?}");
        }
    }

    #[test]
    fn a_card_whose_icon_is_out_of_view_hangs_in_it() {
        for y in [-500.0, -30.0, 610.0, 2000.0] {
            for last in [None, Some(Side::Below), Some(Side::Above)] {
                let (_, card) = hung(y, 200.0, last, view());
                assert!(view().contains_rect(card), "{y}, {last:?}: {card:?}");
            }
        }
        for x in [-500.0, 780.0, 2000.0] {
            let size = vec2(330.0, 200.0);
            let (_, card) = hang(icon_at(x, 100.0), size, LEAST, LINES, None, view());
            assert!(view().contains_rect(card), "{x}: {card:?}");
        }
    }

    fn moved(y: f32, offset: Vec2, peek: bool, last: Option<Hung>) -> (Hung, Rect) {
        let card = ByIcon {
            icon: icon_at(300.0, y),
            size: vec2(330.0, 150.0),
            least: LEAST,
            lines: LINES,
            offset: Some(offset),
            peek,
        };
        card.place(last, view())
    }

    #[test]
    fn a_moved_card_is_where_the_reader_put_it() {
        // Also over its icon, once it isn't only peeked at.
        for offset in [vec2(40.0, -30.0), vec2(-200.0, 60.0), vec2(-250.0, -10.0)] {
            let (hung, card) = moved(200.0, offset, false, None);
            assert_eq!(hung.side, Side::Moved);
            assert_eq!(card.min, pos2(300.0, 200.0) + offset);
        }
        let (hung, card) = moved(200.0, vec2(-250.0, -10.0), true, None);
        assert_eq!(hung.side, Side::Below);
        assert_eq!(card.min.x, 50.0);
    }

    #[test]
    fn a_moved_card_is_pushed_off_its_icon_up_or_down() {
        for (offset, ys) in [
            (vec2(-200.0, 40.0), 0..578),
            (vec2(-200.0, -160.0), 0..578),
            // Its text over the icon, and never its header.
            (vec2(-200.0, -120.0), 0..578),
        ] {
            let mut last = None;
            for y in ys.clone().chain(ys.rev()) {
                let (hung, card) = moved(y as f32, offset, false, last);
                last = Some(hung);
                let header = Rect::from_min_size(card.min, vec2(330.0, LEAST - LINES));
                assert!(
                    !header.intersects(icon_at(300.0, y as f32)),
                    "{y}: {card:?}"
                );
                assert!(view().contains_rect(card), "{y}: {card:?}");
                assert_eq!(card.min.x, 100.0, "{y}");
            }
        }
    }

    /// The reader put its header on the icon, with no button there.
    #[test]
    fn a_moved_card_is_pushed_by_the_edge_off_the_icon_it_was_on() {
        for offset in [vec2(-310.0, -10.0), vec2(-310.0, 5.0)] {
            let (hung, card) = moved(200.0, offset, false, None);
            assert_eq!((hung.side, card.min.x), (Side::Below, 0.0));
            assert!(!card.intersects(icon_at(300.0, 200.0)), "{card:?}");
        }
    }

    #[test]
    fn a_moved_card_larger_than_the_view_is_as_high_as_that() {
        let card = ByIcon {
            icon: icon_at(100.0, 200.0),
            size: vec2(330.0, 900.0),
            least: LEAST,
            lines: LINES,
            offset: Some(vec2(60.0, 0.0)),
            peek: false,
        };
        let (_, card) = card.place(None, view());
        assert_eq!((card.min.y, card.max.y), (0.0, 600.0));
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
                colour: None,
                ..Draft::new(DraftTarget::Note(3), "x".into())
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
                colour: None,
                ..Draft::new(DraftTarget::Note(1), String::new())
            }),
            ..Cards::default()
        };
        assert!(cards.commit(&mut list));
        assert_eq!(list.items().len(), 2);
        assert_eq!(cards.open, vec![1]);
    }

    /// A click on the icon of several notes goes on from the open one to the
    /// next of them, also when the open one was emptied and is taken away.
    #[test]
    fn a_step_opens_the_next_note_after_an_emptied_one() {
        let text =
            |list: &Annotations, i: usize| list.items()[i].note.as_ref().unwrap().text.clone();
        // The notes under the icon, the open one, what is written in it, and
        // the one that opens. Each note's text is where it was in the list.
        for (spot, open, written, next) in [
            ([1, 3], 1, "", "3"),
            ([1, 3], 1, "more", "3"),
            ([1, 2], 1, "", "2"),
            // One before it in the list doesn't move.
            ([3, 1], 3, "", "1"),
            ([3, 1], 3, "more", "1"),
        ] {
            let mut list = list_of(5);
            let mut cards = Cards {
                open: vec![open],
                draft: Some(Draft {
                    colour: None,
                    ..Draft::new(DraftTarget::Note(open), written.into())
                }),
                ..Cards::default()
            };
            cards.step(&spot, &mut list);
            assert_eq!(list.items().len(), if written.is_empty() { 4 } else { 5 });
            let opened: Vec<_> = cards.open.iter().map(|&i| text(&list, i)).collect();
            assert_eq!(opened, [next], "from {open} of {spot:?}, {written:?}");
        }
    }

    #[test]
    fn an_empty_new_spot_leaves_nothing() {
        let mut list = list_of(0);
        let mut cards = Cards {
            draft: Some(Draft {
                colour: None,
                ..Draft::new(
                    DraftTarget::NewSpot(Location { part: 0, char: 3 }),
                    String::new(),
                )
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
                colour: None,
                ..Draft::new(DraftTarget::Note(1), "being written".into())
            }),
            ..Cards::default()
        };
        // From the items alone: the undo history isn't copied for a save.
        let kept = cards.written(&list);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].note.as_ref().unwrap().text, "0");
        assert_eq!(kept[1].note.as_ref().unwrap().text, "being written");
        assert_eq!(list.items()[1].note.as_ref().unwrap().text, "1");
    }

    /// Fitted, a page has its scale, and the bars that it needs, frames after
    /// it is in the middle of the view.
    #[test]
    fn bars_that_follow_the_readers_own_move_are_no_other_layout() {
        let room = Rect::from_min_size(pos2(0.0, 50.0), vec2(700.0, 700.0));
        let less = Rect::from_min_size(room.min, vec2(683.0, 700.0));
        let first = Arranged {
            area: room,
            view: room,
            zoom: noido_core::ZoomMode::FitPage,
            scale: None,
            mode: noido_core::ViewMode {
                dual: false,
                continuous: true,
            },
            odd_left: false,
            gapless: false,
            reshaped: 0,
            all_shown: false,
            page: Some(0),
        };
        let with_bars = Arranged {
            view: less,
            ..first
        };
        // Whatever comes frames after another layout belongs to it.
        let wider = Arranged {
            area: less,
            ..with_bars
        };
        let mut cards = Cards::default();
        assert!(!cards.rearranged(first), "the first frame");
        assert!(cards.rearranged(with_bars));
        assert!(cards.rearranged(first));
        assert!(cards.rearranged(wider));
        assert!(cards.rearranged(Arranged {
            view: room,
            ..wider
        }));
        let next = |arranged: Arranged| Arranged {
            page: Some(1),
            ..arranged
        };
        for between in 0..2 {
            let mut cards = Cards::default();
            cards.rearranged(first);
            for _ in 0..between {
                assert!(!cards.rearranged(next(first)));
            }
            assert!(!cards.rearranged(next(with_bars)), "{between}");
            // As soon as there is another layout, they are that one's again.
            assert!(cards.rearranged(next(wider)));
            assert!(cards.rearranged(next(Arranged {
                view: room,
                ..wider
            })));
        }
    }
}
