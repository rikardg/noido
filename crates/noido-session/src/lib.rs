//! What every noido app does with an open document, without its pages on the
//! screen.

mod engine;
mod search;
mod texts;

pub use engine::AnyEngine;
pub use search::{Arrived, First, NO_TEXT, Search};
pub use texts::{AtHand, TEXT_BUDGET, Texts};
