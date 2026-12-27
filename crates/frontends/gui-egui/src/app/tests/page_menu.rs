use super::*;

// ---- Turning a page ----

fn letter_turned() -> Size {
    Size {
        width: 792.0,
        height: 612.0,
    }
}

#[test]
fn set_rotation_turns_the_page_and_keeps_the_view() {
    let mut h = Harness::new();
    // Mid-document: at the top, the view stays at the top instead.
    for _ in 0..4 {
        h.press(egui::Key::PageDown, Modifiers::NONE);
    }
    h.frames(30, vec![]);
    let before = h.centre();
    assert!(before.page >= 2, "{before:?}");
    h.app.set_rotation(5, Rotation::R90);
    h.frames(2, vec![]);
    assert_eq!(h.app.view.layout().page_size(5), Some(letter_turned()));
    assert_eq!(h.app.transforms.get(5).rotation, Rotation::R90);
    let after = h.centre();
    assert_eq!(after.page, before.page);
    assert!((after.y - before.y).abs() < 1.0, "{before:?} vs {after:?}");
}

/// One Letter page whose renders are as large as asked, each waiting for
/// a token from the gate, counting the renders that finish: a test can
/// then wait for one rather than for a while.
#[derive(Clone)]
struct SizedGated {
    tokens: Arc<std::sync::Mutex<std::sync::mpsc::Receiver<()>>>,
    renders: Arc<std::sync::atomic::AtomicUsize>,
}

impl PdfEngine for SizedGated {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(self.clone()))
    }
}

impl Document for SizedGated {
    fn page_count(&self) -> usize {
        1
    }
    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        BlankDocument.page_size(page)
    }
    fn render_tile(&self, _: usize, _: f32, tile: PixelRect) -> Result<Rgba8Image, EngineError> {
        let _ = self.tokens.lock().unwrap().recv();
        let pixels = vec![255; tile.width as usize * tile.height as usize * 4];
        self.renders
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(Rgba8Image::from_premultiplied(tile.width, tile.height, pixels).unwrap())
    }
}

#[test]
fn a_stale_render_is_not_shown() {
    let (gate, tokens) = std::sync::mpsc::channel();
    let engine = SizedGated {
        tokens: Arc::new(std::sync::Mutex::new(tokens)),
        renders: Arc::default(),
    };
    let finished = engine.renders.clone();
    let mut h = Harness::build_with(Arc::new(engine), |app| app);
    // The upright render is under way, waiting for its token.
    h.app.set_rotation(0, Rotation::R90);
    h.frames(2, vec![]);
    gate.send(()).unwrap();
    // Wait for a render to come back rather than for a while; on a slow
    // runner the turn can reach the queue before the upright render is
    // taken from it, and then this token releases the turned one.
    h.until(|_| finished.load(std::sync::atomic::Ordering::SeqCst) > 0);
    h.frames(2, vec![]);
    // Whatever came back, nothing upright is drawn: a render of the page
    // as it was before the turn is dropped, not shown. A page turned by
    // 90 degrees is wider than it is tall, an upright one taller than
    // wide.
    if let Some(image) = h.app.textures.get(&0) {
        let [w, tall] = image.texture.size();
        assert!(w > tall, "an upright render was shown, {w} by {tall}");
    }
    // The turn's own render, once its token comes.
    gate.send(()).unwrap();
    h.until(|h| h.app.textures.contains_key(&0));
    let [w, h_] = h.app.textures[&0].texture.size();
    assert!(w > h_, "{w}×{h_}");
}

#[test]
fn rotating_a_page_redoes_the_search() {
    let engine = TextEngine::new(&[&["Hello World"], &["nothing"]]);
    let searcher = engine.clone();
    let mut h = Harness::build_with(Arc::new(engine), move |app| {
        let transforms = app.transforms.clone();
        app.with_searcher(TextSearcher::start(
            Arc::new(searcher),
            PdfBytes::default(),
            transforms,
            Box::new(|| {}),
        ))
    });
    search_for(&mut h, "World");
    let rect = |h: &Harness| h.app.search_state.hits.on_page(0)[0].text.rects[0];
    let wide = rect(&h);
    assert!(wide.width > wide.height, "{wide:?}");
    h.app.set_rotation(0, Rotation::R90);
    h.until(|h| {
        h.app.search_state.finished()
            && !h.app.search_state.hits.on_page(0).is_empty()
            && rect(h).height > rect(h).width
    });
    let tall = rect(&h);
    assert!(tall.height > tall.width, "{tall:?}");
}

/// A harness searching `pages` with a text thread that shares the
/// app's turns, after a search for `query` has finished.
fn turned_search(pages: &[&[&str]], query: &str) -> Harness {
    let engine = TextEngine::new(pages);
    let searcher = engine.clone();
    let mut h = Harness::build_with(Arc::new(engine), move |app| {
        let transforms = app.transforms.clone();
        app.with_searcher(TextSearcher::start(
            Arc::new(searcher),
            PdfBytes::default(),
            transforms,
            Box::new(|| {}),
        ))
    });
    search_for(&mut h, query);
    h
}

#[test]
fn turning_a_page_without_hits_leaves_the_search_alone() {
    let mut h = turned_search(&[&["cat"], &["dog"], &["cat"]], "cat");
    h.app.search_state.hits.set_current(Some(1));
    let generation = h.app.search_state.generation();
    h.app.set_rotation(1, Rotation::R90);
    h.frames(4, vec![]);
    assert_eq!(h.app.search_state.generation(), generation);
    assert_eq!(h.app.search_state.hits.current(), Some(1));
}

#[test]
fn turning_a_page_with_hits_keeps_the_current_hit() {
    // Each hit in turn, so one is not where a plain re-run would land.
    for current in 0..3 {
        let mut h = turned_search(&[&["cat"], &["cat"], &["cat"]], "cat");
        h.app.search_state.hits.set_current(Some(current));
        h.app.set_rotation(1, Rotation::R90);
        h.frames(2, vec![]);
        h.until(|h| h.app.search_state.finished() && h.app.search_state.hits.len() == 3);
        let kept = h.app.search_state.hits.current();
        let page = kept
            .and_then(|i| h.app.search_state.hits.get(i))
            .map(|hit| hit.page);
        assert_eq!(page, Some(current), "current {kept:?}");
    }
}

#[test]
fn links_into_a_rotated_page_land_on_the_content() {
    let engine = link_engine();
    let linker = engine.clone();
    let mut h = Harness::build_with(Arc::new(engine), move |app| {
        let transforms = app.transforms.clone();
        app.with_linker(noido_render::Linker::start(
            Arc::new(linker),
            PdfBytes::default(),
            transforms,
            Box::new(|| {}),
        ))
    });
    // Page 0's links are known before page 5 turns.
    let at = screen_pos(&h, 0, 100.0, 96.0);
    hover_link(&mut h, at);
    h.app.set_rotation(5, Rotation::R90);
    h.frames(2, vec![]);
    click_link(&mut h, 0, 100.0, 96.0);
    // (72, 300) on the upright page is (492, 72) once turned.
    let target = screen_pos(&h, 5, 492.0, 72.0);
    let centre = h.app.last_scroll.unwrap().inner.center();
    assert!(
        (target.y - centre.y).abs() < 1.0,
        "{target:?} vs {centre:?}"
    );
}

#[test]
fn rotations_are_saved_and_restored() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = Harness::new();
    h.app.set_rotation(2, Rotation::R90);
    h.frames(1, vec![]);
    let state = h.app.doc_state().unwrap();
    assert_eq!(state.transforms.get(2).rotation, Rotation::R90);
    let restored = Harness::build(|app| {
        app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(state))
    });
    assert_eq!(restored.app.transforms.get(2).rotation, Rotation::R90);
    assert_eq!(
        restored.app.view.layout().page_size(2),
        Some(letter_turned())
    );
}

#[test]
fn a_document_opens_with_its_saved_turns_as_document_open_does() {
    let dir = tempfile::TempDir::new().unwrap();
    let turn = |rotation| PageTransform {
        rotation,
        ..PageTransform::default()
    };
    let mut state = Harness::new().app.doc_state().unwrap();
    state.transforms = PageTransforms::from_records([(2, turn(Rotation::R90))]);
    // A spot on page 2 as it shows turned: 792 wide, 612 high.
    state.view.centre = noido_core::DocPoint {
        page: 2,
        x: 396.0,
        y: 500.0,
    };
    let transforms = noido_render::Transforms::new(state.transforms.clone());
    let h = Harness::build_turned(
        Arc::new(BlankEngine),
        "adwaita",
        transforms,
        MAX_RENDER_SIDE as usize,
        |app| app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(state)),
    );
    assert_eq!(h.app.view.layout().page_size(2), Some(letter_turned()));
    assert_eq!(h.app.transforms.get(2).rotation, Rotation::R90);
    // The saved centre is already on the turned page: not turned again.
    let centre = h.centre();
    assert_eq!(centre.page, 2);
    assert!((centre.y - 500.0).abs() < 1.0, "{centre:?}");
}

/// Each turned page's rotation, also past the document's end.
fn turns(h: &Harness) -> Vec<(usize, Rotation)> {
    let transforms = h.app.transforms.snapshot();
    transforms.iter().map(|(p, t)| (p, t.rotation)).collect()
}

/// A version cut short takes no turns with it: they are back with the
/// pages, whatever was turned or scaled in between.
#[test]
fn turned_pages_past_the_end_come_back_with_the_pages() {
    let mut h = Harness::build_with(Arc::new(SizedEngine::letter(10)), |app| app);
    h.app.set_rotation(1, Rotation::R90);
    h.app.set_rotation(8, Rotation::R270);
    h.frames(1, vec![]);
    h.reload(Arc::new(SizedEngine::letter(4)), recompiled_key());
    h.frames(2, vec![]);
    assert_eq!(h.app.view.layout().page_count(), 4);
    assert_eq!(h.app.view.layout().page_size(1), Some(letter_turned()));
    h.app.set_rotation(1, Rotation::R0);
    h.app.set_rotation(2, Rotation::R180);
    h.frames(2, vec![]);
    h.app.toggle_scale_to_fit();
    h.frames(2, vec![]);
    h.app.toggle_scale_to_fit();
    h.frames(2, vec![]);
    h.reload(Arc::new(SizedEngine::letter(10)), test_key());
    h.frames(2, vec![]);
    assert_eq!(turns(&h), [(2, Rotation::R180), (8, Rotation::R270)]);
    assert_eq!(h.app.view.layout().page_size(8), Some(letter_turned()));
}

/// Closed while it is short, opened short again and turned some more,
/// the document still has every turn when it is whole.
#[test]
fn turned_pages_past_the_end_are_saved() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h = opened_from(&store, test_key(), 10);
    h.app.set_rotation(8, Rotation::R270);
    h.frames(1, vec![]);
    h.reload(Arc::new(SizedEngine::letter(4)), recompiled_key());
    h.app.save_now();
    let mut h = opened_from(&store, recompiled_key(), 4);
    h.app.set_rotation(1, Rotation::R90);
    h.frames(2, vec![]);
    h.app.save_now();
    // Whole again: found by its path, as it is when a build is done.
    let h = opened_from(&store, test_key(), 10);
    assert_eq!(turns(&h), [(1, Rotation::R90), (8, Rotation::R270)]);
    assert_eq!(h.app.view.layout().page_size(8), Some(letter_turned()));
}

// ---- The rotation menu ----

fn offers_angles(h: &Harness) -> bool {
    let texts = h.texts();
    ANGLES.iter().all(|a| texts.iter().any(|t| t == a))
}

#[test]
fn the_page_menu_offers_the_select_tool_first() {
    let mut h = Harness::new();
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    let select = h.text_rect("Select text").expect("no Select text entry");
    let link = h
        .text_rect("Copy link to page")
        .expect("no Copy link entry");
    assert!(select.max.y <= link.min.y, "{select:?} below {link:?}");
    assert!(!checked(&h, "Select text"));
    let shortcut = h.text_rect("S").expect("no shortcut on the row");
    assert!(
        (shortcut.center().y - select.center().y).abs() < select.height() / 2.0,
        "{shortcut:?} is not on the Select text row"
    );
}

#[test]
fn choosing_select_text_from_the_page_menu_toggles_the_tool() {
    let mut h = Harness::new();
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    h.click_text("Select text");
    h.frames(2, vec![]);
    assert!(h.app.select.tool);
    assert!(
        h.text_rect("Select text").is_none(),
        "the menu stayed open: {:?}",
        h.texts()
    );
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    assert!(checked(&h, "Select text"));
    h.click_text("Select text");
    h.frames(2, vec![]);
    assert!(!h.app.select.tool);
}

#[test]
fn the_page_menu_puts_the_links_above_rotation() {
    let mut h = Harness::new();
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    let link = h
        .text_rect("Copy link to page")
        .expect("no Copy link entry");
    let markdown = h
        .text_rect("Copy Markdown link to page")
        .expect("no Copy Markdown link entry");
    let rotation = turn_entry(&h).expect("no Rotate page entry");
    assert!(link.max.y <= markdown.min.y, "{link:?} over {markdown:?}");
    assert!(
        markdown.max.y <= rotation.min.y,
        "{markdown:?} over {rotation:?}"
    );
    assert!(h.text_rect("0°").is_none(), "the angles are in the submenu");
}

#[test]
fn the_page_menu_repeats_the_view_toggles() {
    let mut h = Harness::new();
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    h.frames(3, vec![]);
    assert!(
        h.text_rect("View mode").is_none(),
        "the entry is still there"
    );
    let row = ViewMode::ALL
        .iter()
        .map(|mode| h.widget_rect(crate::rotation_menu::view_mode_button_id(*mode)))
        .fold(Rect::NOTHING, |row, button| row.union(button));
    let mut last = row;
    for label in [
        "Continuous",
        "Dual page",
        "Odd pages left",
        "Gapless mode",
        "Scale to fit",
    ] {
        let entry = h.text_rect(label).unwrap_or_else(|| panic!("no {label}"));
        assert!(last.max.y <= entry.min.y, "{label} not below the last");
        last = entry;
    }
    let rotation = turn_entry(&h).expect("no Rotate page entry");
    assert!(
        last.max.y <= rotation.min.y,
        "{rotation:?} above the toggles"
    );
}

#[test]
fn the_page_menus_view_toggles_take_effect() {
    let mut h = Harness::new();
    assert!(!h.app.view.dual() && h.app.view.continuous());
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    h.click_text("Dual page");
    h.frames(2, vec![]);
    assert!(h.app.view.dual(), "Dual page did nothing");
    assert!(!h.app.transforms.scale_to_fit());
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    h.click_text("Scale to fit");
    h.frames(2, vec![]);
    assert!(h.app.transforms.scale_to_fit(), "Scale to fit did nothing");
}

#[test]
fn the_page_menus_view_toggles_show_the_checks() {
    let mut h = Harness::new();
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    assert!(checked(&h, "Continuous"));
    assert!(!checked(&h, "Dual page"));
    assert!(checked(&h, "Odd pages left"));
    assert!(!checked(&h, "Gapless mode"));
    assert!(!checked(&h, "Scale to fit"));
    h.click(screen_pos(&h, 0, 500.0, 700.0));
    h.frames(2, vec![]);
    h.app.view.apply(Action::ToggleGapless);
    h.frames(2, vec![]);
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    assert!(checked(&h, "Gapless mode"));
}

#[test]
fn the_view_mode_icons_sit_in_a_row() {
    let mut h = Harness::new();
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    h.frames(3, vec![]);
    let at = |mode| h.widget_rect(crate::rotation_menu::view_mode_button_id(mode));
    let single_paged = at(ViewMode {
        dual: false,
        continuous: false,
    });
    let spread_paged = at(ViewMode {
        dual: true,
        continuous: false,
    });
    let single_cont = at(ViewMode {
        dual: false,
        continuous: true,
    });
    let spread_cont = at(ViewMode {
        dual: true,
        continuous: true,
    });
    // One row: single paged, spread paged, single continuous, spread
    // continuous.
    let y = single_paged.center().y;
    for rect in [single_paged, spread_paged, single_cont, spread_cont] {
        assert!((rect.center().y - y).abs() < 0.5, "{rect:?}");
    }
    assert!(single_paged.max.x < spread_paged.min.x);
    assert!(spread_paged.max.x < single_cont.min.x);
    assert!(single_cont.max.x < spread_cont.min.x);
    // The row is inset to the labels, not their check marks.
    let label = h.text_rect("Continuous").expect("no Continuous label");
    assert!(
        (single_paged.left() - label.left()).abs() < 0.5,
        "the row starts at {}, the labels at {}",
        single_paged.left(),
        label.left()
    );
}

/// The stroked page rectangles painted into `mode`'s View mode button.
fn drawn_page_rects(h: &Harness, mode: ViewMode) -> Vec<Rect> {
    let button = h.widget_rect(crate::rotation_menu::view_mode_button_id(mode));
    fn collect(shape: &egui::Shape, button: Rect, out: &mut Vec<Rect>) {
        match shape {
            egui::Shape::Rect(rect) if rect.stroke.width > 0.0 => {
                if button.contains(rect.rect.center()) {
                    out.push(rect.rect);
                }
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, button, out)),
            _ => {}
        }
    }
    let mut pages = Vec::new();
    h.shapes
        .iter()
        .for_each(|c| collect(&c.shape, button, &mut pages));
    pages
}

#[test]
fn the_paged_icons_sit_at_the_top_like_the_continuing_ones() {
    let mut h = Harness::new();
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    h.frames(3, vec![]);
    for (paged, continuing) in [
        (
            ViewMode {
                dual: false,
                continuous: false,
            },
            ViewMode {
                dual: false,
                continuous: true,
            },
        ),
        (
            ViewMode {
                dual: true,
                continuous: false,
            },
            ViewMode {
                dual: true,
                continuous: true,
            },
        ),
    ] {
        let paged = drawn_page_rects(&h, paged);
        let continuing = drawn_page_rects(&h, continuing);
        assert_eq!(paged.len(), continuing.len(), "{paged:?} vs {continuing:?}");
        for (without, with) in paged.iter().zip(&continuing) {
            assert!(
                (without.top() - with.top()).abs() < 0.5,
                "a paged icon sits at {}, a continuing one at {}",
                without.top(),
                with.top()
            );
        }
    }
}

#[test]
fn choosing_a_view_mode_sets_both_axes() {
    let mut h = Harness::new();
    for mode in ViewMode::ALL {
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        h.click_id(crate::rotation_menu::view_mode_button_id(mode));
        h.frames(2, vec![]);
        assert_eq!(
            (h.app.view.dual(), h.app.view.continuous()),
            (mode.dual, mode.continuous),
            "{mode:?}"
        );
        assert!(
            h.ctx
                .read_response(crate::rotation_menu::view_mode_button_id(mode))
                .is_none(),
            "the menu stayed open"
        );
    }
}

#[test]
fn switching_to_continuous_from_the_page_menu_keeps_the_page() {
    let mut h = Harness::new();
    // Spread, one spread at a time, a few spreads in.
    h.press(egui::Key::D, Modifiers::NONE);
    h.press(egui::Key::C, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.view.dual() && !h.app.view.continuous());
    for _ in 0..3 {
        h.press(egui::Key::PageDown, Modifiers::NONE);
    }
    h.frames(2, vec![]);
    let before = h.centre().page;
    assert!(before >= 4, "only reached page {before}");
    h.right_click(screen_pos(&h, before, 306.0, 300.0));
    h.click_id(crate::rotation_menu::view_mode_button_id(ViewMode {
        dual: true,
        continuous: true,
    }));
    h.frames(2, vec![]);
    assert!(h.app.view.continuous(), "the mode did not change");
    assert_eq!(h.centre().page, before, "the reader was sent back");
}

#[test]
fn a_view_toggle_from_a_thumbnail_menu_takes_effect() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    assert!(!h.app.view.dual());
    h.right_click(drawn_card(&h, 2).center());
    h.click_text("Dual page");
    h.frames(2, vec![]);
    assert!(h.app.view.dual(), "Dual page did nothing");
}

#[test]
fn a_view_mode_from_a_thumbnail_menu_lays_the_pages_out() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    h.right_click(drawn_card(&h, 2).center());
    h.click_id(crate::rotation_menu::view_mode_button_id(ViewMode {
        dual: true,
        continuous: false,
    }));
    h.frames(2, vec![]);
    assert!(h.app.view.dual());
    assert!(!h.app.view.continuous());
}

#[test]
fn the_link_entries_show_their_shortcuts() {
    let mut h = Harness::new();
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    let (link, markdown) = if cfg!(target_os = "macos") {
        ("⌘L", "⇧⌘L")
    } else {
        ("Ctrl+L", "Shift+Ctrl+L")
    };
    let texts = h.texts();
    assert!(texts.iter().any(|t| t == link), "{texts:?}");
    assert!(texts.iter().any(|t| t == markdown), "{texts:?}");
}

#[test]
fn the_angles_are_right_aligned_with_their_marks_on_the_left() {
    let mut h = Harness::new();
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    open_rotation(&mut h);
    let angles: Vec<Rect> = ANGLES
        .iter()
        .map(|angle| h.text_rect(angle).unwrap_or_else(|| panic!("no {angle}")))
        .collect();
    let right = angles[0].max.x;
    for (angle, rect) in ANGLES.iter().zip(&angles) {
        assert!(
            (rect.max.x - right).abs() < 0.5,
            "{angle} ends at {}, not {right}",
            rect.max.x
        );
    }
    let beside: Vec<(Rect, Rect)> = angles
        .iter()
        .map(|angle| {
            let (mark, _) = mark_beside(&h, *angle).expect("no mark beside an angle");
            (mark, *angle)
        })
        .collect();
    let left = beside[0].0.min.x;
    for (mark, angle) in &beside {
        assert!(
            (mark.min.x - left).abs() < 0.5,
            "a mark starts at {}, not {left}",
            mark.min.x
        );
        assert!(mark.max.x < angle.min.x, "{mark:?} not left of {angle:?}");
    }
}

/// Markdown in chapters, three headings to each: "Chapter n", then
/// "Part n.1" right below it, and "Part n.2" after twenty paragraphs.
fn chapters(count: usize) -> PdfBytes {
    let filler = "Some words that say nothing much about anything at all.\n\n".repeat(20);
    let text: String = (1..=count)
        .map(|n| format!("# Chapter {n}\n\n## Part {n}.1\n\n{filler}## Part {n}.2\n\n{filler}"))
        .collect();
    markdown_bytes(&text)
}

/// A [`typeset_harness`] on `bytes` as "Some Book.md", with a linker.
fn linked_text(bytes: &PdfBytes, preset: PresetId, dir: &std::path::Path) -> Harness {
    let (mut h, _) = typeset_harness(bytes, &feed(), preset, dir);
    h.app.name = "Some Book.md".into();
    h.app.link_path = Some("/b/Some Book.md".into());
    let linker = noido_render::Linker::start(
        h.app.source_engine().unwrap(),
        bytes.clone(),
        h.app.transforms.clone(),
        Box::new(|| {}),
    );
    let pages = h.app.view.layout().page_count();
    h.app.links.set_linker(linker, pages);
    h.until(|h| h.app.links.outline_replies() > 0);
    h
}

/// What copying gives for `page`: the link and the Markdown link.
fn copied_from(h: &mut Harness, page: usize) -> [String; 2] {
    h.copied.clear();
    let app = &mut h.app;
    let _ = h.ctx.run_ui(RawInput::default(), |ui| {
        app.copy_page_link(ui.ctx(), page, false);
        app.copy_page_link(ui.ctx(), page, true);
        ui.ctx().output(|o| {
            for command in &o.commands {
                if let egui::OutputCommand::CopyText(text) = command {
                    h.copied.push(text.clone());
                }
            }
        });
    });
    std::mem::take(&mut h.copied).try_into().unwrap()
}

#[test]
fn a_link_copied_from_text_that_reflows_has_its_place() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = linked_text(&chapters(4), PresetId::pocketbook(), dir.path());
    let mut headings = std::collections::BTreeSet::new();
    for page in 0..h.app.view.layout().page_count() {
        let at = h.app.locations.page_start(page).unwrap();
        let [plain, markdown] = copied_from(&mut h, page);
        let link = format!(
            "noido:///b/Some%20Book.md#page={}&at={}.{}",
            page + 1,
            at.part,
            at.char
        );
        assert_eq!(plain, link);
        // The last heading at or above the page's first line.
        let tree = h.app.links.outline.as_ref().unwrap();
        let first = h.app.locations.runs_on(page).next().unwrap().1;
        let heading = (0..12)
            .rfind(|&entry| match tree.target(entry) {
                Some(noido_engine::LinkTarget::Internal(to)) => {
                    (to.page, to.y.unwrap()) <= (page, first.top)
                }
                other => panic!("{other:?}"),
            })
            .map(|entry| tree.title(entry).to_owned())
            .unwrap();
        assert_eq!(markdown, format!("[Some Book, {heading}]({link})"));
        headings.insert(heading);
    }
    assert!(headings.len() > 4, "{headings:?}");
}

/// A copied link opens at what the page it was copied from showed: that
/// page in the same preset, and its first line in another.
#[test]
fn a_copied_link_opens_at_the_text_it_was_copied_from() {
    let dirs = [(); 3].map(|()| tempfile::TempDir::new().unwrap());
    let bytes = numbered_markdown(600);
    let mut from = linked_text(&bytes, PresetId::pocketbook(), dirs[0].path());
    let mut same = linked_text(&bytes, PresetId::pocketbook(), dirs[1].path());
    let mut other = linked_text(&bytes, PresetId::a4(), dirs[2].path());
    for page in [1, 5, 9] {
        let [link, _] = copied_from(&mut from, page);
        let target = noido_core::parse_argument(link.as_ref()).unwrap().target;
        same.app.arrive_at(target.clone());
        same.frames(2, vec![]);
        assert_eq!(same.app.current_page(), Some(page));
        let at = from.app.locations.page_start(page).unwrap();
        assert_eq!(
            same.app.view.first_in_view(&same.app.locations).unwrap().0,
            at
        );
        other.app.arrive_at(target);
        other.frames(2, vec![]);
        assert_eq!(other.app.current_page(), Some(page_with(&other, at)));
        assert!(shows(&other, at));
    }
}

/// Pictures and covers have a place too, and every link from an EPUB
/// comes back to its page.
#[test]
fn links_from_an_epub_come_back_to_their_pages() {
    for file in ["book.epub", "book2.epub", "images.epub"] {
        let dir = tempfile::TempDir::new().unwrap();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let bytes = std::fs::read(path.join("../../../fixtures").join(file)).unwrap();
        let mut h = linked_text(&PdfBytes::from(bytes), PresetId::pocketbook(), dir.path());
        for page in (0..h.app.view.layout().page_count()).rev() {
            let [link, markdown] = copied_from(&mut h, page);
            assert!(link.contains("&at="), "{file}: {link}");
            assert!(markdown.ends_with(&format!("]({link})")), "{markdown}");
            let target = noido_core::parse_argument(link.as_ref()).unwrap().target;
            h.app.arrive_at(target);
            h.frames(2, vec![]);
            assert_eq!(h.app.current_page(), Some(page), "{file}: {link}");
        }
    }
}

#[test]
fn a_page_of_text_with_no_heading_before_it_is_copied_with_the_title() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = linked_text(&numbered_markdown(100), PresetId::a4(), dir.path());
    let [_, markdown] = copied_from(&mut h, 1);
    assert!(markdown.starts_with("[Some Book](noido:///"), "{markdown}");
}

/// The outline of the old layout has the headings on its pages.
#[test]
fn a_link_copied_before_the_outline_is_read_has_only_the_title() {
    let dir = tempfile::TempDir::new().unwrap();
    let bytes = chapters(4);
    let mut h = linked_text(&bytes, PresetId::pocketbook(), dir.path());
    let [_, markdown] = copied_from(&mut h, 3);
    assert!(markdown.starts_with("[Some Book, "), "{markdown}");
    let linker = noido_render::Linker::start(
        h.app.source_engine().unwrap(),
        bytes,
        h.app.transforms.clone(),
        Box::new(|| {}),
    );
    let pages = h.app.view.layout().page_count();
    h.app.links.set_linker(linker, pages);
    let [_, markdown] = copied_from(&mut h, 3);
    assert!(markdown.starts_with("[Some Book](noido:///"), "{markdown}");
    h.until(|h| h.app.links.outline_replies() > 0);
    let [_, markdown] = copied_from(&mut h, 3);
    assert!(markdown.starts_with("[Some Book, "), "{markdown}");
}

#[test]
fn copying_from_the_page_menu_uses_the_page_it_was_opened_on() {
    let mut h = Harness::build(|app| {
        app.with_name("Some Book.pdf".into())
            .with_link_path("/b/Some Book.pdf".into())
    });
    h.press(egui::Key::D, Modifiers::NONE);
    h.frames(2, vec![]);
    // The click is on the right-hand page of the second spread, not
    // the page the reader is centred on.
    let page = 2;
    assert_ne!(h.centre().page, page);
    let at = screen_pos(&h, page, 306.0, 300.0);
    h.right_click(at);
    h.click_text("Copy link to page");
    h.frames(2, vec![]);
    h.right_click(at);
    h.click_text("Copy Markdown link to page");
    h.frames(2, vec![]);
    let number = page + 1;
    assert_eq!(
        h.copied,
        vec![
            format!("noido:///b/Some%20Book.pdf#page={number}"),
            format!("[Some Book, p. {number}](noido:///b/Some%20Book.pdf#page={number})"),
        ]
    );
}

#[test]
fn the_rotation_menus_mark_is_the_label_colour_made_solid() {
    for mode in [egui::ThemePreference::Dark, egui::ThemePreference::Light] {
        let mut h = Harness::new();
        crate::theme::install_preset(&h.ctx, "macos-tahoe");
        h.ctx.set_theme(mode);
        h.frames(2, vec![]);
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        open_rotation(&mut h);
        let label = h.text_rect("0°").expect("no 0°");
        let (_, colour) = mark_beside(&h, label).expect("no mark beside 0°");
        assert_eq!(
            colour,
            h.text_color("0°").expect("no 0°").to_opaque(),
            "{mode:?}"
        );
    }
}

// ---- The highlighted menu row ----

/// The themes the desktops noido runs on give it.
const DESKTOPS: [&str; 5] = [
    "adwaita",
    "kde-breeze",
    "macos-monterey",
    "macos-tahoe",
    "windows-11",
];

/// The key drawn beside the entry for `action`.
fn key_of(h: &Harness, action: Action) -> String {
    let platform = if cfg!(target_os = "macos") {
        noido_core::Platform::Mac
    } else {
        noido_core::Platform::Other
    };
    let press = h.app.keymap.key_for(action).expect("the action has a key");
    noido_core::shortcut_label(press, platform)
}

/// Moves the pointer to the middle of `label`'s row.
fn point_at(h: &mut Harness, label: &str) {
    let rect = h.text_rect(label).unwrap_or_else(|| panic!("no {label}"));
    h.frames(1, vec![Event::PointerMoved(rect.center())]);
    h.frames(2, vec![]);
}

/// A window with a recent file under `theme`, in `mode`.
fn themed(theme: &crate::theme::Theme, mode: egui::Theme) -> Harness {
    let mut h = recent_harness(&["/papers/a.pdf"]);
    theme.install(&h.ctx);
    h.ctx.set_theme(mode);
    h.frames(2, vec![]);
    h
}

/// Opens the page menu, or the title bar's.
fn open_either(h: &mut Harness, page_menu: bool) {
    if page_menu {
        open_page_menu(h);
    } else {
        open_menu(h);
        faded_in(h);
    }
}

/// Runs `check` on every desktop's theme, light and dark.
fn on_every_desktop(check: impl Fn(&crate::theme::Theme, egui::Theme, &str)) {
    for name in DESKTOPS {
        let theme = crate::theme::Theme::preset(name).expect(name);
        for mode in [egui::Theme::Light, egui::Theme::Dark] {
            check(&theme, mode, &format!("{name}, {mode:?}"));
        }
    }
}

/// The entries every test below points at: one that is checked, one
/// that isn't and one that can't be, with their keys.
fn some_entries(h: &Harness) -> [(&'static str, String); 3] {
    [
        ("Continuous", key_of(h, Action::ToggleContinuous)),
        ("Gapless mode", key_of(h, Action::ToggleGapless)),
        ("Fit width", key_of(h, Action::FitWidth)),
    ]
}

/// Accents macOS gives in light and dark mode, and white or black,
/// whichever the text on them is.
fn on_every_accent(check: impl Fn(&crate::theme::Theme, egui::Theme, Color32, Color32, &str)) {
    let (white, black) = (Color32::WHITE, Color32::BLACK);
    for (accent, light, dark, ink) in [
        ("yellow", (0xe1, 0xac, 0x15), (0xd1, 0x9e, 0x00), black),
        ("green", (0x4d, 0xa0, 0x33), (0x43, 0x93, 0x2a), white),
        ("orange", (0xd9, 0x6b, 0x0a), (0xc9, 0x60, 0x03), white),
    ] {
        let rgba = |(r, g, b)| native_theme::Rgba::rgb(r, g, b);
        let theme = crate::theme::Theme::preset("macos-tahoe")
            .unwrap()
            .with_accent(rgba(light), rgba(dark));
        for (mode, (r, g, b)) in [(egui::Theme::Light, light), (egui::Theme::Dark, dark)] {
            let fill = Color32::from_rgb(r, g, b);
            check(&theme, mode, fill, ink, &format!("{accent}, {mode:?}"));
        }
    }
}

/// The rows of the menu that is open, and of the submenu behind
/// `opener`: `label` at rest and under the pointer, then `inner` in
/// both, then the opener while its submenu is open.
fn rows_of_a_menu(h: &mut Harness, label: &str, opener: &str, inner: &str) -> [Row; 5] {
    let key = key_of(h, Action::ToggleContinuous);
    let resting = row(h, label, &key);
    point_at(h, label);
    let lit = row(h, label, &key);
    let entry = h.text_rect(opener).unwrap_or_else(|| panic!("no {opener}"));
    h.click(entry.center());
    faded_in(h);
    let inner_resting = row(h, inner, "");
    point_at(h, inner);
    let inner_lit = row(h, inner, "");
    [resting, lit, inner_resting, inner_lit, row(h, opener, "")]
}

/// The same rows of the title bar's menu and of the page menu.
fn rows_of_both_menus(theme: &crate::theme::Theme, mode: egui::Theme) -> [[Row; 5]; 2] {
    let mut h = themed(theme, mode);
    open_menu(&mut h);
    faded_in(&mut h);
    let title_bar = rows_of_a_menu(&mut h, "Continuous", "Open Recent", "a.pdf");
    let mut h = themed(theme, mode);
    open_page_menu(&mut h);
    let page = rows_of_a_menu(&mut h, "Continuous", "Rotate page", "90°");
    [title_bar, page]
}

#[test]
fn both_menus_draw_their_rows_in_the_same_colours() {
    on_every_desktop(|theme, mode, name| {
        let [title_bar, page] = rows_of_both_menus(theme, mode);
        assert_eq!(page, title_bar, "{name}");
    });
    on_every_accent(|theme, mode, fill, _, name| {
        let [title_bar, page] = rows_of_both_menus(theme, mode);
        assert_eq!(page, title_bar, "{name}");
        assert_eq!((page[1].fill, page[3].fill), (fill, fill), "{name}");
    });
}

/// The same menu opens on a thumbnail and on a pin card.
#[test]
fn the_menu_on_a_card_has_the_menus_highlight() {
    for mut h in [sidebar_on(Arc::new(BlankEngine)), pinned_on(&[2])] {
        let theme = crate::theme::Theme::preset("macos-tahoe").unwrap();
        theme.install(&h.ctx);
        h.ctx.set_theme(egui::Theme::Light);
        h.frames(2, vec![]);
        h.right_click(drawn_card(&h, 2).center());
        faded_in(&mut h);
        point_at(&mut h, "Copy link to page");
        let lit = row(&h, "Copy link to page", "");
        assert_eq!(lit.fill, theme.palette(egui::Theme::Light).menu_hover);
    }
}

#[test]
fn a_highlighted_row_of_the_title_bars_menu_can_be_read() {
    on_every_desktop(|theme, mode, name| {
        let mut h = themed(theme, mode);
        open_menu(&mut h);
        faded_in(&mut h);
        for (label, key) in some_entries(&h) {
            let at_rest = row(&h, label, &key);
            point_at(&mut h, label);
            let row = row(&h, label, &key);
            assert_ne!(row.fill, at_rest.fill, "{name}, {label}: no highlight");
            assert_eq!(row.mark.is_some(), label == "Continuous", "{name}, {label}");
            assert!(row.least() >= 4.5, "{name}, {label}: {row:?}");
            h.frames(2, vec![Event::PointerMoved(pos2(2.0, 2.0))]);
        }
    });
}

#[test]
fn a_highlighted_row_of_the_page_menu_can_be_read() {
    on_every_desktop(|theme, mode, name| {
        let mut h = themed(theme, mode);
        open_page_menu(&mut h);
        let [continuous, gapless, _] = some_entries(&h);
        let copy = ("Copy link to page", key_of(&h, Action::CopyLink));
        for (label, key) in [continuous, gapless, copy] {
            let at_rest = row(&h, label, &key);
            point_at(&mut h, label);
            let row = row(&h, label, &key);
            assert_ne!(row.fill, at_rest.fill, "{name}, {label}: no highlight");
            assert_eq!(row.mark.is_some(), label == "Continuous", "{name}, {label}");
            assert!(row.least() >= 4.5, "{name}, {label}: {row:?}");
            assert_eq!(row.shortcut, Some(row.label), "{name}, {label}");
            h.frames(2, vec![Event::PointerMoved(pos2(2.0, 2.0))]);
        }
    });
}

/// The accent fills the row on macOS. White stays on it down to 3:1, as
/// it does on a selected row of the sidebar.
#[test]
fn a_highlighted_row_on_another_accent_can_be_read() {
    on_every_accent(|theme, mode, fill, ink, name| {
        for page_menu in [false, true] {
            let mut h = themed(theme, mode);
            open_either(&mut h, page_menu);
            let key = key_of(&h, Action::ToggleContinuous);
            point_at(&mut h, "Continuous");
            let row = row(&h, "Continuous", &key);
            let want = Row {
                fill,
                label: ink,
                mark: Some(ink),
                shortcut: Some(ink),
            };
            assert_eq!(row, want, "{name}, page {page_menu}");
            assert!(row.least() >= 3.0, "{name}, page {page_menu}: {row:?}");
        }
    });
}

/// At rest the shortcut is muted and the label isn't: no highlight.
#[test]
fn a_menu_row_at_rest_has_a_muted_shortcut() {
    on_every_desktop(|theme, mode, name| {
        let mut h = themed(theme, mode);
        let muted = theme.palette(mode).muted;
        open_menu(&mut h);
        faded_in(&mut h);
        let key = key_of(&h, Action::FitWidth);
        assert_eq!(h.text_color(&key), Some(muted), "{name}");
    });
}

/// The fill and the text change in the same frame, whichever that is.
#[test]
fn a_menu_rows_text_and_fill_change_in_one_frame() {
    let theme = crate::theme::Theme::preset("macos-tahoe").unwrap();
    for (mode, page_menu) in [
        (egui::Theme::Light, false),
        (egui::Theme::Dark, false),
        (egui::Theme::Light, true),
        (egui::Theme::Dark, true),
    ] {
        let mut h = themed(&theme, mode);
        open_either(&mut h, page_menu);
        let mut entries = some_entries(&h).to_vec();
        if page_menu {
            // Fitting the width is not in it.
            entries.pop();
        }
        let resting: Vec<Row> = entries.iter().map(|(l, k)| row(&h, l, k)).collect();
        let mut lit = Vec::new();
        for (label, key) in &entries {
            point_at(&mut h, label);
            lit.push(row(&h, label, key));
        }
        for (label, _) in entries.iter().rev() {
            let to = h.text_rect(label).unwrap().center();
            for events in [vec![Event::PointerMoved(to)], vec![], vec![]] {
                h.frames(1, events);
                for (i, (label, key)) in entries.iter().enumerate() {
                    let now = row(&h, label, key);
                    assert!(
                        now == resting[i] || now == lit[i],
                        "{mode:?}, page {page_menu}, {label}: {now:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_menu_row_reached_with_the_keyboard_can_be_read() {
    on_every_desktop(|theme, mode, name| {
        let lit = [false, true].map(|page_menu| {
            let mut h = themed(theme, mode);
            open_either(&mut h, page_menu);
            let [(label, key), ..] = some_entries(&h);
            let at_rest = row(&h, label, &key);
            let mut reached = None;
            for _ in 0..40 {
                h.press(egui::Key::ArrowDown, Modifiers::NONE);
                h.frames(2, vec![]);
                // The menu scrolls to the entry in a low window.
                let now = row(&h, label, &key);
                if now.fill != at_rest.fill {
                    reached = Some(now);
                    break;
                }
            }
            let row = reached.unwrap_or_else(|| panic!("{name}: {label} not reached"));
            assert!(row.least() >= 4.5, "{name}, page {page_menu}: {row:?}");
            assert_eq!(row.shortcut, Some(row.label), "{name}, page {page_menu}");
            row
        });
        assert_eq!(lit[0], lit[1], "{name}");
    });
}

#[test]
fn a_submenus_rows_and_the_entry_that_opened_it_can_be_read() {
    on_every_desktop(|theme, mode, name| {
        let mut h = themed(theme, mode);
        open_menu(&mut h);
        faded_in(&mut h);
        let at_rest = row(&h, "Open Recent", "");
        open_recent(&mut h);
        faded_in(&mut h);
        for label in ["a.pdf", "Clear recent"] {
            let resting = row(&h, label, "");
            point_at(&mut h, label);
            let lit = row(&h, label, "");
            assert_ne!(lit.fill, resting.fill, "{name}, {label}: no highlight");
            assert_eq!(lit.mark, None, "{name}, {label}");
            assert!(lit.least() >= 4.5, "{name}, {label}: {lit:?}");
        }
        let open = row(&h, "Open Recent", "");
        assert_ne!(open.fill, at_rest.fill, "{name}: not shown open");
        assert_eq!(open.mark, None, "{name}");
        assert!(open.least() >= 4.5, "{name}, open: {open:?}");

        let mut h = themed(theme, mode);
        open_page_menu(&mut h);
        open_rotation(&mut h);
        faded_in(&mut h);
        for label in ["0°", "90°"] {
            point_at(&mut h, label);
            let lit = row(&h, label, "");
            assert_eq!(lit.mark.is_some(), label == "0°", "{name}, {label}");
            assert!(lit.least() >= 4.5, "{name}, {label}: {lit:?}");
        }
        let open = row(&h, "Rotate page", "");
        assert_eq!(open.mark, None, "{name}");
        assert!(open.least() >= 4.5, "{name}, open: {open:?}");
    });
}

/// The accent fills the entry of an open submenu on Windows, with the
/// same white text whatever the accent.
#[test]
fn the_entry_of_an_open_submenu_can_be_read_on_a_light_accent() {
    let yellow = native_theme::Rgba::rgb(0xff, 0xb9, 0x00);
    let theme = crate::theme::Theme::preset("windows-11")
        .unwrap()
        .with_checked_fill(yellow, yellow);
    for mode in [egui::Theme::Light, egui::Theme::Dark] {
        let mut h = themed(&theme, mode);
        open_menu(&mut h);
        open_recent(&mut h);
        faded_in(&mut h);
        point_at(&mut h, "a.pdf");
        let recent = row(&h, "Open Recent", "");
        let mut h = themed(&theme, mode);
        open_page_menu(&mut h);
        open_rotation(&mut h);
        faded_in(&mut h);
        point_at(&mut h, "90°");
        for open in [recent, row(&h, "Rotate page", "")] {
            assert_eq!(open.fill, Color32::from_rgb(0xff, 0xb9, 0x00), "{mode:?}");
            assert!(open.least() >= 3.0, "{mode:?}: {open:?}");
        }
    }
}

#[test]
fn a_disabled_menu_row_does_not_light_up() {
    on_every_desktop(|theme, mode, name| {
        let mut h = themed(theme, mode);
        h.app.set_recent(vec![]);
        open_menu(&mut h);
        faded_in(&mut h);
        let resting = row(&h, "Open Recent", "");
        point_at(&mut h, "Open Recent");
        assert_eq!(row(&h, "Open Recent", ""), resting, "{name}");
        // The page has no text to put a note in.
        let mut h = themed(theme, mode);
        open_page_menu(&mut h);
        let resting = row(&h, "Add note here", "");
        point_at(&mut h, "Add note here");
        assert_eq!(row(&h, "Add note here", ""), resting, "{name}");
    });
}

/// The icons take their colour from the look that fills them.
#[test]
fn a_highlighted_view_mode_icon_can_be_read() {
    fn strokes(shape: &egui::Shape, inside: Rect, out: &mut Vec<Color32>) {
        match shape {
            egui::Shape::Rect(r) if inside.contains_rect(r.rect) && r.stroke.width > 0.0 => {
                out.push(r.stroke.color);
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| strokes(s, inside, out)),
            _ => {}
        }
    }
    on_every_desktop(|theme, mode, name| {
        let mut h = themed(theme, mode);
        open_page_menu(&mut h);
        for view_mode in ViewMode::ALL {
            let id = crate::rotation_menu::view_mode_button_id(view_mode);
            let rect = h.widget_rect(id);
            h.frames(1, vec![Event::PointerMoved(rect.center())]);
            h.frames(2, vec![]);
            let mut inks = Vec::new();
            for clipped in &h.shapes {
                strokes(&clipped.shape, rect.shrink(1.0), &mut inks);
            }
            assert!(!inks.is_empty(), "{name}, {view_mode:?}: no icon");
            let fill = fill_at(&h, rect.left_top() + vec2(6.0, 6.0));
            for ink in inks {
                let contrast = crate::theme::contrast(fill.blend(ink), fill);
                assert!(contrast >= 3.0, "{name}, {view_mode:?}: {contrast}");
            }
        }
    });
}

/// The chosen icon has the accent; one pointed at must not look chosen,
/// as it would with the menu's own highlight.
#[test]
fn a_view_mode_icon_pointed_at_is_told_from_the_chosen_one() {
    let fills = |theme: &crate::theme::Theme, mode| {
        let mut h = themed(theme, mode);
        open_page_menu(&mut h);
        let chosen = h.app.view.view_mode();
        let other = ViewMode::ALL.into_iter().find(|m| *m != chosen).unwrap();
        let [chosen, other] = [chosen, other].map(|mode| {
            let id = crate::rotation_menu::view_mode_button_id(mode);
            h.widget_rect(id).left_top() + vec2(6.0, 6.0)
        });
        let resting = fill_at(&h, other);
        h.frames(1, vec![Event::PointerMoved(other)]);
        h.frames(2, vec![]);
        let pointed = fill_at(&h, other);
        assert_ne!(pointed, resting, "no highlight");
        (fill_at(&h, chosen), pointed)
    };
    on_every_desktop(|theme, mode, name| {
        let (chosen, pointed) = fills(theme, mode);
        assert_ne!(chosen, pointed, "{name}");
    });
    // macOS's own accent, blue, is among the desktops' themes.
    on_every_accent(|theme, mode, accent, _, name| {
        let (chosen, pointed) = fills(theme, mode);
        assert_eq!(chosen, accent, "{name}");
        assert_ne!(pointed, accent, "{name}");
    });
}

#[test]
fn the_rotation_entry_opens_the_angles() {
    let mut h = Harness::new();
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    assert!(!offers_angles(&h), "the angles showed before the entry");
    open_rotation(&mut h);
    assert_eq!(h.app.transforms.get(0).rotation, Rotation::R0);
    assert!(offers_angles(&h), "{:?}", h.texts());
}

#[test]
fn the_turn_entry_names_the_pages_current_angle() {
    for (rotation, label) in [
        (Rotation::R0, "Rotate page"),
        (Rotation::R90, "Rotate page (90°)"),
        (Rotation::R180, "Rotate page (180°)"),
        (Rotation::R270, "Rotate page (270°)"),
    ] {
        // A fresh harness each time: a menu left open would swallow the
        // next right-click, and closing it by clicking a page point can
        // land on the menu itself, whose place moves with the angle.
        let mut h = Harness::new();
        h.app.set_rotation(0, rotation);
        h.frames(2, vec![]);
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        assert!(
            h.text_rect(label).is_some(),
            "{rotation:?}: no {label:?} in {:?}",
            h.texts()
        );
    }
}

#[test]
fn the_turn_entry_follows_the_page_the_menu_was_opened_on() {
    // The current page is turned, the page under the menu is not.
    let mut h = Harness::new();
    h.app.set_rotation(0, Rotation::R90);
    h.frames(2, vec![]);
    h.right_click(screen_pos(&h, 1, 306.0, 10.0));
    assert_eq!(turn_label(&h).as_deref(), Some("Rotate page"));

    // A thumbnail names its own page's angle, not the current page's.
    let mut h = sidebar_on(Arc::new(BlankEngine));
    h.app.set_rotation(2, Rotation::R90);
    h.frames(2, vec![]);
    h.right_click(drawn_card(&h, 2).center());
    assert_eq!(turn_label(&h).as_deref(), Some("Rotate page (90°)"));

    // So does a pin.
    let mut h = pinned_on(&[4]);
    h.app.set_rotation(4, Rotation::R90);
    h.frames(2, vec![]);
    h.right_click(drawn_card(&h, 4).center());
    assert_eq!(turn_label(&h).as_deref(), Some("Rotate page (90°)"));
}

#[test]
fn a_click_outside_closes_the_page_menu() {
    let mut h = Harness::new();
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    open_rotation(&mut h);
    assert!(offers_angles(&h));
    // On the page, in the window, left of the menu: a point below the
    // window proves only that a click off the window closes it.
    let entry = h.text_rect("Rotate page").expect("no turn entry");
    let outside = screen_pos(&h, 0, 100.0, 300.0);
    assert!(
        h.app.last_scroll.unwrap().inner.contains(outside),
        "{outside:?} is not in the window"
    );
    assert!(outside.x < entry.left(), "{outside:?} is inside the menu");
    h.click(outside);
    h.frames(2, vec![]);
    assert!(!offers_angles(&h), "{:?}", h.texts());
    assert!(turn_entry(&h).is_none(), "{:?}", h.texts());
    assert_eq!(h.app.transforms.get(0).rotation, Rotation::R0);
}

#[test]
fn right_click_on_a_page_offers_links_and_rotation() {
    let mut h = Harness::new();
    h.right_click(screen_pos(&h, 0, 306.0, 400.0));
    assert!(
        h.text_rect("Copy link to page").is_some(),
        "{:?}",
        h.texts()
    );
    assert!(
        h.text_rect("Copy Markdown link to page").is_some(),
        "{:?}",
        h.texts()
    );
    assert!(turn_entry(&h).is_some(), "{:?}", h.texts());
    assert!(!offers_angles(&h), "{:?}", h.texts());
    open_rotation(&mut h);
    assert!(offers_angles(&h), "{:?}", h.texts());
}

#[test]
fn choosing_an_angle_turns_the_page_under_the_pointer() {
    let mut h = Harness::new();
    h.press(egui::Key::D, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.view.dual());
    // Page 0 alone, then 1|2: the right-hand page of the second spread.
    let at = screen_pos(&h, 2, 306.0, 300.0);
    h.right_click(at);
    open_rotation(&mut h);
    h.click_text("90°");
    h.frames(2, vec![]);
    assert_eq!(h.app.transforms.get(2).rotation, Rotation::R90);
    assert_eq!(h.app.transforms.get(1).rotation, Rotation::R0);
}

#[test]
fn the_current_angle_is_checked() {
    let mut h = Harness::new();
    h.app.set_rotation(0, Rotation::R180);
    h.frames(2, vec![]);
    h.right_click(screen_pos(&h, 0, 300.0, 300.0));
    open_rotation(&mut h);
    assert!(checked(&h, "180°"));
    assert!(!checked(&h, "0°"));
    assert!(!checked(&h, "90°"));
}

#[test]
fn angles_are_absolute() {
    let mut h = Harness::new();
    let pick = |h: &mut Harness, angle: &str| {
        let at = screen_pos(h, 0, 200.0, 200.0);
        h.right_click(at);
        open_rotation(h);
        h.click_text(angle);
        h.frames(2, vec![]);
    };
    pick(&mut h, "90°");
    assert_eq!(h.app.transforms.get(0).rotation, Rotation::R90);
    pick(&mut h, "90°");
    assert_eq!(h.app.transforms.get(0).rotation, Rotation::R90);
    pick(&mut h, "180°");
    assert_eq!(h.app.transforms.get(0).rotation, Rotation::R180);
    pick(&mut h, "0°");
    assert_eq!(h.app.transforms.get(0).rotation, Rotation::R0);
}

#[test]
fn right_click_on_a_thumbnail_turns_that_page() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    let before = h.centre();
    h.right_click(drawn_card(&h, 2).center());
    open_rotation(&mut h);
    assert!(offers_angles(&h), "{:?}", h.texts());
    h.click_text("270°");
    h.frames(2, vec![]);
    assert_eq!(h.app.transforms.get(2).rotation, Rotation::R270);
    assert_eq!(h.centre().page, before.page);
}

#[test]
fn right_click_on_a_thumbnail_leaves_the_select_tool_out() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    h.right_click(drawn_card(&h, 2).center());
    assert!(
        h.text_rect("Select text").is_none(),
        "the card's menu is about that page: {:?}",
        h.texts()
    );
}

#[test]
fn right_click_on_a_thumbnail_copies_that_pages_link() {
    let mut h = Harness::build_with(Arc::new(BlankEngine), |app| {
        app.with_name("Some Book.pdf".into())
            .with_link_path("/b/Some Book.pdf".into())
    });
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    h.right_click(drawn_card(&h, 2).center());
    h.click_text("Copy link to page");
    h.frames(2, vec![]);
    assert_eq!(h.copied, vec!["noido:///b/Some%20Book.pdf#page=3"]);
}

#[test]
fn right_click_on_a_pin_turns_that_page() {
    let mut h = pinned_on(&[4]);
    h.frames(2, vec![]);
    let before = h.centre();
    h.right_click(drawn_card(&h, 4).center());
    open_rotation(&mut h);
    assert!(offers_angles(&h), "{:?}", h.texts());
    h.click_text("90°");
    h.frames(2, vec![]);
    assert_eq!(h.app.transforms.get(4).rotation, Rotation::R90);
    assert_eq!(h.centre().page, before.page);
}

#[test]
fn right_click_on_a_pin_leaves_the_select_tool_out() {
    let mut h = pinned_on(&[4]);
    h.frames(2, vec![]);
    h.right_click(drawn_card(&h, 4).center());
    assert!(
        h.text_rect("Select text").is_none(),
        "the card's menu is about that page: {:?}",
        h.texts()
    );
}

#[test]
fn right_click_off_the_pages_opens_no_menu() {
    let mut h = Harness::new();
    // Left of page 0, in the desk beside it.
    let page = screen_pos(&h, 0, 0.0, 300.0);
    h.right_click(page - vec2(6.0, 0.0));
    assert!(
        !h.texts().iter().any(|t| t == "Copy link to page"),
        "{:?}",
        h.texts()
    );
    // In the gap between pages 0 and 1.
    let below = screen_pos(&h, 0, 306.0, 792.0);
    h.right_click(below + vec2(0.0, 6.0));
    assert!(
        !h.texts().iter().any(|t| t == "Copy link to page"),
        "{:?}",
        h.texts()
    );
}

#[test]
fn the_pagelet_takes_the_turned_shape_of_its_page() {
    let mut h = pinned_on(&[4]);
    open_pagelet(&mut h, 4);
    let upright = h.app.pagelet_page_rect().unwrap();
    assert!(upright.height() > upright.width(), "{upright:?}");
    h.app.set_rotation(4, Rotation::R90);
    h.frames(4, vec![]);
    assert!(pagelet_on(&h, 4));
    let turned = h.app.pagelet_page_rect().unwrap();
    assert!(turned.width() > turned.height(), "{turned:?}");
    // The panel itself turns, not just the page inside the old box.
    let panel = h.app.pin_preview.as_ref().unwrap().rect;
    assert!(panel.width() > panel.height(), "{panel:?}");
}
