//! The note cards on the pages: where they go, and what happens in them.

use eframe::egui::{self, Rect, Sense, Stroke, Vec2, WidgetInfo, pos2, vec2};
use noido_core::note_layout::Margins;
use noido_core::note_place::{self, Hung, Stand};
use noido_core::{Annotation, AnnotationId, HighlightColour, LocationMap, View};
use noido_session::{DraftTarget, Session};

use crate::app::ScrollState;
use crate::notes::{self, CardId};
use crate::select;

/// What the note cards work on, borrowed from the app for one call.
pub struct NoteCards<'a> {
    pub cards: &'a mut notes::Cards,
    pub session: &'a mut Session,
    /// The note icons drawn this frame, in drawing order.
    pub note_icons: &'a mut Vec<(CardId, Rect)>,
    /// The page of each of `note_icons`, in the same order.
    pub note_icon_pages: &'a mut Vec<usize>,
    /// The pages drawn this frame, on screen, and whether each is the left
    /// page of a spread.
    pub drawn_pages: &'a [(usize, Rect, bool)],
    /// The scroll content on screen this frame.
    pub content: Rect,
    pub view: &'a View,
    /// How many times pages were turned or scaled, or fitted again.
    pub reshaped: usize,
    pub last_scroll: Option<ScrollState>,
    pub locations: &'a LocationMap,
    /// The Show notes setting.
    pub show_notes: bool,
    /// Whether a page such as the settings covers the document.
    pub page_open: bool,
}

impl NoteCards<'_> {
    /// The note whose icon is at `pos`; the newest of several.
    fn note_at(&self, pos: egui::Pos2) -> Option<CardId> {
        notes::note_at(self.note_icons, pos)
    }

    /// Keeps the card being written on the screen where it is, for as long as
    /// its icon has no place there: egui takes the focus from a field that
    /// one frame doesn't draw, and the next key is then a shortcut. For
    /// before the text of the pages goes, or the notes get new places, and for
    /// a frame that has the pages laid out another way. One
    /// that nobody writes in has no focus to lose: held, it would stay for
    /// good, as nothing closes it then.
    pub fn hold_card(&mut self, ctx: &egui::Context) {
        let drawn = |cards: &notes::Cards, id: CardId| {
            let mut controls = cards.controls.iter();
            controls.find(|(i, _)| *i == id).map(|(_, c)| *c)
        };
        if let Some(id) = self.begun(ctx) {
            let card = CardId::Note(id);
            self.cards.pin(card);
            let stand = drawn(self.cards, card).map(|c| c.stand);
            self.cards.write(id, self.session);
            self.cards.held = stand.map(|stand| (card, stand));
            return;
        }
        if self.cards.held(self.session).is_some() {
            return;
        }
        self.cards.held = notes::draft_card(self.session).and_then(|id| {
            let to_focus = self.cards.focus == Some(id);
            let stand = match drawn(self.cards, id) {
                Some(card) => (card.focused || to_focus).then_some(card.stand),
                // To be drawn first in this frame, with the focus.
                None => to_focus.then(|| self.first_stand(id)).flatten(),
            };
            Some((id, stand?))
        });
    }

    /// The card whose field got the focus in the last frame: its draft is to
    /// start in this one.
    fn begun(&self, ctx: &egui::Context) -> Option<AnnotationId> {
        let begun = self.cards.controls.iter().map(|(id, _)| *id).find(|&id| {
            !notes::draft_is(self.session, id) && ctx.memory(|m| m.has_focus(notes::field_id(id)))
        });
        begun.and_then(CardId::note)
    }

    /// Where the note of the held card is in the document, and whether its
    /// text is gone.
    pub fn held_at(&self) -> Option<(noido_core::Location, bool)> {
        let (id, _) = self.cards.held(self.session)?;
        let note = match id {
            CardId::New => self.session.draft()?.spot()?,
            CardId::Note(id) => self.session.annotations().get(id)?.clone(),
        };
        Some((note.span().1, note.orphaned))
    }

    /// The annotation that `id`'s card is for; `None` for a note being made.
    fn noted(&self, id: CardId) -> Option<&Annotation> {
        self.session.annotations().get(id.note()?)
    }

    /// Where the card of `id` hangs when it is first drawn: from its icon
    /// on the pages as they are, or in the middle of the view.
    fn first_stand(&self, id: CardId) -> Option<notes::Stand> {
        let last = self.last_scroll?;
        let on_page = || {
            let item = self.noted(id)?;
            let page = item.caret(self.locations)?.page;
            let marks = self.session.marks_on(page).ok()?;
            let at = (marks.iter().find(|mark| Some(mark.id) == id.note()))?.icon?;
            let (x, y) = self.view.layout().content_point(noido_core::DocPoint {
                page,
                x: at.x,
                y: at.y,
            })?;
            let min = last.inner.min - last.offset + vec2(x, y);
            let height = at.height * self.view.scale();
            Some(notes::icon_rect(Rect::from_min_size(
                min,
                vec2(0.0, height),
            )))
        };
        let icon = on_page().unwrap_or(Rect::from_center_size(last.inner.center(), Vec2::ZERO));
        Some(notes::Stand {
            icon,
            place: None,
            in_margin: false,
        })
    }

    /// Where a card held at `stand` is drawn, if the layout had placed it:
    /// as high as its text needs by now, and where it can be written in.
    fn held_place(&self, ctx: &egui::Context, stand: notes::Stand, view: Rect) -> Option<Rect> {
        let place = stand.place?;
        let draft = self.session.draft()?;
        let note = notes::draft_card(self.session)
            .and_then(|id| self.noted(id))
            .and_then(|annotation| annotation.note.as_ref());
        let given = note.and_then(|note| note.size);
        let width = given
            .filter(|_| !stand.in_margin)
            .map_or(place.width(), |[width, _]| {
                width.max(notes::card_min(ctx).x)
            });
        let with_auto = !stand.in_margin;
        let height = match given {
            Some([_, height]) => height.max(notes::card_least_height(ctx, width, with_auto)),
            None => notes::card_height(ctx, &draft.text, width, with_auto),
        };
        let place = Rect::from_min_size(place.min, vec2(width, height));
        Some(self.held_in_reach(ctx, (place, stand.in_margin), view))
    }

    /// Where a card that the layout has at `place`, and in a margin or not,
    /// goes to be written in without regard to its icon.
    fn held_in_reach(
        &self,
        ctx: &egui::Context,
        (place, in_margin): (Rect, bool),
        view: Rect,
    ) -> Rect {
        let at = notes::area(place);
        let card = self.card_by(ctx, None, place, place.size(), !in_margin);
        let (_, area) = card.place(Stand::Held { at }, None, &notes::area(view));
        notes::rect(area)
    }

    /// Where the card of `id`, that the layout has at `place`, and in a
    /// margin or not, goes to be written in.
    fn written_place(
        &self,
        ctx: &egui::Context,
        id: CardId,
        (place, in_margin): (Rect, bool),
        icon: Rect,
        view: Rect,
    ) -> Rect {
        // The one of a new note hangs from its icon beside a margin too.
        let in_margin = in_margin && id != CardId::New;
        let at = notes::area(place);
        let with_auto = id != CardId::New && !in_margin;
        let card = self.card_by(ctx, Some(id), icon, place.size(), with_auto);
        let stand = Stand::Written { at, in_margin };
        notes::rect(card.place(stand, None, &notes::area(view)).1)
    }

    /// Moves the card being written to where it can be written in, if it got
    /// lower as its text did and shows too little for that now. It is pinned
    /// there, so it scrolls with its page. Says whether it was moved.
    fn pin_shrunk(
        &mut self,
        ctx: &egui::Context,
        places: &[(CardId, Rect, bool)],
        view: Rect,
    ) -> bool {
        let Some(id) = notes::draft_card(self.session) else {
            return false;
        };
        let place = places.iter().find(|(i, ..)| *i == id);
        let icon = self.note_icons.iter().find(|(i, _)| *i == id);
        let drawn = self.cards.controls.iter().find(|(i, _)| *i == id);
        let before = drawn.and_then(|(_, c)| c.stand.place);
        let (Some(&(_, place, in_margin)), Some(&(_, icon)), Some(before)) = (place, icon, before)
        else {
            return false;
        };
        // As it would be at its height until now: what the reader has scrolled
        // away stays away.
        let as_before = Rect::from_min_size(place.min, before.size());
        // Lower by more than rounding makes it.
        if place.height() > before.height() - 0.5 || !view.intersects(as_before) {
            return false;
        }
        let place = (place, in_margin);
        if self.held_in_reach(ctx, place, view).min.y == place.0.min.y {
            return false;
        }
        let to = self.written_place(ctx, id, place, icon, view);
        self.cards.pinned = Some((id, to.min - icon.min));
        true
    }

    /// Whether `id`'s icon is drawn, and its card, where `places` has it,
    /// can be written in there.
    fn has_place(
        &self,
        ctx: &egui::Context,
        id: CardId,
        places: &[(CardId, Rect, bool)],
        view: Rect,
    ) -> bool {
        let Some((_, icon)) = self.note_icons.iter().find(|(i, _)| *i == id) else {
            return false;
        };
        match places.iter().find(|(i, ..)| *i == id) {
            Some(&(_, place, in_margin)) => {
                let at = self.written_place(ctx, id, (place, in_margin), *icon, view);
                (at.min - place.min).abs().max_elem() < 0.5
            }
            // Hanging from it, all of the card is in view.
            None => view.intersects(*icon),
        }
    }

    /// Pins the card being written where it can be written in, nearest to
    /// where `places` has it: it goes with its icon from there. Says whether
    /// it was pinned.
    fn pin_writable(
        &mut self,
        ctx: &egui::Context,
        places: &[(CardId, Rect, bool)],
        view: Rect,
    ) -> bool {
        let Some(id) = notes::draft_card(self.session) else {
            return false;
        };
        let place = places.iter().find(|(i, ..)| *i == id);
        let icon = self.note_icons.iter().find(|(i, _)| *i == id);
        let (Some(&(_, place, in_margin)), Some(&(_, icon))) = (place, icon) else {
            return false;
        };
        let to = self.written_place(ctx, id, (place, in_margin), icon, view);
        self.cards.pinned = Some((id, to.min - icon.min));
        true
    }

    /// How the pages are laid out in `view`.
    fn arranged(&self, view: Rect) -> notes::Arranged {
        // Without the room that solid bars take from it.
        let area = self.last_scroll.map_or(view, |last| last.outer);
        let mode = self.view.mode();
        notes::Arranged {
            area,
            view,
            zoom: mode,
            scale: (mode == noido_core::ZoomMode::Custom).then_some(self.view.scale()),
            mode: self.view.view_mode(),
            odd_left: self.view.odd_left(),
            gapless: self.view.gapless(),
            reshaped: self.reshaped,
            page: self.view.centre_page(),
            all_shown: self.show_notes,
        }
    }

    /// Lets the press in a card's text select once the pointer has moved
    /// further than in a click.
    fn drag_once_moved(&mut self, ctx: &egui::Context) {
        let Some(field) = self.cards.still else {
            return;
        };
        let threshold = ctx.options(|o| o.input_options.max_click_dist);
        let (down, moved) = ctx.input(|i| {
            let ends = i.pointer.press_origin().zip(i.pointer.latest_pos());
            let by = ends.map_or(0.0, |(origin, at)| (at - origin).length());
            (i.pointer.primary_down(), by > threshold)
        });
        if down && moved {
            ctx.set_dragged_id(field);
        }
        if !down || moved {
            self.cards.still = None;
        }
    }

    /// The note cards: a click on an icon opens or closes its card,
    /// hovering one peeks at it; then each card shown, with its colours,
    /// Delete, close and text.
    pub fn show(&mut self, ctx: &egui::Context) {
        self.drag_once_moved(ctx);
        let before = self.session.annotations().items().len();
        let (pointer, released, origin, now) = ctx.input(|i| {
            (
                i.pointer.hover_pos(),
                i.pointer.primary_released(),
                i.pointer.press_origin(),
                i.time,
            )
        });
        if released && let Some(id) = self.cards.pressed.take() {
            let threshold = ctx.options(|o| o.input_options.max_click_dist);
            let click = match (origin, pointer) {
                (Some(origin), Some(at)) => (at - origin).length() <= threshold,
                _ => true,
            };
            if click && pointer.and_then(|at| self.note_at(at)) == Some(id) {
                match id {
                    CardId::New => self.new_icon_clicked(),
                    CardId::Note(id) => self.icon_clicked(id),
                }
                // A peek that has just come up over the icon can have a
                // button there, and would take the click too.
                self.cards.peek = None;
                // Its note went with the card if that was closed empty.
                self.settle_cards();
            }
        }
        // Peeking: the icon under the pointer, kept while the pointer is
        // on its card, and for a moment after it leaves both.
        // Icons and cards are cut off at the edge of the pages: beyond it the
        // pointer is on the bars.
        let in_view = |at: &egui::Pos2| self.last_scroll.is_some_and(|l| l.inner.contains(*at));
        // A note being made has its card already, and no note to open.
        let on_icon = pointer
            .filter(in_view)
            .and_then(|at| self.note_at(at))
            .and_then(CardId::note);
        let on_card = pointer
            .filter(in_view)
            .and_then(|at| self.cards.card_at(at));
        self.cards.lit = on_card.or(on_icon.map(CardId::Note));
        // On the way from the icon to its peek, which may be in a margin
        // across the page: the box spanning both keeps the peek, and other
        // icons in it don't take it over.
        let peeked = self.cards.peek.map(CardId::Note);
        let on_the_way = peeked.is_some_and(|peek| {
            let icon = self.note_icons.iter().find(|(i, _)| *i == peek);
            let card = self.cards.controls.iter().find(|(i, _)| *i == peek);
            match (icon, card, pointer) {
                (Some((_, icon)), Some((_, card)), Some(at)) => {
                    icon.union(card.card).contains(at) && in_view(&at)
                }
                _ => false,
            }
        });
        let spot = on_icon.map_or_else(Vec::new, |i| notes::at_spot_of(self.note_icons, i));
        let may_peek = self.cards.may_peek(&spot);
        match on_icon {
            Some(id)
                if may_peek
                    && !spot.iter().any(|i| self.cards.open.contains(i))
                    && !self.laid_out(CardId::Note(id))
                    && !self.page_open
                    && (!on_the_way || self.cards.peek == Some(id)) =>
            {
                self.cards.peek = Some(id);
                self.cards.peek_left = None;
            }
            _ => {
                if let Some(peek) = self.cards.peek {
                    let held = self.cards.dragging.is_some_and(|(i, ..)| Some(i) == peeked);
                    if held || on_card == peeked || on_icon == Some(peek) || on_the_way {
                        self.cards.peek_left = None;
                    } else {
                        let left = *self.cards.peek_left.get_or_insert(now);
                        if now - left > notes::PEEK_GRACE {
                            self.cards.peek = None;
                            self.cards.peek_left = None;
                        } else {
                            ctx.request_repaint();
                        }
                    }
                }
            }
        }
        if self.page_open {
            self.cards.controls.clear();
            // The card isn't drawn under it, and its field lets go.
            self.cards.held = None;
            return;
        }
        let Some(view) = self.last_scroll.map(|last| last.inner) else {
            self.cards.controls.clear();
            return;
        };
        self.settle_cards();
        if self
            .cards
            .pinned
            .is_some_and(|(i, _)| !notes::draft_is(self.session, i))
        {
            self.cards.pinned = None;
        }
        if let Some(id) = self.begun(ctx) {
            // Before its draft is there: from here on the one written until
            // now is laid out as the others are, and may make room.
            self.cards.pin(CardId::Note(id));
            // One asked for that isn't drawn yet has lost its turn.
            self.cards.focus = None;
        }
        // The layout places every card shown, or with only some shown,
        // those beside a margin; the rest are drawn by their icons.
        let mut places = self.card_places(ctx, view);
        let arranged = self.arranged(view);
        let rearranged = self.cards.rearranged(arranged);
        // The card being written is let go of once it has a place in view, and
        // held where another layout leaves it none. The reader's own scrolling
        // takes it out of view.
        let answered = !self.session.is_looking();
        if let Some(id) = notes::draft_card(self.session)
            && (rearranged || self.cards.held(self.session).is_some())
        {
            let mut there = self.has_place(ctx, id, &places, view);
            let icon = self.note_icons.iter().find(|(i, _)| *i == id);
            let icon_shows = icon.is_some_and(|(_, icon)| view.intersects(*icon));
            // Where it was from its icon is no place in this layout.
            if !there && icon_shows && answered && self.cards.pinned.take().is_some() {
                places = self.card_places(ctx, view);
                there = self.has_place(ctx, id, &places, view);
            }
            // The layout can put it partly out of view, above the first page
            // or with its icon: it goes as near to that as it can be written
            // in.
            let place = places.iter().find(|(i, ..)| *i == id);
            let near = icon_shows
                || place.is_some_and(|&(_, place, in_margin)| {
                    let to = self.held_in_reach(ctx, (place, in_margin), view);
                    (to.min - place.min).abs().max_elem() < 0.5
                });
            if !there && near && answered && self.pin_writable(ctx, &places, view) {
                places = self.card_places(ctx, view);
                there = self.has_place(ctx, id, &places, view);
            }
            if there && answered {
                self.cards.held = None;
            }
        }
        if rearranged {
            let begun = self.begun(ctx).map(CardId::Note);
            let written = begun.or(notes::draft_card(self.session));
            if written.is_some_and(|id| !self.has_place(ctx, id, &places, view)) {
                self.hold_card(ctx);
                // Another note, emptied, may have gone as this one was begun.
                self.settle_cards();
                places = self.card_places(ctx, view);
            }
        }
        if self.cards.held(self.session).is_none() {
            self.cards.held = None;
            if !rearranged && self.pin_shrunk(ctx, &places, view) {
                places = self.card_places(ctx, view);
            }
        }
        self.cards.controls.clear();
        let margins = notes::margins(ctx, view);
        let mut shown: Vec<CardId> = places.iter().map(|(i, ..)| *i).collect();
        for id in self.cards.shown(self.session) {
            let extra = !self.show_notes
                || id == CardId::New
                || self.is_peek(id)
                || notes::draft_is(self.session, id);
            if extra && !shown.contains(&id) {
                shown.push(id);
            }
        }
        for id in shown {
            let place = places.iter().find(|(i, ..)| *i == id);
            let (place, in_margin) = match (self.cards.held(self.session), place) {
                (Some((held, stand)), _) if held == id => {
                    (self.held_place(ctx, stand, view), stand.in_margin)
                }
                (_, Some((_, place, margin))) => (Some(*place), *margin),
                (_, None) => (None, self.beside_a_margin(id, &margins)),
            };
            self.note_card(ctx, id, view, place, in_margin);
        }
        self.cards.forget_hung();
        if std::mem::take(&mut self.cards.commit_later) {
            self.cards.commit(self.session);
        }
        self.settle_cards();
        if self.session.annotations().items().len() != before {
            // Its icon is still on the page.
            ctx.request_repaint();
        }
    }

    /// Forgets the cards and icons of the notes that are gone.
    pub fn settle_cards(&mut self) {
        self.cards.forget_gone(self.session);
        let icons = std::mem::take(self.note_icons);
        let pages = std::mem::take(self.note_icon_pages);
        (*self.note_icons, *self.note_icon_pages) = icons
            .into_iter()
            .zip(pages)
            .filter(|((id, _), _)| {
                id.note()
                    .is_none_or(|id| self.session.annotations().has(id))
            })
            .unzip();
    }

    /// Whether `id`'s card stays until it is closed.
    fn is_open(&self, id: CardId) -> bool {
        id.note().is_some_and(|id| self.cards.open.contains(&id))
    }

    /// Whether `id`'s card shows while the pointer is near.
    fn is_peek(&self, id: CardId) -> bool {
        id.note().is_some_and(|id| self.cards.peek == Some(id))
    }

    /// Whether `id`'s card is placed by the layout: every card shown,
    /// and this one not hidden.
    fn laid_out(&self, id: CardId) -> bool {
        let hidden = |id| self.cards.hidden.contains(&id);
        self.show_notes && id.note().is_some_and(|id| !hidden(id))
    }

    /// Whether the layout places `id`'s card this frame: every card
    /// shown, or one opened or peeked at beside a margin, which goes there
    /// whether or not every card is shown.
    fn in_layout(&self, id: CardId, margins: &Margins) -> bool {
        self.laid_out(id)
            || ((self.is_open(id) || self.is_peek(id)) && self.beside_a_margin(id, margins))
    }

    /// Whether `id`'s card is open on a page without margin room, with
    /// only some cards shown: it hangs from its icon, or is where it was
    /// moved, and the layout only keeps others clear of it.
    fn hangs(&self, id: CardId, margins: &Margins) -> bool {
        !self.show_notes && self.is_open(id) && !self.beside_a_margin(id, margins)
    }

    /// A click on `id`'s icon, which stands for every note at its spot:
    /// goes on to the next of them, or with every card shown hides theirs,
    /// or shows them all once they are hidden.
    fn icon_clicked(&mut self, id: AnnotationId) {
        let mut spot = notes::at_spot_of(self.note_icons, id);
        if !self.show_notes {
            self.cards.step(&spot, self.session);
            return;
        }
        let shows = |id: &AnnotationId| self.laid_out(CardId::Note(*id));
        if spot.iter().any(shows) {
            spot.retain(shows);
        }
        for id in spot {
            self.hide_or_show(id);
        }
    }

    /// A click on the icon of the note being made: writes the note, which is
    /// then like any other with an open card. Left empty, it is gone; the
    /// click was not for a note under it.
    fn new_icon_clicked(&mut self) {
        let made = self.cards.commit(self.session).added;
        let icon = self.note_icons.iter().position(|(i, _)| *i == CardId::New);
        let Some(id) = made else {
            if let Some(icon) = icon {
                self.note_icons.remove(icon);
                self.note_icon_pages.remove(icon);
            }
            self.cards.peek = None;
            self.cards.closed_at = Some(Vec::new());
            return;
        };
        if let Some(icon) = icon {
            self.note_icons[icon].0 = CardId::Note(id);
        }
        if !self.show_notes {
            self.cards.open.push(id);
        }
        self.icon_clicked(id);
    }

    /// With every card shown, hides `id`'s card, writing it first, or
    /// shows it again.
    fn hide_or_show(&mut self, id: AnnotationId) {
        if let Some(at) = self.cards.hidden.iter().position(|&i| i == id) {
            self.cards.hidden.remove(at);
            if self.cards.peek == Some(id) {
                self.cards.peek = None;
            }
        } else {
            self.cards.close(id, self.session);
            // Writing it may have taken an emptied spot away: then there is
            // nothing to hide.
            if self.session.annotations().has(id) {
                self.cards.hidden.push(id);
            }
        }
    }

    /// The cards opened by hand and hidden one by one, forgotten: Show notes
    /// was switched. The one being written stays, as its field has the keys;
    /// one that nobody writes in any more is written first.
    pub fn cards_afresh(&mut self, ctx: &egui::Context) {
        let written = match self.begun(ctx) {
            Some(id) => (self.cards.write(id, self.session)).then_some(CardId::Note(id)),
            None => notes::draft_card(self.session).filter(|&id| {
                let mut controls = self.cards.controls.iter();
                controls.any(|(i, c)| *i == id && c.focused)
            }),
        };
        if written.is_none() {
            self.cards.commit(self.session);
        }
        self.settle_cards();
        (self.cards.open).retain(|&id| Some(CardId::Note(id)) == written);
        self.cards.hidden.clear();
        self.cards.peek = None;
        self.cards.closed_at = None;
    }

    /// Whether `id`'s icon is on a page drawn with margin room beside it.
    fn beside_a_margin(&self, id: CardId, margins: &Margins) -> bool {
        self.margin_room(id, margins).is_some()
    }

    /// The room in the margin beside the page that `id`'s icon is on, if
    /// it is drawn with one.
    fn margin_room(&self, id: CardId, margins: &Margins) -> Option<f32> {
        let page = self
            .note_icons
            .iter()
            .zip(self.note_icon_pages.iter())
            .find(|((i, _), _)| *i == id)
            .map(|(_, &page)| page)?;
        self.drawn_pages
            .iter()
            .filter(|(p, ..)| *p == page)
            .find_map(|&(p, rect, left)| {
                noido_core::note_layout::margin_room(&laid_page(p, rect, left), margins)
            })
    }

    /// Where every laid-out card goes this frame, from the icons and pages
    /// just drawn, and whether it is in a margin; clear of those that hang.
    fn card_places(&self, ctx: &egui::Context, view: Rect) -> Vec<(CardId, Rect, bool)> {
        use noido_core::note_layout::{
            Area, LaidCard, LaidPage, has_margin, lay_out, margin_place, margin_room,
        };
        let pages: Vec<LaidPage> = self
            .drawn_pages
            .iter()
            .map(|&(page, rect, left)| laid_page(page, rect, left))
            .collect();
        let margins = notes::margins(ctx, view);
        let margin = |page: usize| {
            pages
                .iter()
                .any(|p| p.page == page && has_margin(p, &margins))
        };
        let height = |id: CardId, width: f32| {
            let note = self.noted(id).and_then(|a| a.note.as_ref());
            let text = match self.session.draft() {
                Some(draft) if notes::draft_is(self.session, id) => draft.text.as_str(),
                _ => note.map_or("", |n| n.text.as_str()),
            };
            // A card in a margin has no A.
            let page = self
                .note_icons
                .iter()
                .zip(self.note_icon_pages.iter())
                .find(|((i, _), _)| *i == id)
                .map(|(_, &page)| page);
            let with_auto = !page.is_some_and(margin);
            if let Some([_, h]) = note.and_then(|n| n.size) {
                // Kept from a card that stood alone, or was wider, it may
                // have no room for the text.
                return h.max(notes::card_least_height(ctx, width, with_auto));
            }
            notes::card_height(ctx, text, width, with_auto)
        };
        // Kept where they are: a card moved by hand on a page without a
        // margin (in a margin, cards are always placed for it), the one
        // being written, and those that hang: a note being made does.
        let making = self
            .session
            .draft()
            .is_some_and(|d| matches!(d.target, DraftTarget::NewSpot(_)));
        // The layout goes by numbers, in the order the notes were made.
        let mut ids: Vec<CardId> = self.note_icons.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        let cards: Vec<LaidCard> = self
            .note_icons
            .iter()
            .zip(self.note_icon_pages.iter())
            .filter(|((id, _), _)| {
                self.in_layout(*id, &margins)
                    || (*id == CardId::New && making)
                    || self.hangs(*id, &margins)
            })
            .map(|(&(id, icon), &page)| {
                let note = self.noted(id).and_then(|a| a.note.as_ref());
                let width = note
                    .and_then(|n| n.size)
                    .map_or_else(|| notes::card_width(ctx), |[w, _]| w)
                    // A size kept from smaller text is shown wide enough.
                    .max(notes::card_min(ctx).x);
                // One written in beside a margin is kept only at its height
                // on the page: it is as wide as there is room for and next
                // to the page, as the layout would have it.
                let beside = pages
                    .iter()
                    .filter(|p| p.page == page && id != CardId::New)
                    .filter(|_| self.cards.pinned.is_some_and(|(i, _)| i == id))
                    .find_map(|p| {
                        let room = margin_room(p, &margins)?;
                        Some(margin_place(p, room, &notes::area(icon), width, &margins))
                    });
                let width = beside.map_or(width, |(_, width)| width);
                let from = match self.cards.pinned {
                    Some((i, at)) if i == id => Some(at),
                    // Where it hangs, but for the view's top and bottom,
                    // which can hold it: that moves with a scroll.
                    _ if id == CardId::New || self.hangs(id, &margins) => {
                        let height = height(id, width);
                        let card = self.by_icon(ctx, id, icon, width, height);
                        let hung = if view.intersects(icon) {
                            Some(self.hang(ctx, id, icon, vec2(width, height), view).0)
                        } else {
                            self.cards.hung(id)
                        };
                        let side = hung.map(|hung| hung.side);
                        let area = card.unbounded(side, &notes::area(view));
                        Some(notes::rect(area).min - icon.min)
                    }
                    _ if margin(page) => None,
                    _ => note.and_then(|n| n.offset).map(|[x, y]| vec2(x, y)),
                };
                let fixed = from.map(|from| Area {
                    x: beside.map_or(icon.min.x + from.x, |(x, _)| x),
                    y: icon.min.y + from.y,
                    width,
                    height: height(id, width),
                });
                LaidCard {
                    key: ids.partition_point(|other| *other < id),
                    page,
                    icon: notes::area(icon),
                    width,
                    fixed,
                }
            })
            .collect();
        let page_of = |key: usize| cards.iter().find(|c| c.key == key).map(|c| c.page);
        // In stages, each around the cards placed before it: those every
        // card shown puts there, and those kept where they are; then, with
        // only some shown, each opened card in the order it was opened;
        // then a peek. A card that is placed later moves none placed
        // earlier, and a peek opened lands where it peeked.
        let stage = |card: &LaidCard| {
            let id = ids[card.key];
            let open = || self.cards.open.iter().position(|&i| CardId::Note(i) == id);
            if self.laid_out(id) || id == CardId::New || card.fixed.is_some() {
                0
            } else if let Some(at) = open() {
                1 + at
            } else {
                usize::MAX
            }
        };
        let mut stages: Vec<usize> = cards.iter().map(stage).collect();
        stages.sort_unstable();
        stages.dedup();
        let mut placed: Vec<(usize, noido_core::note_layout::Area)> = Vec::new();
        for at in stages {
            let round: Vec<LaidCard> = cards
                .iter()
                .filter_map(|c| {
                    if let Some(&(_, area)) = placed.iter().find(|(k, _)| *k == c.key) {
                        Some(LaidCard {
                            fixed: Some(area),
                            ..*c
                        })
                    } else {
                        (stage(c) == at).then_some(*c)
                    }
                })
                .collect();
            placed = lay_out(
                &pages,
                &round,
                &margins,
                &notes::area(self.content),
                |key, width| height(ids[key], width),
            );
        }
        placed
            .into_iter()
            .filter(|&(key, _)| !self.hangs(ids[key], &margins))
            .map(|(key, a)| {
                let id = ids[key];
                let hung = (id == CardId::New)
                    .then(|| self.hang_new(ctx, view))
                    .flatten();
                let rect = hung.map_or(notes::rect(a), |(_, rect)| rect);
                (id, rect, page_of(key).is_some_and(margin))
            })
            .collect()
    }

    /// How the card of the note being made hangs from its icon, while that is
    /// in view. Out of view with its icon, the card goes with it, and so does
    /// one that has been [moved to where it can be written
    /// in](Self::pin_shrunk).
    fn hang_new(&self, ctx: &egui::Context, view: Rect) -> Option<(Hung, Rect)> {
        let draft = self.session.draft()?;
        let &(_, icon) = self.note_icons.iter().find(|(i, _)| *i == CardId::New)?;
        let pinned = self.cards.pinned.is_some_and(|(i, _)| i == CardId::New);
        if pinned || !view.intersects(icon) {
            return None;
        }
        let width = notes::card_width(ctx);
        let height = notes::card_height(ctx, &draft.text, width, false);
        Some(self.hang(ctx, CardId::New, icon, vec2(width, height), view))
    }

    /// How `id`'s card, of `size` where there is room for it, hangs from its
    /// `icon` in `view`, clear of the other icons if it can be.
    fn hang(
        &self,
        ctx: &egui::Context,
        id: CardId,
        icon: Rect,
        size: Vec2,
        view: Rect,
    ) -> (Hung, Rect) {
        let icons = self.note_icons.iter().map(|(_, icon)| notes::area(*icon));
        let icons: Vec<_> = icons.collect();
        let card = note_place::Card {
            icons: &icons,
            ..self.by_icon(ctx, id, icon, size.x, size.y)
        };
        let peek = self.is_peek(id);
        let last = self.cards.hung(id);
        let (hung, area) = card.place(Stand::ByIcon { peek }, last, &notes::area(view));
        (hung, notes::rect(area))
    }

    /// `id`'s card by its `icon`, `width` wide and as high as `height`, on a
    /// page without a margin.
    fn by_icon(
        &self,
        ctx: &egui::Context,
        id: CardId,
        icon: Rect,
        width: f32,
        height: f32,
    ) -> note_place::Card<'static> {
        let size = vec2(width, height);
        self.card_by(ctx, Some(id), icon, size, id != CardId::New)
    }

    /// A card for [`place`](note_place::Card::place), of `size` and with an A
    /// or not; `id`'s own place from its icon goes with it.
    fn card_by(
        &self,
        ctx: &egui::Context,
        id: Option<CardId>,
        icon: Rect,
        size: Vec2,
        with_auto: bool,
    ) -> note_place::Card<'static> {
        let annotation = id.and_then(|id| self.noted(id));
        let note = annotation.and_then(|a| a.note.as_ref());
        let least = notes::card_least_height(ctx, size.x, with_auto);
        let resized = (self.cards.dragging)
            .is_some_and(|(i, drag, _)| Some(i) == id && drag == notes::Drag::Resize);
        note_place::Card {
            icon: notes::area(icon),
            width: size.x,
            height: size.y.max(least),
            least,
            lines: notes::two_lines(ctx),
            offset: note.and_then(|note| note.offset),
            fits: !resized && note.is_none_or(|note| note.size.is_none()),
            icons: &[],
        }
    }

    /// One note's card, by its icon, inside `view`; at `place` when the
    /// layout put it there, which is `in_margin` beside its page.
    fn note_card(
        &mut self,
        ctx: &egui::Context,
        id: CardId,
        view: Rect,
        place: Option<Rect>,
        in_margin: bool,
    ) {
        let held = self
            .cards
            .held(self.session)
            .filter(|(i, _)| *i == id)
            .map(|(_, stand)| stand);
        let drawn = self.note_icons.iter().find(|(i, _)| *i == id);
        let Some(icon) = held.map(|h| h.icon).or(drawn.map(|(_, r)| *r)) else {
            return;
        };
        // A note being made has no annotation yet: its draft stands in.
        let new = id == CardId::New;
        let (note, colour) = if new {
            let Some(draft) = self.session.draft() else {
                return;
            };
            (None, draft.colour)
        } else {
            let Some(annotation) = self.noted(id) else {
                return;
            };
            (annotation.note.clone(), annotation.colour)
        };
        // A size kept from smaller text is shown wide enough for the
        // buttons, and left as it is in the note.
        let size = note.as_ref().and_then(|n| n.size).map_or_else(
            || vec2(notes::card_width(ctx), notes::CARD_SIZE.y),
            |[w, h]| vec2(w.max(notes::card_min(ctx).x), h),
        );
        // Beside a margin a card has no place of its own.
        let offset = note
            .as_ref()
            .and_then(|n| n.offset)
            .filter(|_| !in_margin)
            .map(|[x, y]| vec2(x, y));
        let text_id = notes::field_id(id);
        // Writing starts when the field takes focus: the draft holds the
        // text until it lets go.
        if let Some(note) = id.note()
            && ctx.memory(|m| m.has_focus(text_id))
            && !notes::draft_is(self.session, id)
        {
            if self.session.draft().is_some() {
                // Another note's draft is written once every card is drawn;
                // this one starts next frame. Drawn meanwhile, the field
                // keeps focus.
                self.cards.commit_later = true;
            } else {
                self.cards.write(note, self.session);
            }
        }
        let mut text = match self.session.draft() {
            Some(draft) if notes::draft_is(self.session, id) => draft.text.clone(),
            _ => note.as_ref().map(|n| n.text.clone()).unwrap_or_default(),
        };
        // A drag under way shows where the card goes; it is written to the
        // note, as one change, when the button comes up.
        let (moved, grown) = match self.cards.dragging {
            Some((i, notes::Drag::Move, by)) if i == id => (by, Vec2::ZERO),
            Some((i, notes::Drag::Resize, by)) if i == id => (Vec2::ZERO, by),
            _ => (Vec2::ZERO, Vec2::ZERO),
        };
        let resizing = self
            .cards
            .dragging
            .is_some_and(|(i, d, _)| i == id && d == notes::Drag::Resize);
        // A card given a size is that size, and so is one the layout
        // placed; until then it fits its text, up to the default.
        let exact = resizing || place.is_some() || note.as_ref().is_some_and(|n| n.size.is_some());
        let with_auto = !new && !in_margin;
        // What a resize under way will leave, and that size as the card is
        // shown at it then: letting go changes nothing.
        let given = note.as_ref().and_then(|n| n.size);
        let least = notes::card_min(ctx);
        let kept = notes::kept_size(given, self.cards.resize_from, grown, least);
        let mut size = if resizing {
            let mut width = kept.x.max(least.x);
            if in_margin && let Some(room) = self.margin_room(id, &notes::margins(ctx, view)) {
                width = width.min(room);
            }
            let height = if place.is_some() {
                kept.y.max(notes::card_least_height(ctx, width, with_auto))
            } else {
                kept.y
            };
            vec2(width, height)
        } else if let Some(place) = place {
            let mut size = place.size();
            if notes::draft_is(self.session, id) {
                // No further than the edge of the view, or the line written
                // would be past it: the text scrolls.
                let least = notes::card_least_height(ctx, size.x, with_auto);
                size.y = size.y.min((view.max.y - place.min.y).max(least));
            }
            size
        } else {
            size
        };
        // Out of view with its icon, rather than held at the edge; a laid
        // out card shows while it is in view itself.
        if held.is_none() && !view.intersects(place.unwrap_or(icon)) {
            return;
        }
        // Moved from where it stands, and kept in view while moving; a laid
        // out card scrolls with its page, so it isn't held in view.
        let (stands, at) = if let Some(place) = place {
            let hung = if new {
                let hung = self.hang_new(ctx, view).map(|(hung, _)| hung);
                hung.or(self.cards.hung(id))
            } else {
                None
            };
            self.cards.set_hung(id, hung);
            (place.min, Rect::from_min_size(place.min + moved, size))
        } else {
            let height = if exact {
                size.y
            } else {
                notes::card_height(ctx, &text, size.x, with_auto)
            };
            let (hung, placed) = self.hang(ctx, id, icon, vec2(size.x, height), view);
            self.cards.set_hung(id, Some(hung));
            if placed.height() < height {
                size.y = placed.height();
            }
            let at = if moved == Vec2::ZERO {
                placed
            } else {
                let moved = notes::area(placed.translate(moved));
                notes::rect(note_place::kept_in(&moved, &notes::area(view)))
            };
            (placed.min, at)
        };
        // In a margin the layout places it, wherever it is dragged.
        let movable = !new && !in_margin && (self.is_open(id) || place.is_some());
        // Lit while the card is where it would go by itself, at its own
        // size; a click puts it back there.
        let auto_lit = note
            .as_ref()
            .is_some_and(|n| n.offset.is_none() && n.size.is_none());
        let mut auto = None;
        let mut header = None;
        let mut grip = None;
        let stroke = match colour {
            Some(colour) => egui::Stroke::new(2.0, select::swatch_colour(colour)),
            None => ctx.global_style().visuals.window_stroke,
        };
        let mut chosen = None;
        let (mut delete, mut close, mut to_auto) = (false, false, false);
        let mut delete_at = None;
        let mut parts = None;
        let mut field = None;
        let mut scrolls = false;
        let was = self.cards.line.filter(|line| line.id == id);
        let mut line = None;
        let one_row = notes::header_fits(ctx, size.x, with_auto);
        // egui has the whole card lie over the sidebar and the bars, also
        // the part that is cut off, and wouldn't scroll those under it.
        let dragged = self.cards.dragging.is_some_and(|(i, ..)| i == id);
        let takes_pointer = dragged
            || ctx
                .input(|i| i.pointer.hover_pos())
                .is_none_or(|at| view.contains(at));
        // Cut off at the edges of the pages, as the pages are, rather than
        // drawn over the bars: a laid-out card scrolls with its page. Its
        // presses are cut there too. Not pushed back in view.
        let shown = egui::Area::new(egui::Id::unique("note-card").with(id))
            .order(egui::Order::Foreground)
            .constrain_to(view)
            .constrain(false)
            .interactable(takes_pointer)
            .fixed_pos(at.min)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .stroke(stroke)
                    .show(ui, |ui| {
                        // The frame's margin and stroke are inside the size.
                        let extra =
                            ui.spacing().menu_margin.sum() + Vec2::splat(2.0 * stroke.width);
                        let inner = size.x - extra.x;
                        ui.set_width(inner);
                        if exact {
                            ui.set_min_height(size.y - extra.y);
                        }
                        // The minimum height stretches the min rect: the
                        // header is measured by the cursor instead.
                        let top = ui.cursor().min.y;
                        // Under the colours and buttons, which take their
                        // own clicks: a drag anywhere else on it moves it.
                        if movable {
                            let row = Rect::from_min_size(ui.cursor().min, vec2(inner, 20.0));
                            let response =
                                ui.interact(row, ui.scope_id().with("note-header"), Sense::drag());
                            response.widget_info(|| {
                                WidgetInfo::labeled(egui::Role::TitleBar, true, "Move note")
                            });
                            header = Some(response);
                        }
                        let mut swatches = [Rect::NOTHING; 5];
                        let (mut delete_rect, mut close_rect) = (Rect::NOTHING, Rect::NOTHING);
                        let mut buttons = |ui: &mut egui::Ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let response = ui.button("×").accessible_name("Close note");
                                    close = response.clicked();
                                    close_rect = response.rect;
                                    let response = ui.button("Delete");
                                    delete = response.clicked();
                                    delete_at = response.interact_pointer_pos();
                                    delete_rect = response.rect;
                                    if with_auto {
                                        let response = ui
                                            .add(egui::Button::new("A").selected(auto_lit))
                                            .on_hover_text("Place automatically")
                                            .accessible_name("Place automatically");
                                        to_auto = response.clicked();
                                        auto = Some((response.rect, auto_lit));
                                    }
                                },
                            );
                        };
                        ui.horizontal(|ui| {
                            for (i, swatch) in HighlightColour::ALL.into_iter().enumerate() {
                                let (rect, response) =
                                    ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                                response.widget_info(|| {
                                    WidgetInfo::selected(
                                        egui::Role::RadioButton,
                                        true,
                                        colour == Some(swatch),
                                        select::colour_name(swatch),
                                    )
                                });
                                ui.painter().circle_filled(
                                    rect.center(),
                                    6.0,
                                    select::swatch_colour(swatch),
                                );
                                if colour == Some(swatch) {
                                    let ring = Stroke::new(1.0, ui.visuals().text_color());
                                    ui.painter().circle_stroke(rect.center(), 8.0, ring);
                                }
                                if response.clicked() {
                                    chosen = Some(swatch);
                                }
                                swatches[i] = rect;
                            }
                            if one_row {
                                buttons(ui);
                            }
                        });
                        // Too narrow for both: the buttons below the colours.
                        if !one_row {
                            ui.horizontal(|ui| buttons(ui));
                        }
                        // The text gets what is left. A laid-out card is
                        // exactly its place, so it overlaps no other; one
                        // that stands alone may grow to show two lines, as
                        // many as a card fitting its text has room for: that
                        // one looks the same once its height is kept.
                        let two_rows = 2.0 * ui.text_style_height(&egui::TextStyle::Body);
                        let least = if place.is_some() {
                            0.0
                        } else {
                            two_rows.min(40.0)
                        };
                        let used = ui.cursor().min.y - top;
                        let room = (size.y - extra.y - used).max(least);
                        // Without a least height egui has room only for the
                        // height the card had in the last frame.
                        let text_area = egui::ScrollArea::vertical()
                            .max_height(room)
                            .min_scrolled_height(room)
                            .auto_shrink([false, !exact])
                            .show(ui, |ui| {
                                let output = egui::TextEdit::multiline(&mut text)
                                    .id(text_id)
                                    .frame(egui::Frame::NONE)
                                    .desired_rows(2)
                                    .desired_width(f32::INFINITY)
                                    .show(ui);
                                let response = output.response.response.accessible_name("Note");
                                let at = output.cursor_range.map(|range| {
                                    let at = output.galley.pos_from_cursor(range.primary);
                                    at.translate(output.galley_pos.to_vec2())
                                });
                                // egui follows the cursor only as it moves.
                                let resized = was.is_some_and(|was| was.shows && was.card != size);
                                if let Some(at) = at.filter(|_| resized && !response.changed()) {
                                    let at_once = egui::style::ScrollAnimation::none();
                                    ui.scroll_to_rect_animation(at, None, at_once);
                                }
                                field = Some(response);
                                at.map(|at| (at, resized))
                            });
                        line = text_area.inner.map(|(at, resized)| {
                            let rows = text_area.inner_rect.expand(1.0).y_range();
                            notes::Line {
                                id,
                                card: size,
                                shows: resized || rows.contains(at.center().y),
                            }
                        });
                        scrolls = text_area.content_size.y > text_area.inner_rect.height() + 0.5;
                        parts = Some((swatches, delete_rect, close_rect));
                    });
                // A note not yet made has nowhere to keep a size.
                if new {
                    return;
                }
                let corner = ui.min_rect().max;
                let rect = Rect::from_min_max(corner - Vec2::splat(notes::GRIP_SIZE), corner);
                let response = ui.interact(rect, ui.scope_id().with("note-grip"), Sense::drag());
                response
                    .widget_info(|| WidgetInfo::labeled(egui::Role::Splitter, true, "Resize note"));
                let ink = ui.visuals().weak_text_color();
                for k in [4.0, 8.0] {
                    ui.painter().line_segment(
                        [
                            pos2(corner.x - k, corner.y - 2.0),
                            pos2(corner.x - 2.0, corner.y - k),
                        ],
                        egui::Stroke::new(1.0, ink),
                    );
                }
                grip = Some(response);
            });
        if line.is_some() {
            self.cards.line = line;
        }
        let card = shown.response.rect;
        let grip_rect = grip.as_ref().map_or(Rect::NOTHING, |g| g.rect);
        // A click that nothing on the card took; the grip takes only drags.
        let on_body = shown.response.clicked()
            && shown
                .response
                .interact_pointer_pos()
                .is_some_and(|at| !grip_rect.contains(at));
        // A moved or laid-out card is tied to its icon by a line; a note
        // being made hangs from it. One held for good has no icon to point at.
        let points = held.is_none() || self.session.is_looking();
        if points && ((place.is_some() && !new) || offset.is_some() || moved != Vec2::ZERO) {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Middle,
                egui::Id::unique("note-lines"),
            ));
            // Over the pages only, never the bars around them.
            let painter = painter.with_clip_rect(painter.clip_rect().intersect(view));
            let from = icon.center();
            painter.line_segment(
                [from, card.clamp(from)],
                egui::Stroke::new(1.0, stroke.color),
            );
        }
        for (response, drag) in [(header, notes::Drag::Move), (grip, notes::Drag::Resize)] {
            let Some(response) = response else { continue };
            if response.drag_started() && drag == notes::Drag::Resize {
                self.cards.resize_from = card.size();
            }
            if response.dragged() {
                let by = match self.cards.dragging {
                    Some((i, d, by)) if i == id && d == drag => by,
                    _ => Vec2::ZERO,
                };
                self.cards.dragging = Some((id, drag, by + response.drag_delta()));
            }
            if response.drag_stopped() && self.cards.dragging.is_some_and(|(i, ..)| i == id) {
                self.cards.dragging = None;
                let stored_size = note.as_ref().and_then(|n| n.size);
                let stored_offset = note.as_ref().and_then(|n| n.offset);
                // A press alone is a drag too, and one can end where it
                // began or push against the edge that holds the card: then
                // the card keeps the place or the size it was given, if any.
                let by = match drag {
                    notes::Drag::Move => at.min - stands,
                    notes::Drag::Resize => {
                        let from = self.cards.resize_from;
                        notes::resized(from, grown, least) - from
                    }
                };
                let still = by.abs().max_elem() < notes::CARD_MOVED;
                match drag {
                    _ if still => {}
                    notes::Drag::Move => {
                        if let Some((_, stand)) = &mut self.cards.held
                            && let Some(place) = &mut stand.place
                        {
                            *place = place.translate(at.min - stands);
                        }
                        let offset = at.min - icon.min;
                        if let Some(id) = id.note() {
                            self.session
                                .set_card(id, stored_size, Some([offset.x, offset.y]));
                        }
                        self.cards.set_hung(id, None);
                    }
                    notes::Drag::Resize => {
                        if let Some(id) = id.note() {
                            self.session.set_card(id, Some(kept.into()), stored_offset);
                        }
                    }
                }
            }
        }
        if let (Some((swatches, delete_rect, close_rect)), Some(field)) = (parts, &field) {
            self.cards.controls.push((
                id,
                notes::Controls {
                    card,
                    text: field.rect,
                    stand: notes::Stand {
                        icon,
                        place,
                        in_margin,
                    },
                    delete: delete_rect,
                    close: close_rect,
                    swatches,
                    grip: grip_rect,
                    scrolls,
                    auto,
                    layer: shown.response.layer_id,
                    focused: false,
                },
            ));
        }
        if let Some(field) = field {
            if field.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_pressed()) {
                // egui takes a long press for a drag, though the pointer is
                // still: what moves under it would be selected, and replaced
                // by the next letter.
                ctx.stop_dragging();
                self.cards.still = Some(text_id);
            }
            if self.cards.focus == Some(id) {
                self.cards.focus = None;
                field.request_focus();
            }
            if place.is_some()
                && !new
                && field.has_focus()
                && notes::draft_is(self.session, id)
                && self.cards.pinned.is_none_or(|(i, _)| i != id)
            {
                // Writing began: the layout keeps the card where it is.
                self.cards.pinned = Some((id, card.min - icon.min));
            }
            if let Some((_, controls)) = self.cards.controls.last_mut() {
                controls.focused = field.has_focus();
            }
            if field.changed() {
                // Typed before its draft started: start it now, keeping
                // the keys.
                if let Some(id) = id.note() {
                    self.cards.write(id, self.session);
                }
                if notes::draft_is(self.session, id) {
                    self.session.write_text(&text);
                }
            }
            if field.lost_focus() && notes::draft_is(self.session, id) {
                // Esc closes the card, which writes it.
                if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close = true;
                } else {
                    self.cards.commit_later = true;
                }
            }
        }
        // Where the reader put Delete over the note's own icon, a click may be
        // meant for that: it is taken as one, as it takes no text away.
        if delete
            && let Some(at) = delete_at
            && (self.note_icons.iter()).any(|(i, icon)| *i == id && icon.contains(at))
        {
            if let Some(id) = id.note() {
                self.icon_clicked(id);
            }
            return;
        }
        // A peek can come up over another note's icon just before the reader
        // clicks that.
        if (delete || close || to_auto || chosen.is_some())
            && self.is_peek(id)
            && let Some(at) = ctx.input(|i| i.pointer.interact_pos())
            && let Some(other) = self.note_at(at).filter(|&other| other != id)
        {
            self.cards.peek = None;
            match other {
                CardId::New => self.new_icon_clicked(),
                CardId::Note(other) => self.icon_clicked(other),
            }
            return;
        }
        let CardId::Note(annotation) = id else {
            // Its colour waits in the draft; Delete drops it, × writes it.
            if let Some(colour) = chosen {
                self.session.set_draft_colour(colour);
            }
            if delete {
                self.session.drop_note();
            } else if close {
                self.cards.commit(self.session);
            }
            return;
        };
        if let Some(colour) = chosen {
            self.session.set_colour(annotation, colour);
        }
        if to_auto {
            self.session.set_card(annotation, None, None);
            if self.cards.pinned.is_some_and(|(i, _)| i == id) {
                self.cards.pinned = None;
            }
        }
        if delete {
            self.session.remove_note(annotation);
            self.cards.close(annotation, self.session);
        } else if close {
            // With every card shown, closing one hides it; one opened or
            // peeked at, in a margin or not, just closes.
            if self.laid_out(id) {
                self.hide_or_show(annotation);
            } else {
                self.cards.close(annotation, self.session);
            }
        } else if on_body && self.is_peek(id) {
            // As its own icon would.
            if self.show_notes {
                self.hide_or_show(annotation);
            } else {
                self.cards.toggle(annotation, self.session);
            }
        }
    }
}

/// A page drawn at `rect` on screen, for the notes' layout: the left page
/// of a spread when `left`.
fn laid_page(page: usize, rect: Rect, left: bool) -> noido_core::note_layout::LaidPage {
    use noido_core::note_layout::{LaidPage, Side};
    LaidPage {
        page,
        rect: notes::area(rect),
        side: if left { Side::Left } else { Side::Right },
    }
}
