//! The page number that floats over the pages in fullscreen, where there
//! is no title bar to say it: a pill low in the middle, up for a moment
//! when the reader turns to another page or jumps to one.

use std::time::Duration;

use eframe::egui::{self, Align2, Color32, Rect, vec2};

use crate::theme::Theme;

/// How long the number stays after a page turn, in seconds.
const HOLD: f64 = 1.0;
/// How long it then takes to fade out, in seconds.
const FADE: f64 = 0.25;
/// The text's size, in that of the window's own text: it is read at a
/// glance, from further away.
const TEXT_SCALE: f32 = 1.6;
/// Space between the text and the pill's edge.
const PADDING: egui::Vec2 = vec2(22.0, 10.0);
/// Space between the pill and the bottom of the pages.
const FROM_BOTTOM: f32 = 32.0;
/// Dark enough for white text on white paper, with the page still seen
/// through it. Not the theme's: it lies on the paper, whatever the theme.
const FILL: Color32 = Color32::from_black_alpha(160);

/// The floating page number, and what decides when it is up.
#[derive(Default)]
pub struct PageNumber {
    /// The page at the centre of the view last frame.
    page: Option<usize>,
    /// The reader turned the page or jumped since last frame.
    turned: bool,
    /// When the last such move reached another page, until the number has
    /// faded.
    since: Option<f64>,
}

impl PageNumber {
    /// The reader turned the page or jumped, perhaps within a page; a
    /// scroll or a zoom is neither.
    pub fn turned(&mut self) {
        self.turned = true;
    }

    /// Draws the number of `page`, the one at the centre of the pages in
    /// `area`, while it is up; `text` gives it. Painted and no more, so
    /// clicks go to the page under it.
    pub fn show(
        &mut self,
        ui: &egui::Ui,
        area: Rect,
        fullscreen: bool,
        page: Option<usize>,
        text: impl FnOnce(usize) -> String,
    ) {
        let other_page = std::mem::replace(&mut self.page, page) != page;
        let turned = std::mem::take(&mut self.turned);
        let now = ui.input(|i| i.time);
        if turned && other_page {
            self.since = Some(now);
        }
        if !fullscreen {
            self.since = None;
        }
        let (Some(since), Some(page)) = (self.since, page) else {
            return;
        };
        let up = now - since;
        let fade = if Theme::current(ui.ctx()).reduce_motion() {
            0.0
        } else {
            FADE
        };
        if up >= HOLD + fade {
            self.since = None;
            return;
        }
        let opacity = if up <= HOLD {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(HOLD - up));
            1.0
        } else {
            ui.ctx().request_repaint();
            1.0 - ((up - HOLD) / fade) as f32
        };
        let mut font = egui::TextStyle::Body.resolve(ui.style());
        font.size *= TEXT_SCALE;
        // Its colour comes with the painting, which is what fades it.
        let galley = ui
            .painter()
            .layout_no_wrap(text(page), font, Color32::PLACEHOLDER);
        let size = galley.size() + 2.0 * PADDING;
        let pill =
            Align2::CENTER_BOTTOM.anchor_size(area.center_bottom() - vec2(0.0, FROM_BOTTOM), size);
        let mut painter = ui.painter().with_clip_rect(area);
        painter.multiply_opacity(opacity);
        painter.rect_filled(pill, pill.height() / 2.0, FILL);
        painter.galley(pill.min + PADDING, galley, Color32::WHITE);
    }
}
