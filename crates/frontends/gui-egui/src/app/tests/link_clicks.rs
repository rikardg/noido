use super::*;

// ---- Links ----

#[test]
fn hand_over_a_link() {
    let mut h = linking(&link_engine());
    let at = screen_pos(&h, 0, 100.0, 96.0);
    hover_link(&mut h, at);
}

#[test]
fn link_outlines_use_the_theme_link_colour() {
    let mut h = linking(&link_engine());
    let palette = h.theme().palette(egui::Theme::Dark);
    assert_eq!(h.ctx.global_style().visuals.hyperlink_color, palette.link);
    let at = screen_pos(&h, 0, 100.0, 96.0);
    hover_link(&mut h, at);
    assert!(!link_outlines(&h).is_empty());
}

#[test]
fn grab_beside_a_link() {
    let mut h = linking(&link_engine());
    let at = screen_pos(&h, 0, 100.0, 96.0);
    hover_link(&mut h, at);
    let beside = screen_pos(&h, 0, 400.0, 600.0);
    h.frames(2, vec![Event::PointerMoved(beside)]);
    assert_eq!(h.cursor, egui::CursorIcon::Grab);
    assert!(link_outlines(&h).is_empty());
}

#[test]
fn outline_drawn_around_every_area_of_hovered_link() {
    let mut h = linking(&link_engine());
    let at = screen_pos(&h, 0, 100.0, 306.0);
    hover_link(&mut h, at);
    let outlines = link_outlines(&h);
    assert_eq!(outlines.len(), 2, "{outlines:?}");
    let second = screen_pos(&h, 0, 72.0, 320.0);
    assert!(
        outlines.iter().any(|r| (r.min - second).length() < 4.0),
        "{outlines:?}"
    );
}

#[test]
fn no_hand_over_scroll_bar_at_a_link() {
    let engine = TextEngine::new(&[&["text"] as &[&str]; 3]).with_links(
        0,
        vec![web(
            "https://page.example/",
            vec![area(0.0, 0.0, 612.0, 792.0)],
        )],
    );
    let mut h = linking(&engine);
    for _ in 0..3 {
        h.app.view.apply(Action::ZoomIn);
    }
    h.frames(2, vec![]);
    let at = screen_pos(&h, 0, 300.0, 300.0);
    hover_link(&mut h, at);
    let bar = scroll_bar_point(&h);
    assert!(h.app.view.layout().page_rect(0).unwrap().width > h.size.x);
    h.frames(3, vec![Event::PointerMoved(bar)]);
    assert_ne!(h.cursor, egui::CursorIcon::PointingHand);
}

#[test]
fn topmost_of_overlapping_links_wins() {
    let mut h = linking(&link_engine());
    let at = screen_pos(&h, 0, 350.0, 430.0);
    hover_link(&mut h, at);
    h.until(|h| h.text_rect("https://y.example/").is_some());
    assert!(h.text_rect("https://y.example/").is_some());
    assert!(h.text_rect("https://x.example/").is_none());
}

#[test]
fn hand_appears_when_links_arrive_under_still_pointer() {
    let engine = link_engine().gated_links();
    let mut h = linking(&engine);
    let at = screen_pos(&h, 0, 100.0, 96.0);
    h.frames(5, vec![Event::PointerMoved(at)]);
    assert_eq!(h.cursor, egui::CursorIcon::Grab);
    engine.open_link_gate();
    h.until(|h| h.cursor == egui::CursorIcon::PointingHand);
    assert_eq!(h.cursor, egui::CursorIcon::PointingHand);
}

#[test]
fn web_link_shows_its_address() {
    let mut h = linking(&link_engine());
    let at = screen_pos(&h, 0, 100.0, 206.0);
    hover_link(&mut h, at);
    h.until(|h| h.text_rect("https://example.org/").is_some());
    assert!(h.text_rect("https://example.org/").is_some());
}

#[test]
fn a_web_link_with_spaces_around_shows_its_address_as_it_opens() {
    let uri = " \thttps://example.org/\n";
    let engine = TextEngine::new(&[&["text"] as &[&str]; 3])
        .with_links(0, vec![web(uri, vec![area(72.0, 100.0, 100.0, 20.0)])]);
    let mut h = linking(&engine);
    let at = screen_pos(&h, 0, 100.0, 110.0);
    hover_link(&mut h, at);
    h.until(|h| h.text_rect("https://example.org/").is_some());
    assert!(h.text_rect("https://example.org/").is_some());
    assert!(h.text_rect(uri).is_none());
    h.click(at);
    h.frames(1, vec![]);
    assert_eq!(h.opened, vec!["https://example.org/".to_owned()]);
}

#[test]
fn a_long_web_link_shows_the_start_of_its_address_and_opens_it_whole() {
    // Two bytes a letter, so a cut by bytes would split one.
    let uri = format!("https://example.org/{}", "å".repeat(500));
    let engine = TextEngine::new(&[&["text"] as &[&str]; 3])
        .with_links(0, vec![web(&uri, vec![area(72.0, 100.0, 100.0, 20.0)])]);
    let mut h = linking(&engine);
    let at = screen_pos(&h, 0, 100.0, 110.0);
    hover_link(&mut h, at);
    let shown = format!("{}…", uri.chars().take(200).collect::<String>());
    h.until(|h| h.text_rect(&shown).is_some());
    assert!(h.text_rect(&shown).is_some());
    assert!(h.text_rect(&uri).is_none());
    h.click(at);
    h.frames(1, vec![]);
    assert_eq!(h.opened, vec![uri]);
}

#[test]
fn click_on_internal_link_centres_target() {
    let mut h = linking(&link_engine());
    click_link(&mut h, 0, 100.0, 96.0);
    let target = screen_pos(&h, 5, 72.0, 300.0);
    let centre = h.app.last_scroll.unwrap().inner.center();
    assert!(
        (target.y - centre.y).abs() < 1.0,
        "{target:?} vs {centre:?}"
    );
}

/// Six pages with a button for each step on every one: at 100 the next
/// page, at 200 the one before, at 300 the first, at 400 the last.
fn button_engine() -> TextEngine {
    use noido_engine::PageStep::{First, Last, Next, Previous};
    let buttons = [
        (100.0, Next),
        (200.0, Previous),
        (300.0, First),
        (400.0, Last),
    ];
    let mut engine = TextEngine::new(&[&["text"] as &[&str]; 6]);
    for page in 0..6 {
        let links = buttons.map(|(y, step)| button(y, step));
        engine = engine.with_links(page, links.into());
    }
    engine
}

#[test]
fn a_page_button_goes_to_its_page_in_every_view_mode_and_back_returns() {
    for (dual, continuous) in [(false, true), (false, false), (true, true), (true, false)] {
        let mut h = linking(&button_engine());
        h.app.view.apply(Action::FitPage);
        h.app
            .view
            .set_view_mode(noido_core::ViewMode { dual, continuous });
        h.frames(2, vec![]);
        // Pages 0 and 1 are a spread, as are 2 and 3.
        let (one, two) = if dual { (2, 4) } else { (1, 2) };
        let mut at = 0;
        for (y, to) in [
            (106.0, one),
            (106.0, two),
            (206.0, one),
            (406.0, 5),
            (306.0, 0),
        ] {
            let case = format!("dual {dual}, continuous {continuous}: {at} to {to}");
            let before = h.app.view.offset();
            let spread = h.app.view.current_spread();
            click_link(&mut h, at, 100.0, y);
            assert_eq!(h.app.current_page(), Some(to), "{case}");
            assert!(h.app.view.layout().page_rect(to).is_some(), "{case}");
            h.press(egui::Key::ArrowLeft, Modifiers::ALT);
            h.frames(2, vec![]);
            assert_eq!(h.app.view.current_spread(), spread, "{case}, back");
            let offset = h.app.view.offset();
            assert!((offset.1 - before.1).abs() < 1.0, "{case}, back");
            h.press(egui::Key::ArrowRight, Modifiers::ALT);
            h.frames(2, vec![]);
            at = to;
        }
    }
}

#[test]
fn a_page_button_that_leads_no_further_leaves_no_back_entry() {
    let mut h = linking(&button_engine());
    h.app.view.apply(Action::FitPage);
    h.frames(2, vec![]);
    click_link(&mut h, 0, 100.0, 206.0);
    click_link(&mut h, 0, 100.0, 306.0);
    assert!(h.app.view.offset().1.abs() < 1.0);
    assert!(h.app.history.back_entries().is_empty());
    click_link(&mut h, 0, 100.0, 406.0);
    assert!(!h.app.history.back_entries().is_empty());
    let place = h.app.view.offset();
    click_link(&mut h, 5, 100.0, 106.0);
    assert!((h.app.view.offset().1 - place.1).abs() < 1.0);
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert!(h.app.view.offset().1.abs() < 1.0);
    assert!(h.app.history.back_entries().is_empty());
}

fn file_link(y: f32, file: &str, place: Option<Target>) -> noido_engine::Link {
    noido_engine::Link {
        areas: vec![area(72.0, y, 100.0, 12.0)],
        target: file_target(file, place),
    }
}

fn file_engine() -> TextEngine {
    TextEngine::new(&[&["text"] as &[&str]; 3]).with_links(
        0,
        vec![
            file_link(100.0, "parts/two.pdf", Some(Target::Page(3))),
            file_link(200.0, "two.pdf", Some(Target::Named("sec.2".into()))),
            file_link(300.0, "two.pdf", None),
            web(
                "https://under.example/",
                vec![area(72.0, 400.0, 100.0, 12.0)],
            ),
            file_link(400.0, "//host/two.pdf", None),
            file_link(500.0, "two.exe", None),
        ],
    )
}

#[test]
fn a_link_to_another_file_says_where_and_opens_it_there_on_a_click() {
    let (mut h, opened) = in_books(file_engine(), |app| app);
    let at = screen_pos(&h, 0, 100.0, 106.0);
    hover_link(&mut h, at);
    h.until(|h| h.text_rect("parts/two.pdf, page 4").is_some());
    assert!(opened.lock().unwrap().is_empty(), "without a click");
    for y in [106.0, 206.0, 306.0] {
        click_link(&mut h, 0, 100.0, y);
    }
    assert_eq!(
        *opened.lock().unwrap(),
        [
            ("/books/parts/two.pdf".into(), Some(Target::Page(3))),
            ("/books/two.pdf".into(), Some(Target::Named("sec.2".into()))),
            ("/books/two.pdf".into(), None),
        ]
    );
    // Nothing for the system to open, and this document stays put.
    assert!(h.opened.is_empty());
    assert!(h.app.history.back_entries().is_empty());
}

#[test]
fn a_link_to_a_file_noido_does_not_open_is_no_link() {
    let (mut h, opened) = in_books(file_engine(), |app| app);
    h.until(|h| h.app.links.at(0, 100.0, 306.0).is_some());
    let at = screen_pos(&h, 0, 100.0, 506.0);
    h.frames(3, vec![Event::PointerMoved(at)]);
    assert_eq!(h.cursor, egui::CursorIcon::Grab);
    assert!(link_outlines(&h).is_empty());
    h.click(at);
    h.frames(2, vec![]);
    assert!(opened.lock().unwrap().is_empty());
    // It is not in the way of one under it either.
    click_link(&mut h, 0, 100.0, 406.0);
    assert_eq!(h.opened, ["https://under.example/"]);
}

#[test]
fn a_new_version_still_finds_files_from_its_folder() {
    let (mut h, opened) = in_books(file_engine(), |app| app);
    h.reload(Arc::new(file_engine()), recompiled_key());
    h.frames(2, vec![]);
    click_link(&mut h, 0, 100.0, 306.0);
    assert_eq!(opened.lock().unwrap().len(), 1);
}

#[test]
fn with_requests_a_link_to_a_file_asks_the_shell() {
    let (requests, rx, _) = shell_end();
    let (mut h, _) = in_books(file_engine(), |app| app);
    h.app = h.app.with_requests(requests);
    click_link(&mut h, 0, 100.0, 106.0);
    match rx.try_recv() {
        Ok(crate::shell::Request::Open { path, target, .. }) => {
            assert_eq!(path, PathBuf::from("/books/parts/two.pdf"));
            assert_eq!(target, Some(Target::Page(3)));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn click_sets_target_as_current_page() {
    let mut h = linking(&link_engine());
    click_link(&mut h, 0, 100.0, 96.0);
    assert_eq!(h.app.chosen, Some(5));
}

/// A harness on the link engine with the main menu open.
fn linking_with_menu_open() -> Harness {
    let mut h = linking(&link_engine());
    h.until(|h| h.app.links.at(0, 100.0, 96.0).is_some());
    h.click(h.app.bar.menu.center());
    h.frames(2, vec![]);
    assert!(egui::Popup::is_any_open(&h.ctx), "menu not open");
    h
}

#[test]
fn no_hand_or_outline_over_a_link_while_a_menu_is_open() {
    let mut h = linking_with_menu_open();
    let at = screen_pos(&h, 0, 100.0, 96.0);
    h.frames(3, vec![Event::PointerMoved(at)]);
    assert!(egui::Popup::is_any_open(&h.ctx), "menu closed");
    assert_ne!(h.cursor, egui::CursorIcon::PointingHand);
    assert!(link_outlines(&h).is_empty(), "{:?}", link_outlines(&h));
}

#[test]
fn a_click_that_closes_a_menu_follows_no_link() {
    let mut h = linking_with_menu_open();
    let at = screen_pos(&h, 0, 100.0, 96.0);
    h.click(at);
    h.frames(2, vec![]);
    assert!(!egui::Popup::is_any_open(&h.ctx), "menu still open");
    assert_eq!(h.app.chosen, None);
    assert_eq!(h.app.view.offset(), (0.0, 0.0));
    // With the menu gone, the next click follows the link.
    h.click(at);
    h.frames(2, vec![]);
    assert_eq!(h.app.chosen, Some(5));
}

#[test]
fn a_tap_that_closes_a_menu_follows_no_link() {
    let mut h = linking_with_menu_open();
    let at = screen_pos(&h, 0, 100.0, 96.0);
    h.tap(at);
    assert!(!egui::Popup::is_any_open(&h.ctx), "menu still open");
    assert_ne!(h.cursor, egui::CursorIcon::PointingHand);
    assert!(link_outlines(&h).is_empty(), "{:?}", link_outlines(&h));
    h.frames(2, vec![]);
    assert_eq!(h.app.chosen, None);
    assert_eq!(h.app.view.offset(), (0.0, 0.0));
    h.tap(at);
    h.frames(2, vec![]);
    assert_eq!(h.app.chosen, Some(5));
}

#[test]
fn a_tap_that_closes_the_page_menu_follows_no_link() {
    let mut h = linking(&link_engine());
    h.until(|h| h.app.links.at(0, 100.0, 96.0).is_some());
    h.right_click(screen_pos(&h, 0, 450.0, 600.0));
    assert!(egui::Popup::is_any_open(&h.ctx), "menu not open");
    let at = screen_pos(&h, 0, 100.0, 96.0);
    h.tap(at);
    assert!(!egui::Popup::is_any_open(&h.ctx), "menu still open");
    assert_ne!(h.cursor, egui::CursorIcon::PointingHand);
    assert!(link_outlines(&h).is_empty(), "{:?}", link_outlines(&h));
    h.frames(2, vec![]);
    assert_eq!(h.app.chosen, None);
    assert_eq!(h.app.view.offset(), (0.0, 0.0));
}

#[test]
fn drag_starting_on_link_pans_and_does_not_follow() {
    let mut h = linking(&link_engine());
    let at = screen_pos(&h, 0, 100.0, 96.0);
    hover_link(&mut h, at);
    h.drag(at, vec2(0.0, -100.0));
    h.frames(2, vec![]);
    // Panned (kinetic scrolling may carry it further), not followed.
    let y = h.app.view.offset().1;
    assert!(y >= 90.0, "{y}");
    assert_eq!(h.app.chosen, None);
}

#[test]
fn click_in_paged_mode_shows_target_spread() {
    let mut h = linking(&link_engine());
    h.press(egui::Key::C, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(!h.app.view.continuous());
    click_link(&mut h, 0, 100.0, 96.0);
    assert_eq!(h.app.view.current_spread(), Some(5));
}

#[test]
fn click_on_web_link_opens_it() {
    let mut h = linking(&link_engine());
    click_link(&mut h, 0, 100.0, 206.0);
    assert_eq!(h.opened, vec!["https://example.org/".to_owned()]);
    assert_eq!(h.app.chosen, None);
}

#[test]
fn javascript_and_file_links_do_not_open() {
    let engine = TextEngine::new(&[&["text"] as &[&str]; 3]).with_links(
        0,
        vec![
            web("javascript:alert(1)", vec![area(72.0, 100.0, 100.0, 20.0)]),
            web("file:///etc/passwd", vec![area(72.0, 200.0, 100.0, 20.0)]),
            web("no scheme at all", vec![area(72.0, 300.0, 100.0, 20.0)]),
        ],
    );
    let mut h = linking(&engine);
    for y in [110.0, 210.0, 310.0] {
        click_link(&mut h, 0, 100.0, y);
    }
    assert!(h.opened.is_empty(), "{:?}", h.opened);
}

#[test]
fn uppercase_https_and_mailto_open() {
    let engine = TextEngine::new(&[&["text"] as &[&str]; 3]).with_links(
        0,
        vec![
            web("HTTPS://EXAMPLE.ORG/", vec![area(72.0, 100.0, 100.0, 20.0)]),
            web(
                "mailto:someone@example.org",
                vec![area(72.0, 200.0, 100.0, 20.0)],
            ),
        ],
    );
    let mut h = linking(&engine);
    click_link(&mut h, 0, 100.0, 110.0);
    click_link(&mut h, 0, 100.0, 210.0);
    assert_eq!(
        h.opened,
        vec![
            "HTTPS://EXAMPLE.ORG/".to_owned(),
            "mailto:someone@example.org".to_owned()
        ]
    );
}

#[test]
fn web_links_with_spaces_around_open_without_them() {
    let engine = TextEngine::new(&[&["text"] as &[&str]; 3]).with_links(
        0,
        vec![
            web(
                " \thttps://example.org/\n",
                vec![area(72.0, 100.0, 100.0, 20.0)],
            ),
            web(
                "\u{0}\u{1f} javascript:alert(1) ",
                vec![area(72.0, 200.0, 100.0, 20.0)],
            ),
        ],
    );
    let mut h = linking(&engine);
    click_link(&mut h, 0, 100.0, 110.0);
    click_link(&mut h, 0, 100.0, 210.0);
    assert_eq!(h.opened, vec!["https://example.org/".to_owned()]);
}

#[test]
fn flash_drawn_after_jump_and_gone_after_a_second() {
    let mut h = linking(&link_engine());
    click_link(&mut h, 0, 100.0, 96.0);
    h.until(|h| !flash_outlines(h).is_empty());
    assert!(!flash_outlines(&h).is_empty());
    let flash = flash_outlines(&h);
    assert_eq!(flash.len(), 1);
    // No line below 300 on page 5: a bar at its height.
    let at = screen_pos(&h, 5, 72.0, 300.0);
    assert!(
        (flash[0].center().y - at.y).abs() < 4.0,
        "{flash:?} vs {at:?}"
    );
    h.frames(70, vec![]);
    assert!(flash_outlines(&h).is_empty());
}

#[test]
fn new_jump_replaces_flash() {
    let engine = link_engine().with_links(
        5,
        vec![internal(
            vec![area(72.0, 280.0, 100.0, 30.0)],
            8,
            Some(85.0),
        )],
    );
    let mut h = linking(&engine);
    click_link(&mut h, 0, 100.0, 96.0);
    h.until(|h| !flash_outlines(h).is_empty());
    assert!(!flash_outlines(&h).is_empty());
    click_link(&mut h, 5, 100.0, 295.0);
    // Page 8's first line, from 90.4 down.
    let line = screen_pos(&h, 8, 72.0, 90.4);
    h.until(|h| {
        flash_outlines(h)
            .iter()
            .any(|r| (r.min - line).length() < 4.0)
    });
    let flash = flash_outlines(&h);
    assert_eq!(flash.len(), 1, "{flash:?}");
    assert!(
        (flash[0].min - line).length() < 4.0,
        "{flash:?} vs {line:?}"
    );
}

#[test]
fn reload_drops_links_and_flash() {
    // The jump lands on page 5, where each version has a link of its own.
    let old = link_engine().with_links(
        5,
        vec![web(
            "https://old.example/",
            vec![area(300.0, 250.0, 100.0, 30.0)],
        )],
    );
    let mut h = linking(&old);
    click_link(&mut h, 0, 100.0, 96.0);
    h.until(|h| !flash_outlines(h).is_empty());
    assert!(!flash_outlines(&h).is_empty());
    let new = TextEngine::new(&[&["text"] as &[&str]; 10]).with_links(
        5,
        vec![web(
            "https://new.example/",
            vec![area(72.0, 330.0, 100.0, 30.0)],
        )],
    );
    h.reload(Arc::new(new), recompiled_key());
    h.frames(1, vec![]);
    assert!(flash_outlines(&h).is_empty());
    let stale = screen_pos(&h, 5, 350.0, 265.0);
    h.frames(5, vec![Event::PointerMoved(stale)]);
    assert_eq!(h.cursor, egui::CursorIcon::Grab);
    let fresh = screen_pos(&h, 5, 100.0, 345.0);
    hover_link(&mut h, fresh);
}

#[test]
fn a_click_that_stops_a_glide_with_the_select_tool_follows_no_link() {
    let mut h = linking_everywhere();
    h.press(egui::Key::S, Modifiers::NONE);
    h.frames(2, vec![]);
    // With the tool on, Shift pans.
    h.modifiers = Modifiers::SHIFT;
    fling(&mut h);
    h.modifiers = Modifiers::NONE;
    let at = h.app.last_scroll.unwrap().inner.center();
    h.click(at);
    h.frames(2, vec![]);
    assert!(h.opened.is_empty(), "{:?}", h.opened);
    let after = h.app.view.offset();
    h.frames(5, vec![]);
    assert_eq!(h.app.view.offset(), after, "glided on");
}

#[test]
fn a_click_after_a_fling_across_pages_that_fit_follows_a_link() {
    let mut h = linking_everywhere();
    h.frames(2, vec![]);
    let at = h.app.last_scroll.unwrap().inner.center();
    fling_by(&mut h, at, vec2(-40.0, 0.0));
    h.frames(1, vec![]);
    // Nothing moves, but egui keeps the speed.
    assert_eq!(h.app.view.offset(), (0.0, 0.0));
    assert!(glide(&h).x.abs() >= GLIDE_CUTOFF, "{:?}", glide(&h));
    h.click(at);
    h.frames(2, vec![]);
    assert_eq!(h.opened, vec!["https://example.org/".to_owned()]);
}

#[test]
fn a_click_on_a_glide_slower_than_the_cut_off_follows_a_link() {
    let mut h = linking_everywhere();
    h.frames(2, vec![]);
    fling(&mut h);
    glide_until_slow(&mut h, |h| h.app.last_scroll.unwrap().id);
    let at = h.app.last_scroll.unwrap().inner.center();
    h.click(at);
    h.frames(2, vec![]);
    assert_eq!(h.opened, vec!["https://example.org/".to_owned()]);
    // The click ends the creep.
    assert_eq!(glide(&h), Vec2::ZERO, "still gliding");
    let after = h.app.view.offset();
    h.frames(5, vec![]);
    assert_eq!(h.app.view.offset(), after, "crept on");
}

#[test]
fn a_right_click_stops_a_glide() {
    let mut h = linking_everywhere();
    h.frames(2, vec![]);
    fling(&mut h);
    let at = h.app.last_scroll.unwrap().inner.center();
    h.drag_with(egui::PointerButton::Secondary, at, Vec2::ZERO);
    h.frames(2, vec![]);
    let after = h.app.view.offset();
    h.frames(5, vec![]);
    assert_eq!(h.app.view.offset(), after, "glided on");
}

#[test]
fn a_click_that_stops_a_glide_follows_no_link() {
    let mut h = linking_everywhere();
    h.frames(2, vec![]);
    fling(&mut h);
    let at = h.app.last_scroll.unwrap().inner.center();
    h.click(at);
    h.frames(2, vec![]);
    assert!(h.opened.is_empty(), "{:?}", h.opened);
    let after = h.app.view.offset();
    h.frames(5, vec![]);
    assert_eq!(h.app.view.offset(), after, "glided on");
    // The next click is a click again.
    h.click(at);
    h.frames(2, vec![]);
    assert_eq!(h.opened, vec!["https://example.org/".to_owned()]);
}

#[test]
fn a_tap_that_stops_a_glide_follows_no_link() {
    let mut h = linking_everywhere();
    h.frames(2, vec![]);
    fling(&mut h);
    let at = h.app.last_scroll.unwrap().inner.center();
    h.tap(at);
    h.frames(2, vec![]);
    assert!(h.opened.is_empty(), "{:?}", h.opened);
    let after = h.app.view.offset();
    h.frames(5, vec![]);
    assert_eq!(h.app.view.offset(), after, "glided on");
    // The next tap is a click again.
    h.tap(at);
    h.frames(2, vec![]);
    assert_eq!(h.opened, vec!["https://example.org/".to_owned()]);
}

/// Eleven pages full of lines of words, so a word is under the
/// pointer wherever a glide stops, long enough that a word selected
/// there puts no handle under the pointer; with the select tool on.
fn text_everywhere() -> Harness {
    let line = format!("the cat {}", "abcdefghijklmnopqrstuvwxyz ".repeat(3));
    let lines = vec![line.as_str(); 34];
    let engine = TextEngine::new(&[lines.as_slice(); 11]);
    let mut h = searching(&engine);
    h.until(|h| {
        matches!(
            h.app.session.texts().get(0),
            noido_core::PageTextState::Known(_)
        )
    });
    h.press(egui::Key::S, Modifiers::NONE);
    h.frames(2, vec![]);
    h
}

/// Flings the pages with Shift held, which pans with the select tool
/// on, and stops the glide with a click at the pages' centre with
/// `modifiers` held; returns where it clicked.
fn stop_a_glide_with_a_click(h: &mut Harness, modifiers: Modifiers) -> egui::Pos2 {
    h.modifiers = Modifiers::SHIFT;
    fling(h);
    h.modifiers = modifiers;
    // On a line of text where this glide stops, not between two.
    let at = h.app.last_scroll.unwrap().inner.center() - vec2(0.0, 8.0);
    h.click(at);
    h.modifiers = Modifiers::NONE;
    at
}

#[test]
fn a_click_that_stops_a_glide_keeps_the_selection() {
    let mut h = text_everywhere();
    drag_text(&mut h, 0, (73.0, 95.0), (112.0, 95.0), Modifiers::NONE);
    assert_eq!(selected_on(&h, 0), Some(0..7));
    let selection = h.app.select.selection;
    let at = stop_a_glide_with_a_click(&mut h, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(h.app.select.selection, selection);
    // The next click is a click again.
    past_double_click(&mut h);
    h.click(at);
    h.frames(1, vec![]);
    assert_eq!(h.app.select.selection, None);
}

#[test]
fn a_click_that_stops_a_glide_selects_no_highlight() {
    let mut h = text_everywhere();
    let caret = |page| Caret { page, char: 0 };
    h.app.session.annotations_mut().add(Annotation::new(
        caret(0),
        caret(10),
        HighlightColour::Yellow,
    ));
    let at = stop_a_glide_with_a_click(&mut h, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(h.app.select.editing, None);
    // The next click is a click again.
    past_double_click(&mut h);
    h.click(at);
    h.frames(1, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
}

#[test]
fn a_double_click_that_stops_a_glide_selects_no_word() {
    let mut h = text_everywhere();
    let at = stop_a_glide_with_a_click(&mut h, Modifiers::NONE);
    h.click(at);
    h.frames(2, vec![]);
    assert_eq!(h.app.select.selection, None);
    // The next double click is a double click again.
    past_double_click(&mut h);
    h.click(at);
    h.click(at);
    h.frames(1, vec![]);
    assert!(h.app.select.selection.is_some());
}

#[test]
fn a_shift_click_that_stops_a_glide_extends_no_selection() {
    let mut h = text_everywhere();
    drag_text(&mut h, 0, (73.0, 95.0), (112.0, 95.0), Modifiers::NONE);
    let selection = h.app.select.selection;
    let at = stop_a_glide_with_a_click(&mut h, Modifiers::SHIFT);
    h.frames(2, vec![]);
    assert_eq!(h.app.select.selection, selection);
    // The next Shift+click extends again.
    past_double_click(&mut h);
    h.modifiers = Modifiers::SHIFT;
    h.click(at);
    h.modifiers = Modifiers::NONE;
    h.frames(1, vec![]);
    assert_ne!(h.app.select.selection, selection);
}

#[test]
fn a_triple_click_that_stops_a_glide_selects_a_word() {
    let mut h = text_everywhere();
    let at = stop_a_glide_with_a_click(&mut h, Modifiers::NONE);
    h.click(at);
    h.click(at);
    h.frames(2, vec![]);
    let (start, end) = h.app.select.selection.unwrap().carets().unwrap();
    assert_eq!(end.char - start.char, 26, "not a word");
    // Not for want of a line there: three clicks after it select it.
    past_double_click(&mut h);
    h.click(at);
    h.click(at);
    h.click(at);
    h.frames(2, vec![]);
    let (start, end) = h.app.select.selection.unwrap().carets().unwrap();
    assert_eq!(end.char - start.char, 89, "not the line");
}

#[test]
fn reload_drops_a_click_from_the_old_version() {
    let mut h = linking(&link_engine());
    let at = screen_pos(&h, 0, 100.0, 206.0);
    hover_link(&mut h, at);
    // Clicked in the frame before the reload, followed in the next.
    h.click(at);
    assert!(h.app.clicked_link.is_some(), "no click waiting");
    h.reload(Arc::new(link_engine()), recompiled_key());
    h.frames(2, vec![]);
    assert!(h.opened.is_empty(), "{:?}", h.opened);
}

#[test]
fn reload_drops_a_pagelet_click_from_the_old_version() {
    let mut h = pagelet_linking(&[0], 0);
    let at = pagelet_pos(&h, 100.0, 206.0);
    h.click(at);
    assert!(h.app.clicked_target.is_some(), "no click waiting");
    h.reload(Arc::new(link_engine()), recompiled_key());
    h.frames(2, vec![]);
    assert!(h.opened.is_empty(), "{:?}", h.opened);
}

#[test]
fn a_link_drops_the_screen_edge() {
    let mut h = linking(&link_engine());
    fading_edge(&mut h);
    click_link(&mut h, 0, 100.0, 96.0);
    assert_eq!(h.app.chosen, Some(5), "the link wasn't followed");
    assert!(h.app.screen_edge.is_none());
}

#[test]
fn forward_drops_the_screen_edge() {
    let mut h = linking(&link_engine());
    click_link(&mut h, 0, 100.0, 96.0);
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    h.frames(2, vec![]);
    fading_edge(&mut h);
    h.press(egui::Key::ArrowRight, Modifiers::ALT);
    h.frames(1, vec![]);
    assert_eq!(h.centre().page, 5, "Forward didn't go");
    assert!(h.app.screen_edge.is_none());
}

#[test]
fn a_search_hit_drops_the_screen_edge() {
    let mut h = searching(&TextEngine::cats());
    search_for(&mut h, "cat");
    assert_eq!(h.app.session.search().hits().current(), Some(0), "no hit");
    // Set after the search, so it can't time out while that runs.
    fading_edge(&mut h);
    let before = h.app.view.offset();
    h.app.go_to_hit(1);
    assert_ne!(h.app.view.offset(), before, "the view didn't move");
    assert!(h.app.screen_edge.is_none());
}

#[test]
fn a_search_hit_in_view_keeps_the_screen_edge() {
    let mut h = searching(&TextEngine::cats());
    search_for(&mut h, "dog");
    assert_eq!(h.app.session.search().hits().current(), Some(0), "no hit");
    // Set after the search, so it can't time out while that runs.
    fading_edge(&mut h);
    let before = h.app.view.offset();
    h.app.go_to_hit(0);
    assert_eq!(h.app.view.offset(), before, "the view moved");
    assert!(h.app.screen_edge.is_some(), "dropped");
}

#[test]
fn back_before_the_flash_comes_drops_it() {
    let mut h = linking(&link_engine());
    click_link(&mut h, 0, 100.0, 96.0);
    // At once, before the links thread says where the target is.
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    h.frames(10, vec![]);
    assert!(h.app.links.flash(h.time).is_none(), "flashed");
}

#[test]
fn back_drops_the_link_flash() {
    let mut h = linking(&link_engine());
    click_link(&mut h, 0, 100.0, 96.0);
    h.until(|h| !flash_outlines(h).is_empty());
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    h.frames(2, vec![]);
    assert!(flash_outlines(&h).is_empty());
    assert!(h.app.links.flash(h.time).is_none(), "still running");
}

#[test]
fn tab_never_focuses_the_page_area() {
    let mut h = linking(&link_engine());
    for _ in 0..40 {
        h.press(egui::Key::Tab, Modifiers::NONE);
        let focused = h.ctx.memory(|m| m.focused());
        if let Some(response) = focused.and_then(|id| h.ctx.read_response(id)) {
            assert!(
                response.rect.height() < 2000.0,
                "the page area took focus: {:?}",
                response.rect
            );
        }
    }
}

/// The title bar's empty part takes clicks and drags (to maximise and
/// to move the window), not focus: focused, it would take the arrow
/// keys from scrolling.
#[test]
fn tab_never_focuses_the_title_bar_background() {
    let mut h = Harness::new();
    for _ in 0..40 {
        h.press(egui::Key::Tab, Modifiers::NONE);
        let focused = h.ctx.memory(|m| m.focused());
        if let Some(response) = focused.and_then(|id| h.ctx.read_response(id)) {
            assert!(
                response.rect.width() < h.size.x,
                "the title bar's background took focus: {:?}",
                response.rect
            );
        }
    }
}
