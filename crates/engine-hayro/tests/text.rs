use engine_hayro::HayroEngine;
use noido_engine::{Document, EngineError, Glyph, PdfBytes, PdfEngine};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures");

fn open(name: &str) -> Box<dyn Document> {
    let bytes: PdfBytes = PdfBytes::from(std::fs::read(format!("{FIXTURES}/{name}")).unwrap());
    HayroEngine::default().open(bytes).unwrap()
}

/// The glyphs' text with whitespace removed.
fn letters(glyphs: &[Glyph]) -> String {
    glyphs
        .iter()
        .flat_map(|g| g.text.chars())
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// The glyphs that aren't whitespace.
fn visible(glyphs: &[Glyph]) -> Vec<&Glyph> {
    glyphs
        .iter()
        .filter(|g| !g.text.trim().is_empty())
        .collect()
}

fn assert_inside_page(doc: &dyn Document, page: usize, glyphs: &[Glyph]) {
    let size = doc.page_size(page).unwrap();
    for g in glyphs {
        let (min, max) = g.quad.bounds();
        assert!(
            min.x >= 0.0 && min.y >= 0.0 && max.x <= size.width && max.y <= size.height,
            "{:?} outside {size:?}",
            g.quad
        );
    }
}

#[test]
fn text_glyphs_in_order() {
    let glyphs = open("text.pdf").text(0).unwrap();
    assert_eq!(letters(&glyphs), "HelloWorldnoido");
}

#[test]
fn type3_glyphs_have_their_widths() {
    // Each glyph is a quarter em wide, whatever its outline stream draws:
    // the box is the advance the pen takes, which comes from /Widths.
    let glyphs = open("type3.pdf").text(0).unwrap();
    let glyphs = visible(&glyphs);
    assert_eq!(glyphs.len(), 3);
    for glyph in glyphs {
        let width = glyph.quad.corners[1].x - glyph.quad.corners[0].x;
        assert!((width - 3.0).abs() < 0.05, "{width} pt wide, not 3");
    }
}

#[test]
fn text_glyph_positions() {
    let glyphs = open("text.pdf").text(0).unwrap();
    let glyphs = visible(&glyphs);
    let first = glyphs[0];
    assert!((first.origin.x - 72.0).abs() < 0.5, "{:?}", first.origin);
    assert!((first.origin.y - 92.0).abs() < 0.5, "{:?}", first.origin);
    assert!((first.size - 12.0).abs() < 0.01, "{}", first.size);
    let (min, max) = first.quad.bounds();
    assert!((min.y - (92.0 - 9.6)).abs() < 0.1, "{min:?}");
    assert!((max.y - (92.0 + 2.4)).abs() < 0.1, "{max:?}");
    // Top is above bottom on the page.
    assert!(first.quad.corners[3].y < first.quad.corners[0].y);
    for pair in glyphs[..5].windows(2) {
        assert!(pair[1].origin.x > pair[0].origin.x);
    }
}

#[test]
fn text_glyphs_inside_page() {
    let doc = open("text.pdf");
    assert_inside_page(doc.as_ref(), 0, &doc.text(0).unwrap());
}

#[test]
fn rotated_page_text() {
    let doc = open("text.pdf");
    let glyphs = doc.text(1).unwrap();
    assert_eq!(letters(&glyphs), "HelloWorldnoido");
    let hello = &visible(&glyphs)[..5];
    for pair in hello.windows(2) {
        assert!((pair[1].origin.x - pair[0].origin.x).abs() < 0.5);
        assert!(pair[1].origin.y > pair[0].origin.y);
    }
    assert_inside_page(doc.as_ref(), 1, &glyphs);
}

#[test]
fn glyphs_of_one_text_operator_share_a_run() {
    // "(Hello World) Tj … (noido) Tj": two runs.
    let glyphs = open("text.pdf").text(0).unwrap();
    let runs: Vec<(&str, u32)> = glyphs.iter().map(|g| (g.text.as_str(), g.run)).collect();
    let (hello, noido) = runs.split_at(11);
    assert!(hello.iter().all(|(_, r)| *r == hello[0].1), "{runs:?}");
    assert!(noido.iter().all(|(_, r)| *r == noido[0].1), "{runs:?}");
    assert_ne!(hello[0].1, noido[0].1, "{runs:?}");
}

#[test]
fn a_tj_array_is_one_run() {
    // "[(E)-69.6 (AG)-17.6 (L)-48.1 (E)-14 ( E)-51 (Y)-73.4 (E)] TJ",
    // then "(next) Tj".
    let glyphs = open("tj.pdf").text(0).unwrap();
    let runs: Vec<(&str, u32)> = glyphs.iter().map(|g| (g.text.as_str(), g.run)).collect();
    let (heading, next) = runs.split_at(9);
    assert_eq!(letters(&glyphs), "EAGLEEYEnext");
    assert!(heading.iter().all(|(_, r)| *r == heading[0].1), "{runs:?}");
    assert!(next.iter().all(|(_, r)| *r == next[0].1), "{runs:?}");
    assert_ne!(heading[0].1, next[0].1, "{runs:?}");
}

#[test]
fn filled_and_stroked_text_appears_once() {
    // Mode 2 fills the glyphs and then strokes the same ones: one line of
    // text, however many times hayro draws it (issue #114).
    let glyphs = open("render-modes.pdf").text(0).unwrap();
    assert_eq!(letters(&glyphs), "EAGLEEYE");
    assert!(glyphs.iter().all(|g| !g.invisible));
}

#[test]
fn filled_stroked_and_clipped_text_appears_once() {
    let glyphs = open("render-modes.pdf").text(1).unwrap();
    assert_eq!(letters(&glyphs), "EAGLEEYE");
}

#[test]
fn stroke_only_text_appears_once() {
    // Mode 1 has no fill to repeat, so its stroke is the text.
    let glyphs = open("render-modes.pdf").text(2).unwrap();
    assert_eq!(letters(&glyphs), "outline");
    assert!(glyphs.iter().all(|g| !g.invisible));
}

#[test]
fn stroke_only_text_after_a_fill_is_kept() {
    // Only the stroke that repeats a fill is dropped: a stroke-only run of
    // its own, even the one right after a fill, is text.
    let glyphs = open("render-modes.pdf").text(4).unwrap();
    assert_eq!(letters(&glyphs), "filledstroked");
}

#[test]
fn a_stroke_in_a_fill_s_box_is_a_different_glyph() {
    // "5" filled and "3" stroked in the same place: one width in Helvetica,
    // so their boxes are equal and only the text tells them apart.
    let glyphs = open("render-modes.pdf").text(5).unwrap();
    assert_eq!(letters(&glyphs), "53");
    let (filled, stroked) = (&glyphs[0], &glyphs[1]);
    assert_eq!(filled.quad, stroked.quad);
    assert_eq!(filled.origin, stroked.origin);
}

#[test]
fn invisible_text_is_kept() {
    // Mode 3 is how OCR text layers are drawn: nothing on the page, but all
    // of the text.
    let glyphs = open("render-modes.pdf").text(3).unwrap();
    assert_eq!(letters(&glyphs), "secret");
    assert!(glyphs.iter().all(|g| g.invisible));
}

#[test]
fn text_on_blank_page_is_empty() {
    assert!(open("two-pages.pdf").text(1).unwrap().is_empty());
}

#[test]
fn text_page_out_of_range() {
    assert!(matches!(
        open("text.pdf").text(5),
        Err(EngineError::PageOutOfRange { page: 5, count: 2 })
    ));
}
