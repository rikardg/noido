use super::*;

// Text selection.

#[test]
fn shift_drag_selects_and_does_not_pan() {
    let (mut h, _) = selecting();
    let offset = h.app.view.offset();
    drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
    assert_eq!(selected_on(&h, 0), Some(0..5));
    assert_eq!(h.app.view.offset(), offset);
}

#[test]
fn plain_drag_pans_and_selects_nothing() {
    let (mut h, _) = selecting();
    let offset = h.app.view.offset();
    drag_text(&mut h, 0, (73.0, 300.0), (100.0, 95.0), Modifiers::NONE);
    assert_eq!(h.app.select.selection, None);
    assert_ne!(h.app.view.offset(), offset);
}

#[test]
fn tool_drag_selects_and_shift_drag_pans_keeping_it() {
    let (mut h, _) = selecting();
    h.press(egui::Key::S, Modifiers::NONE);
    drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::NONE);
    assert_eq!(selected_on(&h, 0), Some(0..5));
    let offset = h.app.view.offset();
    drag_text(&mut h, 0, (73.0, 300.0), (100.0, 115.0), Modifiers::SHIFT);
    assert_ne!(h.app.view.offset(), offset);
    assert_eq!(selected_on(&h, 0), Some(0..5));
}

#[test]
fn s_and_the_application_menu_toggle_the_tool() {
    let mut h = Harness::new();
    h.press(egui::Key::S, Modifiers::NONE);
    assert!(h.app.select.tool);
    let entry = noido_core::menu()
        .into_iter()
        .flatten()
        .find(|entry| entry.label == "Select text")
        .unwrap();
    let ctx = h.ctx.clone();
    h.app.apply(&ctx, None, entry.action);
    assert!(!h.app.select.tool);
}

#[test]
fn the_title_bar_has_no_select_tool_button() {
    let mut h = Harness::new();
    h.frames(2, vec![]);
    let gap = h.ctx.global_style().spacing.item_spacing.x;
    let between = h.app.bar.search.min.x - h.app.bar.sidebar.max.x;
    assert!(
        between <= gap + 1.0,
        "the search field starts {between} after the sidebar button, not its {gap} gap: room for another button"
    );
}

#[test]
fn selection_is_drawn() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
    let fill = h
        .ctx
        .global_style()
        .visuals
        .selection
        .bg_fill
        .gamma_multiply(SELECTION_OPACITY);
    let drawn = filled_with(&h, fill);
    let inside = screen_pos(&h, 0, 80.0, 95.0);
    assert!(drawn.iter().any(|r| r.contains(inside)), "{drawn:?}");
}

#[test]
fn esc_clears_selection() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(h.app.select.selection, None);
    assert_eq!(h.app.select.editing, None);

    // With a highlight selected for editing, Esc lets go of it too and
    // leaves the highlight drawn where it is stored.
    select_the_highlight(&mut h);
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(h.app.select.selection, None);
    assert_eq!(h.app.select.editing, None);
    let dark = h.ctx.global_style().visuals.dark_mode;
    let fill = select::highlight_fill(HighlightColour::Yellow, dark);
    let at = screen_pos(&h, 0, 80.0, 95.0);
    assert!(
        filled_with(&h, fill).iter().any(|r| r.contains(at)),
        "the highlight is not drawn at {at:?}"
    );
}

#[test]
fn esc_in_search_field_keeps_selection() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
    focus_search(&mut h);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(1, vec![]);
    assert_eq!(selected_on(&h, 0), Some(0..5));
}

#[test]
fn click_on_pages_clears_selection() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
    let at = screen_pos(&h, 0, 300.0, 400.0);
    h.click(at);
    h.frames(1, vec![]);
    assert_eq!(h.app.select.selection, None);
}

#[test]
fn ibeam_over_text_with_shift() {
    let (mut h, _) = selecting();
    let at = screen_pos(&h, 0, 80.0, 95.0);
    h.modifiers = Modifiers::SHIFT;
    h.frames(2, vec![Event::PointerMoved(at)]);
    assert_eq!(h.cursor, egui::CursorIcon::Text);
    h.modifiers = Modifiers::NONE;
    h.frames(2, vec![Event::PointerMoved(at)]);
    assert_eq!(h.cursor, egui::CursorIcon::Grab);
}

#[test]
fn selection_follows_zoom() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
    h.press(egui::Key::Equals, Modifiers::COMMAND);
    h.frames(3, vec![]);
    let fill = h
        .ctx
        .global_style()
        .visuals
        .selection
        .bg_fill
        .gamma_multiply(SELECTION_OPACITY);
    let inside = screen_pos(&h, 0, 80.0, 95.0);
    let outside = screen_pos(&h, 0, 120.0, 95.0);
    let drawn = filled_with(&h, fill);
    assert!(drawn.iter().any(|r| r.contains(inside)), "{drawn:?}");
    assert!(!drawn.iter().any(|r| r.contains(outside)), "{drawn:?}");
}

#[test]
fn reload_clears_selection() {
    let (mut h, _) = selecting();
    go_to(&mut h, 2);
    h.until(|h| {
        matches!(
            h.app.session.texts().get(2),
            noido_core::PageTextState::Known(_)
        )
    });
    drag_text(&mut h, 2, (73.0, 95.0), (90.0, 95.0), Modifiers::SHIFT);
    assert!(selected_on(&h, 2).is_some());
    h.reload(Arc::new(TextEngine::new(&[&["short"]])), recompiled_key());
    h.frames(3, vec![]);
    assert_eq!(h.app.select.selection, None);
}

/// Presses at page point (`x`, `y`) on page 0 with `modifiers`, moves
/// to screen point `to` and holds there for `frames` frames, then
/// releases. Returns the offset before the release.
fn hold_drag(
    h: &mut Harness,
    (x, y): (f32, f32),
    to: egui::Pos2,
    modifiers: Modifiers,
    frames: usize,
) -> (f32, f32) {
    let from = screen_pos(h, 0, x, y);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    };
    h.modifiers = modifiers;
    h.frames(1, vec![Event::PointerMoved(from)]);
    h.frames(1, vec![button(from, true)]);
    h.frames(1, vec![Event::PointerMoved(from + (to - from) * 0.5)]);
    h.frames(1, vec![Event::PointerMoved(to)]);
    h.frames(frames, vec![]);
    let offset = h.app.view.offset();
    h.frames(1, vec![button(to, false)]);
    h.modifiers = Modifiers::NONE;
    offset
}

#[test]
fn drag_past_bottom_scrolls_and_extends() {
    let (mut h, _) = selecting();
    let before = h.app.view.offset();
    let below = h.app.last_scroll.unwrap().inner.center_bottom() + vec2(0.0, 50.0);
    let after = hold_drag(&mut h, (73.0, 95.0), below, Modifiers::SHIFT, 30);
    assert!(after.1 > before.1 + 100.0, "{before:?} → {after:?}");
    // The drag ran onto the next page, whose far caret waits for that
    // page's text: on a slower machine it lands a frame or two after
    // the button is released, so wait for it rather than assume it.
    h.until(|h| h.app.select.selection.is_some_and(|s| s.carets().is_some()));
    let (start, end) = h
        .app
        .select
        .selection
        .and_then(|s| s.carets())
        .expect("the far end never became a caret");
    assert!(end.page > start.page, "{start:?}..{end:?}");
}

#[test]
fn drag_past_right_edge_scrolls_sideways() {
    let (mut h, _) = selecting();
    for _ in 0..4 {
        h.press(egui::Key::Equals, Modifiers::COMMAND);
    }
    h.frames(3, vec![]);
    let before = h.app.view.offset();
    let inner = h.app.last_scroll.unwrap().inner;
    let right = egui::pos2(inner.right() + 50.0, inner.center().y);
    let at = (inner.left() + 20.0, inner.center().y);
    let p = h
        .app
        .view
        .layout()
        .doc_point(
            at.0 - inner.left() + before.0,
            at.1 - inner.top() + before.1,
        )
        .unwrap();
    let after = hold_drag(&mut h, (p.x, p.y), right, Modifiers::SHIFT, 30);
    assert!(after.0 > before.0 + 100.0, "{before:?} → {after:?}");
}

#[test]
fn no_edge_scroll_when_panning() {
    let (mut h, _) = selecting();
    let below = h.app.last_scroll.unwrap().inner.center_bottom() + vec2(0.0, 50.0);
    let from = screen_pos(&h, 0, 73.0, 400.0);
    h.frames(1, vec![Event::PointerMoved(from)]);
    h.frames(
        1,
        vec![Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
    );
    h.frames(1, vec![Event::PointerMoved(below)]);
    h.frames(3, vec![]);
    let held = h.app.view.offset();
    h.frames(20, vec![]);
    assert_eq!(h.app.view.offset(), held);
}

#[test]
fn copy_event_copies_selection() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.frames(1, vec![Event::Copy]);
    assert_eq!(h.copied, vec!["the cat".to_owned()]);
}

#[test]
fn copy_in_search_field_does_not_copy_selection() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    focus_search(&mut h);
    h.frames(1, vec![Event::Copy]);
    assert!(!h.copied.contains(&"the cat".to_owned()), "{:?}", h.copied);
}

#[test]
fn copy_with_nothing_selected_does_nothing() {
    let (mut h, _) = selecting();
    h.frames(1, vec![Event::Copy]);
    assert!(h.copied.is_empty());
}

#[test]
fn bar_shows_on_release_and_copies() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.frames(1, vec![]);
    let copy = h.text_rect("Copy").expect("the bar shows");
    let line_top = screen_pos(&h, 0, 100.0, 90.4).y;
    assert!(copy.bottom() <= line_top, "{copy:?} above {line_top}");
    h.click(copy.center());
    h.frames(1, vec![]);
    assert_eq!(h.copied, vec!["the cat".to_owned()]);
    assert!(
        h.app.select.selection.is_some(),
        "a click on the bar keeps it"
    );
}

#[test]
fn bar_hidden_while_dragging() {
    let (mut h, _) = selecting();
    let from = screen_pos(&h, 0, 73.0, 95.0);
    let to = screen_pos(&h, 0, 112.0, 95.0);
    h.modifiers = Modifiers::SHIFT;
    h.frames(1, vec![Event::PointerMoved(from)]);
    h.frames(
        1,
        vec![Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::SHIFT,
        }],
    );
    h.frames(2, vec![Event::PointerMoved(to)]);
    assert!(h.text_rect("Copy").is_none());
}

#[test]
fn handle_drag_moves_that_end_with_tool_off() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.frames(1, vec![]);
    let offset = h.app.view.offset();
    let end = h.app.select.handles[1].expect("the end's handle shows");
    let step = screen_pos(&h, 0, 126.0, 95.0).x - screen_pos(&h, 0, 114.0, 95.0).x;
    h.drag(end, vec2(step, 0.0));
    h.frames(1, vec![]);
    assert_eq!(selected_on(&h, 0), Some(0..9));
    assert_eq!(h.app.view.offset(), offset);
}

#[test]
fn arrow_over_a_handle() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.frames(1, vec![]);
    let end = h.app.select.handles[1].expect("the end's handle shows");
    let edge = end + vec2(select::HANDLE_REACH, 0.0);
    h.frames(2, vec![Event::PointerMoved(edge)]);
    assert_eq!(h.cursor, egui::CursorIcon::Default);
    h.modifiers = Modifiers::SHIFT;
    h.frames(2, vec![Event::PointerMoved(end)]);
    assert_eq!(h.cursor, egui::CursorIcon::Default);
    h.modifiers = Modifiers::NONE;
    let away = end + vec2(select::HANDLE_REACH + 2.0, 0.0);
    h.frames(2, vec![Event::PointerMoved(away)]);
    assert_ne!(h.cursor, egui::CursorIcon::Default);
}

#[test]
fn arrow_while_dragging_a_handle() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.frames(1, vec![]);
    let end = h.app.select.handles[1].expect("the end's handle shows");
    let button = |pressed| Event::PointerButton {
        pos: end,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frames(1, vec![Event::PointerMoved(end)]);
    h.frames(1, vec![button(true)]);
    h.frames(2, vec![Event::PointerMoved(end + vec2(0.0, 40.0))]);
    assert_eq!(h.cursor, egui::CursorIcon::Default);
    h.frames(1, vec![button(false)]);
}

#[test]
fn copy_waits_for_unknown_pages() {
    let engine =
        TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated();
    let mut h = searching(&engine);
    let at = |page, char| noido_core::Spot::At(noido_core::Caret { page, char });
    h.app.select.selection = Some(noido_core::Selection {
        anchor: at(0, 0),
        focus: at(1, 3),
    });
    h.frames(1, vec![Event::Copy]);
    assert!(h.copied.is_empty());
    engine.open_gate();
    h.until(|h| !h.copied.is_empty());
    assert_eq!(h.copied, vec!["the cat sat on the mat a d".to_owned()]);
}

#[test]
fn double_click_selects_word_with_tool() {
    let (mut h, _) = selecting();
    h.press(egui::Key::S, Modifiers::NONE);
    click_times(&mut h, (99.0, 95.0), 2, Modifiers::NONE);
    assert_eq!(selected_on(&h, 0), Some(4..7));
}

#[test]
fn triple_click_selects_line_with_shift() {
    let (mut h, _) = selecting();
    click_times(&mut h, (80.0, 115.0), 3, Modifiers::SHIFT);
    assert_eq!(selected_on(&h, 0), Some(12..22));
}

#[test]
fn double_click_with_tool_off_selects_nothing() {
    let (mut h, _) = selecting();
    click_times(&mut h, (99.0, 95.0), 2, Modifiers::NONE);
    assert_eq!(h.app.select.selection, None);
}

#[test]
fn shift_click_extends() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.frames(10, vec![]);
    click_times(&mut h, (127.0, 95.0), 1, Modifiers::SHIFT);
    assert_eq!(selected_on(&h, 0), Some(0..9));
}

#[test]
fn double_and_shift_taps_select() {
    let (mut h, _) = selecting();
    h.press(egui::Key::S, Modifiers::NONE);
    let cat = screen_pos(&h, 0, 99.0, 95.0);
    h.tap(cat);
    h.tap(cat);
    h.frames(1, vec![]);
    assert_eq!(selected_on(&h, 0), Some(4..7));
    past_double_click(&mut h);
    h.modifiers = Modifiers::SHIFT;
    let sat = screen_pos(&h, 0, 127.0, 95.0);
    h.tap(sat);
    h.modifiers = Modifiers::NONE;
    h.frames(1, vec![]);
    assert_eq!(selected_on(&h, 0), Some(4..9));
    // And one tap, off the handles, lets go of it.
    past_double_click(&mut h);
    let off = away(&h);
    h.tap(off);
    h.frames(1, vec![]);
    assert_eq!(h.app.select.selection, None);
}

#[test]
fn shift_click_on_link_extends_and_does_not_follow() {
    let mut h = linking_text();
    // Right to left, so a shift+click to its left extends it: the
    // bar covers the line above, not this one.
    drag_text(&mut h, 0, (130.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
    assert_eq!(selected_on(&h, 0), Some(5..10));
    let at = screen_pos(&h, 0, 75.0, 96.0);
    hover_link(&mut h, at);
    h.frames(10, vec![]);
    click_times(&mut h, (75.0, 96.0), 1, Modifiers::SHIFT);
    assert_eq!(selected_on(&h, 0), Some(1..10));
    assert_eq!(h.app.chosen, None);
}

/// A point on the pages clear of the open main menu, and of any other
/// layer above the pages: searched for, from the bottom left, as the
/// menu's place and size differ by platform (on macOS it sits at the
/// window's right edge, in a taller title bar).
fn clear_of_the_menu(h: &Harness) -> egui::Pos2 {
    let inner = h.app.last_scroll.unwrap().inner.shrink(60.0);
    let steps = |len: f32| (0..=(len / 40.0) as usize).map(|i| i as f32 * 40.0);
    steps(inner.width())
        .flat_map(|dx| steps(inner.height()).map(move |dy| (dx, dy)))
        .map(|(dx, dy)| inner.left_bottom() + vec2(dx, -dy))
        .find(|&at| h.ctx.layer_id_at(at).map(|l| l.order) == Some(egui::Order::Background))
        .expect("the menu covers the pages")
}

#[test]
fn a_drag_with_a_menu_open_pans_and_keeps_the_menu() {
    let mut h = linking_text();
    open_menu(&mut h);
    let at = clear_of_the_menu(&h);
    h.drag(at, vec2(0.0, -80.0));
    h.frames(2, vec![]);
    assert!(egui::Popup::is_any_open(&h.ctx), "menu closed");
    assert_ne!(h.app.view.offset(), (0.0, 0.0));
}

/// With a menu open a click on the pages closes it and a drag pans:
/// the grab hand over text and links, not the I-beam or the hand.
#[test]
fn grab_over_text_and_links_while_a_menu_is_open() {
    let mut h = linking_text();
    h.press(egui::Key::S, Modifiers::NONE);
    let text = screen_pos(&h, 0, 100.0, 116.0);
    let link = screen_pos(&h, 0, 100.0, 96.0);
    h.frames(2, vec![Event::PointerMoved(text)]);
    assert_eq!(h.cursor, egui::CursorIcon::Text);
    hover_link(&mut h, link);
    open_menu(&mut h);
    assert!(egui::Popup::is_any_open(&h.ctx), "menu not open");
    for at in [text, link] {
        h.frames(2, vec![Event::PointerMoved(at)]);
        assert!(egui::Popup::is_any_open(&h.ctx), "menu closed");
        assert_eq!(
            h.ctx.layer_id_at(at).map(|l| l.order),
            Some(egui::Order::Background),
            "under the menu"
        );
        assert_eq!(h.cursor, egui::CursorIcon::Grab, "at {at:?}");
    }
}

#[test]
fn tool_click_on_link_follows() {
    let mut h = linking_text();
    h.press(egui::Key::S, Modifiers::NONE);
    click_link(&mut h, 0, 100.0, 96.0);
    assert_eq!(h.app.chosen, Some(5));
}

#[test]
fn tool_drag_from_link_selects_and_does_not_follow() {
    let mut h = linking_text();
    h.press(egui::Key::S, Modifiers::NONE);
    let at = screen_pos(&h, 0, 73.0, 96.0);
    hover_link(&mut h, at);
    drag_text(&mut h, 0, (73.0, 96.0), (100.0, 96.0), Modifiers::NONE);
    assert_eq!(selected_on(&h, 0), Some(0..5));
    assert_eq!(h.app.chosen, None);
}

#[test]
fn press_on_scroll_bar_neither_selects_nor_clears() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    let bar = scroll_bar_point(&h);
    h.click(bar);
    h.frames(1, vec![]);
    assert_eq!(
        selected_on(&h, 0),
        Some(0..7),
        "a click on the bar keeps it"
    );
    h.press(egui::Key::S, Modifiers::NONE);
    let x = h.app.view.offset().0;
    h.drag(bar, vec2(0.0, 60.0));
    h.frames(1, vec![]);
    assert_eq!(
        selected_on(&h, 0),
        Some(0..7),
        "a drag on the bar doesn't select"
    );
    assert_eq!(h.app.view.offset().0, x);
}

#[test]
fn no_ibeam_over_scroll_bar() {
    let (mut h, _) = selecting();
    h.press(egui::Key::S, Modifiers::NONE);
    let bar = scroll_bar_point(&h);
    h.frames(2, vec![Event::PointerMoved(bar)]);
    assert_ne!(h.cursor, egui::CursorIcon::Text);
}

#[test]
fn new_selection_drops_pending_copy() {
    let engine =
        TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated();
    let mut h = searching(&engine);
    let at = |page, char| noido_core::Spot::At(noido_core::Caret { page, char });
    h.app.select.selection = Some(noido_core::Selection {
        anchor: at(0, 0),
        focus: at(1, 3),
    });
    h.frames(1, vec![Event::Copy]);
    h.app.select.selection = Some(noido_core::Selection {
        anchor: at(0, 4),
        focus: at(0, 7),
    });
    engine.open_gate();
    h.until(|h| {
        matches!(
            h.app.session.texts().get(1),
            noido_core::PageTextState::Known(_)
        )
    });
    h.frames(3, vec![]);
    assert!(h.copied.is_empty(), "{:?}", h.copied);
}

#[test]
fn pending_copy_survives_an_end_being_placed() {
    let engine =
        TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated();
    let mut h = searching(&engine);
    let at = |page, char| noido_core::Spot::At(noido_core::Caret { page, char });
    let waiting = noido_core::Spot::Waiting(noido_core::DocPoint {
        page: 0,
        x: 99.0,
        y: 95.0,
    });
    h.app.select.selection = Some(noido_core::Selection {
        anchor: waiting,
        focus: at(1, 3),
    });
    h.frames(1, vec![Event::Copy]);
    engine.open_gate();
    h.until(|h| !h.copied.is_empty());
    assert_eq!(h.copied, vec!["at sat on the mat a d".to_owned()]);
}

#[test]
fn tool_click_with_a_wobble_on_link_follows_without_selecting() {
    let mut h = linking_text();
    h.press(egui::Key::S, Modifiers::NONE);
    // Just left of a glyph's middle, so the wobble crosses it.
    let at = screen_pos(&h, 0, 104.0, 96.0);
    hover_link(&mut h, at);
    h.drag(at, vec2(5.0, 0.0));
    h.frames(1, vec![]);
    assert_eq!(h.app.select.selection, None);
    assert_eq!(h.app.chosen, Some(5));
}

#[test]
fn drag_without_a_button_held_ends() {
    let (mut h, _) = selecting();
    let origin = screen_pos(&h, 0, 73.0, 95.0);
    h.app.select.drag = Some(select::Drag {
        kind: DragKind::Select,
        origin,
        moved: true,
        started: false,
        handle: None,
        shift: true,
    });
    h.frames(1, vec![Event::PointerMoved(screen_pos(&h, 0, 112.0, 95.0))]);
    h.frames(1, vec![]);
    assert!(h.app.select.drag.is_none());
}

#[test]
fn esc_closing_the_menu_keeps_selection() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.click(h.app.bar.menu.center());
    h.frames(2, vec![]);
    assert!(egui::Popup::is_any_open(&h.ctx), "the menu is open");
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(1, vec![]);
    assert_eq!(selected_on(&h, 0), Some(0..7));
}

#[test]
fn click_on_a_handle_over_a_link_does_not_follow() {
    let engine = TextEngine::new(&[&["first line", "second line"] as &[&str]; 3]).with_links(
        0,
        vec![internal(
            vec![area(60.0, 80.0, 300.0, 60.0)],
            2,
            Some(300.0),
        )],
    );
    let mut h = linking_text_with(engine);
    drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
    let selected = selected_on(&h, 0);
    h.frames(1, vec![]);
    let end = h.app.select.handles[1].expect("the end's handle shows");
    h.frames(3, vec![Event::PointerMoved(end)]);
    assert_eq!(h.cursor, egui::CursorIcon::Default);
    h.click(end);
    h.frames(2, vec![]);
    assert_eq!(h.app.chosen, None);
    assert_eq!(selected_on(&h, 0), selected);
}

/// With the menu open a press on a handle takes no handle: a click
/// there closes the menu and a drag pans, so it shows the grab hand.
#[test]
fn grab_over_a_handle_with_the_menu_open() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.frames(1, vec![]);
    let end = h.app.select.handles[1].expect("the end's handle shows");
    h.click(h.app.bar.menu.center());
    h.frames(2, vec![]);
    assert!(egui::Popup::is_any_open(&h.ctx), "the menu is open");
    h.frames(2, vec![Event::PointerMoved(end)]);
    assert!(egui::Popup::is_any_open(&h.ctx), "the menu closed");
    assert_eq!(h.cursor, egui::CursorIcon::Grab);
}

/// Presses on page 0's text and holds the pointer at `at`; the offsets
/// after each of `seconds` seconds.
fn hold_selecting_at(h: &mut Harness, at: egui::Pos2, seconds: usize) -> Vec<(f32, f32)> {
    let from = screen_pos(h, 0, 73.0, 95.0);
    let button = |pressed| Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::SHIFT,
    };
    h.modifiers = Modifiers::SHIFT;
    h.frames(1, vec![Event::PointerMoved(from)]);
    h.frames(1, vec![button(true)]);
    h.frames(1, vec![Event::PointerMoved(at)]);
    let mut offsets = vec![h.app.view.offset()];
    for _ in 0..seconds {
        h.frames(60, vec![]);
        offsets.push(h.app.view.offset());
    }
    h.frames(1, vec![button(false)]);
    h.modifiers = Modifiers::NONE;
    offsets
}

fn long_selecting() -> Harness {
    let engine = TextEngine::new(&[&["the cat sat", "on the mat"] as &[&str]; 30]);
    let mut h = searching(&engine);
    h.until(|h| {
        matches!(
            h.app.session.texts().get(0),
            noido_core::PageTextState::Known(_)
        )
    });
    h
}

#[test]
fn edge_scroll_speeds_up_while_held() {
    let mut h = long_selecting();
    let edge = h.app.last_scroll.unwrap().inner.center_bottom() - vec2(0.0, 1.0);
    let o = hold_selecting_at(&mut h, edge, 2);
    let (first, second) = (o[1].1 - o[0].1, o[2].1 - o[1].1);
    assert!(first > 0.0, "{o:?}");
    assert!(second > first * 1.5, "{o:?}");
}

#[test]
fn edge_scroll_speed_up_starts_again_after_leaving_the_band() {
    let mut h = long_selecting();
    let inner = h.app.last_scroll.unwrap().inner;
    let edge = inner.center_bottom() - vec2(0.0, 1.0);
    let from = screen_pos(&h, 0, 73.0, 95.0);
    h.modifiers = Modifiers::SHIFT;
    h.frames(1, vec![Event::PointerMoved(from)]);
    h.frames(
        1,
        vec![Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::SHIFT,
        }],
    );
    let second_at = |h: &mut Harness| {
        let start = h.app.view.offset().1;
        h.frames(60, vec![]);
        h.app.view.offset().1 - start
    };
    h.frames(1, vec![Event::PointerMoved(edge)]);
    let first = second_at(&mut h);
    h.frames(1, vec![Event::PointerMoved(inner.center())]);
    h.frames(10, vec![]);
    h.frames(1, vec![Event::PointerMoved(edge)]);
    let again = second_at(&mut h);
    assert!(first > 0.0);
    assert!(again < first * 1.25, "first {first}, again {again}");
}

#[test]
fn colour_swatch_in_bar_creates_highlight_and_selects_it() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    // The new highlight is selected for editing, so the reader can
    // recolour or delete it without clicking it again.
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_eq!(selected_on(&h, 0), Some(0..7));
    assert!(h.app.select.bar_rect.is_some(), "the bar stays open");
    assert!(h.app.select.delete_rect.is_some(), "the bar offers delete");
    // The quote may arrive from the text thread at any time.
    let items: Vec<_> = h
        .app
        .session
        .annotations()
        .items()
        .iter()
        .map(|i| Annotation {
            quote: None,
            record: noido_core::Record::default(),
            ..i.clone()
        })
        .collect();
    assert_eq!(
        items,
        [Annotation::new(
            Caret { page: 0, char: 0 },
            Caret { page: 0, char: 7 },
            HighlightColour::Yellow
        )]
    );
}

#[test]
fn highlight_is_drawn_and_follows_zoom() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    let dark = h.ctx.global_style().visuals.dark_mode;
    let fill = select::highlight_fill(HighlightColour::Yellow, dark);
    let at = screen_pos(&h, 0, 80.0, 95.0);
    assert!(
        filled_with(&h, fill).iter().any(|r| r.contains(at)),
        "not drawn at {at:?}"
    );
    h.press(egui::Key::Equals, Modifiers::COMMAND);
    h.frames(3, vec![]);
    let zoomed = screen_pos(&h, 0, 80.0, 95.0);
    let rects = filled_with(&h, fill);
    assert!(
        rects.iter().any(|r| r.contains(zoomed)),
        "not at {zoomed:?}"
    );
    assert!(!rects.iter().any(|r| r.contains(at)), "still at {at:?}");
}
