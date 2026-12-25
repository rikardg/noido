//! Pocketbook's pages are what they were before there were presets: a place
//! saved in one is a point on a page, for as long as the layout key is the
//! same.

use noido_engine::{PdfBytes, PdfEngine};
use noido_text::PageText;
use noido_typeset::TypesetEngine;

#[test]
fn words_too_long_for_a_line_have_their_places_to_break() {
    // Until the key had `code-breaks`, the first line of the first item was
    // too long and the first of the second was short.
    let source = "\
A paragraph over the list.

- `noido-core/keymap.rs`: `Key::ArrowUp/Down/Left/Right`, and the names they \
have in the keymap's own table.
- Then `frontends/gui-egui/src/app.rs`, `Harness::press_with_modifiers`, \
`crates/noido-core/src/keymap.rs` and more of them.
";
    let bytes = PdfBytes::from(source.as_bytes().to_vec());
    let document = TypesetEngine::default().open(bytes).unwrap();
    assert!(document.layout_key().unwrap().ends_with(" code-breaks"));
    let text = PageText::new(document.text(0).unwrap()).text().to_owned();
    let lines: Vec<&str> = text
        .lines()
        .map(|line| line.trim_end_matches(['\u{ad}', ' ']))
        .collect();
    assert_eq!(
        lines,
        [
            "A paragraph over the list.",
            "• noido-core/keymap.rs: Key::ArrowUp/Down/Left/",
            "Right, and the names they have in the keymap’s",
            "own table.",
            "• Then frontends/gui-egui/src/app.rs, Harness::",
            "press_with_modifiers, crates/noido-core/src/",
            "keymap.rs and more of them.",
        ]
    );
}
