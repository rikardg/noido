use super::*;

/// Like [`FlowEngine`], but pages 1 to 4 hold a picture each and no
/// text: all four are at the character that page 5 starts with.
struct PicturesEngine;
struct PicturesDocument;

impl PdfEngine for PicturesEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(PicturesDocument))
    }
}

impl Document for PicturesDocument {
    fn page_count(&self) -> usize {
        BlankDocument.page_count()
    }
    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        BlankDocument.page_size(page)
    }
    fn render_tile(&self, page: usize, s: f32, r: PixelRect) -> Result<Rgba8Image, EngineError> {
        BlankDocument.render_tile(page, s, r)
    }
    fn locations(&self) -> noido_engine::LocationMap {
        let run = |page: usize| {
            let picture = (1..5).contains(&page);
            let char = match page {
                0 => 0,
                1..5 => 100,
                _ => (page - 4) * 100,
            };
            noido_engine::Run {
                start: noido_engine::Location { part: 0, char },
                chars: if picture { 0 } else { 100 },
                drawn: if picture { 0 } else { 100 },
                top: 72.0,
                bottom: if picture { 700.0 } else { 84.0 },
            }
        };
        noido_engine::LocationMap::from_lines((0..10).map(|page| vec![run(page)]).collect())
    }
}

/// Clicks `button` (the mouse's back or forward) mid-window.
fn mouse_button(h: &mut Harness, button: egui::PointerButton) {
    let pos = pos2(h.size.x / 2.0, h.size.y / 2.0);
    let event = |pressed| Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frames(1, vec![Event::PointerMoved(pos)]);
    h.frames(1, vec![event(true)]);
    h.frames(1, vec![event(false)]);
    h.frames(1, vec![]);
}

fn shows_status(h: &Harness, start: &str) -> bool {
    h.texts().iter().any(|t| t.starts_with(start))
}

#[test]
fn title_bar_shows_the_printed_number() {
    let mut h = linking(&labelled());
    h.until(numbers_known);
    h.frames(1, vec![]);
    assert!(shows_status(&h, "i (1 / 4) · "), "{:?}", h.texts());
}

#[test]
fn title_bar_shows_file_numbers_before_the_reply() {
    let engine = labelled().gated_links();
    let mut h = linking(&engine);
    h.frames(3, vec![]);
    assert!(shows_status(&h, "1 / 4 · "), "{:?}", h.texts());
    engine.open_link_gate();
}

#[test]
fn thumbnail_label_shows_both_numbers() {
    let mut h = linking(&labelled());
    h.app.sidebar.open = true;
    h.until(numbers_known);
    h.frames(2, vec![]);
    assert!(h.text_color("i (1)").is_some(), "{:?}", h.texts());
}

#[test]
fn search_card_shows_both_numbers() {
    let engine = TextEngine::cats().with_labels(&[None, None, Some("iii")]);
    let (linker, searcher) = (engine.clone(), engine.clone());
    let mut h = Harness::build_with(Arc::new(engine), move |app| {
        app.with_linker(noido_render::Linker::start(
            Arc::new(linker),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        ))
        .with_text(
            Arc::new(searcher),
            PdfBytes::default(),
            noido_render::Transforms::default(),
        )
    });
    h.until(numbers_known);
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    assert!(h.text_color("Page iii (3)").is_some(), "{:?}", h.texts());
}

#[test]
fn no_labels_look_as_before() {
    let engine = TextEngine::new(&[&["one"], &["two"]]);
    let mut h = linking(&engine);
    h.app.sidebar.open = true;
    h.frames(5, vec![]);
    assert!(shows_status(&h, "1 / 2 · "), "{:?}", h.texts());
    assert!(h.text_color("1").is_some(), "{:?}", h.texts());
}

#[test]
fn reload_keeps_labels_until_the_reply() {
    let mut h = linking(&labelled());
    h.until(numbers_known);
    let new = TextEngine::new(&[&["one"]])
        .with_labels(&[Some("x")])
        .gated_links();
    h.reload(Arc::new(new.clone()), recompiled_key());
    h.frames(2, vec![]);
    assert!(shows_status(&h, "i (1 / 1) · "), "{:?}", h.texts());
    new.open_link_gate();
    h.until(|h| shows_status(h, "x (1 / 1) · "));
    assert!(shows_status(&h, "x (1 / 1) · "), "{:?}", h.texts());
}

#[test]
fn long_label_keeps_the_file_number_at_narrow_width() {
    let label = "A label far too long to fit under any thumbnail at all";
    let engine = TextEngine::new(&[&["one"]]).with_labels(&[Some(label)]);
    let mut h = linking(&engine);
    h.app.sidebar.open = true;
    h.app.sidebar.width = noido_core::SIDEBAR_MIN_WIDTH;
    h.until(numbers_known);
    h.frames(2, vec![]);
    let shown = h
        .texts()
        .into_iter()
        .find(|t| t.ends_with("… (1)"))
        .unwrap_or_else(|| panic!("no elided number: {:?}", h.texts()));
    assert!(shown.starts_with("A label"), "{shown}");
    assert!(shown.len() < label.len(), "{shown}");
}

#[test]
fn following_a_link_and_going_back() {
    let mut h = linking(&link_engine());
    click_link(&mut h, 0, 100.0, 96.0);
    assert_eq!(h.centre().page, 5);
    go_to(&mut h, 7);
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(h.centre().page, 0);
    h.press(egui::Key::ArrowRight, Modifiers::ALT);
    assert_eq!(h.centre().page, 7);
}

#[test]
fn thumbnail_click_adds_an_entry() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    click_thumbnail(&mut h, 2);
    assert_eq!(h.app.current_page(), Some(2));
    assert_eq!(h.app.history.back_entries().len(), 1);
    mouse_button(&mut h, egui::PointerButton::Extra1);
    assert_eq!(h.app.current_page(), Some(0));
    mouse_button(&mut h, egui::PointerButton::Extra2);
    assert_eq!(h.app.current_page(), Some(2));
}

/// How many places Back has to go to.
fn back_count(h: &Harness) -> usize {
    h.app.history.back_entries().len()
}

#[test]
fn a_thumbnail_click_that_moves_nothing_adds_no_entry() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    click_thumbnail(&mut h, 0);
    assert_eq!(h.app.chosen, Some(0), "not clicked");
    assert_eq!(back_count(&h), 0, "at its top already");
    // From the middle of a page, its thumbnail goes to its top.
    go_to(&mut h, 1);
    h.press(egui::Key::ArrowDown, Modifiers::NONE);
    let read_to = h.centre();
    let page = h.app.current_page().unwrap();
    click_thumbnail(&mut h, page);
    assert!(h.distance_from_centre(read_to) > 1.0, "did not move");
    assert_eq!(back_count(&h), 1);
    click_thumbnail(&mut h, page);
    click_thumbnail(&mut h, page);
    assert_eq!(back_count(&h), 1);
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert!(h.distance_from_centre(read_to) < 1.0);
    // Nor does it take Forward away.
    let back_at = h.app.view.offset();
    h.press(egui::Key::ArrowRight, Modifiers::ALT);
    click_thumbnail(&mut h, page);
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(h.app.view.offset(), back_at);
    assert_eq!(h.app.history.forward_entries().len(), 1);
}

/// At the end of the document the last page's top can't reach the
/// view's top.
#[test]
fn repeated_clicks_on_the_last_thumbnail_are_one_entry() {
    for width in [700.0, 733.3, 782.6, 823.9, 901.7, 1100.0] {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        h.size = vec2(width, 787.7);
        h.frames(3, vec![]);
        wheel_sidebar(&mut h, -100_000.0);
        for _ in 0..3 {
            click_thumbnail(&mut h, 9);
        }
        assert_eq!(back_count(&h), 1, "at width {width}");
    }
}

/// egui rounds the size of the pages to its grid, so the end it stops
/// at is not quite the view's.
#[test]
fn end_twice_is_one_entry() {
    for (width, height, sidebar) in [(600.0, 901.1, false), (622.2, 787.7, true)] {
        let mut h = Harness::new();
        h.app.sidebar.open = sidebar;
        h.size = vec2(width, height);
        h.frames(3, vec![]);
        for _ in 0..3 {
            h.press(egui::Key::End, Modifiers::NONE);
            h.frames(2, vec![]);
        }
        assert_eq!(back_count(&h), 1, "at {width} by {height}");
    }
}

/// A thumbnail click on the page shown leaves the marks on it.
#[test]
fn a_jump_that_moves_nothing_keeps_the_marks() {
    let mut h = linking(&link_engine());
    h.app.sidebar.open = true;
    h.frames(3, vec![]);
    fading_edge(&mut h);
    click_thumbnail(&mut h, 0);
    assert_eq!(h.app.chosen, Some(0), "not clicked");
    assert!(h.app.screen_edge.is_some(), "the line was dropped");
    let area = noido_text::Rect {
        x: 72.0,
        y: 90.0,
        width: 100.0,
        height: 12.0,
    };
    h.app.links.show_flash(0, area, h.time);
    click_thumbnail(&mut h, 0);
    assert!(h.app.links.flash(h.time).is_some(), "the flash was dropped");
    click_thumbnail(&mut h, 1);
    assert!(h.app.screen_edge.is_none(), "the line stayed");
    assert!(h.app.links.flash(h.time).is_none(), "the flash stayed");
}

/// A followed link flashes its target, whether or not the view moved.
#[test]
fn a_link_to_the_place_shown_flashes_again() {
    let mut h = outline_ready(&outline_engine());
    for _ in 0..2 {
        click_row(&mut h, "Chapter 2");
        h.until(|h| h.app.links.flash(h.time).is_some());
        assert!(h.app.links.flash(h.time).is_some(), "no flash");
        past_double_click(&mut h);
        h.frames(70, vec![]);
        assert!(h.app.links.flash(h.time).is_none(), "still running");
    }
    assert_eq!(back_count(&h), 1);
}

/// Where a spread's shorter page ends, the centre of the view is beside
/// it, and many views have the same point of the page nearest.
#[test]
fn a_jump_beside_a_short_page_comes_back() {
    let size = |page: usize| Size {
        width: 300.0 + 97.0 * (page % 4) as f32,
        height: 420.0 + 130.3 * (page % 3) as f32,
    };
    let mut h = searching(&TextEngine {
        sizes: Arc::new((0..10).map(size).collect()),
        ..TextEngine::cats()
    });
    h.app.pending_view_mode = Some(ViewMode {
        dual: true,
        continuous: true,
    });
    h.size = vec2(723.6, 787.7);
    h.frames(3, vec![]);
    let mut seen = Vec::new();
    for page in [1, 2, 3, 5, 9] {
        let before = h.app.view.offset().1;
        h.app.arrival = Some((Target::Page(page), true));
        h.frames(3, vec![]);
        if (h.app.view.offset().1 - before).abs() > 1.0 {
            seen.push(before);
        }
    }
    assert!(seen.len() >= 3, "{seen:?}");
    while let Some(was) = seen.pop() {
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        h.frames(2, vec![]);
        let now = h.app.view.offset().1;
        assert!((now - was).abs() < 1.0, "back at {now}, not {was}");
    }
}

/// Jumps to each of `pages` in turn, as a link from outside does.
fn jump_through(h: &mut Harness, pages: &[usize]) {
    for &page in pages {
        h.app.arrival = Some((Target::Page(page), true));
        h.frames(3, vec![]);
    }
}

#[test]
fn back_after_a_version_with_shorter_pages_is_on_the_same_page() {
    let mut h = Harness::build_with(Arc::new(SizedEngine::letter(10)), |app| app);
    jump_through(&mut h, &[4]);
    let left = h.centre();
    assert_eq!(left.page, 4);
    assert!(left.y > 200.0, "{left:?}");
    jump_through(&mut h, &[8]);
    let short = Size {
        width: 612.0,
        height: 150.0,
    };
    h.reload(Arc::new(SizedEngine(10, short)), recompiled_key());
    h.frames(2, vec![]);
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    h.frames(2, vec![]);
    assert_eq!(h.app.current_page(), Some(4));
}

/// The characters are on the pages they were on: Back still tells
/// pictures at one character apart.
#[test]
fn back_after_a_version_with_the_same_text_is_exact() {
    let mut h = Harness::build_with(Arc::new(PicturesEngine), |app| app);
    jump_through(&mut h, &[3]);
    let was = h.app.view.offset().1;
    jump_through(&mut h, &[8]);
    h.reload(Arc::new(PicturesEngine), recompiled_key());
    h.frames(2, vec![]);
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    h.frames(2, vec![]);
    let now = h.app.view.offset().1;
    assert!((now - was).abs() < 1.0, "back at {now}, not {was}");
}

/// With every page in view Back has nowhere to go; zoomed in again it
/// has.
#[test]
fn back_with_all_pages_in_view_keeps_the_history() {
    let mut h = Harness::build_with(Arc::new(SizedEngine::letter(4)), |app| app);
    jump_through(&mut h, &[1, 3]);
    assert_eq!(back_count(&h), 2);
    let mut steps = 0;
    while h.app.view.layout().content_height() > h.app.view.viewport_size().1 {
        h.press(egui::Key::Minus, Modifiers::COMMAND);
        h.frames(2, vec![]);
        steps += 1;
        assert!(steps < 50, "the pages never fit");
    }
    let was = h.app.history.clone();
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    h.press(egui::Key::ArrowRight, Modifiers::ALT);
    assert_eq!(h.app.history, was);
    for _ in 0..steps {
        h.press(egui::Key::Plus, Modifiers::COMMAND);
        h.frames(2, vec![]);
    }
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    h.frames(2, vec![]);
    assert_eq!(h.app.current_page(), Some(1));
    assert_eq!(back_count(&h), 1);
}

/// The pages of a new version are others: Back finds the text it left.
#[test]
fn back_after_text_was_laid_out_anew_goes_to_its_character() {
    let mut h = Harness::build_with(Arc::new(PicturesEngine), |app| app);
    jump_through(&mut h, &[5, 8]);
    h.reload(Arc::new(FlowEngine), recompiled_key());
    h.frames(2, vec![]);
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    h.frames(2, vec![]);
    // Character 100 began page 5; now it begins page 1.
    let here = noido_engine::Location { part: 0, char: 100 };
    assert_eq!(
        h.app.view.here(&h.app.locations),
        Some(noido_core::Place::Text(here))
    );
    assert_eq!(h.app.current_page(), Some(1));
}

#[test]
fn jumps_between_pages_of_pictures_come_back() {
    let mut h = sidebar_on(Arc::new(PicturesEngine));
    let ways: [fn(&mut Harness, usize); 2] = [click_thumbnail, |h, page| {
        h.app.arrival = Some((Target::Page(page), true));
        h.frames(3, vec![]);
    }];
    for go in ways {
        // On, and back over the same pages: a character of text is the
        // same on all of them.
        let mut seen = Vec::new();
        for page in [1, 2, 1] {
            seen.push(h.app.view.offset().1);
            go(&mut h, page);
            assert_eq!(back_count(&h), seen.len(), "to page {page}");
            go(&mut h, page);
            assert_eq!(back_count(&h), seen.len(), "to page {page} again");
        }
        while let Some(was) = seen.pop() {
            h.press(egui::Key::ArrowLeft, Modifiers::ALT);
            h.frames(2, vec![]);
            let now = h.app.view.offset().1;
            assert!((now - was).abs() < 1.0, "back at {now}, not {was}");
        }
        assert_eq!(back_count(&h), 0);
    }
}

#[test]
fn a_link_to_the_place_shown_adds_no_entry() {
    let mut h = outline_ready(&outline_engine());
    for _ in 0..2 {
        click_row(&mut h, "Chapter 2");
        past_double_click(&mut h);
    }
    assert_eq!(h.app.chosen, Some(5));
    assert_eq!(back_count(&h), 1);
}

#[test]
fn a_hit_already_in_view_adds_no_entry() {
    let mut pages: Vec<&[&str]> = vec![&["a dog"]; 10];
    pages[0] = &["the cat sat", "a cat"];
    pages[7] = &["one cat"];
    let mut h = searching(&TextEngine::new(&pages));
    search_for(&mut h, "cat");
    assert_eq!(h.app.view.offset().1, 0.0);
    assert_eq!(back_count(&h), 0);
    h.press(egui::Key::G, Modifiers::COMMAND);
    assert_eq!(h.app.session.search().hits().current(), Some(1));
    assert_eq!(back_count(&h), 0);
    // The first hit that moves the view adds the search's one entry.
    h.press(egui::Key::G, Modifiers::COMMAND);
    assert_eq!(h.app.view.centre_page(), Some(7));
    assert_eq!(back_count(&h), 1);
    mouse_button(&mut h, egui::PointerButton::Extra1);
    assert_eq!(h.app.view.offset().1, 0.0);
}

#[test]
fn home_and_end_jump_pages_and_come_back() {
    let mut h = Harness::new();
    go_to(&mut h, 5);
    let read_to = h.centre();
    h.press(egui::Key::Home, Modifiers::NONE);
    assert_eq!(h.centre().page, 0);
    assert_eq!(h.app.view.offset().1, 0.0);
    h.press(egui::Key::Home, Modifiers::NONE);
    assert_eq!(
        h.app.history.back_entries().len(),
        1,
        "a press that moves nothing adds no entry"
    );
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert!(h.distance_from_centre(read_to) < 1.0);
    h.press(egui::Key::End, Modifiers::NONE);
    assert_eq!(h.centre().page, 9);
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(h.centre().page, 5);
}

#[test]
fn back_keeps_the_zoom_and_modes() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    click_thumbnail(&mut h, 2);
    h.press(egui::Key::Plus, Modifiers::COMMAND);
    h.press(egui::Key::D, Modifiers::NONE);
    let before = (h.app.view.mode(), h.app.view.scale(), h.app.view.dual());
    mouse_button(&mut h, egui::PointerButton::Extra1);
    assert_eq!(h.app.current_page(), Some(0));
    assert_eq!(
        (h.app.view.mode(), h.app.view.scale(), h.app.view.dual()),
        before
    );
}

#[test]
fn a_search_is_one_entry() {
    let engine = TextEngine::cats();
    let mut h = searching(&engine);
    search_for(&mut h, "cat");
    assert_eq!(h.app.view.centre_page(), Some(2));
    h.press(egui::Key::G, Modifiers::COMMAND);
    assert_eq!(h.app.view.centre_page(), Some(7));
    mouse_button(&mut h, egui::PointerButton::Extra1);
    assert_eq!(h.app.view.centre_page(), Some(0));
    assert!(h.app.history.back_entries().is_empty());
}

#[test]
fn back_stops_at_a_thumbnail_clicked_between_hits() {
    let mut h = searching(&more_cats());
    search_for(&mut h, "cat");
    assert_eq!(h.app.view.centre_page(), Some(2));
    click_tab(&mut h, SidebarTab::Thumbnails);
    h.frames(3, vec![]);
    click_thumbnail(&mut h, 0);
    let opened = h.app.view.offset().1;
    assert_eq!(back_count(&h), 2);
    // On to page 7, one entry: from the thumbnail on it is one jump.
    for page in [2, 2, 5, 7] {
        h.press(egui::Key::G, Modifiers::COMMAND);
        h.frames(2, vec![]);
        assert_eq!(current_hit_page(&h), Some(page));
        assert_eq!(back_count(&h), 3, "at the hit on page {page}");
    }
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    h.frames(2, vec![]);
    let now = h.app.view.offset().1;
    assert!((now - opened).abs() < 1.0, "back at {now}, not {opened}");
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(h.app.view.centre_page(), Some(2));
}

#[test]
fn a_thumbnail_that_moves_nothing_adds_no_entry_between_hits() {
    let mut h = searching(&more_cats());
    h.press(egui::Key::C, Modifiers::NONE);
    search_for(&mut h, "cat");
    assert_eq!(h.app.view.current_spread(), Some(2));
    assert_eq!(back_count(&h), 1);
    click_tab(&mut h, SidebarTab::Thumbnails);
    h.frames(3, vec![]);
    click_thumbnail(&mut h, 2);
    while h.app.view.current_spread() == Some(2) {
        h.press(egui::Key::G, Modifiers::COMMAND);
    }
    assert_eq!(h.app.view.current_spread(), Some(5));
    assert_eq!(back_count(&h), 1);
}

#[test]
fn ctrl_g_after_reading_away_adds_an_entry() {
    let engine = TextEngine::cats();
    let mut h = searching(&engine);
    search_for(&mut h, "cat");
    go_to(&mut h, 4);
    let read_to = h.app.view.centre_page();
    h.press(egui::Key::G, Modifiers::COMMAND);
    assert_eq!(h.app.view.centre_page(), Some(7));
    mouse_button(&mut h, egui::PointerButton::Extra1);
    assert_eq!(h.app.view.centre_page(), read_to);
}

#[test]
fn history_is_in_the_saved_state() {
    let mut h = linking(&link_engine());
    click_link(&mut h, 0, 100.0, 96.0);
    let state = h.app.doc_state().unwrap();
    assert_eq!(state.history.back_entries().len(), 1);
    assert_eq!(
        state.history.back_entries()[0].page(&noido_engine::LocationMap::identity()),
        Some(0)
    );
}

#[test]
fn back_after_the_file_got_shorter() {
    let mut h = sidebar_on(Arc::new(BlankEngine30));
    go_to(&mut h, 20);
    wheel_sidebar(&mut h, 100_000.0);
    click_thumbnail(&mut h, 1);
    assert_eq!(h.app.current_page(), Some(1));
    h.reload(Arc::new(BlankEngine), recompiled_key());
    assert_eq!(h.app.current_page(), Some(1));
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(h.centre().page, 9);
}

#[test]
fn back_does_nothing_behind_the_settings() {
    let mut h = linking(&link_engine());
    click_link(&mut h, 0, 100.0, 96.0);
    h.press(egui::Key::Comma, Modifiers::COMMAND);
    assert!(h.app.settings_page.is_some());
    mouse_button(&mut h, egui::PointerButton::Extra1);
    assert_eq!(h.centre().page, 5);
}

#[test]
fn a_new_query_without_moving_adds_no_entry() {
    let engine = TextEngine::cats();
    let mut h = searching(&engine);
    search_for(&mut h, "cat");
    assert_eq!(h.app.view.centre_page(), Some(2));
    h.press(egui::Key::Escape, Modifiers::NONE);
    search_for(&mut h, "cat");
    mouse_button(&mut h, egui::PointerButton::Extra1);
    assert_eq!(h.app.view.centre_page(), Some(0));
    assert!(h.app.history.back_entries().is_empty());
}

// ---- Arriving from a link ----

#[test]
fn opens_at_the_linked_page() {
    let h = Harness::build(|app| app.opening_at(Some(Target::Page(5))));
    assert_eq!(h.centre().page, 5);
    assert_eq!(h.app.current_page(), Some(5));
    assert!(h.app.history.back_entries().is_empty());
}

#[test]
fn opening_at_a_page_of_no_pages_does_nothing() {
    let h = harness_with_no_pages(|app| app.opening_at(Some(Target::Page(2))));
    assert_eq!(h.app.current_page(), None);
}

#[test]
fn opening_past_the_end_goes_to_the_last_page() {
    let h = Harness::build(|app| app.opening_at(Some(Target::Page(99))));
    assert_eq!(h.app.current_page(), Some(9));
}

#[test]
fn opening_at_a_page_keeps_the_remembered_place_for_back() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = Harness::build(|app| {
        app.with_persistence(
            Store::at(dir.path()),
            test_slot(dir.path()),
            Some(remembered(7)),
        )
        .opening_at(Some(Target::Page(2)))
    });
    assert_eq!(h.app.current_page(), Some(2));
    assert_eq!(
        h.app.view.state().unwrap().zoom,
        noido_core::ZoomMode::Custom
    );
    assert!((h.app.view.scale() - 0.8).abs() < 1e-4);
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(h.centre().page, 7);
}

#[test]
fn hand_over_jumps_and_back_returns() {
    let activation = crate::instance::Activation::default();
    let mut h = Harness::build(|app| app.with_activation(activation.clone()));
    go_to(&mut h, 4);
    activation.request(Some(Target::Page(8)));
    h.frames(1, vec![]);
    assert_eq!(h.app.current_page(), Some(8));
    assert!(h.commands.contains(&egui::ViewportCommand::Focus));
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(h.centre().page, 4);
}

#[test]
fn a_hand_over_while_starting_wins_over_the_launch_s_own_page() {
    // A second launch can hand over before the first frame.
    let activation = crate::instance::Activation::default();
    activation.request(Some(Target::Page(8)));
    let h = Harness::build(|app| {
        app.opening_at(Some(Target::Page(2)))
            .with_activation(activation.clone())
    });
    assert_eq!(h.app.current_page(), Some(8));
    assert!(activation.take().is_none(), "left set");
}

#[test]
fn hand_over_without_a_page_only_comes_forward() {
    let activation = crate::instance::Activation::default();
    let mut h = Harness::build(|app| app.with_activation(activation.clone()));
    go_to(&mut h, 4);
    let page = h.centre().page;
    activation.request(None);
    h.frames(1, vec![]);
    assert_eq!(h.centre().page, page);
    assert!(h.app.history.back_entries().is_empty());
}

fn in_text(page: usize, part: usize, char: usize) -> Target {
    Target::Text {
        page,
        at: noido_engine::Location { part, char },
    }
}

#[test]
fn a_place_in_text_is_the_page_in_a_document_of_fixed_pages() {
    for (page, shown) in [(5, 5), (99, 9)] {
        let h = Harness::build(|app| app.opening_at(Some(in_text(page, 2, 30))));
        assert_eq!(h.app.current_page(), Some(shown));
    }
    let h = harness_with_no_pages(|app| app.opening_at(Some(in_text(2, 0, 0))));
    assert_eq!(h.app.current_page(), None);
}

#[test]
fn opens_at_the_linked_text_on_whatever_page_it_is() {
    let flow =
        |target| Harness::build_with(Arc::new(FlowEngine), |app| app.opening_at(Some(target)));
    // A hundred characters a page: 640 is on page 6.
    for (target, page) in [
        (in_text(2, 0, 640), 6),
        (in_text(6, 0, 600), 6),
        (in_text(2, 0, 1001), 2),
        (in_text(2, 7, 0), 2),
        (in_text(99, 7, usize::MAX), 9),
    ] {
        let h = flow(target.clone());
        assert_eq!(h.app.current_page(), Some(page), "{target:?}");
        assert!(h.app.history.back_entries().is_empty());
    }
}

#[test]
fn back_returns_from_a_place_in_text() {
    let activation = crate::instance::Activation::default();
    let mut h = Harness::build_with(Arc::new(FlowEngine), |app| {
        app.with_activation(activation.clone())
    });
    go_to(&mut h, 4);
    let page = h.centre().page;
    activation.request(Some(in_text(2, 0, 830)));
    h.frames(1, vec![]);
    assert_eq!(h.app.current_page(), Some(8));
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(h.centre().page, page);
}

/// A harness on ten pages with a place named "sec" on page 6, opening
/// at `target`.
fn named_places(target: Target) -> Harness {
    let engine = TextEngine::new(&[&["a line"] as &[&str]; 10]).with_named("sec", 6);
    let linker = engine.clone();
    Harness::build_with(Arc::new(engine), move |app| {
        app.with_linker(noido_render::Linker::start(
            Arc::new(linker),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        ))
        .opening_at(Some(target))
    })
}

#[test]
fn named_place_is_followed() {
    let mut h = named_places(Target::Named("sec".into()));
    h.until(|h| h.app.current_page() == Some(6));
    assert_eq!(h.app.current_page(), Some(6));
    assert!(h.app.links.flash(h.time).is_none(), "flashed");
}

#[test]
fn unknown_named_place_stays() {
    let mut h = named_places(Target::Named("nope".into()));
    // An answer comes for a name the document has not got, and is taken
    // in: that is what makes the wait a fact rather than a timeout.
    h.until(|h| h.app.links.named_replies() > 0);
    assert_eq!(h.app.current_page(), Some(0));
    assert!(h.app.history.back_entries().is_empty());
}

/// A harness on ten pages with a place named "sec" on page 6, opening
/// at it; the lookup waits until `engine.open_link_gate()`.
fn gated_named_place() -> (Harness, TextEngine) {
    let engine = TextEngine::new(&[&["a line"] as &[&str]; 10])
        .with_named("sec", 6)
        .gated_links();
    let linker = engine.clone();
    let h = Harness::build_with(Arc::new(engine.clone()), move |app| {
        app.with_linker(noido_render::Linker::start(
            Arc::new(linker),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        ))
        .opening_at(Some(Target::Named("sec".into())))
    });
    (h, engine)
}

#[test]
fn moving_drops_a_pending_named_place() {
    let (mut h, engine) = gated_named_place();
    go_to(&mut h, 2);
    let page = h.centre().page;
    engine.open_link_gate();
    h.until(|h| h.app.links.named_replies() > 0);
    assert_eq!(h.centre().page, page);
}

/// The answer would take the reader away from where they chose to go,
/// also when that is the page shown and nothing moves.
#[test]
fn a_thumbnail_click_drops_a_pending_named_place() {
    for page in [0, 1] {
        let (mut h, engine) = gated_named_place();
        h.app.sidebar.open = true;
        h.frames(3, vec![]);
        click_thumbnail(&mut h, page);
        assert_eq!(h.app.chosen, Some(page), "not clicked");
        engine.open_link_gate();
        h.until(|h| h.app.links.named_replies() > 0);
        h.frames(1, vec![]);
        assert_eq!(h.app.current_page(), Some(page));
    }
}

#[test]
fn a_reload_drops_the_old_versions_named_place() {
    let (mut h, engine) = gated_named_place();
    let page = h.centre().page;
    // The old version's answer is made and left unread: no frames here,
    // which would take it in. The limit only stops a hang.
    engine.open_link_gate();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while engine.answered() == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "the answer was never made"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.reload(
        Arc::new(TextEngine::new(&[&["a line"] as &[&str]; 10])),
        recompiled_key(),
    );
    // The reload runs a frame of its own, and the frame that could read
    // the old answer is behind it: nothing to wait for but the premise
    // above, that the answer had arrived.
    assert_eq!(h.centre().page, page);
}

#[test]
fn newer_arrival_drops_a_pending_named_place() {
    let activation = crate::instance::Activation::default();
    let engine = TextEngine::new(&[&["a line"] as &[&str]; 10])
        .with_named("sec", 6)
        .gated_links();
    let linker = engine.clone();
    let mut h = Harness::build_with(Arc::new(engine.clone()), {
        let activation = activation.clone();
        move |app| {
            app.with_linker(noido_render::Linker::start(
                Arc::new(linker),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            ))
            .with_activation(activation)
        }
    });
    activation.request(Some(Target::Named("sec".into())));
    h.frames(1, vec![]);
    activation.request(Some(Target::Page(2)));
    h.frames(1, vec![]);
    engine.open_link_gate();
    h.until(|h| h.app.links.named_replies() > 0);
    assert_eq!(h.app.current_page(), Some(2));
}

#[test]
fn copy_link_copies_the_centre_page() {
    let mut h = Harness::build(|app| {
        app.with_name("Some Book.pdf".into())
            .with_link_path("/b/Some Book.pdf".into())
    });
    go_to(&mut h, 4);
    let page = h.centre().page + 1;
    h.press(egui::Key::L, Modifiers::COMMAND);
    h.press(egui::Key::L, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(
        h.copied,
        vec![
            format!("noido:///b/Some%20Book.pdf#page={page}"),
            format!("[Some Book, p. {page}](noido:///b/Some%20Book.pdf#page={page})"),
        ]
    );
}

#[test]
fn copy_without_a_path_does_nothing() {
    let mut h = Harness::new();
    h.press(egui::Key::L, Modifiers::COMMAND);
    assert!(h.copied.is_empty());
}
