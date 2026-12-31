use noido_session::SAVE_DELAY;

use super::*;

#[test]
fn restored_state_shows_saved_page() {
    let dir = tempfile::TempDir::new().unwrap();
    let state = ViewState {
        zoom: noido_core::ZoomMode::FitWidth,
        scale: 1.0,
        continuous: true,
        dual: false,
        odd_left: true,
        gapless: false,
        centre: noido_core::DocPoint {
            page: 6,
            x: 306.0,
            y: 400.0,
        },
    };
    let restored = DocState {
        preset: None,
        frame: None,
        view: state,
        sidebar: SidebarState::default(),
        history: History::default(),
        annotations: Vec::new(),
        pins: Pins::default(),
        pagelet: None,
        anchor: None,
        transforms: noido_core::PageTransforms::default(),
    };
    let h = Harness::build(|app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(restored))
    });
    assert_eq!(h.centre().page, 6);
}

#[test]
fn new_document_opens_with_settings() {
    let settings = with_new_documents(noido_core::Defaults {
        continuous: false,
        dual: true,
        ..Default::default()
    });
    let h = Harness::build(|app| app.with_settings(only(settings)));
    assert!(!h.app.view.continuous());
    assert!(h.app.view.dual());
    assert_eq!(h.app.view.current_spread(), Some(0));
}

#[test]
fn new_document_opens_with_sidebar_setting() {
    let settings = with_new_documents(noido_core::Defaults {
        sidebar: true,
        ..Default::default()
    });
    let h = Harness::build(|app| app.with_settings(only(settings)));
    assert!(h.app.sidebar.open);
}

#[test]
fn saved_sidebar_beats_settings() {
    let dir = tempfile::TempDir::new().unwrap();
    let settings = with_new_documents(noido_core::Defaults {
        sidebar: true,
        ..Default::default()
    });
    let restored = DocState {
        preset: None,
        frame: None,
        view: ViewState {
            zoom: noido_core::ZoomMode::FitWidth,
            scale: 1.0,
            continuous: true,
            dual: false,
            odd_left: true,
            gapless: false,
            centre: noido_core::DocPoint {
                page: 0,
                x: 306.0,
                y: 400.0,
            },
        },
        sidebar: SidebarState::default(),
        history: History::default(),
        annotations: Vec::new(),
        pins: Pins::default(),
        pagelet: None,
        anchor: None,
        transforms: noido_core::PageTransforms::default(),
    };
    let h = Harness::build(|app| {
        app.with_settings(only(settings)).with_persistence(
            Store::at(dir.path()),
            test_slot(dir.path()),
            Some(restored),
        )
    });
    assert!(!h.app.sidebar.open);
}

#[test]
fn fixed_zoom_setting_opens_at_that_scale() {
    let settings = with_new_documents(noido_core::Defaults {
        zoom: noido_core::StartZoom::Fixed,
        zoom_percent: 150,
        ..Default::default()
    });
    let h = Harness::build(|app| app.with_settings(only(settings)));
    assert_eq!(h.app.view.scale(), 1.5);
    assert_eq!(h.app.view.offset().1, 0.0);
}

#[test]
fn saved_state_beats_settings() {
    let dir = tempfile::TempDir::new().unwrap();
    let settings = with_new_documents(noido_core::Defaults {
        zoom: noido_core::StartZoom::Fixed,
        zoom_percent: 150,
        continuous: false,
        dual: true,
        odd_left: false,
        gapless: false,
        sidebar: true,
    });
    let restored = DocState {
        preset: None,
        frame: None,
        view: ViewState {
            zoom: noido_core::ZoomMode::FitWidth,
            scale: 1.0,
            continuous: true,
            dual: false,
            odd_left: true,
            gapless: false,
            centre: noido_core::DocPoint {
                page: 2,
                x: 306.0,
                y: 400.0,
            },
        },
        sidebar: SidebarState::default(),
        history: History::default(),
        annotations: Vec::new(),
        pins: Pins::default(),
        pagelet: None,
        anchor: None,
        transforms: noido_core::PageTransforms::default(),
    };
    let h = Harness::build(|app| {
        app.with_settings(only(settings)).with_persistence(
            Store::at(dir.path()),
            test_slot(dir.path()),
            Some(restored),
        )
    });
    let view = &h.app.view;
    assert_eq!(view.mode(), noido_core::ZoomMode::FitWidth);
    assert!(view.continuous() && !view.dual() && view.odd_left());
    assert_eq!(h.centre().page, 2);
}

#[test]
fn saves_after_idle_delay() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h =
        Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.frames(60, vec![]);
    assert_eq!(store.load(test_key()).1, None, "saved before the delay");

    h.frames(90, vec![]);
    assert_eq!(
        store.load(test_key()).1.map(|state| state.view),
        h.app.view.state()
    );

    let file = dir.path().join("docs").join(test_key().file_name());
    std::fs::remove_file(&file).unwrap();
    h.frames(180, vec![]);
    store.flush();
    assert!(!file.exists(), "unchanged state was saved again");
}

#[test]
fn a_save_that_failed_is_tried_again() {
    let dir = tempfile::TempDir::new().unwrap();
    // A file where the store's `docs` directory belongs, so the first
    // save cannot be made.
    let blocked = dir.path().join("docs");
    fs::write(&blocked, "not a directory").unwrap();
    let store = Store::at(dir.path());
    let mut h =
        Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.frames(180, vec![]);
    // The write is tried on the store's thread.
    store.flush();
    let file = dir.path().join("docs").join(test_key().file_name());
    assert!(!file.exists(), "saved where no directory can be made");
    // With the way cleared, the save it gave up on is made on the next
    // try, without the reader having to move again.
    fs::remove_file(&blocked).unwrap();
    h.frames(180, vec![]);
    assert_eq!(
        store.load(test_key()).1.map(|state| state.view),
        h.app.view.state()
    );
}

#[test]
fn a_failed_save_reports_a_wait_so_the_app_wakes() {
    let dir = tempfile::TempDir::new().unwrap();
    let blocked = dir.path().join("docs");
    fs::write(&blocked, "not a directory").unwrap();
    let mut h = Harness::build(|app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), None)
    });
    h.frames(2, vec![]);
    let state = h.app.doc_state().expect("no state to save");
    let mut persistence = h.app.persistence.take().expect("no persistence");
    let store = persistence.store.clone();
    // The clock starts, and the save is tried when the delay is up.
    assert!(
        persistence
            .update(state.clone(), 0.0)
            .is_some_and(|left| left > 0.0)
    );
    // The write is queued, and a wait is reported, so the app wakes to
    // hear how it went rather than sleeping until the reader touches
    // something.
    assert_eq!(persistence.update(state.clone(), 100.0), Some(SAVE_DELAY));
    store.flush();
    // It failed: the clock starts again from this frame, so the next one
    // waits the whole delay rather than trying the save at once.
    assert_eq!(
        persistence.update(state.clone(), 100.0 + 1.0 / 60.0),
        Some(SAVE_DELAY)
    );
    // And the frame after that waits a frame less: the save is not tried
    // on every frame.
    let left = persistence
        .update(state, 100.0 + 2.0 / 60.0)
        .expect("no wait reported");
    assert!(left > 0.0 && left < SAVE_DELAY, "left {left}");
}

#[test]
fn save_now_tries_again_a_save_that_failed() {
    let dir = tempfile::TempDir::new().unwrap();
    let blocked = dir.path().join("docs");
    fs::write(&blocked, "not a directory").unwrap();
    let store = Store::at(dir.path());
    let mut h =
        Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
    h.frames(2, vec![]);
    let state = h.app.doc_state().expect("no state to save");
    let persistence = h.app.persistence.as_mut().expect("no persistence");
    let _ = persistence.update(state.clone(), 0.0);
    let _ = persistence.update(state, 100.0);
    // The write fails before any frame hears of it; the window then
    // closes or the app quits.
    store.flush();
    fs::remove_file(&blocked).unwrap();
    h.app.save_now();
    store.flush();
    assert_eq!(
        store.load(test_key()).1.map(|state| state.view),
        h.app.view.state()
    );
}

/// An app that can't save: a file is where the store's `docs` directory
/// belongs, the path given.
fn unsaveable(dir: &tempfile::TempDir) -> (Harness, Store, std::path::PathBuf) {
    let blocked = dir.path().join("docs");
    fs::write(&blocked, "not a directory").unwrap();
    let store = Store::at(dir.path());
    let h = Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
    (h, store, blocked)
}

/// A pipe is where the document's file belongs: the write waits for
/// somebody at its other end. No save has failed before, which would
/// have a reason of its own.
#[cfg(unix)]
#[test]
fn a_save_that_hangs_says_that_the_disk_does_not_answer() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let slot = test_slot(dir.path());
    let pipe = store.state_path(&slot);
    // Before the pipe is there: it looks for the last window's size.
    let mut app = blank_app().with_persistence(store.clone(), slot, None);
    pin_first_page(&mut app);
    fs::create_dir_all(pipe.parent().unwrap()).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let unsaved = app.save_again(Duration::ZERO);
    // Before the test can fail: a write that hangs would hold it up.
    let_go(&pipe);
    store.flush();
    let unsaved = unsaved.expect("said to be saved");
    assert_eq!(unsaved.why, "the disk does not answer");
    assert!(unsaved.lost, "the pin");
    assert!(app.save_again(Duration::ZERO).is_none(), "it has landed");
}

#[test]
fn a_save_that_fails_twice_says_why() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, store, blocked) = unsaveable(&dir);
    h.app.name = "a.pdf".to_owned();
    let unsaved = h.app.save_or_why(None).expect("said to be saved");
    assert_eq!(unsaved.name, "a.pdf");
    assert_eq!(Some(unsaved.why), {
        let persistence = h.app.persistence.as_ref().unwrap();
        store.save_error(&persistence.slot)
    });
    // The usual tries go on.
    assert!(!store.state_path(&test_slot(dir.path())).exists());
    fs::remove_file(&blocked).unwrap();
    h.frames(180, vec![]);
    store.flush();
    assert!(store.load(test_key()).1.is_some(), "not tried again");
    assert_eq!(h.app.save_or_why(None), None);
}

/// Only what the reader put on the document is worth a question: the
/// place is not.
#[test]
fn a_failed_save_says_whether_the_readers_work_is_lost() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, store, blocked) = unsaveable(&dir);
    let lost = |h: &mut Harness| h.app.save_or_why(None).expect("said to be saved").lost;
    assert!(!lost(&mut h), "nothing but the place");
    pin_first_page(&mut h.app);
    assert!(lost(&mut h), "a pin");
    unpin_first_page(&mut h.app);
    assert!(!lost(&mut h), "the pin was taken off again");
    h.app.set_rotation(0, noido_core::Rotation::R90);
    h.frames(2, vec![]);
    assert!(lost(&mut h), "a turned page");
    // On disk, only what changes after that can be lost.
    fs::remove_file(&blocked).unwrap();
    assert_eq!(h.app.save_or_why(None), None);
    fs::remove_dir_all(&blocked).unwrap();
    fs::write(&blocked, "not a directory").unwrap();
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(!lost(&mut h), "the turn is on disk");
    h.app.set_rotation(0, noido_core::Rotation::R0);
    h.frames(2, vec![]);
    assert!(lost(&mut h), "turned back");
    store.flush();
}

/// What was in the way of the first try is gone at the second: here
/// the write itself, as it can't tell anyone before it has failed.
#[test]
fn a_save_that_lands_the_second_time_is_saved() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, store, blocked) = unsaveable(&dir);
    let slot = &mut h.app.persistence.as_mut().unwrap().slot;
    let clears = Arc::new(move || {
        let _ = fs::remove_file(&blocked);
    });
    store.wake_on_failure(slot, clears);
    assert_eq!(h.app.save_or_why(None), None);
    assert_eq!(
        store.load(test_key()).1.map(|state| state.view),
        h.app.view.state()
    );
}

#[test]
fn the_question_says_what_is_lost_and_why() {
    let mut h = Harness::new();
    asked(&mut h, crate::leave::Leaving::App);
    for text in [
        "Quit anyway?",
        "The latest changes to “a.pdf” couldn't be saved: the disk is full.",
        "They are lost if noido quits now.",
        "Cancel",
        "Quit anyway",
    ] {
        assert!(h.text_rect(text).is_some(), "{text}: {:?}", h.texts());
    }
    asked(&mut h, crate::leave::Leaving::Window);
    assert!(h.text_rect("Close anyway?").is_some());
    assert!(h.text_rect("Quit anyway?").is_none(), "two questions");
}

#[test]
fn the_question_goes_ahead_only_by_its_button() {
    type Answer = fn(&mut Harness);
    let answers: [(&str, Answer, usize); 6] = [
        ("Quit anyway", |h| h.click_text("Quit anyway"), 1),
        ("Cancel", |h| h.click_text("Cancel"), 0),
        ("Esc", |h| h.press(egui::Key::Escape, Modifiers::NONE), 0),
        // The focus is on Cancel.
        ("Enter", |h| h.press(egui::Key::Enter, Modifiers::NONE), 0),
        ("Space", |h| h.press(egui::Key::Space, Modifiers::NONE), 0),
        ("beside it", |h| h.click(pos2(5.0, h.size.y / 2.0)), 0),
    ];
    for (name, answer, went) in answers {
        let mut h = Harness::new();
        let gone = asked(&mut h, crate::leave::Leaving::App);
        answer(&mut h);
        h.frames(2, vec![]);
        assert_eq!(times(&gone), went, "{name}");
        assert!(h.app.question.is_none(), "{name}: still asked");
        assert!(h.text_rect("Quit anyway?").is_none(), "{name}: still shown");
    }
}

#[test]
fn tab_and_enter_reach_the_other_button() {
    let mut h = Harness::new();
    let gone = asked(&mut h, crate::leave::Leaving::App);
    h.press(egui::Key::Tab, Modifiers::NONE);
    h.frames(1, vec![]);
    h.press(egui::Key::Enter, Modifiers::NONE);
    h.frames(1, vec![]);
    assert_eq!(times(&gone), 1);
}

#[test]
fn the_document_takes_no_keys_behind_the_question() {
    let mut h = Harness::new();
    asked(&mut h, crate::leave::Leaving::App);
    let before = h.app.view.state();
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.press(egui::Key::F9, Modifiers::NONE);
    // As from the native menu, whose keys come past the window.
    h.app.queue(Action::OpenSettings);
    h.frames(2, vec![]);
    assert_eq!(h.app.view.state(), before);
    assert!(!h.app.sidebar.open);
    assert!(h.app.settings_page.is_none());
    // Quit asks again, or quits.
    press_quit(&mut h);
    assert!(h.commands.contains(&egui::ViewportCommand::Close));
}

#[test]
fn esc_answers_the_question_and_leaves_the_page_under_it() {
    let mut h = Harness::new();
    open_settings(&mut h);
    let gone = asked(&mut h, crate::leave::Leaving::App);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.question.is_none());
    assert!(h.app.settings_page.is_some(), "closed along with it");
    assert_eq!(times(&gone), 0);
}

/// The text of a note being written has the keys until then.
#[test]
fn the_question_takes_the_keys_from_a_text_field() {
    let mut h = searching(&TextEngine::new(&[&["the cat"]]));
    h.press(egui::Key::F, Modifiers::COMMAND);
    h.frames(2, vec![]);
    assert!(h.ctx.text_edit_focused(), "no field has the keys");
    let gone = asked(&mut h, crate::leave::Leaving::App);
    h.frames(1, vec![Event::Text("x".to_owned())]);
    assert!(!h.texts().iter().any(|t| t == "x"), "typed in the field");
    h.press(egui::Key::Enter, Modifiers::NONE);
    h.frames(1, vec![]);
    assert!(h.app.question.is_none(), "Enter didn't reach Cancel");
    assert_eq!(times(&gone), 0);
}

/// Says that a picked document couldn't be opened, as the picker's
/// thread does.
fn unopened(h: &mut Harness, why: &str) {
    let slot = h.app.unopened.clone();
    let told = why.to_owned();
    h.app.open = Arc::new(move |_, _| *slot.lock().unwrap() = Some(told.clone()));
    h.app.pick = Box::new(|_, _, on_picked| on_picked(Path::new("/books/x.pdf")));
    h.press(egui::Key::O, Modifiers::COMMAND);
    h.frames(3, vec![]);
}

#[test]
fn a_document_noido_cannot_be_started_for_is_said_over_the_window() {
    type Answer = fn(&mut Harness);
    let answers: [(&str, Answer); 3] = [
        ("Close", |h| h.click_text("Close")),
        ("Esc", |h| h.press(egui::Key::Escape, Modifiers::NONE)),
        // The focus is on Close.
        ("Enter", |h| h.press(egui::Key::Enter, Modifiers::NONE)),
    ];
    let why = "/books/x.pdf: cannot start noido: no such file";
    for (name, answer) in answers {
        let mut h = Harness::new();
        unopened(&mut h, why);
        for text in [crate::failure::HEADING, why] {
            assert!(h.text_rect(text).is_some(), "{text}: {:?}", h.texts());
        }
        // The document takes no keys behind it.
        let before = h.app.view.state();
        h.press(egui::Key::PageDown, Modifiers::NONE);
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(h.app.view.state(), before);
        assert!(!h.app.sidebar.open);
        answer(&mut h);
        h.frames(2, vec![]);
        assert!(h.text_rect(why).is_none(), "{name}: still shown");
        assert!(!h.app.page_open(), "{name}: keys still held back");
        assert!(!h.commands.contains(&egui::ViewportCommand::Close));
    }
}

/// The picker answers on a thread of its own, long after the frame that
/// asked.
#[test]
fn a_picked_document_wakes_the_window() {
    let mut h = Harness::new();
    let picked: Arc<Mutex<Option<open::OnPicked>>> = Arc::default();
    let into = picked.clone();
    h.app.open = Arc::new(|_, _| {});
    h.app.pick = Box::new(move |_, _, on_picked| {
        *into.lock().unwrap() = Some(on_picked);
    });
    h.press(egui::Key::O, Modifiers::COMMAND);
    for _ in 0..100 {
        if !h.ctx.has_requested_repaint() {
            break;
        }
        h.frames(1, vec![]);
    }
    assert!(!h.ctx.has_requested_repaint(), "it never rests");
    let on_picked = picked.lock().unwrap().take().unwrap();
    on_picked(Path::new("/books/x.pdf"));
    assert!(h.ctx.has_requested_repaint(), "not woken");
}

#[test]
fn a_landed_save_stops_the_waits() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = Harness::build(|app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), None)
    });
    h.frames(2, vec![]);
    let state = h.app.doc_state().expect("no state to save");
    let mut persistence = h.app.persistence.take().expect("no persistence");
    let store = persistence.store.clone();
    let _ = persistence.update(state.clone(), 0.0);
    assert_eq!(persistence.update(state.clone(), 100.0), Some(SAVE_DELAY));
    store.flush();
    // Written: nothing is left to wake for.
    assert_eq!(persistence.update(state, 100.0 + 1.0 / 60.0), None);
}
