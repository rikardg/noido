//! The window frame noido draws itself where the system's is turned off
//! (Linux and Windows): resize edges and a border.

use eframe::egui::{
    self, CursorIcon, Id, LayerId, Order, Pos2, Rect, ResizeDirection, Stroke, StrokeKind,
    ViewportBuilder, ViewportCommand,
};
use noido_state::Frame;

/// Width of the band along the window's edges that resizes it, in UI points.
const RESIZE_BAND: f32 = 5.0;

/// Whether the platform reports a live maximized state. macOS's
/// `ViewportInfo` caches the creation-time value (querying it later
/// deadlocks AppKit), so a user's later zoom or unzoom is invisible.
pub(crate) const LIVE_MAXIMIZED: bool = !cfg!(target_os = "macos");

/// The window's frame: its outer position and inner size. `content` is
/// the window's content rectangle, which supplies the size where the
/// platform reports no rects (Wayland); a frame with no position carries
/// only a size. None while the window is minimized or full screen, or
/// when even the size is unusable.
pub(crate) fn frame_of(info: &egui::ViewportInfo, content: egui::Rect) -> Option<Frame> {
    if info.minimized == Some(true) || info.fullscreen == Some(true) {
        return None;
    }
    let size = info
        .inner_rect
        .map(|rect| rect.size())
        .unwrap_or_else(|| content.size());
    if !size.x.is_finite() || !size.y.is_finite() || size.x <= 0.0 || size.y <= 0.0 {
        return None;
    }
    let maximized = LIVE_MAXIMIZED && info.maximized.unwrap_or(false);
    let position = info.outer_rect.map(|rect| rect.min);
    Some(match position {
        Some(pos) if pos.x.is_finite() && pos.y.is_finite() => Frame {
            x: Some(pos.x),
            y: Some(pos.y),
            width: size.x,
            height: size.y,
            maximized,
        },
        _ => Frame {
            maximized,
            ..Frame::sized(size.x, size.y)
        },
    })
}

/// `builder` with the place and size a window opens with: `frame` if
/// there is one (its size at least the minimum), else the default size
/// wherever the system puts it.
pub(crate) fn window_builder(builder: ViewportBuilder, frame: Option<Frame>) -> ViewportBuilder {
    let builder = builder.with_min_inner_size(crate::MIN_WINDOW_SIZE);
    let Some(frame) = frame else {
        return builder.with_inner_size(crate::DEFAULT_WINDOW_SIZE);
    };
    let min = egui::Vec2::from(crate::MIN_WINDOW_SIZE);
    let builder = builder.with_inner_size(egui::vec2(frame.width, frame.height).max(min));
    if frame.has_position() {
        let (x, y) = (frame.x.unwrap_or_default(), frame.y.unwrap_or_default());
        builder.with_position(egui::pos2(x, y))
    } else {
        builder
    }
}

/// The resize the window edge at `pointer` starts: corners where two bands
/// meet, `None` away from the edges.
pub fn resize_direction(window: Rect, pointer: Pos2, band: f32) -> Option<ResizeDirection> {
    let west = pointer.x - window.left() < band;
    let east = window.right() - pointer.x < band;
    let north = pointer.y - window.top() < band;
    let south = window.bottom() - pointer.y < band;
    match (north, south, west, east) {
        (true, _, true, _) => Some(ResizeDirection::NorthWest),
        (true, _, _, true) => Some(ResizeDirection::NorthEast),
        (_, true, true, _) => Some(ResizeDirection::SouthWest),
        (_, true, _, true) => Some(ResizeDirection::SouthEast),
        (true, ..) => Some(ResizeDirection::North),
        (_, true, ..) => Some(ResizeDirection::South),
        (_, _, true, _) => Some(ResizeDirection::West),
        (_, _, _, true) => Some(ResizeDirection::East),
        _ => None,
    }
}

/// Whether the window is maximised or fullscreen, so it has no edges to
/// resize or border to draw.
fn fills_screen(ctx: &egui::Context) -> bool {
    ctx.input(|i| {
        let viewport = i.viewport();
        viewport.maximized.unwrap_or(false) || viewport.fullscreen.unwrap_or(false)
    })
}

/// The resize the window's edge at `pointer` starts, if the window has an
/// edge there: none on macOS, whose own frame resizes the window, and none
/// when it is maximised or fullscreen. [`resize_edges`] and
/// [`in_resize_band`] both ask here, so they agree on where the edge is.
fn edge_at(ctx: &egui::Context, pointer: Pos2) -> Option<ResizeDirection> {
    if cfg!(target_os = "macos") || fills_screen(ctx) {
        return None;
    }
    resize_direction(ctx.content_rect(), pointer, RESIZE_BAND)
}

/// Whether `pointer` is on the window's edge, where a press is a resize
/// ([`resize_edges`]): nothing under it, such as the title bar, should act
/// on that press too. The title bar asks twice: a drag is judged by where
/// it was pressed, a double-click by where it was released, so one whose
/// press and release straddle the band's inner line (within egui's 6 pt
/// click slop) goes by the release; in practice the compositor grabs the
/// pointer once `BeginResize` is sent.
pub fn in_resize_band(ctx: &egui::Context, pointer: Pos2) -> bool {
    edge_at(ctx, pointer).is_some()
}

/// Resizes the window from its edges: the matching cursor on hover, a native
/// resize on press. Does nothing where the window has no edge to resize
/// (see [`edge_at`]).
pub fn resize_edges(ctx: &egui::Context) {
    let (pointer, pressed) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed()));
    let Some(direction) = pointer.and_then(|p| edge_at(ctx, p)) else {
        return;
    };
    ctx.set_cursor_icon(cursor(direction));
    if pressed {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
}

fn cursor(direction: ResizeDirection) -> CursorIcon {
    match direction {
        ResizeDirection::North => CursorIcon::ResizeNorth,
        ResizeDirection::South => CursorIcon::ResizeSouth,
        ResizeDirection::East => CursorIcon::ResizeEast,
        ResizeDirection::West => CursorIcon::ResizeWest,
        ResizeDirection::NorthEast => CursorIcon::ResizeNorthEast,
        ResizeDirection::SouthEast => CursorIcon::ResizeSouthEast,
        ResizeDirection::NorthWest => CursorIcon::ResizeNorthWest,
        ResizeDirection::SouthWest => CursorIcon::ResizeSouthWest,
    }
}

/// A thin line around the window, so its edge shows against windows of the
/// same colour.
pub fn border(ctx: &egui::Context) {
    if fills_screen(ctx) {
        return;
    }
    let window = ctx.content_rect();
    let colour = ctx.global_style().visuals.window_stroke.color;
    ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("window-border")))
        .rect_stroke(window, 0.0, Stroke::new(1.0, colour), StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    fn window() -> Rect {
        Rect::from_min_max(pos2(0.0, 0.0), pos2(900.0, 1000.0))
    }

    fn some_frame() -> Frame {
        Frame {
            x: Some(40.0),
            y: Some(60.0),
            width: 700.0,
            height: 800.0,
            maximized: false,
        }
    }

    #[test]
    fn the_frame_is_the_outer_position_and_the_inner_size() {
        let mut info = egui::ViewportInfo::default();
        let content = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(700.0, 800.0));
        assert_eq!(frame_of(&info, content), Some(Frame::sized(700.0, 800.0)));
        info.outer_rect = Some(egui::Rect::from_min_size(
            egui::pos2(40.0, 60.0),
            egui::vec2(700.0, 828.0),
        ));
        info.inner_rect = Some(egui::Rect::from_min_size(
            egui::pos2(40.0, 88.0),
            egui::vec2(700.0, 800.0),
        ));
        assert_eq!(frame_of(&info, content), Some(some_frame()));
        info.minimized = Some(true);
        assert_eq!(frame_of(&info, content), None);
        info.minimized = Some(false);
        info.fullscreen = Some(true);
        assert_eq!(frame_of(&info, content), None);
    }

    #[test]
    fn a_window_without_rects_is_as_big_as_its_content() {
        let info = egui::ViewportInfo::default();
        let content = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(700.0, 800.0));
        assert_eq!(frame_of(&info, content), Some(Frame::sized(700.0, 800.0)));
    }

    #[test]
    fn a_zero_sized_content_gives_no_frame() {
        let info = egui::ViewportInfo::default();
        assert_eq!(frame_of(&info, Rect::ZERO), None);
    }

    #[test]
    fn a_minimized_or_fullscreen_window_has_no_frame() {
        let content = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(700.0, 800.0));
        let minimized = egui::ViewportInfo {
            minimized: Some(true),
            ..Default::default()
        };
        assert_eq!(frame_of(&minimized, content), None);
        let fullscreen = egui::ViewportInfo {
            fullscreen: Some(true),
            ..Default::default()
        };
        assert_eq!(frame_of(&fullscreen, content), None);
    }

    #[test]
    fn a_non_finite_place_is_not_used() {
        let frame = Frame {
            x: Some(f32::NAN),
            y: Some(60.0),
            ..some_frame()
        };
        let builder = window_builder(ViewportBuilder::default(), Some(frame));
        assert_eq!(builder.position, None);
        assert_eq!(builder.inner_size, Some(egui::vec2(700.0, 800.0)));
    }

    #[test]
    fn a_window_opens_where_it_was() {
        let builder = window_builder(ViewportBuilder::default(), Some(some_frame()));
        assert_eq!(builder.position, Some(egui::pos2(40.0, 60.0)));
        assert_eq!(builder.inner_size, Some(egui::vec2(700.0, 800.0)));
    }

    #[test]
    fn a_window_with_only_a_size_is_placed_by_the_system() {
        let builder = window_builder(ViewportBuilder::default(), Some(Frame::sized(700.0, 800.0)));
        assert_eq!(builder.position, None);
        assert_eq!(builder.inner_size, Some(egui::vec2(700.0, 800.0)));
        let builder = window_builder(ViewportBuilder::default(), None);
        assert_eq!(builder.position, None);
        assert_eq!(
            builder.inner_size,
            Some(egui::Vec2::from(crate::DEFAULT_WINDOW_SIZE))
        );
    }

    #[test]
    fn a_window_is_never_opened_smaller_than_the_minimum() {
        let frame = Frame {
            width: 10.0,
            height: 10.0,
            ..some_frame()
        };
        let builder = window_builder(ViewportBuilder::default(), Some(frame));
        let min = egui::Vec2::from(crate::MIN_WINDOW_SIZE);
        assert_eq!(builder.inner_size, Some(min));
    }

    #[test]
    fn edges_and_corners() {
        let at = |x, y| resize_direction(window(), pos2(x, y), 5.0);
        assert_eq!(at(2.0, 500.0), Some(ResizeDirection::West));
        assert_eq!(at(898.0, 500.0), Some(ResizeDirection::East));
        assert_eq!(at(450.0, 1.0), Some(ResizeDirection::North));
        assert_eq!(at(450.0, 999.0), Some(ResizeDirection::South));
        assert_eq!(at(898.0, 2.0), Some(ResizeDirection::NorthEast));
        assert_eq!(at(1.0, 998.0), Some(ResizeDirection::SouthWest));
        assert_eq!(at(20.0, 500.0), None);
        assert_eq!(at(5.0, 500.0), None);
    }
}
