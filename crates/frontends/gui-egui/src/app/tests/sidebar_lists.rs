use super::*;

#[test]
fn sidebar_shows_a_thumbnail_per_visible_page() {
    let h = with_sidebar(RecordingEngine::default());
    let drawn = h.app.sidebar_view.drawn();
    assert!(drawn.len() >= 2, "{drawn:?}");
    let pages = drawn_pages(&h);
    assert_eq!(pages, (0..pages.len()).collect::<Vec<_>>());
    let width = h.app.sidebar_view.thumb_width();
    assert!(
        (width - (h.app.sidebar.width - 2.0 * noido_core::COLUMN_MARGIN)).abs() < 2.0,
        "{width} in a sidebar {} wide",
        h.app.sidebar.width
    );
    for (_, rect) in drawn {
        assert!((rect.width() - width).abs() < 0.5, "{rect:?}");
        assert!((rect.height() / rect.width() - 792.0 / 612.0).abs() < 0.01);
        assert!(rect.max.x <= h.app.sidebar.width);
    }
}

#[test]
fn sidebar_shows_pages_not_spreads_in_dual_mode() {
    let mut h = with_sidebar(RecordingEngine::default());
    let sizes = |h: &Harness| -> Vec<Vec2> {
        h.app
            .sidebar_view
            .drawn()
            .iter()
            .map(|(_, r)| r.size())
            .collect()
    };
    let before = sizes(&h);
    h.press(egui::Key::D, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.view.dual());
    // The sidebar may have scrolled to the new centre page.
    let pages = drawn_pages(&h);
    assert!(pages.windows(2).all(|w| w[1] == w[0] + 1), "{pages:?}");
    assert!(
        sizes(&h)
            .iter()
            .all(|size| (*size - before[0]).length() < 0.01),
        "{:?} vs {before:?}",
        sizes(&h)
    );
}

/// The pages drawn last frame and the sidebar's margin around them, of
/// the 10 pages.
fn drawn_with_margin(h: &Harness) -> std::collections::BTreeSet<usize> {
    let drawn = drawn_pages(h);
    let (first, last) = (drawn[0], *drawn.last().unwrap());
    (first.saturating_sub(2)..(last + 3).min(10)).collect()
}

#[test]
fn sidebar_requests_visible_pages_and_a_margin_at_its_width() {
    let engine = RecordingEngine::default();
    let mut h = with_sidebar(engine.clone());
    let wanted = drawn_with_margin(&h);
    assert!(wanted.len() > drawn_pages(&h).len(), "{wanted:?}");
    h.until(|_| engine.pages() == wanted);
    assert_eq!(engine.pages(), wanted);
    let scale = h.app.sidebar_view.thumb_width() / 612.0;
    for (page, recorded) in engine.recorded() {
        assert!(
            (recorded / scale - 1.0).abs() < 0.01,
            "page {page}: {recorded} vs {scale}"
        );
    }
}

#[test]
fn widening_sidebar_requests_larger_scale() {
    let engine = RecordingEngine::default();
    let mut h = with_sidebar(engine.clone());
    h.until(|_| !engine.recorded().is_empty());
    let (width, scale) = (h.app.sidebar.width, engine.recorded()[0].1);
    h.drag(pos2(width - 1.0, 500.0), vec2(100.0, 0.0));
    h.frames(2, vec![]);
    assert!(
        h.app.sidebar.width > width + 50.0,
        "{}",
        h.app.sidebar.width
    );
    h.until(|_| engine.recorded().iter().any(|&(_, s)| s > scale * 1.2));
    assert!(engine.recorded().iter().any(|&(_, s)| s > scale * 1.2));
}

#[test]
fn sidebar_rerequests_on_pixels_per_point_change() {
    let engine = RecordingEngine::default();
    let mut h = with_sidebar(engine.clone());
    h.until(|_| !engine.recorded().is_empty());
    h.ctx.set_pixels_per_point(2.0);
    h.frames(2, vec![]);
    // The window is narrower in points now, so the sidebar may be too.
    let scale = h.app.sidebar_view.thumb_width() * 2.0 / 612.0;
    let sharp = |s: f32| (s / scale - 1.0).abs() < 0.01;
    h.until(|_| engine.recorded().iter().any(|&(_, s)| sharp(s)));
    assert!(
        engine.recorded().iter().any(|&(_, s)| sharp(s)),
        "{:?} vs {scale}",
        engine.recorded()
    );
}

#[test]
fn sidebar_drops_sharp_images_scrolled_out() {
    let engine = RecordingEngine::default();
    let mut h = with_sidebar(engine.clone());
    h.until(|h| h.app.sidebar_view.sharp_pages().contains(&0));
    wheel_sidebar(&mut h, -10_000.0);
    let drawn = drawn_pages(&h);
    assert!(drawn.contains(&9), "{drawn:?}");
    let kept = drawn_with_margin(&h);
    let sharp = h.app.sidebar_view.sharp_pages();
    assert!(!sharp.contains(&0), "{sharp:?}");
    assert!(sharp.iter().all(|page| kept.contains(page)), "{sharp:?}");
}

/// Presses `key` `times` times, each once the sidebar's renders have
/// come in; the current page's thumbnail is drawn at once, and sharp.
fn page_with_sidebar(h: &mut Harness, key: egui::Key, times: usize) {
    h.frames(1, vec![Event::PointerMoved(pos2(600.0, 500.0))]);
    let settled = |h: &Harness| {
        let sharp = h.app.sidebar_view.sharp_pages();
        drawn_with_margin(h).iter().all(|page| sharp.contains(page))
    };
    for _ in 0..times {
        h.until(settled);
        assert!(
            settled(h),
            "drawn {:?}, sharp {:?}",
            drawn_pages(h),
            h.app.sidebar_view.sharp_pages()
        );
        h.press(key, Modifiers::NONE);
        let current = h.app.current_page().unwrap();
        let sharp = h.app.sidebar_view.sharp_pages();
        assert!(
            drawn_pages(h).contains(&current) && sharp.contains(&current),
            "page {current} drawn {:?}, sharp {sharp:?}",
            drawn_pages(h)
        );
    }
}

#[test]
fn sidebar_thumbnails_are_sharp_when_paging_into_view() {
    let mut h = with_sidebar(RecordingEngine::default());
    page_with_sidebar(&mut h, egui::Key::PageDown, 9);
    assert_eq!(h.app.current_page(), Some(9));
    page_with_sidebar(&mut h, egui::Key::PageUp, 9);
    assert_eq!(h.app.current_page(), Some(0));
}

#[test]
fn sidebar_thumbnails_are_sharp_when_paging_into_view_in_dual_mode() {
    let mut h = with_sidebar(RecordingEngine::default());
    // Paged: a PageDown is a spread. In this small window a continuous
    // one scrolls past several, beyond any margin.
    h.press(egui::Key::C, Modifiers::NONE);
    h.press(egui::Key::D, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.view.dual());
    page_with_sidebar(&mut h, egui::Key::PageDown, 5);
    assert_eq!(
        h.app.view.layout().spread_of(9),
        h.app.view.current_spread().unwrap()
    );
    page_with_sidebar(&mut h, egui::Key::PageUp, 5);
    assert_eq!(h.app.view.current_spread(), Some(0));
}

/// A margin page's render arrives out of view: when it comes into view
/// it is already there, with nothing to fade from.
#[test]
fn sidebar_margin_render_does_not_fade() {
    let mut h = Harness::build(|app| {
        let thumbnailer = Thumbnailer::start(
            Arc::new(UnopenableEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        let sidebar = Renderer::start_background(
            Arc::new(BlankEngine),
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
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    let margin = *drawn_pages(&h).last().unwrap() + 1;
    h.until(|h| h.app.sidebar_view.sharp_pages().contains(&margin));
    assert!(h.app.sidebar_view.sharp_pages().contains(&margin));
    assert!(!h.app.sidebar_view.fading(margin));
}

#[test]
fn closing_sidebar_drops_sharp_images() {
    let mut h = with_sidebar(RecordingEngine::default());
    h.until(|h| !h.app.sidebar_view.sharp_pages().is_empty());
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(5, vec![]);
    assert!(h.app.sidebar_view.sharp_pages().is_empty());
    assert!(h.app.sidebar_view.drawn().is_empty());
}

#[test]
fn sharp_thumbnails_survive_other_tabs() {
    for away in [SidebarTab::Outline, SidebarTab::Results] {
        let mut h = with_sidebar(RecordingEngine::default());
        let sharp = sharp_settled(&mut h);
        let asked = h.app.sidebar_view.renders_asked();
        click_tab(&mut h, away);
        h.frames(5, vec![]);
        assert_eq!(h.app.sidebar_view.sharp_pages(), sharp, "{away:?}");
        click_tab(&mut h, SidebarTab::Thumbnails);
        // At once: sharp, and not asked for again.
        assert_eq!(h.app.sidebar_view.sharp_pages(), sharp, "{away:?}");
        assert!(!h.app.sidebar_view.drawn().is_empty());
        h.frames(5, vec![]);
        assert_eq!(h.app.sidebar_view.renders_asked(), asked, "{away:?}");
    }
}

#[test]
fn no_new_sharp_renders_off_the_thumbnails_tab() {
    let mut h = with_sidebar(RecordingEngine::default());
    let sharp = sharp_settled(&mut h);
    let asked = h.app.sidebar_view.renders_asked();
    click_tab(&mut h, SidebarTab::Outline);
    go_to(&mut h, 9);
    h.frames(10, vec![]);
    assert_eq!(h.app.sidebar_view.renders_asked(), asked);
    assert_eq!(h.app.sidebar_view.sharp_pages(), sharp);
}

/// The thumbnails follow the page again on coming back, shedding the
/// images out of range.
#[test]
fn thumbnails_follow_and_shed_on_coming_back_from_far() {
    let engine = RecordingEngine::default();
    let mut h = with_sidebar(engine.clone());
    let sharp = sharp_settled(&mut h);
    assert!(sharp.contains(&0), "{sharp:?}");
    click_tab(&mut h, SidebarTab::Outline);
    go_to(&mut h, 9);
    h.frames(3, vec![]);
    // Still there off the tab, so shedding them is something.
    assert!(h.app.sidebar_view.sharp_pages().contains(&0));
    click_tab(&mut h, SidebarTab::Thumbnails);
    let drawn = drawn_pages(&h);
    assert!(drawn.contains(&9), "{drawn:?}");
    let kept = drawn_with_margin(&h);
    let now = h.app.sidebar_view.sharp_pages();
    assert!(!now.contains(&0), "{now:?}");
    assert!(now.iter().all(|page| kept.contains(page)), "{now:?}");
    h.until(|h| h.app.sidebar_view.sharp_pages().contains(&9));
    assert!(h.app.sidebar_view.sharp_pages().contains(&9));
}

/// Closing the sidebar from another tab frees the sharp images and the
/// renderer's keep range, though the thumbnails count as not shown.
#[test]
fn closing_from_other_tabs_frees_sharp_images() {
    for away in [SidebarTab::Outline, SidebarTab::Results] {
        let mut h = with_sidebar(RecordingEngine::default());
        sharp_settled(&mut h);
        click_tab(&mut h, away);
        h.frames(3, vec![]);
        assert!(!h.app.sidebar_view.sharp_pages().is_empty(), "{away:?}");
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(5, vec![]);
        assert!(!h.app.sidebar.open);
        assert!(h.app.sidebar_view.sharp_pages().is_empty(), "{away:?}");
        assert_eq!(h.app.sidebar_view.kept_pages(), 0..0, "{away:?}");
        assert_eq!(h.app.sidebar_view.renderer_keep(), 0..0, "{away:?}");
        // Opened again, and back on the thumbnails, they are asked
        // for afresh.
        h.press(egui::Key::F9, Modifiers::NONE);
        click_tab(&mut h, SidebarTab::Thumbnails);
        h.until(|h| !h.app.sidebar_view.sharp_pages().is_empty());
        assert!(!h.app.sidebar_view.sharp_pages().is_empty(), "{away:?}");
    }
}

/// How many renders were begun, and how many can be taken in.
struct Renders {
    begun: Arc<AtomicUsize>,
    done: Arc<AtomicUsize>,
}

/// A sidebar over low-res thumbnails whose sharp renders wait for the
/// returned gate to drop, and how far those renders are.
fn gated_over_lowres() -> (std::sync::mpsc::Sender<()>, Renders, Harness) {
    let (gate, engine) = GatedEngine::new();
    let renders = Renders {
        begun: engine.begun.clone(),
        done: Arc::default(),
    };
    let done = renders.done.clone();
    let mut h = Harness::build(|app| {
        let thumbnailer = Thumbnailer::start(
            Arc::new(UnopenableEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        let sidebar = Renderer::start_background(
            Arc::new(engine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(move || {
                done.fetch_add(1, Ordering::SeqCst);
            }),
        );
        app.with_thumbnails(thumbnailer)
            .with_sidebar_renderer(sidebar)
    });
    let lowres = blank_texture(&h.ctx, "lowres");
    let textures = &mut h.app.thumbnails.as_mut().unwrap().textures;
    for page in 0..10 {
        textures.insert(page, lowres.clone());
    }
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    (gate, renders, h)
}

/// Renders landing while another tab shows are simply there on coming
/// back: no fade from the low-res thumbnail, which is not drawn.
#[test]
fn renders_landing_off_the_tab_show_without_a_fade() {
    let (gate, _, mut h) = gated_over_lowres();
    let kept: Vec<usize> = h.app.sidebar_view.kept_pages().collect();
    assert!(!kept.is_empty());
    assert!(h.app.sidebar_view.sharp_pages().is_empty());
    click_tab(&mut h, SidebarTab::Outline);
    drop(gate);
    // A fade is short: looked for on every frame they land in.
    let faded = std::cell::Cell::new(false);
    h.until(|h| {
        let fading = kept.iter().any(|&page| h.app.sidebar_view.fading(page));
        faded.set(faded.get() || fading);
        h.app.sidebar_view.sharp_pages() == kept
    });
    assert_eq!(h.app.sidebar_view.sharp_pages(), kept);
    assert!(!faded.get(), "faded in off the tab");
    click_tab(&mut h, SidebarTab::Thumbnails);
    assert!(kept.iter().all(|&page| !h.app.sidebar_view.fading(page)));
    let (_, first) = h.app.sidebar_view.drawn()[0];
    let drawn = drawn_textures(&h, Some(first));
    assert_eq!(drawn.len(), 1, "{drawn:?}");
}

/// Closed from another tab before any render landed, the sidebar still
/// lets go of the pages asked for: none lands while it is closed.
#[test]
fn closing_with_renders_in_flight_lets_them_go() {
    let (gate, renders, mut h) = gated_over_lowres();
    h.until(|_| renders.begun.load(Ordering::SeqCst) >= 1);
    click_tab(&mut h, SidebarTab::Results);
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(3, vec![]);
    assert_eq!(h.app.sidebar_view.kept_pages(), 0..0);
    assert_eq!(h.app.sidebar_view.renderer_keep(), 0..0);
    drop(gate);
    h.until(|_| renders.done.load(Ordering::SeqCst) >= 1);
    h.frames(3, vec![]);
    assert!(h.app.sidebar_view.sharp_pages().is_empty());
}

/// Scrolled away by the reader, the thumbnails follow the current page
/// again on coming back from another tab.
#[test]
fn thumbnails_follow_on_coming_back_after_scrolling_away() {
    let mut h = with_sidebar(RecordingEngine::default());
    sharp_settled(&mut h);
    wheel_sidebar(&mut h, -10_000.0);
    assert!(!drawn_pages(&h).contains(&0));
    click_tab(&mut h, SidebarTab::Outline);
    click_tab(&mut h, SidebarTab::Thumbnails);
    let drawn = drawn_pages(&h);
    assert!(drawn.contains(&0), "{drawn:?}");
}

/// The same on closing and reopening the sidebar.
#[test]
fn thumbnails_follow_on_reopening_after_scrolling_away() {
    let mut h = with_sidebar(RecordingEngine::default());
    sharp_settled(&mut h);
    wheel_sidebar(&mut h, -10_000.0);
    assert!(!drawn_pages(&h).contains(&0));
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    let drawn = drawn_pages(&h);
    assert!(drawn.contains(&0), "{drawn:?}");
}

#[test]
fn sidebar_draws_lowres_without_sharp() {
    let mut h = Harness::build(|app| {
        // Fails to open: no low-res thumbnails arrive to replace ours.
        let thumbnailer = Thumbnailer::start(
            Arc::new(UnopenableEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        app.with_thumbnails(thumbnailer)
    });
    let lowres = blank_texture(&h.ctx, "lowres");
    h.app
        .thumbnails
        .as_mut()
        .unwrap()
        .textures
        .insert(0, lowres.clone());
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    let (_, first) = h.app.sidebar_view.drawn()[0];
    let shown = h.shapes.iter().any(|clipped| match &clipped.shape {
        egui::Shape::Mesh(mesh) => {
            mesh.texture_id == lowres.texture.id()
                && first.contains(clipped.shape.visual_bounding_rect().center())
        }
        _ => false,
    });
    assert!(shown);
}

#[test]
fn sidebar_render_fades_in_over_lowres() {
    let (gate, gated) = GatedEngine::new();
    let gated = Arc::new(gated);
    let mut h = Harness::build(|app| {
        let thumbnailer = Thumbnailer::start(
            Arc::new(UnopenableEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        let sidebar = Renderer::start_background(
            gated,
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        app.with_thumbnails(thumbnailer)
            .with_sidebar_renderer(sidebar)
    });
    let lowres = blank_texture(&h.ctx, "lowres");
    h.app
        .thumbnails
        .as_mut()
        .unwrap()
        .textures
        .insert(0, lowres.clone());
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    let (_, first) = h.app.sidebar_view.drawn()[0];
    assert_eq!(drawn_textures(&h, Some(first)), [lowres.texture.id()]);
    drop(gate);
    h.until(|h| h.app.sidebar_view.sharp_pages().contains(&0));
    h.frames(1, vec![]);
    let drawn = drawn_textures(&h, Some(first));
    assert_eq!(drawn.len(), 2, "{drawn:?}");
    assert_eq!(drawn[0], lowres.texture.id(), "lowres under the render");
    assert!(
        h.repaint_delay < Duration::from_millis(20),
        "no repaint while fading"
    );
    h.frames(FADE_FRAMES, vec![]);
    let drawn = drawn_textures(&h, Some(first));
    assert_eq!(drawn.len(), 1, "{drawn:?}");
    assert_ne!(drawn[0], lowres.texture.id());
}

#[test]
fn sidebar_render_before_lowres_does_not_fade() {
    let mut h = Harness::build(|app| {
        let thumbnailer = Thumbnailer::start(
            Arc::new(UnopenableEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        let sidebar = Renderer::start_background(
            Arc::new(BlankEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        app.with_thumbnails(thumbnailer)
            .with_sidebar_renderer(sidebar)
    });
    h.press(egui::Key::F9, Modifiers::NONE);
    h.until(|h| h.app.sidebar_view.sharp_pages().contains(&0));
    let lowres = blank_texture(&h.ctx, "lowres");
    h.app
        .thumbnails
        .as_mut()
        .unwrap()
        .textures
        .insert(0, lowres.clone());
    h.frames(1, vec![]);
    let (_, first) = h.app.sidebar_view.drawn()[0];
    let drawn = drawn_textures(&h, Some(first));
    assert_eq!(drawn.len(), 1, "{drawn:?}");
    assert_ne!(drawn[0], lowres.texture.id());
}

/// Clicks the thumbnail of `page`, which must be in view.
#[test]
fn sidebar_uses_the_sidebar_fill_and_selection() {
    let mut h = Harness::new();
    h.app.sidebar.open = true;
    h.frames(2, vec![]);
    let palette = h.theme().palette(egui::Theme::Dark);
    assert!(!filled_with(&h, palette.sidebar).is_empty());
    assert!(!filled_with(&h, palette.sidebar_selection).is_empty());
}

#[test]
fn click_on_thumbnail_goes_to_page() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    click_thumbnail(&mut h, 2);
    let rect = h.app.view.layout().page_rect(2).unwrap();
    assert!((h.app.view.offset().1 - (rect.y - noido_core::MARGIN)).abs() < 1.0);
    assert_eq!(h.app.view.mode(), noido_core::ZoomMode::FitWidth);
    assert_eq!(h.app.current_page(), Some(2));
}

#[test]
fn click_keeps_paged_and_dual() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    h.press(egui::Key::C, Modifiers::NONE);
    h.press(egui::Key::D, Modifiers::NONE);
    h.frames(2, vec![]);
    click_thumbnail(&mut h, 2);
    let view = &h.app.view;
    assert!(!view.continuous() && view.dual());
    assert_eq!(view.current_spread(), Some(view.layout().spread_of(2)));
}

#[test]
fn click_on_short_page_highlights_it() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    zoomed_out(&mut h);
    click_thumbnail(&mut h, 2);
    assert_ne!(h.app.view.centre_page(), Some(2));
    assert_eq!(h.app.current_page(), Some(2));
    assert_eq!(h.app.sidebar_view.highlighted(), 2..3);
}

#[test]
fn click_on_last_page_highlights_it() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    wheel_sidebar(&mut h, -10_000.0);
    click_thumbnail(&mut h, 9);
    assert_eq!(h.app.current_page(), Some(9));
    assert_eq!(h.app.sidebar_view.highlighted(), 9..10);
}

#[test]
fn scrolling_page_view_clears_chosen_page() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    zoomed_out(&mut h);
    click_thumbnail(&mut h, 2);
    assert_eq!(h.app.chosen, Some(2));
    h.frames(1, vec![Event::PointerMoved(pos2(600.0, 500.0))]);
    let step = wheel(
        egui::MouseWheelUnit::Point,
        -50.0,
        egui::MouseWheelSource::Wheel,
    );
    h.frames(1, vec![step]);
    h.frames(10, vec![]);
    assert_eq!(h.app.chosen, None);
    assert_eq!(h.app.current_page(), h.app.view.centre_page());
}

#[test]
fn page_key_clears_chosen_page() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    zoomed_out(&mut h);
    click_thumbnail(&mut h, 2);
    h.press(egui::Key::PageDown, Modifiers::NONE);
    assert_eq!(h.app.chosen, None);
}

#[test]
fn resize_keeps_chosen_page() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    zoomed_out(&mut h);
    click_thumbnail(&mut h, 2);
    h.size += vec2(100.0, 100.0);
    h.frames(5, vec![]);
    h.size -= vec2(200.0, 200.0);
    h.frames(5, vec![]);
    assert_eq!(h.app.chosen, Some(2));
}

#[test]
fn dual_mode_highlights_both_pages_of_spread() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    h.press(egui::Key::D, Modifiers::NONE);
    h.frames(2, vec![]);
    click_thumbnail(&mut h, 2);
    let layout = h.app.view.layout();
    let spread = layout.spread_pages(layout.spread_of(2));
    assert_eq!(spread.len(), 2);
    assert_eq!(h.app.sidebar_view.highlighted(), spread);
}

#[test]
fn sidebar_follows_current_page() {
    let mut h = sidebar_on(Arc::new(BlankEngine30));
    go_to(&mut h, 20);
    h.frames(10, vec![]);
    let page = h.app.current_page().unwrap();
    let (_, rect) = *h
        .app
        .sidebar_view
        .drawn()
        .iter()
        .find(|(p, _)| *p == page)
        .expect("current page in view");
    assert!(rect.min.y >= TITLE_BAR_HEIGHT, "{rect:?}");
    assert!(
        rect.max.y + noido_core::LABEL_HEIGHT <= h.size.y,
        "{rect:?}"
    );
}

#[test]
fn hand_scrolled_sidebar_stays_until_page_changes() {
    let mut h = sidebar_on(Arc::new(BlankEngine30));
    wheel_sidebar(&mut h, -100_000.0);
    assert!(drawn_pages(&h).contains(&29));
    h.frames(10, vec![]);
    assert!(drawn_pages(&h).contains(&29));
    h.frames(1, vec![Event::PointerMoved(pos2(600.0, 500.0))]);
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.frames(10, vec![]);
    let page = h.app.current_page().unwrap();
    assert!(
        drawn_pages(&h).contains(&page),
        "{page} {:?}",
        drawn_pages(&h)
    );
}

#[test]
fn a_taller_window_doesnt_count_as_browsing() {
    let mut h = sidebar_on(Arc::new(BlankEngine30));
    h.press(egui::Key::End, Modifiers::NONE);
    h.frames(10, vec![]);
    assert!(drawn_pages(&h).contains(&29), "{:?}", drawn_pages(&h));
    assert_eq!(h.app.browse, None);
    // The sidebar's offset is clamped to its new, smaller range.
    h.size += vec2(0.0, 300.0);
    h.frames(5, vec![]);
    assert_eq!(h.app.browse, None);
}

#[test]
fn a_reload_to_fewer_pages_doesnt_count_as_browsing() {
    let mut h = sidebar_on(Arc::new(BlankEngine30));
    wheel_sidebar(&mut h, -100_000.0);
    assert!(drawn_pages(&h).contains(&29), "{:?}", drawn_pages(&h));
    assert_eq!(h.app.current_page(), Some(0));
    // The sidebar's offset is clamped to the shorter column.
    h.reload(Arc::new(SizedEngine::letter(10)), recompiled_key());
    h.frames(5, vec![]);
    assert_eq!(h.app.current_page(), Some(0));
    assert_eq!(h.app.browse, None);
}

#[test]
fn browsing_sidebar_moves_thumbnailer_focus() {
    let engine = Arc::new(SizedEngine::letter(200));
    let mut h = Harness::build_with(engine.clone(), |app| {
        app.with_thumbnails(Thumbnailer::start(
            engine,
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        ))
    });
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    wheel_sidebar(&mut h, -1_000_000.0);
    let sent = h.app.thumbnails.as_ref().unwrap().sent;
    assert!(sent.is_some_and(|page| page >= 100), "{sent:?}");
    // The reader's page is untouched.
    assert_eq!(h.app.current_page(), Some(0));
}

#[test]
fn wheel_over_sidebar_does_not_flip() {
    let mut h = fitted_paged();
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    let spread = h.app.view.current_spread();
    h.frames(1, vec![Event::PointerMoved(pos2(100.0, 500.0))]);
    let step = wheel(
        egui::MouseWheelUnit::Line,
        -1.0,
        egui::MouseWheelSource::Wheel,
    );
    h.frames(1, vec![step]);
    h.frames(5, vec![]);
    assert_eq!(h.app.view.current_spread(), spread);
}

#[test]
fn reload_drops_lowres_thumbnails_of_reshaped_pages() {
    let mut h = Harness::build(|app| {
        let thumbnailer = Thumbnailer::start(
            Arc::new(BlankEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        app.with_thumbnails(thumbnailer)
    });
    let lowres = |h: &Harness| {
        let textures = &h.app.thumbnails.as_ref().unwrap().textures;
        let mut ids: Vec<_> = textures
            .iter()
            .map(|(&page, image)| (page, image.texture.id()))
            .collect();
        ids.sort_by_key(|&(page, _)| page);
        ids
    };
    // All of them: one still on its way would come in with the reload.
    h.until(|h| lowres(h).len() == 10);
    let before = lowres(&h);
    // Pages of the same size keep theirs until new ones arrive.
    h.reload_with_sidebar(
        Arc::new(SizedEngine::letter(10)),
        RecordingEngine::default(),
        recompiled_key(),
    );
    let pages = |ids: &[(usize, egui::TextureId)]| -> Vec<usize> {
        ids.iter().map(|&(page, _)| page).collect()
    };
    assert_eq!(pages(&lowres(&h)), pages(&before));
    // Turned on their side, they would be stretched. Only a thumbnail
    // made for the new shape may show.
    let before = lowres(&h);
    let landscape = Size {
        width: 792.0,
        height: 612.0,
    };
    h.reload_with_sidebar(
        Arc::new(SizedEngine(10, landscape)),
        RecordingEngine::default(),
        recompiled_key(),
    );
    let stale: Vec<_> = lowres(&h)
        .into_iter()
        .filter(|entry| before.contains(entry))
        .collect();
    assert_eq!(stale, vec![]);
}

#[test]
fn reload_drops_sharp_thumbnails_of_reshaped_pages() {
    let mut h = with_sidebar(RecordingEngine::default());
    // All of them: one still on its way would come in with the reload.
    let kept = sharp_settled(&mut h);
    // Pages of the same size keep theirs until new ones arrive. The
    // reload's frame takes in renders before the reload, so none from
    // the new renderer is in yet.
    h.reload_with_sidebar(
        Arc::new(SizedEngine::letter(10)),
        RecordingEngine::default(),
        recompiled_key(),
    );
    assert_eq!(h.app.sidebar_view.sharp_pages(), kept);
    // Turned on their side, they would be stretched.
    let landscape = Size {
        width: 792.0,
        height: 612.0,
    };
    h.reload_with_sidebar(
        Arc::new(SizedEngine(10, landscape)),
        RecordingEngine::default(),
        recompiled_key(),
    );
    assert_eq!(h.app.sidebar_view.sharp_pages(), Vec::<usize>::new());
}

#[test]
fn reload_swaps_sidebar_renderer() {
    let mut h = with_sidebar(RecordingEngine::default());
    h.until(|h| !h.app.sidebar_view.sharp_pages().is_empty());
    click_thumbnail(&mut h, 1);
    let engine = RecordingEngine::default();
    h.reload_with_sidebar(
        Arc::new(SizedEngine::letter(5)),
        engine.clone(),
        recompiled_key(),
    );
    h.until(|_| !engine.recorded().is_empty());
    assert!(!engine.recorded().is_empty(), "new sidebar renderer unused");
    assert!(
        h.app
            .sidebar_view
            .sharp_pages()
            .iter()
            .all(|&page| page < 5)
    );
    assert_eq!(h.app.chosen, None);
}

#[test]
fn render_arriving_while_closed_is_requested_again() {
    let engine = SlowEngine::default();
    let mut h = Harness::build({
        let engine = engine.clone();
        move |app| {
            let renderer = Renderer::start_background(
                Arc::new(engine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_sidebar_renderer(renderer)
        }
    });
    h.press(egui::Key::F9, Modifiers::NONE);
    // The first render is under way, not merely asked for: the sleeps
    // this replaces could pass while the pool had not started it.
    h.until(|_| engine.started.load(std::sync::atomic::Ordering::SeqCst) > 0);
    // Closed while it is on its way; it arrives meanwhile.
    h.press(egui::Key::F9, Modifiers::NONE);
    h.until(|_| engine.finished.load(std::sync::atomic::Ordering::SeqCst) > 0);
    h.frames(2, vec![]);
    h.press(egui::Key::F9, Modifiers::NONE);
    let all_sharp = |h: &Harness| {
        let drawn = drawn_pages(h);
        !drawn.is_empty() && h.app.sidebar_view.sharp_pages() == drawn
    };
    h.until(|h| all_sharp(h));
    assert!(
        all_sharp(&h),
        "drawn {:?} sharp {:?}",
        drawn_pages(&h),
        h.app.sidebar_view.sharp_pages()
    );
}

/// Whether a gradient to transparent, egui's scroll-area edge fade, was
/// painted left of `x`.
fn fade_left_of(h: &Harness, x: f32) -> bool {
    h.shapes.iter().any(|clipped| match &clipped.shape {
        egui::Shape::Mesh(mesh) => {
            let alphas: Vec<u8> = mesh.vertices.iter().map(|v| v.color.a()).collect();
            clipped.shape.visual_bounding_rect().max.x <= x
                && alphas.contains(&0)
                && alphas.iter().any(|&a| a > 0)
        }
        _ => false,
    })
}

#[test]
fn sidebar_edges_have_no_fade() {
    let mut h = sidebar_on(Arc::new(BlankEngine30));
    wheel_sidebar(&mut h, -2_000.0);
    assert!(!fade_left_of(&h, h.app.sidebar.width + 1.0));
}

/// Rectangles painted in the selection colour last frame.
fn selection_rects(h: &Harness) -> Vec<Rect> {
    let fill = h.ctx.global_style().visuals.selection.bg_fill;
    let tabs = h.app.sidebar_view.tab_rects();
    h.shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            // Not the title bar's buttons, nor the sidebar's tabs.
            egui::Shape::Rect(r)
                if r.fill == fill
                    && r.rect.min.y >= TITLE_BAR_HEIGHT
                    && !tabs.iter().any(|(_, t)| t.contains_rect(r.rect)) =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn current_page_has_frame_and_number_pill() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    click_thumbnail(&mut h, 1);
    let (_, thumb) = h.app.sidebar_view.drawn()[1];
    let rects = selection_rects(&h);
    let frame = thumb.expand(sidebar::HIGHLIGHT);
    assert!(rects.contains(&frame), "{rects:?} vs {frame:?}");
    // A pill behind the number, under the frame, narrower than the page.
    let pill = rects
        .iter()
        .find(|r| r.min.y >= frame.max.y && r.max.y <= thumb.max.y + noido_core::LABEL_HEIGHT + 2.0)
        .unwrap_or_else(|| panic!("no pill in {rects:?}"));
    assert!(
        pill.width() < thumb.width() / 2.0 && pill.height() > 12.0,
        "{pill:?}"
    );
    assert!((pill.center().x - thumb.center().x).abs() < 0.5);
    // Apart from the frame, and with room below before the next one.
    assert!(pill.min.y - frame.max.y >= 3.0, "{pill:?} under {frame:?}");
    let (_, next) = h.app.sidebar_view.drawn()[2];
    let next_frame = next.expand(sidebar::HIGHLIGHT);
    assert!(
        next_frame.min.y - pill.max.y >= 9.0,
        "{pill:?} over {next_frame:?}"
    );
    // Only the current page has them.
    assert_eq!(rects.len(), 2, "{rects:?}");
}

#[test]
fn dragging_sidebar_scrolls_it_without_clicking() {
    let mut h = sidebar_on(Arc::new(BlankEngine30));
    let (_, before) = h.app.sidebar_view.drawn()[0];
    h.drag(before.center(), vec2(0.0, -300.0));
    h.frames(10, vec![]);
    let first = drawn_pages(&h)[0];
    let (_, after) = h.app.sidebar_view.drawn()[0];
    assert!(
        first > 0 || after.min.y < before.min.y - 200.0,
        "{before:?} {after:?}"
    );
    assert_eq!(h.app.chosen, None, "the drag counted as a click");
}

/// The top of the sidebar's thumb (solid bars), drawn last frame.
fn sidebar_thumb_top(h: &Harness) -> f32 {
    // Inside the panel's 1-point border; the 6-point thumb centred in
    // the 17-point groove.
    let groove = h.app.sidebar.width - 1.0 - 17.0;
    let thumbs = strips(h, groove + 5.5, groove + 11.5);
    assert_eq!(thumbs.len(), 1, "{thumbs:?}");
    thumbs[0].0
}

/// Pages forward until the sidebar has to follow, and lets it settle.
fn page_until_the_sidebar_follows(h: &mut Harness) {
    h.frames(1, vec![Event::PointerMoved(pos2(600.0, 500.0))]);
    for _ in 0..30 {
        let before = h.app.sidebar_view.offset();
        h.press(egui::Key::PageDown, Modifiers::NONE);
        h.frames(30, vec![]);
        if h.app.sidebar_view.offset() > before + 1.0 {
            return;
        }
    }
    panic!("the sidebar never followed");
}

/// After a PageDown that makes the sidebar follow: the thumb's top
/// before, then each frame from the press's own the sidebar's offset,
/// the thumb's top, and whether the frame asked for another at once.
fn follow_frames(h: &mut Harness, frames: usize) -> (f32, Vec<f32>, Vec<f32>, Vec<bool>) {
    page_until_the_sidebar_follows(h);
    let start = sidebar_thumb_top(h);
    let (mut offsets, mut tops, mut repaints) = (vec![], vec![], vec![]);
    h.press(egui::Key::PageDown, Modifiers::NONE);
    for frame in 0..frames {
        if frame > 0 {
            h.frames(1, vec![]);
        }
        offsets.push(h.app.sidebar_view.offset());
        tops.push(sidebar_thumb_top(h));
        repaints.push(h.repaint_delay == Duration::ZERO);
    }
    (start, offsets, tops, repaints)
}

#[test]
fn sidebar_thumb_glides_while_the_thumbnails_jump() {
    let mut h = sidebar_on(Arc::new(BlankEngine30)).solid_bars();
    let (start, offsets, tops, repaints) = follow_frames(&mut h, 30);
    // The thumbnails are there at once.
    assert!(offsets.iter().all(|o| *o == offsets[0]), "{offsets:?}");
    let end = *tops.last().unwrap();
    assert!(end > start + 1.0, "{start} {tops:?}");
    // The thumb is on its way from the press's own frame.
    assert!(tops[0] > start && tops[0] < end - 0.5, "{start} {tops:?}");
    // Drawn again until there, without input.
    assert!(repaints[..15].iter().all(|r| *r), "{repaints:?}");
    // There within a third of a second.
    assert_eq!(tops[20], end, "{start} {tops:?}");
    for pair in tops.windows(2) {
        assert!(pair[1] >= pair[0], "{start} {tops:?}");
    }
}

/// Scrolling the pages by wheel or flick, the thumb follows gently:
/// still on its way when the quick pace would have stopped, so it
/// doesn't stand still between pages.
#[test]
fn sidebar_thumb_follows_a_flick_gently() {
    let mut h = sidebar_on(Arc::new(BlankEngine30)).solid_bars();
    page_until_the_sidebar_follows(&mut h);
    h.frames(1, vec![Event::PointerMoved(pos2(600.0, 500.0))]);
    let step = wheel(
        egui::MouseWheelUnit::Point,
        -1500.0,
        egui::MouseWheelSource::Wheel,
    );
    h.frames(1, vec![step]);
    let (mut offsets, mut tops) = (vec![], vec![]);
    for _ in 0..120 {
        h.frames(1, vec![]);
        offsets.push(h.app.sidebar_view.offset());
        tops.push(sidebar_thumb_top(&h));
    }
    let last_follow = offsets
        .windows(2)
        .rposition(|w| w[1] != w[0])
        .expect("the sidebar followed")
        + 1;
    let end = *tops.last().unwrap();
    assert!(tops[last_follow + 20] < end - 0.1, "{last_follow} {tops:?}");
    assert_eq!(tops[last_follow + 60], end, "{last_follow} {tops:?}");
}

/// Key steps in quick succession stay quick: noido moved the pages,
/// not a wheel or flick.
#[test]
fn sidebar_thumb_stays_quick_for_repeated_keys() {
    let mut h = sidebar_on(Arc::new(BlankEngine30)).solid_bars();
    page_until_the_sidebar_follows(&mut h);
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.frames(4, vec![]);
    let before = h.app.sidebar_view.offset();
    h.press(egui::Key::PageDown, Modifiers::NONE);
    assert!(
        h.app.sidebar_view.offset() > before + 1.0,
        "no second follow"
    );
    let mut tops = vec![sidebar_thumb_top(&h)];
    for _ in 0..40 {
        h.frames(1, vec![]);
        tops.push(sidebar_thumb_top(&h));
    }
    assert_eq!(tops[20], tops[40], "{tops:?}");
    assert_eq!(h.app.pages_scrolled_at, None);
}

/// Mid-glide, the pointer coming over the groove puts the thumb where
/// egui takes presses on it.
#[test]
fn sidebar_thumb_is_in_place_under_the_pointer() {
    let mut h = sidebar_on(Arc::new(BlankEngine30)).solid_bars();
    page_until_the_sidebar_follows(&mut h);
    h.press(egui::Key::PageDown, Modifiers::NONE);
    let on_its_way = sidebar_thumb_top(&h);
    let groove = h.app.sidebar.width - 1.0 - 17.0;
    h.frames(1, vec![Event::PointerMoved(pos2(groove + 8.0, 500.0))]);
    let at = sidebar_thumb_top(&h);
    h.frames(30, vec![]);
    assert!(on_its_way < at - 0.5, "{on_its_way} {at}");
    assert_eq!(at, sidebar_thumb_top(&h));
}

/// Back from the list of matches, the thumb is drawn where it is, as
/// on opening the sidebar: it was out of sight.
#[test]
fn sidebar_thumb_jumps_back_from_the_matches() {
    let mut pages: Vec<&[&str]> = vec![&["a dog"]; 30];
    pages[25] = &["a cat"];
    let mut h = searching(&TextEngine::new(&pages)).solid_bars();
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    let top = sidebar_thumb_top(&h);
    // Off to page 25 from the list of matches.
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    let (_, row) = h.app.sidebar_view.result_rows()[0];
    h.click(row.center());
    h.frames(2, vec![]);
    assert_eq!(h.app.view.centre_page(), Some(25));
    focus_search(&mut h);
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(h.app.session.search().searched(), None);
    let first = sidebar_thumb_top(&h);
    assert!(first > top + 100.0, "{top} {first}");
    h.frames(30, vec![]);
    assert_eq!(first, sidebar_thumb_top(&h));
}

#[test]
fn sidebar_thumb_jumps_with_reduced_motion() {
    let mut h = sidebar_on(Arc::new(BlankEngine30))
        .solid_bars()
        .reduced_motion();
    let (start, _, tops, _) = follow_frames(&mut h, 3);
    assert!(tops[0] > start + 1.0, "{start} {tops:?}");
    assert_eq!(tops[0], tops[2], "{start} {tops:?}");
}

/// Closed mid-glide and opened again, the thumb is drawn in place, as
/// on any opening.
#[test]
fn sidebar_thumb_is_in_place_on_reopening() {
    let mut h = sidebar_on(Arc::new(BlankEngine30)).solid_bars();
    page_until_the_sidebar_follows(&mut h);
    let start = sidebar_thumb_top(&h);
    h.press(egui::Key::PageDown, Modifiers::NONE);
    assert!(sidebar_thumb_top(&h) > start, "no glide");
    h.press(egui::Key::F9, Modifiers::NONE);
    assert!(!h.app.sidebar.open);
    h.press(egui::Key::F9, Modifiers::NONE);
    let first = sidebar_thumb_top(&h);
    h.frames(30, vec![]);
    assert_eq!(first, sidebar_thumb_top(&h));
}

#[test]
fn sidebar_thumb_goes_with_the_reader_scrolling_mid_glide() {
    let mut h = sidebar_on(Arc::new(BlankEngine30)).solid_bars();
    // Settled, the thumb's top is linear in the offset: two points.
    let (offset0, top0) = (h.app.sidebar_view.offset(), sidebar_thumb_top(&h));
    page_until_the_sidebar_follows(&mut h);
    let (offset1, top1) = (h.app.sidebar_view.offset(), sidebar_thumb_top(&h));
    let in_place = |offset: f32| top0 + (offset - offset0) * (top1 - top0) / (offset1 - offset0);
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.frames(1, vec![Event::PointerMoved(pos2(100.0, 500.0))]);
    let step = wheel(
        egui::MouseWheelUnit::Point,
        300.0,
        egui::MouseWheelSource::Wheel,
    );
    let mut last = h.app.sidebar_view.offset();
    h.frames(1, vec![step]);
    let mut moved = 0;
    for _ in 0..30 {
        let offset = h.app.sidebar_view.offset();
        if offset != last {
            // The reader moved it: the thumb is with the thumbnails
            // that very frame, not gliding.
            moved += 1;
            let top = sidebar_thumb_top(&h);
            assert!(
                (top - in_place(offset)).abs() < 0.5,
                "at {offset} the thumb is at {top}, in place {}",
                in_place(offset)
            );
        }
        last = offset;
        h.frames(1, vec![]);
    }
    assert!(moved > 0, "the wheel never moved the sidebar");
}

/// Flings the sidebar's list upwards from `at` with the primary button,
/// so it glides on down; `offset` reads the list's scroll offset.
fn fling_sidebar(h: &mut Harness, at: egui::Pos2, offset: fn(&Harness) -> f32) {
    fling_at(h, at);
    let before = offset(h);
    h.frames(2, vec![]);
    assert!(offset(h) > before, "no glide");
}

#[test]
fn a_sidebar_glide_stops_where_the_list_follows() {
    for (name, mut h, offset, (key, modifiers)) in lists_scrolled_off() {
        fling_sidebar(&mut h, pos2(100.0, 500.0), offset);
        let before = offset(&h);
        h.press(key, modifiers);
        let after = offset(&h);
        assert!(after < before - 100.0, "{name} didn't follow: {after}");
        h.frames(5, vec![]);
        assert_eq!(offset(&h), after, "{name} glided on");
    }
}

#[test]
fn only_the_primary_button_pans_the_sidebar() {
    let mut h = sidebar_on(Arc::new(BlankEngine30));
    let at = pos2(100.0, 500.0);
    for button in [
        egui::PointerButton::Secondary,
        egui::PointerButton::Middle,
        egui::PointerButton::Extra1,
        egui::PointerButton::Extra2,
    ] {
        let before = thumbnails_offset(&h);
        // Close a menu a right-click opened.
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.drag_with(button, at, vec2(0.0, -120.0));
        h.frames(5, vec![]);
        assert_eq!(thumbnails_offset(&h), before, "{button:?} panned");
    }
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.drag(at, vec2(0.0, -120.0));
    h.frames(5, vec![]);
    assert!(thumbnails_offset(&h) > 0.0, "the primary button didn't pan");
}

#[test]
fn a_click_that_stops_a_thumbnails_glide_jumps_nowhere() {
    let mut h = sidebar_on(Arc::new(BlankEngine30));
    fling_sidebar(&mut h, pos2(100.0, 500.0), thumbnails_offset);
    let page = drawn_pages(&h)[1];
    click_thumbnail(&mut h, page);
    assert_eq!(h.app.chosen, None, "the click jumped");
    let after = thumbnails_offset(&h);
    h.frames(5, vec![]);
    assert_eq!(thumbnails_offset(&h), after, "glided on");
    // The next click is a click again.
    click_thumbnail(&mut h, page);
    assert_eq!(h.app.chosen, Some(page));
}

#[test]
fn a_tap_that_stops_a_thumbnails_glide_jumps_nowhere() {
    let mut h = sidebar_on(Arc::new(BlankEngine30));
    let at = pos2(100.0, 500.0);
    fling_sidebar(&mut h, at, thumbnails_offset);
    h.tap(at);
    h.frames(2, vec![]);
    assert_eq!(h.app.chosen, None, "the tap jumped");
    let after = thumbnails_offset(&h);
    h.frames(5, vec![]);
    assert_eq!(thumbnails_offset(&h), after, "glided on");
}

#[test]
fn a_click_on_a_thumbnails_glide_slower_than_the_cut_off_jumps() {
    let mut h = sidebar_on(Arc::new(BlankEngine30));
    fling_sidebar(&mut h, pos2(100.0, 500.0), thumbnails_offset);
    glide_until_slow(&mut h, |h| h.app.sidebar_view.thumbnails_id().unwrap());
    let page = drawn_pages(&h)[1];
    click_thumbnail(&mut h, page);
    assert_eq!(h.app.chosen, Some(page));
    // The click ends the creep.
    let id = h.app.sidebar_view.thumbnails_id().unwrap();
    assert_eq!(glide_speed(&h, id), 0.0, "still gliding");
    let after = thumbnails_offset(&h);
    h.frames(5, vec![]);
    assert_eq!(thumbnails_offset(&h), after, "crept on");
}

#[test]
fn a_click_that_stops_an_outline_glide_jumps_nowhere() {
    let mut h = outline_ready(&long_outline(80));
    let at = outline_rows(&h)[10].row.center();
    fling_sidebar(&mut h, at, outline_list_offset);
    let row = outline_rows(&h)[5].clone();
    h.click(row.row.center());
    h.frames(2, vec![]);
    assert_eq!(h.app.chosen, None, "the click jumped");
    let after = outline_list_offset(&h);
    h.frames(5, vec![]);
    assert_eq!(outline_list_offset(&h), after, "glided on");
    // The next click is a click again, once it can't make a double
    // click with the last one.
    past_double_click(&mut h);
    let at = row.row.center();
    let under = outline_rows(&h)
        .into_iter()
        .find(|r| r.row.contains(at))
        .unwrap();
    h.click(at);
    h.frames(2, vec![]);
    assert_eq!(h.app.clicked_entry, Some(under.entry));
}

#[test]
fn a_double_click_that_stops_an_outline_glide_jumps_from_a_branch() {
    // Folded branches, each with a child: a double click unfolds one.
    let headings = (0..80)
        .map(|i| {
            branch(
                heading(&format!("Heading {i}"), i),
                false,
                vec![heading(&format!("Child {i}"), i)],
            )
        })
        .collect();
    let engine = TextEngine::new(&vec![&["x"] as &[&str]; 80]).with_outline(headings);
    let mut h = outline_ready(&engine);
    let at = outline_rows(&h)[10].row.center();
    fling_sidebar(&mut h, at, outline_list_offset);
    h.click(at);
    h.frames(2, vec![]);
    let under = outline_rows(&h)
        .into_iter()
        .find(|r| r.row.contains(at))
        .unwrap();
    h.click(at);
    h.frames(2, vec![]);
    assert_eq!(h.app.clicked_entry, Some(under.entry), "no jump");
    assert!(
        !row_titles(&h).iter().any(|t| t.starts_with("Child")),
        "unfolded: {:?}",
        row_titles(&h)
    );
}

#[test]
fn a_click_that_stops_a_pins_glide_jumps_nowhere() {
    let mut h = all_pinned();
    fling_sidebar(&mut h, pos2(100.0, 500.0), pins_list_offset);
    let page = drawn_pages(&h)[1];
    click_thumbnail(&mut h, page);
    assert_eq!(h.app.chosen, None, "the click jumped");
    assert!(h.app.pin_preview.is_none(), "the click previewed");
    let after = pins_list_offset(&h);
    h.frames(5, vec![]);
    assert_eq!(pins_list_offset(&h), after, "glided on");
    // The next click is a click again.
    past_double_click(&mut h);
    click_thumbnail(&mut h, page);
    assert!(
        h.app.chosen == Some(page) || h.app.pin_preview.is_some(),
        "the next click did nothing"
    );
}

#[test]
fn a_click_that_stops_a_pins_glide_keeps_the_pin() {
    let mut h = all_pinned();
    fling_sidebar(&mut h, pos2(100.0, 500.0), pins_list_offset);
    let page = drawn_pages(&h)[1];
    // Pressed in the frame after the chip was read, before the glide
    // takes it from under the pointer: egui hits what it drew last.
    let at = pin_rect(&h, page).center();
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frames(1, vec![Event::PointerMoved(at), button(true)]);
    h.frames(1, vec![button(false)]);
    h.frames(2, vec![]);
    assert!(h.app.pins.contains(page, &h.app.locations), "unpinned");
    // The next click on it is a click again.
    past_double_click(&mut h);
    h.click(pin_rect(&h, page).center());
    h.frames(2, vec![]);
    assert!(!h.app.pins.contains(page, &h.app.locations), "still pinned");
}

#[test]
fn a_click_that_stops_a_matches_glide_jumps_nowhere() {
    let engine = TextEngine::new(&[&["the cat sat"] as &[&str]; 60]);
    let mut h = searching(&engine);
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
    let current = h.app.session.search().hits().current();
    let at = h.app.sidebar_view.result_rows()[3].1.center();
    fling_sidebar(&mut h, at, results_list_offset);
    let row = |h: &Harness| {
        h.app
            .sidebar_view
            .result_rows()
            .iter()
            .find(|(_, r)| r.contains(at))
            .map(|(i, _)| *i)
            .unwrap()
    };
    h.click(at);
    h.frames(2, vec![]);
    assert_eq!(
        h.app.session.search().hits().current(),
        current,
        "the click jumped"
    );
    let after = results_list_offset(&h);
    h.frames(5, vec![]);
    assert_eq!(results_list_offset(&h), after, "glided on");
    // The next click is a click again.
    past_double_click(&mut h);
    let under = row(&h);
    h.click(at);
    h.frames(2, vec![]);
    assert_eq!(h.app.session.search().hits().current(), Some(under));
}

// Text highlights on the thumbnails.

/// The thumbnail of `page` drawn last frame.
fn sidebar_thumb(h: &Harness, page: usize) -> Rect {
    h.app
        .sidebar_view
        .drawn()
        .iter()
        .find_map(|&(drawn, rect)| (drawn == page).then_some(rect))
        .unwrap_or_else(|| panic!("page {page} is not drawn: {:?}", drawn_pages(h)))
}

/// The rectangles of `colour` painted inside `thumb` last frame.
fn marks_in(h: &Harness, thumb: Rect, colour: Color32) -> Vec<Rect> {
    filled_with(h, colour)
        .into_iter()
        .filter(|mark| thumb.contains(mark.center()))
        .collect()
}

#[test]
fn sidebar_paints_highlights_on_thumbnails() {
    let (mut h, _) = selecting();
    h.press(egui::Key::F9, Modifiers::NONE);
    h.until(|h| drawn_pages(h).contains(&0));
    let dark = h.ctx.global_style().visuals.dark_mode;
    let fill = select::highlight_fill(HighlightColour::Yellow, dark);
    assert!(
        marks_in(&h, sidebar_thumb(&h, 0), fill).is_empty(),
        "a mark before the highlight was made"
    );

    h.app.session.annotations_mut().add(Annotation::new(
        Caret { page: 0, char: 0 },
        Caret { page: 0, char: 7 },
        HighlightColour::Yellow,
    ));
    h.frames(2, vec![]);
    let thumb = sidebar_thumb(&h, 0);
    let marks = marks_in(&h, thumb, fill);
    assert_eq!(marks.len(), 1, "{marks:?}");

    // Scaled from the highlight's page-point rectangle, as on the page.
    let noido_core::PageTextState::Known(text) = h.app.session.texts().get(0) else {
        panic!("page 0's text is not known");
    };
    let area = text.rects(0..7)[0];
    let scale = thumb.width() / 612.0;
    let expected = thumb.min + vec2(area.x + area.width / 2.0, area.y + area.height / 2.0) * scale;
    assert!(
        (marks[0].center() - expected).length() < 0.5,
        "{} is not at {expected:?}",
        marks[0].center()
    );
    let expected_size = vec2(area.width, area.height) * scale;
    assert!(
        (marks[0].size() - expected_size).length() < 0.5,
        "{:?} is not {expected_size:?}",
        marks[0].size()
    );
}

#[test]
fn sidebar_paints_a_highlight_across_pages_on_each_thumbnail() {
    let (mut h, engine) = selecting();
    h.press(egui::Key::F9, Modifiers::NONE);
    h.until(|h| drawn_pages(h).contains(&1));
    h.app.session.annotations_mut().add(Annotation::new(
        Caret { page: 0, char: 5 },
        Caret { page: 1, char: 3 },
        HighlightColour::Blue,
    ));
    h.until(|h| {
        matches!(
            h.app.session.texts().get(1),
            noido_core::PageTextState::Known(_)
        )
    });
    h.frames(2, vec![]);
    let dark = h.ctx.global_style().visuals.dark_mode;
    let fill = select::highlight_fill(HighlightColour::Blue, dark);
    for page in 0..2 {
        let thumb = sidebar_thumb(&h, page);
        assert!(
            !marks_in(&h, thumb, fill).is_empty(),
            "page {page} has no mark in {thumb:?}"
        );
    }
    // Both pages' text was asked for once; further frames add nothing.
    let calls = engine.calls();
    h.frames(5, vec![]);
    assert_eq!(engine.calls(), calls, "the sidebar asked for text again");
}

#[test]
fn a_highlight_out_of_view_is_marked_on_its_thumbnail() {
    let (mut h, _) = selecting();
    h.press(egui::Key::F9, Modifiers::NONE);
    // Only the sidebar shows the page.
    h.until(|h| drawn_pages(h).contains(&2));
    let unread = |h: &Harness| {
        matches!(
            h.app.session.texts().get(2),
            noido_core::PageTextState::Unknown
        )
    };
    assert!(unread(&h), "its text was there without the sidebar");
    h.app.session.annotations_mut().add(Annotation::new(
        Caret { page: 2, char: 0 },
        Caret { page: 2, char: 7 },
        HighlightColour::Green,
    ));
    h.until(|h| !unread(h));
    h.frames(2, vec![]);
    let dark = h.ctx.global_style().visuals.dark_mode;
    let fill = select::highlight_fill(HighlightColour::Green, dark);
    assert_eq!(marks_in(&h, sidebar_thumb(&h, 2), fill).len(), 1);
}

#[test]
fn sidebar_waits_for_a_pages_text_before_marking_its_thumbnail() {
    let engine = TextEngine::new(&[&["the cat sat"], &["a dog"]]).gated();
    let mut h = searching(&engine);
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    h.app.session.annotations_mut().add(Annotation::new(
        Caret { page: 0, char: 0 },
        Caret { page: 0, char: 7 },
        HighlightColour::Green,
    ));
    h.frames(2, vec![]);
    let dark = h.ctx.global_style().visuals.dark_mode;
    let fill = select::highlight_fill(HighlightColour::Green, dark);
    assert!(
        marks_in(&h, sidebar_thumb(&h, 0), fill).is_empty(),
        "a mark before the page's text arrived"
    );

    engine.open_gate();
    h.until(|h| {
        matches!(
            h.app.session.texts().get(0),
            noido_core::PageTextState::Known(_)
        )
    });
    h.frames(2, vec![]);
    assert!(
        !marks_in(&h, sidebar_thumb(&h, 0), fill).is_empty(),
        "no mark after the text arrived"
    );
}

#[test]
fn search_results_show_no_thumbnail_marks() {
    let (mut h, _) = selecting();
    h.press(egui::Key::F9, Modifiers::NONE);
    h.until(|h| drawn_pages(h).contains(&0));
    h.app.session.annotations_mut().add(Annotation::new(
        Caret { page: 0, char: 0 },
        Caret { page: 0, char: 7 },
        HighlightColour::Pink,
    ));
    h.frames(2, vec![]);
    let dark = h.ctx.global_style().visuals.dark_mode;
    let fill = select::highlight_fill(HighlightColour::Pink, dark);
    let in_sidebar = |h: &Harness| {
        filled_with(h, fill)
            .into_iter()
            .any(|mark| mark.max.x < h.app.sidebar.width)
    };
    assert!(in_sidebar(&h), "no mark in the sidebar to begin with");

    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    assert!(h.app.sidebar_view.drawn().is_empty());
    assert!(!in_sidebar(&h), "a mark over the matches");
}
