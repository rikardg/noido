use super::*;

#[test]
fn hovering_a_card_draws_an_arrow_on_its_right_edge() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    let thumb = thumb_rect(&h, 2);
    h.frames(1, vec![Event::PointerMoved(thumb.center())]);
    let arrow = arrow_rect(&h, 2);
    assert!(
        (arrow.max.x - thumb.max.x).abs() < 0.5,
        "{arrow:?} vs {thumb:?}"
    );
    assert!(
        (arrow.width() - 24.0).abs() < 0.5,
        "not one icon and padding: {arrow:?}"
    );
    assert!((arrow.min.y - thumb.min.y).abs() < 0.5);
    assert!((arrow.center().y - thumb.center().y).abs() < 0.5);
}

/// The arrow's chip as painted last frame, and its fill.
fn arrow_chip(h: &Harness, strip: Rect) -> (Rect, Color32) {
    let shape = arrow_chip_shape(h, strip);
    (shape.rect, shape.fill)
}

/// The arrow's chip as painted last frame.
fn arrow_chip_shape(h: &Harness, strip: Rect) -> egui::epaint::RectShape {
    let chip = Rect::from_center_size(strip.center(), egui::Vec2::splat(sidebar::ARROW_STRIP));
    h.shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(r) if r.rect == chip => Some(r.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no chip at {chip:?}"))
}

#[test]
fn the_arrows_chip_is_the_pins_style() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    let thumb = thumb_rect(&h, 2);
    h.frames(1, vec![Event::PointerMoved(thumb.center())]);
    let strip = arrow_rect(&h, 2);
    let (chip, fill) = arrow_chip(&h, strip);
    assert!((chip.center() - strip.center()).length() < 0.5, "{chip:?}");
    let pin = pin_rect(&h, 2);
    let pin_fill = h
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(r) if r.rect == pin => Some(r.fill),
            _ => None,
        })
        .expect("the pin's chip");
    assert_eq!(fill, pin_fill, "not the pin's chip");
}

#[test]
fn the_arrows_chip_has_an_outline() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    let thumb = thumb_rect(&h, 2);
    h.frames(1, vec![Event::PointerMoved(thumb.center())]);
    let chip = arrow_chip_shape(&h, arrow_rect(&h, 2));
    assert!(chip.stroke.width > 0.0, "the chip has no outline");
    assert_ne!(chip.stroke.color, Color32::TRANSPARENT);
}

#[test]
fn hovering_the_arrow_brightens_its_chip() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    let thumb = thumb_rect(&h, 2);
    h.frames(1, vec![Event::PointerMoved(thumb.center())]);
    let strip = arrow_rect(&h, 2);
    let (_, resting) = arrow_chip(&h, strip);
    h.frames(1, vec![Event::PointerMoved(strip.center())]);
    h.frames(1, vec![]);
    let (_, hovered) = arrow_chip(&h, strip);
    assert_ne!(resting, hovered, "the chip did not brighten");
    assert_eq!(h.cursor, egui::CursorIcon::PointingHand);
}

#[test]
fn the_arrows_records_do_not_outlive_the_sidebar() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    let thumb = thumb_rect(&h, 2);
    h.frames(1, vec![Event::PointerMoved(thumb.center())]);
    assert_eq!(arrow_rect(&h, 2).max.x, thumb.max.x);
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(3, vec![]);
    assert!(!h.app.sidebar.open);
    assert!(
        h.app.sidebar_view.arrow_icons().is_empty(),
        "the arrow outlived the sidebar: {:?}",
        h.app.sidebar_view.arrow_icons()
    );
}

#[test]
fn the_arrow_is_drawn_only_while_the_pointer_is_over_the_card() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    let thumb = thumb_rect(&h, 2);
    h.frames(1, vec![Event::PointerMoved(thumb.center())]);
    assert_eq!(arrow_rect(&h, 2).max.x, thumb.max.x);
    h.frames(1, vec![Event::PointerMoved(egui::pos2(4.0, 4.0))]);
    assert!(
        h.app
            .sidebar_view
            .arrow_icons()
            .iter()
            .all(|(p, _)| *p != 2),
        "the arrow outlived the pointer"
    );
}

#[test]
fn an_arrow_press_opens_the_pagelet_without_moving() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    let scroll = h.app.view.offset();
    open_pagelet(&mut h, 2);
    assert!(pagelet_on(&h, 2));
    assert_eq!(h.app.current_page(), Some(0), "it navigated");
    assert_eq!(h.app.chosen, None, "it navigated");
    assert_eq!(h.app.view.offset(), scroll, "it scrolled");
}

#[test]
fn a_second_arrow_press_closes_the_pagelet() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    open_pagelet(&mut h, 2);
    let rect = h.app.pin_preview.as_ref().unwrap().rect;
    let arrow = arrow_rect(&h, 2);
    h.click(arrow.center());
    h.frames(2, vec![]);
    assert!(h.app.pin_preview.is_none(), "the arrow did not close it");
    let card = thumb_rect(&h, 2);
    h.frames(1, vec![Event::PointerMoved(card.center())]);
    let arrow = arrow_rect(&h, 2);
    h.click(arrow.center());
    wait_for_pagelet(&mut h, 2);
    assert_eq!(
        h.app.pin_preview.as_ref().unwrap().rect,
        rect,
        "the place moved"
    );
}

#[test]
fn a_pins_card_arrow_opens_the_pagelet() {
    let mut h = pinned_on(&[5]);
    open_pagelet(&mut h, 5);
    assert!(pagelet_on(&h, 5));
    assert_eq!(h.app.current_page(), Some(0), "it navigated");
}

#[test]
fn the_arrows_ink_marks_the_pagelet_page() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    open_pagelet(&mut h, 2);
    let arrow_ink = |h: &Harness, page: usize| {
        h.app
            .sidebar_view
            .arrow_inks()
            .iter()
            .find(|(p, _)| *p == page)
            .map(|(_, colour)| *colour)
            .unwrap_or_else(|| panic!("page {page}'s arrow ink not recorded"))
    };
    let accent = h.ctx.global_style().visuals.selection.stroke.color;
    // Only the hovered card draws its arrow, so read each in its own
    // frame: the open page's, then another's.
    h.frames(1, vec![]);
    assert_eq!(arrow_ink(&h, 2), accent, "the open page's arrow");
    h.frames(1, vec![Event::PointerMoved(thumb_rect(&h, 1).center())]);
    h.frames(1, vec![]);
    assert_ne!(arrow_ink(&h, 1), accent, "another page's arrow");
}

#[test]
fn the_pagelet_page_always_shows_its_arrow() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    open_pagelet(&mut h, 2);
    // Off the card, and off the sidebar: the open page keeps its arrow.
    h.frames(1, vec![Event::PointerMoved(egui::pos2(600.0, 500.0))]);
    let strip = arrow_rect(&h, 2);
    assert!(strip.width() > 0.0);
    arrow_chip(&h, strip);
    let banded = h
        .shapes
        .iter()
        .any(|clipped| matches!(&clipped.shape, egui::Shape::Rect(r) if r.rect == strip));
    assert!(!banded, "the strip is drawn under a pointer far away");
    assert!(
        h.app
            .sidebar_view
            .arrow_icons()
            .iter()
            .all(|(p, _)| *p == 2),
        "another card showed its arrow: {:?}",
        h.app.sidebar_view.arrow_icons()
    );
}

#[test]
fn the_arrow_and_the_pin_stay_clear_of_each_other() {
    for mut h in [sidebar_on(Arc::new(BlankEngine)), pinned_on(&[2, 7])] {
        let thumb = thumb_rect(&h, 2);
        h.frames(1, vec![Event::PointerMoved(thumb.center())]);
        let arrow = arrow_rect(&h, 2);
        let pin = pin_rect(&h, 2);
        assert!(!arrow.intersects(pin), "{arrow:?} meets {pin:?}");
    }
}

#[test]
fn every_visible_thumbnail_has_a_pin_at_its_top_centre() {
    let h = sidebar_on(Arc::new(BlankEngine));
    let drawn = drawn_pages(&h);
    assert!(!drawn.is_empty());
    for page in drawn {
        let (thumb, pin) = (thumb_rect(&h, page), pin_rect(&h, page));
        assert!(thumb.contains_rect(pin), "{page}: {pin:?} in {thumb:?}");
        assert!(
            (pin.center().x - thumb.center().x).abs() < 0.5,
            "{page}: not centred: {pin:?} over {thumb:?}"
        );
        assert!(
            (pin.min.y - thumb.min.y - 4.0).abs() < 0.5,
            "{page}: not at the top: {pin:?} over {thumb:?}"
        );
    }
}

#[test]
fn clicking_a_pin_pins_without_navigating() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    h.click(pin_rect(&h, 2).center());
    h.frames(2, vec![]);
    assert!(h.app.pins.contains(2, &h.app.locations));
    assert_eq!(h.app.chosen, None, "it navigated");
    assert_eq!(h.app.current_page(), Some(0));
    // Again unpins.
    h.click(pin_rect(&h, 2).center());
    h.frames(2, vec![]);
    assert!(!h.app.pins.contains(2, &h.app.locations));
}

#[test]
fn a_pinned_pins_ink_is_the_accent() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    let ink = |h: &Harness, page: usize| {
        h.app
            .sidebar_view
            .pin_inks()
            .iter()
            .find(|(p, _)| *p == page)
            .map(|(_, colour)| *colour)
            .unwrap_or_else(|| panic!("page {page}'s ink not recorded"))
    };
    let accent = h.ctx.global_style().visuals.selection.stroke.color;
    h.click(pin_rect(&h, 2).center());
    h.frames(2, vec![]);
    assert_eq!(ink(&h, 2), accent, "a pinned page's pin");
    assert_ne!(ink(&h, 1), accent, "an unpinned page's pin");
}

/// The fill of page `page`'s pin chip, as painted last frame.
fn pin_chip(h: &Harness, page: usize) -> Color32 {
    let pin = pin_rect(h, page);
    h.shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(r) if r.rect == pin => Some(r.fill),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no chip under page {page}'s pin"))
}

/// The light theme's selection text is white: on the panel's own colour
/// it can't be seen.
#[test]
fn a_pinned_pins_chip_is_the_selection_fill() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    h.ctx.set_theme(egui::ThemePreference::Light);
    h.click(pin_rect(&h, 2).center());
    h.frames(2, vec![]);
    let fill = h.theme().palette(egui::Theme::Light).sidebar_selection;
    assert_eq!(pin_chip(&h, 2), fill, "under the pointer");
    assert_ne!(pin_chip(&h, 1), fill, "an unpinned page's pin");
    h.frames(2, vec![Event::PointerMoved(egui::pos2(600.0, 500.0))]);
    assert_eq!(pin_chip(&h, 2), fill, "away from the pointer");
}

#[test]
fn the_open_pagelets_arrow_chip_is_the_selection_fill() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    h.ctx.set_theme(egui::ThemePreference::Light);
    open_pagelet(&mut h, 2);
    let fill = h.theme().palette(egui::Theme::Light).sidebar_selection;
    h.frames(2, vec![Event::PointerMoved(thumb_rect(&h, 1).center())]);
    let chip = |h: &Harness, page: usize| arrow_chip(h, arrow_rect(h, page)).1;
    assert_eq!(chip(&h, 2), fill, "the open page's arrow");
    assert_ne!(chip(&h, 1), fill, "another page's arrow");
}

#[test]
fn hovering_a_pin_brightens_its_chip() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    let pin = pin_rect(&h, 2);
    let chip_fill = |h: &Harness| {
        h.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(r) if r.rect == pin => Some(r.fill),
            _ => None,
        })
    };
    let resting = chip_fill(&h).expect("a chip");
    h.frames(1, vec![Event::PointerMoved(pin.center())]);
    h.frames(1, vec![]);
    let hovered = chip_fill(&h).expect("a chip");
    assert_ne!(hovered, resting, "the chip did not brighten");
    assert_eq!(h.cursor, egui::CursorIcon::PointingHand);
}

#[test]
fn a_card_click_pins_nothing() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    // The middle of the card, clear of the pin.
    h.click(thumb_rect(&h, 2).center());
    h.frames(2, vec![]);
    assert!(pinned_pages(&h).is_empty(), "the card click pinned");
    assert_eq!(h.app.current_page(), Some(2));
}

#[test]
fn pins_survive_a_saved_state() {
    let dir = tempfile::TempDir::new().unwrap();
    let restored = DocState {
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
                page: 6,
                x: 306.0,
                y: 400.0,
            },
        },
        sidebar: SidebarState::default(),
        history: History::default(),
        annotations: Vec::new(),
        pins: Pins::from_sorted([2, 7]),
        pagelet: None,
        anchor: None,
        transforms: noido_core::PageTransforms::default(),
    };
    let h = Harness::build(|app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(restored))
    });
    assert_eq!(pinned_pages(&h), [2, 7]);
}

#[test]
fn four_tabs_fit_their_shares_at_the_narrowest_sidebar() {
    // The width must be set before the panel's first show: afterwards
    // its own persisted width wins.
    let mut h = Harness::build_with(Arc::new(BlankEngine), |mut app| {
        app.sidebar.open = true;
        app.sidebar.width = noido_core::SIDEBAR_MIN_WIDTH;
        app
    });
    h.frames(3, vec![]);
    assert_eq!(
        h.app.sidebar.width,
        noido_core::SIDEBAR_MIN_WIDTH,
        "the panel took another width"
    );
    let tabs = h.app.sidebar_view.tab_rects().to_vec();
    assert_eq!(tabs.len(), 4);
    for (tab, rect) in tabs {
        let label = h
            .latest_texts()
            .into_iter()
            .find(|(t, r)| rect.contains_rect(*r) && !t.is_empty())
            .unwrap_or_else(|| panic!("no label in {tab:?}"));
        assert!(
            rect.contains_rect(label.1),
            "{tab:?}: {:?} outside {rect:?}",
            label.0
        );
    }
}

#[test]
fn the_pins_tab_shows_only_the_pinned_pages() {
    let h = pinned_on(&[2, 7]);
    assert_eq!(drawn_pages(&h), [2, 7]);
    // Each card carries its pin too, so it can be unpinned here.
    let icons = h.app.sidebar_view.pin_icons();
    assert_eq!(icons.len(), 2);
    assert!(icons.iter().all(|(_, _, pinned)| *pinned));
}

#[test]
fn clicking_a_pins_pin_unpins_it_without_previewing() {
    let mut h = pinned_on(&[2]);
    h.click(pin_rect(&h, 2).center());
    // Longer than the double-click window.
    h.frames(40, vec![]);
    assert!(!h.app.pins.contains(2, &h.app.locations));
    assert!(h.app.pin_preview.is_none(), "it previewed");
    assert!(drawn_pages(&h).is_empty(), "the card stayed");
}

#[test]
fn an_empty_pins_tab_says_how_to_pin() {
    let h = pinned_on(&[]);
    assert!(
        h.texts()
            .iter()
            .any(|t| t == "No pins yet. Pin pages from the Pages tab.")
    );
    assert!(drawn_pages(&h).is_empty());
}

#[test]
fn the_pins_tab_marks_the_current_page() {
    let mut h = pinned_on(&[2, 7]);
    click_tab(&mut h, SidebarTab::Thumbnails);
    click_thumbnail(&mut h, 2);
    click_tab(&mut h, SidebarTab::Pins);
    let fill = h.ctx.global_style().visuals.selection.bg_fill;
    let card = thumb_rect(&h, 2);
    // Around the card: a pinned page's pin has the same fill, on it.
    assert!(filled_with(&h, fill).iter().any(|r| r.contains_rect(card)));
}

#[test]
fn the_pins_tab_keeps_the_pages_renders() {
    let engine = RecordingEngine::default();
    let mut h = with_sidebar(engine.clone());
    let sharp = sharp_settled(&mut h);
    h.app.pins = Pins::from_sorted([8, 9]);
    click_tab(&mut h, SidebarTab::Pins);
    h.until(|h| h.app.sidebar_view.pinned_kept().len() == 2);
    assert_eq!(h.app.sidebar_view.pinned_kept(), &[8, 9]);
    // The Pages tab's sharp thumbnails are still there.
    for page in sharp {
        assert!(h.app.sidebar_view.sharp_pages().contains(&page), "{page}");
    }
    // Once the pinned pages' renders have settled, going back to Pages
    // asks for nothing again.
    h.until(|h| h.app.sidebar_view.sharp_pages().contains(&9));
    h.frames(3, vec![]);
    let renders = engine.recorded().len();
    click_tab(&mut h, SidebarTab::Thumbnails);
    h.frames(5, vec![]);
    assert_eq!(engine.recorded().len(), renders, "asked for Pages again");
}

#[test]
fn the_pins_tab_fades_a_sharp_render_in() {
    let (gate, waiting) = std::sync::mpsc::channel::<()>();
    let engine = Arc::new(GatedEngine(Arc::new(std::sync::Mutex::new(waiting))));
    let mut h = Harness::build(|app| {
        let thumbnailer = Thumbnailer::start(
            Arc::new(UnopenableEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        let sidebar = Renderer::start_background(
            engine,
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        app.with_thumbnails(thumbnailer)
            .with_sidebar_renderer(sidebar)
    });
    let lowres = blank_texture(&h.ctx, "lowres");
    let textures = &mut h.app.thumbnails.as_mut().unwrap().textures;
    for page in 0..10 {
        textures.insert(page, lowres.clone());
    }
    h.app.pins = Pins::from_sorted([0]);
    h.app.sidebar.open = true;
    h.frames(2, vec![]);
    click_tab(&mut h, SidebarTab::Pins);
    h.frames(2, vec![]);
    assert!(h.app.sidebar_view.sharp_pages().is_empty());
    drop(gate);
    let faded = std::cell::Cell::new(false);
    h.until(|h| {
        faded.set(faded.get() || h.app.sidebar_view.fading(0));
        h.app.sidebar_view.sharp_pages().contains(&0)
    });
    assert!(h.app.sidebar_view.sharp_pages().contains(&0));
    assert!(faded.get(), "the pinned page popped in without a fade");
}

#[test]
fn the_pagelet_asks_for_its_page_at_the_panels_scale() {
    let engine = RecordingEngine::default();
    let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
    h.press(egui::Key::F9, Modifiers::NONE);
    h.app.pins = Pins::from_sorted([5]);
    click_tab(&mut h, SidebarTab::Pins);
    open_pagelet(&mut h, 5);
    let ppp = h.ctx.pixels_per_point();
    // The panel's page rect settles after its first frame; wait for a
    // render at the scale the settled rect calls for.
    h.until(|h| {
        let Some(rect) = h.app.pagelet_page_rect() else {
            return false;
        };
        let page = h.app.view.layout().page_size(5).unwrap();
        let wanted = rect.width() / page.width * h.ctx.pixels_per_point();
        engine
            .recorded()
            .iter()
            .any(|(page, scale)| *page == 5 && (*scale - wanted).abs() < 0.05 * wanted)
    });
    let page = h.app.view.layout().page_size(5).unwrap();
    let rect = h.app.pagelet_page_rect().unwrap();
    let wanted = rect.width() / page.width * ppp;
    let recorded = engine.recorded();
    let scales: Vec<f32> = recorded
        .iter()
        .filter(|(p, _)| *p == 5)
        .map(|(_, s)| *s)
        .collect();
    assert!(!scales.is_empty(), "page 5 never rendered");
    assert!(
        scales.iter().any(|s| (s - wanted).abs() < 0.05 * wanted),
        "{scales:?} vs {wanted}"
    );
}

#[test]
fn the_pagelet_keeps_its_page_far_from_the_view() {
    let engine = RecordingEngine::default();
    let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
    h.press(egui::Key::F9, Modifiers::NONE);
    h.app.pins = Pins::from_sorted([9]);
    click_tab(&mut h, SidebarTab::Pins);
    open_pagelet(&mut h, 9);
    h.until(|h| h.app.textures.contains_key(&9));
    // The main view stays on page 0: the pagelet's page stays sharp.
    h.frames(10, vec![]);
    assert!(
        h.app.textures.contains_key(&9),
        "the pagelet's page was dropped"
    );
    // Closed, it is let go like any page off the keep.
    let rect = h.app.pin_preview.as_ref().unwrap().rect;
    let chip = egui::pos2(
        rect.max.x - PAGELET_PADDING - PAGELET_CLOSE / 2.0,
        rect.min.y + PAGELET_PADDING + PAGELET_CLOSE / 2.0,
    );
    h.click(chip);
    h.frames(5, vec![]);
    h.until(|h| !h.app.textures.contains_key(&9));
    assert!(!h.app.textures.contains_key(&9));
}

#[test]
fn a_page_both_visible_and_previewed_settles_on_one_scale() {
    let engine = RecordingEngine::default();
    let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
    h.press(egui::Key::F9, Modifiers::NONE);
    h.app.pins = Pins::from_sorted([0]);
    click_tab(&mut h, SidebarTab::Pins);
    open_pagelet(&mut h, 0);
    zoomed_out(&mut h);
    let settled = |h: &Harness| {
        let panel = h.app.pagelet_page_rect()?.width() / 612.0 * h.ctx.pixels_per_point();
        let wanted = panel.max(h.app.view.scale() * h.ctx.pixels_per_point());
        let mut renders = engine.recorded();
        renders.retain(|(page, _)| *page == 0);
        let last = renders.last()?.1;
        ((last - wanted).abs() < 0.1 * wanted).then_some(renders.len())
    };
    // As long as the machine takes over it.
    h.until(|h| settled(h).is_some());
    h.frames(30, vec![]);
    let renders = settled(&h).expect("rendered at another scale");
    h.frames(30, vec![]);
    assert_eq!(settled(&h), Some(renders), "still re-rendering");
}

/// The alpha of the image mesh drawn over `rect` in the last frame.
fn image_alpha(h: &Harness, rect: Rect) -> Option<u8> {
    fn find(shape: &egui::Shape, rect: Rect) -> Option<u8> {
        match shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                let points: Vec<egui::Pos2> =
                    mesh.vertices.iter().map(|vertex| vertex.pos).collect();
                let drawn = egui::Rect::from_points(&points);
                let same =
                    (drawn.min - rect.min).length() < 1.5 && (drawn.max - rect.max).length() < 1.5;
                same.then(|| mesh.vertices[0].color.a())
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, rect)),
            _ => None,
        }
    }
    h.shapes.iter().find_map(|c| find(&c.shape, rect))
}

/// The alpha of the pagelet's surface (its frame fill) last frame.
fn surface_alpha(h: &Harness, rect: Rect) -> Option<u8> {
    fn find(shape: &egui::Shape, rect: Rect) -> Option<u8> {
        match shape {
            egui::Shape::Rect(r)
                if (r.rect.min - rect.min).length() < 1.5
                    && (r.rect.max - rect.max).length() < 1.5
                    && r.fill.a() > 0 =>
            {
                Some(r.fill.a())
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, rect)),
            _ => None,
        }
    }
    h.shapes.iter().find_map(|c| find(&c.shape, rect))
}

#[test]
fn the_pagelet_fades_to_half_off_the_pointer() {
    let mut h = pinned_on(&[0]);
    open_pagelet(&mut h, 0);
    h.until(|h| h.app.textures.contains_key(&0));
    let page = h.app.pagelet_page_rect().unwrap();
    // Away from the panel and the sidebar.
    let away = h.app.last_scroll.unwrap().inner.max - vec2(30.0, 30.0);
    h.frames(1, vec![Event::PointerMoved(away)]);
    h.frames(20, vec![]);
    assert_eq!(image_alpha(&h, page), Some(128), "off the pointer");
    let panel = h.app.pin_preview.as_ref().unwrap().rect;
    assert_eq!(
        surface_alpha(&h, panel),
        Some(128),
        "the surface stayed opaque"
    );
    // On the panel: opaque.
    let at = panel.center();
    h.frames(1, vec![Event::PointerMoved(at)]);
    h.frames(20, vec![]);
    assert_eq!(image_alpha(&h, page), Some(255), "on the pointer");
    assert_eq!(
        surface_alpha(&h, panel),
        Some(255),
        "the surface stayed faded"
    );
}

#[test]
fn the_pagelet_stays_opaque_over_the_sidebar() {
    let mut h = pinned_on(&[0]);
    open_pagelet(&mut h, 0);
    h.until(|h| h.app.textures.contains_key(&0));
    let page = h.app.pagelet_page_rect().unwrap();
    // The pointer rests on the card it clicked: in the sidebar.
    h.frames(20, vec![]);
    assert_eq!(image_alpha(&h, page), Some(255), "faded over the sidebar");
    let view = h.app.last_scroll.unwrap().inner;
    let sidebar = egui::pos2(view.min.x - 30.0, view.min.y + 40.0);
    h.frames(1, vec![Event::PointerMoved(sidebar)]);
    h.frames(20, vec![]);
    assert_eq!(image_alpha(&h, page), Some(255), "faded over the sidebar");
    // Away from both, it fades.
    let away = view.max - vec2(30.0, 30.0);
    h.frames(1, vec![Event::PointerMoved(away)]);
    h.frames(20, vec![]);
    assert_eq!(image_alpha(&h, page), Some(128), "stayed opaque off it");
}

#[test]
fn a_card_click_leaves_the_pagelet_open() {
    let mut h = pinned_on(&[2, 5]);
    open_pagelet(&mut h, 2);
    let rect = h.app.pin_preview.as_ref().unwrap().rect;
    let card = thumb_rect(&h, 5);
    h.click(card.center());
    h.frames(2, vec![]);
    assert!(
        pagelet_on(&h, 2),
        "the pagelet closed or changed page: {:?}",
        h.app.pin_preview.as_ref().map(|p| p.page)
    );
    assert_eq!(h.app.pin_preview.as_ref().unwrap().rect, rect);
    assert_eq!(h.app.current_page(), Some(5));
}

#[test]
fn a_pins_card_click_goes_there_at_once() {
    let mut h = pinned_on(&[5]);
    let card = thumb_rect(&h, 5);
    h.click(card.center());
    h.frames(1, vec![]);
    assert_eq!(h.app.current_page(), Some(5), "it did not navigate at once");
    assert_eq!(h.app.chosen, Some(5));
    assert!(h.app.pin_preview.is_none(), "it opened the pagelet");
}

#[test]
fn an_arrow_on_another_page_swaps_the_page_and_keeps_the_place() {
    let mut h = pinned_on(&[2, 5]);
    open_pagelet(&mut h, 2);
    let rect = h.app.pin_preview.as_ref().unwrap().rect;
    open_pagelet(&mut h, 5);
    assert!(pagelet_on(&h, 5));
    assert_eq!(h.app.pin_preview.as_ref().unwrap().rect, rect);
}

#[test]
fn the_pagelets_page_fades_in_without_a_pointer_move() {
    // A render that arrives after the window's own opening animation:
    // only the page's fade can ask for the frames that finish it.
    let (gate, waiting) = std::sync::mpsc::channel::<()>();
    let engine = Arc::new(GatedEngine(Arc::new(std::sync::Mutex::new(waiting))));
    let mut h = Harness::build_with(engine, |app| {
        app.with_thumbnails(Thumbnailer::start(
            Arc::new(UnopenableEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        ))
    });
    let lowres = blank_texture(&h.ctx, "lowres 9");
    h.app
        .thumbnails
        .as_mut()
        .unwrap()
        .textures
        .insert(9, lowres);
    h.press(egui::Key::F9, Modifiers::NONE);
    h.app.pins = Pins::from_sorted([9]);
    click_tab(&mut h, SidebarTab::Pins);
    h.frames(2, vec![]);
    open_pagelet(&mut h, 9);
    // Past the window's own fade-in, the page still waiting.
    h.frames(20, vec![]);
    assert!(!h.app.textures.contains_key(&9));
    drop(gate);
    h.until(|h| h.app.textures.contains_key(&9));
    h.frames(3, vec![]);
    assert!(h.app.fades.started(9), "no fade to watch");
    assert_eq!(
        h.repaint_delay,
        Duration::ZERO,
        "the pagelet's fade asked for no repaint"
    );
    // And the page ends up sharp: the pointer is in the sidebar, so the
    // panel is opaque.
    h.frames(15, vec![]);
    let page = h.app.pagelet_page_rect().unwrap();
    assert_eq!(image_alpha(&h, page), Some(255));
}

#[test]
fn reduced_motion_swaps_the_fade_at_once() {
    let mut h = pinned_on(&[0]).reduced_motion();
    open_pagelet(&mut h, 0);
    h.until(|h| h.app.textures.contains_key(&0));
    // Past the page's own fade-in, then away from the panel and the
    // sidebar: with reduced motion the panel is half at once.
    h.frames(20, vec![]);
    let away = h.app.last_scroll.unwrap().inner.max - vec2(30.0, 30.0);
    h.frames(1, vec![Event::PointerMoved(away)]);
    h.frames(1, vec![]);
    let page = h.app.pagelet_page_rect().unwrap();
    assert_eq!(image_alpha(&h, page), Some(128));
}

#[test]
fn a_link_in_the_pagelet_moves_the_main_view() {
    let mut h = pagelet_linking(&[0], 0);
    let at = pagelet_pos(&h, 100.0, 96.0);
    hover_link(&mut h, at);
    h.click(at);
    h.frames(3, vec![]);
    assert_eq!(h.app.chosen, Some(5));
    assert_eq!(h.app.history.back_entries().len(), 1);
    assert!(h.app.pin_preview.is_some(), "the pagelet closed");
    assert_eq!(h.app.pin_preview.as_ref().unwrap().page, 0);
    // The main view is scrolled onto the target, not just marked.
    assert_eq!(h.centre().page, 5);
}

#[test]
fn a_link_in_the_pagelet_lights_up_on_hover() {
    let mut h = pagelet_linking(&[0], 0);
    let at = pagelet_pos(&h, 100.0, 96.0);
    hover_link(&mut h, at);
    // Past the window's own fade-in, which dims everything it paints.
    h.frames(10, vec![]);
    let outlines = link_outlines(&h);
    assert!(!outlines.is_empty(), "no outline under the pointer");
    // The pagelet's link, at the pagelet's scale.
    let page = h.app.pagelet_page_rect().unwrap();
    let scale = page.width() / 612.0;
    let wanted = Rect::from_min_size(
        page.min + vec2(72.0, 90.0) * scale,
        vec2(60.0, 12.0) * scale,
    );
    assert!(
        outlines
            .iter()
            .any(|r| (r.center() - wanted.center()).length() < 1.5),
        "{outlines:?} vs {wanted:?}"
    );
}

#[test]
fn a_web_link_in_the_pagelet_opens_it() {
    let mut h = pagelet_linking(&[0], 0);
    let at = pagelet_pos(&h, 100.0, 206.0);
    h.click(at);
    h.frames(2, vec![]);
    assert_eq!(h.opened, vec!["https://example.org/".to_owned()]);
}

#[test]
fn a_click_in_the_pagelet_outside_its_links_does_nothing() {
    let mut h = pagelet_linking(&[0], 0);
    // A point on the pagelet's page that is not one of its links: in a
    // bare part of the page, over the page drawn beneath the panel.
    let at = pagelet_pos(&h, 300.0, 700.0);
    h.frames(1, vec![Event::PointerMoved(at)]);
    h.frames(1, vec![]);
    // The pages beneath take no hover from the pointer over the panel.
    assert!(h.app.hovered_link.is_none(), "the view's link was hovered");
    assert!(!h.app.select.pages_hovered, "the pages were hovered");
    h.click(at);
    h.frames(2, vec![]);
    assert_eq!(h.app.chosen, None, "reached the view beneath");
    assert!(h.app.history.back_entries().is_empty());
}

#[test]
fn the_pins_keep_does_not_outlive_a_shorter_reload() {
    let engine = RecordingEngine::default();
    let mut h = with_sidebar(engine);
    h.app.pins = Pins::from_sorted([9]);
    click_tab(&mut h, SidebarTab::Pins);
    h.frames(3, vec![]);
    h.reload(Arc::new(SizedEngine::letter(3)), recompiled_key());
    h.frames(3, vec![]);
    let keep = h.app.sidebar_view.renderer_keep();
    assert!(keep.end <= 3, "{keep:?}");
}

#[test]
fn pins_off_the_thumbnails_window_are_rendered_and_kept() {
    let engine = RecordingEngine::default();
    let mut h = with_sidebar(engine.clone());
    h.app.pins = Pins::from_sorted([9]);
    click_tab(&mut h, SidebarTab::Pins);
    h.until(|h| h.app.sidebar_view.sharp_pages().contains(&9));
    assert!(h.app.sidebar_view.pinned_kept().contains(&9));
    assert!(engine.pages().contains(&9));
}

#[test]
fn the_close_chip_closes_the_pagelet() {
    let mut h = pinned_on(&[5]);
    open_pagelet(&mut h, 5);
    let rect = h.app.pin_preview.as_ref().unwrap().rect;
    let chip = egui::pos2(
        rect.max.x - PAGELET_PADDING - PAGELET_CLOSE / 2.0,
        rect.min.y + PAGELET_PADDING + PAGELET_CLOSE / 2.0,
    );
    h.click(chip);
    h.frames(2, vec![]);
    assert!(h.app.pin_preview.is_none(), "the chip did not close it");
}

/// The chip is the one control that closes the pagelet whatever the
/// sidebar shows, so Tab reaches it, and shows that it has: with a
/// ring, on a pagelet that is opaque as long as the chip has focus.
/// Closed with Enter, it leaves the arrow keys to the pages again.
#[test]
fn the_close_chip_reached_with_tab_is_ringed_and_closes_with_enter() {
    let mut h = pinned_on(&[5]);
    open_pagelet(&mut h, 5);
    let page = h.app.pagelet_page_rect().unwrap();
    let chip = Rect::from_min_size(
        pos2(page.max.x - PAGELET_CLOSE, page.min.y),
        Vec2::splat(PAGELET_CLOSE),
    );
    // Off the pagelet, which fades to half.
    let opacity = |h: &Harness| h.app.pin_preview.as_ref().unwrap().opacity;
    h.frames(60, vec![Event::PointerMoved(pos2(600.0, 990.0))]);
    assert!(opacity(&h) < 0.6);
    let ring = h.theme().palette(egui::Theme::Dark).focus_ring;
    let ringed = |h: &Harness| {
        h.shapes.iter().any(|clipped| {
            matches!(&clipped.shape, egui::Shape::Rect(r)
                if r.stroke == ring && r.rect == chip && clipped.clip_rect.contains_rect(chip))
        })
    };
    assert!(!ringed(&h), "a ring before it has focus");
    let focused = |h: &Harness| {
        let id = h.ctx.memory(|m| m.focused());
        id.and_then(|id| h.ctx.read_response(id)).map(|r| r.rect) == Some(chip)
    };
    for _ in 0..40 {
        if focused(&h) {
            break;
        }
        h.press(egui::Key::Tab, Modifiers::NONE);
    }
    assert!(focused(&h), "Tab never reached the chip");
    h.frames(1, vec![]);
    assert!(ringed(&h), "no ring on the focused chip");
    h.frames(2, vec![]);
    assert!(
        (0.55..0.95).contains(&opacity(&h)),
        "no easing: {}",
        opacity(&h)
    );
    assert_eq!(h.repaint_delay, Duration::ZERO, "nothing drives the fade");
    h.frames(60, vec![]);
    assert!(opacity(&h) > 0.99, "faded under the ring: {}", opacity(&h));

    // It fades again once the focus is elsewhere.
    h.press(egui::Key::Tab, Modifiers::NONE);
    assert!(!focused(&h), "Tab stayed on the chip");
    h.frames(60, vec![]);
    assert!(opacity(&h) < 0.6, "still opaque: {}", opacity(&h));
    h.press(egui::Key::Tab, Modifiers::SHIFT);
    h.frames(1, vec![]);
    assert!(ringed(&h), "Shift+Tab did not go back to the chip");

    h.press(egui::Key::Enter, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.pin_preview.is_none(), "Enter did not close it");
    let before = h.app.view.offset();
    h.press(egui::Key::ArrowDown, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_ne!(h.app.view.offset(), before, "the arrows don't scroll");
}

#[test]
fn a_pin_click_opens_no_pagelet() {
    let mut h = pinned_on(&[]);
    click_tab(&mut h, SidebarTab::Thumbnails);
    h.click(pin_rect(&h, 2).center());
    h.frames(40, vec![]);
    assert!(
        h.app.pins.contains(2, &h.app.locations),
        "the pin did not pin"
    );
    assert!(h.app.pin_preview.is_none(), "the pin opened the pagelet");
}

#[test]
fn there_is_one_pagelet_and_it_keeps_its_place() {
    let mut h = pinned_on(&[2, 5]);
    open_pagelet(&mut h, 2);
    let rect = h.app.pin_preview.as_ref().unwrap().rect;
    h.drag(rect.min + vec2(40.0, 40.0), vec2(60.0, 40.0));
    h.frames(2, vec![]);
    let mine = h.app.pin_preview.as_ref().unwrap().rect;
    assert_ne!(mine, rect, "the panel did not move");
    // Another pin swaps the page; the one pagelet keeps its place.
    open_pagelet(&mut h, 5);
    assert_eq!(h.app.pin_preview.as_ref().unwrap().rect, mine);
}

#[test]
fn a_first_pagelet_sits_in_the_documents_corner() {
    let mut h = pinned_on(&[2]);
    open_pagelet(&mut h, 2);
    h.frames(1, vec![]);
    let panel = h.app.pin_preview.as_ref().unwrap().rect;
    let view = h.app.last_scroll.unwrap().inner;
    assert!(
        (panel.min.x - view.min.x).abs() < 1.0,
        "{panel:?} vs {view:?}"
    );
    assert!(
        (panel.min.y - (view.min.y + PAGELET_PADDING)).abs() < 1.0,
        "{panel:?} vs {view:?}"
    );
}

#[test]
fn the_open_pagelet_is_saved_with_the_document() {
    let mut h = pinned_on(&[2]);
    open_pagelet(&mut h, 2);
    assert_eq!(
        h.app.doc_state().unwrap().pagelet.unwrap().page,
        Some(noido_core::Place::of_page(
            2,
            &noido_engine::LocationMap::identity()
        )),
        "an open pagelet is saved with its page"
    );
    let rect = h.app.pin_preview.as_ref().unwrap().rect;
    let chip = egui::pos2(
        rect.max.x - PAGELET_PADDING - PAGELET_CLOSE / 2.0,
        rect.min.y + PAGELET_PADDING + PAGELET_CLOSE / 2.0,
    );
    h.click(chip);
    h.frames(2, vec![]);
    assert_eq!(
        h.app.doc_state().unwrap().pagelet.unwrap().page,
        None,
        "a closed pagelet is saved shut"
    );
}

#[test]
fn an_open_pagelet_is_restored_with_the_document() {
    let dir = tempfile::TempDir::new().unwrap();
    let restored = DocState {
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
        sidebar: SidebarState::default(),
        history: History::default(),
        annotations: Vec::new(),
        pins: Pins::from_sorted([2]),
        pagelet: Some(noido_state::Pagelet {
            x: 300.0,
            y: 120.0,
            width: 360.0,
            page: Some(noido_core::Place::of_page(
                2,
                &noido_engine::LocationMap::identity(),
            )),
        }),
        anchor: None,
        transforms: noido_core::PageTransforms::default(),
    };
    let h = Harness::build(|app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(restored))
    });
    assert!(pagelet_on(&h, 2), "the pagelet did not reopen");
    let panel = h.app.pin_preview.as_ref().unwrap().rect;
    assert!((panel.min.x - 300.0).abs() < 1.0, "{panel:?}");
    assert!((panel.min.y - 120.0).abs() < 1.0, "{panel:?}");
    let page = h.app.pagelet_page_rect().unwrap();
    assert!((page.width() - 360.0).abs() < 1.0, "{page:?}");
}

/// [`keyed_flow_state`], with a pagelet open at character 230.
fn pagelet_at_230() -> DocState {
    let at = noido_engine::Location { part: 0, char: 230 };
    DocState {
        pagelet: Some(noido_state::Pagelet {
            x: 300.0,
            y: 120.0,
            width: 360.0,
            page: Some(noido_core::Place::Text(at)),
        }),
        ..keyed_flow_state()
    }
}

/// The document opened in a minimized window that was then closed.
#[test]
fn a_pagelet_whose_window_is_never_shown_is_saved_open() {
    let dir = tempfile::TempDir::new().unwrap();
    let state = pagelet_at_230();
    let h = Harness::build_unshown(
        Arc::new(KeyedFlowEngine {
            key: "paper-b",
            chars: 50,
        }),
        |app| {
            app.with_persistence(
                Store::at(dir.path()),
                test_slot(dir.path()),
                Some(state.clone()),
            )
        },
    );
    // Its own text, not the start of the page that is on.
    assert_eq!(h.app.doc_state().unwrap().pagelet, state.pagelet);
}

/// The file changes before the window first shows, into the same layout
/// and into another.
#[test]
fn a_reload_before_the_window_is_shown_keeps_the_pagelets_text() {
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
                Some(pagelet_at_230()),
            )
        });
        h.reload(Arc::new(KeyedFlowEngine { key, chars }), recompiled_key());
        h.frames(3, vec![]);
        assert_eq!(
            h.app.pin_preview.as_ref().map(|p| p.page),
            Some(page),
            "into {key}"
        );
    }
}

/// Its page has another shape in the new version.
#[test]
fn a_reload_reshapes_the_pagelet_with_its_page() {
    let letter = Size {
        width: 612.0,
        height: 792.0,
    };
    for size in [
        page_of(595.0, 842.0),
        page_of(1684.0, 1190.0),
        page_of(300.0, 900.0),
    ] {
        let mut h = Harness::build_with(Arc::new(SizedEngine(10, letter)), |app| app);
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        open_pagelet(&mut h, 2);
        let before = h.app.pagelet_page_rect().unwrap();
        h.reload(Arc::new(SizedEngine(10, size)), recompiled_key());
        h.frames(3, vec![]);
        assert!(pagelet_on(&h, 2));
        let page = h.app.pagelet_page_rect().unwrap();
        assert!(
            (page.width() / page.height() - size.width / size.height).abs() < 0.01,
            "{page:?} for {size:?}"
        );
        assert!(
            (page.min - before.min).length() < 1.0,
            "{page:?} {before:?}"
        );
        assert!((page.width() - before.width()).abs() < 1.0, "{page:?}");
        // No blank strip beside the page or below it.
        let panel = h.app.pin_preview.as_ref().unwrap().rect.size();
        let around = page.size() + Vec2::splat(2.0 * PAGELET_PADDING);
        assert!((panel - around).abs().max_elem() < 3.0, "{panel} {around}");
    }
}

#[test]
fn a_pagelet_saved_over_the_title_bar_is_restored_below_it() {
    let dir = tempfile::TempDir::new().unwrap();
    let restored = DocState {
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
        sidebar: SidebarState::default(),
        history: History::default(),
        annotations: Vec::new(),
        pins: Pins::from_sorted([2]),
        pagelet: Some(noido_state::Pagelet {
            x: 300.0,
            y: 0.0,
            width: 360.0,
            page: Some(noido_core::Place::of_page(
                2,
                &noido_engine::LocationMap::identity(),
            )),
        }),
        anchor: None,
        transforms: noido_core::PageTransforms::default(),
    };
    let h = Harness::build(|app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(restored))
    });
    assert!(pagelet_on(&h, 2), "the pagelet did not reopen");
    let panel = h.app.pin_preview.as_ref().unwrap().rect;
    let view = h.app.last_scroll.unwrap().inner;
    assert!(
        (panel.min.y - (view.min.y + PAGELET_PADDING)).abs() < 1.0,
        "{panel:?} vs {view:?}"
    );
}

#[test]
fn a_restored_pagelet_reopens_on_its_page_even_unpinned() {
    let dir = tempfile::TempDir::new().unwrap();
    let restored = DocState {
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
        sidebar: SidebarState::default(),
        history: History::default(),
        annotations: Vec::new(),
        pins: Pins::from_sorted([2]),
        pagelet: Some(noido_state::Pagelet {
            x: 300.0,
            y: 120.0,
            width: 360.0,
            page: Some(noido_core::Place::of_page(
                9,
                &noido_engine::LocationMap::identity(),
            )),
        }),
        anchor: None,
        transforms: noido_core::PageTransforms::default(),
    };
    let h = Harness::build(|app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(restored))
    });
    assert!(
        pagelet_on(&h, 9),
        "an unpinned page did not reopen: {:?}",
        h.app.pin_preview.as_ref().map(|p| p.page)
    );
}

#[test]
fn the_pagelets_place_is_restored_with_the_document() {
    let dir = tempfile::TempDir::new().unwrap();
    let restored = DocState {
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
        sidebar: SidebarState::default(),
        history: History::default(),
        annotations: Vec::new(),
        pins: Pins::from_sorted([2]),
        pagelet: Some(noido_state::Pagelet {
            x: 300.0,
            y: 120.0,
            width: 360.0,
            page: None,
        }),
        anchor: None,
        transforms: noido_core::PageTransforms::default(),
    };
    let mut h = Harness::build(|app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(restored))
    });
    h.app.sidebar.open = true;
    h.frames(2, vec![]);
    click_tab(&mut h, SidebarTab::Pins);
    open_pagelet(&mut h, 2);
    let panel = h.app.pin_preview.as_ref().unwrap().rect;
    assert!((panel.min.x - 300.0).abs() < 1.0, "{panel:?}");
    assert!((panel.min.y - 120.0).abs() < 1.0, "{panel:?}");
    let page = h.app.pagelet_page_rect().unwrap();
    assert!((page.width() - 360.0).abs() < 1.0, "{page:?}");
}

/// The pagelet's resize grip's centre.
fn grip_centre(h: &Harness) -> egui::Pos2 {
    h.app.pagelet_page_rect().unwrap().max - Vec2::splat(PAGELET_GRIP / 2.0)
}

#[test]
fn resizing_the_pagelet_keeps_the_pages_aspect() {
    let mut h = pinned_on(&[0]);
    open_pagelet(&mut h, 0);
    let before = h.app.pagelet_page_rect().unwrap();
    let panel = h.app.pin_preview.as_ref().unwrap().rect;
    h.drag(grip_centre(&h), vec2(80.0, 20.0));
    h.frames(3, vec![]);
    let after = h.app.pagelet_page_rect().unwrap();
    eprintln!(
        "before={before:?} after={after:?} panel={:?}",
        h.app.pin_preview.as_ref().unwrap().rect
    );
    assert!(
        after.width() > before.width() + 10.0,
        "{before:?} -> {after:?}"
    );
    assert!(
        (after.width() / after.height() - 612.0 / 792.0).abs() < 0.01,
        "{after:?}"
    );
    let moved = h.app.pin_preview.as_ref().unwrap().rect;
    assert!(
        (moved.min - panel.min).length() < 1.0,
        "it moved: {panel:?} -> {moved:?}"
    );
}

/// The pagelet's resize handles take drags, not focus: they are
/// invisible, and a focused one would take the arrow keys from
/// scrolling.
#[test]
fn tab_never_focuses_a_pagelet_resize_handle() {
    let mut h = pinned_on(&[0]);
    open_pagelet(&mut h, 0);
    let handles: Vec<Rect> = resize_handles(h.app.pagelet_page_rect().unwrap())
        .into_iter()
        .map(|(_, hit, _)| hit)
        .collect();
    for _ in 0..40 {
        h.press(egui::Key::Tab, Modifiers::NONE);
        let focused = h.ctx.memory(|m| m.focused());
        if let Some(response) = focused.and_then(|id| h.ctx.read_response(id)) {
            assert!(
                !handles.contains(&response.rect),
                "a resize handle took focus: {:?}",
                response.rect
            );
        }
    }
}

/// Opens the pagelet on page 0 and returns its page rect.
fn pagelet_page(h: &mut Harness) -> Rect {
    open_pagelet(h, 0);
    h.app.pagelet_page_rect().unwrap()
}

/// Opens the pagelet on page 0, moves it down to leave room above,
/// and returns its page rect.
fn lowered_pagelet_page(h: &mut Harness) -> Rect {
    let page = pagelet_page(h);
    h.drag(page.center(), vec2(0.0, 100.0));
    h.frames(2, vec![]);
    let lowered = h.app.pagelet_page_rect().unwrap();
    assert!(lowered.min.y > page.min.y + 50.0, "{page:?} -> {lowered:?}");
    lowered
}

#[test]
fn resizing_from_the_left_edge_keeps_the_right_edge() {
    let mut h = pinned_on(&[0]);
    let before = pagelet_page(&mut h);
    let at = egui::pos2(before.min.x + 3.0, before.center().y);
    h.drag(at, vec2(-40.0, 0.0));
    h.frames(3, vec![]);
    let after = h.app.pagelet_page_rect().unwrap();
    assert!(
        (after.max.x - before.max.x).abs() < 1.0,
        "{before:?} -> {after:?}"
    );
    assert!(after.width() > before.width() + 20.0, "{after:?}");
    assert!((after.width() / after.height() - 612.0 / 792.0).abs() < 0.01);
}

#[test]
fn resizing_from_the_right_edge_keeps_the_left_edge() {
    let mut h = pinned_on(&[0]);
    let before = pagelet_page(&mut h);
    let at = egui::pos2(before.max.x - 3.0, before.center().y);
    h.drag(at, vec2(40.0, 0.0));
    h.frames(3, vec![]);
    let after = h.app.pagelet_page_rect().unwrap();
    assert!(
        (after.min.x - before.min.x).abs() < 1.0,
        "{before:?} -> {after:?}"
    );
    assert!(after.width() > before.width() + 20.0, "{after:?}");
}

#[test]
fn resizing_from_the_top_edge_keeps_the_bottom() {
    let mut h = pinned_on(&[0]);
    let before = lowered_pagelet_page(&mut h);
    let at = egui::pos2(before.center().x, before.min.y + 3.0);
    h.drag(at, vec2(0.0, -20.0));
    h.frames(3, vec![]);
    let after = h.app.pagelet_page_rect().unwrap();
    assert!(
        (after.max.y - before.max.y).abs() < 1.0,
        "{before:?} -> {after:?}"
    );
    assert!(after.height() > before.height() + 15.0, "{after:?}");
}

#[test]
fn resizing_from_the_bottom_edge_keeps_the_top() {
    let mut h = pinned_on(&[0]);
    let before = pagelet_page(&mut h);
    let at = egui::pos2(before.center().x, before.max.y - 3.0);
    h.drag(at, vec2(0.0, 30.0));
    h.frames(3, vec![]);
    let after = h.app.pagelet_page_rect().unwrap();
    assert!(
        (after.min.y - before.min.y).abs() < 1.0,
        "{before:?} -> {after:?}"
    );
    assert!(after.height() > before.height() + 20.0, "{after:?}");
}

#[test]
fn a_pagelet_over_the_sidebar_keeps_its_x() {
    let mut h = pinned_on(&[2]);
    open_pagelet(&mut h, 2);
    let rect = h.app.pin_preview.as_ref().unwrap().rect;
    // Move it left, over the sidebar.
    h.drag(rect.center(), vec2(-200.0, 0.0));
    h.frames(2, vec![]);
    let moved = h.app.pin_preview.as_ref().unwrap().rect;
    let view = h.app.last_scroll.unwrap().inner;
    assert!(
        moved.min.x < view.min.x,
        "not over the sidebar: {moved:?} vs {view:?}"
    );
    // Close it, then open it again as a click would.
    h.app.close_pagelet();
    h.frames(1, vec![]);
    let ctx = h.ctx.clone();
    h.app.open_pagelet(&ctx, 2);
    h.frames(1, vec![]);
    assert!(
        (h.app.pin_preview.as_ref().unwrap().rect.min.x - moved.min.x).abs() < 1.0,
        "moved when reopened"
    );
}

#[test]
fn the_pagelet_stays_opaque_while_a_handle_is_dragged() {
    let mut h = pinned_on(&[0]);
    let _ = pagelet_page(&mut h);
    h.until(|h| h.app.textures.contains_key(&0));
    h.frames(20, vec![]);
    let page = h.app.pagelet_page_rect().unwrap();
    let corner = page.max - Vec2::splat(2.0);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frames(1, vec![Event::PointerMoved(corner)]);
    h.frames(1, vec![button(corner, true)]);
    // Far past the window: the panel stops at its edge, the pointer
    // does not.
    let out = egui::pos2(1200.0, 1200.0);
    h.frames(1, vec![Event::PointerMoved(out)]);
    h.frames(20, vec![]);
    let panel = h.app.pin_preview.as_ref().unwrap().rect;
    assert!(!panel.contains(out), "{out:?} in {panel:?}");
    assert_eq!(
        image_alpha(&h, h.app.pagelet_page_rect().unwrap()),
        Some(255),
        "translucent while the border is dragged"
    );
    h.frames(1, vec![button(out, false)]);
    h.frames(20, vec![]);
    assert_eq!(
        image_alpha(&h, h.app.pagelet_page_rect().unwrap()),
        Some(128),
        "still opaque after the drag"
    );
}

#[test]
fn resizing_stops_at_the_shortest_pagelet() {
    let mut h = pinned_on(&[0]);
    open_pagelet(&mut h, 0);
    h.drag(grip_centre(&h), vec2(-2000.0, -2000.0));
    h.frames(3, vec![]);
    let once = h.app.pagelet_page_rect().unwrap();
    h.drag(grip_centre(&h), vec2(-2000.0, -2000.0));
    h.frames(3, vec![]);
    let twice = h.app.pagelet_page_rect().unwrap();
    assert!(
        (twice.width() - once.width()).abs() < 0.5,
        "{once:?} -> {twice:?}"
    );
    assert!((twice.width() / twice.height() - 612.0 / 792.0).abs() < 0.01);
}

#[test]
fn dragging_the_pagelet_up_stops_below_the_title_bar() {
    let mut h = pinned_on(&[2]);
    open_pagelet(&mut h, 2);
    let rect = h.app.pin_preview.as_ref().unwrap().rect;
    h.drag(rect.center(), vec2(0.0, -400.0));
    h.frames(2, vec![]);
    let moved = h.app.pin_preview.as_ref().unwrap().rect;
    let view = h.app.last_scroll.unwrap().inner;
    assert!(
        (moved.min.y - (view.min.y + PAGELET_PADDING)).abs() < 1.0,
        "{moved:?} vs {view:?}"
    );
}

#[test]
fn resizing_the_pagelet_up_stops_below_the_title_bar() {
    let mut h = pinned_on(&[0]);
    let before = lowered_pagelet_page(&mut h);
    let at = egui::pos2(before.center().x, before.min.y + 3.0);
    h.drag(at, vec2(0.0, -400.0));
    h.frames(3, vec![]);
    let panel = h.app.pin_preview.as_ref().unwrap().rect;
    let view = h.app.last_scroll.unwrap().inner;
    assert!(
        (panel.min.y - (view.min.y + PAGELET_PADDING)).abs() < 1.0,
        "{panel:?} vs {view:?}"
    );
    // It grew up to the limit; the bottom stayed.
    let after = h.app.pagelet_page_rect().unwrap();
    assert!(
        (after.max.y - before.max.y).abs() < 1.0,
        "{before:?} -> {after:?}"
    );
}

#[test]
fn with_the_sidebar_shut_the_pagelet_keeps_a_gap_from_the_window() {
    let mut h = pinned_on(&[2]);
    open_pagelet(&mut h, 2);
    h.app.sidebar.open = false;
    h.frames(2, vec![]);
    let rect = h.app.pin_preview.as_ref().unwrap().rect;
    h.drag(rect.center(), vec2(-2000.0, -2000.0));
    h.frames(2, vec![]);
    let moved = h.app.pin_preview.as_ref().unwrap().rect;
    let view = h.app.last_scroll.unwrap().inner;
    let content = h.ctx.content_rect();
    assert!(
        (moved.min.x - (content.min.x + PAGELET_PADDING)).abs() < 1.0,
        "{moved:?} vs {content:?}"
    );
    assert!(
        (moved.min.y - (view.min.y + PAGELET_PADDING)).abs() < 1.0,
        "{moved:?} vs {view:?}"
    );
}

#[test]
fn closing_and_reopening_keeps_the_pagelets_rect() {
    let mut h = pinned_on(&[2, 5]);
    open_pagelet(&mut h, 2);
    let first = h.app.pin_preview.as_ref().unwrap().rect;
    let chip = egui::pos2(
        first.max.x - PAGELET_PADDING - PAGELET_CLOSE / 2.0,
        first.min.y + PAGELET_PADDING + PAGELET_CLOSE / 2.0,
    );
    h.click(chip);
    h.frames(2, vec![]);
    open_pagelet(&mut h, 2);
    assert_eq!(h.app.pin_preview.as_ref().unwrap().rect, first);
}

#[test]
fn unpinning_the_previewed_page_closes_the_pagelet() {
    let mut h = pinned_on(&[2]);
    open_pagelet(&mut h, 2);
    click_tab(&mut h, SidebarTab::Thumbnails);
    h.click(pin_rect(&h, 2).center());
    h.frames(2, vec![]);
    assert!(!h.app.pins.contains(2, &h.app.locations));
    assert!(h.app.pin_preview.is_none());
}

/// A version cut short takes no pins with it: they are out of sight
/// and back with the pages, whatever was pinned in between.
#[test]
fn pins_past_the_end_are_hidden_and_come_back_with_the_pages() {
    let mut h = pinned_on(&[1, 5, 9]);
    open_pagelet(&mut h, 9);
    h.reload(Arc::new(SizedEngine::letter(3)), recompiled_key());
    h.frames(2, vec![]);
    assert_eq!(pinned_pages(&h), [1]);
    assert_eq!(drawn_pages(&h), [1]);
    assert!(h.app.pin_preview.is_none(), "its page is gone");
    // The last one there is unpinned, and the tab is empty.
    h.click(pin_rect(&h, 1).center());
    h.frames(2, vec![]);
    assert!(drawn_pages(&h).is_empty(), "{:?}", drawn_pages(&h));
    let none = "No pins yet. Pin pages from the Pages tab.";
    assert!(h.texts().iter().any(|t| t == none));
    click_tab(&mut h, SidebarTab::Thumbnails);
    h.click(pin_rect(&h, 2).center());
    h.frames(2, vec![]);
    click_tab(&mut h, SidebarTab::Pins);
    assert_eq!(drawn_pages(&h), [2]);
    h.reload(Arc::new(SizedEngine::letter(10)), test_key());
    h.frames(2, vec![]);
    assert_eq!(pinned_pages(&h), [2, 5, 9]);
    assert_eq!(drawn_pages(&h), [2, 5, 9]);
    assert!(h.app.pin_preview.is_none(), "it opened by itself");
}

/// Closed while it is short, opened short again and pinned some more,
/// the document still has every pin when it is whole.
#[test]
fn pins_past_the_end_are_saved() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h = opened_from(&store, test_key(), 10);
    h.app.pins = Pins::from_sorted([1, 9]);
    h.reload(Arc::new(SizedEngine::letter(3)), recompiled_key());
    h.app.save_now();
    let mut h = opened_from(&store, recompiled_key(), 3);
    assert_eq!(pinned_pages(&h), [1]);
    assert!(h.app.pins.toggle(2, &h.app.locations));
    h.app.save_now();
    // An older entry goes when there are many, but not one with pins,
    // also when only those past the end are left.
    assert!(!h.app.pins.toggle(1, &h.app.locations));
    assert!(!h.app.pins.toggle(2, &h.app.locations));
    h.app.save_now();
    store.prune(0);
    // Whole again: found by its path, as it is when a build is done.
    let h = opened_from(&store, test_key(), 10);
    assert_eq!(pinned_pages(&h), [9]);
}

/// In text that reflows a pin is on a character: it is out of sight
/// while the text is gone.
#[test]
fn a_pin_in_text_that_reflows_comes_back_with_its_text() {
    let at = |char| noido_core::Place::Text(noido_engine::Location { part: 0, char });
    let mut h = Harness::build_with(
        Arc::new(KeyedFlowEngine {
            key: "a",
            chars: 100,
        }),
        |app| app,
    );
    h.app.pins = Pins::from_places([at(250), at(700)]);
    assert_eq!(pinned_pages(&h), [2, 7]);
    // Ten pages of 50 characters: the text ends at 500.
    h.reload(
        Arc::new(KeyedFlowEngine {
            key: "a",
            chars: 50,
        }),
        recompiled_key(),
    );
    assert_eq!(pinned_pages(&h), [5]);
    h.reload(
        Arc::new(KeyedFlowEngine {
            key: "a",
            chars: 200,
        }),
        test_key(),
    );
    assert_eq!(pinned_pages(&h), [1, 3]);
}
