use super::*;

#[test]
fn undo_and_redo_highlight_creation() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    assert_eq!(h.app.session.annotations().items().len(), 1);
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert!(h.app.session.annotations().items().is_empty());
    h.press(egui::Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items().len(), 1);
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert!(h.app.session.annotations().items().is_empty());
    h.press(egui::Key::Y, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items().len(), 1);
}

// Editing a highlight.

/// The fill the selection is painted with, at the theme's opacity.
fn selection_fill(h: &Harness) -> Color32 {
    h.ctx
        .global_style()
        .visuals
        .selection
        .bg_fill
        .gamma_multiply(SELECTION_OPACITY)
}

#[test]
fn click_highlight_selects_it_with_tool_off_and_shows_handles_and_delete() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    click_the_highlight(&mut h);
    assert!(!h.app.select.tool, "the select tool is off");
    assert!(
        h.app.select.handles[0].is_some(),
        "the start's handle shows"
    );
    assert!(h.app.select.handles[1].is_some(), "the end's handle shows");
    assert!(h.app.select.delete_rect.is_some(), "the bar offers delete");
    let fill = selection_fill(&h);
    assert!(
        filled_with(&h, fill).is_empty(),
        "the selected highlight is not painted blue"
    );
    let empty = screen_pos(&h, 0, 300.0, 400.0);
    h.click(empty);
    h.frames(1, vec![]);
    assert_eq!(h.app.select.editing, None);
    assert_eq!(h.app.select.selection, None);
}

#[test]
fn click_highlight_selects_it_with_tool_on() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    h.press(egui::Key::S, Modifiers::NONE);
    h.frames(1, vec![]);
    assert!(h.app.select.tool);
    click_the_highlight(&mut h);
    assert_eq!(selected_on(&h, 0), Some(0..7));
}

#[test]
fn bar_hangs_from_the_click_on_a_highlight() {
    // At macOS's text size and Linux's larger one, which makes the bar
    // wider.
    for size in [11.0, 14.67] {
        // A line long enough that a click well into it has room for the
        // bar centred on it, and whose end sits well away from that.
        let line = "the cat sat on the mat by the old door";
        let engine = TextEngine::new(&[&[line, "on the mat"]]);
        let mut h = searching(&engine);
        h.until(|h| {
            matches!(
                h.app.session.texts().get(0),
                noido_core::PageTextState::Known(_)
            )
        });
        text_size(&mut h, size);
        let caret = |char| Caret { page: 0, char };
        h.app.session.annotations_mut().add(Annotation::new(
            caret(0),
            caret(line.len()),
            HighlightColour::Yellow,
        ));
        let click = screen_pos(&h, 0, 75.0, 95.0);
        h.click(click);
        h.frames(1, vec![]);
        assert_eq!(h.app.select.editing, Some(h.id(0)), "{size}");
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        // Hung from the click, the gap above it.
        assert!(
            (bar.bottom() - (click.y - SELECTION_BAR_GAP)).abs() <= 1.0,
            "{size}: the bar {bar:?} does not hang from the click at {click:?}"
        );
        // Centred on the click, or as near the window's left edge as a
        // bar this wide can get.
        assert!(
            (bar.center().x - click.x).abs() <= 3.0 || bar.left() <= 1.0,
            "{size}: the bar {bar:?} is not over the click at {click:?}"
        );
        let line_top = screen_pos(&h, 0, 100.0, 90.4).y;
        assert!(
            bar.bottom() <= line_top,
            "{size}: the bar {bar:?} is not above the line at {line_top}"
        );

        // Further into the highlight there is room to centre it, and the
        // highlight's own end (its right edge) is the wrong place.
        past_double_click(&mut h);
        let into = screen_pos(&h, 0, 200.0, 95.0);
        h.click(into);
        h.frames(1, vec![]);
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        assert!(
            bar.left() > 1.0,
            "{size}: {bar:?} at the window's edge, not centred on {into:?}"
        );
        assert!(
            (bar.center().x - into.x).abs() <= 3.0,
            "{size}: the bar {bar:?} is not over the click at {into:?}"
        );
    }
}

/// The bar is drawn hanging from `at`: the gap above it and centred on
/// it, or as near the window's left edge as a bar this wide can get.
fn assert_bar_hangs_from(h: &Harness, at: egui::Pos2) {
    let bar = h.app.select.bar_rect.expect("the bar is drawn");
    assert!(
        (bar.bottom() - (at.y - SELECTION_BAR_GAP)).abs() <= 1.0,
        "the bar {bar:?} does not hang from {at:?}"
    );
    assert!(
        (bar.center().x - at.x).abs() <= 3.0 || bar.left() <= 1.0,
        "the bar {bar:?} is not over {at:?}"
    );
}

/// The bar is drawn above the selection's first line, centred on `x`
/// or as near the window's left edge as a bar this wide can get.
fn assert_bar_above_the_start(h: &Harness, x: f32) {
    let bar = h.app.select.bar_rect.expect("the bar is drawn");
    let (top, _) = h.app.select.caret_lines[0].expect("the start is placed");
    assert!(
        (bar.bottom() - (top.y - SELECTION_BAR_GAP)).abs() <= 1.0,
        "the bar {bar:?} is not above the start at {top:?}"
    );
    assert!(
        (bar.center().x - x).abs() <= 3.0 || bar.left() <= 1.0,
        "the bar {bar:?} is not over {x}"
    );
}

#[test]
fn clicking_a_highlight_keeps_the_bar_by_the_mouse() {
    let (mut h, _) = selecting();
    let caret = |char| Caret { page: 0, char };
    h.app.session.annotations_mut().add(Annotation::new(
        caret(0),
        caret(21),
        HighlightColour::Yellow,
    ));
    let click = screen_pos(&h, 0, 127.0, 95.0);
    h.click(click);
    h.frames(2, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_bar_hangs_from(&h, click);
}

#[test]
fn bar_goes_above_an_upward_drag() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (130.0, 115.0), (127.0, 95.0), Modifiers::SHIFT);
    h.frames(1, vec![]);
    assert_bar_above_the_start(&h, screen_pos(&h, 0, 127.0, 95.0).x);
}

#[test]
fn bar_goes_above_one_line_at_the_mouses_x() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (73.0, 95.0), (200.0, 95.0), Modifiers::SHIFT);
    h.frames(1, vec![]);
    assert_bar_above_the_start(&h, screen_pos(&h, 0, 200.0, 95.0).x);
}

#[test]
fn bar_goes_above_a_selections_start_handle_let_go() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (73.0, 95.0), (130.0, 95.0), Modifiers::SHIFT);
    h.frames(1, vec![]);
    let knob = h.app.select.handles[0].expect("the start's handle shows");
    let by = vec2(screen_pos(&h, 0, 114.0, 95.0).x - knob.x, 0.0);
    h.drag(knob, by);
    h.frames(2, vec![]);
    assert_bar_above_the_start(&h, (knob + by).x);
}

#[test]
fn bar_goes_above_a_highlights_start_handle_let_go() {
    let (mut h, _) = selecting();
    let caret = |char| Caret { page: 0, char };
    h.app.session.annotations_mut().add(Annotation::new(
        caret(0),
        caret(11),
        HighlightColour::Yellow,
    ));
    h.click(screen_pos(&h, 0, 127.0, 95.0));
    h.frames(1, vec![]);
    let knob = h.app.select.handles[0].expect("the start's handle shows");
    let by = vec2(screen_pos(&h, 0, 114.0, 95.0).x - knob.x, 0.0);
    h.drag(knob, by);
    h.frames(2, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_bar_above_the_start(&h, (knob + by).x);
}

/// The bar is drawn below the selection's last knob, and below the mouse
/// if that is further down, as it is on a handle let go.
fn assert_bar_below_the_end(h: &Harness, mouse: egui::Pos2) {
    let bar = h.app.select.bar_rect.expect("the bar is drawn");
    let (_, bottom) = h.app.select.caret_lines[1].expect("the end is placed");
    let clear = bottom.y.max(mouse.y) + BELOW_END;
    assert!(
        (bar.top() - clear).abs() <= 1.0,
        "the bar {bar:?} is not below the end at {bottom:?} and the mouse at {mouse:?}"
    );
}

/// Over more than one line, which end a handle is decides where the bar
/// goes. On one line it goes above either way.
#[test]
fn bar_goes_above_a_two_line_selections_start_handle_let_go() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (73.0, 95.0), (127.0, 115.0), Modifiers::SHIFT);
    h.frames(2, vec![]);
    let knob = h.app.select.handles[0].expect("the start's handle shows");
    let by = vec2(12.0, 0.0);
    h.drag(knob, by);
    h.frames(2, vec![]);
    assert_bar_above_the_start(&h, (knob + by).x);
}

#[test]
fn bar_goes_below_a_two_line_selections_end_handle_let_go() {
    let (mut h, _) = selecting();
    // Made upwards, so that the end let go of differs from the one before.
    drag_text(&mut h, 0, (127.0, 115.0), (73.0, 95.0), Modifiers::SHIFT);
    h.frames(2, vec![]);
    let knob = h.app.select.handles[1].expect("the end's handle shows");
    let by = vec2(12.0, 0.0);
    h.drag(knob, by);
    h.frames(2, vec![]);
    assert_bar_below_the_end(&h, knob + by);
}

#[test]
fn bar_goes_above_an_end_handle_let_go_across_the_start() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (73.0, 115.0), (127.0, 115.0), Modifiers::SHIFT);
    h.frames(2, vec![]);
    let knob = h.app.select.handles[1].expect("the end's handle shows");
    let to = screen_pos(&h, 0, 100.0, 95.0);
    let by = vec2(to.x - knob.x, to.y - knob.y + 6.0);
    h.drag(knob, by);
    h.frames(2, vec![]);
    assert_eq!(h.app.select.bar_end(), Some(0));
    assert_bar_above_the_start(&h, (knob + by).x);
}

/// A highlight over the two lines, clicked so that its bar is by the mouse.
fn two_line_highlight(h: &mut Harness, click: (f32, f32)) {
    let caret = |char| Caret { page: 0, char };
    h.app.session.annotations_mut().add(Annotation::new(
        caret(0),
        caret(21),
        HighlightColour::Yellow,
    ));
    h.click(screen_pos(h, 0, click.0, click.1));
    h.frames(2, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_eq!(h.app.select.bar_end(), None);
}

#[test]
fn bar_goes_above_a_two_line_highlights_start_handle_let_go() {
    let (mut h, _) = selecting();
    two_line_highlight(&mut h, (120.0, 115.0));
    let knob = h.app.select.handles[0].expect("the start's handle shows");
    let by = vec2(12.0, 0.0);
    h.drag(knob, by);
    h.frames(2, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_bar_above_the_start(&h, (knob + by).x);
}

#[test]
fn bar_goes_below_a_two_line_highlights_end_handle_let_go() {
    let (mut h, _) = selecting();
    two_line_highlight(&mut h, (75.0, 95.0));
    let knob = h.app.select.handles[1].expect("the end's handle shows");
    let by = vec2(-12.0, 0.0);
    h.drag(knob, by);
    h.frames(2, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_bar_below_the_end(&h, knob + by);
}

#[test]
fn a_highlights_handle_pressed_and_let_go_keeps_the_bar_by_the_click() {
    let (mut h, _) = selecting();
    two_line_highlight(&mut h, (75.0, 95.0));
    let before = h.app.select.bar_rect.expect("the bar is drawn");
    let knob = h.app.select.handles[1].expect("the end's handle shows");
    h.click(knob);
    h.frames(2, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_eq!(h.app.select.bar_end(), None);
    assert_eq!(h.app.select.bar_rect, Some(before));
}

#[test]
fn bar_clears_a_knob_scrolled_out_of_view() {
    let engine = TextEngine::new(&[
        &[
            "the cat sat",
            "on the mat",
            "a third one",
            "and a fourth",
            "and a fifth",
        ],
        &["a dog"],
    ]);
    let mut h = searching(&engine);
    h.until(|h| {
        matches!(
            h.app.session.texts().get(0),
            noido_core::PageTextState::Known(_)
        )
    });
    let caret = |char| Caret { page: 0, char };
    h.app.session.annotations_mut().add(Annotation::new(
        caret(0),
        caret(55),
        HighlightColour::Yellow,
    ));
    h.frames(2, vec![]);
    h.click(screen_pos(&h, 0, 80.0, 155.0));
    h.frames(2, vec![]);
    let inner = h.app.last_scroll.unwrap().inner;
    let knob = |h: &Harness| {
        let (_, bottom) = h.app.select.caret_lines[0].expect("the start is placed");
        Rect::from_center_size(
            bottom + vec2(0.0, select::HANDLE_RADIUS),
            Vec2::splat(2.0 * select::HANDLE_RADIUS),
        )
    };
    // The wheel scrolls by what it is asked, with no momentum: the knob's
    // centre just above the view, so no handle shows but its lower part
    // is in view.
    let dy = knob(&h).center().y - (inner.top() - 3.0);
    h.frames(1, vec![Event::PointerMoved(inner.center())]);
    h.frames(
        30,
        vec![wheel(
            egui::MouseWheelUnit::Point,
            -dy,
            egui::MouseWheelSource::Wheel,
        )],
    );
    h.frames(30, vec![]);
    assert!(
        knob(&h).bottom() > inner.top(),
        "the knob is wholly out of view"
    );
    // A click on the highlight where the bar above it just fits in the
    // view, reaching over the knob's lower part.
    let size = h.app.select.bar_size.expect("the bar was measured");
    let click = pos2(
        screen_pos(&h, 0, 80.0, 95.0).x,
        inner.top() + 1.0 + size.y + SELECTION_BAR_GAP,
    );
    assert!(click.y - SELECTION_BAR_GAP - size.y < knob(&h).bottom());
    past_double_click(&mut h);
    h.click(click);
    h.frames(2, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_eq!(h.app.select.handles[0], None);
    let bar = h.app.select.bar_rect.expect("the bar is drawn");
    assert!(
        !bar.intersects(knob(&h)),
        "the bar {bar:?} covers {:?}",
        knob(&h)
    );
}

#[test]
fn a_highlights_handle_let_go_on_its_other_end_leaves_the_bar_where_it_is() {
    let (mut h, _) = selecting();
    two_line_highlight(&mut h, (75.0, 95.0));
    let before = h.app.select.bar_rect.expect("the bar is drawn");
    let from = h.app.select.handles[0].expect("the start's handle shows");
    let to = h.app.select.handles[1].expect("the end's handle shows");
    h.drag(from, to - from);
    h.frames(2, vec![]);
    // Nothing changed: the highlight keeps its range, and the bar its place.
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_eq!(h.app.select.bar_rect, Some(before));
}

#[test]
fn bar_goes_below_a_shift_click_extending_a_selection_downwards() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (150.0, 95.0), (127.0, 95.0), Modifiers::SHIFT);
    past_double_click(&mut h);
    let at = screen_pos(&h, 0, 300.0, 115.0);
    h.modifiers = Modifiers::SHIFT;
    h.click(at);
    h.frames(2, vec![]);
    h.modifiers = Modifiers::NONE;
    assert_bar_below_the_end(&h, at);
}

#[test]
fn bar_goes_below_a_shift_click_extending_a_highlight_downwards() {
    let (mut h, _) = selecting();
    let caret = |char| Caret { page: 0, char };
    h.app.session.annotations_mut().add(Annotation::new(
        caret(0),
        caret(7),
        HighlightColour::Yellow,
    ));
    h.click(screen_pos(&h, 0, 80.0, 95.0));
    h.frames(2, vec![]);
    past_double_click(&mut h);
    let at = screen_pos(&h, 0, 300.0, 115.0);
    h.modifiers = Modifiers::SHIFT;
    h.click(at);
    h.frames(2, vec![]);
    h.modifiers = Modifiers::NONE;
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_bar_below_the_end(&h, at);
}

#[test]
fn bar_goes_above_a_shift_click_extending_a_highlight_upwards() {
    let (mut h, _) = selecting();
    let caret = |char| Caret { page: 0, char };
    // Only the second line.
    h.app.session.annotations_mut().add(Annotation::new(
        caret(12),
        caret(21),
        HighlightColour::Yellow,
    ));
    h.click(screen_pos(&h, 0, 110.0, 115.0));
    h.frames(2, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    past_double_click(&mut h);
    let at = screen_pos(&h, 0, 300.0, 95.0);
    h.modifiers = Modifiers::SHIFT;
    h.click(at);
    h.frames(2, vec![]);
    h.modifiers = Modifiers::NONE;
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_bar_above_the_start(&h, at.x);
}

#[test]
fn a_handle_pressed_and_let_go_leaves_the_bar_where_it_is() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (130.0, 115.0), (127.0, 95.0), Modifiers::SHIFT);
    h.frames(1, vec![]);
    let before = h.app.select.bar_rect.expect("the bar is drawn");
    let knob = h.app.select.handles[1].expect("the end's handle shows");
    h.click(knob);
    h.frames(2, vec![]);
    assert_eq!(h.app.select.bar_rect, Some(before));
}

#[test]
fn bar_goes_above_a_double_click() {
    let (mut h, _) = selecting();
    click_times(&mut h, (127.0, 95.0), 2, Modifiers::SHIFT);
    assert_eq!(selected_on(&h, 0), Some(8..11));
    h.frames(1, vec![]);
    assert_bar_above_the_start(&h, screen_pos(&h, 0, 127.0, 95.0).x);
}

#[test]
fn bar_goes_above_a_triple_click() {
    let (mut h, _) = selecting();
    click_times(&mut h, (127.0, 95.0), 3, Modifiers::SHIFT);
    assert_eq!(selected_on(&h, 0).map(|r| r.start), Some(0));
    h.frames(1, vec![]);
    assert_bar_above_the_start(&h, screen_pos(&h, 0, 127.0, 95.0).x);
}

#[test]
fn bar_goes_above_a_shift_click_on_the_first_line() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (73.0, 115.0), (100.0, 115.0), Modifiers::SHIFT);
    past_double_click(&mut h);
    // Off to the side of the bar, which would take the press.
    let at = screen_pos(&h, 0, 300.0, 95.0);
    h.modifiers = Modifiers::SHIFT;
    h.click(at);
    h.frames(2, vec![]);
    h.modifiers = Modifiers::NONE;
    assert_bar_above_the_start(&h, at.x);
}

#[test]
fn no_bar_after_a_double_click_on_a_page_without_text() {
    let engine = TextEngine::new(&[&[]]);
    let mut h = searching(&engine);
    h.until(|h| {
        matches!(
            h.app.session.texts().get(0),
            noido_core::PageTextState::Known(_)
        )
    });
    click_times(&mut h, (300.0, 400.0), 2, Modifiers::SHIFT);
    h.frames(1, vec![]);
    assert_eq!(h.app.select.selection, None);
    assert_eq!(h.app.select.bar_rect, None);
}

#[test]
fn bar_stays_in_view_when_a_drag_is_released_past_the_windows_edge() {
    let (mut h, _) = selecting();
    let inner = h.app.last_scroll.unwrap().inner;
    let from = screen_pos(&h, 0, 73.0, 95.0);
    h.modifiers = Modifiers::SHIFT;
    h.drag(from, pos2(from.x + 200.0, inner.bottom() + 200.0) - from);
    h.modifiers = Modifiers::NONE;
    // The drag ran onto the next page; the bar waits for its text.
    h.until(|h| h.app.select.selection.is_some_and(|s| s.carets().is_some()));
    h.frames(2, vec![]);
    let bar = h.app.select.bar_rect.expect("the bar is drawn");
    assert!(
        inner.contains_rect(bar),
        "the bar {bar:?} is not within the view {inner:?}"
    );
}

#[test]
fn panning_leaves_the_bar_on_its_page_point() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (73.0, 115.0), (127.0, 115.0), Modifiers::SHIFT);
    h.frames(1, vec![]);
    let offset = h.app.view.offset();
    drag_text(&mut h, 0, (300.0, 400.0), (300.0, 370.0), Modifiers::NONE);
    h.frames(1, vec![]);
    assert_ne!(h.app.view.offset(), offset, "the drag did not pan");
    let bar_at = h.app.select.bar_at.expect("the bar has its point");
    let point = screen_pos(&h, 0, 127.0, 115.0);
    assert!(
        (bar_at - point).length() <= 1.0,
        "the bar hangs from {bar_at:?}, not its page point at {point:?}"
    );
}

/// The knob of each end is free of the bar.
fn assert_bar_clears_the_handles(h: &Harness) {
    let bar = h.app.select.bar_rect.expect("the bar is drawn");
    for knob in h.app.select.handles.into_iter().flatten() {
        let knob = Rect::from_center_size(knob, Vec2::splat(2.0 * select::HANDLE_RADIUS));
        assert!(!bar.intersects(knob), "the bar {bar:?} covers {knob:?}");
    }
}

/// The bar below the selection has its top this far under the end's
/// caret, or the mouse past it: past the knob and the gap.
const BELOW_END: f32 = 2.0 * select::HANDLE_RADIUS + SELECTION_BAR_GAP;

#[test]
fn bar_goes_past_a_mouse_let_go_below_the_text() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (73.0, 95.0), (130.0, 160.0), Modifiers::SHIFT);
    h.frames(2, vec![]);
    // Let go in the blank below the text: past the mouse too, so a
    // click where it let go does not land on the bar.
    let mouse = screen_pos(&h, 0, 130.0, 160.0);
    let bar = h.app.select.bar_rect.expect("the bar is drawn");
    assert!(
        (bar.top() - (mouse.y + BELOW_END)).abs() <= 1.0,
        "the bar {bar:?} is not below the mouse at {mouse:?}"
    );
}

#[test]
fn bar_goes_below_a_drag_down() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (73.0, 95.0), (127.0, 115.0), Modifiers::SHIFT);
    h.frames(2, vec![]);
    let bar = h.app.select.bar_rect.expect("the bar is drawn");
    let (_, bottom) = h.app.select.caret_lines[1].expect("the end is placed");
    assert!(
        (bar.top() - (bottom.y + BELOW_END)).abs() <= 1.0,
        "the bar {bar:?} is not below the end at {bottom:?}"
    );
}

#[test]
fn bar_goes_below_a_drag_down_at_any_zoom() {
    let (mut h, _) = selecting();
    // Zoomed out until the first line's knob reaches the second line.
    for _ in 0..4 {
        h.press(egui::Key::Minus, Modifiers::COMMAND);
        h.frames(3, vec![]);
    }
    assert!(h.app.view.layout().scale() < 0.7, "not zoomed out enough");
    // Zooming moved the page: back to its top, for the lines to be in view.
    h.frames(1, vec![Event::PointerMoved(pos2(600.0, 700.0))]);
    h.frames(
        2,
        vec![wheel(
            egui::MouseWheelUnit::Point,
            2000.0,
            egui::MouseWheelSource::Wheel,
        )],
    );
    drag_text(&mut h, 0, (73.0, 95.0), (127.0, 115.0), Modifiers::SHIFT);
    h.frames(2, vec![]);
    let bar = h.app.select.bar_rect.expect("the bar is drawn");
    let (_, bottom) = h.app.select.caret_lines[1].expect("the end is placed");
    assert!(
        bar.top() > bottom.y,
        "the bar {bar:?} is not below the end at {bottom:?}"
    );
}

#[test]
fn clicking_a_highlight_moves_the_bar_off_a_handle_it_would_cover() {
    let (mut h, _) = selecting();
    let caret = |char| Caret { page: 0, char };
    h.app.session.annotations_mut().add(Annotation::new(
        caret(0),
        caret(21),
        HighlightColour::Yellow,
    ));
    // On the second line, the bar over the mouse lands on the first's knob.
    h.click(screen_pos(&h, 0, 110.0, 115.0));
    h.frames(2, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_bar_clears_the_handles(&h);
    let bar = h.app.select.bar_rect.expect("the bar is drawn");
    let (_, bottom) = h.app.select.caret_lines[1].expect("the end is placed");
    assert!(
        (bar.top() - (bottom.y + BELOW_END)).abs() <= 1.0,
        "the bar {bar:?} is not below the end at {bottom:?}"
    );
}

#[test]
fn bar_is_placed_with_its_measured_size() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.frames(2, vec![]);
    let drawn = h.app.select.bar_rect.expect("the bar is drawn");
    assert_eq!(h.app.select.bar_size, Some(drawn.size()));
    // Told it is far wider, it is pushed that far in from the window's
    // edge, for the frame until it measures itself again.
    h.app.select.bar_size = Some(vec2(800.0, drawn.height()));
    h.frames(1, vec![]);
    let pushed = h.app.select.bar_rect.expect("the bar is drawn");
    assert!(
        (pushed.center().x - 400.0).abs() <= 1.0,
        "the bar {pushed:?} did not go by its size"
    );
    h.frames(1, vec![]);
    assert_eq!(h.app.select.bar_rect, Some(drawn));
}

#[test]
fn making_a_highlight_leaves_the_bar_where_it_is() {
    let (mut h, _) = selecting();
    drag_text(&mut h, 0, (130.0, 115.0), (127.0, 95.0), Modifiers::SHIFT);
    h.frames(1, vec![]);
    let before = h.app.select.bar_rect.expect("the bar is drawn");
    let swatch = h.app.select.swatches[0].expect("the bar offers the colours");
    h.click(swatch.center());
    h.frames(2, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_eq!(h.app.select.bar_rect, Some(before));
}

#[test]
fn bar_follows_the_clicked_line_when_the_view_moves() {
    let (mut h, _) = selecting();
    let caret = |char| Caret { page: 0, char };
    h.app.session.annotations_mut().add(Annotation::new(
        caret(0),
        caret(11),
        HighlightColour::Yellow,
    ));
    let click = screen_pos(&h, 0, 75.0, 95.0);
    h.click(click);
    h.frames(1, vec![]);
    let before = h.app.select.bar_rect.expect("the bar is drawn");
    assert!(
        (before.bottom() - (click.y - SELECTION_BAR_GAP)).abs() <= 1.0,
        "the bar {before:?} does not hang from the click at {click:?}"
    );

    // Move the view under the bar: the page point clicked moves on
    // screen, and the bar goes with it.
    h.frames(1, vec![Event::PointerMoved(pos2(450.0, 500.0))]);
    h.frames(
        1,
        vec![wheel(
            egui::MouseWheelUnit::Point,
            -60.0,
            egui::MouseWheelSource::Wheel,
        )],
    );
    h.frames(2, vec![]);
    let now = screen_pos(&h, 0, 75.0, 95.0);
    let after = h.app.select.bar_rect.expect("the bar is still drawn");
    assert_ne!(
        after.bottom(),
        before.bottom(),
        "the page did not move: {now:?} is still at the click {click:?}"
    );
    assert!(
        (after.bottom() - (now.y - SELECTION_BAR_GAP)).abs() <= 1.0,
        "the bar {after:?} is not above the clicked line now at {now:?}"
    );
}

#[test]
fn bar_hides_when_the_clicked_line_leaves_the_view() {
    let (mut h, _) = selecting();
    let caret = |char| Caret { page: 0, char };
    h.app.session.annotations_mut().add(Annotation::new(
        caret(0),
        caret(11),
        HighlightColour::Yellow,
    ));
    h.click(screen_pos(&h, 0, 75.0, 95.0));
    h.frames(1, vec![]);
    assert!(h.app.select.bar_rect.is_some(), "the bar is drawn");

    // Scrolled well past the clicked line, the bar goes with it and
    // out of the viewport.
    h.frames(1, vec![Event::PointerMoved(pos2(450.0, 500.0))]);
    h.frames(
        2,
        vec![wheel(
            egui::MouseWheelUnit::Point,
            -3000.0,
            egui::MouseWheelSource::Wheel,
        )],
    );
    assert!(
        h.app.select.bar_rect.is_none(),
        "the bar is still drawn at {:?}",
        h.app.select.bar_rect
    );

    // Back at the top, the bar hangs from the click again.
    for _ in 0..5 {
        h.frames(1, vec![Event::PointerMoved(pos2(450.0, 500.0))]);
        h.frames(
            2,
            vec![wheel(
                egui::MouseWheelUnit::Point,
                2000.0,
                egui::MouseWheelSource::Wheel,
            )],
        );
    }
    let bar = h.app.select.bar_rect.expect("the bar is back");
    let click = screen_pos(&h, 0, 75.0, 95.0);
    assert!(
        (bar.bottom() - (click.y - SELECTION_BAR_GAP)).abs() <= 1.0,
        "the bar {bar:?} is not above the click now at {click:?}"
    );
}

#[test]
fn copy_in_the_bar_keeps_the_highlight_selected() {
    let (mut h, _) = selecting();
    select_the_highlight(&mut h);
    let copy = h.text_rect("Copy").expect("the bar shows Copy");
    h.click(copy.center());
    h.frames(1, vec![]);
    assert_eq!(h.copied, vec!["the cat".to_owned()]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_eq!(selected_on(&h, 0), Some(0..7));
    assert!(h.app.select.bar_rect.is_some(), "the bar stays open");
}

#[test]
fn the_bar_and_its_swatches_are_bigger() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.frames(1, vec![]);
    let bar = h.app.select.bar_rect.expect("the bar is drawn");
    // The sizes as literals: a test against the constants would pass
    // whatever they were shrunk to.
    for swatch in h.app.select.swatches {
        let swatch = swatch.expect("the bar offers the colours");
        assert!(
            swatch.width() >= 27.0 && swatch.height() >= 27.0,
            "the swatch {swatch:?} is smaller than 27 points"
        );
    }
    assert!(
        bar.height() >= 48.0,
        "the bar is {} tall, not 48: {bar:?}",
        bar.height()
    );
}

#[test]
fn the_bar_keeps_its_delete_button_until_there_is_a_highlight() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.frames(1, vec![]);
    let fresh = h.app.select.bar_rect.expect("the bar is drawn");
    // The button is there from the start, disabled, so the bar does
    // not widen under the pointer once a highlight is made.
    let delete = h
        .app
        .select
        .delete_rect
        .expect("the bar offers Delete before a highlight exists");
    h.click(delete.center());
    h.frames(1, vec![]);
    assert!(
        h.app.session.annotations().items().is_empty(),
        "a disabled Delete acted"
    );
    assert_eq!(selected_on(&h, 0), Some(0..7));
    assert!(h.app.select.delete_rect.is_some(), "the bar stays open");

    let swatch = h.app.select.swatches[0].expect("the bar offers the colours");
    h.click(swatch.center());
    h.frames(1, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    let made = h.app.select.bar_rect.expect("the bar is still drawn");
    assert_eq!(
        made.width(),
        fresh.width(),
        "the bar changed width when the highlight was made: {fresh:?} then {made:?}"
    );
}

#[test]
fn the_bar_offers_a_swatch_for_every_colour() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.frames(1, vec![]);
    assert!(
        h.app.select.swatches.iter().all(Option::is_some),
        "the bar leaves a colour out: {:?}",
        h.app.select.swatches
    );
}

#[test]
fn the_bar_rings_the_swatch_of_the_selected_colour() {
    let (mut h, _) = selecting();
    // The light theme's selection text is as white as the bar: the ring
    // is in the text's own colour.
    h.ctx.set_theme(egui::ThemePreference::Light);
    // Not Yellow: the first swatch, which a bar that always rings the
    // first one would still get right.
    highlight_the_cat_in(&mut h, HighlightColour::Blue);
    click_the_highlight(&mut h);
    // The bar fades in; let it reach full strength before reading it.
    h.frames(20, vec![]);
    let ring = h.ctx.global_style().visuals.text_color();
    let ringed = |h: &Harness, colour: HighlightColour| {
        let index = HighlightColour::ALL
            .iter()
            .position(|c| *c == colour)
            .expect("the colour is offered");
        let swatch = h.app.select.swatches[index].expect("the bar offers the colours");
        stroked_circles(h, ring)
            .iter()
            .any(|(centre, radius)| swatch.contains(*centre) && *radius > select::SWATCH_RADIUS)
    };
    assert!(ringed(&h, HighlightColour::Blue), "blue is ringed");
    assert!(!ringed(&h, HighlightColour::Yellow), "yellow is not ringed");
    assert!(!ringed(&h, HighlightColour::Green), "green is not ringed");
}

#[test]
fn hovering_a_swatch_names_its_colour() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.frames(1, vec![]);
    // The names as literals: a mis-mapped colour_name would still match
    // itself, so two colours sharing a name must fail here.
    let names = ["Yellow", "Green", "Blue", "Pink", "Purple"];
    for ((index, colour), name) in HighlightColour::ALL.into_iter().enumerate().zip(names) {
        let swatch = h.app.select.swatches[index].expect("the bar offers the colours");
        h.frames(1, vec![Event::PointerMoved(swatch.center())]);
        h.frames(40, vec![]);
        let Some(tip) = h.text_rect(name) else {
            panic!("{colour:?} is not named {name:?}");
        };
        // The bar sits over the selection, so a tooltip under the swatch
        // lands on the pointer and is unreadable.
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        assert!(
            tip.bottom() <= bar.top() + 0.5,
            "{name:?}'s tooltip {tip:?} is not above the bar {bar:?} (0.5px rounding allowed)"
        );
    }
}

#[test]
fn drag_highlight_handle_resizes_it_and_undoes_in_one_step() {
    let (mut h, _) = selecting();
    select_the_highlight(&mut h);
    let end = h.app.select.handles[1].expect("the end's handle shows");
    let step = screen_pos(&h, 0, 126.0, 95.0).x - screen_pos(&h, 0, 114.0, 95.0).x;
    h.drag(end, vec2(step, 0.0));
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items()[0].span().1.char, 9);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items()[0].span().1.char, 7);
    assert_eq!(h.app.session.annotations().items()[0].span().0.char, 0);
    assert_eq!(h.app.select.editing, None);
}

/// Past a line's end inside a paragraph there is only the space that the
/// line is broken at, which has no width: no highlight.
#[test]
fn a_handle_let_go_past_the_line_leaves_both_at_the_highlight() {
    let words = "Some words that go on until the line is full. ";
    let bytes = markdown_bytes(&words.repeat(20));
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = markdown_harness(&bytes, dir.path());
    let noido_core::PageTextState::Known(text) = h.app.session.texts().get(0) else {
        panic!("no text");
    };
    let line = text.text().lines().next().unwrap().trim_end();
    let word = line.rsplit(' ').next().unwrap();
    let (end, chars) = (line.chars().count(), word.chars().count());
    let caret = |char| noido_core::Caret { page: 0, char };
    let ends = (caret(end - chars), caret(end));
    let rect = text.rects(end - chars..end)[0];
    let middle = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
    let texts = h.app.session.texts();
    let made = Annotation::from_carets(
        ends.0,
        ends.1,
        HighlightColour::Yellow,
        &h.app.locations,
        |page| texts.get(page),
    );
    let made = made.unwrap();
    h.app.session.annotations_mut().add(made.clone());
    h.frames(2, vec![]);
    h.click(screen_pos(&h, 0, middle.0, middle.1));
    h.frames(1, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    let start = h.app.select.handles[0].expect("the start's handle shows");
    let across = screen_pos(&h, 0, rect.x + rect.width + 30.0, middle.1).x;
    h.drag(start, vec2(across - start.x, 0.0));
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items()[0].span(), made.span());
    let selected = h.app.select.selection.and_then(|s| s.carets());
    assert_eq!(selected, Some(ends));
}

/// Two short pages, both in view, their second's text held back; the
/// highlight on page 0 is selected for editing and its end's handle is
/// let go of on page 1, so both ends wait for page 1's text. Returns
/// the point the end was placed from, and where the pointer let go.
fn highlight_let_go_on_a_waiting_page() -> (Harness, TextEngine, noido_core::DocPoint, egui::Pos2) {
    let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"]])
        .with_sizes(vec![
            Size {
                width: 612.0,
                height: 300.0,
            };
            2
        ])
        .gated_pages(&[1]);
    let mut h = searching(&engine);
    h.until(|h| {
        matches!(
            h.app.session.texts().get(0),
            noido_core::PageTextState::Known(_)
        )
    });
    assert!(
        matches!(
            h.app.session.texts().get(1),
            noido_core::PageTextState::Unknown
        ),
        "page 1's text is still to come"
    );
    select_the_highlight(&mut h);
    let end = h.app.select.handles[1].expect("the end's handle shows");
    let to = screen_pos(&h, 1, 95.0, 110.0);
    h.frames(1, vec![Event::PointerMoved(end)]);
    h.frames(
        1,
        vec![Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
    );
    h.frames(1, vec![Event::PointerMoved(to)]);
    let Some(noido_core::Spot::Waiting(point)) = h.app.select.selection.map(|s| s.focus) else {
        panic!("the end waits: {:?}", h.app.select.selection);
    };
    assert_eq!(point.page, 1, "the end is on the page without text");
    h.frames(
        1,
        vec![Event::PointerButton {
            pos: to,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    h.frames(1, vec![]);
    assert_eq!(
        h.app.session.annotations().items()[0].span().1.char,
        7,
        "the highlight keeps its range until the text says what it is"
    );
    (h, engine, point, to)
}

/// An end let go of on a page whose text is still to come keeps the
/// resize: the highlight takes the dragged range when the text arrives,
/// rather than keeping its stored one and forgetting the drag.
#[test]
fn a_highlights_end_let_go_while_its_text_waits_is_kept() {
    let (mut h, engine, point, _) = highlight_let_go_on_a_waiting_page();
    engine.open_gate();
    h.until(|h| {
        matches!(
            h.app.session.texts().get(1),
            noido_core::PageTextState::Known(_)
        )
    });
    h.frames(2, vec![]);
    let noido_core::Spot::At(caret) = noido_core::spot_at(
        h.app.view.layout().page_size(point.page),
        point,
        h.app.session.texts().get(1),
    ) else {
        panic!("page 1's text came; the end is placed");
    };
    assert_eq!(caret.page, 1);
    assert_eq!(
        h.app.session.annotations().items()[0].span().1,
        noido_engine::Location {
            part: 1,
            char: caret.char,
        },
        "the resize landed once the text came"
    );
}

/// While an end waits for its page's text, the highlight keeps showing
/// the range it has, and its bar stays where the drag let go, rather
/// than both vanishing until the text comes.
#[test]
fn a_highlight_whose_end_waits_keeps_its_range_and_bar() {
    let (h, engine, _point, at) = highlight_let_go_on_a_waiting_page();
    assert!(
        h.app.select.selection.is_some_and(|s| s.carets().is_none()),
        "the end is still waiting: nothing here is under test otherwise"
    );
    let dark = h.ctx.global_style().visuals.dark_mode;
    let fill = select::highlight_fill(HighlightColour::Yellow, dark);
    let shown = screen_pos(&h, 0, 85.0, 95.0);
    assert!(
        filled_with(&h, fill).iter().any(|r| r.contains(shown)),
        "the highlight is not drawn at {shown:?} while its end waits"
    );
    let bar_at = h
        .app
        .select
        .bar_at
        .expect("the bar hangs from where the drag let go");
    assert!(
        (bar_at - at).length() < 0.5,
        "the bar is at {bar_at:?}, not where the drag let go, {at:?}"
    );
    engine.open_gate();
}

/// Turning a page whose text is still to come moves the end waiting on
/// it with the page: when the text comes, the end lands at the caret
/// under where the mouse let go on the page as it is now, not under the
/// point it was on before the turn.
#[test]
fn a_waiting_end_moves_with_its_page_turned() {
    let (mut h, engine, point, _) = highlight_let_go_on_a_waiting_page();
    let engine_size = Size {
        width: 612.0,
        height: 300.0,
    };
    let old = h.app.transforms.get(1);
    h.app.set_rotation(1, noido_core::Rotation::R90);
    h.frames(1, vec![]);
    let new = h.app.transforms.get(1);
    assert_eq!(new.rotation, noido_core::Rotation::R90, "page 1 turned");
    assert!(
        h.app.select.selection.is_some_and(|s| s.carets().is_none()),
        "the end still waits: nothing here is under test otherwise"
    );
    let moved = noido_core::PageTransform::remap(
        noido_engine::Point {
            x: point.x,
            y: point.y,
        },
        old,
        new,
        engine_size,
    );
    let remapped = noido_core::DocPoint {
        x: moved.x,
        y: moved.y,
        ..point
    };
    engine.open_gate();
    h.until(|h| {
        matches!(
            h.app.session.texts().get(1),
            noido_core::PageTextState::Known(_)
        )
    });
    h.frames(2, vec![]);
    let placed = |p: noido_core::DocPoint| match noido_core::spot_at(
        h.app.view.layout().page_size(p.page),
        p,
        h.app.session.texts().get(1),
    ) {
        noido_core::Spot::At(caret) => caret,
        other => panic!("page 1's text came, so a point on it places: {other:?}"),
    };
    let stale = placed(point);
    let here = placed(remapped);
    assert_ne!(
        stale, here,
        "the turn must move the caret the point lands at"
    );
    assert_eq!(
        h.app.session.annotations().items()[0].span().1,
        noido_engine::Location {
            part: 1,
            char: here.char,
        },
        "the resize lands under the pointer on the turned page, \
             not at {stale:?} from before the turn"
    );
}

/// A highlight's handle dragged off a page leaves nothing painted
/// there: the live range is the range, not the one it had before.
#[test]
fn a_highlights_handle_dragged_off_a_page_paints_nothing_there() {
    let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"]]).with_sizes(vec![
            Size {
                width: 612.0,
                height: 300.0,
            };
            2
        ]);
    let mut h = searching(&engine);
    h.until(|h| {
        matches!(
            h.app.session.texts().get(1),
            noido_core::PageTextState::Known(_)
        )
    });
    select_the_highlight(&mut h);
    // Take the end onto page 1 and let go: the highlight covers both.
    let end = h.app.select.handles[1].expect("the end's handle shows");
    let onto = screen_pos(&h, 1, 110.0, 110.0);
    h.drag(end, onto - end);
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items()[0].span().1.part, 1);
    let dark = h.ctx.global_style().visuals.dark_mode;
    let fill = select::highlight_fill(HighlightColour::Yellow, dark);
    let covered = screen_pos(&h, 1, 75.0, 95.0);
    assert!(
        filled_with(&h, fill).iter().any(|r| r.contains(covered)),
        "page 1 is covered to begin with"
    );
    // Hold the end and drag it back onto page 0: page 1 is outside the
    // live range, so the highlight goes from it while the drag runs.
    let end = h.app.select.handles[1].expect("the end's handle shows");
    let back = screen_pos(&h, 0, 100.0, 120.0);
    h.frames(1, vec![Event::PointerMoved(end)]);
    h.frames(
        1,
        vec![Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
    );
    h.frames(1, vec![Event::PointerMoved(back)]);
    assert!(
        !filled_with(&h, fill).iter().any(|r| r.contains(covered)),
        "the live range is not on page 1, but the stored one is painted there"
    );
}

#[test]
fn dragging_a_handle_draws_the_live_range() {
    let (mut h, _) = selecting();
    select_the_highlight(&mut h);
    let end = h.app.select.handles[1].expect("the end's handle shows");
    let step = screen_pos(&h, 0, 126.0, 95.0).x - screen_pos(&h, 0, 114.0, 95.0).x;
    // Hold the end's handle and drag it two characters on, without
    // letting go.
    h.frames(1, vec![Event::PointerMoved(end)]);
    h.frames(
        1,
        vec![Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
    );
    h.frames(1, vec![Event::PointerMoved(end + vec2(step, 0.0))]);
    assert_eq!(h.app.session.annotations().items()[0].span().1.char, 7);
    let dark = h.ctx.global_style().visuals.dark_mode;
    let fill = select::highlight_fill(HighlightColour::Yellow, dark);
    let live = screen_pos(&h, 0, 120.0, 95.0);
    assert!(
        filled_with(&h, fill).iter().any(|r| r.contains(live)),
        "the live range is not drawn at {live:?}"
    );
}

#[test]
fn a_fresh_selection_drag_lets_go_of_the_highlight() {
    let (mut h, _) = selecting();
    select_the_highlight(&mut h);
    h.press(egui::Key::S, Modifiers::NONE);
    h.frames(1, vec![]);
    assert!(h.app.select.tool);
    drag_text(&mut h, 0, (90.0, 95.0), (112.0, 95.0), Modifiers::NONE);
    assert_eq!(h.app.select.editing, None);
    assert_eq!(selected_on(&h, 0), Some(3..7));
    let highlight = h
        .app
        .session
        .annotations()
        .items()
        .first()
        .expect("the highlight is kept");
    assert_eq!((highlight.span().0.char, highlight.span().1.char), (0, 7));
}

#[test]
fn collapsing_highlight_handle_reverts_to_stored_range() {
    let (mut h, _) = selecting();
    select_the_highlight(&mut h);
    let start = h.app.select.handles[0].expect("the start's handle shows");
    let end = h.app.select.handles[1].expect("the end's handle shows");
    h.drag(end, start - end);
    h.frames(1, vec![]);
    let highlight = h
        .app
        .session
        .annotations()
        .items()
        .first()
        .expect("the highlight is kept");
    assert_eq!((highlight.span().0.char, highlight.span().1.char), (0, 7));
    assert_eq!(selected_on(&h, 0), Some(0..7));
}

#[test]
fn colour_swatch_recolours_selected_highlight_and_keeps_it_selected() {
    let (mut h, _) = selecting();
    select_the_highlight(&mut h);
    let swatch = h.app.select.swatches[2].expect("the bar offers the colours");
    h.click(swatch.center());
    h.frames(1, vec![]);
    assert_eq!(
        h.app.session.annotations().items()[0].colour,
        Some(HighlightColour::Blue)
    );
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_eq!(selected_on(&h, 0), Some(0..7));
    assert!(h.app.select.bar_rect.is_some(), "the bar stays open");
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert_eq!(
        h.app.session.annotations().items()[0].colour,
        Some(HighlightColour::Yellow)
    );
}

#[test]
fn delete_button_and_backspace_remove_selected_highlight() {
    let (mut h, _) = selecting();
    select_the_highlight(&mut h);
    let delete = h.app.select.delete_rect.expect("the bar offers delete");
    h.click(delete.center());
    h.frames(1, vec![]);
    assert!(h.app.session.annotations().items().is_empty());
    assert_eq!(h.app.select.editing, None);
    assert_eq!(h.app.select.selection, None);

    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items().len(), 1);
    click_the_highlight(&mut h);
    h.press(egui::Key::Backspace, Modifiers::NONE);
    h.frames(1, vec![]);
    assert!(h.app.session.annotations().items().is_empty());

    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    click_the_highlight(&mut h);
    h.press(egui::Key::Delete, Modifiers::NONE);
    h.frames(1, vec![]);
    assert!(h.app.session.annotations().items().is_empty());
}

#[test]
fn undo_with_no_history_keeps_the_selection() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert_eq!(selected_on(&h, 0), Some(0..7));
}

#[test]
fn backspace_behind_the_settings_page_keeps_the_highlight() {
    let (mut h, _) = selecting();
    select_the_highlight(&mut h);
    open_settings(&mut h);
    h.press(egui::Key::Backspace, Modifiers::NONE);
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items().len(), 1);
}

#[test]
fn delete_behind_the_settings_page_keeps_the_highlight() {
    let (mut h, _) = selecting();
    select_the_highlight(&mut h);
    open_settings(&mut h);
    h.press(egui::Key::Delete, Modifiers::NONE);
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items().len(), 1);
}

#[test]
fn undo_and_redo_behind_the_settings_page_keep_the_highlight() {
    let (mut h, _) = selecting();
    select_the_highlight(&mut h);
    open_settings(&mut h);
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items().len(), 1);
    h.app.session.annotations_mut().undo();
    h.press(egui::Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    h.frames(1, vec![]);
    assert!(h.app.session.annotations().items().is_empty());
}

#[test]
fn undo_from_the_menu_behind_the_settings_page_keeps_the_highlight() {
    let (mut h, _) = selecting();
    select_the_highlight(&mut h);
    open_settings(&mut h);
    h.app.queued.push(Action::Undo);
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items().len(), 1);
}

#[test]
fn backspace_and_undo_in_search_field_leave_highlight_alone() {
    let (mut h, _) = selecting();
    select_the_highlight(&mut h);
    focus_search(&mut h);
    h.typed("cat");
    h.press(egui::Key::Backspace, Modifiers::NONE);
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items().len(), 1);
}

#[test]
fn copy_copies_selected_highlight_across_pages() {
    let engine =
        TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated();
    let mut h = searching(&engine);
    let at = |page, char| noido_core::Spot::At(Caret { page, char });
    let index = h
        .app
        .session
        .annotations_mut()
        .add(Annotation::new(
            Caret { page: 0, char: 0 },
            Caret { page: 1, char: 3 },
            HighlightColour::Yellow,
        ))
        .expect("the highlight is added");
    h.app.select.editing = Some(index);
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
fn a_tap_on_a_highlight_selects_it() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    h.app.select.clear();
    past_double_click(&mut h);
    let at = screen_pos(&h, 0, 85.0, 95.0);
    // Not by the tap that closes a menu.
    open_menu(&mut h);
    h.tap(at);
    h.frames(2, vec![]);
    assert!(!egui::Popup::is_any_open(&h.ctx), "menu still open");
    assert_eq!(h.app.select.editing, None);
    past_double_click(&mut h);
    h.tap(at);
    h.frames(1, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    past_double_click(&mut h);
    let off = away(&h);
    h.tap(off);
    h.frames(1, vec![]);
    assert_eq!(h.app.select.editing, None);
}

#[test]
fn click_overlapping_highlights_picks_shorter_and_double_click_selects_word() {
    let (mut h, _) = selecting();
    let caret = |char| Caret { page: 0, char };
    let colour = HighlightColour::Yellow;
    h.app
        .session
        .annotations_mut()
        .add(Annotation::new(caret(0), caret(11), colour));
    h.app.session.annotations_mut().add(Annotation::new(
        caret(4),
        caret(7),
        HighlightColour::Green,
    ));
    // A point inside both highlights picks the shorter one.
    let cat = screen_pos(&h, 0, 99.0, 95.0);
    h.click(cat);
    h.frames(1, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(1)));
    assert_eq!(selected_on(&h, 0), Some(4..7));
    // A point only the longer one covers picks it.
    let the = screen_pos(&h, 0, 75.0, 95.0);
    h.click(the);
    h.frames(1, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_eq!(selected_on(&h, 0), Some(0..11));
    // These two count as a double click rather than a third and
    // fourth.
    past_double_click(&mut h);
    // A double click selects the word instead, not the highlight.
    click_times(&mut h, (123.0, 95.0), 2, Modifiers::SHIFT);
    assert_eq!(h.app.select.editing, None);
    assert_eq!(selected_on(&h, 0), Some(8..11));
}

#[test]
fn link_and_highlight_plain_click_follows_link_shift_click_selects_highlight() {
    let mut h = linking_text();
    h.app.session.annotations_mut().add(Annotation::new(
        Caret { page: 0, char: 0 },
        Caret { page: 0, char: 10 },
        HighlightColour::Yellow,
    ));
    click_link(&mut h, 0, 100.0, 96.0);
    assert_eq!(h.app.chosen, Some(5));
    assert_eq!(h.app.select.editing, None);

    // Back to the link's page; the clicks below are single ones.
    for _ in 0..20 {
        if h.centre().page == 0 {
            break;
        }
        h.press(egui::Key::PageUp, Modifiers::NONE);
        h.frames(1, vec![]);
    }
    h.app.chosen = None;
    past_double_click(&mut h);
    assert_eq!(h.centre().page, 0);
    click_times(&mut h, (100.0, 96.0), 1, Modifiers::SHIFT);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_eq!(h.app.chosen, None);

    past_double_click(&mut h);
    click_times(&mut h, (120.0, 96.0), 1, Modifiers::SHIFT);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    assert_eq!(h.app.chosen, None);
    assert_eq!(selected_on(&h, 0), Some(0..8));
    // The extend reached the stored highlight, not just the selection.
    assert_eq!(h.app.session.annotations().items()[0].span().1.char, 8);

    // A Shift+click back onto the start swaps the selection's ends
    // rather than collapsing it, so the stored range stays put.
    past_double_click(&mut h);
    click_times(&mut h, (73.0, 95.0), 1, Modifiers::SHIFT);
    let highlight = h
        .app
        .session
        .annotations()
        .items()
        .first()
        .expect("the highlight is kept");
    assert_eq!((highlight.span().0.char, highlight.span().1.char), (0, 8));
    assert_eq!(selected_on(&h, 0), Some(0..8));

    // A Shift+click while the selection has collapsed to one caret
    // restores the stored range instead of shrinking the highlight to
    // nothing.
    let caret = noido_core::Spot::At(Caret { page: 0, char: 8 });
    h.app.select.selection = Some(noido_core::Selection {
        anchor: caret,
        focus: caret,
    });
    past_double_click(&mut h);
    click_times(&mut h, (121.0, 95.0), 1, Modifiers::SHIFT);
    let highlight = h
        .app
        .session
        .annotations()
        .items()
        .first()
        .expect("the highlight is kept");
    assert_eq!((highlight.span().0.char, highlight.span().1.char), (0, 8));
    assert_eq!(selected_on(&h, 0), Some(0..8));
}

#[test]
fn highlights_persist_in_doc_state() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h =
        Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
    h.app.session.annotations_mut().add(Annotation::new(
        Caret { page: 0, char: 0 },
        Caret { page: 0, char: 7 },
        HighlightColour::Yellow,
    ));
    h.frames(150, vec![]);
    assert_eq!(
        store.load(test_key()).1.unwrap().annotations,
        h.app.session.annotations().items()
    );
}

/// The one being edited keeps its place among the others, also on a page that
/// only the selection reaches: they are see-through, and another order gives
/// another colour.
#[test]
fn a_resized_highlight_stays_under_a_newer_one() {
    let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"]]).with_sizes(vec![
            Size {
                width: 612.0,
                height: 300.0,
            };
            2
        ]);
    let mut h = searching(&engine);
    let known = |h: &Harness| matches!(h.app.session.texts().get(1), PageTextState::Known(_));
    h.until(known);
    highlight_the_cat(&mut h);
    let caret = |char| Caret { page: 1, char };
    h.app
        .session
        .add_highlight(caret(0), caret(5), HighlightColour::Green);
    click_the_highlight(&mut h);
    let end = h.app.select.handles[1].expect("the end's handle shows");
    let onto = screen_pos(&h, 1, 110.0, 110.0);
    let press = Event::PointerButton {
        pos: end,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    };
    h.frames(1, vec![Event::PointerMoved(end)]);
    h.frames(1, vec![press]);
    h.frames(1, vec![Event::PointerMoved(onto)]);
    assert_eq!(h.app.session.annotations().items()[0].span().1.part, 0);
    let dark = h.ctx.global_style().visuals.dark_mode;
    let fills = [HighlightColour::Yellow, HighlightColour::Green]
        .map(|colour| select::highlight_fill(colour, dark));
    let at = screen_pos(&h, 1, 75.0, 95.0);
    let drawn: Vec<_> = (h.painted_rects())
        .filter(|r| r.rect.contains(at) && fills.contains(&r.fill))
        .map(|r| r.fill)
        .collect();
    assert_eq!(drawn, fills);
}
