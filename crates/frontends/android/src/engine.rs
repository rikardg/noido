//! Which engine opens a file.

use engine_comic::ComicEngine;
use engine_hayro::HayroEngine;
use noido_core::Typography;
use noido_engine::{Document, EngineError, PdfBytes, PdfEngine};
use noido_typeset::TypesetEngine;

/// An engine that can let go of what it keeps between documents.
pub(crate) trait Engine: PdfEngine {
    /// Lets go of what can be made again quickly.
    fn release_memory(&self);
}

/// The engine for any file, chosen by its first bytes. The desktop has the
/// same choice in `document.rs`; `noido-session` is to make it for both.
pub(crate) struct AnyEngine {
    /// One for all threads of a book, so that a PDF is opened once.
    pdf: HayroEngine,
    typeset: TypesetEngine,
}

impl AnyEngine {
    /// Text is laid out by `typography`. Markdown has no images: the app
    /// has a copy of the file alone, not of its folder.
    pub(crate) fn new(typography: &Typography) -> Self {
        Self {
            pdf: HayroEngine::default(),
            typeset: TypesetEngine::new(None, typography),
        }
    }
}

impl Engine for AnyEngine {
    fn release_memory(&self) {
        self.typeset.release_pictures();
    }
}

impl PdfEngine for AnyEngine {
    fn open(&self, bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        if bytes.starts_with(b"%PDF-") {
            self.pdf.open(bytes)
        } else if bytes.starts_with(b"PK\x03\x04") && !noido_epub::is_epub(&bytes) {
            ComicEngine.open(bytes)
        } else if bytes[..bytes.len().min(1024)]
            .windows(5)
            .any(|window| window == b"%PDF-")
        {
            // A PDF may have junk before its header, and text may mention
            // one.
            match self.pdf.open(bytes.clone()) {
                Err(_) if std::str::from_utf8(&bytes).is_ok() => self.typeset.open(bytes),
                opened => opened,
            }
        } else {
            self.typeset.open(bytes)
        }
    }
}
