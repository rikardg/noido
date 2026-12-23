//! The right-click menu on a page: the select tool, the ways to link it,
//! how the pages are laid out, and a submenu of the four absolute angles
//! that turn it, clockwise from the page as the PDF shows it.

use eframe::egui;
use noido_core::{
    Action, Check, Keymap, MenuEntry, Platform, PresetId, Rotation, ViewMode, select_tool_entry,
    shortcut_label, view_entries,
};

use crate::theme;
use crate::titlebar::{self, Typeset, TypesetAs, mark, name_entry};

/// What the page menu shows: the page's turn, how the pages are laid
/// out, and whether the select tool is on.
#[derive(Clone, Copy)]
pub struct State<'a> {
    pub rotation: Rotation,
    pub mode: ViewMode,
    pub odd_left: bool,
    pub gapless: bool,
    pub scale_to_fit: bool,
    /// Every note's card is shown.
    pub notes: bool,
    /// The select tool's state, for the page in the main view. The menus on
    /// a thumbnail or a pin card are about that card, not the tool: they
    /// pass `None` and leave the entry out.
    pub select_tool: Option<bool>,
    /// Whether a note can be placed where the menu was opened: `None`
    /// leaves the entry out (a thumbnail, a pin card), `Some(false)`
    /// shows it disabled (a page without text).
    pub note_here: Option<bool>,
    /// The presets for a document that is typeset: `None` leaves the
    /// submenu out (a PDF, a thumbnail, a pin card).
    pub typeset_as: Option<&'a TypesetAs>,
}

impl State<'_> {
    /// Whether the entry with `check` is checked in this state.
    fn checked(&self, check: Option<Check>) -> bool {
        match check {
            Some(Check::Continuous) => self.mode.continuous,
            Some(Check::Dual) => self.mode.dual,
            Some(Check::OddLeft) => self.odd_left,
            Some(Check::Gapless) => self.gapless,
            Some(Check::ScaleToFit) => self.scale_to_fit,
            Some(Check::Notes) => self.notes,
            Some(Check::SelectTool) => self.select_tool == Some(true),
            Some(Check::Sidebar | Check::Fullscreen) | None => false,
        }
    }
}

/// What the reader chose from a page's menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    /// Turn the page to this absolute angle.
    Rotation(Rotation),
    /// Lay the pages out this way.
    ViewMode(ViewMode),
    /// Carry out an action from the title bar's view section.
    Action(Action),
    /// Copy the link to the page, as Markdown when `markdown`.
    CopyLink { markdown: bool },
    /// Start a note where the menu was opened.
    AddNoteHere,
    /// Typeset the document by this preset.
    Preset(PresetId),
}

/// The side of a View mode submenu button, in points.
const VIEW_MODE_BUTTON: f32 = 36.0;
/// The icon's side within it: twice what the title bar's buttons give.
const VIEW_MODE_GLYPH: f32 = 30.0;

/// The View mode submenu's button for `mode`: its identity between frames,
/// and how a test finds it.
pub(crate) fn view_mode_button_id(mode: ViewMode) -> egui::Id {
    egui::Id::unique(("view-mode", mode.dual, mode.continuous))
}

/// What the icon button for `mode` says on hover.
fn view_mode_hint(mode: ViewMode) -> &'static str {
    match (mode.dual, mode.continuous) {
        (true, true) => "Spread, continuous scrolling",
        (true, false) => "Spread, one page at a time",
        (false, true) => "Single page, continuous scrolling",
        (false, false) => "Single page, one at a time",
    }
}

/// The x a menu entry's label starts at, from the Ui's left edge: the
/// check mark, the gap after it and the button's own padding.
fn label_inset(ui: &egui::Ui) -> f32 {
    let font = ui.style().text_styles[&egui::TextStyle::Button].clone();
    let colour = ui.visuals().widgets.inactive.fg_stroke.color;
    let ctx = ui.ctx().clone();
    let mark = ctx.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(crate::titlebar::MARK.to_owned(), font, colour)
            .rect
            .width()
    });
    ui.spacing().button_padding.x + mark + ui.spacing().item_spacing.x
}

/// Tells a screen reader that the choice drawn as `response` is one of
/// several, of which one is always on.
pub(crate) fn one_of_several(response: &egui::Response) {
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_role(egui::Role::RadioButton);
    });
}

/// Tells a screen reader that the choices in `ui` are one group, called
/// `name`: nothing drawn says it for them all.
pub(crate) fn name_group(ui: &egui::Ui, name: &str) {
    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
        node.set_role(egui::Role::RadioGroup);
        node.set_label(name);
    });
}

/// The four view modes in one row of icons, the current one filled;
/// gives the one chosen.
fn view_mode_row(ui: &mut egui::Ui, current: ViewMode) -> Option<ViewMode> {
    // Start the row where the menu's labels do, not their marks.
    let inset = label_inset(ui);
    let mut chosen = None;
    ui.horizontal(|ui| {
        // Buttons, not rows of the menu: the chosen one is filled with the
        // accent, and with the menu's highlight one pointed at would be too.
        let buttons = ui.ctx().global_style().visuals.widgets.clone();
        ui.visuals_mut().widgets = buttons;
        name_group(ui, "View mode");
        ui.add_space(inset);
        for mode in ViewMode::ALL {
            let response = crate::icons::button_with_glyph(
                ui,
                view_mode_button_id(mode),
                view_mode_hint(mode),
                VIEW_MODE_BUTTON,
                VIEW_MODE_GLYPH,
                Some(mode == current),
                |painter, rect, colour| {
                    crate::icons::paint_view_mode_icon(painter, rect, colour, mode);
                },
            );
            one_of_several(&response);
            let response = theme::hover_text(response, view_mode_hint(mode));
            if response.clicked() {
                chosen = Some(mode);
            }
        }
    });
    if chosen.is_some() {
        ui.close();
    }
    chosen
}

/// The turn entry's label: the page's current angle, when it has one.
fn turn_label(rotation: Rotation) -> String {
    match rotation {
        Rotation::R0 => "Rotate page".to_owned(),
        turned => format!("Rotate page ({}°)", turned.degrees()),
    }
}

/// The menu's entries, in `ui`; gives what was chosen.
fn page_menu(ui: &mut egui::Ui, state: State<'_>, keymap: &Keymap) -> Option<Choice> {
    let platform = if cfg!(target_os = "macos") {
        Platform::Mac
    } else {
        Platform::Other
    };
    let shortcut = |action| {
        keymap
            .key_for(action)
            .map(|press| shortcut_label(press, platform))
            .unwrap_or_default()
    };
    let mut chosen = None;
    // An entry of the title bar's menu, drawn and named as it is there.
    let entry_button = |ui: &mut egui::Ui, entry: &MenuEntry| {
        let checked = state.checked(entry.check);
        let shortcut = shortcut(entry.action);
        let response = ui.add(titlebar::entry(ui, checked, entry.label, &shortcut));
        let on = entry.check.map(|_| checked);
        name_entry(&response, entry.label, &shortcut, on);
        response
    };
    // The select tool is a mode, not a one-shot action: it sits on its own
    // at the top, where a right-click meant to start selecting finds it.
    if state.select_tool.is_some() {
        let entry = select_tool_entry();
        if entry_button(ui, &entry).clicked() {
            chosen = Some(Choice::Action(entry.action));
            ui.close();
        }
        if state.note_here.is_none() {
            ui.separator();
        }
    }
    if let Some(enabled) = state.note_here {
        let label = "Add note here";
        let response = ui.add_enabled(enabled, titlebar::entry(ui, false, label, ""));
        name_entry(&response, label, "", None);
        if response.clicked() {
            chosen = Some(Choice::AddNoteHere);
            ui.close();
        }
        ui.separator();
    }
    for (markdown, label, action) in [
        (false, "Copy link to page", Action::CopyLink),
        (true, "Copy Markdown link to page", Action::CopyMarkdownLink),
    ] {
        let shortcut = shortcut(action);
        let response = ui.add(titlebar::entry(ui, false, label, &shortcut));
        name_entry(&response, label, &shortcut, None);
        if response.clicked() {
            chosen = Some(Choice::CopyLink { markdown });
            ui.close();
        }
    }
    ui.separator();
    if let Some(mode) = view_mode_row(ui, state.mode) {
        chosen = Some(Choice::ViewMode(mode));
    }
    // The title bar's view section, below the grid: the same entries and
    // shortcuts, for now.
    for entry in view_entries() {
        if entry_button(ui, &entry).clicked() {
            chosen = Some(Choice::Action(entry.action));
            ui.close();
        }
    }
    if let Some(offered) = state.typeset_as {
        match titlebar::typeset_submenu(ui, offered) {
            Some(Typeset::As(preset)) => chosen = Some(Choice::Preset(preset)),
            Some(Typeset::Edit) => chosen = Some(Choice::Action(Action::EditPresets)),
            None => {}
        }
    }
    ui.separator();
    // The angles live in a submenu: turning is rarer than linking, and
    // four rows of degrees would keep the links apart.
    let turn = turn_label(state.rotation);
    let angles = ui.menu_button((mark(ui, false), turn.as_str()), |ui| {
        // In a Ui of their own: the submenu's stays a menu.
        ui.scope(|ui| {
            name_group(ui, "Rotate page");
            let mut chosen = None;
            for rotation in Rotation::ALL {
                // The checks stand at the submenu's left, the degrees at
                // its right.
                let label = format!("{}°", rotation.degrees());
                let current = rotation == state.rotation;
                let button = egui::Button::new(mark(ui, current)).right_text(label.as_str());
                let response = ui.add(button);
                name_entry(&response, &label, "", Some(current));
                one_of_several(&response);
                if response.clicked() {
                    if rotation != state.rotation {
                        chosen = Some(rotation);
                    }
                    ui.close();
                }
            }
            chosen
        })
        .inner
    });
    name_entry(&angles.response, &turn, "", None);
    if let Some(Some(rotation)) = angles.inner {
        chosen = Some(Choice::Rotation(rotation));
    }
    chosen
}

/// The menu on a right-click of `response`. `None` while it is shut;
/// otherwise what was chosen this frame, if anything. It closes on a click
/// outside it or on a choice.
pub fn on(response: &egui::Response, state: State<'_>, keymap: &Keymap) -> Option<Option<Choice>> {
    let theme = theme::Theme::current(&response.ctx);
    let mode = response.ctx.theme();
    egui::Popup::context_menu(response)
        .style(move |style: &mut egui::Style| {
            egui::menu::menu_style(style);
            theme.apply_role(mode, style, theme::Role::MenuRows);
        })
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| page_menu(ui, state, keymap))
        .map(|shown| shown.inner)
}
