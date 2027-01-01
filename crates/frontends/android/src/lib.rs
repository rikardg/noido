//! The Rust side of noido for Android: what the app needs of a document,
//! without gestures or screens.

mod book;
mod bridge;
mod engine;
mod handles;
mod paper;
mod place;
mod shelf;
#[cfg(any(test, feature = "stories"))]
mod stories;
mod targets;

pub use book::Book;
pub use paper::{Screen, typography_for};
pub use shelf::{Entry, Origin, Shelf};
pub use targets::{Goes, Heading, PageLink};
