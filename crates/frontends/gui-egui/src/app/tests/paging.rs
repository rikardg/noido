use super::*;

#[test]
fn zoom_in_near_bottom_keeps_centre() {
    let mut h = Harness::new();
    for _ in 0..30 {
        h.press(egui::Key::PageDown, Modifiers::NONE);
    }
    h.press(egui::Key::PageUp, Modifiers::NONE);
    h.frames(5, vec![]);
    let centre = h.centre();
    h.press(egui::Key::Plus, Modifiers::COMMAND);
    h.frames(60, vec![]);
    assert!(
        h.distance_from_centre(centre) < 1.0,
        "drifted {}",
        h.distance_from_centre(centre)
    );
}

#[test]
fn left_drag_pans_both_axes() {
    let mut h = Harness::new();
    h.press(egui::Key::Plus, Modifiers::COMMAND);
    h.press(egui::Key::Plus, Modifiers::COMMAND);
    h.frames(5, vec![]);
    let (x0, y0) = h.app.view.offset();

    let at = |x: f32, y: f32| Event::PointerMoved(pos2(x, y));
    let button = |x: f32, y: f32, pressed: bool| Event::PointerButton {
        pos: pos2(x, y),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frames(1, vec![at(500.0, 600.0)]);
    h.frames(1, vec![button(500.0, 600.0, true)]);
    for step in 1..=10 {
        let t = step as f32 / 10.0;
        h.frames(1, vec![at(500.0 - 100.0 * t, 600.0 - 200.0 * t)]);
    }
    h.frames(1, vec![button(400.0, 400.0, false)]);
    h.frames(5, vec![]);

    let (x1, y1) = h.app.view.offset();
    assert!(x1 > x0 + 50.0, "x {x0} -> {x1}");
    assert!(y1 > y0 + 150.0, "y {y0} -> {y1}");
}

#[test]
fn c_switches_to_paged_and_page_down_flips() {
    let mut h = Harness::new();
    h.press(egui::Key::C, Modifiers::NONE);
    assert_eq!(h.app.view.current_spread(), Some(0));
    for _ in 0..3 {
        h.press(egui::Key::PageDown, Modifiers::NONE);
        h.frames(2, vec![]);
    }
    assert_eq!(h.app.view.current_spread(), Some(1));
}

/// The screen edge lines drawn last frame: (left, right, y) each.
fn edge_lines(h: &Harness) -> Vec<(f32, f32, f32)> {
    fn find(shape: &egui::Shape, out: &mut Vec<(f32, f32, f32)>) {
        match shape {
            egui::Shape::LineSegment { points, stroke } if stroke.width == FLASH_OUTLINE_WIDTH => {
                out.push((points[0].x, points[1].x, points[0].y));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| find(s, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in &h.shapes {
        find(&clipped.shape, &mut out);
    }
    out
}

#[test]
fn page_down_flashes_old_bottom_edge_once_released() {
    let mut h = Harness::new();
    let (_, top) = h.app.view.offset();
    let height = h.app.view.viewport_size().1;
    let edge = h.app.view.layout().doc_point(0.0, top + height).unwrap();
    h.frames(1, vec![key_event(egui::Key::PageDown, true, false)]);
    h.frames(2, vec![]);
    assert!(edge_lines(&h).is_empty(), "not while held");

    h.frames(1, vec![key_event(egui::Key::PageDown, false, false)]);
    let lines = edge_lines(&h);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let page = h.app.view.layout().page_rect(edge.page).unwrap();
    let at = screen_pos(&h, edge.page, 0.0, edge.y);
    let left = screen_pos(&h, edge.page, 0.0, 0.0).x;
    assert!((lines[0].2 - at.y).abs() < 1.0, "{lines:?} vs {at:?}");
    assert!((lines[0].0 - left).abs() < 1.0);
    assert!((lines[0].1 - (left + page.width)).abs() < 1.0);

    h.frames(70, vec![]);
    assert!(edge_lines(&h).is_empty());
}

#[test]
fn held_page_down_flashes_nothing() {
    let mut h = Harness::new();
    h.frames(1, vec![key_event(egui::Key::PageDown, true, false)]);
    h.frames(1, vec![key_event(egui::Key::PageDown, true, true)]);
    h.frames(1, vec![key_event(egui::Key::PageDown, false, false)]);
    h.frames(2, vec![]);
    assert!(edge_lines(&h).is_empty());

    // A tap after it flashes again.
    h.frames(1, vec![key_event(egui::Key::PageDown, true, false)]);
    h.frames(1, vec![key_event(egui::Key::PageDown, false, false)]);
    assert_eq!(edge_lines(&h).len(), 1);
}

#[test]
fn paged_flip_flashes_no_edge() {
    let mut h = Harness::new();
    h.press(egui::Key::C, Modifiers::NONE);
    for _ in 0..5 {
        // Each scroll's flash fades before the next press.
        h.frames(70, vec![]);
        h.frames(1, vec![key_event(egui::Key::PageDown, true, false)]);
        h.frames(1, vec![key_event(egui::Key::PageDown, false, false)]);
        if h.app.view.current_spread() == Some(1) {
            break;
        }
    }
    assert_eq!(h.app.view.current_spread(), Some(1));
    assert!(edge_lines(&h).is_empty());
}

/// Taps `key`: down a frame, up the next.
fn tap_page_key(h: &mut Harness, key: egui::Key) {
    h.frames(1, vec![key_event(key, true, false)]);
    h.frames(1, vec![key_event(key, false, false)]);
}

#[test]
fn reload_drops_the_screen_edge() {
    let mut h = Harness::new();
    tap_page_key(&mut h, egui::Key::PageDown);
    assert_eq!(edge_lines(&h).len(), 1);
    h.reload(
        Arc::new(TextEngine::new(&[&["text"] as &[&str]; 10])),
        recompiled_key(),
    );
    h.frames(1, vec![]);
    assert!(edge_lines(&h).is_empty());
    assert!(h.app.screen_edge.is_none());
}

#[test]
fn a_jump_drops_a_showing_screen_edge() {
    let mut h = Harness::new();
    tap_page_key(&mut h, egui::Key::PageDown);
    assert_eq!(edge_lines(&h).len(), 1);
    h.press(egui::Key::End, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(edge_lines(&h).is_empty());
    assert!(h.app.screen_edge.is_none());
}

#[test]
fn a_jump_drops_a_pending_screen_edge() {
    let mut h = Harness::new();
    h.frames(1, vec![key_event(egui::Key::PageDown, true, false)]);
    h.press(egui::Key::Home, Modifiers::NONE);
    h.frames(1, vec![key_event(egui::Key::PageDown, false, false)]);
    h.frames(2, vec![]);
    assert!(edge_lines(&h).is_empty());
    assert!(h.app.screen_edge.is_none());
}

#[test]
fn a_page_opened_while_page_down_repeats_flashes_nothing() {
    let mut h = Harness::new();
    // Opened before the key starts repeating, as a click on the
    // menu's Settings does: the repeats all come behind the page.
    h.frames(1, vec![key_event(egui::Key::PageDown, true, false)]);
    h.app.queue(Action::OpenSettings);
    h.frames(1, vec![]);
    assert!(h.app.settings_page.is_some());
    h.frames(2, vec![key_event(egui::Key::PageDown, true, true)]);
    h.frames(1, vec![key_event(egui::Key::PageDown, false, false)]);
    h.app.settings_page = None;
    h.frames(2, vec![]);
    assert!(edge_lines(&h).is_empty());
    assert!(h.app.screen_edge.is_none());
}

#[test]
fn a_finished_screen_edge_off_the_shown_pages_is_forgotten() {
    let mut h = Harness::new();
    h.press(egui::Key::C, Modifiers::NONE);
    h.frames(2, vec![]);
    let off = noido_core::DocPoint {
        page: 9,
        x: 0.0,
        y: 0.0,
    };
    assert!(h.app.view.layout().page_rect(off.page).is_none());
    h.app.screen_edge = Some((off, Some(h.time)));
    h.frames(70, vec![]);
    assert!(h.app.screen_edge.is_none());
}

#[test]
fn a_page_key_that_moves_nothing_keeps_the_fading_line() {
    let mut h = Harness::new();
    h.press(egui::Key::End, Modifiers::NONE);
    h.frames(2, vec![]);
    tap_page_key(&mut h, egui::Key::PageUp);
    // Back down until a press moves nothing: the line from the last
    // press that moved fades on.
    let mut moved = true;
    for _ in 0..5 {
        let before = h.app.view.offset();
        tap_page_key(&mut h, egui::Key::PageDown);
        moved = h.app.view.offset() != before;
        if !moved {
            break;
        }
    }
    assert!(!moved, "never reached the end");
    assert_eq!(edge_lines(&h).len(), 1);
}

#[test]
fn a_fling_glides_on() {
    let mut h = Harness::new();
    h.frames(2, vec![]);
    fling(&mut h);
    let before = h.app.view.offset().1;
    h.frames(5, vec![]);
    assert!(h.app.view.offset().1 > before);
}

#[test]
fn a_zoom_stops_a_glide() {
    let mut h = Harness::new();
    h.frames(2, vec![]);
    fling(&mut h);
    h.press(egui::Key::Plus, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert_eq!(glide(&h), Vec2::ZERO);
    // The zoom settles; a glide would still be running.
    h.frames(10, vec![]);
    let after = h.app.view.offset();
    h.frames(5, vec![]);
    assert_eq!(h.app.view.offset(), after, "glided on");
}

#[test]
fn a_key_stops_a_glide() {
    let mut h = Harness::new();
    h.frames(2, vec![]);
    fling(&mut h);
    h.press(egui::Key::ArrowDown, Modifiers::NONE);
    h.frames(1, vec![]);
    let after = h.app.view.offset();
    h.frames(5, vec![]);
    assert_eq!(h.app.view.offset(), after, "glided on");
}

#[test]
fn a_thumbnail_click_stops_a_glide() {
    let mut h = with_sidebar(RecordingEngine::default());
    h.frames(3, vec![]);
    fling(&mut h);
    let page = *drawn_pages(&h).last().unwrap();
    click_thumbnail(&mut h, page);
    h.frames(1, vec![]);
    assert_eq!(
        h.app.chosen,
        Some(page),
        "the glide cleared the clicked page"
    );
    let after = h.app.view.offset();
    h.frames(5, vec![]);
    assert_eq!(h.app.view.offset(), after, "glided on");
}

#[test]
fn only_the_primary_button_pans() {
    let mut h = Harness::new();
    h.frames(2, vec![]);
    let at = h.app.last_scroll.unwrap().inner.center();
    for button in [
        egui::PointerButton::Secondary,
        egui::PointerButton::Middle,
        egui::PointerButton::Extra1,
        egui::PointerButton::Extra2,
    ] {
        let before = h.app.view.offset();
        h.drag_with(button, at, vec2(0.0, -120.0));
        h.frames(5, vec![]);
        assert_eq!(h.app.view.offset(), before, "{button:?} panned");
    }
    h.drag(at, vec2(0.0, -120.0));
    assert!(h.app.view.offset().1 > 0.0, "the primary button didn't pan");
}

#[test]
fn arrow_down_scrolls_a_step() {
    let mut h = Harness::new();
    h.frames(2, vec![]);
    h.press(egui::Key::ArrowDown, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(h.app.view.offset().1, noido_core::SCROLL_STEP);
}

#[test]
fn arrows_move_the_cursor_while_searching() {
    let mut h = Harness::new();
    focus_search(&mut h);
    h.press(egui::Key::ArrowDown, Modifiers::NONE);
    h.press(egui::Key::ArrowRight, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(h.app.view.offset(), (0.0, 0.0));
}

#[test]
fn arrows_leave_the_view_while_menu_is_open() {
    let mut h = Harness::new();
    h.click(h.app.bar.menu.center());
    h.frames(2, vec![]);
    assert!(egui::Popup::is_any_open(&h.ctx), "menu not open");
    h.press(egui::Key::ArrowDown, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(h.app.view.offset(), (0.0, 0.0));
}

#[test]
fn arrows_leave_the_view_while_a_widget_has_focus() {
    let mut h = Harness::new();
    h.press(egui::Key::Tab, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.ctx.memory(|m| m.focused().is_some()), "nothing focused");
    h.press(egui::Key::ArrowDown, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(h.app.view.offset(), (0.0, 0.0));
}

/// Tabs to the title bar's sidebar toggle.
fn tab_to_the_sidebar_toggle(h: &mut Harness) {
    let toggle = h.app.bar.sidebar;
    for _ in 0..20 {
        h.press(egui::Key::Tab, Modifiers::NONE);
        let focused = h.ctx.memory(|m| m.focused());
        if focused
            .and_then(|id| h.ctx.read_response(id))
            .map(|r| r.rect)
            == Some(toggle)
        {
            h.frames(1, vec![]);
            return;
        }
    }
    panic!("Tab never reached the sidebar toggle");
}

/// A click leaves an icon button without the keys, even one that had
/// them from Tab: egui lets go of focus only for a click elsewhere,
/// and Space or Enter would press the button again. Neither is one
/// of the app's keys, so nothing else should happen.
#[test]
fn a_clicked_icon_button_does_not_take_space_or_enter() {
    for key in [egui::Key::Space, egui::Key::Enter] {
        for tab_first in [false, true] {
            let mut h = Harness::new();
            if tab_first {
                tab_to_the_sidebar_toggle(&mut h);
            }
            h.click(h.app.bar.sidebar.center());
            h.frames(2, vec![]);
            assert!(h.app.sidebar.open, "the click did not open the sidebar");
            h.press(key, Modifiers::NONE);
            h.frames(2, vec![]);
            assert!(
                h.app.sidebar.open,
                "{key:?} pressed the button again (tab first: {tab_first})"
            );
        }
    }
}

/// A button reached with Tab still presses with Space or Enter.
#[test]
fn an_icon_button_reached_with_tab_presses_with_space_or_enter() {
    for key in [egui::Key::Space, egui::Key::Enter] {
        let mut h = Harness::new();
        tab_to_the_sidebar_toggle(&mut h);
        h.press(key, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.sidebar.open, "{key:?} did not press the button");
    }
}

#[test]
fn alt_arrows_go_back_and_forward_while_a_widget_has_focus() {
    // egui moves focus with plain arrows only: Alt+arrows are Back and
    // Forward still.
    let mut h = Harness::new();
    h.press(egui::Key::End, Modifiers::NONE);
    let last = h.centre().page;
    assert_ne!(last, 0);
    h.press(egui::Key::Tab, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.ctx.memory(|m| m.focused().is_some()), "nothing focused");
    assert!(!h.ctx.text_edit_focused());
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(h.centre().page, 0);
    h.press(egui::Key::ArrowRight, Modifiers::ALT);
    assert_eq!(h.centre().page, last);
}

#[test]
fn alt_arrows_stay_in_a_text_field() {
    // A text field moves by word with them.
    let mut h = Harness::new();
    h.press(egui::Key::End, Modifiers::NONE);
    let last = h.centre().page;
    assert_ne!(last, 0);
    focus_search(&mut h);
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    h.frames(2, vec![]);
    assert_eq!(h.centre().page, last);
    assert!(h.ctx.text_edit_focused());
}

#[test]
fn arrow_that_moves_nothing_keeps_place_at_hit() {
    // Continuous fit width: left and right have nowhere to go.
    let mut h = searching(&more_cats());
    search_for(&mut h, "cat");
    h.press(egui::Key::G, Modifiers::COMMAND);
    // Out of the search field.
    h.click(h.app.last_scroll.unwrap().inner.center());
    h.frames(2, vec![]);
    assert!(!h.ctx.text_edit_focused());
    assert!(h.app.search_state.at_hit);
    h.press(egui::Key::ArrowRight, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.search_state.at_hit);
}

/// What the renders of the pages in `keep` take, as the app counts them.
fn kept_bytes(h: &Harness, keep: &Keep) -> u64 {
    let layout = h.app.view.layout();
    let scale = h.app.view.scale() * h.ctx.pixels_per_point();
    let max_side = render_side_limit(h.ctx.input(|i| i.max_texture_side));
    (0..layout.page_count())
        .filter(|page| keep.contains(*page))
        .map(|page| render_bytes(layout.page_size(page).unwrap(), scale, max_side))
        .sum()
}

#[test]
fn a_default_window_keeps_the_whole_spread_window() {
    // Slow enough that the cheap-document rule leaves it alone.
    let engine = SlowRecordingEngine::default();
    let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
    h.until(|_| engine.0.pages().len() > 1);
    h.frames(2, vec![]);
    let layout = h.app.view.layout();
    let window = window_keep(layout.spread_count(), 0, KEEP);
    let pages = layout.spread_pages(window.start).start..layout.spread_pages(window.end - 1).end;
    assert_eq!(h.app.renderer.keep(), Keep::from(pages));
}

#[test]
fn a_large_window_keeps_what_fits_the_budget() {
    // Slow pages, or the cheap rule answers instead of the budget.
    let engine = SlowRecordingEngine::default();
    let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
    h.size = vec2(1512.0, 982.0);
    h.ctx.set_pixels_per_point(2.0);
    h.until(|_| engine.0.pages().len() > 2);
    h.frames(2, vec![]);
    let keep = h.app.renderer.keep();
    let bytes = kept_bytes(&h, &keep);
    assert!(
        bytes <= PAGE_TEXTURE_BUDGET,
        "{} MB kept against a {} MB budget",
        bytes / (1024 * 1024),
        PAGE_TEXTURE_BUDGET / (1024 * 1024)
    );
    // As far as it goes: one spread more would not fit. `window_bytes`
    // takes the count `window_keep` does, so the kept count is one less
    // than the pages it covers.
    let pages = keep.window.len();
    assert!(
        window_bytes(&h, pages) > PAGE_TEXTURE_BUDGET,
        "kept {pages} pages, and the next window fit too"
    );
    let whole = window_keep(h.app.view.layout().spread_count(), 0, KEEP);
    assert!(
        keep.window.len() < whole.len(),
        "kept {} spreads, the window is {}",
        keep.window.len(),
        whole.len()
    );
}

/// What a window of `spreads` spreads around the first page would take.
fn window_bytes(h: &Harness, spreads: usize) -> u64 {
    let layout = h.app.view.layout();
    let window = window_keep(layout.spread_count(), 0, spreads);
    let pages = layout.spread_pages(window.start).start..layout.spread_pages(window.end - 1).end;
    kept_bytes(h, &Keep::from(pages))
}

#[test]
fn a_tiny_budget_keeps_the_page_and_the_one_beside_it() {
    // Slow pages, so the budget rather than the cheap rule answers.
    let engine = SlowRecordingEngine::default();
    let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app.with_texture_budget(1));
    // A byte holds the page on screen and no other, so the wait is only
    // for the app to be rendering at all; what it keeps is the claim.
    h.until(|_| !engine.0.pages().is_empty());
    h.frames(2, vec![]);
    let keep = h.app.renderer.keep();
    assert_eq!(
        keep,
        Keep::from(0..2),
        "the floor let another page through: {keep:?}"
    );
}

#[test]
fn the_floor_keeps_the_spread_and_its_neighbours() {
    let engine = SlowRecordingEngine::default();
    let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app.with_texture_budget(1));
    go_to(&mut h, 5);
    // The page jumped to is the one a byte can hold, so it is the one
    // that shows the jump was taken.
    h.until(|_| engine.0.pages().iter().any(|&page| page >= 4));
    h.frames(2, vec![]);
    // The focus the app keeps its window around.
    let focus = h
        .app
        .view
        .layout()
        .spread_of(h.app.focus.unwrap_or(pages_shown(&h).start));
    assert!(focus > 1, "not scrolled into the document: focus {focus}");
    let keep = h.app.renderer.keep();
    for spread in focus.saturating_sub(1)..=(focus + 1) {
        let pages = h.app.view.layout().spread_pages(spread);
        for page in pages {
            assert!(
                keep.contains(page),
                "page {} beside focus spread {focus} dropped: {keep:?}",
                page + 1
            );
        }
    }
}

#[test]
fn the_cost_estimate_follows_a_zoom() {
    // 10 ms a megapixel is well inside a frame at this window, and well
    // outside it once a page is zoomed in to six times the pixels.
    let mut h = Harness::build_with(Arc::new(RecordingEngine::default()), |app| {
        app.with_render_cost(10.0)
    });
    h.frames(2, vec![]);
    let close = h.app.renderer.keep();
    assert_eq!(
        close.window.len(),
        2,
        "at a small scale it should keep only what is beside: {close:?}"
    );
    for _ in 0..4 {
        h.press(egui::Key::Plus, Modifiers::COMMAND);
    }
    h.frames(2, vec![]);
    let zoomed = h.app.renderer.keep();
    assert!(
        zoomed.window.len() > 2,
        "kept only {zoomed:?} after zooming in, where a page is slow again"
    );
}

#[test]
fn a_cheap_document_keeps_only_what_is_beside_the_reader() {
    let engine = RecordingEngine::default();
    let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app.with_render_cost(1.0));
    // The cheap rule asks for the two pages beside the reader, so the
    // wait is for those two and the assertion says no other came.
    h.until(|_| engine.pages().contains(&0) && engine.pages().contains(&1));
    assert_eq!(
        engine.pages(),
        std::collections::BTreeSet::from([0, 1]),
        "rendered beyond the window"
    );
    h.frames(2, vec![]);
    assert_eq!(h.app.renderer.keep(), Keep::from(0..2));
}

#[test]
fn renders_stay_within_the_backend_texture_limit() {
    // 1024 is the smallest limit egui's own text atlas takes, and well
    // under a page at this window's fit: without the cap the page would
    // be asked for at about 1130 pixels tall.
    let engine = RecordingEngine::default();
    let mut h = Harness::build_with_limit(Arc::new(engine.clone()), 1024, |app| app);
    h.until(|_| !engine.recorded().is_empty());
    assert!(!engine.recorded().is_empty(), "no page was rendered");
    let layout = h.app.view.layout();
    for (page, scale) in engine.recorded() {
        let size = layout.page_size(page).expect("page in range");
        let side = size.width.max(size.height) * scale;
        assert!(
            side <= 1024.5,
            "page {} rendered {side} pixels on its long side, over the backend's 1024",
            page + 1
        );
    }
}

#[test]
fn a_slow_document_keeps_the_spread_window() {
    let engine = SlowRecordingEngine::default();
    let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
    h.until(|_| engine.0.pages().len() > 2);
    h.frames(2, vec![]);
    let keep = h.app.renderer.keep();
    assert!(
        keep.window.len() > 2,
        "kept only {} spreads of a slow document",
        keep.window.len()
    );
}

#[test]
fn only_kept_pages_are_requested() {
    // A cheap document keeps the two pages beside the reader, while the
    // prefetch reaches six pages past them: a page asked for beyond the
    // window is one the renderer has to drop, and one reaching the engine
    // here is the failure.
    let engine = RecordingEngine::default();
    let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
    h.until(|_| !engine.pages().is_empty());
    h.frames(10, vec![]);
    let keep = h.app.renderer.keep();
    for page in engine.pages() {
        assert!(
            keep.contains(page),
            "page {} rendered but not kept",
            page + 1
        );
    }
}

#[test]
fn dual_paged_prefetches_whole_next_spread() {
    let mut h = Harness::new();
    // Paged first, so continuous mode never rendered the later pages.
    h.press(egui::Key::C, Modifiers::NONE);
    h.press(egui::Key::D, Modifiers::NONE);
    assert_eq!(h.app.view.current_spread(), Some(0));
    let ready = |h: &Harness| (0..4).all(|page| h.app.textures.contains_key(&page));
    h.until(|h| ready(h));
    assert!(ready(&h), "textures: {:?}", h.app.textures.keys());
}

#[test]
fn d_switches_to_dual() {
    let mut h = Harness::new();
    h.press(egui::Key::D, Modifiers::NONE);
    assert!(h.app.view.dual());
    let layout = h.app.view.layout();
    assert!(layout.page_rect(1).unwrap().x > layout.page_rect(0).unwrap().x);
}

#[test]
fn o_puts_page_one_alone_on_the_right() {
    let mut h = Harness::new();
    h.press(egui::Key::D, Modifiers::NONE);
    h.press(egui::Key::O, Modifiers::NONE);
    assert!(!h.app.view.odd_left());
    let layout = h.app.view.layout();
    assert_eq!(layout.spread_pages(0), 0..1);
    assert_eq!(
        layout.page_rect(0).unwrap().x,
        layout.page_rect(2).unwrap().x
    );
    assert!(!h.app.view.state().unwrap().odd_left);
    h.press(egui::Key::O, Modifiers::NONE);
    assert_eq!(h.app.view.layout().spread_pages(0), 0..2);
}

#[test]
fn the_gap_between_rows_follows_the_zoom() {
    let mut h = Harness::new();
    let gap = |h: &Harness| {
        let layout = h.app.view.layout();
        let (above, below) = (layout.page_rect(0).unwrap(), layout.page_rect(1).unwrap());
        below.y - (above.y + above.height)
    };
    // Fit width in a 900-wide window shows the page larger than 100%, so
    // the gap is more than PAGE_GAP and the test would catch a fixed one.
    let scale = h.app.view.scale();
    assert!(scale > 1.0, "scale {scale}");
    let (drawn, wanted) = (gap(&h), noido_core::PAGE_GAP * scale);
    assert!((drawn - wanted).abs() < 0.01, "{drawn} for {wanted}");

    h.press(egui::Key::Plus, Modifiers::COMMAND);
    let zoomed = h.app.view.scale();
    assert!(zoomed > scale, "no zoom: {scale} to {zoomed}");
    let (drawn, wanted) = (gap(&h), noido_core::PAGE_GAP * zoomed);
    assert!((drawn - wanted).abs() < 0.01, "{drawn} for {wanted}");
}

/// Thirty pages in fullscreen, in one column.
fn continuous_fullscreen() -> Harness {
    let mut h = Harness::build_with(Arc::new(BlankEngine30), |app| app);
    h.fullscreen = true;
    h.frames(3, vec![]);
    assert!(h.app.view.continuous());
    h
}

#[test]
fn a_page_turn_in_fullscreen_shows_the_page_number_for_a_while() {
    let mut h = paged_fullscreen();
    assert_eq!(floating_number(&h), None, "before any turn");
    h.press(egui::Key::PageDown, Modifiers::NONE);
    assert_eq!(floating_number(&h).as_deref(), Some("2 / 30"));
    // Low in the middle of the pages, clear of the edge.
    let (at, pages) = (
        h.text_rect("2 / 30").unwrap(),
        h.app.last_scroll.unwrap().inner,
    );
    assert!((at.center().x - pages.center().x).abs() < 1.0, "{at:?}");
    assert!(at.bottom() < pages.bottom() - 10.0, "{at:?} in {pages:?}");
    assert!(at.top() > pages.bottom() - 100.0, "{at:?} in {pages:?}");
    // Read from a distance, so larger than the window's own text.
    let body = egui::TextStyle::Body.resolve(&h.ctx.global_style());
    let row = h.ctx.fonts_mut(|f| f.row_height(&body));
    assert!(at.height() > 1.4 * row, "{at:?}, body row {row}");
    h.frames(50, vec![]);
    assert_eq!(floating_number(&h).as_deref(), Some("2 / 30"));
    // Nothing else moves by now: it asks for the frame its end starts
    // with, and for none before.
    let left = Duration::from_millis(100)..Duration::from_millis(200);
    assert!(left.contains(&h.repaint_delay), "{:?}", h.repaint_delay);
    h.frames(40, vec![]);
    assert_eq!(floating_number(&h), None, "it stayed");
    assert!(h.repaint_delay > Duration::from_secs(1), "it keeps drawing");
}

#[test]
fn another_page_turn_keeps_the_page_number_up() {
    let mut h = paged_fullscreen();
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.frames(50, vec![]);
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.frames(50, vec![]);
    assert_eq!(floating_number(&h).as_deref(), Some("3 / 30"));
}

#[test]
fn the_page_number_fades_out() {
    let mut h = paged_fullscreen();
    h.press(egui::Key::PageDown, Modifiers::NONE);
    // The text's and the pill's, which is the last thing under it.
    let alphas = |h: &Harness| {
        let text = h.text_color("2 / 30")?.a();
        let at = h.text_rect("2 / 30")?;
        let pill = h.shapes.iter().rev().find_map(|c| match &c.shape {
            egui::Shape::Rect(r) if r.rect.contains_rect(at) => Some(r.fill.a()),
            _ => None,
        })?;
        Some((text, pill))
    };
    let (text, pill) = alphas(&h).unwrap();
    assert_eq!(text, 255);
    assert!((100..220).contains(&pill), "the page shows through: {pill}");
    h.frames(67, vec![]);
    let faded = alphas(&h).expect("gone without a fade");
    assert!(0 < faded.0 && faded.0 < text, "{faded:?}");
    assert!(0 < faded.1 && faded.1 < pill, "{faded:?}");
    assert_eq!(h.repaint_delay, Duration::ZERO, "nothing drives the fade");
}

#[test]
fn the_page_number_goes_at_once_with_reduced_motion() {
    let mut h = paged_fullscreen().reduced_motion();
    h.press(egui::Key::PageDown, Modifiers::NONE);
    assert!(floating_number(&h).is_some());
    h.frames(67, vec![]);
    assert_eq!(floating_number(&h), None);
}

#[test]
fn arrows_and_the_wheel_flipping_pages_show_the_page_number() {
    let mut h = paged_fullscreen();
    h.press(egui::Key::ArrowDown, Modifiers::NONE);
    assert_eq!(floating_number(&h).as_deref(), Some("2 / 30"));
    let mut h = paged_fullscreen();
    let step = wheel(
        egui::MouseWheelUnit::Line,
        -1.0,
        egui::MouseWheelSource::Wheel,
    );
    h.frames(1, vec![step]);
    assert_eq!(floating_number(&h).as_deref(), Some("2 / 30"));
}

#[test]
fn jumps_show_the_page_number_in_a_column_too() {
    let mut h = continuous_fullscreen();
    h.press(egui::Key::End, Modifiers::NONE);
    assert_eq!(floating_number(&h).as_deref(), Some("30 / 30"));
    h.frames(120, vec![]);
    assert_eq!(floating_number(&h), None);
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(floating_number(&h).as_deref(), Some("1 / 30"));
}

#[test]
fn page_down_to_another_page_of_a_column_shows_the_page_number() {
    let mut h = continuous_fullscreen();
    for _ in 0..4 {
        h.press(egui::Key::PageDown, Modifiers::NONE);
    }
    let page = h.app.view.centre_page().unwrap();
    assert!(page > 0);
    assert_eq!(floating_number(&h), Some(format!("{} / 30", page + 1)));
}

#[test]
fn scrolling_does_not_show_the_page_number() {
    let mut h = continuous_fullscreen();
    for _ in 0..60 {
        h.press(egui::Key::ArrowDown, Modifiers::NONE);
        assert_eq!(floating_number(&h), None);
    }
    let by_keys = h.app.view.centre_page().unwrap();
    assert!(by_keys > 0, "the arrows reached no other page");
    let centre = h.app.last_scroll.unwrap().inner.center();
    h.frames(1, vec![Event::PointerMoved(centre)]);
    for _ in 0..60 {
        let step = wheel(
            egui::MouseWheelUnit::Point,
            -60.0,
            egui::MouseWheelSource::Trackpad,
        );
        h.frames(1, vec![step]);
        assert_eq!(floating_number(&h), None);
    }
    let by_wheel = h.app.view.centre_page().unwrap();
    assert!(by_wheel > by_keys, "the wheel reached no other page");
}

#[test]
fn zoom_and_layout_do_not_show_the_page_number() {
    let mut h = continuous_fullscreen();
    h.press(egui::Key::End, Modifiers::NONE);
    h.frames(120, vec![]);
    for key in [egui::Key::W, egui::Key::D, egui::Key::C, egui::Key::F] {
        h.press(key, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(floating_number(&h), None, "{key:?}");
    }
}

/// Page Down in a zoomed page goes down the page first.
#[test]
fn a_move_within_the_page_does_not_show_the_page_number() {
    let mut h = paged_fullscreen();
    for _ in 0..5 {
        h.press(egui::Key::Equals, Modifiers::COMMAND);
    }
    let before = h.app.view.offset();
    h.press(egui::Key::PageDown, Modifiers::NONE);
    assert_ne!(h.app.view.offset(), before, "nothing moved");
    assert_eq!(h.app.view.centre_page(), Some(0));
    assert_eq!(floating_number(&h), None);
}

/// The other page of the spread comes to the centre, but none is turned.
#[test]
fn arrows_across_a_zoomed_spread_do_not_show_the_page_number() {
    let mut h = paged_fullscreen();
    h.press(egui::Key::D, Modifiers::NONE);
    for _ in 0..4 {
        h.press(egui::Key::Equals, Modifiers::COMMAND);
    }
    for _ in 0..40 {
        h.press(egui::Key::ArrowLeft, Modifiers::NONE);
    }
    assert_eq!(h.app.view.centre_page(), Some(0));
    for _ in 0..40 {
        h.press(egui::Key::ArrowRight, Modifiers::NONE);
        assert_eq!(floating_number(&h), None);
    }
    assert_eq!(h.app.view.centre_page(), Some(1));
    assert_eq!(h.app.view.current_spread(), Some(0));
}

/// While it is up it says where the reader is, also as they scroll on.
#[test]
fn the_page_number_follows_a_scroll_while_it_is_up() {
    let mut h = continuous_fullscreen();
    h.press(egui::Key::End, Modifiers::NONE);
    for _ in 0..30 {
        h.press(egui::Key::ArrowUp, Modifiers::NONE);
    }
    let page = h.app.view.centre_page().unwrap();
    assert!(page < 29, "the arrows reached no other page");
    assert_eq!(floating_number(&h), Some(format!("{} / 30", page + 1)));
}

#[test]
fn the_page_number_floats_only_in_fullscreen() {
    let mut h = paged_fullscreen();
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.fullscreen = false;
    h.frames(2, vec![]);
    assert_eq!(floating_number(&h), None, "left up in the window");
    h.press(egui::Key::PageDown, Modifiers::NONE);
    assert_eq!(floating_number(&h), None, "the title bar has it");
    // Nor does a turn made in the window show it on the way in.
    h.fullscreen = true;
    h.frames(2, vec![]);
    assert_eq!(floating_number(&h), None);
}

#[test]
fn wheel_step_flips_fitting_page() {
    let mut h = fitted_paged();
    let step = wheel(
        egui::MouseWheelUnit::Line,
        -1.0,
        egui::MouseWheelSource::Wheel,
    );
    h.frames(1, vec![step]);
    assert_eq!(h.app.view.current_spread(), Some(1));
    let back = wheel(
        egui::MouseWheelUnit::Line,
        1.0,
        egui::MouseWheelSource::Wheel,
    );
    h.frames(1, vec![back]);
    assert_eq!(h.app.view.current_spread(), Some(0));
}

#[test]
fn trackpad_flips_after_enough_distance() {
    let mut h = fitted_paged();
    let swipe = |dy| {
        wheel(
            egui::MouseWheelUnit::Point,
            dy,
            egui::MouseWheelSource::Trackpad,
        )
    };
    h.frames(1, vec![swipe(-50.0)]);
    assert_eq!(h.app.view.current_spread(), Some(0));
    h.frames(1, vec![swipe(-100.0)]);
    assert_eq!(h.app.view.current_spread(), Some(1));
}

#[test]
fn momentum_never_flips() {
    let mut h = fitted_paged();
    let coast = wheel(
        egui::MouseWheelUnit::Point,
        -500.0,
        egui::MouseWheelSource::Momentum,
    );
    h.frames(1, vec![coast]);
    assert_eq!(h.app.view.current_spread(), Some(0));
}

/// Cmd as macOS reports it, which makes the wheel zoom.
const CMD: Modifiers = Modifiers {
    alt: false,
    ctrl: false,
    shift: false,
    mac_cmd: true,
    command: true,
};

/// One frame of a trackpad scroll by `dy` points, from `source`.
fn trackpad(h: &mut Harness, phase: egui::TouchPhase, dy: f32, source: MouseWheelSource) {
    let event = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, dy),
        phase,
        source,
        modifiers: h.modifiers,
    };
    h.frames(1, vec![event]);
}

/// A flick with the pointer at `at`, let go: the system coasts on.
fn coast_at(h: &mut Harness, at: egui::Pos2) {
    use egui::TouchPhase::{End, Move, Start};
    h.frames(1, vec![Event::PointerMoved(at)]);
    for (phase, dy) in [(Start, 0.0), (Move, -40.0), (End, 0.0)] {
        trackpad(h, phase, dy, MouseWheelSource::Trackpad);
    }
    trackpad(h, Start, 0.0, MouseWheelSource::Momentum);
    coast_on(h);
}

/// Five more frames of a coast down.
fn coast_on(h: &mut Harness) {
    for _ in 0..5 {
        trackpad(h, egui::TouchPhase::Move, -20.0, MouseWheelSource::Momentum);
    }
    // The view takes egui's offset a frame later.
    h.frames(1, vec![]);
}

/// Thirty pages, coasting under the pointer.
fn coasting() -> Harness {
    let mut h = Harness::build_with(Arc::new(BlankEngine30), |app| app);
    h.frames(2, vec![]);
    let at = h.app.last_scroll.unwrap().inner.center();
    coast_at(&mut h, at);
    let before = h.app.view.offset().1;
    coast_on(&mut h);
    assert_eq!(h.app.view.offset().1, before + 100.0, "no coast");
    h
}

/// Presses `key` in a frame that has some of the coast too.
fn key_in_coast(h: &mut Harness, key: egui::Key, modifiers: Modifiers) {
    let was = std::mem::replace(&mut h.modifiers, modifiers);
    let press = Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    let coast = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -20.0),
        phase: egui::TouchPhase::Move,
        source: MouseWheelSource::Momentum,
        modifiers,
    };
    h.frames(1, vec![press, coast]);
    h.modifiers = was;
    h.frames(2, vec![]);
}

#[test]
fn noido_moving_the_pages_stops_a_coast() {
    for (name, key, modifiers) in [
        ("a key", egui::Key::PageDown, Modifiers::NONE),
        ("a jump", egui::Key::End, Modifiers::NONE),
        ("a jump back", egui::Key::Home, Modifiers::NONE),
        ("a zoom", egui::Key::Plus, CMD),
    ] {
        let mut h = coasting();
        key_in_coast(&mut h, key, modifiers);
        // A zoom settles.
        h.frames(10, vec![]);
        let after = (h.app.view.offset(), h.app.view.scale());
        coast_on(&mut h);
        let now = (h.app.view.offset(), h.app.view.scale());
        assert_eq!(now, after, "{name}: drifted on");
    }
}

/// Not a frame later: the key's own frame has some of the coast.
#[test]
fn a_jump_in_a_coast_lands_where_it_was_going() {
    let mut h = coasting();
    key_in_coast(&mut h, egui::Key::Home, Modifiers::NONE);
    assert_eq!(h.app.view.offset(), (0.0, 0.0));
}

/// From two pages that fit the window to the first of them, which is
/// taller at the window's width: shown from its top, so that only the
/// scale differs.
#[test]
fn a_new_scale_at_the_same_offset_stops_a_coast() {
    let mut h = Harness::build_with(Arc::new(BlankEngine30), |app| app);
    for key in [egui::Key::C, egui::Key::W, egui::Key::D] {
        h.press(key, Modifiers::NONE);
    }
    h.frames(2, vec![]);
    assert!(h.app.view.wheel_flips(), "the pages don't fit");
    let at = h.app.last_scroll.unwrap().inner.center();
    coast_at(&mut h, at);
    let before = pages_place(&h.app.view);
    key_in_coast(&mut h, egui::Key::D, Modifiers::NONE);
    let after = pages_place(&h.app.view);
    assert_eq!((after.0, after.2), (before.0, before.2));
    assert!(after.1 > before.1, "the same scale");
    assert!(!h.app.view.wheel_flips(), "the page fits");
    coast_on(&mut h);
    assert_eq!(pages_place(&h.app.view), after, "drifted on");
}

/// Cmd pressed for the next key while the system still sends the coast.
#[test]
fn a_stopped_coast_does_not_zoom() {
    let mut h = coasting();
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.frames(1, vec![]);
    let after = pages_place(&h.app.view);
    h.modifiers = CMD;
    coast_on(&mut h);
    assert_eq!(pages_place(&h.app.view), after);
    // A pinch is no part of the coast.
    h.frames(1, vec![Event::Zoom(1.5)]);
    assert!(h.app.view.scale() > after.1);
}

/// The native menu's keys come between frames, and a page turned to in
/// paged mode can have the same offset.
#[test]
fn a_page_turned_from_the_menu_stops_a_coast() {
    let mut h = Harness::build_with(Arc::new(BlankEngine30), |app| app);
    h.press(egui::Key::C, Modifiers::NONE);
    h.press(egui::Key::W, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(!h.app.view.wheel_flips(), "the page fits");
    let at = h.app.last_scroll.unwrap().inner.center();
    h.frames(1, vec![Event::PointerMoved(at)]);
    trackpad(
        &mut h,
        egui::TouchPhase::Start,
        0.0,
        MouseWheelSource::Momentum,
    );
    let before = (h.app.view.offset(), h.app.view.current_spread());
    h.app.queue(Action::LastPage);
    h.frames(1, vec![]);
    let after = (h.app.view.offset(), h.app.view.current_spread());
    assert_eq!(after.0, before.0);
    assert_ne!(after.1, before.1);
    coast_on(&mut h);
    assert_eq!(h.app.view.offset(), after.0, "drifted on");
}

/// Fingers on the trackpad scroll again, and so does the coast after.
#[test]
fn the_next_flick_after_a_stopped_coast_scrolls() {
    let mut h = coasting();
    h.press(egui::Key::PageDown, Modifiers::NONE);
    coast_on(&mut h);
    let stopped = h.app.view.offset().1;
    let at = h.app.last_scroll.unwrap().inner.center();
    coast_at(&mut h, at);
    assert_eq!(h.app.view.offset().1, stopped + 140.0);
}

/// Cmd held through a flick: the coast zooms, and is not cut short by
/// the zoom it makes.
#[test]
fn a_coast_that_zooms_goes_on() {
    let mut h = Harness::build_with(Arc::new(BlankEngine30), |app| app);
    h.frames(2, vec![]);
    h.press(egui::Key::PageDown, Modifiers::NONE);
    let at = h.app.last_scroll.unwrap().inner.center();
    h.modifiers = CMD;
    coast_at(&mut h, at);
    // Out, then in, which takes egui's offset some frames to follow.
    for dy in [-20.0, -20.0, 20.0, 20.0, 20.0] {
        let before = h.app.view.scale();
        trackpad(
            &mut h,
            egui::TouchPhase::Move,
            dy,
            MouseWheelSource::Momentum,
        );
        let now = h.app.view.scale();
        assert!((now - before) * dy > 0.0, "stopped: {before} {now}");
        h.frames(3, vec![]);
    }
}

/// The sidebar following the page is none of the pages' coast, nor is
/// a jump of the pages one of the sidebar's.
#[test]
fn a_coast_goes_on_where_noido_moves_only_the_other_part() {
    let mut h = sidebar_on(Arc::new(BlankEngine30));
    let at = h.app.last_scroll.unwrap().inner.center();
    coast_at(&mut h, at);
    let sidebar = h.app.sidebar_view.offset();
    for _ in 0..40 {
        let before = h.app.view.offset().1;
        coast_on(&mut h);
        assert_eq!(h.app.view.offset().1, before + 100.0, "stopped");
    }
    assert!(h.app.sidebar_view.offset() > sidebar, "never followed");

    // The second page's thumbnail is in view: the list stays.
    // The menu's actions move the pages later in the frame than a key.
    for menu in [false, true] {
        let mut h = sidebar_on(Arc::new(BlankEngine30));
        coast_at(&mut h, pos2(100.0, 500.0));
        let pages = h.app.view.offset();
        if menu {
            h.app.queue(Action::ScrollScreenDown);
            h.frames(1, vec![]);
        } else {
            h.press(egui::Key::PageDown, Modifiers::NONE);
        }
        assert_ne!(h.app.view.offset(), pages);
        let before = thumbnails_offset(&h);
        coast_on(&mut h);
        assert_eq!(thumbnails_offset(&h), before + 100.0, "menu: {menu}");
    }
}

#[test]
fn a_sidebar_coast_stops_where_the_list_follows() {
    for (name, mut h, offset, (key, modifiers)) in lists_scrolled_off() {
        let before = offset(&h);
        coast_at(&mut h, pos2(100.0, 500.0));
        assert!(offset(&h) > before, "{name}: no coast");
        h.press(key, modifiers);
        h.frames(1, vec![]);
        let after = offset(&h);
        assert!(after < before - 100.0, "{name} didn't follow: {after}");
        coast_on(&mut h);
        assert_eq!(offset(&h), after, "{name} drifted on");
    }
}

#[test]
fn a_coast_over_a_card_scrolls_on_until_a_jump() {
    let (mut h, _) = selecting();
    h.size = vec2(700.0, 500.0);
    h.press(egui::Key::W, Modifiers::NONE);
    h.press(egui::Key::Home, Modifiers::NONE);
    h.frames(2, vec![]);
    let index = add_spot(&mut h, 0, 2, "short");
    open_card(&mut h, index);
    let controls = controls_of(&h, index);
    let at = controls.text.intersect(controls.card).center();
    hover(&mut h, at);
    trackpad(
        &mut h,
        egui::TouchPhase::Start,
        0.0,
        MouseWheelSource::Momentum,
    );
    // The card moves with its page: small steps keep it under the
    // pointer.
    for _ in 0..4 {
        let before = h.app.view.offset().1;
        trackpad(
            &mut h,
            egui::TouchPhase::Move,
            -2.0,
            MouseWheelSource::Momentum,
        );
        assert_eq!(h.app.view.offset().1, before + 2.0, "stopped");
    }
    h.press(egui::Key::End, Modifiers::NONE);
    h.press(egui::Key::Home, Modifiers::NONE);
    let after = h.app.view.offset();
    coast_on(&mut h);
    assert_eq!(h.app.view.offset(), after, "drifted on");
}

#[test]
fn sideways_scrolling_never_flips() {
    let mut h = fitted_paged();
    let sideways = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(-3.0, 0.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    };
    let shifted = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, -3.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::SHIFT,
    };
    h.frames(1, vec![sideways, shifted]);
    assert_eq!(h.app.view.current_spread(), Some(0));
}

/// On macOS, egui counts Ctrl as the command key, so Ctrl+wheel used to
/// zoom as well as turn the page. Only Mod (Cmd) zooms the document;
/// Ctrl is then a plain wheel and turns the page.
#[test]
fn ctrl_wheel_does_not_zoom_on_macos() {
    let mut h = fitted_paged();
    h.ctx.set_os(egui::os::OperatingSystem::Mac);
    crate::configure_wheel_zoom(&h.ctx);
    let before = h.app.view.scale();
    let step = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, -1.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::NONE
        },
    };
    h.frames(4, vec![step]);
    assert_eq!(h.app.view.scale(), before);
    assert_eq!(h.app.view.current_spread(), Some(1));
}

/// Off macOS the command key is Ctrl, so Ctrl+wheel still zooms.
#[test]
fn ctrl_wheel_zooms_off_macos() {
    let mut h = fitted_paged();
    h.ctx.set_os(egui::os::OperatingSystem::Nix);
    crate::configure_wheel_zoom(&h.ctx);
    let before = h.app.view.scale();
    let step = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, 3.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers {
            ctrl: true,
            command: true,
            ..Modifiers::NONE
        },
    };
    h.frames(4, vec![step]);
    assert!(h.app.view.scale() > before);
}

#[test]
fn mod_wheel_zooms_without_flipping() {
    let mut h = fitted_paged();
    let before = h.app.view.scale();
    let step = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, 3.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers {
            command: true,
            mac_cmd: true,
            ..Modifiers::NONE
        },
    };
    h.frames(4, vec![step]);
    assert!(h.app.view.scale() > before);
    assert_eq!(h.app.view.current_spread(), Some(0));
}

#[test]
fn pinch_zooms() {
    let mut h = fitted_paged();
    let before = h.app.view.scale();
    h.frames(2, vec![Event::Zoom(1.1)]);
    assert!(h.app.view.scale() > before);
}

#[test]
fn wheel_scrolls_tall_page_without_flipping() {
    let mut h = Harness::new();
    h.press(egui::Key::C, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(!h.app.view.wheel_flips());
    let step = wheel(
        egui::MouseWheelUnit::Line,
        -1.0,
        egui::MouseWheelSource::Wheel,
    );
    // egui scrolls the area under the pointer.
    h.frames(1, vec![Event::PointerMoved(pos2(450.0, 500.0))]);
    h.frames(10, vec![step]);
    assert_eq!(h.app.view.current_spread(), Some(0));
    assert!(h.app.view.offset().1 > 0.0);
}

#[test]
fn resize_in_fit_width_keeps_centre() {
    let mut h = Harness::new();
    for _ in 0..3 {
        h.press(egui::Key::PageDown, Modifiers::NONE);
    }
    h.frames(5, vec![]);
    let centre = h.centre();
    h.size = vec2(1300.0, 1000.0);
    h.frames(60, vec![]);
    assert!(
        h.distance_from_centre(centre) < 1.0,
        "drifted {}",
        h.distance_from_centre(centre)
    );
}

/// The same recorder, taking 30 ms a page: a document slow enough to keep
/// a window of renders for.
#[derive(Clone, Default)]
struct SlowRecordingEngine(RecordingEngine);

impl PdfEngine for SlowRecordingEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(self.clone()))
    }
}

impl Document for SlowRecordingEngine {
    fn page_count(&self) -> usize {
        BlankDocument.page_count()
    }
    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        BlankDocument.page_size(page)
    }
    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        tile: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        std::thread::sleep(std::time::Duration::from_millis(30));
        self.0.0.lock().unwrap().push((page, scale));
        BlankDocument.render_tile(page, scale, tile)
    }
}
