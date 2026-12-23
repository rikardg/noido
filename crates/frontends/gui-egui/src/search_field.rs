//! The search field, and what the reader did in it: in the title bar, or
//! at the top of the sidebar in fullscreen.

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::text_edit::TextEditState;
use eframe::egui::{self, Align2, Rect, vec2};

use crate::theme;

/// The field's height: egui's 20 pt and 2 pt more above and below.
pub const HEIGHT: f32 = 24.0;

/// What the reader did in the field this frame.
#[derive(Clone, Copy, Debug)]
pub struct Output {
    /// Enter (true) or Shift+Enter (false) was pressed: go to the next or
    /// the previous hit.
    pub step: Option<bool>,
    /// Esc was pressed.
    pub cancelled: bool,
    /// The field lost focus some other way, e.g. a click elsewhere.
    pub left: bool,
    /// The field's id, while the cursor is in it.
    pub focused: Option<egui::Id>,
    pub rect: Rect,
}

impl Default for Output {
    fn default() -> Self {
        Self {
            step: None,
            cancelled: false,
            left: false,
            focused: None,
            rect: Rect::NOTHING,
        }
    }
}

/// Draws the field, `width` wide, with `search` in it. `focus` puts the
/// cursor in it, with the text selected.
pub fn show(ui: &mut egui::Ui, search: &mut String, width: f32, focus: bool) -> Output {
    let field = theme::scope(ui, theme::Role::Input, |ui| {
        // The native input height is taller than the compact title bar allows.
        ui.spacing_mut().interact_size.y = HEIGHT;
        ui.add(
            egui::TextEdit::singleline(search)
                // Its own, so nothing drawn around it moves the cursor out.
                .id_salt("search")
                .hint_text("Search")
                .desired_width(width)
                .min_size(vec2(0.0, HEIGHT))
                .align(Align2::LEFT_CENTER),
        )
        .accessible_name("Search")
    });
    let (enter, escape, shift) = ui.input(|i| {
        (
            i.key_pressed(egui::Key::Enter),
            i.key_pressed(egui::Key::Escape),
            // From the key event itself: Shift as it was when Enter went down.
            i.events.iter().any(|e| {
                matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. } if modifiers.shift)
            }),
        )
    });
    let mut output = Output {
        rect: field.rect,
        ..Output::default()
    };
    if field.lost_focus() && enter {
        output.step = Some(!shift);
        // Stays in the field: Enter will step through hits.
        field.request_focus();
    }
    output.cancelled = field.lost_focus() && escape;
    // Not when focus is being given back, as after Esc clears the field.
    output.left = field.lost_focus() && !enter && !escape && !focus;
    if focus {
        field.request_focus();
        // Selected, so typing replaces the last query.
        let mut state = TextEditState::load(ui.ctx(), field.id).unwrap_or_default();
        let all = CCursorRange::two(CCursor::new(0), CCursor::new(search.chars().count()));
        state.cursor.set_char_range(Some(all));
        state.store(ui.ctx(), field.id);
    }
    output.focused = field.has_focus().then_some(field.id);
    output
}
