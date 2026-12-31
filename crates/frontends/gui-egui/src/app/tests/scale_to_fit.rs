use super::*;

// ---- Scale to fit ----

/// Five pages with text: 0 to 3 are A4, page 4 is twice as large.
fn mixed_engine() -> TextEngine {
    let mut sizes = vec![page_of(595.0, 842.0); 4];
    sizes.push(page_of(1190.0, 1684.0));
    TextEngine::new(&[&["the cat sat"] as &[&str]; 5]).with_sizes(sizes)
}

#[test]
fn scale_to_fit_toggles_and_refits_every_page() {
    let mut h = fitting(&mixed_engine());
    assert!(!h.app.transforms.scale_to_fit());
    assert_eq!(shown(&h, 4), page_of(1190.0, 1684.0));
    toggle_scale_to_fit(&mut h);
    assert!(h.app.transforms.scale_to_fit());
    assert_eq!(shown(&h, 4), page_of(595.0, 842.0));
    assert_eq!(shown(&h, 0), page_of(595.0, 842.0));
    assert_eq!(h.app.transforms.get(4).scale, 0.5);
    toggle_scale_to_fit(&mut h);
    assert!(!h.app.transforms.scale_to_fit());
    assert_eq!(shown(&h, 4), page_of(1190.0, 1684.0));
    assert_eq!(h.app.transforms.get(4).scale, 1.0);
}

#[test]
fn scale_to_fit_gives_the_ordinary_pages_the_window_width() {
    let mut h = fitting(&mixed_engine());
    let width = |h: &Harness, page: usize| {
        let a = screen_pos(h, page, 0.0, 0.0);
        let b = screen_pos(h, page, shown(h, page).width, 0.0);
        b.x - a.x
    };
    let before = width(&h, 0);
    toggle_scale_to_fit(&mut h);
    // The oversized page no longer sets the zoom.
    assert!(width(&h, 0) > before * 1.9, "{before} vs {}", width(&h, 0));
    assert_eq!(shown(&h, 4).width, shown(&h, 0).width);
}

#[test]
fn scale_to_fit_keeps_the_view_on_its_page() {
    for page in [4, 2] {
        let mut h = fitting(&mixed_engine());
        h.app.arrival = Some((Target::Page(page), false));
        h.frames(4, vec![]);
        let before = h.centre();
        assert_eq!(
            before.page,
            page,
            "{before:?} {:?} {:?}",
            h.app.view.offset(),
            h.app.view.layout().page_rect(page)
        );
        let size = shown(&h, page);
        toggle_scale_to_fit(&mut h);
        let after = h.centre();
        assert_eq!(
            after.page,
            page,
            "{before:?} {after:?} {:?} {:?}",
            h.app.view.offset(),
            h.app.view.layout().page_rect(page)
        );
        let factor = shown(&h, page).width / size.width;
        assert!(
            (after.x - before.x * factor).abs() < 1.0,
            "{before:?} {after:?}"
        );
        assert!(
            (after.y - before.y * factor).abs() < 1.0,
            "{before:?} {after:?}"
        );
    }
}

#[test]
fn rotating_a_page_refits_while_scale_to_fit_is_on() {
    let mut h = fitting(&mixed_engine());
    toggle_scale_to_fit(&mut h);
    h.app.set_rotation(4, Rotation::R90);
    h.frames(2, vec![]);
    // 1684 x 1190 against the box 595 x 842.
    let size = shown(&h, 4);
    assert!((size.width - 595.0).abs() < 0.5, "{size:?}");
    assert!(
        (size.height - 1190.0 * 595.0 / 1684.0).abs() < 0.5,
        "{size:?}"
    );
    assert_eq!(h.app.transforms.get(4).rotation, Rotation::R90);
    assert_eq!(shown(&h, 0), page_of(595.0, 842.0));
}

#[test]
fn scale_to_fit_is_saved_and_restored() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = fitting(&mixed_engine());
    toggle_scale_to_fit(&mut h);
    let state = h.app.doc_state().unwrap();
    assert!(state.transforms.scale_to_fit());
    // Reopened with the pages as the engine has them.
    let restored = Harness::build_with(Arc::new(mixed_engine()), |app| {
        app.with_persistence(
            Store::at(dir.path()),
            test_slot(dir.path()),
            Some(state.clone()),
        )
    });
    assert!(restored.app.transforms.scale_to_fit());
    assert_eq!(shown(&restored, 4), page_of(595.0, 842.0));
    // And as `document::open` starts it: the threads already fit.
    let transforms = noido_render::Transforms::new(state.transforms.clone());
    let opened = Harness::build_turned(
        Arc::new(mixed_engine()),
        "adwaita",
        transforms,
        MAX_RENDER_SIDE as usize,
        |app| app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(state)),
    );
    assert!(opened.app.transforms.scale_to_fit());
    assert_eq!(shown(&opened, 4), page_of(595.0, 842.0));
}

/// The state as `document::open` gets it from disk: the file keeps
/// the toggle and the turns, never the scales.
#[test]
fn scale_to_fit_comes_back_from_the_state_file() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = fitting(&mixed_engine());
    toggle_scale_to_fit(&mut h);
    let store = Store::at(dir.path());
    let slot = test_slot(dir.path());
    store.save(&slot, &h.app.doc_state().unwrap()).unwrap();
    let (slot, loaded) = store.load(test_key());
    let loaded = loaded.unwrap();
    assert!(loaded.transforms.scale_to_fit());
    assert_eq!(loaded.transforms.get(4).scale, 1.0);
    let transforms = noido_render::Transforms::new(loaded.transforms.clone());
    let opened = Harness::build_turned(
        Arc::new(mixed_engine()),
        "adwaita",
        transforms,
        MAX_RENDER_SIDE as usize,
        |app| app.with_persistence(store, slot, Some(loaded)),
    );
    assert!(opened.app.transforms.scale_to_fit());
    assert_eq!(opened.app.transforms.get(4).scale, 0.5);
    assert_eq!(shown(&opened, 4), page_of(595.0, 842.0));
}

#[test]
fn a_reload_fits_its_own_pages() {
    let mut h = fitting(&trio_engine(page_of(1190.0, 1684.0)));
    toggle_scale_to_fit(&mut h);
    assert_eq!(h.app.transforms.get(2).scale, 0.5);
    // The new version has no oversized page.
    h.reload(Arc::new(trio_engine(page_of(595.0, 842.0))), new_version());
    assert!(h.app.transforms.scale_to_fit());
    assert_eq!(h.app.transforms.get(2).scale, 1.0);
    assert_eq!(shown(&h, 2), page_of(595.0, 842.0));
}

/// Page 5 is the same, and is shown smaller or larger for the others.
#[test]
fn a_reload_to_another_usual_size_keeps_the_spot() {
    let (a4, a5) = (page_of(595.0, 842.0), page_of(420.0, 595.0));
    for (old, new) in [(a4, a5), (a5, a4)] {
        for cut_short in [false, true] {
            let mut h = fitting(&usual_engine(old, 10));
            toggle_scale_to_fit(&mut h);
            go_to(&mut h, 5);
            let reload = |h: &mut Harness| {
                if cut_short {
                    h.reload(Arc::new(usual_engine(old, 4)), recompiled_key());
                    h.frames(3, vec![]);
                }
                h.reload(Arc::new(usual_engine(new, 10)), new_version());
                h.frames(3, vec![]);
            };
            let height = shown(&h, 5).height;
            let before = h.centre();
            reload(&mut h);
            let factor = shown(&h, 5).height / height;
            assert!((factor - 1.0).abs() > 0.2, "{factor}");
            let after = h.centre();
            assert_eq!(after.page, 5);
            assert!(
                (after.y - before.y * factor).abs() < 1.0,
                "{before:?} to {after:?}, by {factor}, cut short: {cut_short}"
            );
        }
    }
}

#[test]
fn back_finds_its_spot_after_a_reload_to_another_usual_size() {
    let (a4, a5) = (page_of(595.0, 842.0), page_of(420.0, 595.0));
    for (old, new) in [(a4, a5), (a5, a4)] {
        for cut_short in [false, true] {
            let mut h = fitting(&usual_engine(old, 10));
            toggle_scale_to_fit(&mut h);
            go_to(&mut h, 5);
            let height = shown(&h, 5).height;
            let before = h.centre();
            h.app.arrival = Some((Target::Page(0), true));
            h.frames(3, vec![]);
            if cut_short {
                h.reload(Arc::new(usual_engine(old, 4)), recompiled_key());
                h.frames(3, vec![]);
            }
            h.reload(Arc::new(usual_engine(new, 10)), new_version());
            h.frames(3, vec![]);
            let factor = shown(&h, 5).height / height;
            // What is saved, and where Back goes.
            let saved = h.app.history.back_entries()[0].point(&h.app.locations);
            h.press(egui::Key::ArrowLeft, Modifiers::ALT);
            h.frames(3, vec![]);
            for after in [saved.unwrap(), h.centre()] {
                assert_eq!(after.page, 5);
                assert!(
                    (after.y - before.y * factor).abs() < 1.0,
                    "{before:?} to {after:?}, by {factor}, cut short: {cut_short}"
                );
            }
        }
    }
}

/// The reload comes before the window has a size to restore the place in.
#[test]
fn a_waiting_place_keeps_its_spot_at_another_usual_size() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut state = keyed_flow_state();
    state.anchor = None;
    state.view.zoom = noido_core::ZoomMode::FitWidth;
    state.view.centre = noido_core::DocPoint {
        page: 5,
        x: 297.5,
        y: 600.0,
    };
    state.transforms.set_scale_to_fit(true);
    let opened = usual_engine(page_of(595.0, 842.0), 10);
    let mut h = Harness::build_unshown(Arc::new(opened), |app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(state))
    });
    h.reload(
        Arc::new(usual_engine(page_of(420.0, 595.0), 10)),
        new_version(),
    );
    h.frames(3, vec![]);
    let wanted = 600.0 * shown(&h, 5).height / 842.0;
    assert_eq!(h.centre().page, 5);
    assert!((h.centre().y - wanted).abs() < 1.0, "{:?}", h.centre());
}

#[test]
fn a_reload_to_larger_pages_fits_them() {
    let mut h = fitting(&trio_engine(page_of(595.0, 842.0)));
    toggle_scale_to_fit(&mut h);
    h.reload(
        Arc::new(trio_engine(page_of(1190.0, 1684.0))),
        new_version(),
    );
    assert_eq!(h.app.transforms.get(2).scale, 0.5);
    assert_eq!(shown(&h, 2), page_of(595.0, 842.0));
    // Toggling off works from the kept engine sizes.
    toggle_scale_to_fit(&mut h);
    assert_eq!(shown(&h, 2), page_of(1190.0, 1684.0));
}

#[test]
fn a_highlight_follows_its_text_when_scaled() {
    let mut h = fitting(&mixed_engine());
    h.app.session.annotations_mut().add(Annotation::new(
        Caret { page: 4, char: 0 },
        Caret { page: 4, char: 7 },
        HighlightColour::Yellow,
    ));
    h.app.arrival = Some((Target::Page(4), false));
    h.frames(4, vec![]);
    h.until(|h| {
        matches!(
            h.app.session.texts().get(4),
            noido_core::PageTextState::Known(_)
        )
    });
    h.frames(3, vec![]);
    let dark = h.ctx.global_style().visuals.dark_mode;
    let fill = select::highlight_fill(HighlightColour::Yellow, dark);
    // "the cat" spans x 72 to 114, about y 90 to 102, on the page.
    let at = screen_pos(&h, 4, 80.0, 95.0);
    assert!(filled_with(&h, fill).iter().any(|r| r.contains(at)));
    toggle_scale_to_fit(&mut h);
    h.until(|h| {
        matches!(
            h.app.session.texts().get(4),
            noido_core::PageTextState::Known(_)
        )
    });
    h.frames(3, vec![]);
    let at = screen_pos(&h, 4, 40.0, 47.5);
    let rects = filled_with(&h, fill);
    assert!(
        rects.iter().any(|r| r.contains(at)),
        "not at {at:?}: {rects:?}"
    );
    let old = screen_pos(&h, 4, 80.0, 95.0);
    assert!(!rects.iter().any(|r| r.contains(old)), "still at {old:?}");
}

#[test]
fn a_search_hit_is_drawn_at_the_scaled_place() {
    let mut h = fitting(&mixed_engine());
    search_for(&mut h, "cat");
    h.app.arrival = Some((Target::Page(4), false));
    h.frames(4, vec![]);
    toggle_scale_to_fit(&mut h);
    // "cat" is 18 points wide on the page, 9 once halved.
    h.until(|h| {
        h.app.is_searched()
            && h.app
                .session
                .search()
                .hits()
                .on_page(4)
                .first()
                .is_some_and(|hit| hit.text.rects[0].width < 12.0)
    });
    h.frames(3, vec![]);
    let warning = h.theme().palette(egui::Theme::Dark).warning;
    let mut rects = filled_below_title_bar(&h, search::highlight_fill(warning));
    rects.extend(filled_below_title_bar(&h, search::current_fill(warning)));
    // "cat" spans x 96 to 114, y about 90 to 102, on the page.
    let new = screen_pos(&h, 4, 52.0, 48.0);
    assert!(rects.iter().any(|r| r.contains(new)), "{new:?}: {rects:?}");
    let old = screen_pos(&h, 4, 105.0, 96.0);
    assert!(!rects.iter().any(|r| r.contains(old)), "{old:?}: {rects:?}");
}

/// `engine`'s links thread shares the app's transforms.
fn fitted_linking(engine: &TextEngine) -> Harness {
    let linker = engine.clone();
    let mut h = Harness::build_with(Arc::new(engine.clone()), move |app| {
        let transforms = app.transforms.clone();
        app.with_linker(noido_render::Linker::start(
            Arc::new(linker),
            PdfBytes::default(),
            transforms,
            Box::new(|| {}),
        ))
    });
    h.frames(2, vec![]);
    h
}

#[test]
fn a_link_area_on_a_scaled_page_is_clicked_at_the_scaled_place() {
    // On page 4 (twice A4): a link at (72, 90), 60 by 12, to page 1.
    let engine = mixed_engine().with_links(
        4,
        vec![internal(vec![area(72.0, 90.0, 60.0, 12.0)], 1, Some(300.0))],
    );
    let mut h = fitted_linking(&engine);
    toggle_scale_to_fit(&mut h);
    h.app.arrival = Some((Target::Page(4), false));
    h.frames(4, vec![]);
    // Where the area was before scaling is no longer a link.
    let old = screen_pos(&h, 4, 100.0, 96.0);
    h.frames(3, vec![Event::PointerMoved(old)]);
    assert_ne!(h.cursor, egui::CursorIcon::PointingHand);
    click_link(&mut h, 4, 50.0, 48.0);
    let target = screen_pos(&h, 1, 72.0, 300.0);
    let centre = h.app.last_scroll.unwrap().inner.center();
    assert!(
        (target.y - centre.y).abs() < 1.0,
        "{target:?} vs {centre:?}"
    );
}

#[test]
fn a_link_to_a_scaled_page_lands_on_its_content() {
    let engine = mixed_engine().with_links(
        0,
        vec![internal(vec![area(72.0, 90.0, 60.0, 12.0)], 4, Some(300.0))],
    );
    let mut h = fitted_linking(&engine);
    toggle_scale_to_fit(&mut h);
    // The zoom changed; bring page 0 back to the top.
    h.app.arrival = Some((Target::Page(0), false));
    h.frames(4, vec![]);
    click_link(&mut h, 0, 100.0, 96.0);
    // (72, 300) on the page is (36, 150) once halved.
    let target = screen_pos(&h, 4, 36.0, 150.0);
    let centre = h.app.last_scroll.unwrap().inner.center();
    assert!(
        (target.y - centre.y).abs() < 1.0,
        "{target:?} vs {centre:?}"
    );
}

#[test]
fn a_thumbnail_is_made_again_for_a_scaled_page() {
    let engine = mixed_engine();
    let thumbs = engine.clone();
    let mut h = Harness::build_with(Arc::new(engine), move |app| {
        let transforms = app.transforms.clone();
        app.with_thumbnails(Thumbnailer::start(
            Arc::new(thumbs),
            PdfBytes::default(),
            transforms,
            Box::new(|| {}),
        ))
    });
    let texture = |h: &Harness| {
        h.app
            .thumbnails
            .as_ref()
            .and_then(|t| t.textures.get(&4))
            .map(|image| image.texture.id())
    };
    h.until(|h| texture(h).is_some());
    let before = texture(&h).expect("no thumbnail of page 4");
    toggle_scale_to_fit(&mut h);
    h.until(|h| texture(h).is_some_and(|id| id != before));
    assert!(texture(&h).is_some_and(|id| id != before));
}

#[test]
fn the_menu_marks_scale_to_fit_once_it_is_on() {
    let mut h = fitting(&mixed_engine());
    open_menu(&mut h);
    assert!(!checked(&h, "Scale to fit"));
    h.click_text("Scale to fit");
    h.frames(3, vec![]);
    assert!(h.app.transforms.scale_to_fit());
    open_menu(&mut h);
    assert!(checked(&h, "Scale to fit"));
}
