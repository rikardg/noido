use super::*;

fn sepia() -> Color32 {
    let [r, g, b] = noido_core::Paper::Sepia.rgb();
    Color32::from_rgb(r, g, b)
}

#[test]
fn the_harness_uses_the_fixed_theme() {
    let h = Harness::new();
    assert_eq!(
        h.ctx.global_style().visuals.panel_fill,
        Color32::from_rgb(0x22, 0x22, 0x26)
    );
    assert_eq!(
        h.theme().palette(egui::Theme::Dark).selection,
        h.ctx.global_style().visuals.selection.bg_fill
    );
}

#[test]
fn title_bar_uses_theme_colours() {
    let mut h = Harness::new();
    h.app.name = "test.pdf".into();
    h.frames(1, vec![]);
    let palette = h.theme().palette(egui::Theme::Dark);
    let status = titlebar::status_text(
        &h.app.links.numbers,
        h.app.current_page().unwrap_or(0),
        h.app.view.layout().page_count(),
        h.app.view.scale(),
    );
    assert_eq!(h.text_color("test.pdf"), Some(palette.title_text));
    assert_eq!(h.text_color(&status), Some(palette.muted));
    assert!(!filled_with(&h, palette.title_bar).is_empty());
}

/// The bar AppKit makes for a unified toolbar: 52 pt, the window
/// buttons centred in it and ending 73 pt in; the first control
/// keeps a 15 pt gap after them, and the menu mirrors them on the
/// right.
#[cfg(target_os = "macos")]
#[test]
fn macos_title_bar_is_appkits_unified_bar() {
    let h = Harness::new();
    let toggle = h.app.bar.sidebar;
    assert_eq!(toggle.left(), 88.0, "{toggle:?}");
    assert_eq!(toggle.center().y, 26.0, "{toggle:?}");
    assert_eq!(h.app.bar.search.center().y, 26.0, "{:?}", h.app.bar.search);
    let pages = h.app.last_scroll.unwrap().inner;
    assert!(pages.top() >= 52.0, "{pages:?}");
    // The menu's glyph, 8 pt inside its button, as far from the right
    // edge as the window buttons are from the left.
    let menu = h.app.bar.menu;
    assert_eq!(h.size.x - (menu.right() - 8.0), 19.0, "{menu:?}");
    assert_eq!(menu.center().y, 26.0, "{menu:?}");
}

/// In fullscreen there are no window buttons: the first control's
/// glyph is as far from the left edge as the menu's from the right.
#[cfg(target_os = "macos")]
#[test]
fn macos_fullscreen_title_bar_keeps_its_sides() {
    let mut h = Harness::new();
    h.fullscreen = true;
    h.frames(2, vec![]);
    let toggle = h.app.bar.sidebar;
    assert_eq!(toggle.left() + 8.0, 19.0, "{toggle:?}");
    let menu = h.app.bar.menu;
    assert_eq!(h.size.x - (menu.right() - 8.0), 19.0, "{menu:?}");
}

#[test]
fn the_menu_scrolls_when_the_window_is_short() {
    let mut h = Harness::new();
    h.size = vec2(900.0, 600.0);
    h.frames(2, vec![]);
    h.click(h.app.bar.menu.center());
    h.frames(30, vec![]);
    // The menu stops at the window's edge instead of running past it...
    let first = h.text_rect("Open…").expect("the menu opens");
    // ...and starts below the button that opened it, not over the
    // title bar.
    let menu = h.app.bar.menu;
    assert!(
        first.top() > menu.bottom(),
        "{first:?} is not below the menu button at {menu:?}"
    );
    let last = h.text_rect("Dual page").expect("the menu fills the window");
    assert!(last.bottom() <= 600.0, "{last:?} is inside the window");
    assert!(
        h.text_rect("Quit").is_none(),
        "Quit is past the room the window has"
    );
    // ...and the rest is a wheel away.
    let over = egui::pos2(first.center().x, first.center().y + 80.0);
    h.frames(1, vec![Event::PointerMoved(over)]);
    for _ in 0..12 {
        h.frames(
            2,
            vec![wheel(
                egui::MouseWheelUnit::Line,
                -3.0,
                egui::MouseWheelSource::Wheel,
            )],
        );
    }
    let quit = h.text_rect("Quit").expect("the menu scrolls to Quit");
    assert!(quit.bottom() <= 600.0, "{quit:?} is inside the window");
}

/// The app's smallest window, where the menu is taller than the whole
/// window: it must still hang below its button, never over the bar.
#[test]
fn the_menu_stays_below_its_button_in_the_shortest_window() {
    let mut h = Harness::new();
    h.size = vec2(480.0, 300.0);
    h.frames(2, vec![]);
    h.click(h.app.bar.menu.center());
    h.frames(30, vec![]);
    let first = h.text_rect("Open…").expect("the menu opens");
    let menu = h.app.bar.menu;
    assert!(
        first.top() > menu.bottom(),
        "{first:?} is not below the menu button at {menu:?}"
    );
    assert!(
        h.text_rect("Quit").is_none(),
        "Quit is past the room the window has"
    );
}

#[test]
fn the_menu_may_use_the_whole_window() {
    let mut h = Harness::new();
    h.size = vec2(900.0, 1400.0);
    h.frames(2, vec![]);
    h.click(h.app.bar.menu.center());
    h.frames(30, vec![]);
    let quit = h
        .text_rect("Quit")
        .expect("a tall window shows the whole menu");
    assert!(quit.bottom() <= 1400.0, "{quit:?} is inside the window");
}

#[test]
fn wheeling_the_menu_does_not_turn_the_page() {
    let mut h = fitted_paged();
    open_menu(&mut h);
    let first = h.text_rect("Open…").expect("the menu opens");
    let over = egui::pos2(first.center().x, first.center().y + 80.0);
    h.frames(1, vec![Event::PointerMoved(over)]);
    let page = h.app.current_page();
    for _ in 0..12 {
        h.frames(
            2,
            vec![wheel(
                egui::MouseWheelUnit::Line,
                -3.0,
                egui::MouseWheelSource::Wheel,
            )],
        );
    }
    assert_eq!(h.app.current_page(), page, "the wheel turned the page");
    assert!(
        h.text_rect("Quit").is_some(),
        "the wheel did not reach the menu"
    );
}

#[test]
fn menu_uses_the_menu_fill_and_hover() {
    let mut h = Harness::new();
    let palette = h.theme().palette(egui::Theme::Dark);
    h.click(h.app.bar.menu.center());
    h.frames(30, vec![]);
    assert!(!filled_deep(&h, palette.menu_fill).is_empty());
    // An entry near the top: a long menu is taller than the window and
    // the rest is a wheel away.
    let entry = h.text_rect("Fit width").expect("the menu's first entries");
    h.frames(30, vec![Event::PointerMoved(entry.center())]);
    assert!(!filled_deep(&h, palette.menu_hover).is_empty());
}

#[test]
fn settings_uses_the_dialog_fill() {
    let mut h = Harness::new();
    let palette = h.theme().palette(egui::Theme::Dark);
    let ctx = h.ctx.clone();
    h.app.apply(&ctx, None, Action::OpenSettings);
    h.frames(30, vec![]);
    let dialog = egui::CornerRadius::same(18);
    assert!(
        filled_rects_deep(&h, palette.dialog_fill)
            .iter()
            .any(|r| r.corner_radius == dialog),
        "settings frame not at the dialog radius"
    );
}

#[test]
fn info_uses_the_dialog_fill() {
    let mut h = with_info_source(b"Info Title");
    show_info(&mut h);
    h.frames(30, vec![]);
    let palette = h.theme().palette(egui::Theme::Dark);
    let dialog = egui::CornerRadius::same(18);
    assert!(
        filled_rects_deep(&h, palette.dialog_fill)
            .iter()
            .any(|r| r.corner_radius == dialog),
        "info frame not at the dialog radius"
    );
}

#[test]
fn menu_labels_use_the_menu_text_colour() {
    let mut h = Harness::new();
    let palette = h.theme().palette(egui::Theme::Dark);
    h.click(h.app.bar.menu.center());
    faded_in(&mut h);
    assert_eq!(h.text_color("Open…"), Some(palette.menu_text));
}

#[test]
fn search_field_uses_the_input_fill() {
    let h = Harness::new();
    let palette = h.theme().palette(egui::Theme::Dark);
    assert!(!filled_with(&h, palette.input).is_empty());
}

// macOS draws the traffic lights itself, so there is no close button.
#[cfg(not(target_os = "macos"))]
#[test]
fn close_hover_uses_the_danger_colour() {
    let mut h = Harness::new();
    let palette = h.theme().palette(egui::Theme::Dark);
    h.frames(1, vec![Event::PointerMoved(h.app.bar.close.center())]);
    assert!(!filled_with(&h, palette.danger).is_empty());
}

#[test]
fn a_queued_theme_requests_a_repaint() {
    let (live, tx) =
        crate::theme::Live::with_loader(|| Ok(crate::theme::Theme::preset("adwaita").unwrap()));
    let mut h = Harness::build(move |app| app.with_theme(live));
    tx.send(()).unwrap();
    h.frames(1, vec![]);
    assert_eq!(h.repaint_delay, Duration::ZERO);
}

#[test]
fn changing_the_theme_repaints_without_restarting() {
    let mut h = Harness::new();
    let dark = h.theme().palette(egui::Theme::Dark).title_text;
    h.ctx.set_theme(egui::ThemePreference::Light);
    h.frames(1, vec![]);
    let light = h.theme().palette(egui::Theme::Light).title_text;
    assert_ne!(dark, light);
    h.app.name = "test.pdf".into();
    h.frames(1, vec![]);
    assert_eq!(h.text_color("test.pdf"), Some(light));
}

#[test]
fn a_theme_change_reaches_an_open_dialog() {
    let mut h = Harness::new();
    let ctx = h.ctx.clone();
    h.app.apply(&ctx, None, Action::OpenSettings);
    h.frames(30, vec![]);
    h.ctx.set_theme(egui::ThemePreference::Light);
    h.frames(30, vec![]);
    let light = h.theme().palette(egui::Theme::Light).dialog_fill;
    let dialog = egui::CornerRadius::same(18);
    assert!(
        filled_rects_deep(&h, light)
            .iter()
            .any(|r| r.corner_radius == dialog),
        "open settings did not repaint with the light dialog"
    );
}

#[test]
fn a_light_theme_sits_the_pages_on_the_desk() {
    let mut h = Harness::new();
    h.ctx.set_theme(egui::ThemePreference::Light);
    h.frames(1, vec![]);
    let desk = Color32::from_rgb(0xd2, 0xd2, 0xd3);
    assert_ne!(desk, h.ctx.global_style().visuals.panel_fill);
    let area = filled_with(&h, desk);
    assert!(
        area.iter()
            .any(|r| r.min.y >= TITLE_BAR_HEIGHT && r.width() > 200.0 && r.height() > 200.0),
        "no desk below the title bar: {area:?}"
    );
}

#[test]
fn a_dark_theme_keeps_its_background_behind_the_pages() {
    let h = Harness::new();
    let area = filled_with(&h, Color32::from_rgb(0x22, 0x22, 0x26));
    assert!(
        area.iter().any(|r| r.width() > 200.0 && r.height() > 200.0),
        "no page area on the background: {area:?}"
    );
}

#[test]
fn changing_the_theme_changes_the_global_style() {
    let mut h = Harness::new();
    h.ctx.set_theme(egui::ThemePreference::Light);
    h.frames(1, vec![]);
    assert_eq!(
        h.ctx.global_style().visuals.panel_fill,
        Color32::from_rgb(0xfa, 0xfa, 0xfb)
    );
}

/// The tints of the textured meshes drawn last frame: pages and
/// thumbnails.
fn image_tints(h: &Harness) -> Vec<Color32> {
    h.shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                Some(mesh.vertices.iter().map(|v| v.color))
            }
            _ => None,
        })
        .flatten()
        .collect()
}

#[test]
fn placeholders_are_paper_coloured() {
    let mut h = Harness::build_with(Arc::new(SlowEngine::default()), |app| {
        app.with_settings(only(on_sepia()))
    });
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    let sepia = filled_with(&h, sepia());
    let thumbnails: Vec<Rect> = h.app.sidebar_view.drawn().iter().map(|d| d.1).collect();
    assert!(!thumbnails.is_empty());
    for rect in &thumbnails {
        assert!(sepia.contains(rect), "thumbnail {rect:?} not sepia");
    }
    assert!(sepia.len() > thumbnails.len(), "no sepia page");
}

#[test]
fn pages_and_thumbnails_are_tinted_with_paper() {
    let mut h = Harness::build(|app| {
        // Fails to open: no low-res thumbnails arrive to replace ours.
        let thumbnailer = Thumbnailer::start(
            Arc::new(UnopenableEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        app.with_thumbnails(thumbnailer)
            .with_settings(only(on_sepia()))
    });
    let lowres = blank_texture(&h.ctx, "lowres");
    h.app
        .thumbnails
        .as_mut()
        .unwrap()
        .textures
        .insert(0, lowres.clone());
    h.press(egui::Key::F9, Modifiers::NONE);
    h.until(|h| images(h).len() > 1);
    let thumbnail = h.shapes.iter().any(|clipped| {
        matches!(&clipped.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == lowres.texture.id())
    });
    assert!(thumbnail, "thumbnail not drawn");
    // Pages fading in over the thumbnail are tinted lighter until done, so
    // a tint is the paper scaled by its own alpha, premultiplied: that is
    // what every one must be, whether its fade is finished or only under
    // way. Waiting for the fades to finish made the check a matter of
    // whether a render arrived in time, and on a slow runner one did not.
    let paper = sepia();
    let of_paper = |c: u8, a: u8| (c as u32 * a as u32) as f32 / 255.0;
    for tint in image_tints(&h) {
        let [r, g, b, a] = tint.to_array();
        // Premultiplying rounds each channel on its own, so a channel is
        // the paper's within one of it.
        let off = |got: u8, want: f32| (got as f32 - want).abs() <= 1.0;
        assert!(
            off(r, of_paper(paper.r(), a))
                && off(g, of_paper(paper.g(), a))
                && off(b, of_paper(paper.b(), a)),
            "not the paper at {a} of it: {tint:?}"
        );
    }
}

#[test]
fn choosing_paper_saves_and_shows_it() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = settings_in(dir.path());
    h.until(|h| !images(h).is_empty());
    open_settings(&mut h);
    // Until the page has faded in: its colours are dimmed before.
    h.frames(30, vec![]);
    let swatch = filled_with(&h, sepia());
    assert_eq!(swatch.len(), 1, "one sepia square: {swatch:?}");
    h.click(swatch[0].center());
    // Until the fade to it has ended.
    h.frames(30, vec![]);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert_eq!(saved.paper, noido_core::Paper::Sepia);
    let tints = image_tints(&h);
    assert!(!tints.is_empty());
    assert!(tints.iter().all(|&tint| tint == sepia()), "{tints:?}");
}

#[test]
fn hovering_paper_previews_it_without_saving() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = settings_in(dir.path());
    h.until(|h| !images(h).is_empty());
    open_settings(&mut h);
    h.frames(30, vec![]);
    let swatch = filled_with(&h, sepia())[0];
    // Until the fade to it has ended.
    h.frames(30, vec![Event::PointerMoved(swatch.center())]);
    let tints = image_tints(&h);
    assert!(!tints.is_empty());
    assert!(tints.iter().all(|&tint| tint == sepia()), "{tints:?}");
    let away = h.text_rect("Close").unwrap();
    h.frames(30, vec![Event::PointerMoved(away.center())]);
    let tints = image_tints(&h);
    assert!(
        tints.iter().all(|&tint| tint == Color32::WHITE),
        "{tints:?}"
    );
    assert_eq!(h.app.settings.paper, noido_core::Paper::White);
    assert!(!SettingsFile::at(dir.path()).path().exists(), "saved");
}

#[test]
fn hover_change_on_paper_row_asks_for_a_frame() {
    let mut h = Harness::new();
    open_settings(&mut h);
    h.frames(30, vec![]);
    let sepia = filled_with(&h, sepia())[0];
    let grey = filled_with(&h, paper_colour(noido_core::Paper::Grey))[0];
    let close = h.text_rect("Close").unwrap();
    // The page is drawn before the settings page sees a move, so the
    // preview and the scrim change a frame later. egui asks for that
    // frame after any pointer input; were it not to, they would stick.
    for event in [
        Event::PointerMoved(grey.center()),
        Event::PointerMoved(close.center()),
        Event::PointerMoved(sepia.center()),
        Event::PointerGone,
    ] {
        h.frames(1, vec![event.clone()]);
        assert_eq!(h.repaint_delay, Duration::ZERO, "after {event:?}");
        h.frames(30, vec![]);
    }
    assert_eq!(h.app.paper(), noido_core::Paper::White);
}

#[test]
fn paper_squares_show_every_paper_in_listed_order() {
    let mut h = Harness::new();
    open_settings(&mut h);
    h.frames(30, vec![]);
    // Every coloured square in the dialog, left to right as painted.
    let mut row: Vec<_> = noido_core::Paper::ALL
        .into_iter()
        .flat_map(|paper| {
            filled_with(&h, paper_colour(paper))
                .into_iter()
                .filter(|rect| rect.width() == 20.0 && rect.height() == 20.0)
                .map(move |rect| (paper, rect.center()))
        })
        .collect();
    row.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
    // Written out, not read from `Paper::ALL`: the row is what the user
    // asked for, so a reordering should fail here rather than agree.
    let expected = [
        noido_core::Paper::White,
        noido_core::Paper::Sepia,
        noido_core::Paper::Bisque,
        noido_core::Paper::Sand,
        noido_core::Paper::Grey,
        noido_core::Paper::DarkGrey,
        noido_core::Paper::DarkerGrey,
    ];
    let order: Vec<_> = row.iter().map(|&(paper, _)| paper).collect();
    assert_eq!(order, expected, "squares in the wrong order");
    assert!(
        row.windows(2).all(|pair| pair[0].1.y == pair[1].1.y),
        "not one row: {row:?}"
    );
}

#[test]
fn between_paper_squares_previews_one_of_them() {
    let mut h = Harness::new();
    open_settings(&mut h);
    h.frames(30, vec![]);
    let sepia = filled_with(&h, sepia())[0];
    let bisque = filled_with(&h, paper_colour(noido_core::Paper::Bisque))[0];
    assert!(sepia.max.x < bisque.min.x, "squares touch");
    let between = pos2((sepia.max.x + bisque.min.x) / 2.0, sepia.center().y);
    h.frames(2, vec![Event::PointerMoved(between)]);
    let preview = h.app.paper();
    assert!(
        [noido_core::Paper::Sepia, noido_core::Paper::Bisque].contains(&preview),
        "{preview:?}"
    );
}

#[test]
fn paper_label_is_one_gap_from_the_first_square() {
    let mut h = Harness::new();
    open_settings(&mut h);
    h.frames(30, vec![]);
    let label = h.text_rect("Paper").unwrap();
    let white = filled_with(&h, Color32::WHITE)
        .into_iter()
        .find(|rect| rect.width() == 20.0 && rect.height() == 20.0)
        .unwrap();
    let sepia = filled_with(&h, sepia())[0];
    // One item spacing, as between the squares.
    let gap = h.ctx.global_style().spacing.item_spacing.x;
    let between_squares = sepia.min.x - white.max.x;
    assert_eq!(between_squares, gap, "between the squares");
    let after_label = white.min.x - label.max.x;
    assert!(
        (after_label - gap).abs() < 0.5,
        "{after_label} after the label, {gap} an item spacing"
    );
    // The focus ring round the first square still clears the label.
    h.press(egui::Key::Tab, Modifiers::NONE);
    h.frames(2, vec![]);
    let left = h
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(r)
                if r.stroke.width > 0.0
                    && r.rect.contains_rect(white)
                    && r.rect.width() > white.width()
                    && r.rect.width() < 2.0 * white.width() =>
            {
                Some(r.rect.min.x - r.stroke.width)
            }
            _ => None,
        })
        .reduce(f32::min)
        .expect("no focus ring");
    assert!(
        left > label.max.x,
        "ring at {left}, label to {}",
        label.max.x
    );
}

#[test]
fn paper_fades_to_the_hovered_one() {
    let mut h = Harness::new();
    h.until(|h| !images(h).is_empty());
    open_settings(&mut h);
    h.frames(30, vec![]);
    let swatch = filled_with(&h, sepia())[0];
    // A frame to see the hover, one to start the fade.
    h.frames(3, vec![Event::PointerMoved(swatch.center())]);
    let tint = image_tints(&h)[0];
    assert!(tint != Color32::WHITE && tint != sepia(), "{tint:?}");
    h.frames(30, vec![]);
    assert_eq!(image_tints(&h)[0], sepia());
}

/// The dimming drawn over the whole window, if any.
fn scrim(h: &Harness) -> Option<Color32> {
    let window = Rect::from_min_size(pos2(0.0, 0.0), h.size);
    h.shapes.iter().find_map(|clipped| match &clipped.shape {
        egui::Shape::Rect(r) if r.rect == window && r.fill.a() > 0 => Some(r.fill),
        _ => None,
    })
}

#[test]
fn hovering_paper_row_clears_scrim() {
    let mut h = Harness::new();
    open_settings(&mut h);
    h.frames(30, vec![]);
    assert!(scrim(&h).is_some(), "no scrim to begin with");
    let label = h.text_rect("Paper").unwrap();
    h.frames(30, vec![Event::PointerMoved(label.center())]);
    assert_eq!(scrim(&h), None);
    let away = h.text_rect("Close").unwrap();
    h.frames(30, vec![Event::PointerMoved(away.center())]);
    assert!(scrim(&h).is_some(), "scrim not back");
}

#[test]
fn focus_on_a_paper_square_clears_scrim() {
    let mut h = Harness::new();
    open_settings(&mut h);
    h.frames(30, vec![]);
    assert!(scrim(&h).is_some(), "no scrim to begin with");
    h.press(egui::Key::Tab, Modifiers::NONE);
    h.frames(30, vec![]);
    assert_eq!(scrim(&h), None, "scrim with a square focused");
    // Past the last square, onto what follows the row.
    for _ in noido_core::Paper::ALL {
        h.press(egui::Key::Tab, Modifiers::NONE);
    }
    h.frames(30, vec![]);
    assert_eq!(ringed_papers(&h), vec![], "a square still focused");
    assert!(scrim(&h).is_some(), "scrim not back");
}

/// Shift+Tab moves focus at the start of the next frame, and an arrow
/// key at the end of its own: either way the squares see the change a
/// frame after the key, in a frame with no input. The scrim still
/// follows with no further input: egui gives each request for a frame
/// two, for such frame-late changes.
#[test]
fn focus_moved_a_frame_late_still_moves_the_scrim() {
    let mut h = Harness::new();
    open_settings(&mut h);
    h.frames(30, vec![]);
    // Onto "Fit width", the first widget after the squares.
    for _ in 0..=noido_core::Paper::ALL.len() {
        h.press(egui::Key::Tab, Modifiers::NONE);
    }
    h.frames(30, vec![]);
    assert!(scrim(&h).is_some(), "no scrim with Fit width focused");
    h.press(egui::Key::Tab, Modifiers::SHIFT);
    settle(&mut h);
    assert_eq!(
        ringed_papers(&h),
        vec![noido_core::Paper::DarkerGrey],
        "not back on the last square"
    );
    assert_eq!(scrim(&h), None, "scrim with a square focused");
    // Off the row the same way: from the first square, Shift+Tab wraps
    // round to the last widget.
    for _ in 1..noido_core::Paper::ALL.len() {
        h.press(egui::Key::Tab, Modifiers::SHIFT);
    }
    settle(&mut h);
    assert_eq!(ringed_papers(&h), vec![noido_core::Paper::White]);
    h.press(egui::Key::Tab, Modifiers::SHIFT);
    settle(&mut h);
    assert_eq!(ringed_papers(&h), vec![], "a square still focused");
    assert!(scrim(&h).is_some(), "scrim not back");
    // Arrow keys move focus at the end of the frame: down off the row
    // from the last square, Tabbed to round from Close.
    for _ in 0..=noido_core::Paper::ALL.len() {
        h.press(egui::Key::Tab, Modifiers::NONE);
    }
    settle(&mut h);
    assert_eq!(ringed_papers(&h), vec![noido_core::Paper::DarkerGrey]);
    assert_eq!(scrim(&h), None, "scrim with a square focused");
    h.press(egui::Key::ArrowDown, Modifiers::NONE);
    settle(&mut h);
    assert_eq!(ringed_papers(&h), vec![], "a square still focused");
    assert!(scrim(&h).is_some(), "scrim not back after an arrow");
}

/// The paper squares last frame, by the paper they show.
fn paper_squares(h: &Harness) -> Vec<(noido_core::Paper, Rect)> {
    noido_core::Paper::ALL
        .into_iter()
        .flat_map(|paper| {
            filled_with(h, paper_colour(paper))
                .into_iter()
                .filter(|rect| rect.width() == 20.0 && rect.height() == 20.0)
                .map(move |rect| (paper, rect))
        })
        .collect()
}

/// The papers whose squares have a stroke drawn around them, apart
/// from their own frame: one wider than the square, but not by much
/// (the dialog's frame is around them all).
fn ringed_papers(h: &Harness) -> Vec<noido_core::Paper> {
    let squares = paper_squares(h);
    let rings: Vec<Rect> = h
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(r) if r.stroke.width > 0.0 => Some(r.rect),
            _ => None,
        })
        .collect();
    squares
        .into_iter()
        .filter(|(_, square)| {
            rings.iter().any(|ring| {
                ring.contains_rect(*square)
                    && ring.width() > square.width()
                    && ring.width() < 2.0 * square.width()
            })
        })
        .map(|(paper, _)| paper)
        .collect()
}

#[test]
fn tabbing_onto_a_paper_square_rings_it() {
    let mut h = Harness::new();
    open_settings(&mut h);
    h.frames(30, vec![]);
    assert_eq!(ringed_papers(&h), vec![], "ringed before any Tab");
    h.press(egui::Key::Tab, Modifiers::NONE);
    h.frames(2, vec![]);
    // The first square is the chosen one, white: its selection frame
    // is always there, so the ring has to be more than that.
    assert_eq!(ringed_papers(&h), vec![noido_core::Paper::White]);
    h.press(egui::Key::Tab, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(ringed_papers(&h), vec![noido_core::Paper::Sepia]);
}
