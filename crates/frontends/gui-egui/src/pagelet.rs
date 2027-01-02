//! The pagelet: a pinned page in a small panel over the pages.

use eframe::egui::{self, Color32, Rect, Sense, Stroke, Vec2, WidgetInfo, pos2, vec2};
use noido_core::{PageRect, fit_page, page_point};
use noido_engine::{LinkTarget, Size};
use noido_state::Pagelet;

use crate::app::LINK_OUTLINE_WIDTH;
use crate::image::{PageImage, paint_failure, paint_page};
use crate::links::Links;

/// Space inside the pagelet's frame, in points.
pub const PAGELET_PADDING: f32 = 6.0;
/// The pagelet's width and height as fractions of the page view when it
/// first opens.
const PAGELET_WIDTH_SHARE: f32 = 0.8;
const PAGELET_HEIGHT_SHARE: f32 = 0.6;
/// The smallest the pagelet gets.
const PAGELET_MIN: Vec2 = vec2(160.0, 200.0);
/// Side of the pagelet's close chip, in points.
pub const PAGELET_CLOSE: f32 = 20.0;
/// Side of the pagelet's resize grip, in points.
pub const PAGELET_GRIP: f32 = 16.0;
/// How long the pagelet takes to fade to half, in seconds.
const PAGELET_FADE: f32 = 0.12;

/// The pagelet: a pinned page floating over the pages.
pub struct PinPreview {
    pub page: usize,
    /// The panel's rect, in screen points.
    pub rect: Rect,
    /// The page's rect inside the panel, as last drawn.
    pub page_rect: Rect,
    /// The page's size: the panel keeps the page's aspect.
    page_size: Vec2,
    /// How opaque it is drawn: 1 under the pointer or while its close chip
    /// has focus, 0.5 otherwise.
    pub opacity: f32,
    /// Whether a resize handle is being dragged.
    resizing: bool,
    /// Whether the close chip has the keyboard's focus.
    close_focused: bool,
}

/// What the pagelet is drawn with.
pub struct Around<'a> {
    /// The page's size in the document.
    pub size: Size,
    /// The page view on screen, once it has been drawn.
    pub view: Option<Rect>,
    pub sidebar_open: bool,
    /// Whether the pagelet takes no input, behind the Typesetting page.
    pub inert: bool,
    pub links: &'a Links,
    /// The colour the page's image is tinted with.
    pub paper: Color32,
    pub sharp: Option<&'a PageImage>,
    /// The image shown until the sharp one is there.
    pub stand_in: Option<&'a PageImage>,
    /// How far the sharp image has faded in, while it does.
    pub fade: Option<f32>,
    /// What to say on a page that couldn't be rendered.
    pub failure: Option<&'static str>,
}

/// What came of drawing the pagelet.
pub enum Shown {
    /// The reader closed it.
    Closed,
    /// It stays open; `follow` is the link the reader clicked, if any.
    Open { follow: Option<LinkTarget> },
}

impl PinPreview {
    /// The pagelet on `page`, whose size is `size`, over the page view
    /// `view`: at the place and width it had, if it `was` open before.
    pub fn open(
        ctx: &egui::Context,
        page: usize,
        size: Size,
        view: Option<Rect>,
        was: Option<Pagelet>,
    ) -> Self {
        let bounds = pagelet_area(ctx, view);
        let view = view.unwrap_or_else(|| ctx.content_rect());
        let pointer = ctx.input(|i| i.pointer.hover_pos());
        // One pagelet: it keeps its place while its page changes.
        let width = was.map_or_else(|| default_page_width(size, view), |p| p.width);
        let page_size = page_size_at(size, view, width);
        // Its first place is the document view's corner (a gap in, as
        // `bounds` has it); once placed, the reader's place stands, even
        // over the sidebar.
        let pos = was.map_or(view.min, |p| pos2(p.x, p.y));
        let rect = clamp_into(
            Rect::from_min_size(pos, page_size + Vec2::splat(2.0 * PAGELET_PADDING)),
            bounds,
        );
        let opacity = if pointer.is_some_and(|at| rect.contains(at)) {
            1.0
        } else {
            0.5
        };
        Self {
            page,
            rect,
            page_rect: Rect::from_min_size(rect.min + Vec2::splat(PAGELET_PADDING), page_size),
            page_size,
            opacity,
            resizing: false,
            close_focused: false,
        }
    }

    /// Where it is, for the next one and for the saved state.
    pub fn place(&self) -> Pagelet {
        Pagelet {
            x: self.rect.min.x,
            y: self.rect.min.y,
            width: self.page_size.x,
            page: None,
        }
    }

    /// Draws it over the pages, and takes in what the reader does with it.
    pub fn show(&mut self, ctx: &egui::Context, around: &Around) -> Shown {
        let &Around {
            size,
            inert,
            links,
            paper,
            sharp,
            stand_in,
            fade,
            failure,
            ..
        } = around;
        let page = self.page;
        let rect = self.rect;
        // Opaque under the pointer and while the pointer is in the sidebar,
        // where the pins are read, and while its close chip has focus, whose
        // ring is hard to see on a faded page; half over the rest of the
        // pages.
        let pointer = ctx.input(|i| i.pointer.hover_pos());
        let in_sidebar = around.sidebar_open
            && pointer.is_some_and(|at| {
                let view = around.view.unwrap_or_else(|| ctx.content_rect());
                at.x < view.min.x && at.y >= view.min.y
            });
        let target = if self.resizing
            || self.close_focused
            || pointer.is_some_and(|at| rect.contains(at))
            || in_sidebar
        {
            1.0
        } else {
            0.5
        };
        let reduce = crate::theme::Theme::current(ctx).reduce_motion();
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        let opacity = if reduce {
            target
        } else {
            ease_towards(self.opacity, target, dt / PAGELET_FADE)
        };
        if (opacity - target).abs() > 0.001 {
            ctx.request_repaint();
        }
        let theme = crate::theme::Theme::current(ctx);
        let mut frame = theme
            .frame(
                ctx.theme(),
                crate::theme::Surface::Dialog,
                &ctx.global_style(),
            )
            .inner_margin(PAGELET_PADDING);
        // The surface fades with its contents, so the page behind the panel
        // shows through.
        frame.fill = frame.fill.gamma_multiply(opacity);
        let page_size = self.page_size;
        let mut close = false;
        let mut fitted = self.page_rect;
        let mut follow = None;
        let mut resized = None;
        let mut resizing = false;
        let mut close_focused = false;
        // The page's size is the panel's: a drag keeps its aspect.
        let aspect = size.width / size.height;
        let min = (PAGELET_MIN.x - 2.0 * PAGELET_PADDING)
            .max((PAGELET_MIN.y - 2.0 * PAGELET_PADDING) * aspect);
        let bounds = pagelet_area(ctx, around.view);
        let window = egui::Window::new("Preview")
            // The title is only heard: the id stays the one it had as
            // "pagelet", which egui hashes as an `Option`.
            .id(egui::Id::unique(Some("pagelet")))
            .title_bar(false)
            .resizable(false)
            .movable(!inert)
            .interactable(!inert)
            .current_pos(rect.min)
            .default_size(rect.size())
            .constrain_to(bounds)
            .frame(frame)
            .show(ctx, |ui| {
                if inert {
                    ui.visuals_mut().disabled_alpha = 1.0;
                    ui.disable();
                }
                // The content is the page's size; the area takes that plus
                // its own margins.
                let page_rect = Rect::from_min_size(ui.max_rect().min, page_size);
                ui.set_min_size(page_size);
                let fit = fit_page(
                    size,
                    PageRect {
                        x: page_rect.min.x,
                        y: page_rect.min.y,
                        width: page_size.x,
                        height: page_size.y,
                    },
                );
                let page_rect =
                    Rect::from_min_size(pos2(fit.x, fit.y), vec2(fit.width, fit.height));
                fitted = page_rect;
                let fading = paint_page(
                    ui.painter(),
                    page_rect,
                    sharp,
                    stand_in,
                    fade,
                    paper.gamma_multiply(opacity),
                );
                if let Some(label) = failure {
                    let mut painter = ui.painter().clone();
                    painter.multiply_opacity(opacity);
                    paint_failure(&painter, page_rect, stand_in.is_some(), label, ui.visuals());
                }
                if fading {
                    // The fade finishes only if something asks for the
                    // frames: the pointer may not move at all.
                    ui.ctx().request_repaint();
                }
                // A resize handle on every side and corner; the page's
                // aspect stands, with the opposite side or corner fixed.
                let inset = (rect.size() - page_rect.size()) / 2.0;
                for (index, (direction, hit, cursor)) in
                    resize_handles(page_rect).into_iter().enumerate()
                {
                    // Not focusable (`Sense::drag()` is): a focused,
                    // invisible handle would take the arrow keys from
                    // scrolling.
                    let response = ui.interact(
                        hit,
                        ui.scope_id().with(("pagelet-resize", index)),
                        Sense::DRAG,
                    );
                    if response.hovered() || response.dragged() {
                        ui.set_cursor_icon(cursor);
                    }
                    resizing |= response.dragged();
                    if response.dragged()
                        && response.drag_delta() != Vec2::ZERO
                        && let Some(pointer) = ui.ctx().input(|i| i.pointer.interact_pos())
                    {
                        // The frame around the page stays in the area too.
                        let room = Rect::from_min_max(bounds.min + inset, bounds.max - inset);
                        let page = resized_page(page_rect, aspect, direction, pointer, room, min);
                        let outer =
                            Rect::from_min_size(page.min - inset, page.size() + inset * 2.0);
                        resized = Some((outer, page.size()));
                    }
                }
                // The close chip, after the handles so a click on it wins.
                let chip = Rect::from_min_size(
                    pos2(page_rect.max.x - PAGELET_CLOSE, page_rect.min.y),
                    Vec2::splat(PAGELET_CLOSE),
                );
                let response =
                    ui.interact(chip, ui.scope_id().with("pagelet-close"), Sense::click());
                response
                    .widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, "Close preview"));
                close = response.clicked();
                if response.hovered() {
                    ui.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                paint_close(ui, chip, response.hovered(), opacity);
                close_focused = response.has_focus();
                if close_focused {
                    // Never dimmed, also while the pagelet eases to opaque.
                    let palette = theme.palette(ui.ctx().theme());
                    ui.painter().rect_stroke(
                        chip,
                        PAGELET_CLOSE / 4.0,
                        palette.focus_ring,
                        egui::StrokeKind::Inside,
                    );
                }
                // The grip marks the bottom-right corner.
                paint_grip(
                    ui,
                    Rect::from_min_size(
                        page_rect.max - Vec2::splat(PAGELET_GRIP),
                        Vec2::splat(PAGELET_GRIP),
                    ),
                    opacity,
                );
                // A link under the pointer: the hand, the link lit up, and
                // a click follows it in the main view.
                let pointer = ui.ctx().input(|i| i.pointer.hover_pos());
                let link = pointer.and_then(|at| {
                    let (x, y) = page_point(
                        size,
                        PageRect {
                            x: fit.x,
                            y: fit.y,
                            width: fit.width,
                            height: fit.height,
                        },
                        at.x,
                        at.y,
                    )?;
                    links.at(page, x, y).cloned()
                });
                if let Some(link) = link {
                    ui.set_cursor_icon(egui::CursorIcon::PointingHand);
                    // The link lights up, as one on a page does: every
                    // area, in the theme's link colour, at the panel's
                    // scale.
                    let scale = page_rect.width() / size.width;
                    let stroke = Stroke::new(LINK_OUTLINE_WIDTH, ui.visuals().hyperlink_color);
                    for area in &link.areas {
                        let min = page_rect.min + vec2(area.x, area.y) * scale;
                        let area_size = vec2(area.width, area.height) * scale;
                        ui.painter().rect_stroke(
                            Rect::from_min_size(min, area_size),
                            2.0,
                            stroke,
                            egui::StrokeKind::Outside,
                        );
                    }
                    if !close && ui.input(|i| i.pointer.primary_clicked()) {
                        follow = Some(link.target);
                    }
                }
            });
        let drawn = window.map_or(rect, |shown| shown.response.rect);
        if close {
            return Shown::Closed;
        }
        if let Some((outer, page_size)) = resized {
            self.rect = outer;
            self.page_size = page_size;
            fitted = Rect::from_min_size(outer.min + (outer.size() - page_size) / 2.0, page_size);
        } else {
            self.rect = drawn;
        }
        self.page_rect = fitted;
        self.opacity = opacity;
        self.resizing = resizing;
        if self.close_focused != close_focused {
            self.close_focused = close_focused;
            // The fade starts with the next frame.
            ctx.request_repaint();
        }
        Shown::Open { follow }
    }
}

/// The page's width a pagelet first gets: a share of the document view.
fn default_page_width(size: Size, view: Rect) -> f32 {
    let room = vec2(
        (view.width() * PAGELET_WIDTH_SHARE - 2.0 * PAGELET_PADDING).max(1.0),
        (view.height() * PAGELET_HEIGHT_SHARE - 2.0 * PAGELET_PADDING).max(1.0),
    );
    fit_page(
        size,
        PageRect {
            x: 0.0,
            y: 0.0,
            width: room.x,
            height: room.y,
        },
    )
    .width
}

/// The size of a page of `size`: `width` wide, the page's aspect, within
/// what the panel may take.
fn page_size_at(size: Size, view: Rect, width: f32) -> Vec2 {
    let aspect = size.width / size.height;
    let min = (PAGELET_MIN.x - 2.0 * PAGELET_PADDING)
        .max((PAGELET_MIN.y - 2.0 * PAGELET_PADDING) * aspect);
    let max = (view.width() - 2.0 * PAGELET_PADDING).max(min);
    let width = width.clamp(min, max);
    vec2(width, width / aspect)
}

/// Where the pagelet may be: the window below the title bar, the
/// sidebar included, a small gap in from every side.
fn pagelet_area(ctx: &egui::Context, view: Option<Rect>) -> Rect {
    let content = ctx.content_rect();
    let top = view.map_or(content.min.y, |view| view.min.y);
    Rect::from_min_max(pos2(content.min.x, top), content.max).shrink(PAGELET_PADDING)
}

/// The pagelet's eight resize handles: each side and corner, with its
/// direction (`-1`, `0` or `1` per axis), hit area and cursor.
pub fn resize_handles(page: Rect) -> Vec<((i8, i8), Rect, egui::CursorIcon)> {
    const EDGE: f32 = 6.0;
    const CORNER: f32 = 14.0;
    use egui::CursorIcon::{ResizeHorizontal, ResizeNeSw, ResizeNwSe, ResizeVertical};
    let (p, e, c) = (page, EDGE, CORNER);
    vec![
        (
            (1, 0),
            Rect::from_min_max(pos2(p.max.x - e, p.min.y + c), pos2(p.max.x, p.max.y - c)),
            ResizeHorizontal,
        ),
        (
            (-1, 0),
            Rect::from_min_max(pos2(p.min.x, p.min.y + c), pos2(p.min.x + e, p.max.y - c)),
            ResizeHorizontal,
        ),
        (
            (0, 1),
            Rect::from_min_max(pos2(p.min.x + c, p.max.y - e), pos2(p.max.x - c, p.max.y)),
            ResizeVertical,
        ),
        (
            (0, -1),
            Rect::from_min_max(pos2(p.min.x + c, p.min.y), pos2(p.max.x - c, p.min.y + e)),
            ResizeVertical,
        ),
        (
            (1, 1),
            Rect::from_min_max(pos2(p.max.x - c, p.max.y - c), p.max),
            ResizeNwSe,
        ),
        (
            (1, -1),
            Rect::from_min_max(pos2(p.max.x - c, p.min.y), pos2(p.max.x, p.min.y + c)),
            ResizeNeSw,
        ),
        (
            (-1, 1),
            Rect::from_min_max(pos2(p.min.x, p.max.y - c), pos2(p.min.x + c, p.max.y)),
            ResizeNeSw,
        ),
        (
            (-1, -1),
            Rect::from_min_max(p.min, pos2(p.min.x + c, p.min.y + c)),
            ResizeNwSe,
        ),
    ]
}

/// `page` after dragging `direction`'s handle to `pointer`: the opposite
/// side or corner stays, its `aspect` and `width` follow the pointer, and
/// it stays within `min` and `bounds`.
fn resized_page(
    page: Rect,
    aspect: f32,
    (dx, dy): (i8, i8),
    pointer: egui::Pos2,
    bounds: Rect,
    min: f32,
) -> Rect {
    let anchor = pos2(
        if dx > 0 {
            page.min.x
        } else if dx < 0 {
            page.max.x
        } else {
            page.min.x
        },
        if dy > 0 {
            page.min.y
        } else if dy < 0 {
            page.max.y
        } else {
            page.min.y
        },
    );
    // The room from the fixed side or corner to the area's edge it grows
    // towards; a size past it would push the fixed side.
    let room_x = if dx < 0 {
        anchor.x - bounds.min.x
    } else {
        bounds.max.x - anchor.x
    };
    let room_y = if dy < 0 {
        anchor.y - bounds.min.y
    } else {
        bounds.max.y - anchor.y
    };
    let max = room_x.min(room_y * aspect).max(min);
    let width = if dx != 0 && dy != 0 {
        (pointer.x - anchor.x)
            .abs()
            .max((pointer.y - anchor.y).abs() * aspect)
    } else if dx != 0 {
        (pointer.x - anchor.x).abs()
    } else {
        (pointer.y - anchor.y).abs() * aspect
    };
    let width = width.clamp(min, max);
    let height = width / aspect;
    let size = vec2(width, height);
    let min_pos = pos2(
        if dx < 0 { anchor.x - width } else { anchor.x },
        if dy < 0 { anchor.y - height } else { anchor.y },
    );
    clamp_into(Rect::from_min_size(min_pos, size), bounds)
}

/// `rect` moved inside `area`, shrunk to it if it is bigger.
fn clamp_into(rect: Rect, area: Rect) -> Rect {
    let width = rect.width().min(area.width());
    let height = rect.height().min(area.height());
    let min = pos2(
        rect.min
            .x
            .clamp(area.min.x, (area.max.x - width).max(area.min.x)),
        rect.min
            .y
            .clamp(area.min.y, (area.max.y - height).max(area.min.y)),
    );
    Rect::from_min_size(min, vec2(width, height))
}

/// `from` moved `step` towards `to`, not past it.
fn ease_towards(from: f32, to: f32, step: f32) -> f32 {
    if (to - from).abs() <= step {
        to
    } else {
        from + step * (to - from).signum()
    }
}

/// The pagelet's resize grip: the usual diagonal, on a chip.
fn paint_grip(ui: &egui::Ui, rect: Rect, opacity: f32) {
    let visuals = ui.visuals();
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let fill = visuals
        .panel_fill
        .gamma_multiply(0.85)
        .gamma_multiply(opacity);
    painter.rect_filled(rect, PAGELET_GRIP / 4.0, fill);
    let ink = visuals.weak_text_color().gamma_multiply(opacity);
    let stroke = Stroke::new(1.2, ink);
    for step in 0..3 {
        let d = 3.0 + 3.0 * step as f32;
        painter.line_segment([rect.max - vec2(d, 3.0), rect.max - vec2(3.0, d)], stroke);
    }
}

/// The pagelet's close chip: a cross on a chip, as a pin's chip is drawn.
fn paint_close(ui: &egui::Ui, rect: Rect, hovered: bool, opacity: f32) {
    let visuals = ui.visuals();
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let fill = visuals
        .panel_fill
        .gamma_multiply(if hovered { 0.95 } else { 0.85 })
        .gamma_multiply(opacity);
    painter.rect_filled(rect, PAGELET_CLOSE / 4.0, fill);
    let centre = rect.center();
    let arm = 4.0;
    let stroke = Stroke::new(1.5, visuals.weak_text_color().gamma_multiply(opacity));
    painter.line_segment([centre + vec2(-arm, -arm), centre + vec2(arm, arm)], stroke);
    painter.line_segment([centre + vec2(-arm, arm), centre + vec2(arm, -arm)], stroke);
}
