use super::*;

#[test]
fn sidebar_change_is_saved() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h =
        Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
    h.frames(150, vec![]);
    h.app.sidebar.open = true;
    h.frames(150, vec![]);
    assert!(store.load(test_key()).1.unwrap().sidebar.open);
}

#[test]
fn f9_opens_sidebar_and_page_view_narrows() {
    let mut h = Harness::new();
    let (width, _) = h.app.view.viewport_size();
    let scale = h.app.view.scale();
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(3, vec![]);
    assert!(h.app.sidebar.open);
    let (narrower, _) = h.app.view.viewport_size();
    let sidebar = h.app.sidebar.width;
    assert!(
        (width - narrower - sidebar).abs() < 20.0,
        "{width} - {narrower} vs sidebar {sidebar}"
    );
    assert!(h.app.view.scale() < scale);

    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(3, vec![]);
    assert!(!h.app.sidebar.open);
    assert_eq!(h.app.view.viewport_size().0, width);
    assert_eq!(h.app.view.scale(), scale);
}

#[test]
fn toggling_sidebar_draws_pages_in_place_at_once() {
    sidebar_toggle_draws_in_place(Harness::new());
}

#[test]
fn toggling_sidebar_draws_pages_in_place_with_solid_bars() {
    sidebar_toggle_draws_in_place(Harness::new().solid_bars());
}

/// A Mac starts with solid bars, not after a theme change: from the
/// first frames the pages are laid out beside the bar, the thumbnails
/// too once the sidebar opens.
#[test]
fn solid_bars_from_the_first_frame() {
    let mut h = Harness::build_themed(
        Arc::new(BlankEngine),
        "windows-11",
        MAX_RENDER_SIDE as usize,
        |app| app,
    );
    let inner = h.app.last_scroll.unwrap().inner;
    assert_eq!(h.app.view.viewport_size(), (inner.width(), inner.height()));
    assert!(h.app.view.layout().content_width() <= inner.width() + 0.5);

    h.press(egui::Key::F9, Modifiers::NONE);
    let bar_left = h.app.sidebar.width - 1.0 - 17.0;
    let drawn = h.app.sidebar_view.drawn();
    assert!(!drawn.is_empty());
    for (page, rect) in drawn {
        assert!(
            rect.max.x + noido_core::COLUMN_MARGIN <= bar_left + 0.5,
            "thumbnail {page} ends at {}",
            rect.max.x
        );
    }
}

/// The pages are laid out in the room the scroll area leaves beside a
/// solid bar: at fit width they fit it, so no horizontal bar.
#[test]
fn solid_bars_leave_fitted_pages_no_horizontal_bar() {
    let mut h = Harness::new().solid_bars();
    h.frames(3, vec![]);
    let inner = h.app.last_scroll.unwrap().inner;
    assert_eq!(h.app.view.viewport_size(), (inner.width(), inner.height()));
    let layout = h.app.view.layout();
    assert!(
        layout.content_width() <= inner.width() + 0.5,
        "content {} wider than {}",
        layout.content_width(),
        inner.width()
    );
    assert!(layout.content_height() > inner.height());
}

/// Zoomed in past the width, the pages scroll sideways too, and are laid
/// out above the horizontal bar.
#[test]
fn solid_bars_scroll_zoomed_in_pages_both_ways() {
    let mut h = Harness::new().solid_bars();
    for _ in 0..3 {
        h.press(egui::Key::Equals, Modifiers::COMMAND);
    }
    h.frames(3, vec![]);
    let inner = h.app.last_scroll.unwrap().inner;
    assert_eq!(h.app.view.viewport_size(), (inner.width(), inner.height()));
    assert!(h.app.view.layout().content_width() > inner.width());
}

/// With both bars, the corner where their grooves meet has no hairline
/// through it: the vertical one ends where the horizontal groove begins.
#[test]
fn groove_hairlines_stop_at_the_corner() {
    let mut h = Harness::new().solid_bars();
    for _ in 0..3 {
        h.press(egui::Key::Equals, Modifiers::COMMAND);
    }
    h.frames(3, vec![]);
    let inner = h.app.last_scroll.unwrap().inner;
    let vertical: Vec<[egui::Pos2; 2]> = h
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::LineSegment { points, .. }
                if (points[0].x - inner.max.x).abs() < 0.5
                    && (points[1].x - inner.max.x).abs() < 0.5 =>
            {
                Some(*points)
            }
            _ => None,
        })
        .collect();
    assert!(!vertical.is_empty(), "no hairline beside the pages");
    for points in vertical {
        assert!(
            points[0].y.max(points[1].y) <= inner.max.y + 0.5,
            "hairline runs to {} through the corner below {}",
            points[0].y.max(points[1].y),
            inner.max.y
        );
    }
}

/// A solid bar runs in a groove the bar's width, down the whole page
/// area and sidebar; overlay bars have none.
#[test]
fn solid_bars_run_in_a_groove() {
    let mut h = Harness::new().solid_bars();
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(3, vec![]);
    let inner = h.app.last_scroll.unwrap().inner;
    let pages = strips(&h, inner.max.x, inner.max.x + 17.0);
    assert!(
        pages.contains(&(inner.min.y, inner.max.y)),
        "no groove beside the pages: {pages:?}"
    );
    // Inside the panel's 1-point border on its right.
    let right = h.app.sidebar.width - 1.0;
    let sidebar = strips(&h, right - 17.0, right);
    assert!(
        sidebar.iter().any(|(top, bottom)| bottom - top > 500.0),
        "no groove in the sidebar: {sidebar:?}"
    );

    let mut h = Harness::new();
    h.frames(3, vec![]);
    let inner = h.app.last_scroll.unwrap().inner;
    assert!(strips(&h, inner.max.x - 17.0, inner.max.x).is_empty());
}

/// A press anywhere across the groove, below the thumb, scrolls down.
#[test]
fn the_whole_groove_takes_clicks() {
    for dx in [0.5, 2.0, 8.5, 15.0, 16.5] {
        let mut h = Harness::new().solid_bars();
        h.frames(3, vec![]);
        let inner = h.app.last_scroll.unwrap().inner;
        let before = h.app.view.offset().1;
        h.click(pos2(inner.max.x + dx, inner.max.y - 20.0));
        h.frames(3, vec![]);
        assert!(
            h.app.view.offset().1 > before,
            "a press {dx} into the groove did not scroll"
        );
    }
}

/// The thumb is a capsule the theme's thumb width (windows-11: 6),
/// centred in the 17-point groove.
#[test]
fn solid_bars_have_a_thin_thumb() {
    let mut h = Harness::new().solid_bars();
    h.frames(3, vec![]);
    let inner = h.app.last_scroll.unwrap().inner;
    let thumbs = strips(&h, inner.max.x + 5.5, inner.max.x + 11.5);
    assert_eq!(thumbs.len(), 1, "{thumbs:?}");
    let (top, bottom) = thumbs[0];
    assert_eq!(top, inner.min.y);
    assert!(bottom < inner.max.y);
}

/// On macOS solid bars meet the window's edge; elsewhere the resize
/// edges keep them off it, and overlay bars keep the margin everywhere.
#[test]
fn solid_bars_meet_the_edge_on_macos() {
    let mut h = Harness::new().solid_bars();
    h.frames(3, vec![]);
    let inner = h.app.last_scroll.unwrap().inner;
    let margin = if cfg!(target_os = "macos") { 0.0 } else { 8.0 };
    assert_eq!(inner.max.x + 17.0, h.size.x - margin);

    // Overlay bars keep the margin everywhere.
    let mut h = Harness::new();
    h.frames(3, vec![]);
    let inner = h.app.last_scroll.unwrap().inner;
    assert_eq!(inner.max.x, h.size.x - 8.0);
}

/// The sidebar's thumbnails are laid out beside its solid bar, not
/// under it.
#[test]
fn solid_bars_leave_the_thumbnails_clear() {
    let mut h = Harness::new().solid_bars();
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(3, vec![]);
    // Inside the panel's 1-point border on its right.
    let bar_left = h.app.sidebar.width - 1.0 - 17.0;
    let drawn = h.app.sidebar_view.drawn();
    assert!(!drawn.is_empty());
    for (page, rect) in drawn {
        assert!(
            rect.max.x + noido_core::COLUMN_MARGIN <= bar_left + 0.5,
            "thumbnail {page} ends at {}, the bar starts at {bar_left}",
            rect.max.x
        );
    }
}

/// Zoomed out, the page keeps its size but is centred in a narrower area.
#[test]
fn toggling_sidebar_recentres_unchanged_pages_at_once() {
    let mut h = Harness::new();
    for _ in 0..3 {
        h.press(egui::Key::Minus, Modifiers::COMMAND);
    }
    sidebar_toggle_draws_in_place(h);
}

fn sidebar_toggle_draws_in_place(mut h: Harness) {
    // Where the first page settles with the sidebar open, then closed.
    let page_rect = |h: &mut Harness| {
        h.frames(5, vec![]);
        h.shapes
            .iter()
            .map(|clipped| clipped.shape.visual_bounding_rect())
            .filter(|rect| rect.width() > 300.0 && rect.height() > 300.0)
            .min_by(|a, b| a.min.y.total_cmp(&b.min.y))
            .unwrap()
    };
    h.press(egui::Key::F9, Modifiers::NONE);
    let open = page_rect(&mut h);
    // The measured page area is what the scroll area then reports, so
    // the two never disagree from frame to frame.
    let inner = h.app.last_scroll.unwrap().inner;
    assert_eq!(h.app.view.viewport_size(), (inner.width(), inner.height()));
    h.press(egui::Key::F9, Modifiers::NONE);
    let closed = page_rect(&mut h);
    assert_ne!(open, closed);

    h.press(egui::Key::F9, Modifiers::NONE);
    assert!(painted(&h, open), "opening: page not at {open:?}");
    h.press(egui::Key::F9, Modifiers::NONE);
    assert!(painted(&h, closed), "closing: page not at {closed:?}");
}

#[test]
fn restored_sidebar_width_is_clamped() {
    let dir = tempfile::TempDir::new().unwrap();
    let state = DocState {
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
        sidebar: SidebarState {
            open: true,
            width: 2000.0,
            ..Default::default()
        },
        history: History::default(),
        annotations: Vec::new(),
        pins: Pins::default(),
        pagelet: None,
        anchor: None,
        transforms: noido_core::PageTransforms::default(),
    };
    let mut h = Harness::build(|app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(state))
    });
    h.frames(3, vec![]);
    assert!(h.app.sidebar.width <= 450.0, "{}", h.app.sidebar.width);
    assert!(h.app.view.viewport_size().0 >= 400.0);
}

#[test]
fn the_app_is_send() {
    fn send<T: Send>() {}
    send::<NoidoApp>();
}

#[test]
fn open_recent_sits_under_open_and_lines_up_with_it() {
    let mut h = recent_harness(&["/papers/a.pdf"]);
    open_menu(&mut h);
    let open = h.text_rect("Open…").expect("no Open…");
    let recent = h.text_rect("Open Recent").expect("no Open Recent");
    assert!(recent.top() > open.top(), "Open Recent is above Open…");
    // Past the checkmark column, like every other label.
    assert!(
        (recent.left() - open.left()).abs() < 0.5,
        "{open:?} and {recent:?} do not line up"
    );
}

/// The colours of every checkmark the last frame painted, the hidden
/// ones left out.
fn shown_checkmarks(h: &Harness) -> Vec<Color32> {
    fn collect(shape: &egui::Shape, into: &mut Vec<Color32>) {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == crate::titlebar::MARK => {
                let colour = text_shape_color(t);
                if colour.a() > 0 {
                    into.push(colour);
                }
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, into)),
            _ => {}
        }
    }
    let mut marks = Vec::new();
    h.shapes.iter().for_each(|c| collect(&c.shape, &mut marks));
    marks
}

/// How light `colour` shows on a dark fill. On a light one it says
/// nothing, since a translucent colour lets the fill through.
fn brightness(colour: Color32) -> u32 {
    u32::from(colour.r()) + u32::from(colour.g()) + u32::from(colour.b())
}

/// The menu on the macOS theme in `mode`: the "Continuous" label's
/// colour and the checked marks'.
fn menu_colours(mode: egui::ThemePreference) -> (Color32, Vec<Color32>) {
    let mut h = Harness::new();
    crate::theme::install_preset(&h.ctx, "macos-tahoe");
    h.ctx.set_theme(mode);
    h.frames(2, vec![]);
    open_menu(&mut h);
    let label = h.text_color("Continuous").expect("no Continuous");
    let marks = shown_checkmarks(&h);
    assert!(!marks.is_empty(), "Continuous is not checked");
    (label, marks)
}

#[test]
fn a_checked_mark_is_the_label_colour_made_solid_in_either_mode() {
    for mode in [egui::ThemePreference::Dark, egui::ThemePreference::Light] {
        let (label, marks) = menu_colours(mode);
        for mark in marks {
            assert_eq!(mark, label.to_opaque(), "{mode:?}");
        }
    }
}

#[test]
fn a_checked_mark_is_lighter_than_the_labels_in_dark_mode() {
    // macOS draws its menu labels in 85% white; the thin mark in the
    // same grey all but disappears.
    let (label, marks) = menu_colours(egui::ThemePreference::Dark);
    for mark in marks {
        assert!(
            brightness(mark) > brightness(label),
            "mark {mark:?} is not lighter than {label:?}"
        );
    }
}

#[test]
fn recent_files_are_offered_behind_open_recent() {
    let mut h = recent_harness(&["/papers/a.pdf", "/scans/b.pdf"]);
    open_menu(&mut h);
    assert!(h.text_rect("Open Recent").is_some(), "no Open Recent");
    open_recent(&mut h);
    assert!(h.text_rect("a.pdf").is_some(), "a.pdf not offered");
    assert!(h.text_rect("b.pdf").is_some(), "b.pdf not offered");
    assert!(h.text_rect("Clear recent").is_some(), "no clear entry");
}

#[test]
fn a_name_that_fits_beside_the_menu_is_shown_whole() {
    let mut h = recent_harness(&["/papers/network-analysis.pdf"]);
    open_menu(&mut h);
    open_recent(&mut h);
    assert!(h.text_rect("network-analysis.pdf").is_some(), "not whole");
}

#[test]
fn a_name_too_wide_beside_the_menu_is_cut_and_leaves_the_menu_in_view() {
    let name = format!(
        "{}.pdf",
        "a-very-long-paper-title-about-network-analysis-".repeat(3)
    );
    let mut h = recent_harness(&[&format!("/papers/{name}")]);
    open_menu(&mut h);
    open_recent(&mut h);
    let menu_left = h.text_rect("Fit width").expect("no Fit width").left();
    let cut = h
        .latest_texts()
        .into_iter()
        .find(|(text, _)| text.contains('…') && text.ends_with(".pdf"))
        .unwrap_or_else(|| panic!("no cut label: {:?}", h.latest_texts()));
    assert_ne!(cut.0, name, "the name was not cut");
    // Beside the menu, not across it.
    assert!(cut.1.right() <= menu_left, "{:?} covers the menu", cut);
}

#[test]
fn a_narrow_window_still_keeps_the_submenu_beside_the_menu() {
    let name = format!(
        "{}.pdf",
        "a-very-long-paper-title-about-network-analysis-".repeat(3)
    );
    let mut h = recent_harness(&[&format!("/papers/{name}")]);
    // Narrower than the 900 it starts at, and wide enough that the
    // menu, which hangs under its button, still has room beside it for
    // the submenu: "Clear recent" is the widest entry in it.
    h.size = vec2(700.0, 800.0);
    h.frames(3, vec![]);
    open_menu(&mut h);
    open_recent(&mut h);
    let menu_left = h.text_rect("Fit width").expect("no Fit width").left();
    // The cut itself is the core's to make, and this window is too
    // narrow to say how much of the name survives; that it is cut and
    // stays beside the menu is this test's business.
    let cut = h
        .latest_texts()
        .into_iter()
        .find(|(text, _)| text.contains('…') && text.contains("pdf"))
        .unwrap_or_else(|| panic!("no cut label: {:?}", h.latest_texts()));
    assert!(cut.1.right() <= menu_left, "{:?} covers the menu", cut);
}

/// The app's narrowest window leaves no room beside the menu for the
/// submenu: it is drawn below its own entry, over the menu, where its
/// entries are still on the window rather than past its edge.
#[test]
fn the_narrowest_window_keeps_the_recent_files_on_the_window() {
    let name = format!(
        "{}.pdf",
        "a-very-long-paper-title-about-network-analysis-".repeat(3)
    );
    let mut h = recent_harness(&[&format!("/papers/{name}")]);
    h.size = vec2(480.0, 800.0);
    h.frames(3, vec![]);
    open_menu(&mut h);
    open_recent(&mut h);
    let recent = h.text_rect("Open Recent").expect("no Open Recent");
    let clear = h.text_rect("Clear recent").expect("no Clear recent");
    assert!(
        clear.top() > recent.bottom(),
        "{clear:?} is not below {recent:?}"
    );
    assert!(clear.right() <= 480.0, "{clear:?} runs past the window");
    assert!(clear.bottom() <= 800.0, "{clear:?} runs past the window");
}

#[test]
fn no_recent_files_leaves_open_recent_with_nothing_to_offer() {
    let mut h = Harness::new();
    open_menu(&mut h);
    // The menu is up: "Open…" is drawn.
    assert!(h.text_rect("Open…").is_some(), "the menu is not open");
    assert!(h.text_rect("Open Recent").is_some(), "no Open Recent");
    // And it opens on nothing.
    open_recent(&mut h);
    assert!(h.text_rect("Clear recent").is_none());
}

#[test]
fn clicking_clear_recent_asks_the_shell() {
    let (requests, rx, _) = shell_end();
    let mut h = Harness::build(move |mut app| {
        app = app.with_requests(requests);
        app.set_recent(vec![PathBuf::from("/papers/a.pdf")]);
        app
    });
    open_menu(&mut h);
    open_recent(&mut h);
    let clear = h.text_rect("Clear recent").expect("no clear entry");
    h.click(clear.center());
    h.frames(2, vec![]);
    assert!(matches!(
        rx.try_recv(),
        Ok(crate::shell::Request::ClearRecent)
    ));
}

#[test]
fn hovering_a_recent_file_shows_where_it_is() {
    let mut h = recent_harness(&["/papers/network-analysis.pdf"]);
    open_menu(&mut h);
    open_recent(&mut h);
    let entry = h.text_rect("network-analysis.pdf").expect("not offered");
    h.frames(1, vec![Event::PointerMoved(entry.center())]);
    h.frames(60, vec![]);
    let shown = [
        "/papers/network-analysis.pdf",
        "papers/network-analysis.pdf",
    ]
    .iter()
    .any(|text| h.text_rect(text).is_some());
    assert!(shown, "no path on hover");
}

#[test]
fn clicking_a_recent_file_opens_it() {
    let mut h = recent_harness(&["/papers/a.pdf"]);
    let opened: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
    let into = opened.clone();
    h.app.open = Arc::new(move |path, _| into.lock().unwrap().push(path.to_path_buf()));
    open_menu(&mut h);
    open_recent(&mut h);
    let entry = h.text_rect("a.pdf").expect("a.pdf not offered");
    h.click(entry.center());
    h.frames(2, vec![]);
    assert_eq!(
        opened.lock().unwrap().as_slice(),
        &[PathBuf::from("/papers/a.pdf")]
    );
}

/// A harness whose window keeps its state in `store`, and whose menu
/// offers the store's recent files.
fn persisting_harness(store: &Store, document: &std::path::Path) -> Harness {
    let store = store.clone();
    let document = document.to_path_buf();
    Harness::build(move |mut app| {
        let slot = store.load(DocKey::new(b"x", &document)).0;
        app = app.with_persistence(store.clone(), slot, None);
        app.set_recent(store.load_recent());
        app
    })
}

#[test]
fn clicking_a_recent_file_moves_it_to_the_front() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let folder = fs::canonicalize(dir.path()).unwrap();
    let (a, b) = (folder.join("a.pdf"), folder.join("b.pdf"));
    for path in [&a, &b] {
        fs::write(path, b"pdf").unwrap();
    }
    store.note_recent(&a).unwrap();
    store.note_recent(&b).unwrap();
    let mut h = persisting_harness(&store, &b);
    h.app.open = Arc::new(|_, _| {});
    open_menu(&mut h);
    open_recent(&mut h);
    let entry = h.text_rect("a.pdf").expect("a.pdf not offered");
    h.click(entry.center());
    h.frames(2, vec![]);
    assert_eq!(store.load_recent(), vec![a.clone(), b.clone()]);
    assert_eq!(h.app.recent, vec![a, b]);
}

#[test]
fn choosing_a_recent_file_brings_in_what_other_windows_opened() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let (a, b) = (dir.path().join("a.pdf"), dir.path().join("b.pdf"));
    store.note_recent(&a).unwrap();
    let mut h = persisting_harness(&store, &a);
    store.note_recent(&b).unwrap();
    h.app.note_recent(&a);
    assert_eq!(h.app.recent, vec![a, b]);
}

#[test]
fn without_a_shell_clearing_the_recent_files_clears_the_store() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let a = dir.path().join("a.pdf");
    fs::write(&a, b"pdf").unwrap();
    store.note_recent(&a).unwrap();
    let mut h = persisting_harness(&store, &a);
    let ctx = h.ctx.clone();
    h.app.apply(&ctx, None, Action::ClearRecent);
    assert!(store.load_recent().is_empty());
    assert!(h.app.recent.is_empty());
}

#[test]
fn without_a_shell_clearing_the_recent_files_clears_the_desktop_list() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let a = dir.path().join("a.pdf");
    fs::write(&a, b"pdf").unwrap();
    store.note_recent(&a).unwrap();
    let list = dir.path().join("recently-used.xbel");
    let recents = crate::desktop_recents::Recents::at(&list);
    recents.note(&a).unwrap();
    let before = fs::read_to_string(&list).unwrap();
    assert!(before.contains("name=\"noido\""));
    let mut h = persisting_harness(&store, &a);
    h.app.set_desktop_recents(recents);
    let ctx = h.ctx.clone();

    h.app.apply(&ctx, None, Action::ClearRecent);

    let after = fs::read_to_string(&list).unwrap();
    assert!(!after.contains("name=\"noido\""), "{after}");
    assert!(!after.contains("a.pdf"), "{after}");
}

#[test]
fn clearing_recent_files_asks_the_shell() {
    let (requests, rx, _) = shell_end();
    let mut h = Harness::build(|app| app.with_requests(requests));
    let ctx = h.ctx.clone();
    h.app.apply(&ctx, None, Action::ClearRecent);
    assert!(matches!(
        rx.try_recv(),
        Ok(crate::shell::Request::ClearRecent)
    ));
    assert!(rx.try_recv().is_err());
}

#[test]
fn with_requests_quit_asks_the_shell() {
    let (requests, rx, woken) = shell_end();
    let mut h = Harness::build(|app| app.with_requests(requests));
    h.press(egui::Key::Q, Modifiers::COMMAND);
    assert!(matches!(rx.try_recv(), Ok(crate::shell::Request::Quit)));
    assert!(rx.try_recv().is_err());
    assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(
        !h.commands.contains(&egui::ViewportCommand::Close),
        "{:?}",
        h.commands
    );
}

#[test]
fn close_window_with_requests_still_closes_its_window() {
    let (requests, rx, _) = shell_end();
    let mut h = Harness::build(|app| app.with_requests(requests));
    h.press(egui::Key::W, Modifiers::COMMAND);
    assert!(h.commands.contains(&egui::ViewportCommand::Close));
    assert!(rx.try_recv().is_err());
}

#[test]
fn quit_closes_the_window_while_settings_are_open() {
    let mut h = Harness::new();
    open_settings(&mut h);
    press_quit(&mut h);
    assert!(h.commands.contains(&egui::ViewportCommand::Close));
}

#[test]
fn with_requests_quit_asks_the_shell_while_settings_are_open() {
    let (requests, rx, _) = shell_end();
    let mut h = Harness::build(|app| app.with_requests(requests));
    open_settings(&mut h);
    press_quit(&mut h);
    assert!(matches!(rx.try_recv(), Ok(crate::shell::Request::Quit)));
    assert!(rx.try_recv().is_err());
}

#[test]
fn quit_closes_the_window_while_document_info_is_open() {
    let mut h = with_info_source(b"Info Title");
    show_info(&mut h);
    press_quit(&mut h);
    assert!(h.commands.contains(&egui::ViewportCommand::Close));
}

/// The press the keymap binds to Close window, on every platform
/// Mod+W.
fn press_close_window(h: &mut Harness) {
    let close = KeyPress {
        key: Key::W,
        command: true,
        shift: false,
        alt: false,
    };
    assert_eq!(h.app.keymap.key_for(Action::CloseWindow), Some(close));
    h.press(egui::Key::W, Modifiers::COMMAND);
}

#[test]
fn close_window_closes_the_window_while_settings_are_open() {
    let mut h = Harness::new();
    open_settings(&mut h);
    press_close_window(&mut h);
    assert!(h.commands.contains(&egui::ViewportCommand::Close));
}

#[test]
fn with_requests_close_window_closes_its_window_while_settings_are_open() {
    let (requests, rx, _) = shell_end();
    let mut h = Harness::build(|app| app.with_requests(requests));
    open_settings(&mut h);
    press_close_window(&mut h);
    assert!(h.commands.contains(&egui::ViewportCommand::Close));
    assert!(rx.try_recv().is_err());
}

#[test]
fn close_window_closes_the_window_while_document_info_is_open() {
    let mut h = with_info_source(b"Info Title");
    show_info(&mut h);
    press_close_window(&mut h);
    assert!(h.commands.contains(&egui::ViewportCommand::Close));
}

#[test]
fn other_keys_still_wait_behind_the_settings_page() {
    // A source, so Mod+I would have a page to show.
    let mut h = with_info_source(b"Info Title");
    open_settings(&mut h);
    h.press(egui::Key::F9, Modifiers::NONE);
    assert!(!h.app.sidebar.open);
    let info = KeyPress {
        key: Key::I,
        command: true,
        shift: false,
        alt: false,
    };
    assert_eq!(h.app.keymap.key_for(Action::ShowDocumentInfo), Some(info));
    h.press(egui::Key::I, Modifiers::COMMAND);
    assert!(h.app.info_page.is_none());
}

#[test]
fn document_info_chosen_again_leaves_the_open_page_as_it_is() {
    let mut h = with_info_source(b"Info Title");
    show_info(&mut h);
    // Cmd+I on macOS comes from the menu, past the open page, and a
    // held one repeats: the page neither closes nor reads anew.
    let ctx = h.ctx.clone();
    h.app.apply(&ctx, None, Action::ShowDocumentInfo);
    let page = h.app.info_page.as_ref().expect("the info page closed");
    assert!(page.is_read(), "the info page was opened anew");
}

#[test]
fn document_info_from_the_native_menu_waits_behind_the_settings_page() {
    let mut h = with_info_source(b"Info Title");
    open_settings(&mut h);
    // As Mod+I does there.
    h.app.queue(Action::ShowDocumentInfo);
    h.frames(2, vec![]);
    assert!(h.app.settings_page.is_some());
    assert!(h.app.info_page.is_none(), "shown over the settings page");
}

#[test]
fn document_info_from_the_native_menu_opens_from_the_search_field() {
    let mut h = with_info_source(b"Info Title");
    focus_search(&mut h);
    h.app.queue(Action::ShowDocumentInfo);
    h.frames(2, vec![]);
    assert!(h.app.info_page.is_some());
    assert!(!h.ctx.text_edit_focused(), "the field kept the keys");
}

#[test]
fn with_requests_a_picked_file_is_a_request_to_open() {
    let (requests, rx, _) = shell_end();
    let mut h = Harness::build(|app| app.with_requests(requests));
    h.app.pick = Box::new(|_, _, on_picked| on_picked(Path::new("/tmp/picked.pdf")));
    h.press(egui::Key::O, Modifiers::COMMAND);
    match rx.try_recv() {
        Ok(crate::shell::Request::Open {
            path,
            target,
            reply,
        }) => {
            assert_eq!(path, PathBuf::from("/tmp/picked.pdf"));
            assert!(target.is_none());
            assert!(reply.is_none());
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_setting_changed_in_one_window_is_every_windows_at_once() {
    let dir = tempfile::TempDir::new().unwrap();
    let feed = settings_feed(dir.path());
    let mut windows = [(); 2].map(|()| {
        let choices = window_choices(&feed);
        Harness::build(|app| app.with_settings(choices))
    });
    open_settings(&mut windows[0]);
    // The disk doesn't answer.
    feed.hold(true);
    windows[0].click_text("Gapless mode (default: off)");
    windows[0].frames(1, vec![]);
    windows[1].press(egui::Key::N, Modifiers::SHIFT);
    for h in &mut windows {
        h.frames(1, vec![]);
        assert!(h.app.settings.new_documents.gapless);
        assert!(!h.app.settings.show_notes);
    }
    let file = SettingsFile::at(dir.path());
    assert!(!file.path().exists(), "saved on the window's thread");
    // Read meanwhile, the file undoes neither.
    switch_away_and_back(&mut windows[1]);
    feed.hold(false);
    windows[1].frames(1, vec![]);
    assert_eq!(file.load().unwrap(), windows[0].app.settings);
    assert_eq!(windows[1].app.settings, windows[0].app.settings);
    assert!(!windows[1].app.settings.show_notes);
}

/// The disk answers when the page is long closed.
#[cfg(unix)]
#[test]
fn a_setting_that_fails_to_save_after_the_page_closed_is_said() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = settings_in(dir.path());
    open_settings(&mut h);
    h.app.choices.feed().hold(true);
    h.click_text("Dual page (default: off)");
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.settings_page.is_none());
    assert!(h.app.notice.is_none());
    {
        let _read_only = ReadOnly::new(dir.path());
        h.app.choices.feed().hold(false);
        h.frames(2, vec![]);
    }
    let said = h.texts().join("\n");
    assert!(said.contains("Couldn't save settings"), "{said}");
    assert!(h.app.settings.new_documents.dual, "kept for this run");
}

#[test]
fn save_now_saves_a_fresh_change() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h =
        Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
    h.press(egui::Key::PageDown, Modifiers::NONE);
    assert_eq!(store.load(test_key()).1, None, "saved before the delay");
    h.app.save_now();
    assert_eq!(
        store.load(test_key()).1.map(|state| state.view),
        h.app.view.state()
    );
}

#[test]
fn a_window_frame_is_saved_with_the_state() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h =
        Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
    h.frames(150, vec![]);
    let frame = store.load(test_key()).1.unwrap().frame.unwrap();
    assert_eq!(
        frame,
        Frame {
            x: Some(0.0),
            y: Some(0.0),
            width: 900.0,
            height: 1000.0,
            maximized: false,
        }
    );
}

#[test]
fn save_now_saves_the_frame() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h =
        Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
    h.frames(1, vec![]);
    h.app.save_now();
    assert!(store.load(test_key()).1.unwrap().frame.is_some());
}

#[test]
fn a_move_after_a_save_is_the_frame_that_is_written() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h =
        Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
    h.frames(150, vec![]);
    h.position = pos2(50.0, 60.0);
    h.frames(1, vec![]);
    h.app.save_now();
    let frame = store.load(test_key()).1.unwrap().frame.unwrap();
    assert_eq!((frame.x, frame.y), (Some(50.0), Some(60.0)));
}

// The two maximized tests are off macOS: `LIVE_MAXIMIZED` is false
// there, so the app neither reads nor restores the flag.
#[test]
#[cfg(not(target_os = "macos"))]
fn a_maximized_window_keeps_its_normal_frame() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h =
        Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
    let normal = h.app.window_frame().unwrap();
    h.monitor = Some(vec2(1600.0, 1200.0));
    h.maximized = true;
    h.frames(1, vec![]);
    assert_eq!(
        h.app.window_frame(),
        Some(Frame {
            maximized: true,
            ..normal
        })
    );
}

#[test]
#[cfg(not(target_os = "macos"))]
fn a_restored_maximized_window_is_maximized() {
    let dir = tempfile::TempDir::new().unwrap();
    let saved = Frame {
        x: Some(40.0),
        y: Some(60.0),
        width: 700.0,
        height: 800.0,
        maximized: true,
    };
    let restored = DocState {
        frame: Some(saved),
        ..remembered(0)
    };
    let h = Harness::build(|app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(restored))
    });
    assert!(h.maximized, "the window was not asked to maximize");
    assert_eq!(h.app.window_frame(), Some(saved));
}

#[test]
fn a_frame_less_pass_keeps_the_last_frame() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = Harness::build(|app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), None)
    });
    let before = h.app.window_frame();
    h.fullscreen = true;
    h.frames(1, vec![]);
    assert_eq!(h.app.window_frame(), before);
}

#[test]
fn a_sized_pass_does_not_erase_a_known_position() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = Harness::build(|app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), None)
    });
    let placed = h.app.window_frame().unwrap();
    h.app.capture_frame(Frame::sized(700.0, 800.0));
    assert_eq!(
        h.app.window_frame(),
        Some(Frame {
            width: 700.0,
            height: 800.0,
            ..placed
        }),
        "the place was lost or the size not taken"
    );
}

#[test]
fn a_placeless_pass_can_unmaximize() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = Harness::build(|app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), None)
    });
    let placed = Frame {
        x: Some(40.0),
        y: Some(60.0),
        width: 700.0,
        height: 800.0,
        maximized: false,
    };
    h.app.capture_frame(placed);
    h.app.capture_frame(Frame {
        maximized: true,
        ..placed
    });
    h.app.capture_frame(Frame::sized(710.0, 810.0));
    assert_eq!(
        h.app.window_frame(),
        Some(Frame {
            x: Some(40.0),
            y: Some(60.0),
            width: 710.0,
            height: 810.0,
            maximized: false,
        })
    );
}

#[test]
fn a_queued_action_is_carried_out_in_the_next_frame() {
    let mut h = Harness::new();
    h.app.queue(Action::OpenSettings);
    assert!(h.app.settings_page.is_none());
    h.frames(1, vec![]);
    assert!(h.app.settings_page.is_some());
    assert!(h.app.queued.is_empty());
}

#[test]
fn mod_q_and_mod_w_send_close() {
    for key in [egui::Key::Q, egui::Key::W] {
        let mut h = Harness::new();
        h.press(key, Modifiers::COMMAND);
        assert!(
            h.commands.contains(&egui::ViewportCommand::Close),
            "{key:?} did not close"
        );
    }
}

#[test]
fn mod_o_opens_the_picked_document() {
    let mut h = Harness::new();
    let opened: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
    let picked = opened.clone();
    let open: open::Open = Arc::new(move |path, _| picked.lock().unwrap().push(path.to_path_buf()));
    h.app.open = open;
    // The window comes along as the dialog's parent; `None` only in tests.
    h.app.pick = Box::new(|_, _, on_picked| on_picked(Path::new("/tmp/picked.pdf")));
    h.press(egui::Key::O, Modifiers::COMMAND);
    assert_eq!(
        opened.lock().unwrap().as_slice(),
        &[PathBuf::from("/tmp/picked.pdf")]
    );
}

#[test]
fn menu_entry_opens_the_picked_document() {
    let mut h = Harness::new();
    let opened: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
    let picked = opened.clone();
    let open: open::Open = Arc::new(move |path, _| picked.lock().unwrap().push(path.to_path_buf()));
    h.app.open = open;
    h.app.pick = Box::new(|_, _, on_picked| on_picked(Path::new("/tmp/from-menu.pdf")));
    let entry = noido_core::menu()
        .into_iter()
        .flatten()
        .find(|entry| entry.label == "Open…")
        .unwrap();
    let ctx = h.ctx.clone();
    h.app.apply(&ctx, None, entry.action);
    assert_eq!(
        opened.lock().unwrap().as_slice(),
        &[PathBuf::from("/tmp/from-menu.pdf")]
    );
}

#[test]
fn a_cancelled_pick_opens_nothing() {
    let mut h = Harness::new();
    let opened: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
    let picked = opened.clone();
    let open: open::Open = Arc::new(move |path, _| picked.lock().unwrap().push(path.to_path_buf()));
    h.app.open = open;
    // A cancelled pick hands nothing over.
    h.app.pick = Box::new(|_, _, _| {});
    h.press(egui::Key::O, Modifiers::COMMAND);
    assert!(opened.lock().unwrap().is_empty());
}

/// As ⌘O from the menu bar, which gives the panel no directory
/// either: AppKit then starts it where it was last.
#[cfg(target_os = "macos")]
#[test]
fn open_panel_starts_where_it_was_last() {
    let mut h = Harness::build(|app| app.with_link_path("/docs/paper.pdf".into()));
    let dirs: Arc<Mutex<Vec<Option<PathBuf>>>> = Arc::new(Mutex::new(Vec::new()));
    let seen = dirs.clone();
    h.app.pick = Box::new(move |_, directory, _| seen.lock().unwrap().push(directory));
    h.press(egui::Key::O, Modifiers::COMMAND);
    assert_eq!(dirs.lock().unwrap().as_slice(), &[None]);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn open_dialog_starts_in_the_documents_directory() {
    let mut h = Harness::build(|app| app.with_link_path("/docs/paper.pdf".into()));
    let dirs: Arc<Mutex<Vec<Option<PathBuf>>>> = Arc::new(Mutex::new(Vec::new()));
    let seen = dirs.clone();
    h.app.pick = Box::new(move |_, directory, _| seen.lock().unwrap().push(directory));
    h.press(egui::Key::O, Modifiers::COMMAND);
    assert_eq!(
        dirs.lock().unwrap().as_slice(),
        &[Some(PathBuf::from("/docs"))]
    );
}

#[test]
fn open_dialog_without_a_document_starts_in_the_default_directory() {
    let mut h = Harness::new();
    let dirs: Arc<Mutex<Vec<Option<PathBuf>>>> = Arc::new(Mutex::new(Vec::new()));
    let seen = dirs.clone();
    h.app.pick = Box::new(move |_, directory, _| seen.lock().unwrap().push(directory));
    h.press(egui::Key::O, Modifiers::COMMAND);
    assert_eq!(dirs.lock().unwrap().as_slice(), &[None]);
}

#[test]
fn typing_w_in_search_keeps_zoom() {
    let mut h = Harness::new();
    let mode = h.app.view.mode();
    focus_search(&mut h);
    h.frames(
        1,
        vec![
            Event::Key {
                key: egui::Key::W,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            Event::Text("w".into()),
        ],
    );
    assert_eq!(h.app.view.mode(), mode);
    assert_eq!(h.app.search, "w");

    let scale = h.app.view.scale();
    h.press(egui::Key::Equals, Modifiers::COMMAND);
    h.frames(2, vec![]);
    assert!(h.app.view.scale() > scale);
    // Typing opened the sidebar; F9 works while typing.
    h.press(egui::Key::F9, Modifiers::NONE);
    assert!(!h.app.sidebar.open);
}

#[test]
fn typing_opens_sidebar_and_two_escs_close_it() {
    let mut h = Harness::new();
    focus_search(&mut h);
    h.typed("pond");
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open, "the first Esc only clears");
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(!h.app.sidebar.open);
    assert!(!h.ctx.text_edit_focused());
}

#[test]
fn enter_does_not_open_sidebar() {
    let mut h = Harness::new();
    focus_search(&mut h);
    h.press(egui::Key::Enter, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(!h.app.sidebar.open);
}

/// Text and Enter in one frame, as a paste or an IME commit followed
/// by Enter can come: the first text still opens the sidebar.
#[test]
fn text_and_enter_in_one_frame_open_sidebar() {
    let mut h = Harness::new();
    focus_search(&mut h);
    let enter = |pressed| Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    h.frames(
        1,
        vec![Event::Text("pond".into()), enter(true), enter(false)],
    );
    h.frames(2, vec![]);
    assert_eq!(h.app.search, "pond");
    assert!(h.app.sidebar.open);
}

#[test]
fn esc_keeps_sidebar_opened_by_toggle() {
    let mut h = Harness::new();
    h.press(egui::Key::F9, Modifiers::NONE);
    focus_search(&mut h);
    h.press(egui::Key::Enter, Modifiers::NONE);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open);
}

#[test]
fn search_field_keeps_min_width() {
    let mut h = Harness::new();
    h.size = vec2(480.0, 600.0);
    h.frames(3, vec![]);
    assert!(h.app.bar.search.width() >= 160.0, "{:?}", h.app.bar.search);
    h.app.sidebar = SidebarState {
        open: true,
        width: 160.0,
        ..Default::default()
    };
    h.frames(3, vec![]);
    assert!(h.app.bar.search.width() >= 160.0, "{:?}", h.app.bar.search);
}

#[test]
fn long_name_keeps_menu_on_screen() {
    let name = "a very long file name ".repeat(10);
    let mut h = Harness::build(|app| app.with_name(name));
    h.size = vec2(480.0, 600.0);
    h.frames(3, vec![]);
    let menu = h.app.bar.menu;
    assert!(menu.min.x >= 0.0 && menu.max.x <= 480.0, "{menu:?}");
}

#[test]
fn g_toggles_gapless() {
    let mut h = Harness::new();
    assert!(!h.app.view.gapless());
    h.press(egui::Key::G, Modifiers::NONE);
    assert!(h.app.view.gapless());
    h.frames(2, vec![]);
    h.press(egui::Key::G, Modifiers::NONE);
    assert!(!h.app.view.gapless());
}

#[test]
fn menu_gapless_matches_key() {
    let mut h = Harness::new();
    let entry = noido_core::menu()
        .into_iter()
        .flatten()
        .find(|entry| entry.label == "Gapless mode")
        .unwrap();
    let ctx = h.ctx.clone();
    h.app.apply(&ctx, None, entry.action);
    assert!(h.app.view.gapless());
}

#[test]
fn reload_keeps_gapless() {
    let mut h = Harness::new();
    h.press(egui::Key::G, Modifiers::NONE);
    h.frames(3, vec![]);
    h.reload(Arc::new(SizedEngine::letter(12)), recompiled_key());
    h.frames(3, vec![]);
    assert!(h.app.view.gapless());
}

#[test]
fn menu_dual_matches_key() {
    let mut h = Harness::new();
    let entry = noido_core::menu()
        .into_iter()
        .flatten()
        .find(|entry| entry.label == "Dual page")
        .unwrap();
    let ctx = h.ctx.clone();
    h.app.apply(&ctx, None, entry.action);
    assert!(h.app.view.dual());
}

#[test]
fn status_text_counts_from_one() {
    assert_eq!(
        crate::titlebar::status_text(&noido_core::PageNumbers::default(), 2, 10, 1.06),
        "3 / 10 · 106 %"
    );
}

/// A point on the title bar with no control under it.
fn empty_bar_point(h: &Harness) -> egui::Pos2 {
    pos2(h.app.bar.search.right() + 20.0, h.app.bar.search.center().y)
}

#[test]
fn open_hand_over_pages() {
    let mut h = Harness::new();
    let at = page_point(&h);
    h.frames(2, vec![Event::PointerMoved(at)]);
    assert_eq!(h.cursor, egui::CursorIcon::Grab);
}

#[test]
fn closed_hand_while_dragging() {
    let mut h = Harness::new();
    let at = page_point(&h);
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frames(1, vec![Event::PointerMoved(at)]);
    h.frames(1, vec![button(true)]);
    h.frames(1, vec![Event::PointerMoved(at + vec2(0.0, -30.0))]);
    assert_eq!(h.cursor, egui::CursorIcon::Grabbing);
    h.frames(1, vec![button(false)]);
    h.frames(1, vec![]);
    assert_eq!(h.cursor, egui::CursorIcon::Grab);
}

#[test]
fn no_hand_over_scroll_bar() {
    let mut h = Harness::new();
    let at = scroll_bar_point(&h);
    h.frames(3, vec![Event::PointerMoved(at)]);
    h.frames(2, vec![]);
    assert_eq!(h.cursor, egui::CursorIcon::Default);
}

#[test]
fn no_closed_hand_dragging_scroll_bar() {
    let mut h = Harness::new();
    let at = scroll_bar_point(&h);
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frames(3, vec![Event::PointerMoved(at)]);
    h.frames(1, vec![button(true)]);
    h.frames(1, vec![Event::PointerMoved(at + vec2(0.0, 30.0))]);
    assert_ne!(h.cursor, egui::CursorIcon::Grabbing);
}

#[test]
fn no_hand_over_title_bar() {
    let mut h = Harness::new();
    let at = empty_bar_point(&h);
    h.frames(2, vec![Event::PointerMoved(at)]);
    assert_eq!(h.cursor, egui::CursorIcon::Default);
}

#[test]
fn no_hand_under_settings_page() {
    let mut h = Harness::new();
    open_settings(&mut h);
    // A corner of the page area, outside the dialog.
    let at = h.app.last_scroll.unwrap().inner.left_bottom() + vec2(20.0, -20.0);
    h.frames(2, vec![Event::PointerMoved(at)]);
    assert_ne!(h.cursor, egui::CursorIcon::Grab);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn resize_edge_keeps_its_cursor() {
    let mut h = Harness::new();
    let at = pos2(h.size.x - 2.0, page_point(&h).y);
    h.frames(2, vec![Event::PointerMoved(at)]);
    assert_eq!(h.cursor, egui::CursorIcon::ResizeEast);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn close_button_closes() {
    let mut h = Harness::new();
    h.click(h.app.bar.close.center());
    assert!(h.commands.contains(&egui::ViewportCommand::Close));
}

#[test]
fn double_click_empty_bar_maximises() {
    let mut h = Harness::new();
    let at = empty_bar_point(&h);
    h.click(at);
    h.click(at);
    assert!(
        h.commands.contains(&egui::ViewportCommand::Maximized(true)),
        "{:?}",
        h.commands
    );
}

#[test]
fn drag_on_empty_bar_starts_move() {
    let mut h = Harness::new();
    h.drag(empty_bar_point(&h), vec2(30.0, 10.0));
    assert!(h.started_move());
}

#[test]
fn only_the_primary_button_moves_the_window() {
    let mut h = Harness::new();
    for button in [
        egui::PointerButton::Secondary,
        egui::PointerButton::Middle,
        egui::PointerButton::Extra1,
        egui::PointerButton::Extra2,
    ] {
        h.drag_with(button, empty_bar_point(&h), vec2(30.0, 10.0));
        assert!(!h.started_move(), "{button:?} moved the window");
    }
}

#[test]
fn drag_on_bar_buttons_does_not_move_window() {
    let mut h = Harness::new();
    let toggle = pos2(h.app.bar.search.left() - 20.0, h.app.bar.search.center().y);
    let mut buttons = vec![toggle, h.app.bar.menu.center()];
    if !cfg!(target_os = "macos") {
        buttons.push(h.app.bar.close.center());
    }
    for at in buttons {
        h.drag(at, vec2(30.0, 10.0));
        assert!(!h.started_move(), "dragging from {at:?} moved the window");
    }
}

#[test]
fn esc_keeps_sidebar_reopened_by_toggle() {
    let mut h = Harness::new();
    focus_search(&mut h);
    h.typed("x");
    h.press(egui::Key::F9, Modifiers::NONE);
    h.press(egui::Key::F9, Modifiers::NONE);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open);
}

#[test]
fn esc_keeps_sidebar_after_leaving_search() {
    let mut h = Harness::new();
    focus_search(&mut h);
    h.typed("x");
    h.click(pos2(600.0, 500.0));
    assert!(!h.ctx.text_edit_focused());
    focus_search(&mut h);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open);
}

#[test]
fn drag_on_search_field_does_not_move_window() {
    let mut h = Harness::new();
    h.drag(h.app.bar.search.center(), vec2(30.0, 10.0));
    assert!(!h.started_move());
}

#[cfg(not(target_os = "macos"))]
#[test]
fn edge_press_begins_resize() {
    let mut h = Harness::new();
    h.click(pos2(1.0, 500.0));
    assert!(
        h.commands.contains(&egui::ViewportCommand::BeginResize(
            egui::ResizeDirection::West
        )),
        "{:?}",
        h.commands
    );
}

/// The band along the top, and the side bands where the bar meets
/// them, are the window's edge: a drag there resizes and doesn't also
/// move the window. Just below the top band the bar moves the window;
/// maximised, with no edge, the top moves it too.
#[cfg(not(target_os = "macos"))]
#[test]
fn drag_in_top_band_resizes_without_moving() {
    let mut h = Harness::new();
    let x = empty_bar_point(&h).x;
    h.drag(pos2(x, 2.0), vec2(0.0, 30.0));
    assert!(
        h.commands.contains(&egui::ViewportCommand::BeginResize(
            egui::ResizeDirection::North
        )),
        "{:?}",
        h.commands
    );
    assert!(!h.started_move(), "{:?}", h.commands);

    // The bar's ends meet the window's sides: the same there. Below
    // the sidebar toggle, which covers the band beside it.
    let mut h = Harness::new();
    let y = h.app.bar.sidebar.bottom() + 2.0;
    h.drag(pos2(2.0, y), vec2(30.0, 0.0));
    assert!(
        h.commands.contains(&egui::ViewportCommand::BeginResize(
            egui::ResizeDirection::West
        )),
        "{:?}",
        h.commands
    );
    assert!(!h.started_move(), "{:?}", h.commands);

    let mut h = Harness::new();
    h.drag(pos2(x, 7.0), vec2(0.0, 30.0));
    assert!(h.started_move(), "{:?}", h.commands);
    assert!(
        !h.commands
            .iter()
            .any(|c| matches!(c, egui::ViewportCommand::BeginResize(_))),
        "{:?}",
        h.commands
    );

    let mut h = Harness::new();
    h.maximized = true;
    h.drag(pos2(x, 2.0), vec2(0.0, 30.0));
    assert!(h.started_move(), "{:?}", h.commands);
}

/// The band along the top belongs to the window's edge, as a title
/// bar's does under mutter: a double-click there resizes on each press
/// and doesn't maximise. Just below it, the bar maximises and nothing
/// resizes. Maximised, the top is bar again.
#[cfg(not(target_os = "macos"))]
#[test]
fn double_click_in_top_band_resizes_without_maximising() {
    let mut h = Harness::new();
    let x = empty_bar_point(&h).x;
    h.click(pos2(x, 2.0));
    h.click(pos2(x, 2.0));
    assert!(
        h.commands.contains(&egui::ViewportCommand::BeginResize(
            egui::ResizeDirection::North
        )),
        "{:?}",
        h.commands
    );
    assert!(
        !h.commands
            .iter()
            .any(|c| matches!(c, egui::ViewportCommand::Maximized(_))),
        "{:?}",
        h.commands
    );

    // Maximised, there is no edge: the top restores.
    let mut h = Harness::new();
    h.maximized = true;
    h.click(pos2(x, 2.0));
    h.click(pos2(x, 2.0));
    assert!(
        h.commands
            .contains(&egui::ViewportCommand::Maximized(false)),
        "{:?}",
        h.commands
    );

    let mut h = Harness::new();
    h.click(pos2(x, 7.0));
    h.click(pos2(x, 7.0));
    assert!(
        h.commands.contains(&egui::ViewportCommand::Maximized(true)),
        "{:?}",
        h.commands
    );
    assert!(
        !h.commands
            .iter()
            .any(|c| matches!(c, egui::ViewportCommand::BeginResize(_))),
        "{:?}",
        h.commands
    );
}

#[test]
fn no_resize_band_when_maximised() {
    let mut h = Harness::new();
    h.maximized = true;
    h.click(pos2(1.0, 500.0));
    assert!(
        !h.commands
            .iter()
            .any(|c| matches!(c, egui::ViewportCommand::BeginResize(_))),
        "{:?}",
        h.commands
    );
}
