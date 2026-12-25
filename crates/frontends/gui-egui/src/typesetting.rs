//! The Typesetting page: where typeset presets are made and changed. A
//! window over the document, which isn't dimmed and can be scrolled behind
//! it, to judge a preset by.

use eframe::egui;
use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use noido_core::{
    CODE_FONT, Field, HEADING_FONTS, PAPERS, Preset, PresetId, Presets, TEXT_FONTS, TextKind,
    Typography,
};
use noido_settings::{Change, fresh_id};

use crate::theme;

const LIST_WIDTH: f32 = 150.0;
/// The most a list takes before it scrolls.
const LIST_HEIGHT: f32 = 300.0;
const FIELDS_WIDTH: f32 = 350.0;
/// The width of the name and of the lists of fonts.
const FIELD_WIDTH: f32 = 220.0;
/// The room the page leaves at the window's edges.
const CLEAR: f32 = 16.0;
/// The radius of the dot that marks the document's preset, and what it
/// means.
const DOT: f32 = 3.5;
const IN_USE: &str = "used by this document";
/// How far a value goes per point dragged.
const MM_PER_POINT: f64 = 0.25;
const PT_PER_POINT: f64 = 0.05;

/// The page's window.
pub fn id() -> egui::Id {
    egui::Id::unique("typesetting")
}

/// The open Typesetting page.
pub struct Page {
    selected: PresetId,
    /// What is being typed or dragged: in no preset until its field is let
    /// go or left.
    draft: Option<Draft>,
    /// Asking whether to delete the selected preset.
    deleting: bool,
    /// The selected preset is new: its name is to be typed over.
    naming: bool,
    /// Why the last change couldn't be saved.
    pub error: Option<String>,
}

/// A value of the selected preset.
#[derive(Clone, Debug, PartialEq)]
enum Draft {
    Name(String),
    Number(Field, f64),
}

#[derive(Default)]
pub struct Output {
    pub changes: Vec<Change>,
    /// Typeset the document by this one.
    pub use_for_document: Option<PresetId>,
    /// Write the presets over a file that can't be used.
    pub replace_file: bool,
    pub close: bool,
}

/// How the open document is typeset.
pub struct Document {
    /// The preset it is typeset by.
    pub in_use: PresetId,
    /// It names that one itself; else the one it names is gone, and this is
    /// the default.
    pub chosen: bool,
}

impl Page {
    pub fn open(selected: PresetId) -> Self {
        Self {
            selected,
            draft: None,
            deleting: false,
            naming: false,
            error: None,
        }
    }

    /// The change being typed or dragged, if there is one.
    pub fn pending(&self, presets: &Presets) -> Option<Change> {
        let old = presets.get(&self.selected)?;
        let mut new = old.clone();
        match self.draft.as_ref()? {
            Draft::Name(name) => new.name = name.trim().to_owned(),
            // A field that was only passed through holds the value as it is
            // shown: writing that back would round it.
            Draft::Number(field, value) if shown(*value) == shown(old.typography.get(*field)) => {}
            Draft::Number(field, value) => new.typography.set(*field, *value),
        }
        (new != *old && !new.name.is_empty()).then(|| Change::Edit {
            old: old.clone(),
            new,
        })
    }

    fn select(&mut self, id: PresetId) {
        self.selected = id;
        self.draft = None;
        self.deleting = false;
        self.naming = false;
    }
}

/// `value` in tenths, as the page shows it.
fn shown(value: f64) -> f64 {
    (value * 10.0).round()
}

/// Shows the page. `document` is the open document, if it is one that is
/// typeset; `trouble` is why `presets.toml` can't be used.
pub fn show(
    page: &mut Page,
    ctx: &egui::Context,
    presets: &Presets,
    document: Option<&Document>,
    trouble: Option<&str>,
) -> Output {
    let mut output = Output::default();
    // Deleted by another noido, or in another window.
    if presets.get(&page.selected).is_none() {
        page.select(PresetId::pocketbook());
    }
    // Esc closes a dialog or a list over the page first.
    let covered = ctx.memory(|m| m.top_modal_layer().is_some()) || egui::Popup::is_any_open(ctx);
    let escape = !covered && ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let window = ctx.content_rect();
    let frame =
        theme::Theme::current(ctx).frame(ctx.theme(), theme::Surface::Dialog, &ctx.global_style());
    let room = window.height() - frame.total_margin().sum().y - 2.0 * CLEAR;
    egui::Window::new("Typesetting")
        .id(id())
        .title_bar(false)
        .resizable(false)
        // As high as what it shows, up to the window's height.
        .default_height(room)
        // Over the pages for the wheel too, as the menus are.
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(window.center())
        .constrain_to(window)
        .frame(frame)
        .show(ctx, |ui| {
            theme::scope(ui, theme::Role::Dialog, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(room.max(0.0))
                    .show(ui, |ui| {
                        contents(ui, page, presets, document, trouble, &mut output);
                    });
            });
        });
    if page.deleting {
        ask_to_delete(ctx, page, presets, &mut output);
    }
    if escape {
        output.close = true;
    }
    if output.close {
        output.changes.extend(page.pending(presets));
        page.draft = None;
    }
    output
}

fn contents(
    ui: &mut egui::Ui,
    page: &mut Page,
    presets: &Presets,
    document: Option<&Document>,
    trouble: Option<&str>,
    output: &mut Output,
) {
    let gap = ui.spacing().item_spacing.x;
    ui.set_width(LIST_WIDTH + FIELDS_WIDTH + 2.0 * gap);
    ui.heading("Typesetting");
    ui.add_space(8.0);
    let Some(stored) = presets.get(&page.selected).cloned() else {
        return;
    };
    let mut select = None;
    let mut in_use = false;
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(LIST_WIDTH);
            egui::ScrollArea::vertical()
                .id_salt("presets")
                .max_height(LIST_HEIGHT)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    crate::rotation_menu::name_group(ui, "Presets");
                    ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                        for preset in presets.all() {
                            if list_row(ui, preset, page, document).clicked() {
                                select = Some(preset.id.clone());
                            }
                        }
                    });
                });
        });
        ui.add_space(gap);
        ui.vertical(|ui| {
            ui.set_width(FIELDS_WIDTH);
            in_use = Fields {
                page,
                presets,
                stored: &stored,
                output,
                in_use: false,
            }
            .show(ui);
        });
    });
    let copied = Preset {
        typography: with_draft(page, &stored),
        ..stored.clone()
    };
    if !in_use {
        // Let go, or left.
        output.changes.extend(page.pending(presets));
        page.draft = None;
    }
    if let Some(id) = select {
        output.changes.extend(page.pending(presets));
        page.select(id);
    }

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let new = ui.button("New").clicked();
        let copy = ui.button("Copy").clicked();
        if new || copy {
            output.changes.extend(page.pending(presets));
            let id = fresh_id();
            output.changes.push(Change::Add(if copy {
                Preset {
                    id: id.clone(),
                    ..copied
                }
            } else {
                Preset {
                    id: id.clone(),
                    name: "New preset".to_owned(),
                    typography: Typography::a4(),
                }
            }));
            page.select(id);
            page.naming = true;
        }
        let own = !stored.id.is_built_in();
        if ui.add_enabled(own, egui::Button::new("Delete")).clicked() {
            page.deleting = true;
        }
        if let Some(document) = document {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let button = egui::Button::new("Use for this document");
                let own = document.chosen && document.in_use == stored.id;
                if ui.add_enabled(!own, button).clicked() {
                    output.use_for_document = Some(stored.id.clone());
                }
            });
        }
    });
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        for kind in [TextKind::Epub, TextKind::Markdown] {
            let label = ui.label(name_of(kind));
            let current = presets.default_for(kind);
            let name = presets.get(current).map_or("", |preset| &preset.name);
            let list = egui::ComboBox::from_id_salt(name_of(kind))
                .width(130.0)
                .truncate()
                .selected_text(name)
                .show_ui(ui, |ui| {
                    for preset in presets.all() {
                        let chosen = preset.id == *current;
                        if ui.selectable_label(chosen, &preset.name).clicked() && !chosen {
                            let change = Change::Default(kind, preset.id.clone());
                            output.changes.push(change);
                        }
                    }
                });
            list.response.labelled_by(label.id);
        }
    });
    let error = ui.visuals().error_fg_color;
    if let Some(trouble) = trouble {
        ui.add_space(8.0);
        ui.colored_label(
            error,
            format!(
                "Can't use {trouble}. What you change here is not saved over it unless you \
                 replace it."
            ),
        );
        output.replace_file = ui.button("Replace it").clicked();
    }
    if let Some(why) = &page.error {
        ui.add_space(8.0);
        ui.colored_label(error, why);
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if document.is_some() {
            let (_, space) = ui.allocate_space(egui::vec2(2.0 * DOT, ui.spacing().interact_size.y));
            ui.painter()
                .circle_filled(space.center(), DOT, ui.visuals().weak_text_color());
            ui.weak(IN_USE);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            output.close |= ui.button("Close").clicked();
        });
    });
}

/// A preset in the list, marked if the document is typeset by it.
fn list_row(
    ui: &mut egui::Ui,
    preset: &Preset,
    page: &Page,
    document: Option<&Document>,
) -> egui::Response {
    let selected = preset.id == page.selected;
    let mut row = egui::Button::selectable(selected, &preset.name).truncate();
    let in_use = document.is_some_and(|document| document.in_use == preset.id);
    if in_use {
        // Room for the dot.
        row = row.right_text("    ");
    }
    let response = ui.add(row);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, selected, &preset.name)
    });
    if in_use {
        // Painted: not every font has such a mark.
        let at = response.rect.right_center() - egui::vec2(4.0 * DOT, 0.0);
        let colour = if selected {
            ui.visuals().selection.stroke.color
        } else {
            ui.visuals().text_color()
        };
        ui.painter().circle_filled(at, DOT, colour);
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description(IN_USE));
    }
    response
}

/// The preset's values with what is being typed or dragged.
fn with_draft(page: &Page, stored: &Preset) -> Typography {
    let mut typography = stored.typography.clone();
    if let Some(Draft::Number(field, value)) = page.draft
        && shown(value) != shown(typography.get(field))
    {
        typography.set(field, value);
    }
    typography
}

/// What the list for the default of `kind` is called.
fn name_of(kind: TextKind) -> &'static str {
    match kind {
        TextKind::Epub => "New EPUBs",
        TextKind::Markdown => "New markdown",
    }
}

/// The values of the selected preset.
struct Fields<'a> {
    page: &'a mut Page,
    presets: &'a Presets,
    stored: &'a Preset,
    output: &'a mut Output,
    /// The field of the draft is still dragged, or has the keys.
    in_use: bool,
}

impl Fields<'_> {
    /// Whether the draft's field is still in use.
    fn show(mut self, ui: &mut egui::Ui) -> bool {
        let own = !self.stored.id.is_built_in();
        ui.add_enabled_ui(own, |ui| {
            egui::Grid::new("fields").num_columns(2).show(ui, |ui| {
                let label = ui.label("Name");
                self.name(ui, &label);
                ui.end_row();
                let label = ui.label("Paper");
                ui.horizontal(|ui| {
                    self.papers(ui, &label);
                    self.number(ui, Field::Width, "Paper width");
                    let times = ui.label("×");
                    ui.ctx()
                        .accesskit_node_builder(times.id, |node| node.set_value("by"));
                    self.number(ui, Field::Height, "Paper height");
                });
                ui.end_row();
                ui.label("Margins");
                ui.horizontal(|ui| {
                    self.side(ui, "top", Field::Top, "Top margin");
                    self.side(ui, "bottom", Field::Bottom, "Bottom margin");
                });
                ui.end_row();
                ui.allocate_space(egui::Vec2::ZERO);
                ui.horizontal(|ui| {
                    self.side(ui, "left", Field::Left, "Left margin");
                    self.side(ui, "right", Field::Right, "Right margin");
                });
                ui.end_row();
                let label = ui.label("Text");
                self.fonts(ui, &label, &TEXT_FONTS, |t| &mut t.text);
                ui.end_row();
                let label = ui.label("Headings");
                self.fonts(ui, &label, &HEADING_FONTS, |t| &mut t.headings);
                ui.end_row();
                ui.label("Code");
                ui.label(CODE_FONT);
                ui.end_row();
                ui.label("Size");
                ui.horizontal(|ui| {
                    self.number(ui, Field::Size, "Text size");
                    ui.label("on lines of");
                    self.number(ui, Field::Leading, "Line spacing");
                });
                ui.end_row();
            });
        });
        // Its room is kept, so that the page doesn't change height.
        ui.add_space(4.0);
        let hint = egui::RichText::new("Copy this preset to change it.").weak();
        ui.add_visible(!own, egui::Label::new(hint));
        self.in_use
    }

    fn typography(&self) -> Typography {
        with_draft(self.page, self.stored)
    }

    /// Takes in what was typed or dragged; the draft of another field is
    /// done with.
    fn set_draft(&mut self, draft: Draft) {
        let same = match (&self.page.draft, &draft) {
            (Some(Draft::Name(_)), Draft::Name(_)) | (None, _) => true,
            (Some(Draft::Number(old, _)), Draft::Number(new, _)) => old == new,
            _ => false,
        };
        if !same {
            self.output.changes.extend(self.page.pending(self.presets));
        }
        self.page.draft = Some(draft);
    }

    /// Changes the preset at once.
    fn edit(&mut self, change: impl FnOnce(&mut Typography)) {
        let mut typography = self.typography();
        change(&mut typography);
        if typography != self.stored.typography {
            self.output.changes.push(Change::Edit {
                old: self.stored.clone(),
                new: Preset {
                    typography,
                    ..self.stored.clone()
                },
            });
        }
    }

    fn name(&mut self, ui: &mut egui::Ui, label: &egui::Response) {
        let mut name = match &self.page.draft {
            Some(Draft::Name(name)) => name.clone(),
            _ => self.stored.name.clone(),
        };
        let field = theme::scope(ui, theme::Role::Input, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut name)
                    .desired_width(FIELD_WIDTH)
                    .align(egui::Align2::LEFT_CENTER),
            )
        })
        .labelled_by(label.id);
        if std::mem::take(&mut self.page.naming) {
            field.request_focus();
            let mut state = TextEditState::load(ui.ctx(), field.id).unwrap_or_default();
            let all = CCursorRange::two(CCursor::new(0), CCursor::new(name.chars().count()));
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), field.id);
        }
        if field.changed() {
            self.set_draft(Draft::Name(name));
        }
        if matches!(self.page.draft, Some(Draft::Name(_))) {
            self.in_use |= field.has_focus();
        }
    }

    fn side(&mut self, ui: &mut egui::Ui, label: &str, field: Field, name: &str) {
        ui.label(label);
        self.number(ui, field, name);
    }

    fn number(&mut self, ui: &mut egui::Ui, field: Field, name: &str) {
        let mut value = match self.page.draft {
            Some(Draft::Number(drafted, value)) if drafted == field => value,
            _ => self.typography().get(field),
        };
        let (speed, unit) = match field {
            Field::Size | Field::Leading => (PT_PER_POINT, " pt"),
            _ => (MM_PER_POINT, " mm"),
        };
        let number = egui::DragValue::new(&mut value)
            .speed(speed)
            .custom_formatter(|value, _| (shown(value) / 10.0).to_string())
            .suffix(unit)
            .range(self.stored.typography.range(field))
            // Shown as it is: only what the reader does changes it.
            .clamp_existing_to_range(false);
        let response = ui.add(number).accessible_name(name);
        if response.changed() {
            self.set_draft(Draft::Number(field, value));
        }
        if matches!(self.page.draft, Some(Draft::Number(drafted, _)) if drafted == field) {
            self.in_use |= response.dragged() || response.has_focus();
        }
    }

    fn papers(&mut self, ui: &mut egui::Ui, label: &egui::Response) {
        let current = self.typography().paper_name();
        let list = egui::ComboBox::from_id_salt("paper")
            .width(90.0)
            .selected_text(current.unwrap_or("Custom"))
            .show_ui(ui, |ui| {
                for (name, width, height) in PAPERS {
                    let chosen = current == Some(name);
                    if ui.selectable_label(chosen, name).clicked() && !chosen {
                        self.edit(|typography| typography.set_paper(width, height));
                    }
                }
            });
        list.response.labelled_by(label.id);
    }

    fn fonts(
        &mut self,
        ui: &mut egui::Ui,
        label: &egui::Response,
        offered: &[&str],
        of: fn(&mut Typography) -> &mut String,
    ) {
        let current = of(&mut self.typography()).clone();
        let list = egui::ComboBox::from_id_salt(label.id)
            .width(FIELD_WIDTH)
            .height(LIST_HEIGHT)
            .truncate()
            .selected_text(&current)
            .show_ui(ui, |ui| {
                for name in offered {
                    if ui.selectable_label(current == *name, *name).clicked() && current != *name {
                        self.edit(|typography| *of(typography) = (*name).to_owned());
                    }
                }
            });
        list.response.labelled_by(label.id);
    }
}

/// Asks whether to delete the selected preset; closed in any way but by
/// Delete, it stays.
fn ask_to_delete(ctx: &egui::Context, page: &mut Page, presets: &Presets, output: &mut Output) {
    let Some(preset) = presets.get(&page.selected) else {
        page.deleting = false;
        return;
    };
    let frame =
        theme::Theme::current(ctx).frame(ctx.theme(), theme::Surface::Dialog, &ctx.global_style());
    let mut done = false;
    let mut delete = false;
    let response = egui::Modal::new(id().with("delete"))
        .frame(frame)
        .show(ctx, |ui| {
            theme::scope(ui, theme::Role::Dialog, |ui| {
                ui.set_width(320.0_f32.min(ui.ctx().content_rect().width() * 0.8));
                ui.label(format!(
                    "Delete “{}”? Documents that use it go back to the default.",
                    preset.name
                ));
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    delete = ui.button("Delete").clicked();
                    done = ui.button("Cancel").clicked();
                });
            });
        });
    if delete {
        output.changes.push(Change::Delete(preset.id.clone()));
        page.select(PresetId::pocketbook());
    } else if done || response.should_close() {
        page.deleting = false;
    }
}
