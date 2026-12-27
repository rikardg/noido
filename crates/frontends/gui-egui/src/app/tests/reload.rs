use super::*;

#[test]
fn a_highlight_on_a_page_that_cannot_be_read_stays_shown_in_text_that_reflows() {
    let bytes = markdown_bytes(PARAGRAPHS);
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = quoted_in(&bytes, &["lazy dog"], dir.path());
    let before = h.app.annotations.items().to_vec();
    h.reload(Arc::new(UnreadableEngine), recompiled_key());
    h.until(|h| h.app.anchoring.sent.is_none());
    assert_eq!(h.app.annotations.items(), before);
    assert!(edited_on_disk(&mut h, &dir), "taken for checked");
}

#[test]
fn text_that_reflows_restores_through_its_anchor_and_saves_one() {
    let dir = tempfile::TempDir::new().unwrap();
    let h = Harness::build_with(Arc::new(FlowEngine), |app| {
        app.with_persistence(
            Store::at(dir.path()),
            test_slot(dir.path()),
            Some(flow_state_past_the_end()),
        )
    });
    let here = noido_engine::Location { part: 0, char: 500 };
    assert_eq!(
        h.app.view.first_in_view(&h.app.locations).map(|(at, _)| at),
        Some(here)
    );
    assert_eq!(
        h.app.doc_state().unwrap().anchor,
        Some(noido_core::ViewAnchor {
            at: here,
            layout: None
        })
    );
}

fn keyed_flow_app(key: &'static str, chars: usize) -> (tempfile::TempDir, Harness) {
    let dir = tempfile::TempDir::new().unwrap();
    let h = Harness::build_with(Arc::new(KeyedFlowEngine { key, chars }), |app| {
        app.with_persistence(
            Store::at(dir.path()),
            test_slot(dir.path()),
            Some(keyed_flow_state()),
        )
    });
    (dir, h)
}

#[test]
fn text_that_reflows_restores_by_anchor_under_a_new_layout_key() {
    let (_dir, h) = keyed_flow_app("paper-b", 50);
    // Character 230 is on page 4 at 50 characters a page.
    assert_eq!(h.app.view.centre_page(), Some(4));
    assert_eq!(
        h.app.doc_state().unwrap().anchor.map(|a| a.layout),
        Some(Some("paper-b".to_owned()))
    );
}

#[test]
fn text_that_reflows_restores_by_place_under_the_same_layout_key() {
    let (_dir, h) = keyed_flow_app("paper-a", 100);
    assert_eq!(h.app.view.centre_page(), Some(7));
}

/// The place a view of `key`'s layout, `chars` characters a page,
/// comes to when opened in a window with a size at `state`.
fn keyed_flow_place(key: &'static str, chars: usize, state: DocState) -> ViewState {
    let dir = tempfile::TempDir::new().unwrap();
    let h = Harness::build_with(Arc::new(KeyedFlowEngine { key, chars }), |app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(state))
    });
    h.app.view.state().unwrap()
}

#[test]
fn a_place_waiting_for_a_window_size_is_saved_as_it_is() {
    // Saved under another layout key, the place waits to put the
    // anchor's line at the top: saved as the centre, that line came
    // back half a screen off. Under the same key it waits to centre
    // the saved point, which was saved right before too: that pass
    // only guards it.
    for (key, chars) in [("paper-b", 50), ("paper-a", 100)] {
        let dir = tempfile::TempDir::new().unwrap();
        let unshown = Harness::build_unshown(Arc::new(KeyedFlowEngine { key, chars }), |app| {
            app.with_persistence(
                Store::at(dir.path()),
                test_slot(dir.path()),
                Some(keyed_flow_state()),
            )
        });
        assert_eq!(unshown.app.view.viewport_size(), (0.0, 0.0));
        let saved = unshown.app.doc_state().unwrap();
        assert_eq!(
            keyed_flow_place(key, chars, saved),
            keyed_flow_place(key, chars, keyed_flow_state()),
            "under {key}"
        );
    }
}

#[test]
fn a_reload_before_the_window_has_a_size_keeps_the_waiting_place() {
    // Into the same layout, and into another one where the anchor's
    // line (character 230) is on page 9.
    for (key, chars, page) in [("paper-b", 50, 4), ("paper-c", 25, 9)] {
        let dir = tempfile::TempDir::new().unwrap();
        let opened = Arc::new(KeyedFlowEngine {
            key: "paper-b",
            chars: 50,
        });
        let mut h = Harness::build_unshown(opened, |app| {
            app.with_persistence(
                Store::at(dir.path()),
                test_slot(dir.path()),
                Some(keyed_flow_state()),
            )
        });
        // The reload comes in the first frame, before the view's size.
        h.reload(Arc::new(KeyedFlowEngine { key, chars }), recompiled_key());
        h.frames(3, vec![]);
        assert_eq!(
            h.app.view.state().unwrap(),
            keyed_flow_place(key, chars, keyed_flow_state()),
            "into {key}"
        );
        assert_eq!(h.app.view.centre_page(), Some(page), "into {key}");
    }
}

/// A version cut short, arriving before the window has a size, moves the
/// reader when the size comes. The whole one takes them back.
#[test]
fn a_cut_short_version_before_the_window_has_a_size_keeps_the_place() {
    for zoom in [noido_core::ZoomMode::FitWidth, noido_core::ZoomMode::Custom] {
        let dir = tempfile::TempDir::new().unwrap();
        let mut state = keyed_flow_state();
        state.anchor = None;
        state.view.zoom = zoom;
        state.view.centre.page = 7;
        let mut h = Harness::build_unshown(Arc::new(SizedEngine::letter(10)), |app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(state))
        });
        h.reload(Arc::new(SizedEngine::letter(3)), recompiled_key());
        h.frames(3, vec![]);
        assert_eq!(h.app.view.centre_page(), Some(2), "{zoom:?}");
        h.reload(Arc::new(SizedEngine::letter(10)), test_key());
        h.frames(3, vec![]);
        assert_eq!(h.app.view.centre_page(), Some(7), "{zoom:?}");
    }
}

#[test]
fn a_reload_in_a_window_with_a_size_keeps_the_centre_not_the_anchor() {
    let (_dir, mut h) = keyed_flow_app("paper-b", 50);
    let before = h.app.view.state().unwrap();
    // At 25 characters a page the anchor's line is on page 9.
    h.reload(
        Arc::new(KeyedFlowEngine {
            key: "paper-c",
            chars: 25,
        }),
        recompiled_key(),
    );
    assert_eq!(h.app.view.state().unwrap().centre, before.centre);
}

#[test]
fn the_window_keeps_the_documents_location_map() {
    let h = Harness::build_with(Arc::new(FlowEngine), |app| app);
    assert_eq!(h.app.locations, FlowDocument.locations());
    let pdf = Harness::new();
    assert!(!pdf.app.locations.reflows());
}

#[test]
fn pulling_past_the_top_does_not_overscroll() {
    let mut h = Harness::new();
    h.frames(5, vec![]);
    // The top of the first page as painted: the highest page-wide shape.
    let page_width = h.app.view.layout().page_rect(0).unwrap().width;
    let first_page_top = |h: &Harness| {
        h.shapes
            .iter()
            .map(|clipped| clipped.shape.visual_bounding_rect())
            .filter(|rect| (rect.width() - page_width).abs() < 1.0)
            .map(|rect| rect.min.y)
            .fold(f32::INFINITY, f32::min)
    };
    let resting = first_page_top(&h);
    assert!(resting.is_finite());

    let at = |y: f32| Event::PointerMoved(pos2(450.0, y));
    let button = |y: f32, pressed: bool| Event::PointerButton {
        pos: pos2(450.0, y),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frames(1, vec![at(300.0)]);
    h.frames(1, vec![button(300.0, true)]);
    for step in 1..=10 {
        h.frames(1, vec![at(300.0 + 20.0 * step as f32)]);
    }
    // Still holding the button: rubber-banding would show here.
    let pulled = first_page_top(&h);
    h.frames(1, vec![button(500.0, false)]);
    assert!(
        (pulled - resting).abs() < 0.5,
        "page top {resting} -> {pulled}"
    );
}

#[test]
fn reload_keeps_page_and_spot() {
    let mut h = Harness::new();
    go_to(&mut h, 6);
    let centre = h.centre();
    // A4 now: the spot is in page points, so it stays on the page.
    let a4 = Size {
        width: 595.0,
        height: 842.0,
    };
    h.reload(Arc::new(SizedEngine(12, a4)), recompiled_key());
    h.frames(3, vec![]);
    assert_eq!(h.app.view.layout().page_count(), 12);
    assert_eq!(h.app.view.layout().page_size(0), Some(a4));
    // Fit width centres the narrower page, so only the height on the
    // page is kept exactly.
    assert_eq!(h.centre().page, centre.page);
    assert!(
        (h.centre().y - centre.y).abs() < 0.5,
        "moved from {centre:?} to {:?}",
        h.centre()
    );
}

#[test]
fn reload_clamps_to_last_page() {
    let mut h = Harness::new();
    go_to(&mut h, 8);
    h.reload(Arc::new(SizedEngine::letter(4)), recompiled_key());
    h.frames(3, vec![]);
    assert_eq!(h.centre().page, 3);
}

#[test]
fn reload_keeps_modes_and_sidebar() {
    let mut h = Harness::new();
    h.press(egui::Key::D, Modifiers::NONE);
    h.press(egui::Key::C, Modifiers::NONE);
    h.press(egui::Key::Equals, Modifiers::COMMAND);
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(3, vec![]);
    let before = h.app.view.state().unwrap();
    h.reload(Arc::new(SizedEngine::letter(12)), recompiled_key());
    h.frames(3, vec![]);
    assert_eq!(h.app.view.layout().page_count(), 12);
    let after = h.app.view.state().unwrap();
    assert_eq!(after.zoom, before.zoom);
    assert_eq!(after.scale, before.scale);
    assert_eq!(after.continuous, before.continuous);
    assert_eq!(after.dual, before.dual);
    assert!(h.app.sidebar.open);
}

#[test]
fn reload_keeps_old_images_until_new_ones_arrive() {
    let mut h = Harness::new();
    h.until(|h| !images(h).is_empty());
    let before = images(&h);
    assert!(!before.is_empty(), "no page rendered");
    // Renders of the new version wait until the gate goes.
    let (gate, gated) = std::sync::mpsc::channel::<()>();
    let engine = GatedEngine(Arc::new(std::sync::Mutex::new(gated)));
    h.reload(Arc::new(engine), recompiled_key());
    assert_eq!(images(&h), before);
    drop(gate);
}

#[test]
fn reload_drops_images_past_new_count() {
    let mut h = Harness::new();
    go_to(&mut h, 8);
    h.until(|h| h.app.textures.keys().any(|&page| page >= 4));
    assert!(h.app.textures.keys().any(|&page| page >= 4));
    h.reload(Arc::new(SizedEngine::letter(4)), recompiled_key());
    assert!(
        h.app.textures.keys().all(|&page| page < 4),
        "textures: {:?}",
        h.app.textures.keys()
    );
}

#[test]
fn reload_saves_under_new_key() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h =
        Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
    h.frames(150, vec![]);
    let state_file = |key: DocKey| dir.path().join("docs").join(key.file_name());
    // Not loaded to see: that would open the document a second time, and
    // the entry would be that one's.
    store.flush();
    assert!(state_file(test_key()).exists(), "not saved before");
    let frame = h.app.window_frame();

    h.reload(Arc::new(SizedEngine::letter(12)), recompiled_key());
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.frames(150, vec![]);
    // The move and the save are made on the store's thread.
    store.flush();
    assert!(
        state_file(recompiled_key()).exists(),
        "not saved under the new key"
    );
    assert!(!state_file(test_key()).exists(), "old state left behind");
    let (_, saved) = store.load(recompiled_key());
    assert_eq!(saved.map(|state| state.view), h.app.view.state());
    assert_eq!(store.load(recompiled_key()).1.unwrap().frame, frame);
}

/// Another document with the same contents, opened later, has the entry:
/// it stays for that one, and this one is saved though nothing changed.
#[test]
fn reload_without_an_entry_to_move_saves_under_new_key() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h =
        Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
    h.frames(150, vec![]);
    let (other, restored) = store.load(test_key());
    assert!(restored.is_some(), "not saved before");

    h.reload(Arc::new(SizedEngine::letter(12)), recompiled_key());
    store.flush();
    h.frames(150, vec![]);
    store.flush();
    assert!(store.state_path(&other).exists(), "taken from the other");
    let file = format!("docs/{}", recompiled_key().file_name());
    assert!(
        dir.path().join(file).exists(),
        "not saved under the new key"
    );
}

#[test]
fn a_minimized_window_comes_forward_in_the_logic_pass_without_a_ui_pass() {
    let activation = crate::instance::Activation::default();
    let mut h = Harness::build(|app| app.with_activation(activation.clone()));
    h.frames(1, vec![]);
    activation.request(None);
    // While minimized, eframe runs only the logic pass.
    let ctx = h.ctx.clone();
    let output = ctx.run_logic(&RawInput::default(), |ctx| h.app.logic_pass(ctx));
    let commands = output
        .viewport_commands
        .get(&egui::ViewportId::ROOT)
        .cloned()
        .unwrap_or_default();
    assert!(commands.contains(&egui::ViewportCommand::Minimized(false)));
    assert!(commands.contains(&egui::ViewportCommand::Focus));
    assert!(activation.take().is_none(), "left set");
}

#[test]
fn activation_raises_window() {
    let activation = crate::instance::Activation::default();
    let mut h = Harness::build(|app| app.with_activation(activation.clone()));
    h.frames(1, vec![]);
    assert!(!h.commands.contains(&egui::ViewportCommand::Focus));
    activation.request(None);
    h.frames(1, vec![]);
    assert!(
        h.commands
            .contains(&egui::ViewportCommand::Minimized(false))
    );
    assert!(h.commands.contains(&egui::ViewportCommand::Focus));
    assert!(
        h.commands
            .contains(&egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational
            ))
    );
    assert!(activation.take().is_none(), "left set");
}

/// A version cut short mid-write must not cost the reader their place.
#[test]
fn reload_after_short_version_returns_to_place() {
    let mut h = Harness::new();
    go_to(&mut h, 8);
    let centre = h.centre();
    h.reload(Arc::new(SizedEngine::letter(4)), recompiled_key());
    h.frames(3, vec![]);
    assert_eq!(h.centre().page, 3);
    h.reload(Arc::new(SizedEngine::letter(10)), test_key());
    h.frames(3, vec![]);
    assert_eq!(h.centre().page, centre.page);
    assert!((h.centre().y - centre.y).abs() < 0.5, "{:?}", h.centre());
}

#[test]
fn moving_after_short_version_keeps_new_place() {
    let mut h = Harness::new();
    go_to(&mut h, 8);
    h.reload(Arc::new(SizedEngine::letter(4)), recompiled_key());
    h.press(egui::Key::PageUp, Modifiers::NONE);
    h.press(egui::Key::PageUp, Modifiers::NONE);
    h.frames(3, vec![]);
    let moved = h.centre().page;
    assert!(moved < 3);
    h.reload(Arc::new(SizedEngine::letter(10)), test_key());
    h.frames(3, vec![]);
    assert_eq!(h.centre().page, moved);
}

/// Where the reader comes to on ten pages after `while_short` ran on
/// the first four of them: they were on page 8 before.
fn page_after_short(h: &mut Harness, while_short: impl FnOnce(&mut Harness)) -> usize {
    go_to(h, 8);
    h.reload(Arc::new(SizedEngine::letter(4)), recompiled_key());
    h.frames(3, vec![]);
    while_short(h);
    h.frames(3, vec![]);
    h.reload(Arc::new(SizedEngine::letter(10)), test_key());
    h.frames(3, vec![]);
    h.centre().page
}

/// A window of another size, a sidebar and full screen change the scale
/// of a page fitted to the width. The reader did not move.
#[test]
fn another_fit_scale_on_a_short_version_keeps_the_place() {
    type Change = fn(&mut Harness);
    let changes: [(&str, Change); 5] = [
        ("wider", |h| h.size.x += 400.0),
        // So tall that more than one page shows.
        ("taller", |h| h.size = vec2(500.0, 2400.0)),
        ("sidebar", |h| {
            let shown = h.app.sidebar.open;
            h.press(egui::Key::F9, Modifiers::NONE);
            assert_ne!(h.app.sidebar.open, shown);
        }),
        ("fullscreen", |h| h.fullscreen = true),
        ("a page turned", |h| {
            h.app.set_rotation(0, noido_core::Rotation::R90);
        }),
    ];
    for (name, change) in changes {
        let mut h = Harness::new();
        let page = page_after_short(&mut h, |h| {
            let scale = h.app.view.scale();
            change(h);
            h.frames(3, vec![]);
            // Off macOS only, full screen takes the margins away.
            if name != "fullscreen" || !cfg!(target_os = "macos") {
                assert_ne!(h.app.view.scale(), scale, "{name}: the same fit");
            }
        });
        assert_eq!(page, 8, "{name}");
    }
}

/// Off macOS, a new view starts with margins that full screen takes
/// away in the same frame.
#[test]
fn a_short_version_in_full_screen_keeps_the_place() {
    let mut h = Harness::new();
    h.fullscreen = true;
    h.frames(3, vec![]);
    assert_eq!(page_after_short(&mut h, |_| {}), 8);
}

#[test]
fn moving_on_a_short_version_counts_whatever_the_window_does() {
    let mut h = Harness::new();
    let page = page_after_short(&mut h, |h| {
        h.size.x += 400.0;
        h.frames(3, vec![]);
        for _ in 0..3 {
            h.press(egui::Key::PageUp, Modifiers::NONE);
        }
        h.frames(3, vec![]);
        assert_eq!(h.centre().page, 1);
        h.size.x -= 200.0;
    });
    assert_eq!(page, 1);
    // A zoom of the reader's own is a move, also between two sizes.
    let mut h = Harness::new();
    let page = page_after_short(&mut h, |h| {
        h.size.x += 400.0;
        h.frames(3, vec![]);
        let scale = h.app.view.scale();
        h.press(egui::Key::Plus, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert_ne!(h.app.view.scale(), scale, "not zoomed");
        h.size.x -= 200.0;
    });
    assert_eq!(page, 3);
}

/// Moved is moved, also once the reader is back on the page where the
/// short version left them.
#[test]
fn moving_away_and_back_on_a_short_version_counts() {
    let mut h = Harness::new();
    let page = page_after_short(&mut h, |h| {
        h.press(egui::Key::Home, Modifiers::NONE);
        h.frames(3, vec![]);
        assert_eq!(h.centre().page, 0);
        h.press(egui::Key::End, Modifiers::NONE);
        h.frames(3, vec![]);
        assert_eq!(h.centre().page, 3);
    });
    assert_eq!(page, 3, "by jumps");

    let mut h = Harness::new();
    let page = page_after_short(&mut h, |h| {
        h.app.queued.extend([Action::FirstPage, Action::LastPage]);
        h.frames(1, vec![]);
        assert_eq!(h.centre().page, 3);
    });
    assert_eq!(page, 3, "by jumps within one frame");

    let mut h = Harness::new();
    let page = page_after_short(&mut h, |h| {
        for _ in 0..6 {
            h.app.queued.push(Action::ScrollScreenUp);
        }
        for _ in 0..8 {
            h.app.queued.push(Action::ScrollScreenDown);
        }
        h.frames(1, vec![]);
        assert_eq!(h.centre().page, 3);
    });
    assert_eq!(page, 3, "by scrolling within one frame");

    // The move and the reload come between the same two frames.
    let mut h = Harness::new();
    go_to(&mut h, 8);
    h.reload(Arc::new(SizedEngine::letter(4)), recompiled_key());
    h.frames(3, vec![]);
    h.press(egui::Key::Home, Modifiers::NONE);
    h.reload(Arc::new(SizedEngine::letter(10)), test_key());
    h.frames(3, vec![]);
    assert_eq!(h.centre().page, 0, "just before the reload");
}

/// To ask for the page one is already on is to choose it, though the
/// view has nowhere to go.
#[test]
fn asking_for_the_page_shown_on_a_short_version_counts() {
    type Ask = fn(&mut Harness);
    let asks: [(&str, Ask); 3] = [
        ("a link to it", |h| {
            let target = noido_engine::Destination {
                page: 3,
                x: None,
                y: None,
            };
            let ctx = h.ctx.clone();
            h.app
                .follow_target(&ctx, noido_engine::LinkTarget::Internal(target));
        }),
        ("the last page", |h| {
            h.press(egui::Key::End, Modifiers::NONE);
        }),
        ("its thumbnail", |h| click_thumbnail(h, 3)),
    ];
    for (name, ask) in asks {
        let mut h = Harness::new();
        let mut centre = 0;
        let page = page_after_short(&mut h, |h| {
            // The last page is in view as a whole, below the centre.
            h.size = vec2(700.0, 1200.0);
            h.app.sidebar.open = true;
            h.frames(3, vec![]);
            let before = h.app.view.offset();
            ask(h);
            h.frames(3, vec![]);
            assert_eq!(h.app.view.offset(), before, "{name}: the view moved");
            centre = h.centre().page;
        });
        assert_eq!(page, centre, "{name}");
    }
}

/// The pages stay gone, and the file is saved again and again: the
/// reader reads the last page there is, undisturbed.
#[test]
fn a_version_as_short_as_the_last_leaves_the_reader_where_they_are() {
    let mut h = Harness::new();
    let page = page_after_short(&mut h, |h| {
        for pages in [4, 4] {
            let before = h.centre();
            h.press(egui::Key::ArrowUp, Modifiers::NONE);
            h.frames(3, vec![]);
            let read = h.centre();
            assert_eq!(read.page, 3);
            assert!(read.y < before.y - 10.0, "{before:?} to {read:?}");
            h.reload(Arc::new(SizedEngine::letter(pages)), recompiled_key());
            h.frames(3, vec![]);
            let now = h.centre();
            assert_eq!(now.page, 3);
            assert!((now.y - read.y).abs() < 1.0, "{read:?} to {now:?}");
        }
    });
    assert_eq!(page, 8, "forgotten");
}

/// Each longer version shows the page nearest to the wanted one.
#[test]
fn a_place_is_remembered_over_several_short_versions() {
    let mut h = Harness::new();
    go_to(&mut h, 8);
    let wanted = h.centre();
    for (pages, shown) in [(4, 3), (6, 5), (2, 1), (4, 3), (4, 3), (10, 8)] {
        h.reload(Arc::new(SizedEngine::letter(pages)), recompiled_key());
        h.frames(3, vec![]);
        assert_eq!(h.centre().page, shown, "of {pages} pages");
    }
    assert!((h.centre().y - wanted.y).abs() < 0.5, "{:?}", h.centre());
}

/// Scale to fit shows a large page at half its size. Switched while the
/// page is gone, the place is still the same spot on the paper.
#[test]
fn scale_to_fit_switched_on_a_short_version_keeps_the_spot() {
    let engine = |pages: usize| {
        let mut sizes = vec![page_of(595.0, 842.0); 10];
        sizes[8] = page_of(1190.0, 1684.0);
        sizes.truncate(pages);
        let words = vec![&["the cat sat"] as &[&str]; pages];
        TextEngine::new(&words).with_sizes(sizes)
    };
    for on in [true, false] {
        let mut h = fitting(&engine(10));
        if on {
            toggle_scale_to_fit(&mut h);
        }
        go_to(&mut h, 8);
        let before = h.centre();
        let size = shown(&h, 8);
        h.reload(Arc::new(engine(4)), recompiled_key());
        h.frames(3, vec![]);
        toggle_scale_to_fit(&mut h);
        h.reload(Arc::new(engine(10)), test_key());
        h.frames(3, vec![]);
        let after = h.centre();
        let factor = shown(&h, 8).height / size.height;
        assert_eq!(factor, if on { 2.0 } else { 0.5 });
        assert_eq!(after.page, 8);
        assert!(
            (after.y - before.y * factor).abs() < 1.0,
            "{before:?} to {after:?}, by {factor}"
        );
    }
}

/// Opened while short, the size a page past the end was shown at isn't
/// known: its place is taken as the file has it.
#[test]
fn a_place_past_the_end_at_the_open_is_not_scaled() {
    let sizes = |pages: usize| {
        let mut sizes = vec![page_of(595.0, 842.0); 10];
        sizes[7] = page_of(1190.0, 1684.0);
        sizes.truncate(pages);
        let words = vec![&["the cat sat"] as &[&str]; pages];
        TextEngine::new(&words).with_sizes(sizes)
    };
    let dir = tempfile::TempDir::new().unwrap();
    let mut state = keyed_flow_state();
    state.anchor = None;
    state.view.zoom = noido_core::ZoomMode::FitWidth;
    state.view.centre = noido_core::DocPoint {
        page: 7,
        x: 297.5,
        y: 500.0,
    };
    state.transforms.set_scale_to_fit(true);
    let mut h = Harness::build_unshown(Arc::new(sizes(4)), |app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(state))
    });
    for pages in [3, 4, 10] {
        h.reload(Arc::new(sizes(pages)), recompiled_key());
    }
    h.frames(3, vec![]);
    assert_eq!(shown(&h, 7).height, 842.0);
    assert_eq!(h.centre().page, 7);
    assert!((h.centre().y - 500.0).abs() < 1.0, "{:?}", h.centre());
}

/// An app on ten pages with no frame run yet, restored to page 7 as
/// `view` has it.
fn unshown_on_page_7(
    dir: &tempfile::TempDir,
    view: impl FnOnce(&mut noido_core::ViewState),
) -> Harness {
    let mut state = keyed_flow_state();
    state.anchor = None;
    state.view.zoom = noido_core::ZoomMode::FitWidth;
    state.view.centre.page = 7;
    view(&mut state.view);
    Harness::build_unshown(Arc::new(SizedEngine::letter(10)), |app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(state))
    })
}

/// A window can get two sizes as it opens: its own, then maximised.
#[test]
fn a_second_size_after_an_early_short_version_keeps_the_place() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = unshown_on_page_7(&dir, |_| {});
    h.reload(Arc::new(SizedEngine::letter(3)), recompiled_key());
    h.frames(2, vec![]);
    h.size = vec2(1500.0, 1100.0);
    h.frames(3, vec![]);
    assert_eq!(h.centre().page, 2);
    h.reload(Arc::new(SizedEngine::letter(10)), test_key());
    h.frames(3, vec![]);
    assert_eq!(h.centre().page, 7);
}

/// The page is still there, but so near the new end that it can't be
/// in the middle of the window.
#[test]
fn an_early_short_version_that_ends_near_the_place_keeps_it() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = unshown_on_page_7(&dir, |view| {
        view.zoom = noido_core::ZoomMode::Custom;
        view.scale = 0.3;
    });
    h.reload(Arc::new(SizedEngine::letter(8)), recompiled_key());
    h.frames(3, vec![]);
    assert!(h.centre().page < 7, "not pushed back: {:?}", h.centre());
    h.reload(Arc::new(SizedEngine::letter(10)), test_key());
    h.frames(3, vec![]);
    assert_eq!(h.centre().page, 7);
}

/// A place that an early version did not move is not gone back to: the
/// reader may have read on, on the same page.
#[test]
fn an_early_version_that_does_not_move_the_reader_is_not_remembered() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = unshown_on_page_7(&dir, |_| {});
    h.reload(Arc::new(SizedEngine::letter(9)), recompiled_key());
    h.frames(3, vec![]);
    let before = h.centre();
    h.press(egui::Key::ArrowDown, Modifiers::NONE);
    h.frames(2, vec![]);
    let read_on = h.centre();
    assert_eq!(read_on.page, 7);
    assert!(read_on.y > before.y + 10.0, "{before:?} to {read_on:?}");
    h.reload(Arc::new(SizedEngine::letter(10)), test_key());
    h.frames(3, vec![]);
    assert!((h.centre().y - read_on.y).abs() < 1.0, "{:?}", h.centre());
}

#[test]
fn a_zoom_or_mode_chosen_before_the_window_has_a_size_is_kept() {
    type Choice = fn(&mut View);
    let choices: [(&str, Choice); 2] = [
        ("zoom", |view| view.apply(Action::FitPage)),
        ("mode", |view| {
            view.set_view_mode(ViewMode {
                dual: true,
                ..view.view_mode()
            });
        }),
    ];
    for (name, choose) in choices {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = unshown_on_page_7(&dir, |_| {});
        h.reload(Arc::new(SizedEngine::letter(3)), recompiled_key());
        assert_eq!(h.app.view.viewport_size(), (0.0, 0.0));
        choose(&mut h.app.view);
        h.frames(3, vec![]);
        let chosen = (h.app.view.mode(), h.app.view.view_mode());
        h.reload(Arc::new(SizedEngine::letter(10)), test_key());
        h.frames(3, vec![]);
        let now = (h.app.view.mode(), h.app.view.view_mode());
        assert_eq!(now, chosen, "{name}: undone");
    }
}

/// The menu was opened on text that is elsewhere now, or gone.
#[test]
fn a_reload_closes_the_page_menu() {
    let (mut h, _) = selecting();
    h.right_click(screen_pos(&h, 0, 112.0, 95.0));
    let entry = h.text_rect("Add note here").expect("the menu offers it");
    let new = TextEngine::new(&[&["a new first line", "the cat sat"], &["a dog"]]);
    h.reload(Arc::new(new), recompiled_key());
    h.until(|h| matches!(h.app.texts.get(0), PageTextState::Known(_)));
    h.click(entry.center());
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.draft, None);
    assert!(h.text_rect("Add note here").is_none(), "still open");
    // It opens again on the new pages.
    h.right_click(screen_pos(&h, 0, 112.0, 95.0));
    h.click_text("Add note here");
    h.frames(1, vec![]);
    assert!(h.app.cards.draft.is_some());
}

#[test]
fn a_new_layout_closes_the_page_menu() {
    let dir = tempfile::TempDir::new().unwrap();
    let bytes = numbered_markdown(300);
    let (mut h, _) = typeset_harness(&bytes, &feed(), PresetId::pocketbook(), dir.path());
    open_typeset_page_menu(&mut h);
    let entry = h.text_rect("Add note here").expect("the menu offers it");
    h.app.choose_preset(PresetId::a4());
    h.until(is_a4);
    let page = h.centre().page;
    h.until(|h| matches!(h.app.texts.get(page), PageTextState::Known(_)));
    h.click(entry.center());
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.draft, None);
    assert!(h.text_rect("Add note here").is_none(), "still open");
}

// The document changes twice, the second time before the text thread has
// answered for the first version, with something open in the window.

#[test]
fn a_highlight_follows_its_text_through_two_changes_in_a_row() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    h.until(|h| h.app.annotations.items()[0].quote.is_some());
    change_twice(&mut h, |_| {});
    assert_eq!(places(&h), [((0, 7), false)]);
    assert_eq!(quotes(&h), [Some("the cat".to_owned())]);
}

#[test]
fn a_selection_is_let_go_by_each_of_two_changes_in_a_row() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    assert!(h.app.select.bar_rect.is_some());
    // Asked for again in the first version, whose text isn't known.
    change_twice(&mut h, |h| {
        assert_eq!(h.app.select.selection, None);
        let (from, to) = (screen_pos(h, 0, 73.0, 95.0), screen_pos(h, 0, 112.0, 95.0));
        h.modifiers = Modifiers::SHIFT;
        h.drag(from, to - from);
        h.modifiers = Modifiers::NONE;
        h.frames(1, vec![Event::Copy]);
    });
    assert_eq!(h.app.select.selection, None);
    assert_eq!(h.app.select.copy_pending, None);
    assert!(h.app.select.bar_rect.is_none(), "the bar is still there");
    assert!(h.copied.is_empty(), "{:?}", h.copied);
}

#[test]
fn a_menu_opened_between_two_changes_closes() {
    let (mut h, _) = selecting();
    h.right_click(screen_pos(&h, 0, 112.0, 95.0));
    change_twice(&mut h, |h| {
        assert!(h.text_rect("Add note here").is_none(), "still open");
        h.right_click(screen_pos(h, 0, 112.0, 95.0));
        assert!(h.text_rect("Add note here").is_some());
    });
    assert!(h.text_rect("Add note here").is_none(), "still open");
    assert_eq!(h.app.menu_point, None);
}

#[test]
fn a_card_stays_open_on_its_note_through_two_changes_in_a_row() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "old");
    h.app.anchor(false);
    h.until(|h| h.app.annotations.items()[index].quote.is_some());
    open_card(&mut h, index);
    type_in(&mut h, index, "one");
    change_twice(&mut h, |_| {});
    // The card is there again, and is written on in.
    assert_eq!(h.app.cards.open, [index]);
    type_in(&mut h, index, "two");
    let at = away(&h);
    h.click(at);
    h.frames(1, vec![]);
    let text = note_text(&h, index).unwrap();
    for part in ["old", "one", "two"] {
        assert!(text.contains(part), "no {part} in {text}");
    }
    assert_eq!(places(&h), [((0, 14), false)]);
}

#[test]
fn a_new_note_being_written_is_kept_through_two_changes_in_a_row() {
    let (mut h, _) = selecting();
    begin_note_at_the_cat(&mut h, "one");
    let from = drafted_at(&h);
    change_twice(&mut h, |_| {});
    let draft = h.app.cards.draft.as_ref().unwrap();
    assert_eq!(draft.text, "one");
    assert!(h.app.annotations.items().is_empty());
    assert_eq!(drafted_at(&h).char, from.char + 7);
}

/// Shown smaller by one version and as before by the next.
#[test]
fn the_spot_and_the_pagelet_stand_through_two_changes_in_a_row() {
    let (a4, a5) = (page_of(595.0, 842.0), page_of(420.0, 595.0));
    let mut h = fitting(&usual_engine(a4, 10));
    toggle_scale_to_fit(&mut h);
    go_to(&mut h, 5);
    h.app.pending_pagelet = Some(5);
    h.frames(3, vec![]);
    let before = h.centre();
    let pagelet = h.app.pagelet_page_rect().unwrap();
    let first = usual_engine(a5, 10).gated();
    h.reload(Arc::new(first.clone()), recompiled_key());
    assert!(shown(&h, 5).height < 600.0);
    h.reload(Arc::new(usual_engine(a4, 10)), new_version());
    first.open_gate();
    h.frames(5, vec![]);
    assert_eq!(h.centre().page, 5);
    assert!((h.centre().y - before.y).abs() < 1.0, "{:?}", h.centre());
    assert!(pagelet_on(&h, 5));
    let now = h.app.pagelet_page_rect().unwrap();
    assert!((now.min - pagelet.min).length() < 1.0, "{now:?}");
    assert!((now.size() - pagelet.size()).length() < 1.0, "{now:?}");
}

/// A card's menu is about its page, which has other text now.
#[test]
fn a_reload_closes_a_thumbnails_menu() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    h.right_click(drawn_card(&h, 2).center());
    assert!(h.text_rect("Copy link to page").is_some());
    h.reload(Arc::new(SizedEngine::letter(10)), recompiled_key());
    h.frames(2, vec![]);
    assert!(h.text_rect("Copy link to page").is_none(), "still open");
    h.right_click(drawn_card(&h, 2).center());
    assert!(h.text_rect("Copy link to page").is_some(), "never again");
}

/// The title bar's menu is about the document.
#[test]
fn a_reload_leaves_the_title_bars_menu_open() {
    let mut h = Harness::new();
    open_menu(&mut h);
    h.reload(Arc::new(SizedEngine::letter(10)), recompiled_key());
    h.frames(2, vec![]);
    assert!(egui::Popup::is_any_open(&h.ctx), "closed");
}

/// The native menu can scale the pages while this one is open.
#[test]
fn add_note_here_follows_a_page_that_is_scaled() {
    let mut h = fitting(&trio_engine(page_of(1190.0, 1684.0)));
    h.app.arrival = Some((Target::Page(2), false));
    h.frames(4, vec![]);
    h.until(|h| matches!(h.app.texts.get(2), PageTextState::Known(_)));
    // The cat, 11 characters of 6 points from 72.
    h.right_click(screen_pos(&h, 2, 112.0, 95.0));
    toggle_scale_to_fit(&mut h);
    h.until(|h| matches!(h.app.texts.get(2), PageTextState::Known(_)));
    h.frames(1, vec![]);
    h.click_text("Add note here");
    h.frames(1, vec![]);
    let draft = h.app.cards.draft.clone().expect("a draft");
    let cat = noido_core::Location { part: 2, char: 7 };
    assert_eq!(draft.target, crate::notes::DraftTarget::NewSpot(cat));
}

#[test]
fn add_note_here_is_disabled_on_a_page_without_text() {
    let mut h = textless();
    let at = screen_pos(&h, 0, 300.0, 400.0);
    h.right_click(at);
    let entry = h.text_rect("Add note here").expect("the menu offers it");
    h.click(entry.center());
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.draft, None);
    assert!(!h.app.placing_note);
}

// ---- Review fixes ----

#[test]
fn writing_in_a_card_after_a_spot_was_emptied_edits_that_card() {
    let (mut h, _) = selecting();
    let a = add_spot(&mut h, 0, 3, "A");
    let b = add_spot(&mut h, 0, 15, "B");
    let c = add_spot(&mut h, 0, 18, "C");
    // Apart, so each field can be clicked.
    h.app.annotations.set_card(b, None, Some([360.0, 20.0]));
    h.app.annotations.set_card(c, None, Some([0.0, 260.0]));
    h.app.annotations.set_card(a, None, Some([0.0, 20.0]));
    // Opened as clicks would, without clicking past the cards.
    h.app.cards.open = vec![a, b, c];
    h.frames(1, vec![]);
    let at = away(&h);
    hover(&mut h, at);
    backspace_in(&mut h, a);
    assert_eq!(
        h.app.cards.draft.as_ref().map(|d| d.text.as_str()),
        Some("")
    );
    let field = controls_of(&h, b).text;
    h.click(field.center());
    h.frames(2, vec![]);
    h.typed("X");
    h.frames(1, vec![]);
    let at = away(&h);
    h.click(at);
    h.frames(2, vec![]);
    let texts: Vec<String> = (0..h.app.annotations.items().len())
        .filter_map(|i| note_text(&h, i))
        .collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(
        texts[0].contains('B') && texts[0].contains('X'),
        "{texts:?}"
    );
    assert_eq!(texts[1], "C", "{texts:?}");
}

#[test]
fn typing_in_a_new_note_with_the_pointer_on_its_icon_types_once() {
    let (mut h, _) = selecting();
    h.press(egui::Key::N, Modifiers::NONE);
    let at = screen_pos(&h, 0, 112.0, 95.0);
    h.click(at);
    h.frames(1, vec![]);
    let icon = icon_of(&h, crate::notes::NEW);
    hover(&mut h, icon.center());
    h.frames(1, vec![]);
    h.typed("ab");
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.draft.as_ref().unwrap().text, "ab");
}

#[test]
fn a_spot_emptied_in_its_card_leaves_the_bar_on_the_highlight_clicked() {
    let (mut h, _) = selecting();
    let spot = add_spot(&mut h, 0, 15, "A");
    highlight_the_cat(&mut h);
    h.app.select.clear();
    h.frames(1, vec![]);
    open_card(&mut h, spot);
    backspace_in(&mut h, spot);
    click_the_highlight(&mut h);
    h.frames(1, vec![]);
    assert_eq!(h.app.annotations.items().len(), 1);
    assert_eq!(h.app.select.editing, Some(0));
}

#[test]
fn add_note_from_the_title_bar_menu_waits_for_a_click() {
    let (mut h, _) = selecting();
    open_menu(&mut h);
    let entry = h.text_rect("Add note").expect("no Add note");
    h.click(entry.center());
    h.frames(2, vec![]);
    assert!(h.app.placing_note);
}

#[test]
fn an_open_card_goes_with_its_icon_out_of_view() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "goes");
    open_card(&mut h, index);
    let at = away(&h);
    hover(&mut h, at);
    let view = h.app.last_scroll.unwrap().inner;
    for _ in 0..60 {
        if icon_of(&h, index).max.y < view.min.y {
            break;
        }
        h.press(egui::Key::ArrowDown, Modifiers::NONE);
        h.frames(2, vec![]);
    }
    assert!(icon_of(&h, index).max.y < view.min.y, "never scrolled out");
    h.frames(1, vec![]);
    let drawn = h.app.cards.controls.iter().find(|(i, _)| *i == index);
    assert!(
        drawn.is_none_or(|(_, c)| !view.intersects(c.card) || c.card.min.y < view.min.y),
        "held in view: {drawn:?}"
    );
    assert!(h.app.cards.open.contains(&index), "closed");
}

#[test]
fn a_new_note_gets_its_quote() {
    let (mut h, _) = selecting();
    h.press(egui::Key::N, Modifiers::NONE);
    let at = screen_pos(&h, 0, 112.0, 95.0);
    h.click(at);
    h.frames(1, vec![]);
    write_and_leave(&mut h, "x");
    assert_eq!(h.app.annotations.items().len(), 1);
    h.until(|h| h.app.annotations.items()[0].quote.is_some());
}
