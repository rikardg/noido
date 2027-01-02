use super::*;

/// The file is a pipe that nobody writes to, as good as a disk that
/// doesn't answer: a read of it hangs.
#[cfg(unix)]
#[test]
fn a_settings_file_that_hangs_does_not_hold_up_the_window() {
    type Step = fn(&mut Harness);
    let steps: [(&str, Step); 3] = [
        ("Shift+N", |h| {
            h.press(egui::Key::N, Modifiers::SHIFT);
            h.frames(2, vec![]);
            assert!(!h.app.settings.show_notes, "not switched");
        }),
        ("coming back", switch_away_and_back),
        ("the page", |h| {
            open_settings(h);
            h.click_text("Gapless mode (default: off)");
            h.frames(2, vec![]);
            assert!(h.app.settings.new_documents.gapless);
        }),
    ];
    for (name, step) in steps {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = settings_in(dir.path());
        h.unsettled = true;
        let pipe = dir.path().join("settings.toml");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let (done, over) = std::sync::mpsc::channel();
        let guard = std::thread::spawn(move || {
            let hung = over.recv_timeout(Duration::from_secs(30)).is_err();
            let_go(&pipe);
            hung
        });
        step(&mut h);
        done.send(()).unwrap();
        assert!(!guard.join().unwrap(), "{name} waited for the file");
    }
}

#[test]
fn ctrl_comma_opens_settings() {
    let mut h = Harness::new();
    open_settings(&mut h);
}

#[test]
fn menu_entry_opens_settings() {
    let mut h = Harness::new();
    let entry = noido_core::menu()
        .into_iter()
        .flatten()
        .find(|entry| entry.label == "Settings…")
        .unwrap();
    let ctx = h.ctx.clone();
    h.app.apply(&ctx, None, entry.action);
    assert!(h.app.settings_page.is_some());
}

#[test]
fn rows_show_defaults() {
    let mut h = Harness::new();
    open_settings(&mut h);
    for text in [
        "Zoom (default: fit width)",
        "Fit width",
        "Fit page",
        "Fixed",
        "Continuous (default: on)",
        "Dual page (default: off)",
        "Odd pages left (default: on)",
        "Gapless mode (default: off)",
        "Show sidebar (default: off)",
        "Set from current view",
    ] {
        assert!(h.text_rect(text).is_some(), "{text:?} not drawn");
    }
}

#[test]
fn escape_closes_settings_only() {
    let mut h = Harness::new();
    h.press(egui::Key::F9, Modifiers::NONE);
    open_settings(&mut h);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.settings_page.is_none());
    assert!(h.app.sidebar.open);
}

#[test]
fn escape_in_settings_keeps_search() {
    let mut h = Harness::new();
    focus_search(&mut h);
    h.typed("pond");
    h.frames(2, vec![]);
    open_settings(&mut h);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.settings_page.is_none());
    assert_eq!(h.app.search, "pond");
}

#[test]
fn view_keys_do_nothing_while_open() {
    let mut h = Harness::new();
    open_settings(&mut h);
    let before = (h.app.view.offset(), h.app.view.scale(), h.app.view.mode());
    h.press(egui::Key::D, Modifiers::NONE);
    h.press(egui::Key::F, Modifiers::NONE);
    h.frames(
        2,
        vec![wheel(
            egui::MouseWheelUnit::Line,
            -3.0,
            egui::MouseWheelSource::Wheel,
        )],
    );
    assert!(!h.app.view.dual());
    assert_eq!(
        (h.app.view.offset(), h.app.view.scale(), h.app.view.mode()),
        before
    );
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    h.press(egui::Key::D, Modifiers::NONE);
    assert!(h.app.view.dual());
}

#[test]
fn changing_a_setting_saves_it() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = settings_in(dir.path());
    open_settings(&mut h);
    h.click_text("Dual page (default: off)");
    h.frames(2, vec![]);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert!(saved.new_documents.dual);
    assert!(!h.app.view.dual(), "the open document changed");
}

#[test]
fn choosing_fixed_zoom_saves_it() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = settings_in(dir.path());
    open_settings(&mut h);
    h.click_text("Fixed");
    h.frames(2, vec![]);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert_eq!(saved.new_documents.zoom, noido_core::StartZoom::Fixed);
}

/// A harness whose settings are saved in `dir`, with the settings page
/// open and Fixed zoom chosen (saved, and counted).
fn fixed_zoom_page(dir: &std::path::Path) -> Harness {
    let mut h = settings_in(dir);
    open_settings(&mut h);
    h.click_text("Fixed");
    h.frames(2, vec![]);
    assert_eq!(saves(&h), 1, "choosing Fixed saves once");
    h
}

/// Clicks the fixed zoom field into editing and types `digits` one
/// key a frame.
fn type_zoom(h: &mut Harness, digits: &str) {
    h.click_text("100");
    h.frames(1, vec![]);
    for digit in digits.chars() {
        h.typed(&digit.to_string());
    }
    h.frames(1, vec![]);
}

#[test]
fn typing_a_fixed_zoom_saves_once_on_enter() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = fixed_zoom_page(dir.path());
    type_zoom(&mut h, "150");
    assert_eq!(h.app.settings.new_documents.zoom_percent, 150);
    assert_eq!(saves(&h), 0, "saved while typing");
    h.press(egui::Key::Enter, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(saves(&h), 1);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert_eq!(saved.new_documents.zoom_percent, 150);
}

#[test]
fn dragging_a_fixed_zoom_saves_once_when_let_go() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = fixed_zoom_page(dir.path());
    let at = h.text_rect("100").unwrap().center();
    h.drag(at, Vec2::new(40.0, 0.0));
    h.frames(2, vec![]);
    let percent = h.app.settings.new_documents.zoom_percent;
    assert!(percent > 100, "the drag didn't change the zoom");
    assert_eq!(saves(&h), 1);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert_eq!(saved.new_documents.zoom_percent, percent);
}

#[test]
fn a_typed_fixed_zoom_is_saved_when_escape_closes_the_page() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = fixed_zoom_page(dir.path());
    type_zoom(&mut h, "150");
    // One Esc both leaves the field and closes the page.
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.settings_page.is_none());
    assert_eq!(saves(&h), 1);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert_eq!(saved.new_documents.zoom_percent, 150);
}

#[test]
fn a_typed_fixed_zoom_is_saved_on_quit() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = fixed_zoom_page(dir.path());
    type_zoom(&mut h, "150");
    assert_eq!(saves(&h), 0, "saved while typing");
    h.app.save_now();
    assert_eq!(saves(&h), 1);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert_eq!(saved.new_documents.zoom_percent, 150);
}

#[test]
fn a_typed_fixed_zoom_is_saved_when_the_close_button_closes_the_page() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = fixed_zoom_page(dir.path());
    type_zoom(&mut h, "150");
    h.click_text("Close");
    h.frames(2, vec![]);
    assert!(h.app.settings_page.is_none());
    assert_eq!(saves(&h), 1);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert_eq!(saved.new_documents.zoom_percent, 150);
}

#[test]
fn a_typed_fixed_zoom_is_saved_when_settings_is_chosen_again() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = fixed_zoom_page(dir.path());
    type_zoom(&mut h, "150");
    // As Cmd+, (the macOS menu's Settings item) does with the page
    // open: it closes the page, as Esc does.
    h.app.queue(Action::OpenSettings);
    h.frames(2, vec![]);
    assert!(h.app.settings_page.is_none());
    assert_eq!(h.app.settings.new_documents.zoom_percent, 150);
    assert_eq!(saves(&h), 1);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert_eq!(saved.new_documents.zoom_percent, 150);
}

#[test]
fn a_typed_fixed_zoom_that_fails_to_save_is_kept_when_settings_is_chosen_again() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = fixed_zoom_page(dir.path());
    let _read_only = ReadOnly::new(dir.path());
    type_zoom(&mut h, "150");
    h.app.queue(Action::OpenSettings);
    h.frames(2, vec![]);
    assert!(h.app.settings_page.is_none(), "kept open on a failed save");
    assert_eq!(
        h.app.settings.new_documents.zoom_percent, 150,
        "kept for this run"
    );
    assert!(h.app.choices.feed().has_unsaved(), "the save did not fail");
}

#[test]
fn a_typed_fixed_zoom_is_saved_when_the_window_loses_focus() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = fixed_zoom_page(dir.path());
    type_zoom(&mut h, "150");
    h.focus(false);
    assert_eq!(saves(&h), 1);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert_eq!(saved.new_documents.zoom_percent, 150);
}

#[test]
fn a_typed_fixed_zoom_is_kept_over_a_focus_lost_and_regained_between_passes() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = fixed_zoom_page(dir.path());
    type_zoom(&mut h, "150");
    // No pass ran while the window was away, so the field never lost
    // its focus and the change was not saved: no reread undoes it.
    h.frames(
        1,
        vec![Event::WindowFocused(false), Event::WindowFocused(true)],
    );
    h.frames(1, vec![]);
    assert_eq!(h.app.settings.new_documents.zoom_percent, 150);
}

#[test]
fn set_from_current_view_copies_view() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = settings_in(dir.path());
    h.press(egui::Key::Equals, Modifiers::COMMAND);
    h.press(egui::Key::C, Modifiers::NONE);
    h.press(egui::Key::G, Modifiers::NONE);
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    let percent = (h.app.view.scale() * 100.0).round() as u32;
    open_settings(&mut h);
    h.click_text("Set from current view");
    h.frames(2, vec![]);
    let saved = SettingsFile::at(dir.path()).load().unwrap().new_documents;
    assert_eq!(saved.zoom, noido_core::StartZoom::Fixed);
    assert_eq!(saved.zoom_percent, percent);
    assert!(!saved.continuous);
    assert!(saved.gapless);
    assert!(saved.sidebar);
}

#[test]
fn set_from_current_view_leaves_out_a_sidebar_search_opened() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = settings_in(dir.path());
    focus_search(&mut h);
    h.typed("pond");
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open, "search did not open the sidebar");
    open_settings(&mut h);
    h.click_text("Set from current view");
    h.frames(2, vec![]);
    let saved = SettingsFile::at(dir.path()).load().unwrap().new_documents;
    assert!(!saved.sidebar, "a sidebar search opened was saved");
}

/// The window changing behind the page is not the reader moving on.
#[test]
fn entering_fullscreen_behind_settings_leaves_out_a_sidebar_search_opened() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = settings_in(dir.path());
    focus_search(&mut h);
    h.typed("pond");
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open, "search did not open the sidebar");
    open_settings(&mut h);
    h.fullscreen = true;
    h.frames(2, vec![]);
    h.click_text("Set from current view");
    h.frames(2, vec![]);
    let saved = SettingsFile::at(dir.path()).load().unwrap().new_documents;
    assert!(!saved.sidebar, "a sidebar search opened was saved");
}

/// Nor behind any other page.
#[test]
fn entering_fullscreen_behind_a_page_leaves_the_sidebar_to_the_search() {
    for action in [Action::ShowDocumentInfo, Action::EditPresets] {
        let mut h = with_comic_info_source();
        h.app.typesetting = Some(pdf_typesetting());
        focus_search(&mut h);
        h.typed("pond");
        h.frames(2, vec![]);
        assert!(h.app.sidebar_opened_by_search, "search opened no sidebar");
        h.app.queued.push(action);
        h.frames(3, vec![]);
        assert!(h.app.page_open());
        assert!(h.app.sidebar_opened_by_search, "{action:?} took it");
        h.fullscreen = true;
        h.frames(2, vec![]);
        assert!(h.app.sidebar_opened_by_search, "{action:?}");
    }
}

/// The macOS menu still opens Settings while another page is open.
#[test]
fn settings_open_in_the_place_of_the_document_info() {
    let mut h = with_info_source(b"Info Title");
    h.app.queue(Action::ShowDocumentInfo);
    h.frames(2, vec![]);
    assert!(h.app.info_page.is_some(), "no document info");
    h.app.queue(Action::OpenSettings);
    h.frames(2, vec![]);
    assert!(h.app.settings_page.is_some(), "no settings");
    assert!(h.app.info_page.is_none(), "the document info is still open");
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(!h.app.page_open(), "one Esc didn't close what was open");
}

#[test]
fn closing_settings_makes_a_sidebar_search_opened_the_readers() {
    let mut h = Harness::new();
    focus_search(&mut h);
    h.typed("pond");
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open, "search did not open the sidebar");
    open_settings(&mut h);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.settings_page.is_none(), "settings not closed");
    focus_search(&mut h);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open, "the sidebar closed with the search");
}

#[test]
fn closing_settings_by_settings_again_makes_a_sidebar_search_opened_the_readers() {
    let mut h = Harness::new();
    focus_search(&mut h);
    h.typed("pond");
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open, "search did not open the sidebar");
    open_settings(&mut h);
    // Cmd+, on macOS, with the page open: it closes, as Esc closes it.
    h.app.queue(Action::OpenSettings);
    h.frames(2, vec![]);
    assert!(h.app.settings_page.is_none(), "settings not closed");
    focus_search(&mut h);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open, "the sidebar closed with the search");
}

#[test]
fn gapless_row_saves() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = settings_in(dir.path());
    open_settings(&mut h);
    h.click_text("Gapless mode (default: off)");
    h.frames(2, vec![]);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert!(saved.new_documents.gapless);
    assert!(!h.app.view.gapless(), "the open document changed");
}

#[test]
fn new_document_opens_gapless() {
    let settings = with_new_documents(noido_core::Defaults {
        dual: true,
        gapless: true,
        ..Default::default()
    });
    let h = Harness::build(|app| app.with_settings(only(settings)));
    assert!(h.app.view.gapless());
    assert_eq!(
        h.app.view.layout().page_rect(1).unwrap().x,
        h.app.view.layout().page_rect(0).unwrap().x + 612.0 * h.app.view.scale()
    );
}

#[test]
fn sidebar_row_saves() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = settings_in(dir.path());
    open_settings(&mut h);
    h.click_text("Show sidebar (default: off)");
    h.frames(2, vec![]);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert!(saved.new_documents.sidebar);
    assert!(!h.app.sidebar.open, "the open document changed");
}

#[test]
fn opening_settings_rereads_the_file() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = settings_in(dir.path());
    // Another noido saved a change since this one started.
    let file = SettingsFile::at(dir.path());
    let mut other = Settings::default();
    other.new_documents.continuous = false;
    file.save(&other).unwrap();
    open_settings(&mut h);
    h.click_text("Dual page (default: off)");
    h.frames(2, vec![]);
    let saved = file.load().unwrap().new_documents;
    assert!(saved.dual);
    assert!(!saved.continuous, "the other window's change was lost");
}

/// Another noido saves `paper` in `dir`, as the reader would there.
fn save_paper_elsewhere(dir: &std::path::Path, paper: noido_core::Paper) {
    let file = SettingsFile::at(dir);
    let mut other = file.load().unwrap_or_default();
    other.paper = paper;
    file.save(&other).unwrap();
}

#[test]
fn coming_back_to_the_window_takes_settings_saved_elsewhere() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = settings_in(dir.path());
    assert_eq!(h.app.settings.paper, noido_core::Paper::White);
    h.focus(false);
    save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
    h.focus(true);
    assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
    assert_eq!(h.app.paper(), noido_core::Paper::Sepia);
}

#[test]
fn settings_are_reread_only_when_the_window_comes_forward() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = settings_in(dir.path());
    switch_away_and_back(&mut h);
    // Saved while this window had the focus all along.
    save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
    h.frames(5, vec![]);
    assert_eq!(
        h.app.settings.paper,
        noido_core::Paper::White,
        "reread without the window coming forward"
    );
    switch_away_and_back(&mut h);
    assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
}

#[test]
fn an_unreadable_settings_file_on_coming_back_keeps_the_settings() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("settings.toml");
    let mut h = settings_in(dir.path());
    save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
    switch_away_and_back(&mut h);
    open_settings(&mut h);
    for broken in ["not toml [", "version = 2\n"] {
        std::fs::write(&path, broken).unwrap();
        switch_away_and_back(&mut h);
        assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia, "{broken:?}");
        let page = h.app.settings_page.as_ref().unwrap();
        assert!(page.error.is_none(), "{broken:?}: {:?}", page.error);
        assert!(!page.blocked, "{broken:?}");
    }
}

#[test]
fn coming_back_to_a_blocked_page_after_the_file_is_mended_unblocks_it() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(&path, "version = 2\n").unwrap();
    let mut h = settings_in(dir.path());
    open_settings(&mut h);
    assert!(h.app.settings_page.as_ref().unwrap().blocked);
    h.focus(false);
    save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
    h.focus(true);
    let page = h.app.settings_page.as_ref().unwrap();
    assert!(!page.blocked, "still blocked");
    assert!(page.error.is_none(), "{:?}", page.error);
    assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
    h.click_text("Gapless mode (default: off)");
    h.frames(2, vec![]);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert!(saved.new_documents.gapless, "the change was not saved");
    assert_eq!(
        saved.paper,
        noido_core::Paper::Sepia,
        "the other change was lost"
    );
}

#[test]
fn failed_save_shows_error() {
    let dir = tempfile::TempDir::new().unwrap();
    let blocker = dir.path().join("blocker");
    std::fs::write(&blocker, "").unwrap();
    let mut h = settings_in(&blocker.join("noido"));
    open_settings(&mut h);
    h.click_text("Dual page (default: off)");
    h.frames(2, vec![]);
    let error = h.app.settings_page.as_ref().unwrap().error.clone();
    assert!(error.is_some_and(|e| e.starts_with("Couldn't save settings")));
    assert!(h.app.settings.new_documents.dual, "kept for this run");
}

#[test]
fn a_change_that_fails_with_its_page_opened_anew_stays_and_is_said() {
    let dir = tempfile::TempDir::new().unwrap();
    save_paper_elsewhere(dir.path(), noido_core::Paper::White);
    let mut h = settings_in(dir.path());
    open_settings(&mut h);
    let _read_only = ReadOnly::new(dir.path());
    h.app.choices.feed().hold(true);
    h.click_text("Dual page (default: off)");
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.settings_page.is_none());
    open_settings(&mut h);
    h.app.choices.feed().hold(false);
    h.frames(2, vec![]);
    assert!(h.app.settings.new_documents.dual, "switched off unasked");
    let error = h.app.settings_page.as_ref().unwrap().error.clone();
    assert!(error.is_some_and(|e| e.starts_with("Couldn't save settings")));
    assert!(h.app.notice.is_none(), "said twice");
}

/// A settings page open on `dir` with a change ("Dual page") that
/// failed to save: the file reads, but its folder takes no new file.
fn failed_save_in(dir: &std::path::Path) -> Harness {
    save_paper_elsewhere(dir, noido_core::Paper::White);
    let mut h = settings_in(dir);
    open_settings(&mut h);
    let _read_only = ReadOnly::new(dir);
    h.click_text("Dual page (default: off)");
    h.frames(2, vec![]);
    assert!(
        h.app.settings_page.as_ref().unwrap().error.is_some(),
        "the save did not fail"
    );
    h
}

#[test]
fn coming_back_keeps_a_change_that_failed_to_save() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = failed_save_in(dir.path());
    switch_away_and_back(&mut h);
    assert!(
        h.app.settings.new_documents.dual,
        "the unsaved change was undone"
    );
}

#[test]
fn coming_back_after_a_failed_save_then_opening_settings_rereads_again() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = failed_save_in(dir.path());
    // Opening the page again rereads the file: the failed change is
    // gone.
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.settings_page.is_none());
    open_settings(&mut h);
    assert!(!h.app.settings.new_documents.dual, "not reread");
    h.focus(false);
    save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
    h.focus(true);
    assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
}

#[test]
fn show_notes_that_failed_to_save_goes_along_with_another_windows_change() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut windows = two_windows(dir.path());
    failed_show_notes(&mut windows[0], dir.path());
    switch_away_and_back(&mut windows[1]);
    assert!(!windows[1].app.settings.show_notes, "not every window's");
    open_settings(&mut windows[1]);
    windows[1].click_text("Gapless mode (default: off)");
    // The change that failed, and this one.
    assert_eq!(hand_over(&mut windows), 2);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert!(!saved.show_notes, "still not saved");
    assert!(saved.new_documents.gapless);
    for h in &windows {
        assert_eq!(h.app.settings, saved);
        assert!(!h.app.choices.feed().has_unsaved());
    }
}

#[test]
fn a_zoom_being_typed_outlives_another_windows_save() {
    let dir = tempfile::TempDir::new().unwrap();
    let file = SettingsFile::at(dir.path());
    let mut windows = two_windows(dir.path());
    open_settings(&mut windows[0]);
    windows[0].click_text("Fixed");
    windows[0].frames(2, vec![]);
    assert_eq!(hand_over(&mut windows), 1);
    type_zoom(&mut windows[0], "15");
    windows[1].press(egui::Key::N, Modifiers::SHIFT);
    windows[1].frames(2, vec![]);
    assert_eq!(hand_over(&mut windows), 1);
    let a = &mut windows[0];
    assert_eq!(a.app.settings.new_documents.zoom_percent, 15, "undone");
    assert!(!a.app.settings.show_notes, "not shown here");
    // Not a save that failed: only the typing holds rereads off.
    assert!(!a.app.choices.feed().has_unsaved());
    a.typed("0");
    a.press(egui::Key::Enter, Modifiers::NONE);
    a.frames(2, vec![]);
    assert_eq!(hand_over(&mut windows), 1);
    let saved = file.load().unwrap();
    assert_eq!(saved.new_documents.zoom_percent, 150);
    assert!(!saved.show_notes, "undone in the file");
    for h in &windows {
        assert_eq!(h.app.settings, saved);
    }
}

/// With no other change unsaved, a zoom typed as far as what the other
/// window saved is saved already.
#[test]
fn a_typed_zoom_another_window_saved_does_not_hold_off_rereads() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = fixed_zoom_page(dir.path());
    type_zoom(&mut h, "150");
    let saved = h.app.settings;
    change_elsewhere(&h, saved);
    h.frames(1, vec![]);
    assert!(!h.app.choices.is_typing());
    save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
    h.frames(
        1,
        vec![Event::WindowFocused(false), Event::WindowFocused(true)],
    );
    h.frames(1, vec![]);
    assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
}

/// The other window replaced the newer noido's file.
#[test]
fn a_blocked_page_is_freed_by_another_window_and_its_change_saved() {
    let dir = tempfile::TempDir::new().unwrap();
    let file = SettingsFile::at(dir.path());
    let mut windows = two_windows(dir.path());
    std::fs::write(file.path(), "version = 2\n").unwrap();
    for h in &mut windows {
        open_settings(h);
        assert!(h.app.settings_page.as_ref().unwrap().blocked);
    }
    windows[0].click_text("Gapless mode (default: off)");
    windows[0].frames(2, vec![]);
    windows[1].frames(1, vec![]);
    windows[1].click_text("Replace it with these settings");
    for h in &mut windows {
        h.frames(2, vec![]);
        let page = h.app.settings_page.as_ref().unwrap();
        assert!(!page.blocked, "still blocked");
        assert!(page.error.is_none(), "{:?}", page.error);
        assert!(h.app.settings.new_documents.gapless);
    }
    assert!(file.load().unwrap().new_documents.gapless);
}

#[test]
fn coming_back_after_a_failed_save_then_a_good_one_rereads_again() {
    let dir = tempfile::TempDir::new().unwrap();
    let blocker = dir.path().join("blocker");
    std::fs::write(&blocker, "").unwrap();
    let mut h = settings_in(&blocker.join("noido"));
    open_settings(&mut h);
    h.click_text("Dual page (default: off)");
    h.frames(2, vec![]);
    // The way is clear again: the next change saves.
    std::fs::remove_file(&blocker).unwrap();
    h.click_text("Gapless mode (default: off)");
    h.frames(2, vec![]);
    assert!(h.app.settings_page.as_ref().unwrap().error.is_none());
    h.focus(false);
    save_paper_elsewhere(&blocker.join("noido"), noido_core::Paper::Sepia);
    h.focus(true);
    assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
}

#[test]
fn coming_back_keeps_show_notes_that_failed_to_save() {
    let dir = tempfile::TempDir::new().unwrap();
    save_paper_elsewhere(dir.path(), noido_core::Paper::White);
    let mut h = settings_in(dir.path());
    {
        let _read_only = ReadOnly::new(dir.path());
        h.press(egui::Key::N, Modifiers::SHIFT);
        h.frames(2, vec![]);
    }
    close_notice(&mut h);
    assert!(!h.app.settings.show_notes);
    let file = SettingsFile::at(dir.path());
    assert!(file.load().unwrap().show_notes, "the save did not fail");
    switch_away_and_back(&mut h);
    assert!(!h.app.settings.show_notes, "the unsaved change was undone");
    // Switched again, it is saved, and the file is reread as before.
    h.press(egui::Key::N, Modifiers::SHIFT);
    h.press(egui::Key::N, Modifiers::SHIFT);
    h.frames(2, vec![]);
    assert!(!file.load().unwrap().show_notes);
    h.focus(false);
    save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
    h.focus(true);
    assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
}

#[test]
fn switching_show_notes_saves_the_change_that_failed_to() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = failed_save_in(dir.path());
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    h.press(egui::Key::N, Modifiers::SHIFT);
    h.frames(2, vec![]);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert!(!saved.show_notes);
    assert!(saved.new_documents.dual, "still not saved");
    switch_away_and_back(&mut h);
    assert!(h.app.settings.new_documents.dual, "undone");
}

#[test]
fn switching_show_notes_after_a_failed_save_keeps_what_was_saved_elsewhere() {
    let dir = tempfile::TempDir::new().unwrap();
    let file = SettingsFile::at(dir.path());
    file.save(&Settings::default()).unwrap();
    let mut h = settings_in(dir.path());
    failed_show_notes(&mut h, dir.path());
    assert!(!h.app.settings.show_notes);
    h.focus(false);
    // Switched there too: this window's next switch is the newer choice,
    // also where it is back to what it was here before.
    let other = Settings {
        paper: noido_core::Paper::Sepia,
        show_notes: false,
        ..Settings::default()
    };
    file.save(&other).unwrap();
    h.focus(true);
    h.press(egui::Key::N, Modifiers::SHIFT);
    h.frames(2, vec![]);
    let both = Settings {
        show_notes: true,
        ..other
    };
    assert_eq!(file.load().unwrap(), both);
    assert_eq!(h.app.settings, both, "not shown here");
}

#[test]
fn a_change_on_the_open_settings_page_keeps_what_was_saved_elsewhere() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = failed_save_in(dir.path());
    let file = SettingsFile::at(dir.path());
    // Dual page is on there too, and is switched off again here.
    let mut other = file.load().unwrap();
    other.paper = noido_core::Paper::Sepia;
    other.new_documents.dual = true;
    file.save(&other).unwrap();
    h.click_text("Dual page (default: off)");
    h.frames(2, vec![]);
    other.new_documents.dual = false;
    assert_eq!(file.load().unwrap(), other);
    assert_eq!(h.app.settings, other, "not shown here");
    assert!(h.app.settings_page.as_ref().unwrap().error.is_none());
}

#[test]
fn a_change_is_not_saved_over_a_newer_file_that_came_with_the_page_open() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("settings.toml");
    let mut h = settings_in(dir.path());
    open_settings(&mut h);
    std::fs::write(&path, "version = 2\n").unwrap();
    h.click_text("Gapless mode (default: off)");
    h.frames(2, vec![]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "version = 2\n");
    assert!(h.app.settings.new_documents.gapless, "kept for this run");
    let page = h.app.settings_page.as_ref().unwrap();
    assert!(page.blocked);
    let error = page.error.as_deref().unwrap_or_default();
    assert!(error.contains("version 2"), "{error}");
    h.click_text("Replace it with these settings");
    h.frames(2, vec![]);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert!(saved.new_documents.gapless);
}

/// The page doesn't show it, so it opens on the rest of the file.
#[test]
fn opening_settings_keeps_show_notes_that_failed_to_save() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = failed_save_in(dir.path());
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    failed_show_notes(&mut h, dir.path());
    save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
    open_settings(&mut h);
    assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
    assert!(!h.app.settings.new_documents.dual, "not reread");
    assert!(!h.app.settings.show_notes, "the unsaved change was undone");
    switch_away_and_back(&mut h);
    assert!(!h.app.settings.show_notes, "undone on coming back");
    // It goes along with the page's next change.
    h.click_text("Gapless mode (default: off)");
    h.frames(2, vec![]);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert_eq!(saved, h.app.settings);
    assert!(!saved.show_notes, "still not saved");
    assert!(saved.new_documents.gapless);
    assert!(!h.app.choices.feed().has_unsaved());
}

#[test]
fn a_focus_lost_and_regained_between_passes_rereads() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = settings_in(dir.path());
    save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
    // eframe merges the input of frames not run: the flag says
    // focused throughout, the events say otherwise.
    h.frames(
        1,
        vec![Event::WindowFocused(false), Event::WindowFocused(true)],
    );
    h.frames(1, vec![]);
    assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
}

#[test]
fn a_newer_settings_file_says_so_and_is_not_saved_over() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("settings.toml");
    let newer = "version = 2\n[new_documents]\ndual = true\n";
    std::fs::write(&path, newer).unwrap();
    let mut h = settings_in(dir.path());
    open_settings(&mut h);
    let error = h.app.settings_page.as_ref().unwrap().error.clone();
    assert!(
        error.as_deref().is_some_and(|e| e.contains("version 2")),
        "{error:?}"
    );
    assert!(
        !h.app.settings.new_documents.dual,
        "the newer file's values were used"
    );
    h.click_text("Gapless mode (default: off)");
    h.frames(2, vec![]);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        newer,
        "a newer file was saved over"
    );
    assert!(
        h.app.settings.new_documents.gapless,
        "the change was not kept for this run"
    );
    assert!(
        h.app.settings_page.as_ref().unwrap().error.is_some(),
        "the notice went away"
    );
}

#[test]
fn replacing_a_newer_settings_file_saves_these_settings() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(&path, "version = 2\n[new_documents]\ndual = true\n").unwrap();
    let mut h = settings_in(dir.path());
    open_settings(&mut h);
    h.click_text("Gapless mode (default: off)");
    h.frames(2, vec![]);
    h.click_text("Replace it with these settings");
    h.frames(2, vec![]);
    let saved = SettingsFile::at(dir.path())
        .load()
        .expect("still another version's");
    assert!(
        saved.new_documents.gapless,
        "the page's settings were not written"
    );
    assert!(
        !saved.new_documents.dual,
        "the newer file's values came along"
    );
    let page = h.app.settings_page.as_ref().unwrap();
    assert!(!page.blocked, "still blocked");
    assert!(page.error.is_none(), "{:?}", page.error);
    h.click_text("Continuous (default: on)");
    h.frames(2, vec![]);
    assert!(
        !SettingsFile::at(dir.path())
            .load()
            .unwrap()
            .new_documents
            .continuous,
        "the file does not save after replacing it"
    );
}

#[test]
fn a_failed_replace_says_so_and_stays_blocked() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(&path, "version = 2\n").unwrap();
    let mut h = settings_in(dir.path());
    open_settings(&mut h);
    // The file can't be written now.
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    h.click_text("Replace it with these settings");
    h.frames(2, vec![]);
    let page = h.app.settings_page.as_ref().unwrap();
    assert!(page.blocked, "the page unblocked without saving");
    let error = page.error.clone().unwrap_or_default();
    assert!(error.starts_with("Couldn't save settings"), "{error:?}");
    assert!(
        h.text_rect("Replace it with these settings").is_some(),
        "no way to try again"
    );
    // Once the path can be written again, the same button retries.
    std::fs::remove_dir(&path).unwrap();
    h.click_text("Replace it with these settings");
    h.frames(2, vec![]);
    assert!(
        SettingsFile::at(dir.path()).load().is_ok(),
        "the retry did not save"
    );
    let page = h.app.settings_page.as_ref().unwrap();
    assert!(!page.blocked, "still blocked after the retry");
    assert!(page.error.is_none(), "{:?}", page.error);
}

#[test]
fn a_mended_file_no_longer_blocks() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(&path, "version = 2\n").unwrap();
    let mut h = settings_in(dir.path());
    open_settings(&mut h);
    assert!(h.app.settings_page.as_ref().unwrap().blocked);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    std::fs::write(&path, "version = 1\n").unwrap();
    open_settings(&mut h);
    assert!(!h.app.settings_page.as_ref().unwrap().blocked);
    h.click_text("Gapless mode (default: off)");
    h.frames(2, vec![]);
    assert!(
        SettingsFile::at(dir.path())
            .load()
            .unwrap()
            .new_documents
            .gapless,
        "the page did not save after the file was mended"
    );
}

/// Settings files that can't be used, though they are no other
/// version's: a slip in the text, and bytes that are no text.
const DAMAGED: [&[u8]; 2] = [b"paper = \"sepia\"\ndual [", b"paper = \"\xff\"\n"];

#[test]
fn a_damaged_settings_file_says_so_and_is_not_saved_over() {
    for damaged in DAMAGED {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, damaged).unwrap();
        let mut h = settings_in(dir.path());
        assert_eq!(h.app.settings, Settings::default());
        open_settings(&mut h);
        let error = h.app.settings_page.as_ref().unwrap().error.clone();
        let error = error.expect("the page says nothing");
        assert!(error.contains("settings.toml"), "{error}");
        h.click_text("Gapless mode (default: off)");
        h.frames(2, vec![]);
        assert_eq!(std::fs::read(&path).unwrap(), damaged, "saved over");
        assert!(h.app.settings.new_documents.gapless, "not kept");
        assert!(h.app.settings_page.as_ref().unwrap().error.is_some());
        h.click_text("Replace it with these settings");
        h.frames(2, vec![]);
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert_eq!(saved, h.app.settings);
        assert!(saved.new_documents.gapless);
        assert!(h.app.settings_page.as_ref().unwrap().error.is_none());
    }
}

#[test]
fn a_corrected_settings_file_gets_the_changes_made_meanwhile() {
    type Step = fn(&mut Harness);
    let read_again: [(&str, Step); 2] = [
        ("coming back", switch_away_and_back),
        ("the page", open_settings),
    ];
    for (name, step) in read_again {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, DAMAGED[0]).unwrap();
        let mut h = settings_in(dir.path());
        open_settings(&mut h);
        h.click_text("Gapless mode (default: off)");
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        let corrected = "paper = \"sepia\" # mine\nnew_documents.dual = true\n";
        std::fs::write(&path, corrected).unwrap();
        step(&mut h);
        h.frames(2, vec![]);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# mine"), "{name}: {text}");
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert!(saved.new_documents.gapless, "{name}: not saved");
        assert!(saved.new_documents.dual, "{name}: undone");
        assert_eq!(saved.paper, noido_core::Paper::Sepia, "{name}");
        assert_eq!(h.app.settings, saved, "{name}");
        assert!(!h.app.choices.feed().has_unsaved(), "{name}");
    }
}

/// There is no page open to say it.
#[test]
fn show_notes_switched_with_a_damaged_file_says_once_that_it_is_not_saved() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(&path, DAMAGED[0]).unwrap();
    let mut h = settings_in(dir.path());
    h.press(egui::Key::N, Modifiers::SHIFT);
    h.frames(2, vec![]);
    assert!(!h.app.settings.show_notes, "not switched");
    assert_eq!(std::fs::read(&path).unwrap(), DAMAGED[0]);
    let said = h.texts().join("\n");
    assert!(said.contains("Couldn't save settings"), "{said}");
    close_notice(&mut h);
    h.press(egui::Key::N, Modifiers::SHIFT);
    h.frames(2, vec![]);
    assert!(h.app.settings.show_notes, "not switched back");
    assert!(h.app.notice.is_none(), "said each time");
    // Saved in between, it is news again.
    std::fs::write(&path, "").unwrap();
    h.press(egui::Key::N, Modifiers::SHIFT);
    h.frames(2, vec![]);
    assert!(!SettingsFile::at(dir.path()).load().unwrap().show_notes);
    std::fs::write(&path, DAMAGED[0]).unwrap();
    h.press(egui::Key::N, Modifiers::SHIFT);
    h.frames(2, vec![]);
    assert!(h.app.notice.is_some(), "not said");
}

/// A failure that was cured, by whatever, is over: the next is news.
#[test]
fn show_notes_that_fails_to_save_again_after_a_cure_is_said_again() {
    type Step = fn(&mut Harness, &std::path::Path);
    let repaired: Step = |h, path| {
        std::fs::write(path, "").unwrap();
        switch_away_and_back(h);
    };
    let replaced: Step = |h, _| {
        open_settings(h);
        h.click_text("Replace it with these settings");
        h.frames(2, vec![]);
        h.press(egui::Key::Escape, Modifiers::NONE);
    };
    let mut silent = Vec::new();
    for (name, cure) in [("repaired", repaired), ("replaced", replaced)] {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, DAMAGED[0]).unwrap();
        let mut h = settings_in(dir.path());
        h.press(egui::Key::N, Modifiers::SHIFT);
        h.frames(2, vec![]);
        close_notice(&mut h);
        cure(&mut h, &path);
        h.frames(2, vec![]);
        assert_eq!(h.app.choices.feed().trouble(), None, "{name}");
        std::fs::write(&path, DAMAGED[0]).unwrap();
        h.press(egui::Key::N, Modifiers::SHIFT);
        h.frames(2, vec![]);
        if h.app.notice.is_none() {
            silent.push(name);
        }
    }
    assert!(silent.is_empty(), "not said once {silent:?}");
}

#[test]
fn show_notes_that_fails_to_save_again_after_another_save_is_said_again() {
    let dir = tempfile::TempDir::new().unwrap();
    SettingsFile::at(dir.path())
        .save(&Settings::default())
        .unwrap();
    let mut h = settings_in(dir.path());
    failed_show_notes(&mut h, dir.path());
    open_settings(&mut h);
    h.click_text("Gapless mode (default: off)");
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(h.app.choices.feed().error(), None);
    failed_show_notes(&mut h, dir.path());
}
