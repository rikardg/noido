//! Every kind of content is laid out as the snapshots in `layouts/` say. A
//! place saved in a document is a point on a page, for as long as its layout
//! key is the same: a change that moves text has to change the key.
//! `docs/superpowers/specs/2026-12-25-layout-snapshots-design.md`

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};

use noido_core::Typography;
use noido_engine::{Document, Glyph, PdfBytes, PdfEngine, Point};
use noido_typeset::TypesetEngine;

const RENEW: &str = "NOIDO_RENEW_LAYOUTS";
/// The lines on a page of Pocketbook, which the samples are written for, and
/// of A4.
const POCKETBOOK_LINES: usize = 31;
const A4_LINES: usize = 43;

fn folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(name)
}

/// The text of a file, whatever line endings it was checked out with.
fn read(path: &Path) -> std::io::Result<String> {
    Ok(std::fs::read_to_string(path)?.replace("\r\n", "\n"))
}

/// `sample` with `paragraph(n)` for each line that a `<!-- fill 20 -->` asks
/// for, and `more` than that.
fn filled(sample: &str, more: usize, paragraph: fn(usize) -> String) -> String {
    let mut out = String::new();
    for line in sample.lines() {
        let fill = line.strip_prefix("<!-- fill ");
        match fill.and_then(|rest| rest.strip_suffix(" -->")) {
            Some(count) => {
                let count: usize = count.parse().unwrap();
                out.extend((1..=count + more).map(paragraph));
            }
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out
}

/// An EPUB of one chapter, `body`, and its images.
fn packed(body: &str) -> Vec<u8> {
    let container = r#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="p.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
    let opf = r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:language>en</dc:language></metadata><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/><item id="d" href="dot.png" media-type="image/png"/><item id="p" href="plate.png" media-type="image/png"/></manifest><spine><itemref idref="a"/></spine></package>"#;
    let picture = |name| std::fs::read(folder("../../fixtures/pics").join(name)).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in [
        ("META-INF/container.xml", container.as_bytes()),
        ("p.opf", opf.as_bytes()),
        ("a.xhtml", body.as_bytes()),
        ("dot.png", &picture("dot.png")),
        ("plate.png", &picture("plate one.png")),
    ] {
        zip.start_file(name, stored).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// FNV-1a: the same whatever the platform and the version of Rust.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    })
}

/// In tenths of a point; no -0.0.
fn tenths(at: f32) -> f32 {
    (at * 10.0).round() / 10.0 + 0.0
}

/// One line of a paragraph or a cell, as it is on the page.
struct Line {
    /// Along the page for one that is set sideways, as are its ends.
    baseline: f32,
    from: f32,
    to: f32,
    size: f32,
    sideways: bool,
    text: String,
}

impl Line {
    fn new(glyphs: &[Glyph]) -> Self {
        let [start, end, ..] = glyphs[0].quad.corners;
        let sideways = (end.y - start.y).abs() > (end.x - start.x).abs();
        let turned = |at: &Point| if sideways { (at.y, at.x) } else { (at.x, at.y) };
        // Where a glyph with text of its own starts and ends.
        let ends = |glyph: &Glyph| {
            let all = glyph.quad.corners.map(|corner| turned(&corner).0);
            let from = all.into_iter().fold(f32::INFINITY, f32::min);
            (from, all.into_iter().fold(f32::NEG_INFINITY, f32::max))
        };
        let mut text = String::new();
        let mut last: Option<(f32, f32)> = None;
        let (mut from, mut to) = (f32::INFINITY, f32::NEG_INFINITY);
        for glyph in glyphs.iter().filter(|g| !g.text.is_empty()) {
            let now = ends(glyph);
            let gap = last.is_some_and(|last| now.0 - last.1 > 1.0 || last.0 - now.1 > 1.0);
            // A list's marker, or a note's, stands apart without a space.
            if gap && !text.ends_with(' ') && !glyph.text.starts_with(' ') {
                text.push(' ');
            }
            text.push_str(&glyph.text);
            (from, to) = (from.min(now.0), to.max(now.1));
            last = Some(now);
        }
        Self {
            baseline: tenths(turned(&glyphs[0].origin).1),
            from: tenths(from),
            to: tenths(to),
            size: tenths(glyphs[0].size),
            sideways,
            // Where a word goes on in the next line.
            text: text.trim_end().replace('\u{ad}', "¬"),
        }
    }
}

/// A row for each line on the pages of `document`: its baseline, the size of
/// its text, and where it starts and ends. Cells on one line share a row.
fn rows(document: &dyn Document) -> String {
    let mut out = String::new();
    for page in 0..document.page_count() {
        writeln!(out, "\npage {}", page + 1).unwrap();
        let glyphs = document.text(page).unwrap();
        let lines = glyphs.chunk_by(|a, b| a.run == b.run).map(Line::new);
        let lines: Vec<Line> = lines.collect();
        let filler = |line: &Line| line.text.starts_with("Filler ");
        for row in lines.chunk_by(|a, b| {
            let level = (a.baseline, a.size, a.sideways) == (b.baseline, b.size, b.sideways);
            level || (filler(a) && filler(b))
        }) {
            let first = &row[0];
            if filler(first) {
                writeln!(out, "        ({} lines of filler)", row.len()).unwrap();
                continue;
            }
            let mark = if first.sideways { " sideways" } else { "" };
            write!(out, "{:>6.1} {:>4.1}{mark}", first.baseline, first.size).unwrap();
            for (i, line) in row.iter().enumerate() {
                let bar = if i > 0 { " |" } else { " " };
                write!(out, "{bar} {:.1}-{:.1} {}", line.from, line.to, line.text).unwrap();
            }
            out.push('\n');
        }
    }
    out
}

/// What a snapshot says over its pages.
fn head<'a>(snapshot: &'a str, name: &str) -> Option<&'a str> {
    let start = format!("{name}: ");
    let mut lines = snapshot.lines().take_while(|line| !line.is_empty());
    lines.find_map(|line| line.strip_prefix(&start))
}

fn snapshot(key: &str, sample: &str, rows: &str) -> String {
    // The mark of the image files is a hash that changes with Rust.
    let key = key.split(" files ").next().unwrap();
    format!("key: {key}\nsample: {:016x}\n{rows}", hash(sample))
}

/// What is to be said of a layout that isn't as it was, and whether the
/// snapshot may be written anew with `renew`.
fn verdict(was: Option<&str>, now: &str, renew: Option<&str>) -> Result<bool, String> {
    let Some(was) = was else {
        return match renew {
            Some(_) => Ok(true),
            None => Err(format!("There is no snapshot; {RENEW}=1 writes it.")),
        };
    };
    if was == now {
        return Ok(false);
    }
    let same = |name| head(was, name) == head(now, name);
    let moved = same("key") && same("sample");
    if renew == Some("same-key") || (renew.is_some() && !moved) {
        return Ok(true);
    }
    let mut said = String::from("This isn't as in the snapshot:\n");
    let (mut page_was, mut page_now, mut shown) = ("", "", 0);
    let (mut olds, mut news) = (was.lines(), now.lines());
    loop {
        let (old, new) = (olds.next(), news.next());
        if old.is_none() && new.is_none() {
            break;
        }
        for (line, page) in [(old, &mut page_was), (new, &mut page_now)] {
            *page = line.filter(|l| l.starts_with("page ")).unwrap_or(page);
        }
        if old != new {
            if shown == 12 {
                said.push_str("and more\n");
                break;
            }
            shown += 1;
            writeln!(said, "  was {page_was:>8} | {}", old.unwrap_or("(the end)")).unwrap();
            writeln!(said, "  now {page_now:>8} | {}", new.unwrap_or("(the end)")).unwrap();
        }
    }
    said.push_str(&if moved {
        format!(
            "The layout key is the same, so places saved in documents would now be \
             wrong. Change LAYOUT_KEY in house.rs, or have `layout_key` in engine.rs \
             tell the documents that are laid out anew, then run with {RENEW}=1. If \
             the key needn't change, {RENEW}=same-key writes the snapshots."
        )
    } else if !same("sample") {
        format!(
            "The sample changed too, so a layout that changes under the same key \
             can't be told: if the layout also changes in this work, undo that and \
             renew them first, in a commit of its own, with {RENEW}=1."
        )
    } else {
        format!("The layout key changed too; {RENEW}=1 writes the snapshots.")
    });
    Err(said)
}

#[test]
fn every_kind_of_content_is_laid_out_as_it_was() {
    let renew = std::env::var(RENEW).ok();
    let fixtures = folder("../../fixtures");
    let mut failures = Vec::new();
    for (paper, typography, lines) in [
        ("pocketbook", Typography::pocketbook(), POCKETBOOK_LINES),
        ("a4", Typography::a4(), A4_LINES),
    ] {
        let more = lines - POCKETBOOK_LINES;
        for (kind, name) in [("md", "layout.md"), ("epub", "layout.xhtml")] {
            let sample = read(&fixtures.join(name)).unwrap();
            let bytes = if kind == "md" {
                filled(&sample, more, |n| format!("Filler {n}.\n\n")).into_bytes()
            } else {
                packed(&filled(&sample, more, |n| format!("<p>Filler {n}.</p>\n")))
            };
            let engine = TypesetEngine::new(Some(fixtures.clone()), &typography);
            let document = engine.open(PdfBytes::from(bytes)).unwrap();
            let key = document.layout_key().unwrap();
            let now = snapshot(&key, &sample, &rows(&*document));
            let path = folder("tests/layouts").join(format!("{kind}-{paper}.txt"));
            let was = read(&path).ok();
            match verdict(was.as_deref(), &now, renew.as_deref()) {
                Ok(false) => {}
                Ok(true) => std::fs::write(&path, now).unwrap(),
                Err(said) => failures.push(format!("{}\n{said}", path.display())),
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}

/// Pocketbook's pages of an EPUB of one chapter, `body`.
fn book(body: &str) -> Box<dyn Document> {
    let page = format!(
        "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>t</title></head>\
         <body>{body}</body></html>"
    );
    let bytes = PdfBytes::from(packed(&page));
    TypesetEngine::default().open(bytes).unwrap()
}

/// The sizes of the glyphs on the first page that are `letter`.
fn sizes_of(document: &dyn Document, letter: &str) -> Vec<f32> {
    let glyphs = document.text(0).unwrap().into_iter();
    let sizes: Vec<f32> = glyphs
        .filter(|g| g.text == letter)
        .map(|g| g.size)
        .collect();
    assert!(!sizes.is_empty(), "no {letter}");
    sizes
}

/// `x` is code in each of these, and `m` the text it is in.
#[test]
fn code_is_made_smaller_once_however_it_is_nested() {
    let check = |document: &dyn Document, text: f32, source: &str| {
        for size in sizes_of(document, "x") {
            assert!((size - 0.85 * text).abs() < 0.01, "{size}: {source}");
        }
    };
    for body in [
        "<pre>x</pre>",
        "<pre><code>x</code></pre>",
        "<pre>x <kbd>x</kbd> <samp>x</samp> <tt>x</tt></pre>",
        "<pre><code>x <code>x</code> <kbd>x</kbd></code></pre>",
        "<ul><li><pre><code>x</code></pre></li></ul>",
        "<p><code>x</code> <tt>x</tt></p>",
        "<p><code>x <code>x</code> <kbd><samp>x</samp></kbd></code></p>",
        "<p><small><code>x</code></small></p>",
    ] {
        check(&*book(body), 11.0, body);
    }
    for body in [
        "<h1>m <code>x <code>x</code></code></h1>",
        "<table><tr><td>m <code>x <kbd>x</kbd></code></td><td>b</td></tr></table>",
    ] {
        let document = book(body);
        check(&*document, sizes_of(&*document, "m")[0], body);
    }
    for source in ["```\nx\n```\n", "`x`\n", "    x\n"] {
        let bytes = PdfBytes::from(source.as_bytes().to_vec());
        let document = TypesetEngine::default().open(bytes).unwrap();
        check(&*document, 11.0, source);
    }
}

#[test]
fn only_a_table_whose_first_row_had_no_room_has_a_new_layout_key() {
    let key = |body: &str| book(body).layout_key().unwrap();
    let plain = key("<p>Text.</p>");
    let table = |head: &str, words: usize| {
        format!(
            "<table>{head}<tr><td>{}</td>{}</tr><tr><td>Next</td></tr></table>",
            "word ".repeat(words),
            "<td>incomprehensibly</td>".repeat(4)
        )
    };
    assert_eq!(key(&table("", 10)), plain);
    assert_eq!(key(&table("<tr><th>Head</th></tr>", 1500)), plain);
    // With room left for its caption, it had room for the rule too.
    assert_eq!(key(&table("<caption>C</caption>", 1500)), plain);
    assert_eq!(key(&table("", 1500)), format!("{plain} first-rows"));
}

#[test]
fn only_code_in_a_code_block_has_a_new_layout_key() {
    let key = |body: &str| book(body).layout_key().unwrap();
    let plain = key("<p>Text.</p>");
    for body in [
        "<pre>x</pre>",
        "<pre>x<code></code></pre>",
        "<p><code>x <kbd>x</kbd></code></p>",
        "<h1><code>x</code></h1>",
    ] {
        assert_eq!(key(body), plain, "{body}");
    }
    for body in ["<pre><code>x</code></pre>", "<pre>$ <kbd>x</kbd></pre>"] {
        assert_eq!(key(body), format!("{plain} code-size"), "{body}");
    }
}

#[test]
fn a_layout_that_changes_under_the_same_key_is_not_renewed_unasked() {
    let was = snapshot("b-format 1 files 7f", "text", "\npage 1\n1.0 one\n");
    let same = snapshot("b-format 1 files 80", "text", "\npage 1\n1.0 one\n");
    let moved = snapshot("b-format 1", "text", "\npage 1\n2.0 one\n");
    let told = snapshot("b-format 2", "text", "\npage 1\n2.0 one\n");
    let edited = snapshot("b-format 1", "text!", "\npage 1\n2.0 one\n");
    let was = Some(was.as_str());
    for renew in [None, Some("1"), Some("same-key")] {
        assert_eq!(verdict(was, &same, renew), Ok(false));
    }
    let said = verdict(was, &moved, None).unwrap_err();
    assert!(said.contains("was   page 1 | 1.0 one"), "{said}");
    assert!(said.contains("now   page 1 | 2.0 one"), "{said}");
    assert!(said.contains("Change LAYOUT_KEY"), "{said}");
    assert_eq!(verdict(was, &moved, Some("1")).unwrap_err(), said);
    assert_eq!(verdict(was, &moved, Some("same-key")), Ok(true));
    for other in [&told, &edited] {
        let said = verdict(was, other, None).unwrap_err();
        assert!(!said.contains("Change LAYOUT_KEY"), "{said}");
        assert_eq!(verdict(was, other, Some("1")), Ok(true));
    }
    let alone = "renew them first, in a commit of its own";
    assert!(verdict(was, &edited, None).unwrap_err().contains(alone));
    assert!(!verdict(was, &told, None).unwrap_err().contains(alone));
    assert!(verdict(None, &told, None).is_err());
    assert_eq!(verdict(None, &told, Some("1")), Ok(true));
}
