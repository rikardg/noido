//! What every noido app does with an open document, without its pages on the
//! screen.

mod draft;
mod engine;
mod search;
mod session;
mod texts;

pub use draft::{Draft, DraftTarget};
pub use engine::AnyEngine;
pub use noido_render::Transforms;
pub use search::{Arrived, First, NO_TEXT, Progress, Search};
pub use session::{Received, Session, Source, Wake};
pub use texts::{AtHand, TEXT_BUDGET, Texts};
