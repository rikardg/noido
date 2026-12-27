//! Drawing a typeset page: glyph outlines from skrifa, filled by tiny-skia.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use noido_engine::{EngineError, PixelRect, Rgba8Image};
use noido_image::MAX_PIXELS;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, GlyphId, MetadataProvider};
use tiny_skia::{
    FillRule, LineJoin, Paint, Path, PathBuilder, Pixmap, PixmapPaint, PixmapRef, Rect, Stroke,
    Transform,
};

use crate::book::{ASCENT, Book, DESCENT};
use crate::fonts::{FaceId, fonts};
use crate::house::Style;
use crate::images::ImageId;
use crate::lines::{Decoration, SetGlyph, SetLine};

/// The text colour, #1b1b1b.
const INK: u8 = 0x1b;
/// A decoration's line is this thick in points under 11 pt text, and at
/// least a pixel; so is the frame of an image that can't be drawn.
const HAIRLINE: f32 = 0.5;
/// An underline sits this far below the baseline, a strike-through this
/// far above it, in ems of the line's text.
const UNDERLINE: f32 = 0.1;
const STRIKE: f32 = 0.3;
/// How much thicker the strokes are, in ems, of a bold glyph drawn from a
/// face that isn't bold.
pub(crate) const THICKER: f32 = 0.035;
/// The grey of the frame drawn for an image that cannot be, #999999.
const FRAME: u8 = 0x99;
/// The pixels drawn beyond a tile on every side, and cut off.
const PAD: u32 = 2;

/// A glyph placed on a page: its baseline origin in points.
struct Ink {
    face: FaceId,
    /// Drawn with [`THICKER`] around it.
    thick: bool,
    id: u16,
    size: f32,
    x: f32,
    y: f32,
    /// On a turned page: drawn running up the page.
    turned: bool,
}

/// An underline or strike-through: from `x0` to `x1`, hung from the
/// baseline `y`, for text of `em` points; `thick` points thick.
struct Bar {
    kind: Decoration,
    x0: f32,
    x1: f32,
    y: f32,
    em: f32,
    thick: f32,
}

/// A filled rectangle on the page, in points: a table's rule, or a
/// decoration or frame on a turned page. At least a pixel each way.
struct RuleInk {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

/// An image's rectangle on the page, in points.
pub(crate) struct ImageInk {
    pub(crate) id: ImageId,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
    /// On a turned page: drawn with its top at the rectangle's left.
    pub(crate) turned: bool,
}

/// What a page shows: the images, the glyphs and the lines over them.
#[derive(Default)]
pub(crate) struct PageInk {
    pub(crate) images: Vec<ImageInk>,
    glyphs: Vec<Ink>,
    bars: Vec<Bar>,
    rules: Vec<RuleInk>,
}

impl PageInk {
    #[cfg(test)]
    pub(crate) fn rule_count(&self) -> usize {
        self.rules.len()
    }

    /// How many more glyphs there is room for.
    #[cfg(test)]
    pub(crate) fn spare(&self) -> usize {
        self.glyphs.capacity() - self.glyphs.len()
    }

    /// Gives back the room left over from adding.
    pub(crate) fn shrink(&mut self) {
        self.glyphs.shrink_to_fit();
    }

    /// A line whose top is at `top`; positions as the glyph quads of
    /// `Book::glyphs` have them.
    pub(crate) fn add_line(&mut self, style: &Style, line: &SetLine, top: f32) {
        let baseline = top + line.ascent;
        // An image is not a glyph; it is drawn from its own rectangle.
        for g in &line.glyphs {
            if let Some((id, height)) = g.image {
                self.images.push(ImageInk {
                    id,
                    x: style.left + g.x,
                    y: baseline - g.rise - height,
                    width: g.advance,
                    height,
                    turned: false,
                });
            }
        }
        for g in line.glyphs.iter().filter(|g| g.image.is_none()) {
            self.glyphs.push(Ink {
                face: g.face,
                thick: g.thick,
                id: g.id,
                size: g.size,
                x: style.left + g.x,
                y: baseline - g.rise,
                turned: false,
            });
        }
        for &(kind, x0, x1) in &line.decorations {
            let under = |g: &&SetGlyph| g.x < x1 && g.x + g.advance > x0;
            let biggest = |glyphs: &mut dyn Iterator<Item = &SetGlyph>| {
                glyphs.map(|g| g.size).fold(0.0, f32::max)
            };
            let mut em = biggest(&mut line.glyphs.iter().filter(under));
            if em == 0.0 {
                // Nothing under it: the line's own size.
                em = biggest(&mut line.glyphs.iter());
            }
            self.bars.push(Bar {
                kind,
                x0: style.left + x0,
                x1: style.left + x1,
                y: baseline,
                em,
                thick: style.scaled(HAIRLINE),
            });
        }
    }

    /// A rule across the measure from `x0` to `x1` (from the measure's
    /// left), its top at `y`.
    pub(crate) fn add_rule(&mut self, style: &Style, x0: f32, x1: f32, y: f32, thick: f32) {
        self.rules.push(RuleInk {
            x: style.left + x0,
            y,
            width: x1 - x0,
            height: thick,
        });
    }

    /// A rule of a turned page's frame (as `add_rule` has it), turned.
    pub(crate) fn add_rule_turned(&mut self, style: &Style, x0: f32, x1: f32, y: f32, thick: f32) {
        let (x, top) = style.turn(style.left + x1, y);
        self.rules.push(RuleInk {
            x,
            y: top,
            width: thick,
            height: x1 - x0,
        });
    }

    /// A line of a turned page's frame, its top at `top` in the frame:
    /// its glyphs running up the page, its images and decorations turned
    /// with it.
    pub(crate) fn add_line_turned(&mut self, style: &Style, line: &SetLine, top: f32) {
        let baseline = top + line.ascent;
        for g in &line.glyphs {
            let y = baseline - g.rise;
            if let Some((id, height)) = g.image {
                let (x, top) = style.turn(style.left + g.x + g.advance, y - height);
                self.images.push(ImageInk {
                    id,
                    x,
                    y: top,
                    width: height,
                    height: g.advance,
                    turned: true,
                });
                continue;
            }
            let (x, y) = style.turn(style.left + g.x, y);
            self.glyphs.push(Ink {
                face: g.face,
                thick: g.thick,
                id: g.id,
                size: g.size,
                x,
                y,
                turned: true,
            });
        }
        for &(kind, x0, x1) in &line.decorations {
            let em = line.glyphs.iter().map(|g| g.size).fold(0.0, f32::max);
            let y = match kind {
                Decoration::Underline => baseline + UNDERLINE * em,
                Decoration::Strike => baseline - STRIKE * em,
            };
            let thick = style.scaled(HAIRLINE);
            self.add_rule_turned(style, x0, x1, y - thick / 2.0, thick);
        }
    }

    /// Whether nothing painted on the page reaches between `top` and
    /// `bottom`.
    pub(crate) fn free_between(&self, top: f32, bottom: f32) -> bool {
        let overlaps = |a: f32, b: f32| a < bottom && b > top;
        !self.images.iter().any(|i| overlaps(i.y, i.y + i.height))
            && !self
                .glyphs
                .iter()
                .any(|g| overlaps(g.y - ASCENT * g.size, g.y + DESCENT * g.size))
            && !self.bars.iter().any(|b| {
                let y = match b.kind {
                    Decoration::Underline => b.y + UNDERLINE * b.em,
                    Decoration::Strike => b.y - STRIKE * b.em,
                };
                // The painted stroke is a hairline thick at least, half
                // of it either side of its centre.
                y - b.thick < bottom && y + b.thick > top
            })
            && !self.rules.iter().any(|r| overlaps(r.y, r.y + r.height))
    }
}

/// The outlines drawn so far, by face, glyph and whether it is thick, at
/// one em with y down; `None` for a glyph without an outline. Shared by
/// the threads that draw.
#[derive(Default)]
pub(crate) struct Outlines(Mutex<HashMap<(u16, u16, bool), Cached>>);

/// The outline, and for a thick glyph what is filled around it.
type Cached = Option<Arc<(Path, Option<Path>)>>;

impl Outlines {
    fn get(&self, face: FaceId, id: u16, thick: bool) -> Cached {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.entry((face.0, id, thick))
            .or_insert_with(|| {
                let path = outline(face, id)?;
                let around = if thick { around(&path) } else { None };
                Some(Arc::new((path, around)))
            })
            .clone()
    }
}

struct Pen(PathBuilder);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, -y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, -y);
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.0.quad_to(cx0, -cy0, x, -y);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.0.cubic_to(cx0, -cy0, cx1, -cy1, x, -y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

fn outline(face: FaceId, id: u16) -> Option<Path> {
    let font = FontRef::new(fonts().data(face)).ok()?;
    let glyph = font.outline_glyphs().get(GlyphId::new(u32::from(id)))?;
    let mut pen = Pen(PathBuilder::new());
    let settings = DrawSettings::unhinted(Size::new(1.0), LocationRef::default());
    glyph.draw(settings, &mut pen).ok()?;
    pen.0.finish()
}

/// The band along the edge of `path`, half of it outside, that makes its
/// strokes [`THICKER`].
fn around(path: &Path) -> Option<Path> {
    let stroke = Stroke {
        width: THICKER,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    // As fine as a page may need: it is made at one em, and drawn larger.
    path.stroke(&stroke, 400.0)
}

impl Book {
    /// `rect` of `page` at `scale` pixels per point, from the page's top
    /// left, on white.
    pub fn render_tile(
        &self,
        page: usize,
        scale: f32,
        rect: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        let ink = self.ink.get(page).ok_or(EngineError::PageOutOfRange {
            page,
            count: self.ink.len(),
        })?;
        let too_large = EngineError::TooLarge {
            width: rect.width,
            height: rect.height,
        };
        // The PDF engine's limit.
        let max = u32::from(u16::MAX);
        if rect.width == 0 || rect.height == 0 || rect.width > max || rect.height > max {
            return Err(too_large);
        }
        // Drawn on a pixmap a pixel larger all round: tiny-skia gives the
        // pixels on a clipped edge slightly different coverage, and a
        // tile must show what the page does.
        let (w, h) = (rect.width + 2 * PAD, rect.height + 2 * PAD);
        let mut pixmap = Pixmap::new(w, h).ok_or(too_large)?;
        pixmap.fill(tiny_skia::Color::WHITE);
        let mut paint = Paint::default();
        paint.set_color_rgba8(INK, INK, INK, 255);
        paint.anti_alias = true;
        let (dx, dy) = (rect.x as f32 - PAD as f32, rect.y as f32 - PAD as f32);
        let view = Rect::from_xywh(0.0, 0.0, w as f32, h as f32);

        let thick = (HAIRLINE * scale).max(1.0);
        // An image that can't be drawn is asked for once each time the page
        // is drawn, and not once for every place it has there: each may
        // take as long as the disk does to say no.
        let mut undrawn = HashSet::new();
        for image in &ink.images {
            self.draw_image(&mut pixmap, image, scale, (dx, dy), thick, &mut undrawn);
        }

        for g in &ink.glyphs {
            let Some(paths) = self.outlines.get(g.face, g.id, g.thick) else {
                continue;
            };
            let k = g.size * scale;
            // Placed on the page first and moved into the tile after, so
            // that a tile's coordinates are the page's, less whole pixels.
            let on_page = if g.turned {
                // Up the page: the glyph's x along -y, its y along x.
                Transform::from_row(0.0, -k, k, 0.0, g.x * scale, g.y * scale)
            } else {
                Transform::from_row(k, 0.0, 0.0, k, g.x * scale, g.y * scale)
            };
            // One after the other: as one path the band could cancel out
            // what it covers of the glyph.
            for path in std::iter::once(&paths.0).chain(&paths.1) {
                let Some(placed) = Path::clone(path)
                    .transform(on_page)
                    .and_then(|p| p.transform(Transform::from_translate(-dx, -dy)))
                else {
                    continue;
                };
                // Skip what is wholly outside the tile.
                if view.is_none_or(|v| placed.bounds().intersect(&v).is_some()) {
                    pixmap.fill_path(
                        &placed,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
        }

        for bar in &ink.bars {
            let y = match bar.kind {
                Decoration::Underline => bar.y + UNDERLINE * bar.em,
                Decoration::Strike => bar.y - STRIKE * bar.em,
            };
            let thick = (bar.thick * scale).max(1.0);
            let line = Rect::from_xywh(
                bar.x0 * scale - dx,
                y * scale - thick / 2.0 - dy,
                (bar.x1 - bar.x0) * scale,
                thick,
            );
            if let Some(line) = line {
                pixmap.fill_rect(line, &paint, Transform::identity(), None);
            }
        }

        for rule in &ink.rules {
            let line = Rect::from_xywh(
                rule.x * scale - dx,
                rule.y * scale - dy,
                (rule.width * scale).max(1.0),
                (rule.height * scale).max(1.0),
            );
            if let Some(line) = line {
                pixmap.fill_rect(line, &paint, Transform::identity(), None);
            }
        }

        let row = rect.width as usize * 4;
        let mut pixels = Vec::with_capacity(row * rect.height as usize);
        for y in PAD as usize..(PAD + rect.height) as usize {
            let from = (y * w as usize + PAD as usize) * 4;
            pixels.extend_from_slice(&pixmap.data()[from..from + row]);
        }
        Rgba8Image::from_premultiplied(rect.width, rect.height, pixels)
            .ok_or_else(|| EngineError::Render("the pixels do not fit the tile".into()))
    }
}

impl Book {
    /// `image`, at `scale`, on `pixmap` whose top left is the page's
    /// pixel `origin`: its pixels, or a frame when it has none.
    fn draw_image(
        &self,
        pixmap: &mut Pixmap,
        image: &ImageInk,
        scale: f32,
        origin: (f32, f32),
        thick: f32,
        undrawn: &mut HashSet<ImageId>,
    ) {
        // Rounded on the page, so that a tile's image is the page's.
        let edge = |at: f32| (at * scale).round();
        let (x0, y0) = (edge(image.x), edge(image.y));
        let (x1, y1) = (edge(image.x + image.width), edge(image.y + image.height));
        let (w, h) = (x1 - x0, y1 - y0);
        if w < 1.0 || h < 1.0 {
            return;
        }
        let (left, top) = (x0 - origin.0, y0 - origin.1);
        if left >= pixmap.width() as f32
            || top >= pixmap.height() as f32
            || left + w <= 0.0
            || top + h <= 0.0
        {
            return;
        }
        let pixels = if (w as u64) * (h as u64) > MAX_PIXELS || undrawn.contains(&image.id) {
            None
        } else {
            // Made upright: its own width runs up a turned page.
            let (across, down) = if image.turned { (h, w) } else { (w, h) };
            let pixels = self.images.pixels(image.id, across as u32, down as u32);
            if !matches!(pixels, Ok(Some(_))) {
                undrawn.insert(image.id);
            }
            pixels.unwrap_or(None)
        };
        let drawn = pixels
            .as_ref()
            .and_then(|p| PixmapRef::from_bytes(p.as_raw(), p.width(), p.height()));
        if let Some(drawn) = drawn {
            // Turned by whole pixels, each drawn as it is: its x runs up
            // the page from the rectangle's foot, its y to the right.
            let ((x, y), turn) = if image.turned {
                (
                    (0.0, 0.0),
                    Transform::from_row(0.0, -1.0, 1.0, 0.0, left, top + h),
                )
            } else {
                ((left, top), Transform::identity())
            };
            pixmap.draw_pixmap(
                x as i32,
                y as i32,
                drawn,
                &PixmapPaint::default(),
                turn,
                None,
            );
            return;
        }
        let mut paint = Paint::default();
        paint.set_color_rgba8(FRAME, FRAME, FRAME, 255);
        let t = thick.round();
        for (x, y, w, h) in [
            (left, top, w, t),
            (left, top + h - t, w, t),
            (left, top, t, h),
            (left + w - t, top, t, h),
        ] {
            if let Some(bar) = Rect::from_xywh(x, y, w, h) {
                pixmap.fill_rect(bar, &paint, Transform::identity(), None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folio;
    use crate::house::{FOLIO_BOTTOM, LEADING, LEFT, LINES, MEASURE, PAPER, TOP};
    use crate::lines::Shaper;
    use crate::typeset;
    use crate::typeset_epub;
    use noido_engine::PdfBytes;
    use noido_text::PageText;

    const TEXT: &str = "Some words to set on a page, long enough to run over \
        several lines of the measure, so that there is ink to find. Some \
        words to set on a page, long enough to run over several lines of \
        the measure, so that there is ink to find.\n";

    fn whole(book: &Book, scale: f32) -> Rgba8Image {
        page_image(book, 0, scale)
    }

    fn is_white(px: &[u8]) -> bool {
        px == [255, 255, 255, 255]
    }

    #[test]
    fn a_page_has_ink_in_the_text_block_and_its_number_below_it() {
        let image = whole(&typeset(TEXT), 1.0);
        let (mut inside, mut number, mut outside) = (0, 0, 0);
        for (i, px) in image.pixels().chunks(4).enumerate() {
            let (x, y) = (
                (i as u32 % image.width()) as f32,
                (i as u32 / image.width()) as f32,
            );
            if is_white(px) {
                continue;
            }
            let in_block = (LEFT.floor() - 1.0..LEFT + MEASURE + 1.0).contains(&x)
                && (TOP..TOP + 434.0).contains(&y);
            if in_block {
                inside += 1;
            } else if (505.0..=535.0).contains(&y) {
                number += 1;
            } else {
                outside += 1;
            }
        }
        assert!(inside > 100, "ink inside: {inside}");
        assert!(number > 10, "the number's ink: {number}");
        assert_eq!(outside, 0);
    }

    #[test]
    fn a_table_has_three_rules() {
        let md = "| River | Continent | Length (km) |\n|---|---|---|\n\
                  | Nile | Africa | 6 650 |\n| Amazon | South America | 6 400 |\n";
        let scale = 2.0;
        let image = whole(&typeset(md), scale);
        let w = image.width() as usize;
        let px = image.pixels();
        // Rows holding a dark run longer than any word: rules.
        let long = (150.0 * scale) as usize;
        let ruled: Vec<usize> = (0..image.height() as usize)
            .filter(|&y| {
                let row = &px[y * w * 4..(y + 1) * w * 4];
                let mut run = 0;
                row.chunks(4).any(|p| {
                    run = if is_white(p) { 0 } else { run + 1 };
                    run >= long
                })
            })
            .collect();
        let groups =
            ruled.windows(2).filter(|p| p[1] > p[0] + 1).count() + usize::from(!ruled.is_empty());
        assert_eq!(groups, 3, "{ruled:?}");
    }

    /// The rules on `page`, each its top and thickness, and the baseline of
    /// the last row there: every row says "Zed", and no other text has a Z.
    fn rules_and_last_row(book: &Book, page: usize) -> (Vec<(f32, f32)>, f32) {
        let rules = &book.ink[page].rules;
        let mut rules: Vec<_> = rules.iter().map(|r| (r.y, r.height)).collect();
        rules.sort_by(|a, b| a.0.total_cmp(&b.0));
        let glyphs = book.glyphs(page);
        let row = glyphs.iter().filter(|g| g.text == "Z");
        (rules, row.map(|g| g.origin.y).fold(0.0, f32::max))
    }

    #[test]
    fn a_table_broken_over_pages_has_a_light_rule_under_each_part() {
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.01, "{a}, not {b}");
        let rows = "| Zed | a |\n".repeat(70);
        let book = typeset(&format!("| Head | B |\n|---|---|\n{rows}"));
        let last = book.page_count() - 1;
        assert!(last >= 2);
        let (at_end, row) = rules_and_last_row(&book, last);
        // Over and under the header, and under the last row.
        assert_eq!(at_end.len(), 3, "{at_end:?}");
        let below = at_end[2].0 - row;
        for page in 0..last {
            let (rules, row) = rules_and_last_row(&book, page);
            assert_eq!(rules.len(), 3, "page {page}: {rules:?}");
            // As far under its row as the table's last rule, and as light as
            // the one under the header.
            near(rules[2].0 - row, below);
            near(rules[2].1, rules[1].1);
            assert!(rules[2].1 < at_end[2].1, "page {page}: {rules:?}");
        }
    }

    /// Wherever on the page it ends, the text after it going on to the next.
    #[test]
    fn a_table_that_ends_on_its_page_has_no_rule_for_a_break() {
        let mut whole = 0;
        for n in 1..30 {
            let rows = "| Zed | a |\n".repeat(n);
            let book = typeset(&format!("| Head | B |\n|---|---|\n{rows}\n{TEXT}"));
            let pages: Vec<usize> = (0..book.page_count())
                .filter(|&page| rules_and_last_row(&book, page).1 > 0.0)
                .collect();
            if pages == [0] {
                whole += 1;
                let (rules, _) = rules_and_last_row(&book, 0);
                assert_eq!(rules.len(), 3, "{n} rows: {rules:?}");
            }
        }
        // Up to a page of rows.
        assert!(whole > 20, "{whole}");
    }

    #[test]
    fn a_page_that_ends_under_a_tall_header_has_no_second_rule() {
        // The header leaves no room for a row under it.
        let head = "1234567890123456789012345678 ".repeat(29);
        let book = typeset(&format!("| {head} |\n|---|\n{}", "| row |\n".repeat(4)));
        assert_eq!(book.page_count(), 2);
        let rules = |page: usize| book.ink[page].rules.len();
        assert_eq!((rules(0), rules(1)), (2, 1), "above and below; the last");
    }

    #[test]
    fn a_sideways_table_is_drawn_turned() {
        let mut md = String::from(
            "| Alpha | Bravo | Charlie | Delta | Echo | Foxtrot | Golfing | Hotel | India |\n\
             |---|---|---|---|---|---|---|---|---|\n",
        );
        for _ in 0..3 {
            md.push_str("| a | b | c | d | e | f | g | h | i |\n");
        }
        let scale = 2.0;
        let image = whole(&typeset(&md), scale);
        let w = image.width() as usize;
        let px = image.pixels();
        let dark = |x: usize, y: usize| !is_white(&px[(y * w + x) * 4..(y * w + x) * 4 + 4]);
        // The top rule: a column of ink near the measure's left, taller
        // than the measure is wide.
        let tall = (300.0 * scale) as usize;
        let ruled = (0..(LEFT as usize + 10) * 2).any(|x| {
            let mut run = 0;
            (0..image.height() as usize).any(|y| {
                run = if dark(x, y) { run + 1 } else { 0 };
                run >= tall
            })
        });
        assert!(ruled, "no vertical rule near the left");
        // The page number, upright in its place.
        let folio = (0..w)
            .any(|x| ((505.0 * scale) as usize..(535.0 * scale) as usize).any(|y| dark(x, y)));
        assert!(folio, "no page number");
    }

    #[test]
    fn drawing_twice_gives_the_same_pixels() {
        let book = typeset(TEXT);
        assert_eq!(whole(&book, 1.5).pixels(), whole(&book, 1.5).pixels());
    }

    #[test]
    fn a_tile_is_the_matching_part_of_the_page() {
        let book = typeset(TEXT);
        let page = whole(&book, 1.0);
        let rect = PixelRect {
            x: 100,
            y: 100,
            width: 50,
            height: 50,
        };
        let tile = book.render_tile(0, 1.0, rect).unwrap();
        assert_eq!((tile.width(), tile.height()), (50, 50));
        let mut crop = Vec::new();
        for row in 100..150 {
            let from = (row * page.width() as usize + 100) * 4;
            crop.extend_from_slice(&page.pixels()[from..from + 200]);
        }
        assert_eq!(tile.pixels(), crop.as_slice());
        assert!(crop.chunks(4).any(|p| !is_white(p)), "the tile has ink");
    }

    #[test]
    fn a_tile_beyond_the_limit_is_too_large() {
        let rect = PixelRect {
            x: 0,
            y: 0,
            width: 70_000,
            height: 10,
        };
        let err = typeset(TEXT).render_tile(0, 1.0, rect).unwrap_err();
        assert!(matches!(err, EngineError::TooLarge { .. }), "{err:?}");
    }

    #[test]
    fn a_page_out_of_range_is_an_error() {
        let rect = PixelRect {
            x: 0,
            y: 0,
            width: 10,
            height: 10,
        };
        let err = typeset(TEXT).render_tile(9, 1.0, rect).unwrap_err();
        assert!(matches!(err, EngineError::PageOutOfRange { .. }), "{err:?}");
    }

    #[test]
    fn a_link_is_underlined() {
        let plain = whole(&typeset("Some words here.\n"), 2.0);
        let linked = whole(&typeset("[Some words here.](#x)\n"), 2.0);
        let ink = |i: &Rgba8Image| i.pixels().chunks(4).filter(|p| !is_white(p)).count();
        assert!(ink(&linked) > ink(&plain));
    }

    /// The bounding box of the non-white pixels in the columns
    /// `cols` of `image`: (left, top, right, bottom) in pixels.
    fn ink_box(image: &Rgba8Image, cols: std::ops::Range<u32>) -> Option<(u32, u32, u32, u32)> {
        let mut found: Option<(u32, u32, u32, u32)> = None;
        for (i, px) in image.pixels().chunks(4).enumerate() {
            let (x, y) = (i as u32 % image.width(), i as u32 / image.width());
            if is_white(px) || !cols.contains(&x) {
                continue;
            }
            found = Some(match found {
                None => (x, y, x, y),
                Some((l, t, r, b)) => (l.min(x), t.min(y), r.max(x), b.max(y)),
            });
        }
        found
    }

    #[test]
    fn ink_sits_under_the_glyph_quads() {
        let scale = 2.0;
        let book = typeset("Hxp\n");
        let image = whole(&book, scale);
        let glyphs = book.glyphs(0);
        let px = |v: f32| (v * scale) as i64;
        for g in &glyphs {
            let c = g.quad.corners;
            let (x0, x1) = (c[0].x.min(c[2].x), c[0].x.max(c[2].x));
            let cols = px(x0) as u32..px(x1) as u32 + 1;
            let (l, t, r, b) = ink_box(&image, cols).expect("ink");
            let (above, below) = (c[2].y.min(c[0].y), c[2].y.max(c[0].y));
            let (l, t, r, b) = (l as i64, t as i64, r as i64, b as i64);
            assert!(l >= px(x0) - 1 && r <= px(x1) + 1, "{} x {l}..{r}", g.text);
            assert!(
                t >= px(above) - 1 && b <= px(below) + 1,
                "{} y {t}..{b}",
                g.text
            );
            let baseline = px(g.origin.y);
            match g.text.as_str() {
                // The cap height reaches well above the baseline, and
                // nothing hangs below it.
                "H" => {
                    assert!(t <= baseline - px(0.6 * g.size), "H top {t} vs {baseline}");
                    assert!(b <= baseline + 1, "H bottom {b} vs {baseline}");
                }
                "p" => assert!(
                    b >= baseline + px(0.1 * g.size),
                    "p bottom {b} vs {baseline}"
                ),
                _ => {}
            }
        }
    }

    #[test]
    fn a_tile_matches_the_page_at_a_fractional_scale() {
        let book = typeset(TEXT);
        let page = whole(&book, 1.5);
        let rect = PixelRect {
            x: 97,
            y: 103,
            width: 60,
            height: 60,
        };
        let tile = book.render_tile(0, 1.5, rect).unwrap();
        let mut crop = Vec::new();
        for row in 103..163 {
            let from = (row * page.width() as usize + 97) * 4;
            crop.extend_from_slice(&page.pixels()[from..from + 240]);
        }
        let diff: Vec<_> = tile
            .pixels()
            .iter()
            .zip(&crop)
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, (a, b))| (i / 4 % 60, i / 240, *a, *b))
            .collect();
        assert!(
            diff.is_empty(),
            "{} differ: {:?}",
            diff.len(),
            &diff[..diff.len().min(8)]
        );
    }

    /// The rows where `decorated` differs from `plain`.
    fn changed_rows(plain: &Rgba8Image, decorated: &Rgba8Image) -> Vec<u32> {
        let w = plain.width() as usize * 4;
        let mut rows = Vec::new();
        for (y, (a, b)) in plain
            .pixels()
            .chunks(w)
            .zip(decorated.pixels().chunks(w))
            .enumerate()
        {
            if a != b {
                rows.push(y as u32);
            }
        }
        rows
    }

    /// How many rows of pixels the underline of a link takes at 4 pixels a
    /// point, in text of `size`.
    fn underline_rows(size: f64) -> usize {
        let t = noido_core::Typography {
            size,
            leading: 1.3 * size,
            ..noido_core::Typography::a4()
        };
        let book = crate::book::typeset_with("[mmmm](https://example.com)", &t);
        let ink = &book.ink[0];
        let bar = &ink.bars[0];
        let x = ((bar.x0 + bar.x1) / 2.0 * 4.0) as u32;
        let y = (bar.y + UNDERLINE * bar.em) * 4.0;
        let rect = PixelRect {
            x,
            y: y as u32 - 8,
            width: 1,
            height: 17,
        };
        let image = book.render_tile(0, 4.0, rect).unwrap();
        image.pixels().chunks(4).filter(|px| px[0] < 128).count()
    }

    #[test]
    fn an_underline_is_thicker_under_larger_text() {
        let (small, large) = (underline_rows(11.0), underline_rows(33.0));
        assert!((1..=3).contains(&small), "{small}");
        assert!((5..=7).contains(&large), "{large}");
    }

    /// How dark the first line of `md` is, set with `text` as its text font.
    fn ink_of(md: &str, text: &str) -> u64 {
        let headings = noido_core::Typography::a4().headings;
        ink_with(md, text, &headings)
    }

    /// The same, with `headings` as its heading font.
    fn ink_with(md: &str, text: &str, headings: &str) -> u64 {
        let t = noido_core::Typography {
            text: text.to_owned(),
            headings: headings.to_owned(),
            ..noido_core::Typography::a4()
        };
        let book = crate::book::typeset_with(md, &t);
        let rect = PixelRect {
            x: 200,
            y: 160,
            width: 1000,
            height: 80,
        };
        let image = book.render_tile(0, 2.0, rect).unwrap();
        let dark = |px: &[u8]| u64::from(255 - px[0]);
        image.pixels().chunks(4).map(dark).sum()
    }

    #[test]
    fn emphasis_and_strong_text_show_in_every_text_font() {
        for font in noido_core::TEXT_FONTS {
            let [plain, italic, bold, both] =
                ["hanuman", "*hanuman*", "**hanuman**", "***hanuman***"].map(|md| ink_of(md, font));
            assert!(plain > 0, "{font}: no text");
            assert_ne!(plain, italic, "{font}: italic looks as plain text does");
            assert!(bold * 100 > plain * 115, "{font}: {bold}, plain {plain}");
            assert!(both * 100 > italic * 115, "{font}: {both}, italic {italic}");
            assert_ne!(bold, both, "{font}: italic is lost in bold");
        }
    }

    #[test]
    fn a_character_no_font_has_shows_as_a_box_in_alegreya_sans() {
        for md in [
            "灯",
            "*灯*",
            "**灯**",
            "***灯***",
            "# 灯",
            "- 灯",
            "[灯](a)",
        ] {
            let serif = ink_of(md, "Libertinus Serif");
            let alegreya = ink_of(md, "Alegreya Sans");
            // All of the box, whatever the bullet or the slant differ by.
            assert!(alegreya * 100 > serif * 75, "{md}: {alegreya}, {serif}");
        }
    }

    #[test]
    fn a_character_no_font_has_shows_as_a_box_in_headings_in_alegreya_sans() {
        let whole = ink_with("# 灯", "Libertinus Sans", "Libertinus Sans");
        for text in ["Libertinus Sans", "Alegreya Sans"] {
            let ink = ink_with("# 灯", text, "Alegreya Sans");
            assert!(ink * 100 > whole * 75, "{text}: {ink}, {whole}");
        }
    }

    #[test]
    fn a_strike_is_above_the_baseline_and_an_underline_below() {
        let scale = 2.0;
        let plain = typeset("Hxp Hxp\n");
        let baseline = (plain.glyphs(0)[0].origin.y * scale) as u32;
        let plain = whole(&plain, scale);
        let struck = changed_rows(&plain, &whole(&typeset("~~Hxp Hxp~~\n"), scale));
        let under = changed_rows(&plain, &whole(&typeset("[Hxp Hxp](#x)\n"), scale));
        assert!(
            !struck.is_empty() && struck.iter().all(|&y| y < baseline),
            "{struck:?}"
        );
        assert!(
            !under.is_empty() && under.iter().all(|&y| y > baseline),
            "{under:?}"
        );
    }

    // Images: `images.epub`, drawn.

    fn images_book() -> Book {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/images.epub");
        let bytes = std::fs::read(path).unwrap();
        let epub = noido_epub::open(&bytes, 8 << 20).unwrap();
        crate::typeset_epub(&epub, noido_engine::PdfBytes::from(bytes))
    }

    /// The page and place of the first image `width` x `height` points.
    fn image_of(book: &Book, width: f32, height: f32) -> (usize, usize) {
        for (page, ink) in book.ink.iter().enumerate() {
            for (n, i) in ink.images.iter().enumerate() {
                if (i.width - width).abs() < 0.01 && (i.height - height).abs() < 0.01 {
                    return (page, n);
                }
            }
        }
        panic!("no image {width} x {height}");
    }

    fn pixel(image: &Rgba8Image, x: u32, y: u32) -> [u8; 4] {
        let at = (y * image.width() + x) as usize * 4;
        image.pixels()[at..at + 4].try_into().unwrap()
    }

    fn near_to(px: [u8; 4], want: [u8; 3]) {
        let ok = px[..3].iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 2) && px[3] == 255;
        assert!(ok, "{px:?} is not {want:?}");
    }

    fn page_at(book: &Book, page: usize, scale: f32) -> Rgba8Image {
        let rect = PixelRect {
            x: 0,
            y: 0,
            width: (PAPER.width * scale).ceil() as u32,
            height: (PAPER.height * scale).ceil() as u32,
        };
        book.render_tile(page, scale, rect).unwrap()
    }

    #[test]
    fn a_figure_is_drawn_in_its_rectangle() {
        let book = images_book();
        let (page, n) = image_of(&book, 15.0, 15.0);
        let i = &book.ink[page].images[n];
        let image = page_at(&book, page, 2.0);
        let (cx, cy) = ((i.x + i.width / 2.0) * 2.0, (i.y + i.height / 2.0) * 2.0);
        near_to(pixel(&image, cx as u32, cy as u32), [0, 120, 200]);
        let outside = ((i.x - 3.0) * 2.0) as u32;
        assert!(is_white(&pixel(&image, outside, cy as u32)));
    }

    #[test]
    fn an_inline_image_is_drawn_inside_its_quad() {
        let book = images_book();
        let (page, n) = image_of(&book, 6.0, 6.0);
        let i = &book.ink[page].images[n];
        let quad = book
            .glyphs(page)
            .into_iter()
            .find(|g| {
                g.text == "[image]"
                    && (g.quad.corners[0].y - g.quad.corners[3].y - 6.0).abs() < 0.01
            })
            .unwrap()
            .quad;
        // The ink's rectangle is the quad: the top is the baseline less 6.
        assert!((i.y - quad.corners[3].y).abs() < 0.01, "{} {:?}", i.y, quad);
        assert!((i.x - quad.corners[0].x).abs() < 0.01);
        let scale = 4.0;
        let image = page_at(&book, page, scale);
        let (cx, cy) = ((i.x + 3.0) * scale, (i.y + 3.0) * scale);
        near_to(pixel(&image, cx as u32, cy as u32), [0, 0, 0]);
        // Nothing of it above or below the quad.
        let above = ((i.y - 0.5) * scale) as u32;
        let below = ((i.y + 6.0 + 0.5) * scale) as u32;
        assert!(is_white(&pixel(&image, cx as u32, above)));
        assert!(is_white(&pixel(&image, cx as u32, below)));
    }

    #[test]
    fn a_tile_through_an_image_matches_the_page() {
        let book = images_book();
        let (page, n) = image_of(&book, 43.4, 434.0);
        let i = &book.ink[page].images[n];
        let scale = 1.7;
        let whole = page_at(&book, page, scale);
        let (x0, y0) = ((i.x * scale) as u32 - 20, (i.y * scale) as u32 + 100);
        let mut tiles = 0;
        for ty in (y0..y0 + 5 * 41).step_by(41) {
            for tx in (x0..x0 + 3 * 37).step_by(37) {
                let rect = PixelRect {
                    x: tx,
                    y: ty,
                    width: 37,
                    height: 41,
                };
                let tile = book.render_tile(page, scale, rect).unwrap();
                let mut crop = Vec::new();
                for row in ty..ty + 41 {
                    let from = (row * whole.width() + tx) as usize * 4;
                    crop.extend_from_slice(&whole.pixels()[from..from + 37 * 4]);
                }
                assert_eq!(tile.pixels(), crop.as_slice(), "tile {tx},{ty}");
                tiles += 1;
            }
        }
        assert_eq!(tiles, 15);
        // The tiles cross the image.
        let centre = pixel(&whole, ((i.x + i.width / 2.0) * scale) as u32, y0 + 100);
        near_to(centre, [0, 150, 0]);
    }

    #[test]
    fn a_transparent_image_draws_over_white() {
        let book = images_book();
        let (page, n) = image_of(&book, 150.0, 150.0);
        let i = &book.ink[page].images[n];
        let image = page_at(&book, page, 1.0);
        let px = pixel(
            &image,
            (i.x + i.width / 2.0) as u32,
            (i.y + i.height / 2.0) as u32,
        );
        near_to(px, [228, 177, 152]);
    }

    /// A book of a sideways table whose caption shows an 8 x 4 image,
    /// twice as wide as tall so that its sides cannot be mixed up, its
    /// corners red (top left), green (top right), blue (bottom left) and
    /// half-transparent black (bottom right); with `broken`, a PNG cut
    /// off after its header.
    fn turned_book(broken: bool) -> Book {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_fn(8, 4, |x, y| {
            image::Rgba(match (x < 4, y < 2) {
                (true, true) => [255, 0, 0, 255],
                (false, true) => [0, 255, 0, 255],
                (true, false) => [0, 0, 255, 255],
                (false, false) => [0, 0, 0, 128],
            })
        })
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
        let mut png = png.into_inner();
        if broken {
            // Up to the image data's length and name: the size reads.
            let data = png.windows(4).position(|w| w == b"IDAT").unwrap();
            png.truncate(data + 6);
        }
        let row = |tag: &str| {
            let cells: String = (0..9)
                .map(|i| format!("<{tag}>Column{i}</{tag}>"))
                .collect();
            format!("<tr>{cells}</tr>")
        };
        let page = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><table><caption>A <img src="i.png" alt="pic" width="24" height="12"/> mark</caption>{}{}</table></body></html>"#,
            row("th"),
            row("td")
        );
        let opf = r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest><item id="p" href="p.xhtml" media-type="application/xhtml+xml"/><item id="i" href="i.png" media-type="image/png"/></manifest><spine><itemref idref="p"/></spine></package>"#;
        epub_of(&[
            ("p.opf", opf.as_bytes()),
            ("p.xhtml", page.as_bytes()),
            ("i.png", &png),
        ])
    }

    #[test]
    fn an_image_on_a_turned_page_is_drawn_turned_with_it() {
        let book = turned_book(false);
        // Its rectangle on the page is its glyph's.
        let glyph = book
            .glyphs(0)
            .into_iter()
            .find(|g| g.text == "pic")
            .unwrap();
        let (min, max) = glyph.quad.bounds();
        assert!((max.x - min.x - 9.0).abs() < 0.01, "{min:?} {max:?}");
        assert!((max.y - min.y - 18.0).abs() < 0.01, "{min:?} {max:?}");
        for scale in [3.3, 8.0] {
            let image = page_at(&book, 0, scale);
            let at = |across: f32, down: f32| {
                let x = min.x + (max.x - min.x) * across;
                let y = min.y + (max.y - min.y) * down;
                pixel(&image, (x * scale) as u32, (y * scale) as u32)
            };
            // Counter-clockwise: the top is at the left, the right at
            // the top.
            near_to(at(0.2, 0.2), [0, 255, 0]);
            near_to(at(0.2, 0.8), [255, 0, 0]);
            near_to(at(0.8, 0.8), [0, 0, 255]);
            // Half transparent: grey over white, give or take what the
            // resizing rings by.
            let [r, g, b, a] = at(0.8, 0.2);
            assert!(r == g && g == b && a == 255, "{r} {g} {b} {a}");
            assert!(r.abs_diff(127) <= 12, "{r}");
        }
        assert_eq!(
            book.images
                .decodes
                .load(std::sync::atomic::Ordering::SeqCst),
            1
        );
    }

    #[test]
    fn a_turned_image_is_the_upright_one_pixel_for_pixel() {
        // As sharp: made at the size it covers, and only turned.
        let book = turned_book(false);
        let ink = &book.ink[0].images[0];
        for scale in [1.0, 1.7, 8.0, 90.0] {
            let edge = |v: f32| (v * scale).round() as u32;
            let (x0, y0) = (edge(ink.x), edge(ink.y));
            let (w, h) = (edge(ink.x + ink.width) - x0, edge(ink.y + ink.height) - y0);
            let rect = PixelRect {
                x: x0,
                y: y0,
                width: w,
                height: h,
            };
            let tile = book.render_tile(0, scale, rect).unwrap();
            let upright = book.images.pixels(ink.id, h, w).unwrap().unwrap();
            for (x, y, px) in upright.enumerate_pixels() {
                // Premultiplied, over white.
                let [r, g, b, a] = px.0;
                let over = [r, g, b].map(|c| c.saturating_add(255 - a));
                near_to(pixel(&tile, y, h - 1 - x), over);
            }
            assert!(upright.pixels().any(|p| p.0[3] < 255), "some see through");
        }
    }

    #[test]
    fn a_tile_through_a_turned_image_matches_the_page() {
        let book = turned_book(false);
        let glyph = book
            .glyphs(0)
            .into_iter()
            .find(|g| g.text == "pic")
            .unwrap();
        let (min, _) = glyph.quad.bounds();
        let scale = 3.3;
        let whole = page_at(&book, 0, scale);
        let (x0, y0) = ((min.x * scale) as u32 - 5, (min.y * scale) as u32 - 5);
        let mut coloured = 0;
        for (tx, ty) in (0..4).flat_map(|i| (0..7).map(move |j| (x0 + i * 11, y0 + j * 11))) {
            let rect = PixelRect {
                x: tx,
                y: ty,
                width: 11,
                height: 11,
            };
            let tile = book.render_tile(0, scale, rect).unwrap();
            for y in 0..11 {
                for x in 0..11 {
                    let px = pixel(&tile, x, y);
                    assert_eq!(px, pixel(&whole, tx + x, ty + y), "tile {tx},{ty}");
                    coloured += u32::from(px[0] != px[1] || px[1] != px[2]);
                }
            }
        }
        assert!(coloured > 800, "the tiles cross the image: {coloured}");
    }

    #[test]
    fn a_turned_image_that_cannot_be_drawn_is_a_grey_frame() {
        use std::sync::atomic::Ordering;
        let frame = |book: &Book, scale: f32| {
            let glyph = book
                .glyphs(0)
                .into_iter()
                .find(|g| g.text == "pic")
                .unwrap();
            let (min, max) = glyph.quad.bounds();
            let edge = |v: f32| (v * scale).round() as u32;
            let tile = |x: u32, y: u32| {
                let rect = PixelRect {
                    x,
                    y,
                    width: 1,
                    height: 1,
                };
                pixel(&book.render_tile(0, scale, rect).unwrap(), 0, 0)
            };
            let (cx, cy) = (edge((min.x + max.x) / 2.0), edge((min.y + max.y) / 2.0));
            let grey = [FRAME, FRAME, FRAME, 255];
            assert_eq!(tile(edge(min.x), cy), grey, "left");
            assert_eq!(tile(edge(max.x) - 1, cy), grey, "right");
            assert_eq!(tile(cx, edge(min.y)), grey, "top");
            assert_eq!(tile(cx, edge(max.y) - 1), grey, "bottom");
            assert!(is_white(&tile(cx, cy)), "nothing inside");
        };
        frame(&turned_book(true), 4.0);
        // Over the cap at this scale: a frame, and never decoded.
        let book = turned_book(false);
        frame(&book, (MAX_PIXELS as f32 / 162.0).sqrt() * 1.1);
        assert_eq!(book.images.decodes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn an_image_is_decoded_once() {
        use std::sync::atomic::Ordering;
        let book = images_book();
        let (page, _) = image_of(&book, 43.4, 434.0);
        assert_eq!(book.images.decodes.load(Ordering::SeqCst), 0);
        page_at(&book, page, 1.0);
        page_at(&book, page, 1.0);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| page_at(&book, page, 1.0));
            }
        });
        assert_eq!(book.images.decodes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_broken_image_draws_a_frame() {
        let book = images_book();
        let (page, n) = image_of(&book, 7.5, 7.5);
        let i = &book.ink[page].images[n];
        let scale = 4.0;
        let image = page_at(&book, page, scale);
        let x0 = (i.x * scale).round() as u32;
        let y0 = (i.y * scale).round() as u32;
        let x1 = ((i.x + i.width) * scale).round() as u32;
        let y1 = ((i.y + i.height) * scale).round() as u32;
        assert_eq!(pixel(&image, x0, (y0 + y1) / 2), [0x99, 0x99, 0x99, 255]);
        assert_eq!(pixel(&image, (x0 + x1) / 2, y0), [0x99, 0x99, 0x99, 255]);
        assert!(is_white(&pixel(&image, (x0 + x1) / 2, (y0 + y1) / 2)));
    }

    #[test]
    fn an_image_over_the_cap_at_this_scale_draws_a_frame() {
        use std::sync::atomic::Ordering;
        let book = images_book();
        let (page, n) = image_of(&book, 43.4, 434.0);
        let i = &book.ink[page].images[n];
        // A scale at which the rectangle has 10% more pixels per side than
        // the cap allows in all.
        let scale = (MAX_PIXELS as f32 / (i.width * i.height)).sqrt() * 1.1;
        let (x0, y0) = ((i.x * scale).round() as u32, (i.y * scale).round() as u32);
        let (x1, y1) = (
            ((i.x + i.width) * scale).round() as u32,
            ((i.y + i.height) * scale).round() as u32,
        );
        assert!(u64::from(x1 - x0) * u64::from(y1 - y0) > MAX_PIXELS);
        let tile = |x: u32, y: u32| {
            let rect = PixelRect {
                x,
                y,
                width: 16,
                height: 16,
            };
            book.render_tile(page, scale, rect).unwrap()
        };
        // The top left corner of the rectangle: its frame.
        let corner = tile(x0, y0);
        assert_eq!(pixel(&corner, 0, 8), [0x99, 0x99, 0x99, 255]);
        assert_eq!(pixel(&corner, 8, 0), [0x99, 0x99, 0x99, 255]);
        // Its centre: nothing, not the image.
        let centre = tile((x0 + x1) / 2, (y0 + y1) / 2);
        assert!(centre.pixels().chunks(4).all(is_white));
        // And the image was never decoded for it.
        assert_eq!(book.images.decodes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_book_is_shareable_between_threads() {
        fn needs<T: Send + Sync>() {}
        needs::<Book>();
    }

    /// The bottom of the text block: below it is the page's margin.
    fn text_block_bottom() -> f32 {
        TOP + LINES as f32 * LEADING
    }

    /// Page `page` of `book`, whole, at `scale`.
    fn page_image(book: &Book, page: usize, scale: f32) -> Rgba8Image {
        let rect = PixelRect {
            x: 0,
            y: 0,
            width: (PAPER.width * scale).ceil() as u32,
            height: (PAPER.height * scale).ceil() as u32,
        };
        book.render_tile(page, scale, rect).unwrap()
    }

    /// A book of 40 one-line paragraphs: two pages.
    fn two_pages() -> Book {
        typeset(&"A paragraph.\n\n".repeat(40))
    }

    /// A book of 310 one-line paragraphs: ten pages, 31 lines each.
    fn ten_pages() -> Book {
        typeset(&"A paragraph.\n\n".repeat(10 * LINES))
    }

    /// The glyphs in a page's margin, as (id, x, baseline).
    fn margin_glyphs(book: &Book, page: usize) -> Vec<(u16, f32, f32)> {
        book.ink[page]
            .glyphs
            .iter()
            .filter(|g| g.y > text_block_bottom())
            .map(|g| (g.id, g.x, g.y))
            .collect()
    }

    /// What the number `number` should look like in the margin.
    fn set_number(number: usize, shaper: &mut Shaper) -> Vec<(u16, f32, f32)> {
        let (set, top) = folio::line(number, shaper);
        set.glyphs
            .iter()
            .map(|g| (g.id, LEFT + g.x, top + set.ascent))
            .collect()
    }

    #[test]
    fn each_page_carries_its_number_in_the_margin() {
        let book = two_pages();
        assert_eq!(book.page_count(), 2);
        let mut shaper = Shaper::new();
        for page in 0..book.page_count() {
            assert_eq!(
                margin_glyphs(&book, page),
                set_number(page + 1, &mut shaper),
                "page {page}"
            );
            let text = PageText::new(book.glyphs(page)).text().to_string();
            assert!(
                !text.chars().any(|c| c.is_ascii_digit()),
                "page {page} shows its number in its text layer: {text}"
            );
        }
    }

    #[test]
    fn the_number_is_centered_at_the_foot() {
        let book = ten_pages();
        assert_eq!(book.page_count(), 10);
        // Page 0's "1" and page 9's "10": one digit and two.
        for page in [0, 9] {
            let image = page_image(&book, page, 1.0);
            let (mut left, mut right) = (u32::MAX, 0);
            for (i, px) in image.pixels().chunks(4).enumerate() {
                let (x, y) = (i as u32 % image.width(), i as u32 / image.width());
                if (y as f32) < text_block_bottom() || is_white(px) {
                    continue;
                }
                left = left.min(x);
                right = right.max(x);
            }
            assert!(right > left, "page {page}'s number has ink");
            let centre = (left + right) as f32 / 2.0;
            assert!(
                (centre - PAPER.width / 2.0).abs() < 1.0,
                "page {page}: the number's centre {centre} is not the paper's"
            );
        }
    }

    #[test]
    fn a_band_is_free_of_ink_only_when_nothing_painted_reaches_it() {
        let mut ink = PageInk::default();
        assert!(ink.free_between(510.0, 530.0));
        ink.images.push(ImageInk {
            id: ImageId::test(0),
            x: 0.0,
            y: 500.0,
            width: 300.0,
            height: 30.0,
            turned: false,
        });
        assert!(!ink.free_between(510.0, 530.0), "an image in the band");
        assert!(ink.free_between(532.0, 550.0), "below the image");

        let mut ink = PageInk::default();
        ink.glyphs.push(Ink {
            face: FaceId(0),
            thick: false,
            id: 1,
            size: 9.0,
            x: 0.0,
            y: 530.0,
            turned: false,
        });
        assert!(!ink.free_between(510.0, 530.0), "a glyph's box reaches it");
        assert!(ink.free_between(400.0, 450.0));

        // A decoration: its stroke reaches the band though its centre
        // does not.
        let mut ink = PageInk::default();
        ink.glyphs.push(Ink {
            face: FaceId(0),
            thick: false,
            id: 1,
            size: 9.0,
            x: 0.0,
            y: 500.0,
            turned: false,
        });
        ink.bars.push(Bar {
            kind: Decoration::Underline,
            x0: 0.0,
            x1: 10.0,
            // 0.1 em under this baseline, at 11 pt: 528.2.
            y: 527.1,
            em: 11.0,
            thick: HAIRLINE,
        });
        assert!(
            !ink.free_between(517.0, 528.0),
            "the stroke reaches the band"
        );
        assert!(ink.free_between(529.0, 540.0), "below the stroke");
    }

    #[test]
    fn a_page_with_ink_in_the_folio_band_gets_no_number() {
        let mut taken = PageInk::default();
        taken.images.push(ImageInk {
            id: ImageId::test(0),
            x: 0.0,
            y: 500.0,
            width: 300.0,
            height: 40.0,
            turned: false,
        });
        folio::add(&mut taken, 1, &mut Shaper::new());
        assert!(taken.glyphs.is_empty(), "the image keeps the number out");

        let mut free = PageInk::default();
        free.images.push(ImageInk {
            id: ImageId::test(0),
            x: 0.0,
            y: 100.0,
            width: 300.0,
            height: 40.0,
            turned: false,
        });
        folio::add(&mut free, 1, &mut Shaper::new());
        assert_eq!(free.glyphs.len(), 1, "a clear margin gets its number");
    }

    /// The book of an EPUB of `files`, its package `p.opf`.
    fn epub_of(files: &[(&str, &[u8])]) -> Book {
        use std::io::{Cursor, Write};
        use zip::write::SimpleFileOptions;
        let container = r#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="p.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let container = [("META-INF/container.xml", container.as_bytes())];
        for (name, data) in container.iter().chain(files) {
            w.start_file(*name, SimpleFileOptions::default()).unwrap();
            w.write_all(data).unwrap();
        }
        let bytes = w.finish().unwrap().into_inner();
        let epub = noido_epub::open(&bytes, 8 << 20).unwrap();
        typeset_epub(&epub, PdfBytes::from(bytes))
    }

    /// An EPUB whose one spine item is a cover image of `size` pixels.
    fn cover_book(size: (u32, u32)) -> Book {
        use std::io::Cursor;
        let opf = r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>t</dc:title></metadata><manifest><item id="c" href="c.xhtml" media-type="application/xhtml+xml"/><item id="i" href="c.png" media-type="image/png" properties="cover-image"/></manifest><spine><itemref idref="c"/></spine><guide><reference type="cover" href="c.xhtml"/></guide></package>"#;
        let page = r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><div><img src="c.png" alt="Cover"/></div></body></html>"#;
        let mut png = Cursor::new(Vec::new());
        image::RgbImage::from_pixel(size.0, size.1, image::Rgb([200, 0, 0]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        epub_of(&[
            ("p.opf", opf.as_bytes()),
            ("c.xhtml", page.as_bytes()),
            ("c.png", png.get_ref()),
        ])
    }

    #[test]
    fn a_cover_that_stops_above_the_margin_gets_its_number() {
        // 30 x 10 px: wide, so it keeps the paper's width and leaves the
        // margin under it empty.
        let book = cover_book((30, 10));
        let baselines: Vec<f32> = book.ink[0].glyphs.iter().map(|g| g.y).collect();
        assert_eq!(
            baselines,
            [PAPER.height - FOLIO_BOTTOM],
            "the empty margin gets the number"
        );
    }

    #[test]
    fn a_cover_that_reaches_the_margin_gets_no_number() {
        let path = format!("{}/../../fixtures/book.epub", env!("CARGO_MANIFEST_DIR"));
        let bytes = std::fs::read(path).unwrap();
        let epub = noido_epub::open(&bytes, 8 << 20).unwrap();
        let book = typeset_epub(&epub, PdfBytes::from(bytes));
        assert!(
            book.ink[0].glyphs.is_empty(),
            "the cover's image leaves no room for a number"
        );
        // The cover counts as page 1 though it prints nothing: the first
        // text page reads 2, the next 3.
        let mut shaper = Shaper::new();
        for (page, number) in [(1, 2), (2, 3)] {
            assert_eq!(
                margin_glyphs(&book, page),
                set_number(number, &mut shaper),
                "page {page}"
            );
        }
    }
}
