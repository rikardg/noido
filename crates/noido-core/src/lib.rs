//! noido viewer state, independent of any UI toolkit.

mod anchor;
mod annotations;
mod bars;
mod column;
mod defaults;
mod fonts;
mod glide;
mod history;
mod hits;
mod keymap;
mod layout;
mod menu;
pub mod note_layout;
pub mod note_place;
mod outline;
mod page_numbers;
mod pages;
mod paper;
mod pins;
mod place;
mod presets;
mod preview;
mod quote;
mod record;
#[cfg(test)]
mod reflow_tests;
pub mod render_plan;
mod selection;
mod sidebar;
mod target;
mod thumbnails;
mod tracker;
mod transforms;
mod typography;
mod view;
mod window;

// The menu has a `Check` of its own, so this one leaves as `AnchorCheck`.
pub use anchor::{
    Anchored, Check as AnchorCheck, Walk, anchor, check, is_checked, read_quote, requote,
};
pub use annotations::*;
pub use bars::*;
pub use column::*;
pub use defaults::*;
pub use fonts::*;
pub use glide::*;
pub use history::*;
pub use hits::*;
pub use keymap::*;
pub use layout::*;
pub use menu::*;
pub use outline::*;
pub use page_numbers::*;
pub use pages::*;
pub use paper::*;
pub use pins::*;
pub use place::*;
pub use presets::*;
pub use preview::*;
pub use quote::*;
pub use record::*;
pub use selection::*;
pub use sidebar::*;
pub use target::*;
pub use thumbnails::*;
pub use tracker::*;
pub use transforms::*;
pub use typography::*;
pub use view::*;
pub use window::*;
