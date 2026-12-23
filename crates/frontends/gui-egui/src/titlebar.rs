//! noido's own title bar: sidebar toggle, search field, the document's name
//! with page and zoom, and the menu.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::text_edit::TextEditState;
use eframe::egui::{
    self, Align, Align2, Color32, Layout, Painter, Rect, Response, RichText, Sense, Stroke,
    TextStyle, TextWrapMode, ViewportCommand, WidgetText, pos2, vec2,
};
use noido_core::{
    Action, Check, Keymap, PageNumbers, Platform, PresetId, Presets, SidebarState, SidebarTab,
    menu, shortcut_label,
};

use crate::rotation_menu::{name_group, one_of_several};
use crate::{frame, theme};

/// Height of the bar, in UI points. On macOS, the bar AppKit makes for a
/// window with a unified toolbar (see `noido_macos::unify_title_bars`),
/// as Preview's and Safari's.
pub const TITLE_BAR_HEIGHT: f32 = if cfg!(target_os = "macos") {
    52.0
} else {
    40.0
};
/// The search field's height: egui's 20 pt and 2 pt more above and below.
const SEARCH_HEIGHT: f32 = 24.0;
/// The narrowest the search field gets.
const SEARCH_MIN_WIDTH: f32 = 160.0;
/// The search field's width while the sidebar is hidden.
const SEARCH_HIDDEN_WIDTH: f32 = 200.0;
/// What a sentence in the counter's place leaves for the title and the
/// buttons right of it.
const LEFT_BY_COUNTER: f32 = 320.0;
/// Side of the square icon buttons.
const ICON_BUTTON: f32 = 28.0;
/// Space between the name and the page and zoom text.
const STATUS_GAP: f32 = 8.0;
/// Room left for macOS's window buttons at the bar's left: in the unified
/// bar they end 73 pt in, and the first control comes 15 pt after them.
const TRAFFIC_LIGHTS_INSET: f32 = 88.0;
/// Room beside the bar's outermost buttons on macOS: their glyphs, 8 pt
/// inside the button, are 19 pt from the edge, as the window buttons are
/// from the left. On the right always, on the left in fullscreen.
const SIDE_INSET: f32 = 11.0;
/// The least room a scrolling menu keeps for itself, in points: enough for
/// a few entries, even when the window's edge is closer.
const MENU_LOWEST_ROOM: f32 = 96.0;

/// What the bar shows.
pub struct Bar<'a> {
    pub name: &'a str,
    /// Page and zoom, see [`status_text`].
    pub status: String,
    pub sidebar: SidebarState,
    pub continuous: bool,
    pub dual: bool,
    pub odd_left: bool,
    pub gapless: bool,
    pub scale_to_fit: bool,
    /// Every note's card is shown.
    pub notes: bool,
    /// The select tool is on.
    pub select_tool: bool,
    pub keymap: &'a Keymap,
    /// The match counter, shown beside the search field; empty for none.
    pub counter: String,
    /// What the counter is short for, if it is: said in its place where
    /// nothing else says it and there is room.
    pub counter_means: Option<String>,
    /// The recently opened files, newest first.
    pub recent: &'a [PathBuf],
    /// The presets for a document that is typeset.
    pub typeset_as: Option<&'a TypesetAs>,
    /// The controls don't answer; the window's own buttons do.
    pub inert: bool,
}

/// What `Typeset as` offers.
pub struct TypesetAs {
    pub presets: Arc<Presets>,
    /// The preset the document names, which may be gone.
    pub current: PresetId,
}

/// What was chosen from `Typeset as`.
#[derive(Clone, Debug, PartialEq)]
pub enum Typeset {
    As(PresetId),
    Edit,
}

/// Where the bar's parts were drawn last frame.
#[derive(Clone, Copy, Debug)]
pub struct Rects {
    /// The sidebar toggle, the bar's first control.
    pub sidebar: Rect,
    pub search: Rect,
    pub menu: Rect,
    /// The close button; nothing on macOS, which has its own.
    pub close: Rect,
}

impl Default for Rects {
    fn default() -> Self {
        Self {
            sidebar: Rect::NOTHING,
            search: Rect::NOTHING,
            menu: Rect::NOTHING,
            close: Rect::NOTHING,
        }
    }
}

/// What the reader did in the bar this frame.
pub struct Output {
    /// From the sidebar toggle and the menu.
    pub actions: Vec<Action>,
    /// Enter (true) or Shift+Enter (false) was pressed in the search field:
    /// go to the next or the previous hit.
    pub step: Option<bool>,
    /// Esc was pressed in the search field.
    pub cancelled: bool,
    /// The search field lost focus some other way, e.g. a click elsewhere.
    pub left: bool,
    /// The search field has focus.
    pub focused: bool,
    /// A recently opened file was chosen.
    pub recent: Option<PathBuf>,
    /// A typeset preset was chosen for the document.
    pub preset: Option<PresetId>,
    pub rects: Rects,
}

/// "3 / 10 · 106 %" for `page` (from 0) of `count` at `scale`, with the page's
/// label if it has one: "61 (79 / 300) · 106 %".
pub fn status_text(numbers: &PageNumbers, page: usize, count: usize, scale: f32) -> String {
    let position = numbers.title_bar(page, count);
    format!("{position} · {} %", (scale * 100.0).round())
}

/// The bar's panel along the window's top, with `contents` in it.
pub fn panel<R>(ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let frame = theme::Theme::current(ui.ctx()).frame(
        ui.ctx().theme(),
        theme::Surface::TitleBar,
        ui.style(),
    );
    egui::Panel::top("titlebar")
        .exact_size(TITLE_BAR_HEIGHT)
        .frame(frame)
        .show(ui, contents)
        .inner
}

/// Draws the bar of a window with no document yet, or none to come: its
/// `name`, and what moves, sizes and closes the window.
pub fn show_plain(ui: &mut egui::Ui, name: &str) {
    let full = ui.max_rect();
    let (maximized, _) = background(ui);
    let row = Rect::from_min_size(full.min, vec2(full.width(), TITLE_BAR_HEIGHT));
    let row = egui::UiBuilder::new()
        .max_rect(row)
        .layout(Layout::right_to_left(Align::Center));
    ui.scope_builder(row, |ui| {
        if !cfg!(target_os = "macos") {
            window_buttons(ui, maximized);
        }
        let mut rest = ui.available_rect_before_wrap();
        if cfg!(target_os = "macos") {
            rest.min.x += TRAFFIC_LIGHTS_INSET;
        }
        paint_title(ui, rest, full.center().x, name, "");
    });
}

/// The bar under its controls, called before they are added: a drag moves
/// the window, a double-click maximizes it. Whether the window is
/// maximized, and fullscreen.
fn background(ui: &mut egui::Ui) -> (bool, bool) {
    let full = ui.max_rect();
    let (maximized, fullscreen) = ui.input(|i| {
        let viewport = i.viewport();
        (
            viewport.maximized.unwrap_or(false),
            viewport.fullscreen.unwrap_or(false),
        )
    });
    // Added before the controls, so they take presses first: what reaches
    // this is the empty part of the bar. Not focusable
    // (`Sense::click_and_drag()` is): focused, it would take the arrow keys
    // from scrolling.
    let background = ui.interact(
        full,
        ui.scope_id().with("background"),
        Sense::CLICK | Sense::DRAG,
    );
    // A drag from the window's edge, along the bar's top or ends, is the
    // resize `frame::resize_edges` began on the press: moving the window
    // too could start a move once the resize ends (a lost release on
    // X11). Judged where the press was, as the drag starts some points
    // away.
    let pressed_on_edge = ui
        .input(|i| i.pointer.press_origin())
        .is_some_and(|at| frame::in_resize_band(ui.ctx(), at));
    if background.drag_started_by(egui::PointerButton::Primary) && !pressed_on_edge {
        ui.send_viewport_cmd(ViewportCommand::StartDrag);
    }
    // A double-click on the window's edge, along the bar's top, resizes
    // twice, as under mutter: the edge isn't title bar.
    let on_edge = background
        .interact_pointer_pos()
        .is_some_and(|at| frame::in_resize_band(ui.ctx(), at));
    if background.double_clicked() && !on_edge {
        ui.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }
    (maximized, fullscreen)
}

/// Draws the bar's contents into `ui`, the title bar panel. `focus` puts the
/// cursor in the search field.
pub fn show(ui: &mut egui::Ui, bar: &Bar, search: &mut String, focus: bool) -> Output {
    let mut output = Output {
        actions: vec![],
        step: None,
        cancelled: false,
        left: false,
        focused: false,
        recent: None,
        preset: None,
        rects: Rects::default(),
    };
    let full = ui.max_rect();
    let (maximized, fullscreen) = background(ui);

    // Centred in the whole bar, as macOS centres its window buttons: the
    // panel keeps its last point for the separator line below.
    let row = Rect::from_min_size(full.min, vec2(full.width(), TITLE_BAR_HEIGHT));
    let row = egui::UiBuilder::new()
        .max_rect(row)
        .layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(row, |ui| {
        if cfg!(target_os = "macos") {
            // In fullscreen, with no window buttons, as far in as the
            // menu is from the right.
            ui.add_space(if fullscreen {
                SIDE_INSET
            } else {
                TRAFFIC_LIGHTS_INSET
            });
        }
        let toggle =
            theme::hover_text(
            ui.add_enabled_ui(!bar.inert, |ui| {
                icon_button(ui, "Sidebar", Some(bar.sidebar.open), paint_sidebar_icon)
            })
            .inner,
            "Sidebar (F9)",
        );
        output.rects.sidebar = toggle.rect;
        if toggle.clicked() {
            output.actions.push(Action::ToggleSidebar);
        }

        let width = if bar.sidebar.open {
            // Ends where the sidebar ends, so it sits above the results.
            let right = full.left() + bar.sidebar.width;
            right - ui.cursor().left() - ui.spacing().item_spacing.x
        } else {
            SEARCH_HIDDEN_WIDTH
        };
        let field = theme::scope(ui, theme::Role::Input, |ui| {
            if bar.inert {
                ui.disable();
            }
            // The native input height is taller than the compact title bar allows.
            ui.spacing_mut().interact_size.y = SEARCH_HEIGHT;
            ui.add(
                egui::TextEdit::singleline(search)
                    .hint_text("Search")
                    .desired_width(width.max(SEARCH_MIN_WIDTH))
                    .min_size(vec2(0.0, SEARCH_HEIGHT))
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
        if field.lost_focus() && enter {
            output.step = Some(!shift);
            // Stays in the field: Enter will step through hits.
            field.request_focus();
        }
        output.cancelled = field.lost_focus() && escape;
        // Not when focus is being given back, as after Esc clears the field.
        output.left = field.lost_focus() && !enter && !escape && !focus;
        output.focused = field.has_focus();
        if focus {
            field.request_focus();
            // Selected, so typing replaces the last query.
            let mut state = TextEditState::load(ui.ctx(), field.id).unwrap_or_default();
            let all = CCursorRange::two(CCursor::new(0), CCursor::new(search.chars().count()));
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), field.id);
        }
        output.rects.search = field.rect;
        counter(ui, bar);

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if cfg!(target_os = "macos") {
                ui.add_space(SIDE_INSET);
            } else {
                output.rects.close = window_buttons(ui, maximized);
                ui.add_space(ui.spacing().item_spacing.x * 2.0);
            }
            let menu_button = ui
                .add_enabled_ui(!bar.inert, |ui| icon_button(ui, "Menu", None, paint_menu_icon))
                .inner;
            let menu_button = theme::hover_text(menu_button, "Menu");
            output.rects.menu = menu_button.rect;
            let menu_theme = theme::Theme::current(ui.ctx());
            let mode = ui.ctx().theme();
            egui::Popup::menu(&menu_button)
                .style(move |style: &mut egui::Style| {
                    egui::menu::menu_style(&mut *style);
                    menu_theme.apply_role(mode, style, theme::Role::Menu);
                })
                .show(|ui| {
                    // A long menu in a short window scrolls instead of
                    // running past the window's edge, where its last
                    // entries could not be reached. The room runs from
                    // where the popup belongs to the window's bottom: it
                    // hangs below the button, so the window's height
                    // would overstate it and egui would pull the popup up
                    // over the title bar. On the first, invisible frame
                    // egui sizes the popup from a guessed area and may
                    // already have pushed it up; measure from the button
                    // then, or a window shorter than the guess keeps it
                    // pushed up for good.
                    let margin = egui::Frame::popup(ui.style()).total_margin();
                    let top = ui
                        .max_rect()
                        .top()
                        .max(menu_button.rect.bottom() + margin.top);
                    let room = (ui.ctx().content_rect().bottom() - top - margin.bottom)
                        .max(MENU_LOWEST_ROOM);
                    ui.set_max_height(room);
                    egui::ScrollArea::vertical()
                        .max_height(room)
                        .auto_shrink([true, true])
                        .show(ui, |ui| {
                            menu_entries(
                                ui,
                                bar,
                                fullscreen,
                                &mut output.actions,
                                &mut output.preset,
                                &mut output.recent,
                            );
                        });
                });

            let rest = ui.available_rect_before_wrap();
            paint_title(ui, rest, full.center().x, bar.name, &bar.status);
        });
    });
    output
}

/// The match counter, or what it is short for where there is room, unless
/// the results in the sidebar say that.
fn counter(ui: &mut egui::Ui, bar: &Bar) {
    if bar.counter.is_empty() {
        return;
    }
    let Some(means) = bar.counter_means.as_deref() else {
        ui.weak(&bar.counter);
        return;
    };
    let room = ui.available_width() - LEFT_BY_COUNTER;
    let listed = bar.sidebar.open && bar.sidebar.tab == SidebarTab::Results;
    if !listed && width_of(ui)(means) <= room {
        ui.weak(means);
        return;
    }
    let short = theme::hover_text(ui.weak(&bar.counter), means);
    // A label is known by its value.
    ui.ctx()
        .accesskit_node_builder(short.id, |node| node.set_value(means));
}

/// The mark beside a checked menu entry. Not the heavy ✔: SF Pro has
/// none, so egui fell back to its own emoji font, whose thin ✔ shows grey
/// whatever its colour. SF Pro has ✓, drawn in the labels' own face.
pub(crate) const MARK: &str = "✓";

/// How egui draws the menu entry added next to `ui`: at rest, highlighted
/// under the pointer, or pressed or reached with the keyboard. It asks the
/// response egui asks for the entry's fill, so a colour taken from this
/// changes in the same frame as the fill.
fn next_look(ui: &egui::Ui) -> egui::style::WidgetVisuals {
    let widgets = &ui.visuals().widgets;
    ui.ctx()
        .read_response(ui.next_auto_id())
        .map_or(widgets.inactive, |response| *widgets.style(&response))
}

/// The mark of the menu entry added next to `ui`. One that isn't `checked`
/// is transparent: it holds the room, so the labels line up.
pub(crate) fn mark(ui: &egui::Ui, checked: bool) -> RichText {
    // The label's colour made solid: macOS draws its labels in 85% white
    // or black, and the thin mark in the same grey all but disappears.
    RichText::new(MARK).color(if checked {
        next_look(ui).text_color().to_opaque()
    } else {
        Color32::TRANSPARENT
    })
}

/// The menu entry added next to `ui`: its mark, its label and its key
/// `shortcut`, if it has one. The label has no colour of its own, so egui
/// gives it the one that goes with the entry's fill. The key is muted at
/// rest, as egui draws it; the muted colour is made for the menu's
/// background, so on a highlight the key has the label's.
pub(crate) fn entry(
    ui: &egui::Ui,
    checked: bool,
    label: &str,
    shortcut: &str,
) -> egui::Button<'static> {
    let button = egui::Button::new((mark(ui, checked), RichText::new(label)));
    if shortcut.is_empty() {
        return button;
    }
    let look = next_look(ui);
    let mut key = RichText::new(shortcut);
    if look != ui.visuals().widgets.inactive {
        key = key.color(look.text_color());
    }
    button.shortcut_text(key)
}

/// Tells a screen reader what the menu entry drawn as `response` is: its
/// `label`, then its key unless `shortcut` is empty, but not the mark,
/// which is in every entry's text whether it shows or not; and whether it
/// is `on`, `None` for an entry that can't be. The key is in the name since
/// AccessKit's adapters don't pass on a node's keyboard shortcut; that is
/// left unset, or the key would be heard twice if they began to. Only the
/// tree is told: egui's own events, which nothing here reads, keep the text
/// as drawn.
pub(crate) fn name_entry(response: &Response, label: &str, shortcut: &str, on: Option<bool>) {
    response.ctx.accesskit_node_builder(response.id, |node| {
        if shortcut.is_empty() {
            node.set_label(label);
        } else {
            node.set_label(format!("{label} {shortcut}"));
        }
        if let Some(on) = on {
            node.set_toggled(on.into());
        }
    });
}

fn menu_entries(
    ui: &mut egui::Ui,
    bar: &Bar,
    fullscreen: bool,
    actions: &mut Vec<Action>,
    preset: &mut Option<PresetId>,
    recent: &mut Option<PathBuf>,
) {
    let platform = if cfg!(target_os = "macos") {
        Platform::Mac
    } else {
        Platform::Other
    };
    for (i, section) in menu().iter().enumerate() {
        if i > 0 {
            ui.separator();
        }
        for entry in section {
            let checked = match entry.check {
                Some(Check::Continuous) => bar.continuous,
                Some(Check::Dual) => bar.dual,
                Some(Check::OddLeft) => bar.odd_left,
                Some(Check::Gapless) => bar.gapless,
                Some(Check::ScaleToFit) => bar.scale_to_fit,
                Some(Check::Notes) => bar.notes,
                Some(Check::Sidebar) => bar.sidebar.open,
                Some(Check::SelectTool) => bar.select_tool,
                Some(Check::Fullscreen) => fullscreen,
                None => false,
            };
            let shortcut = bar
                .keymap
                .key_for(entry.action)
                .map(|press| shortcut_label(press, platform))
                .unwrap_or_default();
            let response = ui.add(self::entry(ui, checked, entry.label, &shortcut));
            let on = entry.check.map(|_| checked);
            name_entry(&response, entry.label, &shortcut, on);
            if response.clicked() {
                actions.push(entry.action);
            }
        }
        // Under how the pages are laid out, as in the page menu.
        if section
            .iter()
            .any(|entry| entry.check == Some(Check::Continuous))
            && let Some(offered) = bar.typeset_as
        {
            match typeset_submenu(ui, offered) {
                Some(Typeset::As(id)) => *preset = Some(id),
                Some(Typeset::Edit) => actions.push(Action::EditPresets),
                None => {}
            }
        }
        // Right under Open…, as the File menu has them, and in the same
        // section, so no rule separates them.
        if i == 0 {
            recent_submenu(ui, bar, actions, recent);
        }
    }
}

/// "Open Recent" and the files behind it: the whole names, as the
/// system's own recents show them, and "Clear recent" under them. With
/// none, the entry is there but offers nothing.
fn recent_submenu(
    ui: &mut egui::Ui,
    bar: &Bar,
    actions: &mut Vec<Action>,
    recent: &mut Option<PathBuf>,
) {
    // The same invisible mark the other entries have, so the labels line
    // up.
    let mark = mark(ui, false);
    let entries = noido_core::recent(bar.recent);
    let room = label_room(ui, &mark);
    let width_of = width_of(ui);
    ui.add_enabled_ui(!entries.is_empty(), |ui| {
        let files = ui.menu_button((mark, "Open Recent"), |ui| {
            for entry in &entries {
                let name = noido_core::elide_to_width(&entry.label, room, &width_of);
                let button = ui
                    .add(self::entry(ui, false, &name, ""))
                    // A name cut by the screen still says where the file is.
                    .on_hover_text(entry.path.display().to_string());
                name_entry(&button, &entry.label, "", None);
                if button.clicked() {
                    *recent = Some(entry.path.clone());
                    ui.close();
                }
            }
            if entries.is_empty() {
                return;
            }
            ui.separator();
            let clear = ui.add(self::entry(ui, false, "Clear recent", ""));
            name_entry(&clear, "Clear recent", "", None);
            if clear.clicked() {
                actions.push(Action::ClearRecent);
                ui.close();
            }
        });
        name_entry(&files.response, "Open Recent", "", None);
    });
}

/// "Typeset as" and the presets behind it, the document's checked, with
/// "Edit presets…" under them.
pub(crate) fn typeset_submenu(ui: &mut egui::Ui, offered: &TypesetAs) -> Option<Typeset> {
    let room = label_room(ui, &mark(ui, false));
    let width_of = width_of(ui);
    let screen = ui.ctx().content_rect().height();
    let submenu = ui.menu_button((mark(ui, false), "Typeset as"), |ui| {
        let mut chosen = None;
        // Room for "Edit presets…" under the list, however long that is.
        let row = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
        egui::ScrollArea::vertical()
            .max_height((screen - 4.0 * row).max(2.0 * row))
            .show(ui, |ui| {
                name_group(ui, "Typeset as");
                for preset in offered.presets.all() {
                    let name = noido_core::elide_to_width(&preset.name, room, &width_of);
                    let current = preset.id == offered.current;
                    let mut response = ui.add(entry(ui, current, &name, ""));
                    if name != preset.name {
                        response = response.on_hover_text(&preset.name);
                    }
                    name_entry(&response, &preset.name, "", Some(current));
                    one_of_several(&response);
                    if response.clicked() {
                        chosen = Some(Typeset::As(preset.id.clone()));
                        ui.close();
                    }
                }
            });
        ui.separator();
        let label = "Edit presets…";
        let edit = ui.add(entry(ui, false, label, ""));
        name_entry(&edit, label, "", None);
        if edit.clicked() {
            chosen = Some(Typeset::Edit);
            ui.close();
        }
        chosen
    });
    name_entry(&submenu.response, "Typeset as", "", None);
    submenu.inner.flatten()
}

/// How wide a label in the submenu may be, so that the submenu, which
/// opens beside the menu `ui` is drawing in, does not reach over the menu
/// nor past the screen's edge.
fn label_room(ui: &egui::Ui, mark: &RichText) -> f32 {
    let menu = ui.max_rect();
    let screen = ui.ctx().content_rect();
    let beside = (menu.left() - screen.left()).max(screen.right() - menu.right());
    let frame = egui::Frame::menu(ui.style()).total_margin();
    let spacing = ui.spacing().item_spacing.x;
    // The mark and the arrow on either side of the label, the frame
    // around them, and the gap egui leaves between the two popups: half
    // a frame each, and its own.
    let arrow = ui.spacing().icon_width + spacing;
    let gap = (frame.left + frame.right) * 0.5 + SUBMENU_GAP;
    let chrome = frame.left + frame.right + width_of(ui)(mark.text()) + spacing * 2.0 + arrow;
    // A little to spare: a submenu that misses the room by a hair opens
    // on the other side, over the menu instead.
    (beside - chrome - gap - SLACK).max(0.0)
}

/// The space egui leaves between a menu and its submenu, at least.
const SUBMENU_GAP: f32 = 2.0;
/// Room kept spare so the submenu is not placed on the menu's side.
const SLACK: f32 = 8.0;

/// How wide `text` is drawn in the menu's own text.
fn width_of(ui: &egui::Ui) -> impl Fn(&str) -> f32 + use<> {
    let font = ui.style().text_styles[&egui::TextStyle::Button].clone();
    let color = ui.visuals().widgets.inactive.fg_stroke.color;
    let ctx = ui.ctx().clone();
    move |text: &str| {
        let galley =
            ctx.fonts_mut(|fonts| fonts.layout_no_wrap(text.to_owned(), font.clone(), color));
        galley.rect.width()
    }
}

/// The name, elided to fit, followed by the muted page and zoom; centred on
/// `centre` (the window's centre) where `rect` allows.
fn paint_title(ui: &egui::Ui, rect: Rect, centre: f32, name: &str, status: &str) {
    let status = WidgetText::from(RichText::new(status).weak()).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Body,
    );
    let name_width = (rect.width() - status.size().x - STATUS_GAP).max(0.0);
    let name = WidgetText::from(name).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        name_width,
        TextStyle::Body,
    );
    let total = name.size().x + STATUS_GAP + status.size().x;
    let left = (centre - total / 2.0).clamp(rect.left(), (rect.right() - total).max(rect.left()));
    let painter = ui.painter_at(rect);
    let palette = theme::Theme::current(ui.ctx()).palette(ui.ctx().theme());
    let top = |height: f32| rect.center().y - height / 2.0;
    let status_left = left + name.size().x + STATUS_GAP;
    painter.galley(pos2(left, top(name.size().y)), name, palette.title_text);
    painter.galley(
        pos2(status_left, top(status.size().y)),
        status,
        palette.muted,
    );
}

/// Minimise, maximise or restore, and close, right to left from the bar's
/// right end; returns the close button's rect.
fn window_buttons(ui: &mut egui::Ui, maximized: bool) -> Rect {
    let close = theme::hover_text(icon_button(ui, "Close", None, paint_close_icon), "Close");
    let palette = theme::Theme::current(ui.ctx()).palette(ui.ctx().theme());
    if close.hovered() {
        // Redrawn in the danger colour over the plain hover.
        ui.painter().rect_filled(
            close.rect,
            ui.visuals().widgets.hovered.corner_radius,
            palette.danger,
        );
        paint_close_icon(ui.painter(), close.rect.shrink(8.0), palette.danger_text);
    }
    if close.clicked() {
        ui.send_viewport_cmd(ViewportCommand::Close);
    }
    let (paint, hint): (fn(&Painter, Rect, Color32), _) = if maximized {
        (paint_restore_icon, "Restore")
    } else {
        (paint_maximise_icon, "Maximise")
    };
    if theme::hover_text(icon_button(ui, hint, None, paint), hint).clicked() {
        ui.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }
    if theme::hover_text(
        icon_button(ui, "Minimise", None, paint_minimise_icon),
        "Minimise",
    )
    .clicked()
    {
        ui.send_viewport_cmd(ViewportCommand::Minimized(true));
    }
    close.rect
}

/// A square button with a painted icon, as wide as the bar's own buttons,
/// with `label` and `on` as [`crate::icons::button`] takes them. A drag
/// that starts on one isn't passed on to the bar underneath, which would
/// move the window.
fn icon_button(
    ui: &mut egui::Ui,
    label: &str,
    on: Option<bool>,
    paint: impl FnOnce(&Painter, Rect, Color32),
) -> Response {
    crate::icons::button(ui, ui.next_auto_id(), label, ICON_BUTTON, on, paint)
}

/// A panel outline with a bar down its left side.
fn paint_sidebar_icon(painter: &Painter, rect: Rect, colour: Color32) {
    let stroke = Stroke::new(1.5, colour);
    painter.rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
    let x = rect.left() + rect.width() * 0.35;
    painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], stroke);
}

/// Three horizontal lines.
fn paint_menu_icon(painter: &Painter, rect: Rect, colour: Color32) {
    let stroke = Stroke::new(1.5, colour);
    for y in [rect.top() + 2.0, rect.center().y, rect.bottom() - 2.0] {
        painter.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], stroke);
    }
}

fn paint_close_icon(painter: &Painter, rect: Rect, colour: Color32) {
    let stroke = Stroke::new(1.5, colour);
    let rect = rect.shrink(1.0);
    painter.line_segment([rect.left_top(), rect.right_bottom()], stroke);
    painter.line_segment([rect.right_top(), rect.left_bottom()], stroke);
}

fn paint_maximise_icon(painter: &Painter, rect: Rect, colour: Color32) {
    let stroke = Stroke::new(1.5, colour);
    painter.rect_stroke(rect.shrink(1.0), 1.0, stroke, egui::StrokeKind::Inside);
}

/// Two overlapping squares.
fn paint_restore_icon(painter: &Painter, rect: Rect, colour: Color32) {
    let stroke = Stroke::new(1.5, colour);
    let side = rect.width() * 0.75;
    let front = Rect::from_min_size(pos2(rect.left(), rect.bottom() - side), vec2(side, side));
    let back = front.translate(vec2(rect.width() - side, side - rect.height()));
    painter.line_segment([back.left_top(), back.right_top()], stroke);
    painter.line_segment([back.right_top(), back.right_bottom()], stroke);
    painter.rect_stroke(front, 1.0, stroke, egui::StrokeKind::Inside);
}

fn paint_minimise_icon(painter: &Painter, rect: Rect, colour: Color32) {
    let stroke = Stroke::new(1.5, colour);
    let y = rect.bottom() - 2.0;
    painter.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], stroke);
}
