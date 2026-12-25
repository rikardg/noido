//! Images that can't be shown, whose descriptions are shaped with the text
//! beside them.

use std::io::Write;

use noido_engine::PdfEngine;
use noido_text::{PageText, copy_text, on_page};
use noido_typeset::TypesetEngine;

/// The text of a document, as it is copied.
fn copied(bytes: Vec<u8>) -> String {
    let document = TypesetEngine::default().open(bytes.into()).unwrap();
    let pages: Vec<_> = (0..document.page_count())
        .map(|page| {
            let size = document.page_size(page).unwrap();
            let glyphs = document.text(page).unwrap();
            let text = on_page(glyphs, size.width, size.height);
            let text = PageText::with_marked_hyphens(text);
            // Every character looks up to itself.
            let map = document.locations();
            for (offset, run) in map.runs_on(page) {
                assert!(offset + run.chars <= text.char_count());
                for i in 0..run.chars {
                    let at = noido_engine::Location {
                        char: run.start.char + i,
                        ..run.start
                    };
                    assert_eq!(map.page_char(at), Some((page, offset + i)));
                }
            }
            text
        })
        .collect();
    let pages: Vec<_> = pages.iter().map(|p| (p, 0..p.char_count())).collect();
    copy_text(&pages)
}

/// An EPUB of one page.
fn epub(body: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let page = format!("<html xmlns='http://www.w3.org/1999/xhtml'><body>{body}</body></html>");
    for (name, text) in [
        ("mimetype", "application/epub+zip"),
        (
            "META-INF/container.xml",
            "<container xmlns='urn:oasis:names:tc:opendocument:xmlns:container'><rootfiles>\
             <rootfile full-path='a.opf' media-type='application/oebps-package+xml'/>\
             </rootfiles></container>",
        ),
        (
            "a.opf",
            "<package xmlns='http://www.idpf.org/2007/opf'><manifest>\
             <item id='p' href='p.xhtml' media-type='application/xhtml+xml'/>\
             </manifest><spine><itemref idref='p'/></spine></package>",
        ),
        ("p.xhtml", page.as_str()),
    ] {
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(name, options).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn a_description_that_starts_with_a_mark_is_read_after_the_text_before_it() {
    let marks = [
        ("x", "\u{301}a", "\u{65e5} y"),
        ("x", "\u{fe0f}\u{e5}", "\u{65e5} y"),
        ("\u{1f469}", "\u{200d}\u{1f467}", "\u{65e5} y"),
        ("x", "\u{20dd}\u{e5}\u{e4}", "\u{65e5}y"),
    ];
    for (before, alt, after) in marks {
        let expected = format!("{before}{alt}{after}");
        let markdown = format!("{before}![{alt}](none.png){after}\n");
        assert_eq!(copied(markdown.into_bytes()), expected);
        let body = format!("<p>{before}<img src='none.png' alt='{alt}'/>{after}</p>");
        assert!(copied(epub(&body)).ends_with(&expected), "{expected:?}");
    }
}
