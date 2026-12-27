//! The typesetter behind Document: house style, fonts, and (later) the
//! line breaker and page maker.

mod book;
#[cfg(test)]
mod chance;
mod draw;
mod engine;
mod folio;
mod fonts;
mod glyphs;
mod hang;
mod house;
mod images;
mod kp;
mod lines;
mod links;
mod local;
mod pages;
mod paragraphs;
mod patience;
mod runs;
mod short;
mod signs;
mod tables;

pub use book::{Book, typeset, typeset_epub, typeset_in, typeset_with};
pub use engine::TypesetEngine;
pub use local::contacts_a_host;
