//! noido PDF engine backed by hayro, a pure-Rust PDF rasterizer.

mod entries;
mod labels;
mod links;
mod outline;
mod pdf_string;
mod properties;
#[cfg(test)]
mod test_pdf;
mod text;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::peniko::ImageAlphaType;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings};
use self_cell::self_cell;
use std::cell::RefCell;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use noido_engine::{
    Destination, Document, EngineError, Glyph, Link, OutlineEntry, PdfBytes, PdfEngine, PixelRect,
    Properties, Rgba8Image, Size,
};

/// Opens PDFs. Those in use are remembered, so the threads that open the
/// same read of a file share it.
#[derive(Default)]
pub struct HayroEngine {
    /// More than one while a new version of a file replaces the old.
    in_use: Mutex<Vec<Weak<OpenPdf>>>,
}

/// A PDF as the documents of all threads share it.
struct OpenPdf {
    /// The read of the file it is opened from.
    bytes: PdfBytes,
    /// Opened by the first thread to ask, while the others wait; or why it
    /// can't be.
    pdf: OnceLock<Result<Pdf, String>>,
    /// Page indices by object, built on the first request for links.
    pages: OnceLock<links::PageIndex>,
}

impl PdfEngine for HayroEngine {
    fn open(&self, bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        let open = self.entry(bytes);
        let pdf = open.pdf.get_or_init(|| read(&open.bytes));
        if let Err(message) = pdf {
            return Err(EngineError::Open(message.clone()));
        }
        Ok(Box::new(HayroDocument::new(open)))
    }
}

impl HayroEngine {
    /// The PDF of `bytes`, opened or to be opened. Opening can take long on a
    /// share, and holds up nobody who wants another.
    fn entry(&self, bytes: PdfBytes) -> Arc<OpenPdf> {
        let mut in_use = self.in_use.lock().unwrap_or_else(|e| e.into_inner());
        in_use.retain(|open| open.strong_count() > 0);
        let known =
            (in_use.iter().filter_map(Weak::upgrade)).find(|open| open.bytes.is_same_read(&bytes));
        known.unwrap_or_else(|| {
            let open = Arc::new(OpenPdf {
                bytes,
                pdf: OnceLock::new(),
                pages: OnceLock::new(),
            });
            in_use.push(Arc::downgrade(&open));
            open
        })
    }
}

/// Opens the PDF in `bytes`.
fn read(bytes: &PdfBytes) -> Result<Pdf, String> {
    // hayro looks at every page's entry, which are all over the file.
    let _scattered = finds_table(bytes).then(|| bytes.scattered());
    // Mapped or read, the bytes open alike: hayro only asks for a slice.
    Pdf::new(Arc::new(bytes.clone())).map_err(|e| open_error(e).to_owned())
}

impl OpenPdf {
    fn pdf(&self) -> &Pdf {
        match self.pdf.get() {
            Some(Ok(pdf)) => pdf,
            _ => unreachable!("a document is made of a PDF that opened"),
        }
    }

    fn page_index(&self) -> &links::PageIndex {
        self.pages.get_or_init(|| links::page_index(self.pdf()))
    }
}

/// Whether hayro can open a PDF by its cross-reference table: the table is
/// where the end says, and the first object it lists is where it says.
/// Without that, hayro looks for the objects by reading the whole file. A
/// file with only a later entry wrong passes, and is read whole all the same.
fn finds_table(bytes: &[u8]) -> bool {
    /// The object number at `at`, if an object starts there.
    fn object(bytes: &[u8], at: usize) -> Option<u32> {
        let head = bytes.get(at..)?;
        if !head.first()?.is_ascii_digit() {
            return None;
        }
        let head = String::from_utf8_lossy(&head[..head.len().min(32)]);
        let mut words = head.split_ascii_whitespace();
        let number = words.next()?.parse().ok()?;
        words.next()?.parse::<u32>().ok()?;
        words.next()?.starts_with("obj").then_some(number)
    }
    let listed = || {
        let at = table_place(bytes)?;
        let table = bytes.get(at..)?;
        let head = String::from_utf8_lossy(&table[..table.len().min(4096)]);
        let Some(sections) = head.strip_prefix("xref") else {
            return Some(object(bytes, at).is_some() && head.contains("/XRef"));
        };
        let mut words = sections.split_ascii_whitespace();
        loop {
            let first = words.next()?.parse::<u32>().ok()?;
            for number in (first..).take(words.next()?.parse().ok()?) {
                let (place, _, kind) = (words.next()?, words.next()?, words.next()?);
                if kind == "n" {
                    return Some(object(bytes, place.parse().ok()?) == Some(number));
                }
            }
        }
    };
    listed().unwrap_or(false)
}

/// Where the end of a PDF says its cross-reference table is.
fn table_place(bytes: &[u8]) -> Option<usize> {
    let end = &bytes[bytes.len().saturating_sub(1024)..];
    let word = b"startxref";
    let from = end.windows(word.len()).rposition(|w| w == word)? + word.len();
    let end = str::from_utf8(end[from..].split(|&b| b == b'%').next()?).ok()?;
    end.trim().parse().ok()
}

/// What to tell the reader when a PDF can't be opened: a sentence for the
/// reason hayro gave, never its `Debug` output.
fn open_error(error: LoadPdfError) -> &'static str {
    use DecryptionError::{InvalidEncryption, PasswordProtected, UnsupportedAlgorithm};
    match error {
        LoadPdfError::Invalid => "not a readable PDF",
        LoadPdfError::Decryption(PasswordProtected) => "this PDF is password-protected",
        LoadPdfError::Decryption(UnsupportedAlgorithm) => {
            "this PDF is encrypted in a way noido cannot read"
        }
        LoadPdfError::Decryption(InvalidEncryption) => "this PDF's encryption is damaged",
    }
}

/// The render cache and the scale it was started at.
struct CacheSlot<'a> {
    cache: RenderCache<'a>,
    scale: (f32, f32),
    /// How many renders have used it.
    renders: usize,
}

// hayro's `RenderCache<'a>` borrows from the `Pdf`, so the two live in one
// self-referential cell: the shared `Pdf` is the owner, a `RefCell` holding
// this document's current cache is the dependent. hayro cannot empty or
// bound a cache, so `render` replaces the slot's contents with a fresh cache
// when the scale changes by more than 1%, after every `CACHE_RENDERS`
// renders and after `release_caches`; the `Pdf` is never re-parsed. A
// `RenderCache` is not `Send`, which is fine: a `Document` is not either.
self_cell!(
    struct PdfAndCache {
        owner: Arc<OpenPdf>,
        #[not_covariant]
        dependent: CacheCell,
    }
);

type CacheCell<'a> = RefCell<Option<CacheSlot<'a>>>;

/// Renders one cache serves before a new one is started. hayro's cache has
/// no limit, and at one zoom it still grows about 0.4 MB per page on
/// art-heavy books (84 MB after 200 pages). 64 renders keep most of the
/// reuse, at one cold render in 64, and bound it to roughly 25 MB.
const CACHE_RENDERS: usize = 64;

/// Renders whose scale, on each axis, is within this relative margin of the
/// cache's start scale share the cache.
const SCALE_MARGIN: f32 = 0.01;

fn same_scale(start: (f32, f32), new: (f32, f32)) -> bool {
    let close = |start: f32, new: f32| (new - start).abs() <= SCALE_MARGIN * start.abs();
    close(start.0, new.0) && close(start.1, new.1)
}

struct HayroDocument {
    cell: PdfAndCache,
    #[cfg(test)]
    caches_started: std::cell::Cell<usize>,
    /// Test only: the next render panics while it holds the cache.
    #[cfg(test)]
    panic_next: std::cell::Cell<bool>,
}

impl HayroDocument {
    fn new(open: Arc<OpenPdf>) -> Self {
        HayroDocument {
            cell: PdfAndCache::new(open, |_| RefCell::new(None)),
            #[cfg(test)]
            caches_started: std::cell::Cell::new(0),
            #[cfg(test)]
            panic_next: std::cell::Cell::new(false),
        }
    }

    fn pdf(&self) -> &Pdf {
        self.cell.borrow_owner().pdf()
    }

    fn page_index(&self) -> &links::PageIndex {
        self.cell.borrow_owner().page_index()
    }

    fn page(&self, page: usize) -> Result<&Page<'_>, EngineError> {
        let pages = self.pdf().pages();
        pages.get(page).ok_or(EngineError::PageOutOfRange {
            page,
            count: pages.len(),
        })
    }

    /// Renders `rect` of `page` at `scale` pixels per point across and down.
    fn render(
        &self,
        page_index: usize,
        (scale_x, scale_y): (f32, f32),
        rect: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        // Only a range check; the closure below indexes the page again.
        self.page(page_index)?;
        let max = u32::from(u16::MAX);
        if rect.width == 0 || rect.height == 0 || rect.width > max || rect.height > max {
            return Err(EngineError::TooLarge {
                width: rect.width,
                height: rect.height,
            });
        }
        let (width, height) = (rect.width as u16, rect.height as u16);

        let mut ctx = RenderContext::new(width, height);
        let transform_for = |page: &Page<'_>| {
            Affine::translate((-f64::from(rect.x), -f64::from(rect.y)))
                * Affine::scale_non_uniform(f64::from(scale_x), f64::from(scale_y))
                * page.initial_transform(true).to_kurbo()
        };
        self.cell.with_dependent(|open, slot| {
            let page = &open.pdf().pages()[page_index];
            let transform = transform_for(page);
            let scale = (scale_x, scale_y);
            // The cache is taken out for the render and put back only when
            // it ends normally: if the render panics, the cache (whose
            // mutexes the panic may have poisoned) is dropped with it, and
            // the next render starts a fresh one.
            let reusable = slot
                .borrow_mut()
                .take()
                .filter(|s| same_scale(s.scale, scale) && s.renders < CACHE_RENDERS);
            let mut held = reusable.unwrap_or_else(|| {
                #[cfg(test)]
                self.caches_started.set(self.caches_started.get() + 1);
                CacheSlot {
                    cache: RenderCache::new(),
                    scale,
                    renders: 0,
                }
            });
            #[cfg(test)]
            if self.panic_next.replace(false) {
                panic!("test: a render panicked while holding the cache");
            }
            hayro::render_into(
                page,
                &held.cache,
                &InterpreterSettings::default(),
                &RenderSettings::default(),
                &mut ctx,
                transform,
            );
            ctx.flush();
            held.renders += 1;
            *slot.borrow_mut() = Some(held);
        });

        let mut pixmap = Pixmap::new(width, height);
        ctx.render_with(
            &mut pixmap,
            &mut Resources::default(),
            RasterizerSettings {
                target_init: TargetInit::Clear(WHITE),
                ..Default::default()
            },
        );

        // Premultiplied, as the pixmap holds it: its buffer, uncopied.
        let pixels = pixmap.take_rgba8(ImageAlphaType::AlphaPremultiplied);
        Rgba8Image::from_premultiplied(rect.width, rect.height, pixels)
            .ok_or_else(|| EngineError::Render("pixmap size mismatch".into()))
    }
}

impl Document for HayroDocument {
    fn page_count(&self) -> usize {
        self.pdf().pages().len()
    }

    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        let (width, height) = self.page(page)?.render_dimensions();
        Ok(Size { width, height })
    }

    fn release_caches(&self) {
        self.cell.with_dependent(|_, slot| drop(slot.take()));
    }

    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        rect: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        self.render(page, (scale, scale), rect)
    }

    fn render_page(&self, page: usize, width: u32, height: u32) -> Result<Rgba8Image, EngineError> {
        let size = self.page_size(page)?;
        let scale = (width as f32 / size.width, height as f32 / size.height);
        let rect = PixelRect {
            x: 0,
            y: 0,
            width,
            height,
        };
        self.render(page, scale, rect)
    }

    fn text(&self, page: usize) -> Result<Vec<Glyph>, EngineError> {
        Ok(text::page_glyphs(self.page(page)?))
    }

    fn links(&self, page: usize) -> Result<Vec<Link>, EngineError> {
        self.page(page)?;
        Ok(links::page_links(self.pdf(), self.page_index(), page))
    }

    fn named_destination(&self, name: &str) -> Option<Destination> {
        links::named_destination(self.pdf(), self.page_index(), name.as_bytes())
    }

    fn outline(&self) -> Vec<OutlineEntry> {
        outline::outline(self.pdf(), self.page_index())
    }

    fn page_labels(&self) -> Vec<Option<String>> {
        labels::page_labels(self.pdf())
    }

    fn properties(&self) -> Properties {
        properties::properties(self.pdf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use noido_engine::PixelRect;

    fn fixture(name: &str) -> std::path::PathBuf {
        format!("{}/../../fixtures/{name}", env!("CARGO_MANIFEST_DIR")).into()
    }

    fn open(name: &str) -> HayroDocument {
        open_bytes(PdfBytes::from(std::fs::read(fixture(name)).unwrap()))
    }

    fn open_bytes(bytes: PdfBytes) -> HayroDocument {
        let open = HayroEngine::default().entry(bytes);
        open.pdf.get_or_init(|| read(&open.bytes));
        HayroDocument::new(open)
    }

    /// Opening looks at each page's entry, all over the file. A damaged file
    /// is read from end to end instead.
    #[test]
    fn a_pdf_is_opened_scattered_unless_it_is_damaged() {
        let scattered = |bytes: Vec<u8>| {
            let (bytes, breaker) = PdfBytes::breakable(bytes);
            let _ = HayroEngine::default().open(bytes);
            breaker.read_scattered()
        };
        let text = std::fs::read(fixture("text.pdf")).unwrap();
        assert!(scattered(text.clone()));
        assert!(!scattered(std::fs::read(fixture("truncated.pdf")).unwrap()));
        // A web script's blank line first: the table is found, one byte
        // late, and what it says of the objects is wrong.
        assert!(!scattered([b"\n", &text[..]].concat()));
    }

    #[test]
    fn a_table_is_found_where_the_end_says() {
        // 9 is where the first line ends.
        let file = |body: &str, at: &str| format!("%PDF-1.7\n{body}\nstartxref\n{at}\n%%EOF\n");
        let found = |body: &str, at: &str| finds_table(file(body, at).as_bytes());
        let free = "0000000000 65535 f \n";
        // An object at 9, the table after it.
        let table = |rest: &str| format!("4 0 obj\n<<>>\nendobj\nxref\n{rest}trailer");
        let at = "29";
        assert!(found(
            &table(&format!("0 1\n{free}4 1\n0000000009 00000 n \n")),
            at
        ));
        assert!(found(&table("4 1\n0000000009 00000 n \n"), at));
        // Not that object, not there, none at all, cut short.
        assert!(!found(&table("5 1\n0000000009 00000 n \n"), at));
        assert!(!found(&table("4 1\n0000000010 00000 n \n"), at));
        assert!(!found(&table("4 1\n0000999999 00000 n \n"), at));
        assert!(!found(&table(&format!("0 1\n{free}")), at));
        assert!(!found("xref\n0 9", "9"));
        assert!(!found(&table("4 1\n0000000009 00000 n \n"), "28"));

        let stream = "12 0 obj\n<</Type /XRef /W [1 2 1]>>";
        assert!(found(stream, "9"));
        assert!(!found(stream, "8"));
        assert!(!found("12 0 obj\n<</Type /Page>>", "9"));
        for at in ["900", "", "-9", "x"] {
            assert!(!found(stream, at), "{at}");
        }
        assert!(!finds_table(b"%PDF-1.7"));
        assert!(!finds_table(b""));
    }

    #[test]
    fn a_table_past_two_gigabytes_is_found() {
        let end = |at: &str| format!("startxref\n{at}\n%%EOF");
        assert_eq!(table_place(end("4413447763").as_bytes()), Some(4413447763));
    }

    #[test]
    fn a_mapped_clone_opens_and_renders_like_bytes_in_memory() {
        // In a directory of its own, so nothing is cloned beside the
        // fixtures; the temp file system clones on APFS and btrfs and the
        // test skips where it does not.
        let Ok(dir) = tempfile::TempDir::new() else {
            return;
        };
        let path = dir.path().join("text.pdf");
        std::fs::copy(fixture("text.pdf"), &path).unwrap();
        let Some(mapped) = PdfBytes::mapped_in(&path, dir.path()) else {
            eprintln!("skipping: this file system cannot clone");
            return;
        };
        let in_memory = PdfBytes::from(std::fs::read(&path).unwrap());
        let (mapped, in_memory) = (open_bytes(mapped), open_bytes(in_memory));
        assert_eq!(mapped.page_count(), in_memory.page_count());
        assert_eq!(tile(&mapped, 0, 1.0), tile(&in_memory, 0, 1.0));
    }

    /// Pixel bytes whose `Debug` is short: the length and a checksum, not
    /// the megabytes a failing comparison would otherwise print.
    #[derive(PartialEq)]
    struct Pixels(Vec<u8>);

    impl std::fmt::Debug for Pixels {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            let sum: u64 = self.0.iter().map(|&b| u64::from(b)).sum();
            write!(f, "Pixels({} bytes, sum {sum})", self.0.len())
        }
    }

    fn tile(doc: &HayroDocument, page: usize, scale: f32) -> Pixels {
        let rect = PixelRect {
            x: 0,
            y: 0,
            width: 200,
            height: 200,
        };
        let image = doc.render_tile(page, scale, rect).unwrap();
        Pixels(image.pixels().to_vec())
    }

    /// Renders a 50x50 corner of page 0 at a per-axis scale.
    fn at(doc: &HayroDocument, scale: (f32, f32)) {
        let rect = PixelRect {
            x: 0,
            y: 0,
            width: 50,
            height: 50,
        };
        doc.render(0, scale, rect).unwrap();
    }

    #[test]
    fn each_axis_decides_the_cache() {
        let doc = open("two-pages.pdf");
        at(&doc, (1.0, 1.0));
        assert_eq!(doc.caches_started.get(), 1);
        // Within 1% of the start scale on both axes: shared.
        at(&doc, (1.009, 0.991));
        assert_eq!(doc.caches_started.get(), 1);
        // Only x changes by more than 1%.
        at(&doc, (1.02, 1.0));
        assert_eq!(doc.caches_started.get(), 2);
        // Only y changes by more than 1%.
        at(&doc, (1.02, 1.02));
        assert_eq!(doc.caches_started.get(), 3);
    }

    #[test]
    fn the_margin_is_relative_to_the_start_scale() {
        let doc = open("two-pages.pdf");
        at(&doc, (1.0, 1.0));
        // 1.0101 is just over 1% of 1.0, but just under 1% of itself.
        at(&doc, (1.0101, 1.0));
        assert_eq!(doc.caches_started.get(), 2);
        // Same on y, against the new cache's start (1.0101, 1.0).
        at(&doc, (1.0101, 1.0101));
        assert_eq!(doc.caches_started.get(), 3);
    }

    #[test]
    fn shared_cache_renders_like_a_fresh_one() {
        let shared = open("two-pages.pdf");
        for (page, scale) in [(0, 1.0), (0, 1.0), (1, 1.0), (0, 2.0), (1, 2.0)] {
            let fresh = open("two-pages.pdf");
            assert_eq!(
                tile(&shared, page, scale),
                tile(&fresh, page, scale),
                "page {page} at {scale}"
            );
        }
    }

    #[test]
    fn text_renders_like_with_a_fresh_cache() {
        let shared = open("text.pdf");
        for scale in [1.0, 1.0, 1.5] {
            let fresh = open("text.pdf");
            assert_eq!(tile(&shared, 0, scale), tile(&fresh, 0, scale));
        }
    }

    #[test]
    fn one_cache_per_scale() {
        let doc = open("two-pages.pdf");
        tile(&doc, 0, 1.0);
        tile(&doc, 1, 1.0);
        tile(&doc, 0, 1.0);
        tile(&doc, 0, 1.005);
        tile(&doc, 1, 0.995);
        assert_eq!(doc.caches_started.get(), 1);
        tile(&doc, 0, 1.25);
        tile(&doc, 1, 1.25);
        assert_eq!(doc.caches_started.get(), 2);
    }

    #[test]
    fn a_panicking_render_drops_the_cache() {
        let doc = open("text.pdf");
        tile(&doc, 0, 1.0);
        assert_eq!(doc.caches_started.get(), 1);
        doc.panic_next.set(true);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            tile(&doc, 0, 1.0);
        }));
        assert!(panicked.is_err());
        let fresh = open("text.pdf");
        assert_eq!(tile(&doc, 0, 1.0), tile(&fresh, 0, 1.0));
        assert_eq!(doc.caches_started.get(), 2);
    }

    #[test]
    fn a_released_cache_is_started_again() {
        let doc = open("text.pdf");
        let before = tile(&doc, 0, 1.0);
        doc.release_caches();
        assert_eq!(tile(&doc, 0, 1.0), before);
        assert_eq!(doc.caches_started.get(), 2);
    }

    #[test]
    fn a_cache_serves_64_renders() {
        let doc = open("two-pages.pdf");
        for _ in 0..64 {
            tile(&doc, 0, 1.0);
        }
        assert_eq!(doc.caches_started.get(), 1);
        tile(&doc, 0, 1.0);
        assert_eq!(doc.caches_started.get(), 2);
    }
}
