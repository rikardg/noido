//! Text extraction: an interpreter device that records glyphs instead of
//! drawing them.

use hayro::hayro_interpret::font::{Glyph as HayroGlyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, RenderContent, SoftMask, interpret, interpret_page,
};
use hayro::hayro_syntax::content::TypedIter;
use hayro::hayro_syntax::object::{Array, Stream};
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::{Affine, BezPath, Point as KurboPoint, Rect};
use noido_engine::{Glyph, Point, Quad};
use std::ops::Range;

/// Glyph space units per em.
const EM: f64 = 1000.0;
/// How far a glyph's box reaches below and above the baseline, in glyph
/// units. hayro doesn't give fonts' ascent and descent.
const DESCENT: f64 = 200.0;
const ASCENT: f64 = 800.0;
/// The advance assumed when the font gives none.
const DEFAULT_ADVANCE: f64 = 500.0;

/// The glyphs drawn on `page`, in page space.
///
/// hayro's own walk over a page keeps the page's content for as long as the
/// document is open. Text is read for every page, so the content is decoded
/// here and dropped, and hayro only walks the annotations. The one
/// difference: hayro leaves out annotations after content that opens a
/// hidden layer and doesn't close it; here their text is read.
pub fn page_glyphs(page: &Page<'_>) -> Vec<Glyph> {
    let cache = InterpreterCache::new();
    let (width, height) = page.render_dimensions();
    let context = |render_content| {
        Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
            &cache,
            page.xref(),
            InterpreterSettings {
                render_content,
                ..Default::default()
            },
        )
    };
    let mut device = TextDevice::default();
    if let Some(content) = content(page) {
        let mut context = context(RenderContent::PAGE);
        let operations = TypedIter::new(&content);
        interpret(operations, page.resources(), &mut context, &mut device);
    }
    let mut context = context(RenderContent::ANNOTATIONS);
    interpret_page(page, &mut context, &mut device);
    device.glyphs
}

/// The page's content, decoded as `Page::page_stream` does it.
fn content(page: &Page<'_>) -> Option<Vec<u8>> {
    const CONTENTS: &[u8] = b"Contents";
    let decoded = |stream: Stream<'_>| Some(stream.decoded_data().ok()?.into_owned());
    if let Some(stream) = page.raw().get::<Stream<'_>>(CONTENTS) {
        return decoded(stream);
    }
    let streams = page.raw().get::<Array<'_>>(CONTENTS)?;
    let mut content = Vec::new();
    for part in streams.filter_iter::<Stream<'_>>().filter_map(decoded) {
        content.extend(part);
        // Two streams are two words where they meet.
        content.push(b' ');
    }
    Some(content)
}

#[derive(Default)]
struct TextDevice {
    glyphs: Vec<Glyph>,
    /// The glyph runs drawn so far.
    runs: u32,
    /// Where in `glyphs` the glyphs of the last call to this method are,
    /// when that call filled. Text that is both filled and stroked comes as
    /// a fill and then the same glyphs stroked; the stroke adds nothing to
    /// the text, so it is dropped (issue #114).
    last_fill: Option<Range<usize>>,
}

impl<'a> Device<'a> for TextDevice {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        let just_filled = self.last_fill.take();
        let start = self.glyphs.len();
        let invisible = matches!(mode, DrawMode::Invisible);
        for glyph in run.glyphs() {
            let t: Affine = props.transform * glyph.transform();
            let at = |x: f64, y: f64| {
                let p = t * KurboPoint::new(x, y);
                Point {
                    x: p.x as f32,
                    y: p.y as f32,
                }
            };
            let origin = at(0.0, 0.0);
            let size = (t * KurboPoint::new(0.0, EM) - t * KurboPoint::ORIGIN).hypot();
            // The advance is the width the PDF states; for a font it does not
            // embed, hayro also stretches that width inside the glyph
            // transform, so the box comes out too wide (issue #57).
            let advance = match &**glyph {
                HayroGlyph::Outline(outline) => outline.advance_width().map(f64::from),
                HayroGlyph::Type3(type3) => type3.advance_width().map(f64::from),
            }
            .unwrap_or(DEFAULT_ADVANCE);
            let text = match glyph.as_unicode() {
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(s)) => s,
                None => String::new(),
            };
            self.glyphs.push(Glyph {
                text,
                origin,
                size: size as f32,
                quad: Quad {
                    corners: [
                        at(0.0, -DESCENT),
                        at(advance, -DESCENT),
                        at(advance, ASCENT),
                        at(0.0, ASCENT),
                    ],
                },
                invisible,
                run: self.runs,
            });
        }
        let drawn = start..self.glyphs.len();
        if matches!(mode, DrawMode::Stroke(_))
            && just_filled.is_some_and(|fill| {
                let before = &self.glyphs[fill];
                let now = &self.glyphs[drawn.clone()];
                before.len() == now.len() && before.iter().zip(now).all(|(a, b)| same_drawing(a, b))
            })
        {
            self.glyphs.truncate(start);
            return;
        }
        if matches!(mode, DrawMode::Fill(_)) {
            self.last_fill = Some(drawn);
        }
        self.runs += 1;
    }
}

/// Whether two records are one glyph drawn in one place, whatever run each
/// is counted in.
fn same_drawing(a: &Glyph, b: &Glyph) -> bool {
    a.text == b.text
        && a.origin == b.origin
        && a.size == b.size
        && a.quad == b.quad
        && a.invisible == b.invisible
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use hayro::hayro_syntax::Pdf;

    use super::*;
    use crate::test_pdf::{bytes_of, pdf_of};

    /// A page that draws `streams`, its content written as `contents`, with
    /// an annotation that draws "note".
    fn page_of(contents: &str, streams: &[&str]) -> Vec<String> {
        let streams: Vec<_> = streams.iter().map(|data| ("", *data)).collect();
        page_with(contents, &streams)
    }

    /// [`page_of`] with keys for the dictionary of each stream.
    fn page_with(contents: &str, streams: &[(&str, &str)]) -> Vec<String> {
        let stream = |keys: &str, data: &str| {
            format!(
                "<< {keys} /Length {} >>\nstream\n{data}\nendstream",
                data.len()
            )
        };
        let font = "/Resources << /Font << /F << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>";
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] {font} /Contents {contents} /Annots [4 0 R] >>"
            ),
            "<< /Type /Annot /Subtype /Stamp /Rect [20 20 120 60] /AP << /N 5 0 R >> >>".into(),
            stream(
                &format!("/Type /XObject /Subtype /Form /BBox [0 0 100 40] {font}"),
                "BT /F 12 Tf 5 5 Td (note) Tj ET",
            ),
        ];
        objects.extend(streams.iter().map(|(keys, data)| stream(keys, data)));
        objects
    }

    /// The glyphs as hayro's own walk over the page gives them.
    fn walked(page: &Page<'_>) -> Vec<Glyph> {
        let cache = InterpreterCache::new();
        let (width, height) = page.render_dimensions();
        let mut context = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
            &cache,
            page.xref(),
            InterpreterSettings::default(),
        );
        let mut device = TextDevice::default();
        interpret_page(page, &mut context, &mut device);
        device.glyphs
    }

    #[test]
    fn the_glyphs_are_those_of_hayros_walk() {
        // The second stream goes on in the state the first left, and is
        // parted from it by a space: "Tf" and "20" are not one word.
        let (first, second) = ("0.5 0 0 0.5 0 0 cm BT /F 12 Tf", "20 90 Td (two) Tj ET");
        let pages = [
            ("6 0 R", vec!["BT /F 12 Tf 20 90 Td (one) Tj ET"], "onenote"),
            ("[6 0 R 7 0 R]", vec![first, second], "twonote"),
            // Content that isn't there, and content whose states are left
            // open: the annotation is drawn all the same.
            ("9 0 R", vec![], "note"),
            ("6 0 R", vec!["q q 2 0 0 2 0 0 cm"], "note"),
        ];
        for (contents, streams, text) in pages {
            let pdf = pdf_of(&page_of(contents, &streams));
            let page = &pdf.pages()[0];
            let glyphs = page_glyphs(page);
            let read: String = glyphs.iter().map(|g| g.text.as_str()).collect();
            assert_eq!(read, text, "{contents}");
            assert_eq!(glyphs, walked(page), "{contents}");
        }
    }

    #[test]
    fn a_part_that_cant_be_decoded_is_left_out_alone() {
        let one = ("", "BT /F 12 Tf 20 90 Td (one) Tj ET");
        let image = ("/Filter /DCTDecode", "no text");
        let pdf = pdf_of(&page_with("[6 0 R 7 0 R]", &[image, one]));
        let page = &pdf.pages()[0];
        assert_eq!(page_glyphs(page), walked(page));
        assert_eq!(page_glyphs(page).len(), "onenote".len());
    }

    /// A file that counts how often it is read.
    struct Counted(Vec<u8>, AtomicUsize);

    impl AsRef<[u8]> for Counted {
        fn as_ref(&self) -> &[u8] {
            self.1.fetch_add(1, Ordering::SeqCst);
            &self.0
        }
    }

    /// Text is read for every page, so what stays of each adds up to the
    /// content of the whole document.
    #[test]
    fn reading_text_leaves_no_content_with_hayro() {
        let objects = page_of("6 0 R", &["BT /F 12 Tf 20 90 Td (one) Tj ET"]);
        let file = Arc::new(Counted(bytes_of(&objects), AtomicUsize::new(0)));
        let pdf = Pdf::new(file.clone()).unwrap();
        let page = &pdf.pages()[0];
        // Whether asking for the content reads the file: not if it is kept.
        let reads = || {
            let before = file.1.load(Ordering::SeqCst);
            page.page_stream().expect("content");
            file.1.load(Ordering::SeqCst) > before
        };
        page_glyphs(page);
        assert!(reads(), "the content was kept");
        assert!(!reads(), "hayro keeps what it is asked for");
    }
}
