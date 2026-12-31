use super::*;

#[test]
fn shift_f_fits_the_window_to_the_page() {
    let mut h = Harness::new();
    // Zoomed out, so the page is smaller than the window.
    for _ in 0..2 {
        h.press(egui::Key::Minus, Modifiers::COMMAND);
    }
    h.frames(2, vec![]);
    let scale = h.app.view.scale();
    let (width, height) = h.app.view.spread_viewport_size().unwrap();
    assert!(width < h.size.x);

    h.press(egui::Key::F, Modifiers::SHIFT);
    h.frames(8, vec![]);

    let (area_width, area_height) = h.app.view.viewport_size();
    eprintln!(
        "after: window {:?} area {:?} page {width}",
        h.size,
        h.app.view.viewport_size()
    );
    assert!((area_width - width).abs() < 1.0, "{area_width} for {width}");
    assert!(
        (area_height - height).abs() < 1.0,
        "{area_height} for {height}"
    );
    assert!(h.size.x < 900.0, "the window is {} wide", h.size.x);
    assert!(h.size.y < 1000.0, "the window is {} high", h.size.y);
    // The zoom is held, not refitted.
    assert_eq!(h.app.view.scale(), scale);
    assert_eq!(h.app.view.mode(), noido_core::ZoomMode::Custom);
}

#[test]
fn shift_w_fits_the_width_and_leaves_the_height() {
    let mut h = Harness::new();
    for _ in 0..2 {
        h.press(egui::Key::Minus, Modifiers::COMMAND);
    }
    h.frames(2, vec![]);
    let (width, _) = h.app.view.spread_viewport_size().unwrap();
    let height = h.app.view.viewport_size().1;

    h.press(egui::Key::W, Modifiers::SHIFT);
    h.frames(8, vec![]);

    let (area_width, area_height) = h.app.view.viewport_size();
    assert!((area_width - width).abs() < 1.0, "{area_width} for {width}");
    assert!(
        (area_height - height).abs() < 1.0,
        "{area_height} for {height}"
    );
    assert!(h.size.x < 900.0, "the window is {} wide", h.size.x);
    assert!((h.size.y - 1000.0).abs() < 1.0, "window {}", h.size.y);
}

#[test]
fn fitting_the_window_keeps_the_sidebar_its_width() {
    let mut h = Harness::new();
    h.press(egui::Key::F9, Modifiers::NONE);
    for _ in 0..6 {
        h.press(egui::Key::Minus, Modifiers::COMMAND);
    }
    h.frames(3, vec![]);
    let width = h.app.sidebar.width;

    h.press(egui::Key::F, Modifiers::SHIFT);
    h.frames(10, vec![]);

    assert_eq!(h.app.sidebar.width, width);
}

#[test]
fn fitting_the_window_restores_it_first() {
    let mut h = Harness::new();
    h.maximized = true;
    h.frames(1, vec![]);
    h.press(egui::Key::F, Modifiers::SHIFT);
    assert!(
        h.commands
            .contains(&egui::ViewportCommand::Maximized(false))
    );
    let sized = |h: &Harness| {
        h.commands
            .iter()
            .any(|c| matches!(c, egui::ViewportCommand::InnerSize(_)))
    };
    assert!(!sized(&h), "a maximized window takes no size");
    h.frames(8, vec![]);
    assert!(sized(&h));
}

#[test]
fn fitting_the_window_leaves_fit_width_working() {
    let mut h = Harness::new();
    for _ in 0..2 {
        h.press(egui::Key::Minus, Modifiers::COMMAND);
    }
    h.press(egui::Key::F, Modifiers::SHIFT);
    h.frames(8, vec![]);
    h.press(egui::Key::W, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(h.app.view.mode(), noido_core::ZoomMode::FitWidth);
    assert!(h.app.view.layout().content_width() <= h.app.view.viewport_size().0 + 0.5);
}

#[test]
fn fitting_the_window_settles_and_stays() {
    let mut h = Harness::new().solid_bars();
    h.press(egui::Key::C, Modifiers::NONE);
    h.frames(2, vec![]);
    let (width, height) = h.app.view.spread_viewport_size().unwrap();

    h.press(egui::Key::F, Modifiers::SHIFT);
    h.frames(8, vec![]);

    let (area_width, area_height) = h.app.view.viewport_size();
    assert!((area_width - width).abs() < 1.0, "{area_width} for {width}");
    assert!(
        (area_height - height).abs() < 1.0,
        "{area_height} for {height}"
    );
    // The bar a solid theme draws comes along and isn't chased.
    let asked = h.commands.len();
    h.frames(4, vec![]);
    assert_eq!(h.commands.len(), asked, "the window settled");
    // Asking again for the size it has asks for nothing.
    h.press(egui::Key::F, Modifiers::SHIFT);
    h.frames(4, vec![]);
    assert_eq!(h.commands.len(), asked, "nothing to resize");
}

#[test]
fn fitting_the_window_before_it_is_laid_out_asks_nothing() {
    let mut h = Harness::new();
    // As on the first frame, when the window has given the pages no room.
    h.app.view = View::new(vec![noido_engine::Size {
        width: 612.0,
        height: 792.0,
    }]);
    let ctx = h.ctx.clone();
    for action in [Action::FitWindowWidth, Action::FitWindowPage] {
        h.app.apply(&ctx, None, action);
        assert_eq!(h.app.shrink, None, "{action:?}");
    }
}

#[test]
fn fitting_the_window_asks_once_for_a_restore() {
    let mut h = Harness::new();
    h.press(egui::Key::F, Modifiers::SHIFT);
    // A window manager that keeps the window maximized.
    for _ in 0..6 {
        h.maximized = true;
        h.frames(1, vec![]);
    }
    let asked = h
        .commands
        .iter()
        .filter(|command| **command == egui::ViewportCommand::Maximized(false))
        .count();
    assert_eq!(asked, 1, "asked {asked} times");
    assert_eq!(h.app.shrink, None, "the request is dropped");
}

/// How many times the app has asked to leave fullscreen.
fn fullscreen_left(h: &Harness) -> usize {
    h.commands
        .iter()
        .filter(|command| **command == egui::ViewportCommand::Fullscreen(false))
        .count()
}

fn fullscreen_harness() -> Harness {
    let mut h = Harness::new();
    h.fullscreen = true;
    h.frames(2, vec![]);
    h
}

#[test]
fn esc_leaves_fullscreen() {
    let mut h = fullscreen_harness();
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(fullscreen_left(&h), 1);
}

#[test]
fn esc_out_of_fullscreen_leaves_nothing() {
    let mut h = Harness::new();
    h.frames(2, vec![]);
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(fullscreen_left(&h), 0);
}

#[test]
fn esc_clears_a_selection_before_it_leaves_fullscreen() {
    let mut h = fullscreen_harness();
    let at = |char| noido_core::Spot::At(noido_core::Caret { page: 0, char });
    h.app.select.selection = Some(noido_core::Selection {
        anchor: at(0),
        focus: at(3),
    });
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(h.app.select.selection, None);
    assert_eq!(fullscreen_left(&h), 0);
    h.frames(1, vec![]);
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(fullscreen_left(&h), 1);
}

/// The field's Escs come first: one clears the search, one lets go of
/// the field; the one after leaves fullscreen.
#[test]
fn esc_in_the_search_field_stays_in_fullscreen() {
    let mut h = fullscreen_harness();
    h.press(egui::Key::F, Modifiers::COMMAND);
    h.frames(2, vec![]);
    h.typed("cat");
    h.frames(2, vec![]);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.search.is_empty(), "the search is cleared");
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(fullscreen_left(&h), 0);
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(fullscreen_left(&h), 1);
}

/// The Esc that leaves fullscreen loses its release on the way out,
/// so egui takes the next Esc for a repeat. Back in fullscreen, the
/// first Esc still leaves.
#[test]
fn esc_leaves_fullscreen_again_after_a_lost_release() {
    let mut h = fullscreen_harness();
    let down = Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    h.frames(1, vec![down.clone()]);
    assert_eq!(fullscreen_left(&h), 1);
    h.frames(2, vec![]);
    assert!(!h.fullscreen);
    h.fullscreen = true;
    h.frames(2, vec![]);
    h.frames(1, vec![down]);
    assert_eq!(fullscreen_left(&h), 2);
}

/// A held Esc does one thing: its repeats don't go on to leave.
#[test]
fn a_held_esc_clears_a_selection_and_stays_in_fullscreen() {
    let mut h = fullscreen_harness();
    let at = |char| noido_core::Spot::At(noido_core::Caret { page: 0, char });
    h.app.select.selection = Some(noido_core::Selection {
        anchor: at(0),
        focus: at(3),
    });
    let down = |repeat| Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat,
        modifiers: Modifiers::NONE,
    };
    h.frames(1, vec![down(false)]);
    assert_eq!(h.app.select.selection, None);
    h.frames(1, vec![down(true)]);
    h.frames(1, vec![down(true)]);
    assert_eq!(fullscreen_left(&h), 0);
}

#[test]
fn esc_with_a_modifier_stays_in_fullscreen() {
    let mut h = fullscreen_harness();
    for modifiers in [Modifiers::SHIFT, Modifiers::COMMAND, Modifiers::ALT] {
        h.press(egui::Key::Escape, modifiers);
    }
    assert_eq!(fullscreen_left(&h), 0);
}

/// Mid-drag the window would shrink under the pointer.
#[test]
fn esc_while_the_button_is_down_stays_in_fullscreen() {
    let mut h = fullscreen_harness();
    let at = page_point(&h);
    h.frames(1, vec![Event::PointerMoved(at)]);
    h.frames(
        1,
        vec![Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
    );
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(fullscreen_left(&h), 0);
}

#[test]
fn esc_stops_editing_a_highlight_before_it_leaves_fullscreen() {
    let mut h = fullscreen_harness();
    h.app.select.editing = h.app.session.annotations_mut().add(Annotation::new(
        Caret { page: 0, char: 0 },
        Caret { page: 0, char: 3 },
        HighlightColour::Yellow,
    ));
    assert!(h.app.select.editing.is_some());
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(h.app.select.editing, None);
    assert_eq!(fullscreen_left(&h), 0);
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(fullscreen_left(&h), 1);
}

/// A button focused with Tab: Esc lets go of it first. The bar is
/// hidden in fullscreen, so the buttons to focus are the sidebar's,
/// after its search field.
#[test]
fn esc_lets_go_of_a_focused_button_before_it_leaves_fullscreen() {
    let mut h = fullscreen_harness();
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    for _ in 0..2 {
        h.press(egui::Key::Tab, Modifiers::NONE);
        h.frames(2, vec![]);
    }
    assert!(
        h.ctx.memory(|m| m.focused().is_some()),
        "Tab focused nothing"
    );
    assert!(!h.ctx.text_edit_focused(), "a field, not a button");
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(fullscreen_left(&h), 0);
    h.frames(1, vec![]);
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(fullscreen_left(&h), 1);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn f11_enters_fullscreen() {
    let mut h = Harness::new();
    h.press(egui::Key::F11, Modifiers::NONE);
    assert!(h.fullscreen, "F11 did not enter fullscreen");
}

#[cfg(not(target_os = "macos"))]
#[test]
fn f11_leaves_fullscreen() {
    let mut h = fullscreen_harness();
    h.press(egui::Key::F11, Modifiers::NONE);
    assert!(!h.fullscreen, "F11 did not leave fullscreen");
}

/// A held key repeats at the keyboard's rate: the window would flip
/// in and out under it.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_held_f11_toggles_fullscreen_once() {
    let mut h = Harness::new();
    h.frames(1, vec![key_event(egui::Key::F11, true, false)]);
    assert!(h.fullscreen, "F11 did not enter fullscreen");
    for _ in 0..2 {
        h.frames(1, vec![key_event(egui::Key::F11, true, true)]);
        assert!(h.fullscreen, "a repeat of F11 left fullscreen");
    }
    h.frames(1, vec![key_event(egui::Key::F11, false, false)]);
    h.frames(1, vec![key_event(egui::Key::F11, true, false)]);
    assert!(!h.fullscreen, "a fresh F11 did not leave fullscreen");
}

#[cfg(not(target_os = "macos"))]
#[test]
fn the_menu_enters_fullscreen() {
    let mut h = Harness::new();
    open_menu(&mut h);
    h.click_text("Full screen");
    h.frames(2, vec![]);
    assert!(h.fullscreen, "the menu did not enter fullscreen");
}

/// Fullscreen is the pages and nothing else: no bar, and no menu where
/// its button was.
#[test]
fn fullscreen_hides_the_title_bar() {
    let mut h = Harness::new();
    let menu = h.app.bar.menu;
    assert_ne!(menu, Rect::NOTHING);
    h.fullscreen = true;
    h.frames(2, vec![]);
    assert_eq!(h.app.bar.menu, Rect::NOTHING, "the bar is still drawn");
    let pages = h.app.last_scroll.expect("no pages").inner;
    assert_eq!(pages.top(), 0.0, "the pages start below the window's top");
    h.click(menu.center());
    h.frames(2, vec![]);
    assert!(h.text_rect("Open…").is_none(), "the hidden menu opened");
}

/// Fullscreen gives the pages the window: no margin above, below or
/// beside them. Fit page takes the whole height.
#[test]
fn fullscreen_fit_page_fills_the_height() {
    let mut h = Harness::new();
    h.press(egui::Key::F, Modifiers::NONE);
    h.fullscreen = true;
    h.frames(3, vec![]);
    let rect = h.app.view.layout().page_rect(0).expect("no page");
    assert_eq!(rect.y, 0.0, "the page keeps a margin above it");
    assert!(
        (rect.height - h.size.y).abs() < 1.0,
        "the page is {} tall in a {} window",
        rect.height,
        h.size.y
    );
    let pages = h.app.last_scroll.expect("no pages").inner;
    assert_eq!(pages.top(), 0.0, "the desk keeps a band above the pages");
    assert_eq!(pages.left(), 0.0, "the desk keeps a band at the side");
    assert_eq!(pages.right(), h.size.x, "the desk keeps a band at the side");
}

/// Fit width in fullscreen fills the width, from the window's top.
#[test]
fn fullscreen_fit_width_fills_the_width() {
    let mut h = Harness::new();
    h.press(egui::Key::W, Modifiers::NONE);
    h.fullscreen = true;
    h.frames(3, vec![]);
    let rect = h.app.view.layout().page_rect(0).expect("no page");
    assert_eq!(rect.x, 0.0, "the page keeps a margin beside it");
    assert_eq!(rect.y, 0.0, "the page keeps a margin above it");
    assert!(
        (rect.width - h.size.x).abs() < 1.0,
        "the page is {} wide in a {} window",
        rect.width,
        h.size.x
    );
    let pages = h.app.last_scroll.expect("no pages").inner;
    assert_eq!(pages.left(), 0.0);
    assert_eq!(pages.top(), 0.0);
}

/// A custom zoom is no fit, but fullscreen still gives it the window.
#[test]
fn fullscreen_custom_zoom_keeps_no_margin() {
    let mut h = Harness::new();
    h.fullscreen = true;
    h.frames(2, vec![]);
    assert_eq!(h.app.last_scroll.expect("no pages").inner.top(), 0.0);
    h.press(egui::Key::Equals, Modifiers::COMMAND);
    h.frames(2, vec![]);
    assert_eq!(h.app.view.mode(), noido_core::ZoomMode::Custom);
    let rect = h.app.view.layout().page_rect(0).expect("no page");
    assert_eq!(rect.x, 0.0, "the page's margin is back");
    assert_eq!(rect.y, 0.0, "the page's margin is back");
    let pages = h.app.last_scroll.expect("no pages").inner;
    assert_eq!(pages.top(), 0.0, "the desk's band is back");
    assert_eq!(pages.left(), 0.0, "the desk's band is back");
}

#[test]
fn leaving_fullscreen_brings_the_title_bar_back() {
    let mut h = fullscreen_harness();
    assert_eq!(h.app.bar.menu, Rect::NOTHING);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(!h.fullscreen);
    assert_ne!(h.app.bar.menu, Rect::NOTHING, "no bar after leaving");
}

/// The matches' count, as drawn beside the search field.
fn counter_rect(h: &Harness) -> Rect {
    let counter = h.app.session.search().counter();
    assert!(!counter.is_empty(), "no counter");
    h.text_rect(&counter).expect("the counter is not drawn")
}

/// Fullscreen has no bar: search is in the sidebar, which it opens.
#[test]
fn mod_f_in_fullscreen_opens_the_sidebar_and_focuses_its_field() {
    let mut h = fullscreen_harness();
    assert!(!h.app.sidebar.open);
    h.press(egui::Key::F, Modifiers::COMMAND);
    h.frames(2, vec![]);
    assert!(h.fullscreen, "search left fullscreen");
    assert!(h.app.sidebar.open, "the sidebar is closed");
    assert!(h.ctx.text_edit_focused(), "the search field is not focused");
    let field = h.app.bar.search;
    assert!(field.width() >= 64.0, "{field:?}");
    assert!(field.right() < h.app.sidebar.width, "{field:?}");
    assert!(field.left() >= 4.0 && field.top() >= 4.0, "{field:?}");
    let (_, tab) = h.app.sidebar_view.tab_rects()[0];
    assert!(field.bottom() <= tab.top(), "{field:?} over {tab:?}");
}

#[test]
fn a_click_focuses_the_fullscreen_search_field() {
    let mut h = fullscreen_harness();
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    let field = h.app.bar.search;
    for at in [
        field.center(),
        field.left_top() + vec2(4.0, 4.0),
        field.right_bottom() - vec2(4.0, 4.0),
    ] {
        h.click(at);
        h.frames(2, vec![]);
        assert!(h.ctx.text_edit_focused(), "a click at {at:?} in {field:?}");
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
    }
}

#[test]
fn mod_f_in_fullscreen_selects_the_text() {
    let mut h = fullscreen_harness();
    focus_search(&mut h);
    h.typed("cat");
    h.frames(2, vec![]);
    focus_search(&mut h);
    h.typed("dog");
    h.frames(2, vec![]);
    assert_eq!(h.app.search, "dog");
}

#[test]
fn esc_in_fullscreen_closes_only_a_sidebar_that_search_opened() {
    let mut h = fullscreen_harness();
    focus_search(&mut h);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(!h.app.sidebar.open, "search opened it");
    assert_eq!(fullscreen_left(&h), 0);

    h.press(egui::Key::F9, Modifiers::NONE);
    focus_search(&mut h);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open, "the reader opened it");
    assert_eq!(fullscreen_left(&h), 0);
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(fullscreen_left(&h), 1);
}

/// The counter comes in beside the field as the matches do: the cursor
/// stays in it.
#[test]
fn typing_in_fullscreen_finds_matches() {
    let mut h = searching(&TextEngine::cats());
    h.fullscreen = true;
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    assert!(h.app.session.search().hits().len() > 1);
    assert!(h.ctx.text_edit_focused(), "the field lost the cursor");
    assert!(counter_rect(&h).left() >= h.app.bar.search.right());
    let current = |h: &Harness| h.app.session.search().hits().current();
    assert_eq!(current(&h), Some(0));
    h.press(egui::Key::Enter, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(current(&h), Some(1));
    h.press(egui::Key::Enter, Modifiers::SHIFT);
    h.frames(2, vec![]);
    assert_eq!(current(&h), Some(0));
    assert!(h.ctx.text_edit_focused(), "Enter left the field");
}

/// The sidebar is drawn after the frame's search is brought up to date:
/// what is typed there waits for the next one, which must come with no
/// more from the reader. Only the frames egui asks for are run.
#[test]
fn what_is_typed_in_fullscreen_is_searched_without_more_input() {
    let mut h = searching(&TextEngine::cats());
    h.fullscreen = true;
    focus_search(&mut h);
    h.frames(30, vec![]);
    h.frames(1, vec![Event::Text("c".into())]);
    for _ in 0..100 {
        if h.app.session.search().searched() == Some("c") || h.repaint_delay == Duration::MAX {
            break;
        }
        h.time += h.repaint_delay.as_secs_f64();
        h.frames(1, vec![]);
    }
    assert_eq!(h.app.session.search().searched(), Some("c"));
}

#[test]
fn f9_while_typing_in_fullscreen_keeps_the_search() {
    let mut h = searching(&TextEngine::cats());
    h.fullscreen = true;
    search_for(&mut h, "cat");
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(!h.app.sidebar.open);
    assert_eq!(h.app.search, "cat");
    assert_eq!(h.app.bar.search, Rect::NOTHING);
    h.press(egui::Key::G, Modifiers::COMMAND);
    h.frames(2, vec![]);
    assert_eq!(h.app.session.search().hits().current(), Some(1));
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(fullscreen_left(&h), 1, "the hidden field kept the Esc");
}

#[test]
fn the_fullscreen_search_row_fits_the_narrowest_sidebar() {
    for engine in [TextEngine::cats(), no_pages_with_text()] {
        let mut h = searching(&engine);
        h.fullscreen = true;
        h.app.sidebar.width = noido_core::SIDEBAR_MIN_WIDTH;
        search_for(&mut h, "cat");
        h.frames(3, vec![]);
        let (field, counter) = (h.app.bar.search, counter_rect(&h));
        assert_eq!(h.app.sidebar.width, noido_core::SIDEBAR_MIN_WIDTH);
        assert!(field.width() >= 64.0, "{field:?}");
        assert!(counter.left() >= field.right(), "{counter:?} {field:?}");
        assert!(counter.right() <= h.app.sidebar.width, "{counter:?}");
    }
}

#[test]
fn the_fullscreen_search_row_is_on_every_tab() {
    let mut h = fullscreen_harness();
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    for tab in [
        SidebarTab::Pins,
        SidebarTab::Outline,
        SidebarTab::Results,
        SidebarTab::Thumbnails,
    ] {
        click_tab(&mut h, tab);
        assert_eq!(h.app.sidebar.tab, tab);
        assert_ne!(h.app.bar.search, Rect::NOTHING, "{tab:?}");
    }
}

/// The field and the bar go together: the focus they held must not
/// keep Esc for itself.
#[cfg(not(target_os = "macos"))]
#[test]
fn esc_leaves_fullscreen_after_entering_it_from_the_search_field() {
    let mut h = Harness::new();
    h.press(egui::Key::F, Modifiers::COMMAND);
    h.frames(2, vec![]);
    assert!(h.ctx.text_edit_focused(), "the search field is not focused");
    h.press(egui::Key::F11, Modifiers::NONE);
    assert!(
        h.fullscreen,
        "F11 must reach the window while the field has focus"
    );
    h.frames(2, vec![]);
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(fullscreen_left(&h), 1, "the hidden field kept the Esc");
}

/// macOS changes it from its own menu and the green button, not through
/// noido's action: the field that was in use is gone the same frame,
/// and mustn't take the Esc that comes with it.
#[test]
fn the_green_button_while_searching_leaves_esc_free() {
    let mut h = Harness::new();
    focus_search(&mut h);
    h.fullscreen = true;
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(fullscreen_left(&h), 1, "the hidden field kept the Esc");
}

#[test]
fn the_green_button_closes_the_menu() {
    let mut h = Harness::new();
    open_menu(&mut h);
    assert!(h.text_rect("Open…").is_some(), "the menu is not open");
    h.fullscreen = true;
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(fullscreen_left(&h), 1, "the menu kept the Esc");
}

#[test]
fn going_in_and_out_of_fullscreen_keeps_the_search() {
    let mut h = searching(&TextEngine::cats());
    search_for(&mut h, "cat");
    let hits = h.app.session.search().hits().len();
    for fullscreen in [true, false] {
        focus_search(&mut h);
        h.fullscreen = fullscreen;
        h.frames(2, vec![]);
        assert_eq!(h.app.search, "cat");
        assert_eq!(h.app.session.search().hits().len(), hits);
        assert!(h.app.sidebar.open);
        assert!(!h.ctx.text_edit_focused(), "the cursor stayed");
        // Left behind, as by a click elsewhere: the sidebar stays.
        assert!(!h.app.sidebar_opened_by_search);
    }
}

/// A window that has been asked for a size can't be fullscreen: asking
/// for both would leave fullscreen again.
#[cfg(not(target_os = "macos"))]
#[test]
fn entering_fullscreen_drops_a_pending_fit_window_request() {
    let mut h = Harness::new();
    h.app.shrink = Some(Shrink::new(300.0, 400.0));
    let ctx = h.ctx.clone();
    h.app.apply(&ctx, None, Action::ToggleFullScreen);
    assert_eq!(
        h.app.shrink, None,
        "the window would leave fullscreen to fit"
    );
}

/// The menu is the bar's; leaving it in egui's memory for a frame
/// would let it swallow the next Esc.
#[cfg(not(target_os = "macos"))]
#[test]
fn entering_fullscreen_closes_the_menu() {
    let mut h = Harness::new();
    open_menu(&mut h);
    assert!(h.text_rect("Open…").is_some(), "the menu is not open");
    h.press(egui::Key::F11, Modifiers::NONE);
    assert!(h.fullscreen);
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert!(!h.fullscreen, "the menu kept the Esc");
}

/// Fit window is the window's size, not the page's, so it can't happen
/// in fullscreen: the request takes the window out first.
#[cfg(not(target_os = "macos"))]
#[test]
fn fitting_the_window_leaves_fullscreen_first() {
    let mut h = fullscreen_harness();
    h.press(egui::Key::F, Modifiers::SHIFT);
    h.frames(8, vec![]);
    assert!(!h.fullscreen, "the window can't be sized in fullscreen");
    assert!(
        h.commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::InnerSize(_))),
        "the window was not sized"
    );
}

#[test]
fn esc_closing_document_info_stays_in_fullscreen() {
    let mut h = with_info_source(b"Info Title");
    h.fullscreen = true;
    show_info(&mut h);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(fullscreen_left(&h), 0);
}

#[test]
fn fitting_the_window_stops_at_the_screen() {
    let mut h = Harness::new();
    let screen = vec2(700.0, 600.0);
    h.monitor = Some(screen);
    h.size = vec2(500.0, 400.0);
    h.frames(2, vec![]);
    // Zoomed in until the page is bigger than the screen both ways.
    for _ in 0..6 {
        h.press(egui::Key::Equals, Modifiers::COMMAND);
    }
    h.frames(2, vec![]);
    let (page_width, _) = h.app.view.spread_viewport_size().unwrap();
    assert!(page_width > screen.x, "the page is {page_width} wide");

    h.press(egui::Key::F, Modifiers::SHIFT);
    h.frames(8, vec![]);

    assert!(
        (h.size.x - screen.x).abs() < 1.0,
        "the window is {} wide",
        h.size.x
    );
    assert!(
        (h.size.y - screen.y).abs() < 1.0,
        "the window is {} high",
        h.size.y
    );
    let asked = h.commands.len();
    h.frames(4, vec![]);
    assert_eq!(h.commands.len(), asked, "the window settled");
}

#[test]
fn fitting_the_window_restores_a_fullscreen_window_first() {
    let mut h = Harness::new();
    h.fullscreen = true;
    h.frames(1, vec![]);
    h.press(egui::Key::F, Modifiers::SHIFT);
    let restores = |h: &Harness| {
        h.commands
            .iter()
            .filter(|command| **command == egui::ViewportCommand::Fullscreen(false))
            .count()
    };
    let sized = |h: &Harness| {
        h.commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::InnerSize(_)))
    };
    assert_eq!(restores(&h), 1);
    assert!(!sized(&h), "a fullscreen window takes no size");
    h.frames(8, vec![]);
    assert!(sized(&h));
}

#[test]
fn fitting_the_window_asks_once_for_a_fullscreen_restore() {
    let mut h = Harness::new();
    h.press(egui::Key::F, Modifiers::SHIFT);
    // A window manager that keeps the window full screen.
    for _ in 0..6 {
        h.fullscreen = true;
        h.frames(1, vec![]);
    }
    let asked = h
        .commands
        .iter()
        .filter(|command| **command == egui::ViewportCommand::Fullscreen(false))
        .count();
    assert_eq!(asked, 1, "asked {asked} times");
    assert_eq!(h.app.shrink, None, "the request is dropped");
}

#[test]
fn fitting_the_window_twice_before_it_resizes_asks_once() {
    let mut h = Harness::new();
    for _ in 0..2 {
        h.press(egui::Key::Minus, Modifiers::COMMAND);
    }
    h.frames(2, vec![]);
    let (width, _) = h.app.view.spread_viewport_size().unwrap();
    let height = h.app.view.viewport_size().1;

    // Both presses in the frame that resizes: the second replaces the
    // request the first has not settled yet.
    let shift = |key| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::SHIFT,
    };
    h.frames(1, vec![shift(egui::Key::F), shift(egui::Key::W)]);
    h.frames(8, vec![]);

    let (area_width, area_height) = h.app.view.viewport_size();
    assert!((area_width - width).abs() < 1.0, "{area_width} for {width}");
    // The width press keeps the height the page area had: the last press
    // is the one that counts.
    assert!(
        (area_height - height).abs() < 1.0,
        "{area_height} for {height}"
    );
    // One ask for the replacement, then it settles.
    let sized = |h: &Harness| {
        h.commands
            .iter()
            .filter(|command| matches!(command, egui::ViewportCommand::InnerSize(_)))
            .count()
    };
    assert_eq!(sized(&h), 1, "asked {} times", sized(&h));
    let asked = h.commands.len();
    h.frames(4, vec![]);
    assert_eq!(h.commands.len(), asked, "the window settled");
}

#[test]
fn fitting_the_window_with_no_pages_does_nothing() {
    let mut h = harness_with_no_pages(|app| app);
    let size = h.size;
    let mode = h.app.view.mode();
    let scale = h.app.view.scale();
    let ctx = h.ctx.clone();
    for action in [Action::FitWindowWidth, Action::FitWindowPage] {
        h.app.apply(&ctx, None, action);
        assert_eq!(h.app.shrink, None, "{action:?}");
    }
    h.frames(6, vec![]);

    assert_eq!(h.size, size, "the window moved");
    assert_eq!(
        h.commands
            .iter()
            .filter(|command| matches!(command, egui::ViewportCommand::InnerSize(_)))
            .count(),
        0,
        "asked for a size"
    );
    assert_eq!(h.app.view.mode(), mode);
    assert_eq!(h.app.view.scale(), scale);
}
