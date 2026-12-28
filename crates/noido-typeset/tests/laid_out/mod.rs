//! Documents as they are laid out, for tests of the highlights in them.

use std::io::{Cursor, Write};

use noido_core::{AllPages, LocationMap, Typography};
use noido_engine::{PdfBytes, PdfEngine};
use noido_text::{PageText, on_page};
use noido_typeset::TypesetEngine;

/// A document's pages: their text, as the window has it, and where their
/// characters are from.
pub struct LaidOut {
    pub texts: Vec<PageText>,
    pub map: LocationMap,
}

impl LaidOut {
    pub fn new(bytes: Vec<u8>, typography: &Typography) -> Self {
        let engine = TypesetEngine::new(None, typography);
        let document = engine.open(PdfBytes::from(bytes)).unwrap();
        let text = |page| {
            let size = document.page_size(page).unwrap();
            let glyphs = document.text(page).unwrap();
            PageText::with_marked_hyphens(on_page(glyphs, size.width, size.height))
        };
        Self {
            texts: (0..document.page_count()).map(text).collect(),
            map: document.locations(),
        }
    }

    pub fn pages(&self) -> AllPages<'_, PageText> {
        AllPages {
            locations: &self.map,
            texts: &self.texts,
        }
    }
}

/// Pocketbook, A4 and a narrow page of large type.
pub fn presets() -> [Typography; 3] {
    let narrow = Typography {
        width: 90.0,
        height: 110.0,
        left: 10.0,
        right: 10.0,
        size: 14.0,
        leading: 18.0,
        ..Typography::pocketbook()
    };
    [Typography::pocketbook(), Typography::a4(), narrow]
}

/// A book of `chapters`, each a file of paragraphs.
pub fn epub(chapters: &[&str]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut add = |name: &str, text: &str| {
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(name, options).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    };
    add("mimetype", "application/epub+zip");
    add(
        "META-INF/container.xml",
        r#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
    );
    let (mut items, mut spine) = (String::new(), String::new());
    for (n, text) in chapters.iter().enumerate() {
        items +=
            &format!(r#"<item id="c{n}" href="c{n}.xhtml" media-type="application/xhtml+xml"/>"#);
        spine += &format!(r#"<itemref idref="c{n}"/>"#);
        add(
            &format!("c{n}.xhtml"),
            &format!(r#"<html xmlns="http://www.w3.org/1999/xhtml"><body>{text}</body></html>"#),
        );
    }
    add(
        "book.opf",
        &format!(
            r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest>{items}</manifest><spine>{spine}</spine></package>"#
        ),
    );
    zip.finish().unwrap().into_inner()
}
