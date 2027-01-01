//! What the last frame painted.

use egui::Shape;
use egui::epaint::{ClippedShape, RectShape, TextShape};

use super::*;

/// `shapes` with those inside others, as in a popup's frame, in the place of
/// the shape that holds them.
pub(super) fn unpacked(shapes: &[ClippedShape]) -> Vec<ClippedShape> {
    let mut out = Vec::new();
    for clipped in shapes {
        if let Shape::Vec(inner) = &clipped.shape {
            let inner = inner.iter().map(|shape| ClippedShape {
                shape: shape.clone(),
                ..*clipped
            });
            out.extend(unpacked(&inner.collect::<Vec<_>>()));
        } else {
            out.push(clipped.clone());
        }
    }
    out
}

/// Where a text shape is, by its layout: the ink may be smaller.
pub(super) fn text_shape_rect(t: &TextShape) -> Rect {
    Rect::from_min_size(t.pos, t.galley.size())
}

/// The colour a text shape is painted in: its first section's, else
/// the override, else the fallback.
pub(super) fn text_shape_color(t: &TextShape) -> Color32 {
    t.galley
        .job
        .sections
        .first()
        .map(|section| section.format.color)
        .filter(|colour| *colour != Color32::PLACEHOLDER)
        .or(t.override_text_color)
        .unwrap_or(t.fallback_color)
}

/// How much of what is under it `clipped` hides at `at`, from 0 to 1. An image
/// counts as a full one.
fn hides(clipped: &ClippedShape, at: egui::Pos2) -> f32 {
    if !clipped.clip_rect.contains(at) {
        return 0.0;
    }
    let over = |fill: Color32| f32::from(fill.a()) / 255.0;
    match &clipped.shape {
        Shape::Rect(r) if r.blur_width == 0.0 && r.rect.contains(at) => over(r.fill),
        Shape::Circle(c) if c.center.distance(at) <= c.radius => over(c.fill),
        Shape::Mesh(mesh) if mesh.calc_bounds().contains(at) => {
            let colours = mesh.vertices.iter().map(|vertex| over(vertex.color));
            colours.reduce(f32::min).unwrap_or(0.0)
        }
        _ => 0.0,
    }
}

impl Screen {
    /// How much of the shape `nth` comes through what was painted over it at
    /// `at`, from 0 to 1: nothing where it is cut off.
    pub(super) fn comes_through(&self, nth: usize, at: egui::Pos2) -> f32 {
        let Some((shape, above)) = self.shapes[nth..].split_first() else {
            return 0.0;
        };
        if !shape.clip_rect.contains(at) {
            return 0.0;
        }
        above.iter().map(|above| 1.0 - hides(above, at)).product()
    }

    /// Every shape painted, the lowest first, with none inside another.
    pub(super) fn painted_shapes(&self) -> impl DoubleEndedIterator<Item = &Shape> {
        self.shapes.iter().map(|clipped| &clipped.shape)
    }

    pub(super) fn painted_texts(&self) -> impl DoubleEndedIterator<Item = &TextShape> {
        self.painted_shapes().filter_map(|shape| match shape {
            Shape::Text(text) => Some(text),
            _ => None,
        })
    }

    pub(super) fn painted_rects(&self) -> impl DoubleEndedIterator<Item = &RectShape> {
        self.painted_shapes().filter_map(|shape| match shape {
            Shape::Rect(rect) => Some(rect),
            _ => None,
        })
    }

    /// The ends of every line, and its stroke.
    pub(super) fn painted_lines(
        &self,
    ) -> impl DoubleEndedIterator<Item = (&[egui::Pos2; 2], &egui::Stroke)> {
        self.painted_shapes().filter_map(|shape| match shape {
            Shape::LineSegment { points, stroke } => Some((points, stroke)),
            _ => None,
        })
    }

    /// Every image, with where it was painted.
    pub(super) fn painted_images(&self) -> impl DoubleEndedIterator<Item = (&egui::Mesh, Rect)> {
        self.painted_shapes().filter_map(|shape| match shape {
            Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                Some((&**mesh, shape.visual_bounding_rect()))
            }
            _ => None,
        })
    }

    /// Every text drawn last frame, with where it was drawn.
    pub(super) fn latest_texts(&self) -> Vec<(String, Rect)> {
        self.painted_texts()
            .map(|t| (t.galley.text().to_owned(), text_shape_rect(t)))
            .collect()
    }

    /// Every piece of text the last frame painted.
    pub(super) fn texts(&self) -> Vec<String> {
        self.painted_texts()
            .map(|t| t.galley.text().to_owned())
            .collect()
    }

    /// Where text exactly equal to `text` was drawn last frame.
    pub(super) fn text_rect(&self, text: &str) -> Option<Rect> {
        self.painted_texts()
            .find(|t| t.galley.text() == text)
            .map(text_shape_rect)
    }

    /// The colour of the last frame's text exactly equal to `text`.
    pub(super) fn text_color(&self, text: &str) -> Option<Color32> {
        self.painted_texts()
            .find(|t| t.galley.text() == text)
            .map(text_shape_color)
    }
}

/// How often `text` was painted.
pub(super) fn drawn(h: &Screen, text: &str) -> usize {
    h.texts().iter().filter(|t| *t == text).count()
}

/// Whether the last frame painted a shape covering `rect` (within 1 point).
pub(super) fn painted(h: &Screen, rect: Rect) -> bool {
    h.painted_shapes().any(|shape| {
        let shape = shape.visual_bounding_rect();
        (shape.min - rect.min).length() < 1.0 && (shape.max - rect.max).length() < 1.0
    })
}

/// Filled rects the last frame painted with this x range (within half a
/// point), as (top, bottom).
pub(super) fn strips(h: &Screen, left: f32, right: f32) -> Vec<(f32, f32)> {
    h.painted_rects()
        .filter(|r| r.fill != Color32::TRANSPARENT)
        .map(|r| r.rect)
        .filter(|rect| (rect.min.x - left).abs() < 0.5 && (rect.max.x - right).abs() < 0.5)
        .map(|rect| (rect.min.y, rect.max.y))
        .collect()
}

/// The textures the last frame drew, in order, within `area` if given.
pub(super) fn drawn_textures(h: &Screen, area: Option<Rect>) -> Vec<egui::TextureId> {
    h.painted_images()
        .filter(|(_, rect)| area.is_none_or(|area| area.contains(rect.center())))
        .map(|(mesh, _)| mesh.texture_id)
        .collect()
}

/// Where the last frame drew page images (not white placeholders).
pub(super) fn images(h: &Screen) -> Vec<Rect> {
    h.painted_images().map(|(_, rect)| rect).collect()
}

/// The rectangles filled with `colour` last frame.
pub(super) fn filled_with(h: &Screen, colour: Color32) -> Vec<Rect> {
    h.painted_rects()
        .filter(|r| r.fill == colour)
        .map(|r| r.rect)
        .collect()
}

/// The rectangles filled with `colour` below the title bar.
pub(super) fn filled_below_title_bar(h: &Screen, colour: Color32) -> Vec<Rect> {
    let mut rects = filled_with(h, colour);
    rects.retain(|rect| rect.min.y >= TITLE_BAR_HEIGHT);
    rects
}

/// The centre and radius of each circle stroked in `colour` last frame.
pub(super) fn stroked_circles(h: &Screen, colour: Color32) -> Vec<(egui::Pos2, f32)> {
    h.painted_shapes()
        .filter_map(|shape| match shape {
            Shape::Circle(c) if c.stroke.width > 0.0 && c.stroke.color == colour => {
                Some((c.center, c.radius))
            }
            _ => None,
        })
        .collect()
}

/// The rectangles stroked in the hyperlink colour last frame.
pub(super) fn link_outlines(h: &Screen) -> Vec<Rect> {
    let colour = h.ctx.global_style().visuals.hyperlink_color;
    h.painted_rects()
        .filter(|r| r.stroke.width > 0.0 && r.stroke.color == colour)
        .map(|r| r.rect)
        .collect()
}

/// The flash's outlines drawn last frame (wider than the hover outline).
pub(super) fn flash_outlines(h: &Screen) -> Vec<Rect> {
    h.painted_rects()
        .filter(|r| r.stroke.width == FLASH_OUTLINE_WIDTH)
        .map(|r| r.rect)
        .collect()
}

/// Every check mark drawn, with the rect it was drawn in and its colour.
pub(super) fn marks(h: &Screen) -> Vec<(Rect, Color32)> {
    h.painted_texts()
        .filter(|t| t.galley.text() == crate::titlebar::MARK)
        .map(|t| (text_shape_rect(t), text_shape_color(t)))
        .collect()
}

/// What the last frame's rectangles come to at `at`, without shadows.
pub(super) fn fill_at(h: &Screen, at: egui::Pos2) -> Color32 {
    let mut fill = Color32::BLACK;
    for clipped in h.shapes.iter().filter(|c| c.clip_rect.contains(at)) {
        if let Shape::Rect(r) = &clipped.shape
            && r.rect.contains(at)
            && r.blur_width == 0.0
        {
            fill = fill.blend(r.fill);
        }
    }
    fill
}

/// Whether a line was drawn with an end at `at`.
pub(super) fn line_from(h: &Screen, at: egui::Pos2) -> bool {
    h.painted_lines()
        .any(|(ends, _)| ends.iter().any(|p| p.distance(at) < 1.0))
}

/// Otherwise a test would find what the reader can't see.
#[test]
fn what_is_painted_over_or_cut_off_does_not_come_through() {
    let whole = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 20.0));
    let at = whole.center();
    let over = |shape: Shape| {
        let mut screen = Screen::new("adwaita", vec2(200.0, 200.0), 1024);
        let clip_rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(80.0, 200.0));
        let under = Shape::rect_filled(whole, 0.0, Color32::YELLOW);
        let transform_after_tessellation = egui::emath::TSTransform::IDENTITY;
        let clipped = [under, shape].map(|shape| ClippedShape {
            clip_rect,
            shape,
            transform_after_tessellation,
        });
        screen.shapes = clipped.to_vec();
        screen
    };
    let image = |tint| {
        let mut mesh = egui::Mesh::with_texture(egui::TextureId::User(1));
        mesh.add_rect_with_uv(whole, whole, tint);
        Shape::mesh(mesh)
    };
    let through = |shape| over(shape).comes_through(0, at);
    assert_eq!(through(Shape::Noop), 1.0);
    assert_eq!(over(Shape::Noop).comes_through(0, pos2(90.0, 10.0)), 0.0);
    assert_eq!(through(image(Color32::WHITE)), 0.0);
    assert_eq!(through(image(Color32::TRANSPARENT)), 1.0);
    let filled = |fill| Shape::rect_filled(whole, 0.0, fill);
    assert_eq!(through(filled(Color32::BLACK)), 0.0);
    assert!((through(filled(Color32::from_black_alpha(51))) - 0.8).abs() < 0.001);
    assert_eq!(through(Shape::circle_filled(at, 3.0, Color32::BLACK)), 0.0);
    let beside = Shape::circle_filled(at + vec2(9.0, 0.0), 3.0, Color32::BLACK);
    assert_eq!(through(beside), 1.0);
}

/// Otherwise a test that something is not painted would miss a shape that is
/// inside another.
#[test]
fn shapes_inside_others_are_unpacked_in_order() {
    let rect = |x: f32| {
        let rect = Rect::from_min_size(pos2(x, 0.0), vec2(1.0, 1.0));
        Shape::rect_filled(rect, 0.0, Color32::RED)
    };
    let clipped = |x: f32, shape: Shape| ClippedShape {
        clip_rect: Rect::from_min_size(pos2(x, 0.0), vec2(9.0, 9.0)),
        shape,
        transform_after_tessellation: egui::emath::TSTransform::IDENTITY,
    };
    let inner = Shape::Vec(vec![rect(2.0), Shape::Vec(vec![]), rect(3.0)]);
    let shapes = [
        clipped(10.0, rect(1.0)),
        clipped(20.0, Shape::Vec(vec![inner, rect(4.0)])),
        clipped(30.0, rect(5.0)),
    ];
    let left = |rect: Rect| rect.left();
    let found: Vec<_> = (unpacked(&shapes).iter())
        .map(|c| (left(c.shape.visual_bounding_rect()), left(c.clip_rect)))
        .collect();
    let on = [
        (1.0, 10.0),
        (2.0, 20.0),
        (3.0, 20.0),
        (4.0, 20.0),
        (5.0, 30.0),
    ];
    assert_eq!(found, on);
}
