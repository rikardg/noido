//! The Open panel: AppKit's own, filtering by the types noido.app claims
//! and plain text, not by the extension.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2_app_kit::{NSApplication, NSModalResponse, NSModalResponseOK, NSOpenPanel};
use objc2_foundation::{MainThreadMarker, NSArray, NSString, NSURL};
use objc2_uniform_type_identifiers::UTType;

use crate::types;

/// The types looked up by an extension, each with the identifier to fall
/// back on. The extension comes first because it works also where nothing
/// declares the type, as without an installed noido.app.
const BY_EXTENSION: [(&str, &str); 4] = [
    ("epub", types::EPUB),
    ("cbz", types::CBZ),
    ("md", types::MARKDOWN),
    ("markdown", types::MARKDOWN),
];

fn by_identifier(identifier: &str) -> Option<Retained<UTType>> {
    UTType::typeWithIdentifier(&NSString::from_str(identifier))
}

/// The types the panel offers: what noido.app claims, and plain text.
fn offered() -> Vec<Retained<UTType>> {
    let by_extension = BY_EXTENSION.iter().filter_map(|(extension, identifier)| {
        UTType::typeWithFilenameExtension(&NSString::from_str(extension))
            .or_else(|| by_identifier(identifier))
    });
    by_identifier(types::PDF)
        .into_iter()
        .chain(by_extension)
        .chain(by_identifier(types::PLAIN_TEXT))
        .collect()
}

/// The file a picked URL names.
fn path_of(url: &NSURL) -> Option<PathBuf> {
    url.path().map(|path| PathBuf::from(path.to_string()))
}

/// Whether to show a new panel: not while `showing` holds one, which
/// `front` brings forward instead.
fn new_panel<T>(showing: &RefCell<Option<T>>, front: impl FnOnce(&T)) -> bool {
    match &*showing.borrow() {
        Some(panel) => {
            front(panel);
            false
        }
        None => true,
    }
}

thread_local! {
    /// The Open panel showing, until it has answered. Main thread only.
    static SHOWING: RefCell<Option<Retained<NSOpenPanel>>> = const { RefCell::new(None) };
}

/// Asks for documents noido opens in the Open panel, in front, starting in
/// `directory` when given; `on_picked` gets the picked files, and is not
/// called on Cancel. Several can be picked. The panel is not modal: this
/// returns at once, so it is safe from inside an event handler, and the
/// windows keep running while it is up. While one is up, it comes forward
/// instead of a second. Main thread only.
pub fn pick_documents(directory: Option<&Path>, on_picked: impl Fn(Vec<PathBuf>) + 'static) {
    let mtm = MainThreadMarker::new().expect("the Open panel runs on the main thread");
    // NSApp.activate needs macOS 14; noido.app supports 11.
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    if !SHOWING.with(|showing| new_panel(showing, |panel| panel.makeKeyAndOrderFront(None))) {
        return;
    }
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setAllowsMultipleSelection(true);
    panel.setCanChooseDirectories(false);
    let types = offered();
    if !types.is_empty() {
        panel.setAllowedContentTypes(&NSArray::from_retained_slice(&types));
    }
    if let Some(directory) = directory {
        let url = NSURL::fileURLWithPath_isDirectory(
            &NSString::from_str(&directory.to_string_lossy()),
            true,
        );
        panel.setDirectoryURL(Some(&url));
    }
    // The handler holds the panel until it has answered.
    let held = panel.clone();
    let handler = RcBlock::new(move |response: NSModalResponse| {
        SHOWING.with(|showing| showing.replace(None));
        if response != NSModalResponseOK {
            return;
        }
        let picked: Vec<PathBuf> = held.URLs().iter().filter_map(|url| path_of(&url)).collect();
        if !picked.is_empty() {
            on_picked(picked);
        }
    });
    SHOWING.with(|showing| showing.replace(Some(panel.clone())));
    panel.beginWithCompletionHandler(&handler);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_open_panel_offers_each_kind_noido_opens() {
        let extensions: Vec<String> = offered()
            .iter()
            .filter_map(|t| t.preferredFilenameExtension().map(|e| e.to_string()))
            .collect();
        for wanted in ["pdf", "epub", "cbz", "md", "txt"] {
            assert!(extensions.iter().any(|e| e == wanted), "{extensions:?}");
        }
    }

    /// Where nothing declares markdown, each extension is a type of its own.
    #[test]
    fn markdown_is_looked_up_by_both_its_extensions() {
        for extension in ["md", "markdown"] {
            assert!(
                BY_EXTENSION.contains(&(extension, types::MARKDOWN)),
                "{extension}"
            );
        }
    }

    #[test]
    fn the_system_s_types_have_the_identifiers_the_bundle_claims() {
        let offered: Vec<String> = offered()
            .iter()
            .map(|t| t.identifier().to_string())
            .collect();
        // CBZ and markdown depend on the apps installed.
        for wanted in [types::PDF, types::EPUB, types::PLAIN_TEXT] {
            assert!(offered.iter().any(|t| t == wanted), "{offered:?}");
        }
    }

    #[test]
    fn a_second_ask_while_a_panel_is_up_brings_that_one_forward() {
        let showing = RefCell::new(None);
        let mut fronted = Vec::new();
        assert!(new_panel(&showing, |p| fronted.push(*p)));
        showing.replace(Some(1));
        assert!(!new_panel(&showing, |p| fronted.push(*p)));
        assert_eq!(fronted, [1]);
        // Answered: the next ask shows a new one.
        showing.replace(None);
        assert!(new_panel(&showing, |p| fronted.push(*p)));
        assert_eq!(fronted, [1]);
    }

    #[test]
    fn a_picked_url_is_its_file_exactly() {
        // As the panel gives it: the name as it is on disk, escaped.
        let url = NSURL::URLWithString(&NSString::from_str("file:///b/a%20b%20%C3%A9%23%25.pdf"))
            .unwrap();
        assert_eq!(path_of(&url), Some(PathBuf::from("/b/a b é#%.pdf")));
    }
}
