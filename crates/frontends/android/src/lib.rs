//! The Rust side of noido for Android: what the app needs of a document,
//! without gestures or screens.

mod book;
mod engine;
mod paper;

pub use book::Book;
pub use paper::{Screen, typography_for};
