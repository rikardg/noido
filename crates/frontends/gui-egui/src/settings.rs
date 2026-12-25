//! The settings page: the paper colour, and what a document noido hasn't
//! seen opens with.

use eframe::egui;
use noido_core::{Defaults, MAX_ZOOM_PERCENT, MIN_ZOOM_PERCENT, Paper, StartZoom};
use noido_settings::{LoadError, Settings};

use crate::image::paper_colour;

/// The side of a paper colour square.
const SWATCH: f32 = 20.0;
/// The alpha of the black that dims the document behind the page: egui's.
const SCRIM_ALPHA: f32 = 100.0;
/// How long the scrim takes to clear or come back, and the paper colour to
/// change.
pub(crate) const FADE: f32 = 0.15;

/// The open settings page.
#[derive(Default)]
pub struct Page {
    /// Why the last change couldn't be saved, or why nothing can be.
    pub error: Option<String>,
    /// The file on disk is another version's: its values are not used, and
    /// nothing here is saved over it unless the reader presses Replace.
    pub blocked: bool,
    /// The pointer was over the Paper row last frame, or one of its squares
    /// had keyboard focus: the scrim clears, so the paper can be judged.
    paper_in_use: bool,
    /// The paper whose square the pointer was over last frame: the document
    /// is shown on it, not yet chosen.
    preview: Option<Paper>,
    /// A change not yet saved: the fixed zoom while it is dragged or typed,
    /// saved when let go, on leaving the field, or on closing.
    pub unsaved: bool,
}

impl Page {
    /// The paper to show the document on instead of the chosen one.
    pub fn preview(&self) -> Option<Paper> {
        self.preview
    }

    /// The file is another version's, as `error` says.
    pub fn block(&mut self, error: &LoadError) {
        self.blocked = true;
        self.error = Some(format!(
            "{error}. Its values are not used, and a change here does \
             not save over it unless you press Replace."
        ));
    }
}

pub struct Output {
    /// The settings changed: save them, now or, while `editing`, once
    /// the editing ends.
    pub changed: bool,
    /// The fixed zoom is being dragged or typed: a change waits for the
    /// end of it to be saved. Losing the window's focus ends it.
    pub editing: bool,
    pub close: bool,
    /// The reader asked for the file on disk to be replaced with these
    /// settings, though it is another version's: save, and unblock.
    pub replace: bool,
}

/// Shows the page over the window. `current` is how the open document is
/// shown, for "Set from current view".
pub fn show(
    page: &mut Page,
    ctx: &egui::Context,
    settings: &mut Settings,
    current: Option<Defaults>,
) -> Output {
    let before = *settings;
    let paper = &mut settings.paper;
    let new = &mut settings.new_documents;
    let builtin = Defaults::default();
    let on_off = |on: bool| if on { "on" } else { "off" };
    let mut close = false;
    let mut replace = false;
    let id = egui::Id::unique("settings");
    let clear = ctx.animate_bool_with_time(id.with("scrim"), page.paper_in_use, FADE);
    let scrim = egui::Color32::from_black_alpha((SCRIM_ALPHA * (1.0 - clear)).round() as u8);
    let theme = crate::theme::Theme::current(ctx);
    let frame = theme.frame(
        ctx.theme(),
        crate::theme::Surface::Dialog,
        &ctx.global_style(),
    );
    let modal = egui::Modal::new(id).backdrop_color(scrim).frame(frame);
    let mut paper_focused = false;
    let mut paper_hovered = false;
    let mut preview = None;
    let mut editing = false;
    let response = modal.show(ctx, |ui| {
        crate::theme::scope(ui, crate::theme::Role::Dialog, |ui| {
            ui.set_width(320.0);
            ui.heading("Settings");
            ui.add_space(4.0);
            let row = ui.horizontal(|ui| {
                // Each square has half a gap on either side, so the label is
                // followed by the other half: one gap in all.
                let gap = ui.spacing().item_spacing.x;
                ui.spacing_mut().item_spacing.x = gap / 2.0;
                let label = ui.label("Paper");
                name_group(ui, &label);
                // The squares' hover areas touch: none between them, where
                // the preview would drop back to the chosen paper.
                ui.spacing_mut().item_spacing.x = 0.0;
                for choice in Paper::ALL {
                    let square = swatch(ui, paper, choice, gap);
                    if square.hovered() {
                        preview = Some(choice);
                    }
                    paper_focused |= square.has_focus();
                }
            });
            paper_hovered = row.response.contains_pointer();
            ui.add_space(12.0);
            ui.label("New documents open with:");
            ui.add_space(8.0);

            let label = ui.label(format!("Zoom (default: {})", zoom_name(builtin.zoom)));
            ui.indent("zoom", |ui| {
                name_group(ui, &label);
                ui.radio_value(&mut new.zoom, StartZoom::FitWidth, "Fit width");
                ui.radio_value(&mut new.zoom, StartZoom::FitPage, "Fit page");
                ui.horizontal(|ui| {
                    let fixed = ui.radio_value(&mut new.zoom, StartZoom::Fixed, "Fixed");
                    let field = ui
                        .add_enabled(
                            new.zoom == StartZoom::Fixed,
                            egui::DragValue::new(&mut new.zoom_percent)
                                .range(MIN_ZOOM_PERCENT..=MAX_ZOOM_PERCENT)
                                .suffix(" %"),
                        )
                        .labelled_by(fixed.id);
                    editing = field.dragged() || field.has_focus();
                });
            });
            ui.add_space(4.0);
            let label = |name: &str, on: bool| format!("{name} (default: {})", on_off(on));
            ui.checkbox(&mut new.continuous, label("Continuous", builtin.continuous));
            ui.checkbox(&mut new.dual, label("Dual page", builtin.dual));
            ui.checkbox(&mut new.odd_left, label("Odd pages left", builtin.odd_left));
            ui.checkbox(&mut new.gapless, label("Gapless mode", builtin.gapless));
            ui.checkbox(&mut new.sidebar, label("Show sidebar", builtin.sidebar));
            ui.add_space(8.0);

            let from_view = ui.add_enabled(
                current.is_some(),
                egui::Button::new("Set from current view"),
            );
            if from_view.clicked()
                && let Some(current) = current
            {
                *new = current;
            }
            if let Some(error) = &page.error {
                ui.add_space(4.0);
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if page.blocked {
                ui.add_space(4.0);
                replace = ui.button("Replace it with these settings").clicked();
            }
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = ui.button("Close").clicked();
            });
        })
    });
    page.paper_in_use = paper_hovered || paper_focused;
    page.preview = preview;
    Output {
        changed: *settings != before,
        editing,
        close: close || response.should_close(),
        replace,
    }
}

/// Tells a screen reader that the choices in `ui` are one group, called
/// what `label` says. (`labelled_by` on a choice would replace its name.)
fn name_group(ui: &egui::Ui, label: &egui::Response) {
    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
        node.set_role(egui::Role::RadioGroup);
        node.push_labelled_by(label.id.accesskit_id());
    });
}

/// A square of `choice`'s colour that chooses it, framed when chosen, in a
/// cell `gap` wider.
fn swatch(ui: &mut egui::Ui, paper: &mut Paper, choice: Paper, gap: f32) -> egui::Response {
    let cell = egui::vec2(SWATCH + gap, SWATCH);
    let (cell, response) = ui.allocate_exact_size(cell, egui::Sense::click());
    let rect = egui::Rect::from_center_size(cell.center(), egui::vec2(SWATCH, SWATCH));
    let chosen = *paper == choice;
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::RadioButton, true, chosen, choice.name())
    });
    if response.clicked() {
        *paper = choice;
    }
    let visuals = ui.visuals();
    let stroke = if chosen {
        egui::Stroke::new(2.0, visuals.selection.bg_fill)
    } else {
        // The text colour, brighter on hover: visible on light and dark.
        egui::Stroke::new(1.0, ui.style().interact(&response).fg_stroke.color)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, paper_colour(choice));
    painter.rect_stroke(rect, 3.0, stroke, egui::StrokeKind::Outside);
    if response.has_focus() {
        // The theme's focus ring, a point clear of the chosen square's
        // frame: that frame is always there, so it can't show focus.
        let palette = crate::theme::Theme::current(ui.ctx()).palette(ui.ctx().theme());
        let ring = rect.expand(3.0);
        painter.rect_stroke(ring, 6.0, palette.focus_ring, egui::StrokeKind::Outside);
    }
    crate::theme::hover_text(response, choice.name())
}

fn zoom_name(zoom: StartZoom) -> &'static str {
    match zoom {
        StartZoom::FitWidth => "fit width",
        StartZoom::FitPage => "fit page",
        StartZoom::Fixed => "fixed",
    }
}
