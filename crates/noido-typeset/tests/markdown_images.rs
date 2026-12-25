//! Images in markdown: `images.md` and its `pics/`, see
//! fixtures/make_fixtures.py, and files made here.

use std::path::{Path, PathBuf};

use noido_core::Typography;
use noido_engine::{Glyph, LinkTarget, PdfBytes, PdfEngine, PixelRect};
use noido_image::test_util::jpeg_claiming;
use noido_typeset::{Book, TypesetEngine, typeset, typeset_in};

const BLUE: [u8; 4] = [0, 0, 200, 255];
const RED: [u8; 4] = [200, 0, 0, 255];

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn images_md() -> String {
    std::fs::read_to_string(fixtures().join("images.md")).unwrap()
}

/// (left, top, width, height) in points.
fn rect(g: &Glyph) -> (f32, f32, f32, f32) {
    let (from, to) = g.quad.bounds();
    (from.x, from.y, to.x - from.x, to.y - from.y)
}

/// The glyphs with this text, with their pages. A text set as text is one
/// glyph per character; one of several characters is an image's.
fn glyphs(book: &Book, text: &str) -> Vec<(usize, Glyph)> {
    (0..book.page_count())
        .flat_map(|page| book.glyphs(page).into_iter().map(move |g| (page, g)))
        .filter(|(_, g)| g.text == text)
        .collect()
}

fn all_text(book: &Book) -> String {
    (0..book.page_count())
        .flat_map(|page| book.glyphs(page))
        .map(|g| g.text)
        .collect()
}

/// The colour of `page` at a point, at one pixel a point.
fn colour(book: &Book, page: usize, x: f32, y: f32) -> [u8; 4] {
    let tile = PixelRect {
        x: 0,
        y: 0,
        width: 365,
        height: 561,
    };
    let image = book.render_tile(page, 1.0, tile).unwrap();
    let at = (y as usize * image.width() as usize + x as usize) * 4;
    image.pixels()[at..at + 4].try_into().unwrap()
}

/// The one image standing for `alt`, which is the plate: its page and
/// rectangle, its colours checked.
fn plate(book: &Book, alt: &str) -> (usize, (f32, f32, f32, f32)) {
    let found = glyphs(book, alt);
    assert_eq!(found.len(), 1, "{alt}");
    let (page, g) = &found[0];
    let (x, y, w, h) = rect(g);
    assert_eq!(
        colour(book, *page, x + w * 0.25, y + h / 2.0),
        BLUE,
        "{alt}"
    );
    assert_eq!(colour(book, *page, x + w * 0.75, y + h / 2.0), RED, "{alt}");
    (*page, (x, y, w, h))
}

fn png(path: &Path, width: u32, height: u32, rgb: [u8; 3]) {
    image::RgbImage::from_pixel(width, height, image::Rgb(rgb))
        .save_with_format(path, image::ImageFormat::Png)
        .unwrap();
}

#[test]
fn an_image_alone_is_a_centred_figure() {
    let book = typeset_in(&images_md(), &fixtures());
    let (_, (x, _, w, h)) = plate(&book, "A plate");
    // 40 x 20 px at three quarters of a point.
    assert!(
        (w - 30.0).abs() < 0.01 && (h - 15.0).abs() < 0.01,
        "{w} x {h}"
    );
    assert!((x + w / 2.0 - 365.67 / 2.0).abs() < 0.01, "{x}");
}

#[test]
fn an_image_in_text_stays_in_its_line() {
    let book = typeset_in(&images_md(), &fixtures());
    let (page, dot) = glyphs(&book, "small dot").remove(0);
    let (x, y, w, h) = rect(&dot);
    assert!(
        (w - 6.0).abs() < 0.01 && (h - 6.0).abs() < 0.01,
        "{w} x {h}"
    );
    assert_eq!(colour(&book, page, x + 3.0, y + 3.0), [0, 0, 0, 255]);
    // The text around it is on its line.
    let line = book
        .glyphs(page)
        .into_iter()
        .filter(|g| (g.origin.y - dot.origin.y).abs() < 0.01 && !g.text.is_empty())
        .map(|g| g.text)
        .collect::<String>();
    assert!(line.starts_with("A small dot dot in the"), "{line}");
}

#[test]
fn an_image_in_a_link_is_the_links_area() {
    let book = typeset_in(&images_md(), &fixtures());
    let (page, (x, y, w, h)) = plate(&book, "A linked plate");
    let link = book
        .links(page)
        .into_iter()
        .find(|l| l.target == LinkTarget::Web("https://example.org/".into()))
        .expect("the link");
    let area = &link.areas[0];
    assert!((area.x - x).abs() < 0.01 && (area.width - w).abs() < 0.01);
    assert!(area.y <= y + 0.01 && area.y + area.height >= y + h - 0.01);
}

#[test]
fn a_reference_image_is_drawn() {
    let book = typeset_in(&images_md(), &fixtures());
    plate(&book, "A plate by reference");
}

#[test]
fn images_not_drawn_are_their_alt_text() {
    let book = typeset_in(&images_md(), &fixtures());
    let text = all_text(&book);
    for alt in ["A missing one", "One on the web", "In a cell"] {
        assert!(text.contains(alt), "{alt}: {text}");
        // Set as text, a glyph a character.
        assert!(glyphs(&book, alt).is_empty(), "{alt} is drawn");
    }
}

#[test]
fn without_a_folder_no_image_is_drawn() {
    let book = typeset(&images_md());
    assert!(all_text(&book).contains("A plate"));
    assert!(glyphs(&book, "A plate").is_empty());
}

#[test]
fn an_image_outside_the_folder_is_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let docs = dir.path().join("docs");
    std::fs::create_dir(&docs).unwrap();
    let picture = dir.path().join("a b.png");
    png(&picture, 40, 20, [0, 150, 0]);
    let source = format!(
        "![above](../a%20b.png)\n\n![absolute](<{0}>)\n\n![url](<file://{0}>)\n",
        picture.display()
    );
    let book = typeset_in(&source, &docs);
    assert_eq!(glyphs(&book, "above").len(), 1);
    if cfg!(unix) {
        assert_eq!(glyphs(&book, "absolute").len(), 1);
        assert_eq!(glyphs(&book, "url").len(), 1);
    }
}

/// The colour in the middle of the one image standing for `alt`, and its
/// width over its height.
fn middle(book: &Book, alt: &str) -> ([u8; 4], f32) {
    let found = glyphs(book, alt);
    assert_eq!(found.len(), 1, "{alt}");
    let (x, y, w, h) = rect(&found[0].1);
    (colour(book, found[0].0, x + w / 2.0, y + h / 2.0), w / h)
}

#[test]
fn a_very_large_jpeg_is_drawn_and_a_png_is_its_alt_text() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, data: Vec<u8>| std::fs::write(dir.path().join(name), data).unwrap();
    write("wide.jpg", jpeg_claiming(8000, 6000, None));
    write("turned.jpg", jpeg_claiming(8000, 6000, Some(6)));
    write("over.jpg", jpeg_claiming(12_000, 12_000, None));
    let comic = std::fs::File::open(fixtures().join("comic-huge.cbz")).unwrap();
    let mut comic = zip::ZipArchive::new(comic).unwrap();
    let mut png = Vec::new();
    std::io::copy(&mut comic.by_index(0).unwrap(), &mut png).unwrap();
    write("over.png", png);
    let source = "![a wide one](wide.jpg)\n\n![a turned one](turned.jpg)\n\n\
                  ![no jpeg](over.jpg)\n\n![no png](over.png)\n";
    let book = typeset_in(source, dir.path());
    for (alt, shape) in [("a wide one", 8.0 / 6.0), ("a turned one", 6.0 / 8.0)] {
        let (colour, drawn) = middle(&book, alt);
        assert!((drawn - shape).abs() < 0.001, "{alt}: {drawn}");
        assert_ne!(colour, [255; 4], "{alt} is a frame");
    }
    let text = all_text(&book);
    for alt in ["no jpeg", "no png"] {
        assert!(text.contains(alt), "{alt}: {text}");
        assert!(glyphs(&book, alt).is_empty(), "{alt} is drawn");
    }
}

#[test]
fn an_image_that_changed_size_since_the_layout_is_a_frame() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.png");
    let green = [0, 150, 0, 255];
    png(&path, 40, 20, [200, 0, 0]);
    // The pixels are read when a page is drawn: the same size will do.
    let book = typeset_in("![alt](a.png)\n", dir.path());
    png(&path, 40, 20, [0, 150, 0]);
    assert_eq!(middle(&book, "alt").0, green);
    // Another size would be drawn out of shape.
    let book = typeset_in("![alt](a.png)\n", dir.path());
    png(&path, 20, 40, [200, 0, 0]);
    assert_eq!(middle(&book, "alt").0, [255; 4]);
}

#[test]
fn the_engine_draws_the_images_of_its_folder() {
    let bytes = || PdfBytes::from(images_md().into_bytes());
    let has_plate = |engine: TypesetEngine| {
        let document = engine.open(bytes()).unwrap();
        (0..document.page_count())
            .flat_map(|page| document.text(page).unwrap())
            .any(|g| g.text == "A plate")
    };
    assert!(has_plate(TypesetEngine::new(
        Some(fixtures()),
        &Typography::pocketbook()
    )));
    assert!(!has_plate(TypesetEngine::default()));
}

#[test]
fn the_layout_key_follows_the_images_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let key = |source: &str| {
        TypesetEngine::new(Some(dir.path().to_path_buf()), &Typography::pocketbook())
            .open(PdfBytes::from(source.as_bytes().to_vec()))
            .unwrap()
            .layout_key()
            .unwrap()
    };
    let plain = key("Text.\n");
    let source = "![one](a.png)\n\n![two](b.png)\n";
    // Laid out as it always was: no place saved in it needs finding.
    assert_eq!(key(source), plain);
    png(&dir.path().join("a.png"), 40, 20, [0; 3]);
    let one = key(source);
    assert_ne!(one, plain);
    // The same pages each time.
    assert_eq!(key(source), one);
    // Only its size moves the text.
    png(&dir.path().join("a.png"), 40, 20, [9; 3]);
    assert_eq!(key(source), one);
    png(&dir.path().join("a.png"), 40, 60, [0; 3]);
    let taller = key(source);
    assert_ne!(taller, one);
    // The same size elsewhere is another layout.
    std::fs::rename(dir.path().join("a.png"), dir.path().join("b.png")).unwrap();
    let moved = key(source);
    assert!(moved != taller && moved != plain);
}

/// A folder with `small.png`, which stays in its line, and `big.png`, too
/// tall for one.
fn small_and_big() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    png(&dir.path().join("small.png"), 8, 8, [0; 3]);
    png(&dir.path().join("big.png"), 40, 60, [0; 3]);
    dir
}

/// The titles of the outline, those of nested entries after their parent's.
fn titles(book: &Book) -> Vec<String> {
    fn add(entries: Vec<noido_engine::OutlineEntry>, to: &mut Vec<String>) {
        for entry in entries {
            to.push(entry.title);
            add(entry.children, to);
        }
    }
    let mut titles = Vec::new();
    add(book.outline(), &mut titles);
    titles
}

#[test]
fn a_heading_with_images_is_one_entry_without_them() {
    let dir = small_and_big();
    for (heading, title) in [
        ("# ![Logo](small.png) One", "One"),
        ("# One ![Logo](small.png)", "One"),
        ("# ![Logo](big.png) One", "One"),
        ("# One ![Logo](big.png) two", "One two"),
        (
            "# One ![a](small.png) two ![b](big.png) three",
            "One two three",
        ),
        ("# One ![Logo](none.png) two", "One two"),
        ("# [![Logo](small.png)](http://x.org) One", "One"),
    ] {
        let book = typeset_in(&format!("{heading}\n\nText.\n"), dir.path());
        assert_eq!(titles(&book), [title], "{heading}");
        let first = book.properties().title;
        assert_eq!(first.as_deref(), Some(title), "{heading}");
    }
}

#[test]
fn a_heading_of_only_images_goes_by_their_alt_text() {
    let dir = small_and_big();
    for (heading, title) in [
        ("# ![Logo](small.png)", "Logo"),
        ("# ![Logo](big.png)", "Logo"),
        ("# ![Logo](none.png)", "Logo"),
        ("# ![A](small.png) ![B](big.png)", "A B"),
        ("# ![](small.png)![B](small.png)", "B"),
    ] {
        let book = typeset_in(&format!("{heading}\n\nText.\n"), dir.path());
        assert_eq!(titles(&book), [title], "{heading}");
        let first = book.properties().title;
        assert_eq!(first.as_deref(), Some(title), "{heading}");
    }
    // No alt text, or only the file's name: nothing to call it by, as an
    // empty heading.
    for heading in ["# ![](big.png)", "# ![](small.png)", "# ![big](big.png)"] {
        let book = typeset_in(&format!("{heading}\n\n## Two\n"), dir.path());
        assert_eq!(titles(&book), ["Two"], "{heading}");
        let first = book.properties().title;
        assert_eq!(first.as_deref(), Some("Two"), "{heading}");
    }
}

#[test]
fn an_entry_goes_to_where_its_heading_starts() {
    let dir = small_and_big();
    let source = "# One\n\n# ![Logo](big.png) Two\n\n# ![Three](big.png)\n";
    let book = typeset_in(source, dir.path());
    let first_line = book.named_destination("one").unwrap().y;
    let targets: Vec<_> = book.outline().into_iter().map(|e| e.target).collect();
    for (page, target) in targets.into_iter().enumerate() {
        let Some(LinkTarget::Internal(at)) = target else {
            panic!("{target:?}");
        };
        assert_eq!((at.page, at.y), (page, first_line));
    }
}

#[test]
fn a_heading_with_images_has_the_anchor_of_its_text() {
    let dir = small_and_big();
    let page = |source: &str, name: &str| {
        let book = typeset_in(source, dir.path());
        book.named_destination(name).map(|at| at.page)
    };
    // As GitHub makes them: an image is nothing, the spaces by it stay.
    for image in ["small", "big", "none"] {
        let source = format!("# A\n\n# One ![Logo]({image}.png) two\n");
        assert_eq!(page(&source, "one--two"), Some(1), "{image}");
        // The text around it is no heading of its own.
        let source = format!("# A\n\n# Set ![Logo]({image}.png) up\n\n# Set\n\n# Up\n");
        assert_eq!(page(&source, "set"), Some(2), "{image}");
        assert_eq!(page(&source, "up"), Some(3), "{image}");
        let source = format!("# A\n\n# ![Logo]({image}.png)\n");
        assert_eq!(page(&source, "logo"), Some(1), "{image}");
        // An alt text takes no other heading's anchor.
        let source = format!("# ![Logo]({image}.png)\n\n# Logo\n\n# Logo\n");
        assert_eq!(page(&source, "logo"), Some(1), "{image}");
        assert_eq!(page(&source, "logo-1"), Some(2), "{image}");
        assert_eq!(page(&source, "logo-2"), Some(0), "{image}");
    }
}

/// The number "1" of the note on `book`'s first page: the last full-size
/// "1" there, the reference being smaller. The page's own is not among its
/// glyphs.
fn note_number(book: &Book, source: &str) -> Glyph {
    let found = book.glyphs(0).into_iter().filter(|g| g.text == "1");
    let numbers: Vec<_> = found.filter(|g| g.size > 9.0).collect();
    assert_eq!(numbers.len(), 1, "{source}");
    numbers[0].clone()
}

#[test]
fn a_note_that_begins_with_an_image_has_its_number_beside_it() {
    let dir = small_and_big();
    // As wide as the page, and wider.
    png(&dir.path().join("wide.png"), 1200, 300, [0; 3]);
    let number_of_text = {
        let source = "Text[^a].\n\n[^a]: Words.\n";
        rect(&note_number(&typeset(source), source)).0
    };
    for image in ["small", "big", "wide"] {
        for after in ["", " and words", "\n\n    More words."] {
            let source = format!("Text[^a].\n\n[^a]: ![Plate]({image}.png){after}\n");
            // A small one in a line of text is in it, after the number.
            let book = typeset_in(&source, dir.path());
            let number = note_number(&book, &source);
            let plate = glyphs(&book, "Plate").remove(0);
            assert_eq!(plate.0, 0, "{source}");
            let (x, y, w, _) = rect(&plate.1);
            let (left, _, width, _) = rect(&number);
            assert!((left - number_of_text).abs() < 0.01, "{source}: {left}");
            assert!(left + width < x, "{source}: {left} + {width}, {x}");
            // Inside the right margin.
            assert!(x + w < 365.67 - 30.0, "{source}: {x} + {w}");
            if image != "small" {
                // As the first line of a text there has it.
                let below = number.origin.y - y;
                assert!((5.0..14.0).contains(&below), "{source}: {below}");
            }
        }
    }
}

#[test]
fn a_note_that_begins_with_a_table_has_its_number_beside_it() {
    let source = "Text[^a].\n\n[^a]:\n    | Alpha | Beta |\n    |---|---|\n    | c | d |\n";
    let book = typeset(source);
    let number = note_number(&book, source);
    let glyphs = book.glyphs(0);
    let cell = glyphs.iter().find(|g| g.text == "A").unwrap();
    assert!((number.origin.y - cell.origin.y).abs() < 0.01);
    assert!(rect(&number).0 + rect(&number).2 < rect(cell).0);
}

#[test]
fn a_note_that_begins_with_a_list_of_images_has_its_number_after_the_bullet() {
    let dir = small_and_big();
    let source = "Text[^a].\n\n[^a]: - ![Plate](big.png)\n";
    let book = typeset_in(source, dir.path());
    let (_, bullet) = glyphs(&book, "\u{2022}").remove(0);
    let (_, plate) = glyphs(&book, "Plate").remove(0);
    let number = rect(&note_number(&book, source));
    let bullet = rect(&bullet);
    assert!(bullet.0 + bullet.2 < number.0);
    assert!(number.0 + number.2 < rect(&plate).0);
}
