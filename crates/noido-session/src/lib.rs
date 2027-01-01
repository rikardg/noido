//! What every noido app does with an open document, without its pages on the
//! screen.

mod draft;
mod engine;
mod highlights;
mod on_page;
mod reading_place;
mod saving;
mod search;
mod session;
#[cfg(test)]
mod testing;
mod texts;

pub use draft::{Draft, DraftTarget};
pub use engine::AnyEngine;
pub use highlights::{Finished, Found, Listed, Stepped, Updated};
pub use noido_core::Resume;
pub use noido_render::Transforms;
pub use on_page::{Line, Mark, Unread};
pub use saving::{NotSaved, SAVE_DELAY};
pub use search::{Arrived, First, NO_TEXT, Progress, Search};
pub use session::{Change, Received, Session, Source, Wake};
pub use texts::{AtHand, TEXT_BUDGET, Texts};
