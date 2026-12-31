//! The engine: lays a file out once and shares the book between the
//! threads of a window.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use noido_core::Typography;
use noido_engine::{
    Destination, Document, EngineError, Glyph, Link, LocationMap, OutlineEntry, PdfBytes,
    PdfEngine, PixelRect, Properties, Rgba8Image, Size,
};

use crate::book::{Book, typeset_epub_styled, typeset_styled};
use crate::house::Style;
use crate::images::Images;

/// The largest source laid out: one of this size takes seconds, and about
/// a gigabyte, on the thread that opens it. To go once layout is off that
/// thread (#120).
const MAX_SOURCE: usize = 8 * 1024 * 1024;

/// The message for a source of `n` bytes over the limit.
fn too_large(n: usize) -> String {
    const MB: usize = 1024 * 1024;
    format!(
        "too large to typeset ({} MB; the limit is {} MB)",
        n.div_ceil(MB),
        MAX_SOURCE / MB
    )
}

/// What identifies a file's bytes: a hash and the length. Cheaper to keep
/// than the bytes (which a mapped file would have to be read for), and a
/// collision between two files is not a practical worry.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Fingerprint {
    hash: u64,
    len: usize,
}

fn fingerprint(bytes: &[u8]) -> Fingerprint {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    Fingerprint {
        hash: hasher.finish(),
        len: bytes.len(),
    }
}

/// Opens markdown and plain text as typeset pages. The book of the last
/// file opened is kept, so the threads that open the same bytes share one
/// layout.
///
/// A book holds the sizes its images had when it was laid out, so the same
/// bytes opened again show no image that changed since, unless a page drawn
/// found it so, or an image file could not be read: then the next version
/// of the document is laid out afresh, whatever its bytes.
pub struct TypesetEngine {
    style: Style,
    /// Where the document is, if it is a file.
    folder: Option<PathBuf>,
    last: Mutex<Option<Last>>,
    /// How many EPUBs were parsed, for the tests.
    #[cfg(test)]
    parsed: std::sync::atomic::AtomicUsize,
}

/// The last file opened.
struct Last {
    print: Fingerprint,
    /// The read of the file last given the book: every thread of a version
    /// opens clones of one, and all of them must have the same pages.
    bytes: PdfBytes,
    book: Arc<Book>,
}

impl TypesetEngine {
    /// An engine that typesets by `typography`, for a document in `folder`,
    /// which markdown finds its images from. Without one they are shown as
    /// their alt text.
    pub fn new(folder: Option<PathBuf>, typography: &Typography) -> Self {
        Self {
            style: typography.into(),
            folder,
            last: Mutex::default(),
            #[cfg(test)]
            parsed: Default::default(),
        }
    }

    /// Lets go of the pictures that are kept for the next draw, up to 64 MB.
    /// They are read and decoded again when they are drawn; the layout
    /// stays. Waits while a document is laid out.
    pub fn release_pictures(&self) {
        let last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(last) = &*last {
            last.book.images.release();
        }
    }
}

/// No folder, and Pocketbook's pages.
impl Default for TypesetEngine {
    fn default() -> Self {
        Self::new(None, &Typography::pocketbook())
    }
}

impl PdfEngine for TypesetEngine {
    fn open(&self, bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        let epub = noido_epub::is_epub(&bytes);
        // Refused before it is hashed.
        if !epub && bytes.len() > MAX_SOURCE {
            return Err(EngineError::Open(too_large(bytes.len())));
        }
        let print = fingerprint(&bytes);
        // Held while laying out: a second thread with the same bytes waits
        // for the book instead of parsing and making its own.
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        // Not one read from bytes that broke since: it may be made of
        // zeros, and its images remembered as unreadable.
        if let Some(kept) = &mut *last
            && kept.print == print
            && kept.book.images.readable()
            && (kept.bytes.is_same_read(&bytes) || kept.book.images.up_to_date())
        {
            kept.bytes = bytes;
            return Ok(Box::new(TypesetDocument(kept.book.clone())));
        }
        let book = if epub {
            #[cfg(test)]
            self.parsed
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            // The limit counts the spine's text, not the archive.
            let epub = noido_epub::open(&bytes, MAX_SOURCE).map_err(|error| match error {
                noido_epub::EpubError::TooLarge(n) => EngineError::Open(too_large(n)),
                other => EngineError::Open(other.to_string()),
            })?;
            typeset_epub_styled(&epub, bytes.clone(), &self.style)
        } else {
            let source = std::str::from_utf8(&bytes)
                .map_err(|_| EngineError::Open("not a readable document".into()))?;
            let images = (self.folder.clone()).map_or_else(Images::none, Images::in_folder);
            typeset_styled(source, images, &self.style)
        };
        let book = Arc::new(book);
        *last = Some(Last {
            print,
            bytes,
            book: book.clone(),
        });
        Ok(Box::new(TypesetDocument(book)))
    }
}

struct TypesetDocument(Arc<Book>);

impl Document for TypesetDocument {
    fn page_count(&self) -> usize {
        self.0.page_count()
    }

    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        if page < self.0.page_count() {
            Ok(self.0.style().paper)
        } else {
            Err(EngineError::PageOutOfRange {
                page,
                count: self.0.page_count(),
            })
        }
    }

    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        rect: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        self.0.render_tile(page, scale, rect)
    }

    fn text(&self, page: usize) -> Result<Vec<Glyph>, EngineError> {
        if page < self.0.page_count() {
            Ok(self.0.glyphs(page))
        } else {
            Err(EngineError::PageOutOfRange {
                page,
                count: self.0.page_count(),
            })
        }
    }

    fn links(&self, page: usize) -> Result<Vec<Link>, EngineError> {
        if page < self.0.page_count() {
            Ok(self.0.links(page))
        } else {
            Err(EngineError::PageOutOfRange {
                page,
                count: self.0.page_count(),
            })
        }
    }

    fn named_destination(&self, name: &str) -> Option<Destination> {
        self.0.named_destination(name)
    }

    fn outline(&self) -> Vec<OutlineEntry> {
        self.0.outline()
    }

    fn properties(&self) -> Properties {
        self.0.properties()
    }

    fn locations(&self) -> LocationMap {
        self.0.locations()
    }

    fn layout_key(&self) -> Option<String> {
        let mut key = self.0.style().key();
        // Only such text was laid out in another way before these.
        if self.0.reordered {
            key.push_str(" source-order");
        }
        if self.0.broken_again {
            key.push_str(" code-breaks");
        }
        if self.0.code_in_block {
            key.push_str(" code-size");
        }
        if self.0.first_row_anew {
            key.push_str(" first-rows");
        }
        // The pages depend on the image files too, which change without the
        // document's bytes.
        Some(match self.0.images.files_mark() {
            Some(mark) => format!("{key} files {mark:x}"),
            None => key,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::typeset_markdown;
    use crate::house::{LAYOUT_KEY, PAPER};

    fn bytes(text: &str) -> PdfBytes {
        PdfBytes::from(text.as_bytes().to_vec())
    }

    #[test]
    fn opening_the_same_bytes_twice_lays_out_once() {
        let engine = TypesetEngine::default();
        let source = "# Hi\n\nThere.\n";
        engine.open(bytes(source)).unwrap();
        let first = engine.last.lock().unwrap().as_ref().unwrap().book.clone();
        engine.open(bytes(source)).unwrap();
        let second = engine.last.lock().unwrap().as_ref().unwrap().book.clone();
        assert!(Arc::ptr_eq(&first, &second));
        engine.open(bytes("# Other\n")).unwrap();
        let third = engine.last.lock().unwrap().as_ref().unwrap().book.clone();
        assert!(!Arc::ptr_eq(&first, &third));
    }

    #[test]
    fn released_pictures_are_read_again_for_the_next_page() {
        use std::sync::atomic::Ordering;
        let engine = TypesetEngine::default();
        engine.release_pictures();
        let book = handed(&engine, fixture("images.epub"));
        let page = (0..TypesetDocument(book.clone()).page_count())
            .find(|&page| {
                draw_page(&book, page);
                book.images.decodes.load(Ordering::SeqCst) > 0
            })
            .expect("no page has a picture");
        let first = book.images.decodes.load(Ordering::SeqCst);
        draw_page(&book, page);
        assert_eq!(book.images.decodes.load(Ordering::SeqCst), first);
        assert!(book.images.kept_bytes() > 0);

        engine.release_pictures();
        assert_eq!(book.images.kept_bytes(), 0);
        draw_page(&book, page);
        assert!(book.images.decodes.load(Ordering::SeqCst) > first);
        assert!(Arc::ptr_eq(&book, &handed(&engine, fixture("images.epub"))));
    }

    #[test]
    fn opening_the_same_epub_twice_parses_it_once() {
        use std::sync::atomic::Ordering;
        let engine = TypesetEngine::default();
        let first = engine.open(fixture("book.epub")).unwrap();
        let second = engine.open(fixture("book.epub")).unwrap();
        assert_eq!(engine.parsed.load(Ordering::SeqCst), 1);
        assert_eq!(first.page_count(), second.page_count());
    }

    #[test]
    fn a_book_read_from_bytes_that_broke_is_not_reused() {
        let engine = TypesetEngine::default();
        let epub = fixture("book.epub").to_vec();
        let (broken, breaker) = PdfBytes::breakable(epub.clone());
        engine.open(broken).unwrap();
        let first = engine.last.lock().unwrap().as_ref().unwrap().book.clone();
        breaker.break_now();
        engine.open(PdfBytes::from(epub)).unwrap();
        let second = engine.last.lock().unwrap().as_ref().unwrap().book.clone();
        assert!(!Arc::ptr_eq(&first, &second), "the broken book was reused");
    }

    /// `source` in a file beside an image `a.png`, 40 x 20, opened by an
    /// engine for its folder.
    fn with_image() -> (tempfile::TempDir, PathBuf, TypesetEngine) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        image::RgbImage::new(40, 20).save(&path).unwrap();
        let engine = TypesetEngine::new(Some(dir.path().to_path_buf()), &Typography::pocketbook());
        (dir, path, engine)
    }

    /// The book `engine` hands out for `bytes`.
    fn handed(engine: &TypesetEngine, bytes: PdfBytes) -> Arc<Book> {
        engine.open(bytes).unwrap();
        engine.last.lock().unwrap().as_ref().unwrap().book.clone()
    }

    #[test]
    fn an_image_not_answered_for_in_time_lays_the_next_version_out_again() {
        let (_dir, _path, engine) = with_image();
        let version = bytes(IMAGE);
        let slow = Arc::new(typeset_markdown(IMAGE, Images::of_a_disk_away()));
        assert!(slow.images.files_mark().is_none(), "the alt text");
        *engine.last.lock().unwrap() = Some(Last {
            print: fingerprint(&version),
            bytes: version.clone(),
            book: slow.clone(),
        });
        // The rest of this version's threads do not wait once more each.
        assert!(Arc::ptr_eq(&slow, &handed(&engine, version)));
        let next = handed(&engine, bytes(IMAGE));
        assert!(!Arc::ptr_eq(&slow, &next), "the old book was reused");
        assert!(next.images.files_mark().is_some());
    }

    fn draw(book: &Book) {
        draw_page(book, 0);
    }

    fn draw_page(book: &Book, page: usize) {
        let rect = PixelRect {
            x: 0,
            y: 0,
            width: 365,
            height: 561,
        };
        book.render_tile(page, 1.0, rect).unwrap();
    }

    const IMAGE: &str = "![alt](a.png)\n";

    #[test]
    fn a_book_with_an_image_that_could_not_be_read_is_laid_out_afresh() {
        let (dir, path, engine) = with_image();
        let away = dir.path().join("away");
        let version = bytes(IMAGE);
        let first = handed(&engine, version.clone());
        std::fs::rename(&path, &away).unwrap();
        draw(&first);
        std::fs::rename(&away, &path).unwrap();
        // The threads of one version open the same bytes, each when it
        // starts, and must have the same pages.
        assert!(Arc::ptr_eq(&first, &handed(&engine, version)));
        // A reload reads the file again.
        let second = handed(&engine, bytes(IMAGE));
        assert!(!Arc::ptr_eq(&first, &second), "the old book was reused");
        assert_eq!(first.images.files_mark(), second.images.files_mark());
        draw(&second);
        assert!(Arc::ptr_eq(&second, &handed(&engine, bytes(IMAGE))));
    }

    #[test]
    fn an_image_that_is_not_there_does_not_lay_the_document_out_again() {
        let (_dir, path, engine) = with_image();
        let first = handed(&engine, bytes(IMAGE));
        // Gone while the pages show it: laid out once without it.
        std::fs::remove_file(path).unwrap();
        draw(&first);
        let second = handed(&engine, bytes(IMAGE));
        assert!(!Arc::ptr_eq(&first, &second));
        draw(&second);
        assert!(Arc::ptr_eq(&second, &handed(&engine, bytes(IMAGE))));
    }

    #[test]
    fn an_image_of_another_size_since_lays_the_document_out_once() {
        let (_dir, path, engine) = with_image();
        let first = handed(&engine, bytes(IMAGE));
        image::RgbImage::new(20, 40).save(&path).unwrap();
        draw(&first);
        let second = handed(&engine, bytes(IMAGE));
        assert!(!Arc::ptr_eq(&first, &second), "the old book was reused");
        draw(&second);
        assert!(Arc::ptr_eq(&second, &handed(&engine, bytes(IMAGE))));
    }

    #[test]
    fn an_image_whose_pixels_are_broken_does_not_lay_the_document_out_again() {
        let (_dir, path, engine) = with_image();
        let whole = std::fs::read(&path).unwrap();
        std::fs::write(&path, &whole[..60]).unwrap();
        let first = handed(&engine, bytes(IMAGE));
        assert!(first.images.files_mark().is_some(), "its header reads");
        draw(&first);
        assert!(Arc::ptr_eq(&first, &handed(&engine, bytes(IMAGE))));
    }

    fn open_error(len: usize, fill: u8) -> Option<String> {
        match TypesetEngine::default().open(PdfBytes::from(vec![fill; len])) {
            Err(error) => Some(error.to_string()),
            Ok(_) => None,
        }
    }

    #[test]
    fn a_source_over_the_limit_is_refused_at_the_limit_it_names() {
        let message = open_error(MAX_SOURCE + 1, b'\n').expect("opened too large a file");
        assert_eq!(message, "too large to typeset (9 MB; the limit is 8 MB)");
    }

    #[test]
    fn a_source_at_the_limit_opens() {
        assert_eq!(open_error(MAX_SOURCE, b'\n'), None);
    }

    #[test]
    fn invalid_utf8_is_not_a_readable_document() {
        let error = match TypesetEngine::default().open(PdfBytes::from(vec![0xff, 0xfe, 0x00])) {
            Err(error) => error,
            Ok(_) => panic!("opened bytes that are not text"),
        };
        assert_eq!(error.to_string(), "not a readable document");
    }

    #[test]
    fn a_document_answers_from_its_book() {
        let document = TypesetEngine::default()
            .open(bytes("# Hi\n\nThere.\n"))
            .unwrap();
        assert_eq!(document.page_count(), 1);
        assert_eq!(document.page_size(0).unwrap(), PAPER);
        assert!(document.page_size(1).is_err());
        assert_eq!(document.layout_key().as_deref(), Some(LAYOUT_KEY));
        assert!(document.page_labels().is_empty());
        assert!(document.locations().reflows());
        assert_eq!(document.outline().len(), 1);
        assert!(!document.text(0).unwrap().is_empty());
        assert!(document.text(1).is_err());
    }

    #[test]
    fn the_layout_key_names_what_moved_the_text() {
        let document = TypesetEngine::default().open(bytes("# Hi\n")).unwrap();
        assert_eq!(
            document.layout_key().as_deref(),
            Some(
                "b-format 11/14 images lists tables ragged headers signs emoji captions leads table-markers figcaptions headings-split jpegs note-numbers quotes css-emphasis css-blocks"
            )
        );
    }

    #[test]
    fn the_layout_key_follows_the_values() {
        let key = |t: &Typography| {
            let document = TypesetEngine::new(None, t).open(bytes("# Hi\n")).unwrap();
            document.layout_key().unwrap()
        };
        assert_eq!(key(&Typography::pocketbook()), LAYOUT_KEY);
        let a4 = Typography::a4();
        assert_eq!(key(&a4), key(&a4.clone()));
        let change = |change: &dyn Fn(&mut Typography)| {
            let mut t = a4.clone();
            change(&mut t);
            key(&t)
        };
        let keys = [
            key(&a4),
            LAYOUT_KEY.to_owned(),
            change(&|t| t.width += 1.0),
            change(&|t| t.height += 1.0),
            change(&|t| t.top += 1.0),
            change(&|t| t.bottom += 1.0),
            change(&|t| t.left += 1.0),
            change(&|t| t.right += 1.0),
            change(&|t| t.size += 0.5),
            change(&|t| t.leading += 0.5),
            change(&|t| t.text = "Libertinus Serif".into()),
            change(&|t| t.text = "Libertinus Sans".into()),
            change(&|t| t.text = "Alegreya Sans".into()),
            change(&|t| t.headings = "Alegreya Sans".into()),
        ];
        for (i, key) in keys.iter().enumerate() {
            assert!(!keys[..i].contains(key), "{i}: {key}");
        }
        // What the typesetter does is in every key, so that a change in it
        // changes them all.
        assert!(keys.iter().all(|k| {
            k.ends_with(" headings-split jpegs note-numbers quotes css-emphasis css-blocks")
        }));
    }

    fn fixture(name: &str) -> PdfBytes {
        PdfBytes::from(
            std::fs::read(format!(
                "{}/../../fixtures/{name}",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap(),
        )
    }

    #[test]
    fn an_epub_opens_as_its_book() {
        let document = TypesetEngine::default().open(fixture("book.epub")).unwrap();
        assert!(document.page_count() >= 3);
        assert_eq!(document.properties().format, noido_engine::Format::Epub);
    }

    #[test]
    fn the_limit_counts_an_epubs_text_not_its_zip() {
        use std::io::{Cursor, Write};
        use zip::write::SimpleFileOptions;
        let container = r#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="p.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
        let opf = r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#;
        let page =
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><p>Hello.</p></body></html>"#;
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, data) in [
            ("META-INF/container.xml", container),
            ("p.opf", opf),
            ("a.xhtml", page),
        ] {
            w.start_file(name, stored).unwrap();
            w.write_all(data.as_bytes()).unwrap();
        }
        w.start_file("big.png", stored).unwrap();
        w.write_all(&vec![7u8; MAX_SOURCE + 1024 * 1024]).unwrap();
        let bytes = w.finish().unwrap().into_inner();
        assert!(bytes.len() > MAX_SOURCE);
        let document = TypesetEngine::default()
            .open(PdfBytes::from(bytes))
            .unwrap();
        assert_eq!(document.properties().format, noido_engine::Format::Epub);
    }

    #[test]
    fn epub_errors_are_sentences() {
        let error = match TypesetEngine::default().open(fixture("drm.epub")) {
            Err(error) => error,
            Ok(_) => panic!("opened a DRM-protected book"),
        };
        assert_eq!(error.to_string(), "this EPUB is DRM-protected");
    }
}
