//! The block tree that EPUB and markdown are parsed into and the
//! typesetter reads: nested blocks, each holding its text flat, with
//! style ranges and a map from drawn text back to the source. Offsets
//! into the source are characters of one part, counted in source
//! order but for a table's `caption` after its rows, counted after the
//! table where it is drawn. Pure: no I/O.

pub mod css;
mod entities;
mod look;
pub mod markdown;
mod text;
mod tree;
pub mod xhtml;

/// How deep a reader nests before it nests no further: the XHTML reader
/// descends into elements, the markdown reader opens containers, no
/// deeper. Documents nest a few dozen levels at most; one nested
/// thousands deep would otherwise run the reader, or what draws its
/// blocks, out of stack.
pub(crate) const MAX_DEPTH: usize = 256;

pub use look::*;
pub use text::*;
pub use tree::*;
