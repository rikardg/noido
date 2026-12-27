use super::*;

// ---- What a screen reader is told ----

/// The nodes a screen reader is given for a window without a document,
/// up long enough to say that one is opening: one that is, or one that
/// `failed` for a reason.
fn nodes_without_a_document(failed: Option<&str>) -> Vec<(NodeId, Node)> {
    let ctx = egui::Context::default();
    crate::theme::install_preset(&ctx, "adwaita");
    ctx.enable_accesskit();
    let name = "network analysis.pdf".to_owned();
    let mut pane = crate::pane::Pane::opening(name, Default::default(), None, None);
    if let Some(reason) = failed {
        pane.fail(reason.to_owned());
    }
    let mut tree = None;
    for time in [0.0, 1.0] {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0))),
            time: Some(time),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| pane.show(ui, None));
        tree = output.platform_output.accesskit_update.take();
        output.drop_without_applying_deltas();
    }
    tree.expect("no accessibility tree").nodes
}

/// The controls among `nodes` that have no name, one no voice can say,
/// such as "×", or one with a menu's mark in it, which is there whether
/// the entry is on or off.
fn unnamed(nodes: &[(NodeId, Node)]) -> Vec<String> {
    controls(nodes)
        .into_iter()
        .map(|n| (n, spoken(nodes, n)))
        .filter(|(_, name)| {
            !name.chars().any(char::is_alphanumeric) || name.contains(crate::titlebar::MARK)
        })
        .map(|(n, name)| format!("{:?} {name:?} at {:?}", n.role(), n.bounds()))
        .collect()
}

/// Whatever the window shows, every control in it has a name.
#[test]
fn every_control_has_a_name() {
    let mut states: Vec<(&str, Harness)> = vec![("the window", Harness::new())];
    let mut h = Harness::new();
    open_menu(&mut h);
    states.push(("the menu", h));
    let mut h = recent_harness(&["/papers/a.pdf"]);
    open_menu(&mut h);
    open_recent(&mut h);
    assert!(h.text_rect("a.pdf").is_some(), "no recent files");
    states.push(("the recent files", h));
    let mut h = Harness::new();
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    open_rotation(&mut h);
    states.push(("the page menu", h));
    // The arrow shows on the card under the pointer.
    let mut h = sidebar_on(Arc::new(BlankEngine));
    let card = thumb_rect(&h, 1);
    h.frames(1, vec![Event::PointerMoved(card.center())]);
    states.push(("the Pages tab", h));
    states.push(("the Pins tab", pinned_on(&[0, 2])));
    states.push(("the Outline tab", outline_ready(&outline_engine())));
    let mut h = searching(&TextEngine::cats());
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    assert!(!h.app.sidebar_view.result_rows().is_empty(), "no results");
    states.push(("the Search tab", h));
    let mut h = pinned_on(&[5]);
    open_pagelet(&mut h, 5);
    states.push(("the pagelet", h));
    let mut h = Harness::new();
    open_settings(&mut h);
    states.push(("the settings", h));
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = info_with_settings(dir.path(), Arc::default());
    show_info(&mut h);
    states.push(("document info", h));
    let dir = tempfile::TempDir::new().unwrap();
    let (h, ..) = typesetting_page(dir.path(), mine(), Some(my_preset(12.0)));
    assert!(h.text_rect("Typesetting").is_some(), "no page");
    states.push(("the Typesetting page", h));
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.frames(1, vec![]);
    assert!(h.app.select.bar_rect.is_some(), "no bar");
    states.push(("the selection's bar", h));
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "a note");
    open_card(&mut h, index);
    states.push(("a note's card", h));

    let mut windows: Vec<(&str, Vec<(NodeId, Node)>)> = states
        .iter_mut()
        .map(|(state, h)| (*state, h.nodes()))
        .collect();
    let opening = nodes_without_a_document(None);
    assert!(
        opening.iter().any(|(_, n)| n.value() == Some("Opening…")),
        "not opening"
    );
    windows.push(("a document opening", opening));
    let failed = nodes_without_a_document(Some("/books/x.pdf: no such file"));
    windows.push(("a document that can't be opened", failed));

    let mut missing = Vec::new();
    for (state, nodes) in &windows {
        // On macOS the system draws the only ones there are.
        let bare = cfg!(target_os = "macos") && *state == "a document opening";
        assert!(
            bare || !controls(nodes).is_empty(),
            "{state}: no controls at all"
        );
        missing.extend(unnamed(nodes).iter().map(|n| format!("{state}: {n}")));
    }
    assert!(missing.is_empty(), "no name:\n{}", missing.join("\n"));
}

#[test]
fn the_title_bars_buttons_say_what_they_are() {
    let mut h = Harness::new();
    assert!(!h.is_on(egui::Role::Button, "Sidebar"));
    h.press(egui::Key::F9, Modifiers::NONE);
    assert!(h.is_on(egui::Role::Button, "Sidebar"));
    // Not a toggle, so neither on nor off.
    assert_eq!(h.node(egui::Role::Button, "Menu").toggled(), None);
    h.node(egui::Role::TextInput, "Search");
}

#[test]
fn the_view_modes_say_which_is_on() {
    let mut h = Harness::new();
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    assert!(h.is_on(egui::Role::RadioButton, "Single page, continuous scrolling"));
    assert!(!h.is_on(egui::Role::RadioButton, "Spread, continuous scrolling"));
}

/// What the menu entry `label` for `action` is called: the label, and
/// the key after it if the action has one.
fn entry_name(label: &str, action: Action) -> String {
    let platform = if cfg!(target_os = "macos") {
        noido_core::Platform::Mac
    } else {
        noido_core::Platform::Other
    };
    match Keymap::native().key_for(action) {
        Some(key) => format!("{label} {}", noido_core::shortcut_label(key, platform)),
        None => label.to_owned(),
    }
}

/// An entry in the title bar's menu is called by its label and its key;
/// whether it is on is told beside the name.
#[test]
fn the_menus_entries_say_their_label_key_and_state() {
    let mut h = Harness::new();
    open_menu(&mut h);
    let continuous = entry_name("Continuous", Action::ToggleContinuous);
    assert!(h.is_on(egui::Role::Button, &continuous));
    let dual = entry_name("Dual page", Action::ToggleDual);
    assert!(!h.is_on(egui::Role::Button, &dual));
    // Nothing that can be on, so neither on nor off.
    for (label, action) in [("Zoom in", Action::ZoomIn), ("Quit", Action::Quit)] {
        assert!(Keymap::native().key_for(action).is_some(), "{label}");
        let entry = h.node(egui::Role::Button, &entry_name(label, action));
        assert_eq!(entry.toggled(), None, "{label}");
        assert!(!entry.is_disabled(), "{label}");
        // Told here too, the key could be heard twice.
        assert_eq!(entry.keyboard_shortcut(), None, "{label}");
    }
    // No files to offer.
    assert!(h.node(egui::Role::Button, "Open Recent").is_disabled());
}

/// The files are called by their whole names, also where the submenu
/// has no room for them.
#[test]
fn the_recent_files_say_their_whole_names() {
    let name = format!("{}.pdf", "a-very-long-paper-title-".repeat(6));
    let mut h = recent_harness(&[&format!("/papers/{name}")]);
    open_menu(&mut h);
    assert!(!h.node(egui::Role::Button, "Open Recent").is_disabled());
    open_recent(&mut h);
    assert!(h.text_rect(&name).is_none(), "the name was not cut");
    assert_eq!(h.node(egui::Role::Button, &name).toggled(), None);
    assert_eq!(h.node(egui::Role::Button, "Clear recent").toggled(), None);
}

#[test]
fn the_page_menus_entries_say_their_label_key_and_state() {
    let mut h = Harness::new();
    h.app.set_rotation(0, Rotation::R90);
    h.frames(2, vec![]);
    h.right_click(screen_pos(&h, 0, 306.0, 300.0));
    let select = entry_name("Select text", Action::ToggleSelectTool);
    assert!(!h.is_on(egui::Role::Button, &select));
    let continuous = entry_name("Continuous", Action::ToggleContinuous);
    assert!(h.is_on(egui::Role::Button, &continuous));
    let copy = entry_name("Copy link to page", Action::CopyLink);
    assert_eq!(h.node(egui::Role::Button, &copy).toggled(), None);
    // The page has no text to put a note in.
    let note = h.node(egui::Role::Button, "Add note here");
    assert!(note.is_disabled());
    assert_eq!(note.toggled(), None);
    // The entry that opens the angles, and the angles: one of four.
    assert_eq!(
        h.node(egui::Role::Button, "Rotate page (90°)").toggled(),
        None
    );
    open_rotation(&mut h);
    for angle in ANGLES {
        assert_eq!(h.is_on(egui::Role::RadioButton, angle), angle == "90°");
    }
}

#[test]
fn the_sidebars_tabs_say_which_is_shown() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    let selected = |h: &mut Harness, tab| h.node(egui::Role::Tab, tab).is_selected();
    assert_eq!(selected(&mut h, "Pages"), Some(true));
    assert_eq!(selected(&mut h, "Outline"), Some(false));
    click_tab(&mut h, SidebarTab::Outline);
    assert_eq!(selected(&mut h, "Pages"), Some(false));
    assert_eq!(selected(&mut h, "Outline"), Some(true));
}

#[test]
fn a_cards_pin_and_arrow_say_their_page_and_whether_they_are_on() {
    let mut h = pinned_on(&[5]);
    click_tab(&mut h, SidebarTab::Thumbnails);
    open_pagelet(&mut h, 0);
    h.node(egui::Role::Button, "Page 1");
    assert!(!h.is_on(egui::Role::Button, "Pin page 1"));
    assert!(h.is_on(egui::Role::Button, "Preview page 1"));
    h.node(egui::Role::Button, "Close preview");
    click_tab(&mut h, SidebarTab::Pins);
    assert!(h.is_on(egui::Role::Button, "Pin page 6"));
}

/// The pagelet is announced in the window's words, and is still the
/// window egui knew by its old title.
#[test]
fn the_pagelet_is_called_preview() {
    let mut h = pinned_on(&[5]);
    open_pagelet(&mut h, 5);
    // egui makes a window's id from its title, as an `Option`.
    let id = egui::Id::unique(Some("pagelet"));
    let known = h.ctx.memory(|m| m.area_rect(id));
    assert!(known.is_some(), "the pagelet has another id");
    h.node(egui::Role::Window, "Preview");
}

#[test]
fn an_outline_entry_says_whether_it_is_unfolded_and_goes_anywhere() {
    let mut h = outline_ready(&outline_engine());
    assert!(h.is_on(egui::Role::Button, "Unfold Part One"));
    assert!(!h.is_on(egui::Role::Button, "Unfold Chapter 1"));
    assert!(!h.node(egui::Role::Button, "Preface").is_disabled());
    assert!(h.node(egui::Role::Button, "Void").is_disabled());
}

#[test]
fn a_search_card_says_its_page_and_its_text() {
    let mut h = searching(&TextEngine::cats());
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    let nodes = h.nodes();
    let names: Vec<_> = nodes.iter().map(|(_, n)| spoken(&nodes, n)).collect();
    let card = names.iter().find(|name| name.contains(" hit"));
    assert!(
        card.is_some_and(|name| name.starts_with("Page ") && name.contains("cat")),
        "{names:?}"
    );
}

#[test]
fn highlight_colours_say_which_is_chosen() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.frames(1, vec![]);
    assert!(!h.is_on(egui::Role::RadioButton, "Yellow"));
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    assert!(h.is_on(egui::Role::RadioButton, "Yellow"));
    assert!(!h.is_on(egui::Role::RadioButton, "Green"));
}

#[test]
fn a_notes_card_names_its_controls() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "a note");
    open_card(&mut h, index);
    assert!(h.is_on(egui::Role::Button, "Place automatically"));
    let swatch = controls_of(&h, index).swatches[1];
    h.click(swatch.center());
    h.frames(1, vec![]);
    assert!(h.is_on(egui::Role::RadioButton, "Green"));
    assert!(!h.is_on(egui::Role::RadioButton, "Yellow"));
    h.node(egui::Role::Button, "Close note");
    h.node(egui::Role::MultilineTextInput, "Note");
    h.node(egui::Role::TitleBar, "Move note");
    h.node(egui::Role::Splitter, "Resize note");
}

#[test]
fn the_fixed_zooms_field_is_named_by_its_choice() {
    let mut h = Harness::new();
    open_settings(&mut h);
    h.node(egui::Role::SpinButton, "Fixed");
}

/// "90°" alone doesn't say what it is the angle of.
#[test]
fn the_page_menus_choices_are_in_named_groups() {
    let mut h = Harness::new();
    h.app.set_rotation(0, Rotation::R90);
    h.frames(2, vec![]);
    h.right_click(screen_pos(&h, 0, 306.0, 300.0));
    let on = |name: &str, on| (name.to_owned(), Some(Toggled::from(on)));
    assert_eq!(
        choices(&mut h, "View mode"),
        [
            on("Single page, continuous scrolling", true),
            on("Single page, one at a time", false),
            on("Spread, continuous scrolling", false),
            on("Spread, one page at a time", false),
        ]
    );
    open_rotation(&mut h);
    let mut angles: Vec<_> = ANGLES.map(|angle| on(angle, angle == "90°")).into();
    angles.sort_by(|(a, _), (b, _)| a.cmp(b));
    assert_eq!(choices(&mut h, "Rotate page"), angles);
}

/// A paper square is heard as its colour, whether it is chosen, and
/// one of the Paper choices; the zoom's likewise.
#[test]
fn the_choices_in_settings_are_in_groups_named_by_their_labels() {
    let on_sepia = on_sepia();
    let mut h = Harness::build(|app| app.with_settings(only(on_sepia)));
    open_settings(&mut h);
    let mut papers: Vec<_> = noido_core::Paper::ALL
        .map(|paper| {
            let chosen = paper == noido_core::Paper::Sepia;
            (paper.name().to_owned(), Some(Toggled::from(chosen)))
        })
        .into();
    papers.sort_by(|(a, _), (b, _)| a.cmp(b));
    assert_eq!(choices(&mut h, "Paper"), papers);

    let zooms = [("Fit page", false), ("Fit width", true), ("Fixed", false)];
    assert_eq!(
        choices(&mut h, "Zoom (default: fit width)"),
        zooms.map(|(name, on)| (name.to_owned(), Some(Toggled::from(on))))
    );
}
