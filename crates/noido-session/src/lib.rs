//! What every noido app does with an open document, without its pages on the
//! screen.

mod draft;
mod engine;
mod highlights;
mod saving;
mod search;
mod session;
#[cfg(test)]
mod testing;
mod texts;

pub use draft::{Draft, DraftTarget};
pub use engine::AnyEngine;
pub use highlights::{Finished, Found, Listed, Saved, Searched, Stepped, Updated};
pub use noido_render::Transforms;
pub use saving::{Persistence, SAVE_DELAY};
pub use search::{Arrived, First, NO_TEXT, Progress, Search};
pub use session::{Change, Received, Session, Source, Wake};
pub use texts::{AtHand, TEXT_BUDGET, Texts};
