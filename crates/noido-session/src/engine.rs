//! Which engine opens a file.

use std::path::PathBuf;

use engine_comic::ComicEngine;
use engine_hayro::HayroEngine;
use noido_core::Typography;
use noido_engine::{Document, EngineError, PdfBytes, PdfEngine};
use noido_typeset::TypesetEngine;

/// The engine for a file: hayro for a PDF, the typesetter for an EPUB, the
/// comic engine for another ZIP, the typesetter for text. Other bytes that
/// hold a PDF header go to hayro, whose error names them. One per open
/// document, its `Arc` cloned to every thread, so that a PDF is opened once
/// and a text file laid out once.
#[derive(Default)]
pub struct AnyEngine {
    pdf: HayroEngine,
    typeset: TypesetEngine,
}

impl AnyEngine {
    /// The engine for a document and its new versions. What it typesets, it
    /// typesets by `typography`. Markdown finds its images from `folder`;
    /// without one they are shown as their alt text.
    pub fn new(folder: Option<PathBuf>, typography: &Typography) -> Self {
        Self {
            pdf: HayroEngine::default(),
            typeset: TypesetEngine::new(folder, typography),
        }
    }

    /// Lets go of what can be made again quickly.
    pub fn release_memory(&self) {
        self.typeset.release_pictures();
    }
}

impl PdfEngine for AnyEngine {
    fn open(&self, bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        if bytes.starts_with(b"%PDF-") {
            self.pdf.open(bytes)
        } else if bytes.starts_with(b"PK\x03\x04") {
            if noido_epub::is_epub(&bytes) {
                self.typeset.open(bytes)
            } else {
                ComicEngine.open(bytes)
            }
        } else if bytes[..bytes.len().min(1024)]
            .windows(5)
            .any(|window| window == b"%PDF-")
        {
            // A PDF may carry junk before its header; let hayro name it,
            // unless it is text that merely mentions a header.
            match self.pdf.open(bytes.clone()) {
                Err(_) if std::str::from_utf8(&bytes).is_ok() => self.typeset.open(bytes),
                opened => opened,
            }
        } else {
            self.typeset.open(bytes)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use super::*;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
    }

    fn fixture(name: &str) -> PathBuf {
        fixtures().join(name)
    }

    #[test]
    fn unknown_bytes_are_not_called_a_pdf() {
        let error = match AnyEngine::default().open(PdfBytes::from(vec![0xff, 0xfe, 0x00])) {
            Err(error) => error,
            Ok(_) => panic!("opened junk"),
        };
        assert_eq!(error.to_string(), "not a readable document");
    }

    #[test]
    fn a_truncated_pdf_says_it_is_not_readable() {
        // The reader-visible case: bytes that start with a PDF header are
        // hayro's, and its words are what the window shows after the path.
        let bytes = PdfBytes::from(std::fs::read(fixture("truncated.pdf")).unwrap());
        let error = match AnyEngine::default().open(bytes) {
            Err(error) => error,
            Ok(_) => panic!("opened a truncated PDF"),
        };
        assert_eq!(error.to_string(), "not a readable PDF");
    }

    #[test]
    fn a_pdf_is_read_once_for_all_threads() {
        let pdf = std::fs::read(fixture("two-pages.pdf")).unwrap();
        // Also one with junk before its header.
        for file in [pdf.clone(), [b"junk\n", &pdf[..]].concat()] {
            let held = Arc::new(file);
            let engine = AnyEngine::default();
            let _first = engine.open(PdfBytes::Memory(held.clone())).unwrap();
            let once = Arc::strong_count(&held);
            let _second = engine.open(PdfBytes::Memory(held.clone())).unwrap();
            assert_eq!(Arc::strong_count(&held), once, "read again");
        }
    }

    #[test]
    fn a_cbz_open_error_names_the_cbz() {
        let bytes = PdfBytes::from(std::fs::read(fixture("comic-empty.cbz")).unwrap());
        let error = match AnyEngine::default().open(bytes) {
            Err(error) => error,
            Ok(_) => panic!("opened an archive without images"),
        };
        let message = error.to_string();
        assert!(message.contains("CBZ"), "{message}");
        assert!(!message.contains("PDF"), "{message}");
    }

    #[test]
    fn an_epub_opens_through_the_typesetter() {
        let bytes = PdfBytes::from(std::fs::read(fixture("book.epub")).unwrap());
        let document = AnyEngine::default().open(bytes).unwrap();
        assert_eq!(document.properties().format, noido_engine::Format::Epub);
    }

    #[test]
    fn a_cbz_still_opens_as_a_comic() {
        let bytes = PdfBytes::from(std::fs::read(fixture("comic.cbz")).unwrap());
        let document = AnyEngine::default().open(bytes).unwrap();
        assert_eq!(document.properties().format, noido_engine::Format::Comic);
    }

    #[test]
    fn utf8_text_opens_as_typeset_pages() {
        let document = AnyEngine::default()
            .open(PdfBytes::from(b"# Hi\n\nThere.\n".to_vec()))
            .unwrap();
        assert_eq!(document.page_count(), 1);
        assert_eq!(document.properties().format, noido_engine::Format::Markdown);
    }

    #[test]
    fn text_that_mentions_a_pdf_header_still_opens_as_text() {
        let document = AnyEngine::default()
            .open(PdfBytes::from(
                b"Notes on %PDF-1.7 files\n\nMore text.\n".to_vec(),
            ))
            .unwrap();
        assert_eq!(document.properties().format, noido_engine::Format::Markdown);
    }

    #[test]
    fn a_pdf_with_junk_before_its_header_opens_as_a_pdf() {
        let mut bytes = b"junk\r\n".to_vec();
        bytes.extend(std::fs::read(fixture("two-pages.pdf")).unwrap());
        let document = AnyEngine::default().open(PdfBytes::from(bytes)).unwrap();
        assert_eq!(document.properties().format, noido_engine::Format::Pdf);
        assert_eq!(document.page_count(), 2);
    }

    #[test]
    fn a_cbz_is_opened_by_the_comic_engine() {
        let bytes = PdfBytes::from(std::fs::read(fixture("comic.cbz")).unwrap());
        let document = AnyEngine::default().open(bytes).unwrap();
        assert_eq!(document.page_count(), 4);
    }

    /// Every page of `images.md`, one pixel for each point.
    fn drawn(folder: Option<PathBuf>) -> Vec<Vec<u8>> {
        let bytes = PdfBytes::from(std::fs::read(fixture("images.md")).unwrap());
        let engine = AnyEngine::new(folder, &Typography::pocketbook());
        let document = engine.open(bytes).unwrap();
        (0..document.page_count())
            .map(|page| {
                let size = document.page_size(page).unwrap();
                let (width, height) = (size.width as u32, size.height as u32);
                document
                    .render_page(page, width, height)
                    .unwrap()
                    .pixels()
                    .to_vec()
            })
            .collect()
    }

    #[test]
    fn markdown_finds_its_images_only_with_a_folder() {
        let with = drawn(Some(fixtures()));
        let without = drawn(None);
        assert_ne!(with, without);
        // The same twice, so the difference is the folder.
        assert_eq!(without, drawn(None));
    }
}
