//! The Rust side of noido for Android: what the app needs of a document,
//! without gestures or screens.

mod book;
mod bridge;
mod engine;
mod handles;
mod paper;
mod place;
mod targets;

pub use book::Book;
pub use paper::{Screen, typography_for};
pub use targets::{Goes, Heading, PageLink};
