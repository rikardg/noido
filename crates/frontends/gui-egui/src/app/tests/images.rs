use super::*;

#[test]
fn page_image_prefers_full_render() {
    let mut h = Harness::build(|app| {
        let thumbnailer = Thumbnailer::start(
            Arc::new(BlankEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        app.with_thumbnails(thumbnailer)
    });
    let full = blank_texture(&h.ctx, "full");
    let thumbnail = blank_texture(&h.ctx, "thumbnail");
    // No frames run below, so nothing new arrives after clearing.
    h.app.textures.clear();
    let thumbnails = &mut h.app.thumbnails.as_mut().unwrap().textures;
    thumbnails.clear();
    thumbnails.insert(3, thumbnail.clone());
    assert_eq!(
        h.app.page_image(3).map(|i| i.texture.id()),
        Some(thumbnail.texture.id())
    );
    h.app.textures.insert(3, full.clone());
    assert_eq!(
        h.app.page_image(3).map(|i| i.texture.id()),
        Some(full.texture.id())
    );
    assert!(h.app.page_image(4).is_none());
}

/// The thumbnails of other pages would take the line from the page the
/// reader is waiting for.
#[test]
fn thumbnails_wait_for_the_pages_waited_for() {
    let (gate, gate_rx) = std::sync::mpsc::channel::<()>();
    let engine = Arc::new(GatedEngine(Arc::new(std::sync::Mutex::new(gate_rx))));
    let made = RecordingEngine::default();
    let mut h = Harness::build_with(engine, |app| {
        let thumbnailer = Thumbnailer::start(
            Arc::new(made.clone()),
            PdfBytes::breakable(Vec::new()).0,
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        app.with_thumbnails(thumbnailer)
    });
    let loading = |h: &Harness| h.app.thumbnails.as_ref().unwrap().loading.clone();
    h.until(|h| h.app.thumbnail(0).is_some());
    assert!(!loading(&h).contains(&9), "a page out of view");
    // The page in the pagelet is waited for too.
    h.press(egui::Key::F9, Modifiers::NONE);
    h.app.pins = Pins::from_sorted([9]);
    click_tab(&mut h, SidebarTab::Pins);
    open_pagelet(&mut h, 9);
    assert!(loading(&h).contains(&9));
    h.until(|h| h.app.thumbnail(9).is_some());
    let waited = loading(&h);
    assert!(made.pages().iter().all(|page| waited.contains(page)));

    drop(gate);
    h.until(|h| h.app.textures.contains_key(&0) && loading(h).is_empty());
    h.until(|h| h.app.thumbnail(5).is_some());
}

#[test]
fn jump_shows_thumbnail_before_full_render() {
    let (gate, gate_rx) = std::sync::mpsc::channel::<()>();
    let engine = Arc::new(GatedEngine(Arc::new(std::sync::Mutex::new(gate_rx))));
    let mut h = Harness::build_with(engine, |app| {
        let thumbnailer = Thumbnailer::start(
            Arc::new(BlankEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        app.with_thumbnails(thumbnailer)
    });
    for _ in 0..10 {
        h.press(egui::Key::PageDown, Modifiers::NONE);
    }
    let page = h.app.view.centre_page().unwrap();
    assert!(page > 3, "page {page}");
    h.until(|h| {
        h.app
            .thumbnails
            .as_ref()
            .unwrap()
            .textures
            .contains_key(&page)
    });
    let thumbnails = &h.app.thumbnails.as_ref().unwrap().textures;
    let thumbnail = thumbnails
        .get(&page)
        .expect("thumbnail arrived")
        .texture
        .id();
    assert!(!h.app.textures.contains_key(&page));
    assert_eq!(
        h.app.page_image(page).map(|i| i.texture.id()),
        Some(thumbnail)
    );
    drop(gate);
}

#[test]
fn full_render_fades_in_over_its_thumbnail() {
    let (gate, gate_rx) = std::sync::mpsc::channel::<()>();
    let engine = Arc::new(GatedEngine(Arc::new(std::sync::Mutex::new(gate_rx))));
    let mut h = Harness::build_with(engine, |app| {
        let thumbnailer = Thumbnailer::start(
            Arc::new(BlankEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        app.with_thumbnails(thumbnailer)
    });
    let has_thumbnail = |h: &Harness| h.app.thumbnails.as_ref().unwrap().textures.contains_key(&0);
    h.until(has_thumbnail);
    assert!(has_thumbnail(&h), "no thumbnail");
    let thumbnail = h.app.thumbnails.as_ref().unwrap().textures[&0].texture.id();
    drop(gate);
    h.until(|h| h.app.textures.contains_key(&0));
    let full = h.app.textures[&0].texture.id();
    h.frames(1, vec![]);
    let drawn = drawn_textures(&h, None);
    let under = drawn.iter().position(|id| *id == thumbnail);
    let over = drawn.iter().position(|id| *id == full);
    assert!(
        matches!((under, over), (Some(u), Some(o)) if u < o),
        "thumbnail under the render: {drawn:?}"
    );
    assert!(
        h.repaint_delay < Duration::from_millis(20),
        "no repaint while fading"
    );
    h.frames(FADE_FRAMES, vec![]);
    let drawn = drawn_textures(&h, None);
    assert!(
        drawn.contains(&full) && !drawn.contains(&thumbnail),
        "{drawn:?}"
    );
}

#[test]
fn render_before_its_thumbnail_does_not_fade() {
    let (gate, gate_rx) = std::sync::mpsc::channel::<()>();
    let gated = Arc::new(GatedEngine(Arc::new(std::sync::Mutex::new(gate_rx))));
    let mut h = Harness::build(|app| {
        let thumbnailer = Thumbnailer::start(
            gated,
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        app.with_thumbnails(thumbnailer)
    });
    h.until(|h| h.app.textures.contains_key(&0));
    let full = h.app.textures[&0].texture.id();
    drop(gate);
    let has_thumbnail = |h: &Harness| h.app.thumbnails.as_ref().unwrap().textures.contains_key(&0);
    h.until(has_thumbnail);
    assert!(has_thumbnail(&h), "no thumbnail");
    h.frames(1, vec![]);
    assert_eq!(drawn_textures(&h, None), [full]);
}

#[test]
fn rerender_does_not_fade() {
    let mut h = Harness::build(|app| {
        let thumbnailer = Thumbnailer::start(
            Arc::new(BlankEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        app.with_thumbnails(thumbnailer)
    });
    h.until(|h| {
        h.app.textures.contains_key(&0)
            && h.app.thumbnails.as_ref().unwrap().textures.contains_key(&0)
    });
    h.frames(FADE_FRAMES, vec![]);
    let thumbnail = h.app.thumbnails.as_ref().unwrap().textures[&0].texture.id();
    let before = h.app.textures[&0].texture.id();
    h.press(egui::Key::Plus, Modifiers::COMMAND);
    h.until(|h| h.app.textures.get(&0).map(|t| t.texture.id()) != Some(before));
    let after = h.app.textures[&0].texture.id();
    assert_ne!(after, before, "no re-render");
    for _ in 0..3 {
        let drawn = drawn_textures(&h, None);
        assert!(!drawn.contains(&thumbnail), "{drawn:?}");
        h.frames(1, vec![]);
    }
}

#[test]
fn renders_the_window_ahead_and_keeps_within_reach() {
    // 30 pages, so the window doesn't reach both ends, and slow ones, so
    // the reader keeps a window at all.
    let mut h = Harness::build_with(Arc::new(SlowEngine30), |app| app);
    h.press(egui::Key::C, Modifiers::NONE);
    h.press(egui::Key::F, Modifiers::NONE);
    h.frames(2, vec![]);
    for _ in 0..12 {
        h.press(egui::Key::PageDown, Modifiers::NONE);
    }
    assert_eq!(h.app.view.current_spread(), Some(12));
    let window = window_order(30, 12, Direction::Forward, PREFETCH_BUDGET);
    let ready = |h: &Harness| window.iter().all(|page| h.app.textures.contains_key(page));
    h.until(|h| ready(h));
    let mut pages: Vec<_> = h.app.textures.keys().copied().collect();
    pages.sort();
    assert!(ready(&h), "window {window:?}, textures {pages:?}");
    let keep = window_keep(30, 12, KEEP);
    assert!(
        pages.iter().all(|page| keep.contains(page)),
        "kept beyond {keep:?}: {pages:?}"
    );
    assert!(
        !pages.contains(&(12 + 7)),
        "rendered beyond the window: {pages:?}"
    );
}

/// Pages whose renders always fail.
struct FailingEngine(usize);

impl PdfEngine for FailingEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(FailingEngine(self.0)))
    }
}

impl Document for FailingEngine {
    fn page_count(&self) -> usize {
        self.0
    }
    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        BlankDocument.page_size(page)
    }
    fn render_tile(&self, _: usize, _: f32, _: PixelRect) -> Result<Rgba8Image, EngineError> {
        Err(EngineError::Render("broken".into()))
    }
}

#[test]
fn failed_render_drops_old_image() {
    let mut h = Harness::new();
    h.until(|h| h.app.textures.contains_key(&0));
    h.reload(Arc::new(FailingEngine(10)), recompiled_key());
    h.until(|h| !h.app.textures.contains_key(&0));
    assert!(!h.app.textures.contains_key(&0), "old image of page 1 kept");
}

/// The first page's rectangle on screen.
fn first_page_rect(h: &Harness) -> Rect {
    let r = h.app.view.layout().page_rect(0).unwrap();
    let scroll = h.app.last_scroll.expect("no pages drawn");
    let min = scroll.inner.min - scroll.offset + vec2(r.x, r.y);
    Rect::from_min_size(min, vec2(r.width, r.height))
}

#[test]
fn an_unreadable_file_labels_new_pages_and_keeps_shown_ones() {
    let (bytes, breaker) = PdfBytes::breakable(vec![0; 16]);
    let engine: Arc<dyn PdfEngine> = Arc::new(SizedEngine::letter(10));
    let source = crate::info::Source {
        engine: engine.clone(),
        bytes: bytes.clone(),
        path: "a.pdf".into(),
    };
    let mut h = Harness::build_over(
        engine,
        bytes,
        "adwaita",
        noido_render::Transforms::default(),
        MAX_RENDER_SIDE as usize,
        |app| app.with_source(source),
    );
    h.until(|h| h.app.textures.contains_key(&0));
    breaker.break_now();
    h.press(egui::Key::End, Modifiers::NONE);
    h.until(|h| h.app.tracker.failed(9));
    h.frames(2, vec![]);
    assert!(h.text_rect(crate::image::UNREADABLE_PAGE).is_some());
    assert!(h.text_rect(crate::image::FAILED_PAGE).is_none());
    assert!(
        h.app.textures.contains_key(&0),
        "shown page lost its texture"
    );
}

#[test]
fn a_shown_page_keeps_its_image_when_a_re_render_finds_the_file_broken() {
    let (bytes, breaker) = PdfBytes::breakable(vec![0; 16]);
    let engine: Arc<dyn PdfEngine> = Arc::new(SizedEngine::letter(10));
    let source = crate::info::Source {
        engine: engine.clone(),
        bytes: bytes.clone(),
        path: "a.pdf".into(),
    };
    let mut h = Harness::build_over(
        engine,
        bytes,
        "adwaita",
        noido_render::Transforms::default(),
        MAX_RENDER_SIDE as usize,
        |app| app.with_source(source),
    );
    h.until(|h| h.app.textures.contains_key(&0));
    breaker.break_now();
    let received = h.app.renders_received.len();
    h.press(egui::Key::Plus, Modifiers::COMMAND);
    h.until(|h| h.app.renders_received[received..].contains(&0));
    h.frames(2, vec![]);
    assert!(h.app.textures.contains_key(&0), "shown page lost its image");
    assert!(!h.app.tracker.failed(0), "shown page marked failed");
    assert!(h.text_rect(crate::image::UNREADABLE_PAGE).is_none());
}

#[test]
fn a_failed_page_says_so_in_its_middle() {
    let mut h = Harness::build_with(Arc::new(FailingEngine(10)), |app| app);
    h.until(|h| h.app.tracker.failed(0));
    h.frames(2, vec![]);
    let label = h
        .text_rect(crate::image::FAILED_PAGE)
        .expect("no failure label on a page whose render failed");
    let page = first_page_rect(&h);
    assert!(
        (label.center() - page.center()).length() < 2.0,
        "label {label:?} not in the middle of page {page:?}"
    );
}

#[test]
fn a_failed_page_keeps_its_thumbnail_with_the_label_at_its_foot() {
    let mut h = Harness::build_with(Arc::new(FailingEngine(10)), |app| {
        let thumbnailer = Thumbnailer::start(
            Arc::new(BlankEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        app.with_thumbnails(thumbnailer)
    });
    h.until(|h| h.app.tracker.failed(0) && h.app.thumbnail(0).is_some());
    h.frames(2, vec![]);
    let page = first_page_rect(&h);
    let thumbnail = h.app.thumbnail(0).unwrap().texture.id();
    assert!(drawn_textures(&h, Some(page)).contains(&thumbnail));
    let label = h
        .text_rect(crate::image::FAILED_PAGE)
        .expect("no failure label");
    assert!(
        page.contains_rect(label),
        "label {label:?} outside {page:?}"
    );
    assert!(
        label.center().y > page.center().y + page.height() / 4.0,
        "label {label:?} not at the foot of {page:?}"
    );
}

/// A page narrower than the label would only show a cut-off label: it
/// is greyed alone.
#[test]
fn a_narrow_failed_page_is_greyed_without_a_label() {
    let mut h = Harness::build_with(Arc::new(FailingEngine(10)), |app| app);
    h.size = vec2(160.0, 200.0);
    h.frames(10, vec![]);
    h.until(|h| h.app.tracker.failed(0));
    h.frames(2, vec![]);
    let page = first_page_rect(&h);
    assert!(page.width() < 150.0, "page {page:?} not narrow");
    let greyed = h.shapes.iter().any(|clipped| {
        matches!(&clipped.shape, egui::Shape::Rect(r)
            if r.fill == crate::image::FAILED_PAGE_SHADE
                && (r.rect.min - page.min).length() < 1.0
                && (r.rect.max - page.max).length() < 1.0)
    });
    assert!(greyed, "page {page:?} not greyed");
    assert!(h.text_rect(crate::image::FAILED_PAGE).is_none());
}

#[test]
fn a_loading_page_has_no_failure_label() {
    let (gate, gate_rx) = std::sync::mpsc::channel::<()>();
    let engine = Arc::new(GatedEngine(Arc::new(std::sync::Mutex::new(gate_rx))));
    let mut h = Harness::build_with(engine, |app| app);
    h.frames(3, vec![]);
    assert!(!h.app.textures.contains_key(&0), "page 1 rendered already");
    assert!(painted(&h, first_page_rect(&h)), "page 1 not drawn");
    assert!(h.text_rect(crate::image::FAILED_PAGE).is_none());
    drop(gate);
}

#[test]
fn the_pagelet_labels_a_failed_page() {
    let mut h = sidebar_on(Arc::new(FailingEngine(10)));
    open_pagelet(&mut h, 2);
    h.until(|h| h.app.tracker.failed(2));
    // Past the pagelet's fade in.
    h.frames(FADE_FRAMES * 4, vec![]);
    let pagelet = h.app.pagelet_page_rect().expect("no pagelet");
    let labelled = h.shapes.iter().any(|clipped| {
        matches!(&clipped.shape, egui::Shape::Text(t) if t.galley.text() == crate::image::FAILED_PAGE)
            && (clipped.shape.visual_bounding_rect().center() - pagelet.center()).length() < 2.0
    });
    assert!(labelled, "no failure label in the pagelet at {pagelet:?}");
}

#[test]
fn a_rendered_page_has_no_failure_label() {
    let mut h = Harness::new();
    h.until(|h| h.app.textures.contains_key(&0));
    h.frames(2, vec![]);
    assert!(h.text_rect(crate::image::FAILED_PAGE).is_none());
}

#[test]
fn old_images_outside_window_are_dropped() {
    let mut h = Harness::build_with(Arc::new(BlankEngine30), |app| app);
    h.until(|h| h.app.textures.contains_key(&0));
    // The new version's renders fail, so nothing replaces the old images.
    h.reload(Arc::new(FailingEngine(30)), recompiled_key());
    go_to(&mut h, 25);
    h.frames(3, vec![]);
    assert!(
        !h.app.textures.contains_key(&0),
        "textures: {:?}",
        h.app.textures.keys()
    );
}

#[test]
fn failed_thumbnail_drops_old_one() {
    let mut h = Harness::build(|app| {
        let thumbnailer = Thumbnailer::start(
            Arc::new(BlankEngine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        app.with_thumbnails(thumbnailer)
    });
    let has_thumbnail = |h: &Harness| h.app.thumbnails.as_ref().unwrap().textures.contains_key(&0);
    h.until(has_thumbnail);
    assert!(has_thumbnail(&h));
    h.reload(Arc::new(FailingEngine(10)), recompiled_key());
    h.until(|h| !has_thumbnail(h));
    assert!(!has_thumbnail(&h), "old thumbnail of page 1 kept");
}

/// Thirty Letter pages, 30 ms each: enough pages for a window and slow
/// enough that the reader keeps one.
struct SlowEngine30;

impl PdfEngine for SlowEngine30 {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(SlowEngine30))
    }
}

impl Document for SlowEngine30 {
    fn page_count(&self) -> usize {
        30
    }
    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        BlankDocument30.page_size(page)
    }
    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        tile: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        std::thread::sleep(std::time::Duration::from_millis(30));
        BlankDocument30.render_tile(page, scale, tile)
    }
}
