//! noido on macOS. Empty elsewhere, but for the type identifiers.

pub mod types;

#[cfg(target_os = "macos")]
mod about;

#[cfg(target_os = "macos")]
mod activate;

#[cfg(target_os = "macos")]
mod defaults;

#[cfg(target_os = "macos")]
mod launch;

#[cfg(target_os = "macos")]
mod menu;

#[cfg(target_os = "macos")]
mod open_panel;

#[cfg(target_os = "macos")]
mod open_urls;

#[cfg(target_os = "macos")]
mod pointer;

#[cfg(target_os = "macos")]
mod quit;

#[cfg(target_os = "macos")]
mod title_bar;

#[cfg(target_os = "macos")]
pub use about::{About, Icon};

#[cfg(target_os = "macos")]
pub use activate::{activate_pid, unhide};

#[cfg(target_os = "macos")]
pub use defaults::keeps_windows;

#[cfg(target_os = "macos")]
pub use launch::launch_in_bundle;

#[cfg(target_os = "macos")]
pub use menu::{
    MenuCommand, clear_recent, install_menu, note_recent, set_document_shown, set_recent,
    take_commands,
};

#[cfg(target_os = "macos")]
pub use open_panel::pick_documents;

#[cfg(target_os = "macos")]
pub use open_urls::{install_open_urls, take_opened};

#[cfg(target_os = "macos")]
pub use pointer::leave_out_moves_while_pressed;

#[cfg(target_os = "macos")]
pub use quit::install_quit;

#[cfg(target_os = "macos")]
pub use title_bar::unify_title_bars;
