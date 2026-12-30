//! What a book needs of an engine.

use noido_engine::PdfEngine;
use noido_session::AnyEngine;

/// An engine that can let go of what it keeps between documents.
pub(crate) trait Engine: PdfEngine {
    /// Lets go of what can be made again quickly.
    fn release_memory(&self);
}

impl Engine for AnyEngine {
    fn release_memory(&self) {
        // Its own function of that name, not this one.
        AnyEngine::release_memory(self);
    }
}
