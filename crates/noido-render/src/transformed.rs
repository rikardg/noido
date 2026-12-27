//! The document as the reader shows it: a wrapper on the engine's document
//! that turns each page by the reader's rotation, so the threads, the
//! layout and the text layer above it all see ordinary pages of the new
//! shape. The engine draws pages upright; the wrapper turns the pixels.

use std::sync::{Arc, RwLock};

use noido_core::{PageTransform, PageTransforms};
use noido_engine::{
    Destination, Document, EngineError, Glyph, Link, LinkTarget, OutlineEntry, PdfBytes, PdfEngine,
    PixelRect, Point, Properties, Rect, Rgba8Image, Size,
};

/// The reader's page transforms, shared by every thread's document: a
/// change shows in each one's next call.
#[derive(Clone, Default)]
pub struct Transforms(Arc<RwLock<PageTransforms>>);

impl Transforms {
    pub fn new(transforms: PageTransforms) -> Self {
        Self(Arc::new(RwLock::new(transforms)))
    }

    pub fn get(&self, page: usize) -> PageTransform {
        self.0.read().unwrap().get(page)
    }

    pub fn set(&self, page: usize, transform: PageTransform) {
        self.0.write().unwrap().set(page, transform);
    }

    pub fn snapshot(&self) -> PageTransforms {
        self.0.read().unwrap().clone()
    }

    /// Whether the document is scaled to fit.
    pub fn scale_to_fit(&self) -> bool {
        self.0.read().unwrap().scale_to_fit()
    }

    pub fn set_scale_to_fit(&self, on: bool) {
        self.0.write().unwrap().set_scale_to_fit(on);
    }

    /// Replaces every page's transform and the toggle.
    pub fn replace(&self, transforms: PageTransforms) {
        *self.0.write().unwrap() = transforms;
    }

    /// Sets every page's scale from the engine's (unturned) page sizes.
    pub fn refit(&self, engine_sizes: &[Size]) {
        self.0.write().unwrap().refit(engine_sizes);
    }
}

/// An engine document shown with the reader's transforms.
pub struct Transformed {
    inner: Box<dyn Document>,
    /// What `inner` reads: a call made while they went unreadable may have
    /// read zeros, so its result is not used.
    bytes: PdfBytes,
    transforms: Transforms,
}

/// The size a page is laid out with when the engine cannot say: US Letter,
/// the size a PDF page has without its own.
const UNKNOWN_PAGE_SIZE: Size = Size {
    width: 612.0,
    height: 792.0,
};

/// Opens `bytes` with `engine`, shown with `transforms`.
pub fn open_transformed(
    engine: &dyn PdfEngine,
    bytes: PdfBytes,
    transforms: &Transforms,
) -> Result<Transformed, EngineError> {
    let inner = engine.open(bytes.clone());
    Ok(Transformed {
        inner: checked(&bytes, inner)?,
        bytes,
        transforms: transforms.clone(),
    })
}

/// `result`, or `Unreadable` if `bytes` went unreadable while it was made.
fn checked<T>(bytes: &PdfBytes, result: Result<T, EngineError>) -> Result<T, EngineError> {
    if bytes.readable() {
        result
    } else {
        Err(EngineError::Unreadable)
    }
}

impl Transformed {
    /// For a document not read from a file: its bytes are always readable,
    /// so nothing it answers is turned into `Unreadable`. A file's bytes
    /// open through [`open_transformed`].
    pub fn new(inner: Box<dyn Document>, transforms: Transforms) -> Self {
        Self {
            inner,
            bytes: PdfBytes::default(),
            transforms,
        }
    }

    /// `result`, or `Unreadable` if the file went unreadable while it was
    /// made. The document's pages, text and links are checked already; its
    /// outline, page labels and named places can't say so themselves, and
    /// are for the caller to check.
    pub(crate) fn checked<T>(&self, result: Result<T, EngineError>) -> Result<T, EngineError> {
        checked(&self.bytes, result)
    }

    /// How `page` is shown now.
    pub fn transform(&self, page: usize) -> PageTransform {
        self.transforms.get(page)
    }

    /// The inner document's page sizes: unturned and unscaled. A page the
    /// engine cannot size, by a panic or an error, gets US Letter, since one
    /// page must not cost the reader the document: it fails when it is
    /// rendered, and is reported like any other failed page.
    pub fn engine_sizes(&self) -> Vec<Size> {
        (0..self.inner.page_count())
            .map(|page| {
                crate::caught(|| self.inner.page_size(page)).unwrap_or_else(|e| {
                    eprintln!("noido: page {}: {e}", page + 1);
                    UNKNOWN_PAGE_SIZE
                })
            })
            .collect()
    }

    /// A destination as shown: its point turned and scaled with the page
    /// it is on. Each shown coordinate comes from one engine one, so a
    /// missing coordinate leaves the one it becomes missing.
    fn destination(&self, target: Destination) -> Destination {
        let transform = self.transform(target.page);
        let Ok(size) = self.inner.page_size(target.page) else {
            return target;
        };
        let p = transform.point(
            Point {
                x: target.x.unwrap_or(f32::NAN),
                y: target.y.unwrap_or(f32::NAN),
            },
            size,
        );
        let known = |v: f32| (!v.is_nan()).then_some(v);
        Destination {
            page: target.page,
            x: known(p.x),
            y: known(p.y),
        }
    }

    fn link_target(&self, target: LinkTarget) -> LinkTarget {
        match target {
            LinkTarget::Internal(d) => LinkTarget::Internal(self.destination(d)),
            web => web,
        }
    }

    fn outline_entry(&self, entry: OutlineEntry) -> OutlineEntry {
        OutlineEntry {
            target: entry.target.map(|t| self.link_target(t)),
            children: entry
                .children
                .into_iter()
                .map(|c| self.outline_entry(c))
                .collect(),
            ..entry
        }
    }
}

impl Document for Transformed {
    fn page_count(&self) -> usize {
        self.inner.page_count()
    }

    fn layout_key(&self) -> Option<String> {
        self.inner.layout_key()
    }

    fn release_caches(&self) {
        self.inner.release_caches();
    }

    /// As the engine has them: text that reflows isn't turned.
    fn locations(&self) -> noido_engine::LocationMap {
        self.inner.locations()
    }

    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        let size = self.checked(self.inner.page_size(page))?;
        Ok(self.transform(page).size(size))
    }

    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        rect: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        let transform = self.transform(page);
        let rotation = transform.rotation;
        // The shown page at `scale` is the turned page at `scale` times
        // the page's own scale.
        let product = scale * transform.scale;
        if rotation == noido_core::Rotation::R0 {
            return self.checked(self.inner.render_tile(page, product, rect));
        }
        // The tile's place on the unturned page, in whole pixels of the
        // page as shown: the grid the app renders pages on, so a tile
        // meets the page's edge where the app's own page does. Sized by
        // the transform read above, so a change under way cannot mix one
        // page's grid with another's turn.
        let shown = transform.size(self.checked(self.inner.page_size(page))?);
        let (width, height) = crate::render_pixels(shown, scale);
        let pixels = Size {
            width: width as f32,
            height: height as f32,
        };
        let part = rotation.inverse().rect(
            Rect {
                x: rect.x as f32,
                y: rect.y as f32,
                width: rect.width as f32,
                height: rect.height as f32,
            },
            pixels,
        );
        let unturned = PixelRect {
            x: part.x.round().max(0.0) as u32,
            y: part.y.round().max(0.0) as u32,
            width: part.width.round() as u32,
            height: part.height.round() as u32,
        };
        let image = self.inner.render_tile(page, product, unturned);
        Ok(self.checked(image)?.turned(rotation))
    }

    fn render_page(&self, page: usize, width: u32, height: u32) -> Result<Rgba8Image, EngineError> {
        let rotation = self.transform(page).rotation;
        let (w, h) = match rotation {
            noido_core::Rotation::R90 | noido_core::Rotation::R270 => (height, width),
            _ => (width, height),
        };
        Ok(self
            .checked(self.inner.render_page(page, w, h))?
            .turned(rotation))
    }

    fn text(&self, page: usize) -> Result<Vec<Glyph>, EngineError> {
        let glyphs = self.checked(self.inner.text(page))?;
        let transform = self.transform(page);
        if transform.is_identity() {
            return Ok(glyphs);
        }
        let size = self.checked(self.inner.page_size(page))?;
        Ok(glyphs
            .into_iter()
            .map(|g| Glyph {
                origin: transform.point(g.origin, size),
                quad: transform.quad(g.quad, size),
                size: g.size * transform.scale,
                ..g
            })
            .collect())
    }

    fn links(&self, page: usize) -> Result<Vec<Link>, EngineError> {
        let links = self.checked(self.inner.links(page))?;
        let transform = self.transform(page);
        let size = self.checked(self.inner.page_size(page))?;
        let links = links
            .into_iter()
            .map(|link| Link {
                areas: link
                    .areas
                    .into_iter()
                    .map(|a| transform.rect(a, size))
                    .collect(),
                // Sizes the target's page, which reads too.
                target: self.link_target(link.target),
            })
            .collect();
        self.checked(Ok(links))
    }

    fn named_destination(&self, name: &str) -> Option<Destination> {
        self.inner
            .named_destination(name)
            .map(|d| self.destination(d))
    }

    fn outline(&self) -> Vec<OutlineEntry> {
        self.inner
            .outline()
            .into_iter()
            .map(|e| self.outline_entry(e))
            .collect()
    }

    fn page_labels(&self) -> Vec<Option<String>> {
        self.inner.page_labels()
    }

    fn properties(&self) -> Properties {
        self.inner.properties()
    }
}
