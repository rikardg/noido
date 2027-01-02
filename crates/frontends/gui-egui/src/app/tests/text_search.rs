use super::*;

/// 200 wide, short pages, so several fill the viewport at fit width;
/// records every page rendered.
#[derive(Clone, Default)]
struct WideEngine(Arc<std::sync::Mutex<Vec<usize>>>);

impl WideEngine {
    fn rendered(&self) -> Vec<usize> {
        self.0.lock().unwrap().clone()
    }
}

impl PdfEngine for WideEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(self.clone()))
    }
}

impl Document for WideEngine {
    fn page_count(&self) -> usize {
        200
    }
    fn page_size(&self, _page: usize) -> Result<Size, EngineError> {
        Ok(Size {
            width: 1000.0,
            height: 300.0,
        })
    }
    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        tile: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        self.0.lock().unwrap().push(page);
        BlankDocument.render_tile(page, scale, tile)
    }
}

// ---- Search ----

#[test]
fn opening_extracts_only_visible_pages() {
    let engine = TextEngine::cats();
    let mut h = searching(&engine);
    h.frames(20, vec![]);
    let (_, top) = h.app.view.offset();
    let height = h.app.last_scroll.unwrap().inner.height();
    let visible = h.app.view.layout().visible_pages(top, top + height).len();
    assert!(visible > 0);
    // The opening read covers the visible pages as one batch: wait for the
    // batch, not for its first page, or the count below is a sample.
    h.until(|_| engine.calls() >= visible);
    h.frames(2, vec![]);
    assert_eq!(engine.calls(), visible);
}

/// The harness of [`searching`], keeping only `bytes` of page text.
fn searching_with_text(engine: &TextEngine, bytes: usize) -> Harness {
    let searcher = engine.clone();
    Harness::build_with(Arc::new(engine.clone()), move |app| {
        let transforms = app.transforms.clone();
        app.with_text(Arc::new(searcher), PdfBytes::default(), transforms)
            .with_text_budget(bytes)
    })
}

#[test]
fn first_focus_reads_no_more_than_the_page_shown() {
    let engine = TextEngine::cats();
    let mut h = searching(&engine);
    h.frames(10, vec![]);
    let (_, top) = h.app.view.offset();
    let height = h.app.last_scroll.unwrap().inner.height();
    let visible = h.app.view.layout().visible_pages(top, top + height).len();
    assert!(visible > 0);
    // The batch is waited for, not sampled: a count taken part way through
    // would be overrun by the rest of it during the focus below.
    h.until(|_| engine.calls() >= visible);
    h.frames(2, vec![]);
    let shown = engine.calls();
    assert!(shown < 10, "opening read {shown} pages");
    // The field takes focus to be typed into; the reading is the walk's
    // work, when there is a query.
    focus_search(&mut h);
    h.frames(5, vec![]);
    h.frames(2, vec![]);
    assert_eq!(engine.calls(), shown, "focusing the field read the book");
}

/// Twelve hundred and eighty pages of prose: more text than the budget
/// holds by an order of magnitude.
fn prose() -> TextEngine {
    const LINE: &str = "the quick brown fox jumps over the lazy dog, and then it does it again";
    let page: [&str; 20] = [LINE; 20];
    let pages: Vec<&[&str]> = (0..1_280).map(|_| &page[..]).collect();
    TextEngine::new(&pages)
}

#[test]
fn a_book_read_through_keeps_only_what_the_budget_holds() {
    let engine = prose();
    let mut h = searching_with_text(&engine, 1 << 20);
    h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
    go_to(&mut h, 40);
    h.until(|h| h.centre().page >= 40);
    h.frames(2, vec![]);
    let kept = h.app.session.texts().retained_bytes();
    assert!(
        kept <= 1 << 20,
        "{kept} bytes of text kept after forty pages, on a megabyte budget"
    );
    assert!(kept > 0, "the page on screen has no text");
}

#[test]
fn a_search_leaves_the_app_holding_only_the_page_shown() {
    // The walk's own half — that it reads pages without keeping them —
    // is the text thread's, and the searcher tests pin it. This is the
    // app's: a query does not fill `Texts`, however many pages it reads.
    let engine = prose();
    let mut h = searching_with_text(&engine, 1 << 20);
    search_for(&mut h, "lazy");
    h.frames(2, vec![]);
    assert!(
        engine.calls() > 100,
        "the search read only {} pages",
        engine.calls()
    );
    let kept = h.app.session.texts().retained_bytes();
    assert!(
        kept <= 1 << 20,
        "{kept} bytes of text kept after searching, on a megabyte budget"
    );
    assert!(kept > 0, "the page on screen has no text");
}

#[test]
fn a_copy_of_more_pages_than_the_budget_holds_finishes() {
    let engine = prose();
    // A megabyte holds about eighteen of these pages; the copy spans
    // sixty.
    let mut h = searching_with_text(&engine, 1 << 20);
    h.frames(2, vec![]);
    let selection = noido_core::Selection {
        anchor: noido_core::Spot::At(noido_core::Caret { page: 0, char: 0 }),
        focus: noido_core::Spot::At(noido_core::Caret { page: 60, char: 5 }),
    };
    h.app.select.selection = Some(selection);
    h.frames(1, vec![egui::Event::Copy]);
    // The copy needs every page of the selection at once, so the budget
    // has to give way rather than the copy re-reading for ever.
    h.until(|h| h.app.select.copy_pending.is_none());
    assert!(
        h.app.select.copy_pending.is_none(),
        "the copy of sixty pages never finished"
    );
    assert!(!h.copied.is_empty(), "nothing was copied");
    let calls = engine.calls();
    h.frames(10, vec![]);
    assert_eq!(
        engine.calls(),
        calls,
        "the text thread is still being read after the copy finished"
    );
}

/// The pages beside a selection are asked for in every frame: let go for
/// the budget, they would be read again each time.
#[test]
fn the_pages_beside_a_selection_are_read_once_whatever_the_budget() {
    let mut pages: Vec<&[&str]> = vec![&["a dog"]; 10];
    pages[4] = &["the cat sat"];
    let engine = TextEngine::new(&pages);
    let mut h = searching_with_text(&engine, 1);
    go_to(&mut h, 4);
    let known =
        |h: &Harness, page| matches!(h.app.session.texts().get(page), PageTextState::Known(_));
    h.until(|h| pages_shown(h).all(|page| known(h, page)));
    let shown: Vec<usize> = pages_shown(&h).collect();
    let (first, last) = (shown[0], shown[shown.len() - 1]);
    let at = |page, char| noido_core::Spot::At(Caret { page, char });
    let before = engine.calls();
    h.app.select.selection = Some(noido_core::Selection {
        anchor: at(first, 0),
        focus: at(last, 3),
    });
    // Both are read, and each frame takes in what was.
    h.until(|_| engine.calls() >= before + 2);
    let read = engine.calls();
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.frames(1, vec![]);
    }
    assert_eq!(engine.calls(), read, "read again in an idle window");
    assert!(known(&h, first - 1) && known(&h, last + 1), "let go");
}

#[test]
fn text_of_a_page_out_of_reach_is_let_go() {
    let engine = TextEngine::cats();
    // Room for barely one page: only what is on screen stays.
    let mut h = searching_with_text(&engine, 200);
    h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
    go_to(&mut h, 3);
    h.until(|h| h.centre().page >= 3);
    h.until(|h| matches!(h.app.session.texts().get(3), PageTextState::Known(_)));
    h.frames(2, vec![]);
    assert!(
        matches!(h.app.session.texts().get(0), PageTextState::Unknown),
        "page 1's text stayed with the reader on page {}",
        h.centre().page
    );
    assert!(
        matches!(h.app.session.texts().get(3), PageTextState::Known(_)),
        "the page on screen lost its text"
    );

    // Back to it: read again, since the thread was told to forget it.
    let calls = engine.calls();
    while h.centre().page > 0 {
        h.press(egui::Key::PageUp, Modifiers::NONE);
    }
    h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
    assert!(
        engine.calls() > calls,
        "page 1's text came back without being read again"
    );
}

#[test]
fn reload_brings_new_searcher() {
    let engine = TextEngine::cats();
    let mut h = searching(&engine);
    h.frames(5, vec![]);
    // Let the pages on screen arrive first: a read asked for before the
    // reload can be served after it and look like a new read.
    let arrived = |h: &Harness| {
        let mut visible = pages_shown(h);
        !visible.is_empty()
            && visible.all(|p| matches!(h.app.session.texts().get(p), PageTextState::Known(_)))
    };
    h.until(arrived);
    assert!(arrived(&h), "the pages on screen never got their text");
    let old = engine.calls();
    let new = TextEngine::cats();
    h.reload(Arc::new(new.clone()), recompiled_key());
    // A query is read by the new version's thread; the old one is not
    // asked again.
    search_for(&mut h, "cat");
    assert!(
        new.calls() >= 10,
        "the new version was searched on {} pages",
        new.calls()
    );
    assert_eq!(engine.calls(), old, "the old version was read again");
}

#[test]
fn typing_searches_after_delay() {
    let engine = TextEngine::cats();
    let mut h = searching(&engine);
    focus_search(&mut h);
    h.typed("cat");
    h.frames(5, vec![]);
    assert_eq!(h.app.session.search().searched(), None);
    h.frames(15, vec![]);
    assert_eq!(h.app.session.search().searched(), Some("cat"));
}

#[test]
fn first_hit_is_jumped_to_once() {
    let engine = TextEngine::cats();
    let mut h = searching(&engine);
    search_for(&mut h, "cat");
    assert_eq!(h.app.session.search().hits().len(), 2);
    assert_eq!(h.app.session.search().hits().current(), Some(0));
    assert_eq!(h.app.view.centre_page(), Some(2));
    assert_eq!(h.app.session.search().first(), First::Done);
}

#[test]
fn search_starts_at_current_page() {
    let engine = TextEngine::cats();
    let mut h = searching(&engine);
    go_to(&mut h, 5);
    search_for(&mut h, "cat");
    assert_eq!(h.app.session.search().hits().current(), Some(1));
    assert_eq!(h.app.view.centre_page(), Some(7));
}

#[test]
fn reader_move_cancels_pending_jump() {
    let engine = TextEngine::cats().gated();
    let mut h = searching(&engine);
    focus_search(&mut h);
    h.typed("cat");
    h.frames(20, vec![]);
    assert_eq!(h.app.session.search().searched(), Some("cat"));
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.frames(3, vec![]);
    let offset = h.app.view.offset();
    engine.open_gate();
    h.until(|h| h.app.is_searched());
    h.frames(3, vec![]);
    assert_eq!(h.app.session.search().hits().len(), 2);
    assert_eq!(h.app.view.offset(), offset);
    assert_eq!(h.app.session.search().hits().current(), None);
}

#[test]
fn stale_generation_is_ignored() {
    let engine = TextEngine::cats();
    let mut h = searching(&engine);
    search_for(&mut h, "a");
    h.typed("t");
    h.until(|h| h.app.session.search().searched() == Some("at") && h.app.is_searched());
    // "cat", "sat" on page 2, "cat" on page 7.
    let hits = &h.app.session.search().hits();
    assert_eq!(hits.len(), 3);
    for i in 0..3 {
        assert_eq!(hits.get(i).unwrap().text.range.len(), 2);
    }
}

#[test]
fn typing_keeps_sidebar_hidden_after_f9() {
    let engine = TextEngine::cats();
    let mut h = searching(&engine);
    focus_search(&mut h);
    h.typed("c");
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open);
    h.press(egui::Key::F9, Modifiers::NONE);
    assert!(!h.app.sidebar.open);
    h.typed("a");
    h.frames(20, vec![]);
    assert!(!h.app.sidebar.open);
}

#[test]
fn esc_clears_search_and_keeps_focus() {
    let engine = TextEngine::cats();
    let mut h = searching(&engine);
    search_for(&mut h, "cat");
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(h.app.search, "");
    assert!(h.app.session.search().hits().is_empty());
    assert_eq!(h.app.session.search().searched(), None);
    assert!(h.ctx.text_edit_focused());
    assert!(h.app.sidebar.open);
}

#[test]
fn tabs_show_labels() {
    let h = sidebar_on(Arc::new(BlankEngine));
    let texts = h.texts();
    for label in ["Pages", "Pins", "Outline", "Search"] {
        assert!(texts.iter().any(|t| t == label), "{label}: {texts:?}");
    }
    let rects = h.app.sidebar_view.tab_rects().to_vec();
    assert_eq!(rects.len(), 4);
    // The narrowest width is checked in
    // `four_tabs_fit_their_shares_at_the_narrowest_sidebar`.
    // The active tab is filled with the selection colour.
    let fill = h.ctx.global_style().visuals.selection.bg_fill;
    let (_, pages) = h.app.sidebar_view.tab_rects()[0];
    assert!(h.shapes.iter().any(|c| {
        matches!(&c.shape, egui::Shape::Rect(r) if r.fill == fill && pages.contains_rect(r.rect))
    }));
    let (_, outline) = *h
        .app
        .sidebar_view
        .tab_rects()
        .iter()
        .find(|(tab, _)| *tab == SidebarTab::Outline)
        .expect("an Outline tab");
    assert!(!h.shapes.iter().any(|c| {
        matches!(&c.shape, egui::Shape::Rect(r) if r.fill == fill && outline.contains_rect(r.rect))
    }));
}

#[test]
fn clicking_a_tab_switches() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    click_tab(&mut h, SidebarTab::Outline);
    assert_eq!(h.app.sidebar.tab, SidebarTab::Outline);
    assert_eq!(h.app.sidebar.last, SidebarTab::Outline);
    assert!(h.app.sidebar_view.drawn().is_empty());
    click_tab(&mut h, SidebarTab::Thumbnails);
    assert_eq!(h.app.sidebar.tab, SidebarTab::Thumbnails);
    assert!(!h.app.sidebar_view.drawn().is_empty());
}

#[test]
fn search_goes_to_results_and_clearing_returns() {
    let mut h = searching(&more_cats());
    h.press(egui::Key::F9, Modifiers::NONE);
    click_tab(&mut h, SidebarTab::Outline);
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
    assert!(!h.app.sidebar_view.result_rows().is_empty());
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(h.app.sidebar.tab, SidebarTab::Outline);
    assert!(h.app.sidebar_view.result_rows().is_empty());
}

/// No wake comes that would draw the title bar once more.
#[test]
fn the_counter_says_at_once_that_the_document_cannot_be_read() {
    let mut h = Harness::build_with(Arc::new(BlankEngine), |app| {
        let transforms = app.transforms.clone();
        app.with_text(Arc::new(UnopenableEngine), PdfBytes::default(), transforms)
    });
    h.until(|h| h.app.session.is_gone());
    focus_search(&mut h);
    h.typed("cat");
    while h.app.session.search().searched().is_none() {
        h.frames(1, vec![]);
    }
    settle(&mut h);
    let texts = h.texts();
    assert!(texts.iter().any(|t| t == "Incomplete"), "{texts:?}");
    let line = "The document couldn't be read";
    assert!(texts.iter().any(|t| t == line), "{texts:?}");
}

#[test]
fn the_first_letter_shows_the_results_list_at_once() {
    let engine = more_cats().gated();
    let mut h = searching(&engine);
    h.press(egui::Key::F9, Modifiers::NONE);
    assert!(!h.app.sidebar_view.drawn().is_empty(), "no thumbnails");
    focus_search(&mut h);
    h.typed("c");
    let line = format!("Searching… page 0 of {}", h.app.view.layout().page_count());
    let mut waited = 0;
    // Through the typing delay and into the search, which finds
    // nothing until the gate opens.
    for _ in 0..30 {
        waited += usize::from(h.app.session.search().searched().is_none());
        assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
        assert!(h.app.sidebar_view.drawn().is_empty(), "thumbnails");
        assert!(h.texts().contains(&line), "{:?}", h.texts());
        h.frames(1, vec![]);
    }
    assert!(waited > 5, "searched at once");
    assert_eq!(h.app.session.search().searched(), Some("c"));
    engine.open_gate();
    h.until(|h| !h.app.sidebar_view.result_rows().is_empty());
}

#[test]
fn a_letter_deleted_before_it_is_searched_returns_from_results() {
    for left in ["", "  "] {
        let mut h = searching(&more_cats());
        h.press(egui::Key::F9, Modifiers::NONE);
        click_tab(&mut h, SidebarTab::Outline);
        focus_search(&mut h);
        h.typed("c");
        assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
        h.app.search = left.into();
        h.frames(1, vec![]);
        assert_eq!(h.app.session.search().searched(), None);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Outline, "{left:?}");
        h.frames(20, vec![]);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Outline, "{left:?}");
    }
}

#[test]
fn blank_text_never_shows_the_results_list() {
    let mut h = searching(&more_cats());
    h.press(egui::Key::F9, Modifiers::NONE);
    focus_search(&mut h);
    h.typed(" ");
    for _ in 0..20 {
        assert_eq!(h.app.sidebar.tab, SidebarTab::Thumbnails);
        h.frames(1, vec![]);
    }
    h.typed("c");
    assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
}

#[test]
fn new_query_from_another_tab_goes_to_results() {
    let mut h = searching(&more_cats());
    h.press(egui::Key::F9, Modifiers::NONE);
    search_for(&mut h, "cat");
    click_tab(&mut h, SidebarTab::Thumbnails);
    assert_eq!(h.app.sidebar.tab, SidebarTab::Thumbnails);
    h.app.search = "dog".into();
    h.until(|h| h.app.session.search().searched() == Some("dog") && h.app.is_searched());
    h.frames(2, vec![]);
    assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
}

#[test]
fn stepping_hits_from_another_tab_stays() {
    let mut h = searching(&more_cats());
    h.press(egui::Key::F9, Modifiers::NONE);
    search_for(&mut h, "cat");
    click_tab(&mut h, SidebarTab::Thumbnails);
    let before = current(&h);
    h.press(egui::Key::F3, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_ne!(current(&h), before);
    assert_eq!(h.app.sidebar.tab, SidebarTab::Thumbnails);
}

#[test]
fn search_stays_while_on_another_tab() {
    let mut h = searching(&more_cats());
    h.press(egui::Key::F9, Modifiers::NONE);
    search_for(&mut h, "cat");
    let hits = h.app.session.search().hits().len();
    click_tab(&mut h, SidebarTab::Outline);
    h.frames(3, vec![]);
    assert_eq!(h.app.session.search().searched(), Some("cat"));
    assert_eq!(h.app.session.search().hits().len(), hits);
    assert!(hits > 0);
    click_tab(&mut h, SidebarTab::Results);
    assert!(!h.app.sidebar_view.result_rows().is_empty());
}

#[test]
fn reload_rerunning_the_search_does_not_switch() {
    let mut h = searching(&more_cats());
    h.press(egui::Key::F9, Modifiers::NONE);
    search_for(&mut h, "cat");
    click_tab(&mut h, SidebarTab::Thumbnails);
    h.reload(Arc::new(more_cats()), recompiled_key());
    h.until(|h| h.app.is_searched() && !h.app.session.search().hits().is_empty());
    h.frames(2, vec![]);
    assert_eq!(h.app.sidebar.tab, SidebarTab::Thumbnails);
}

/// A reload during the typing delay searches the new text, a new
/// query, so it shows the results as the delay would have.
#[test]
fn reload_while_typing_goes_to_results() {
    let mut h = searching(&more_cats());
    h.press(egui::Key::F9, Modifiers::NONE);
    search_for(&mut h, "cat");
    click_tab(&mut h, SidebarTab::Thumbnails);
    focus_search(&mut h);
    h.typed("dog");
    assert_eq!(h.app.session.search().searched(), Some("cat"));
    h.reload(Arc::new(more_cats()), recompiled_key());
    assert_eq!(h.app.session.search().searched(), Some("dog"));
    h.frames(2, vec![]);
    assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
}

/// A reload during the typing delay with blank text clears the
/// search, so the tab before the results returns, as the delay does.
#[test]
fn reload_while_typing_blank_returns_from_results() {
    let mut h = searching(&more_cats());
    h.press(egui::Key::F9, Modifiers::NONE);
    click_tab(&mut h, SidebarTab::Thumbnails);
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
    focus_search(&mut h);
    h.typed("  ");
    assert_eq!(h.app.session.search().searched(), Some("cat"));
    h.reload(Arc::new(more_cats()), recompiled_key());
    assert_eq!(h.app.session.search().searched(), None);
    h.frames(2, vec![]);
    assert_eq!(h.app.sidebar.tab, SidebarTab::Thumbnails);
}

#[test]
fn results_tab_without_a_search_says_so() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    click_tab(&mut h, SidebarTab::Results);
    assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
    assert!(h.texts().iter().any(|t| t == "No search"));
    assert_eq!(h.app.sidebar.last, SidebarTab::Thumbnails);
}

#[test]
fn thumbnails_not_drawn_off_the_tab() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    click_tab(&mut h, SidebarTab::Thumbnails);
    assert!(!h.app.sidebar_view.drawn().is_empty());
    click_tab(&mut h, SidebarTab::Outline);
    h.frames(3, vec![]);
    assert!(h.app.sidebar_view.drawn().is_empty());
    click_tab(&mut h, SidebarTab::Thumbnails);
    assert!(!h.app.sidebar_view.drawn().is_empty());
}

#[test]
fn search_with_closed_sidebar_then_esc_twice() {
    let mut h = searching(&more_cats());
    h.app.sidebar.choose(SidebarTab::Outline);
    assert!(!h.app.sidebar.open);
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open);
    assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
    assert!(!h.app.sidebar_view.result_rows().is_empty());
    // Results are not what is saved.
    assert_eq!(h.app.doc_state().unwrap().sidebar.last, SidebarTab::Outline);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(!h.app.sidebar.open);
    assert_eq!(h.app.sidebar.tab, SidebarTab::Outline);
    assert_eq!(h.app.doc_state().unwrap().sidebar.last, SidebarTab::Outline);
}

#[test]
fn reload_reruns_search_without_moving() {
    let engine = TextEngine::cats();
    let mut h = searching(&engine);
    search_for(&mut h, "cat");
    let offset = h.app.view.offset();
    let mut pages: Vec<&[&str]> = vec![&["a dog"]; 10];
    pages[4] = &["cat"];
    pages[8] = &["cat"];
    h.reload(Arc::new(TextEngine::new(&pages)), recompiled_key());
    h.until(|h| h.app.is_searched() && !h.app.session.search().hits().is_empty());
    h.frames(2, vec![]);
    let hits = &h.app.session.search().hits();
    let found: Vec<usize> = (0..hits.len()).map(|i| hits.get(i).unwrap().page).collect();
    assert_eq!(found, [4, 8]);
    assert_eq!(hits.current(), Some(0));
    assert_eq!(h.app.view.offset(), offset);
}

/// A reload during the typing delay searches the new text, which has
/// never jumped, so it jumps to its first hit as the delay would have.
#[test]
fn reload_while_typing_jumps_to_new_text() {
    let mut h = searching(&TextEngine::cats());
    search_for(&mut h, "cat");
    assert_eq!(h.app.view.centre_page(), Some(2));
    h.typed(" sat");
    let mut pages: Vec<&[&str]> = vec![&["a dog"]; 10];
    pages[2] = &["a cat"];
    pages[6] = &["the cat sat"];
    h.reload(Arc::new(TextEngine::new(&pages)), recompiled_key());
    assert_eq!(h.app.session.search().searched(), Some("cat sat"));
    h.until(|h| h.app.is_searched() && !h.app.session.search().hits().is_empty());
    h.frames(3, vec![]);
    assert_eq!(current(&h), Some(0));
    assert_eq!(h.app.view.centre_page(), Some(6));
}

/// A reload while the query's search is still on its way to the first
/// hit keeps that search's jump: the hit, when it comes, is gone to.
#[test]
fn reload_before_first_hit_keeps_the_jump() {
    let engine = TextEngine::cats().gated();
    let mut h = searching(&engine);
    focus_search(&mut h);
    h.typed("cat");
    h.frames(20, vec![]);
    assert_eq!(h.app.session.search().searched(), Some("cat"));
    assert_eq!(h.app.session.search().hits().current(), None);
    let offset = h.app.view.offset();
    let mut pages: Vec<&[&str]> = vec![&["a dog"]; 10];
    pages[6] = &["the cat sat"];
    let reloaded = TextEngine::new(&pages).gated();
    h.reload(Arc::new(reloaded.clone()), recompiled_key());
    h.frames(3, vec![]);
    assert_eq!(h.app.view.offset(), offset);
    reloaded.open_gate();
    h.until(|h| h.app.is_searched() && !h.app.session.search().hits().is_empty());
    h.frames(3, vec![]);
    assert_eq!(current(&h), Some(0));
    assert_eq!(h.app.view.centre_page(), Some(6));
}

#[test]
fn enter_goes_to_next_hit_and_wraps() {
    let mut h = searching(&more_cats());
    search_for(&mut h, "cat");
    assert_eq!(current(&h), Some(0));
    h.press(egui::Key::Enter, Modifiers::NONE);
    assert_eq!(current(&h), Some(1));
    h.frames(1, vec![]);
    assert!(h.ctx.text_edit_focused(), "Enter keeps the field focused");
    h.press(egui::Key::Enter, Modifiers::NONE);
    h.press(egui::Key::Enter, Modifiers::NONE);
    assert_eq!(current(&h), Some(3));
    assert_eq!(h.app.view.centre_page(), Some(7));
    h.press(egui::Key::Enter, Modifiers::NONE);
    assert_eq!(current(&h), Some(0));
}

#[test]
fn shift_enter_goes_back() {
    let mut h = searching(&more_cats());
    search_for(&mut h, "cat");
    h.press(egui::Key::Enter, Modifiers::SHIFT);
    assert_eq!(current(&h), Some(3));
    h.press(egui::Key::Enter, Modifiers::SHIFT);
    assert_eq!(current(&h), Some(2));
}

#[test]
fn mod_g_and_f3_outside_field() {
    let mut h = searching(&more_cats());
    search_for(&mut h, "cat");
    h.click(pos2(600.0, 500.0));
    assert!(!h.ctx.text_edit_focused());
    h.press(egui::Key::G, Modifiers::COMMAND);
    assert_eq!(current(&h), Some(1));
    h.press(egui::Key::F3, Modifiers::NONE);
    assert_eq!(current(&h), Some(2));
    h.press(egui::Key::G, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(current(&h), Some(1));
    h.press(egui::Key::F3, Modifiers::SHIFT);
    assert_eq!(current(&h), Some(0));
}

/// A step during the typing delay searches the new text at once and
/// goes to its first hit, not to the old query's next one.
fn step_while_typing_searches_new_text(key: egui::Key, modifiers: Modifiers) {
    let mut h = searching(&TextEngine::cats());
    search_for(&mut h, "cat");
    assert_eq!(h.app.view.centre_page(), Some(2));
    // "cat sat" is only on page 2; the old query's next hit, and its
    // previous one wrapping round, are on 7.
    h.typed(" sat");
    h.press(key, modifiers);
    assert_eq!(h.app.view.centre_page(), Some(2), "went to an old hit");
    assert_eq!(h.app.session.search().searched(), Some("cat sat"));
    h.until(|h| h.app.is_searched());
    h.frames(3, vec![]);
    assert_eq!(h.app.session.search().hits().len(), 1);
    assert_eq!(current(&h), Some(0));
    assert_eq!(h.app.view.centre_page(), Some(2));
}

#[test]
fn enter_while_typing_searches_new_text() {
    step_while_typing_searches_new_text(egui::Key::Enter, Modifiers::NONE);
}

#[test]
fn f3_while_typing_searches_new_text() {
    step_while_typing_searches_new_text(egui::Key::F3, Modifiers::NONE);
}

/// Back goes to the new text's hit before the current page, here
/// wrapping round to its only one, not to the old query's previous hit.
#[test]
fn shift_enter_while_typing_searches_new_text() {
    step_while_typing_searches_new_text(egui::Key::Enter, Modifiers::SHIFT);
}

/// A step typed into the delay from page `from` of [`more_cats`]:
/// where it lands once the search is done, page and hit.
fn step_while_typing_from(
    from: usize,
    key: egui::Key,
    modifiers: Modifiers,
) -> (Option<usize>, Option<usize>) {
    let mut h = searching(&more_cats());
    go_to(&mut h, from);
    assert_eq!(h.app.view.centre_page(), Some(from));
    focus_search(&mut h);
    h.typed("cat");
    h.press(key, modifiers);
    assert_eq!(h.app.session.search().searched(), Some("cat"));
    h.until(|h| h.app.is_searched());
    h.frames(3, vec![]);
    (h.app.view.centre_page(), current(&h))
}

/// Back during the delay goes to the last hit before the current
/// page, where a step back from the delayed search's jump would go.
#[test]
fn shift_enter_while_typing_goes_to_last_hit_before() {
    assert_eq!(
        step_while_typing_from(5, egui::Key::Enter, Modifiers::SHIFT),
        (Some(2), Some(1))
    );
}

/// Before the first hit, back wraps round to the last, as a step back
/// from the first hit does.
#[test]
fn shift_enter_while_typing_wraps_to_last_hit() {
    assert_eq!(
        step_while_typing_from(1, egui::Key::Enter, Modifiers::SHIFT),
        (Some(7), Some(3))
    );
}

#[test]
fn shift_f3_while_typing_goes_to_last_hit_before() {
    assert_eq!(
        step_while_typing_from(5, egui::Key::F3, Modifiers::SHIFT),
        (Some(2), Some(1))
    );
}

#[test]
fn enter_while_typing_goes_to_first_hit_from_page() {
    assert_eq!(
        step_while_typing_from(5, egui::Key::Enter, Modifiers::NONE),
        (Some(5), Some(2))
    );
}

/// Twenty pages, "cat" on pages 1, 3, 5 and 10, page 18's text gated.
fn gated_cats() -> TextEngine {
    let mut pages: Vec<&[&str]> = vec![&["a dog"]; 20];
    for page in [1, 3, 5, 10] {
        pages[page] = &["one cat"];
    }
    TextEngine::new(&pages).gated_pages(&[18])
}

/// On page 3 of [`gated_cats`], "cat" typed and stepped back from
/// during the delay: the search waits at page 18 with the hits on 3,
/// 5 and 10 in, the step back to page 1 still to come.
fn back_pending(engine: &TextEngine) -> Harness {
    let mut h = searching(engine);
    go_to(&mut h, 3);
    assert_eq!(h.app.view.centre_page(), Some(3));
    focus_search(&mut h);
    h.typed("cat");
    h.press(egui::Key::Enter, Modifiers::SHIFT);
    h.until(|h| h.app.session.search().hits().len() == 3);
    assert!(!h.app.is_searched());
    assert_eq!(h.app.session.search().first(), First::Back);
    h
}

/// A second step while the first one back waits is the reader's pick:
/// the search finishing does not take the view away from it.
#[test]
fn second_step_drops_pending_back() {
    let engine = gated_cats();
    let mut h = back_pending(&engine);
    h.press(egui::Key::Enter, Modifiers::SHIFT);
    assert_eq!(current_hit_page(&h), Some(3));
    engine.open_gate();
    h.until(|h| h.app.is_searched());
    h.frames(3, vec![]);
    assert_eq!(current_hit_page(&h), Some(3));
    assert_eq!(h.app.view.centre_page(), Some(3));
}

/// So is a click on a result while the step back waits.
#[test]
fn click_on_result_drops_pending_back() {
    let engine = gated_cats();
    let mut h = back_pending(&engine);
    h.frames(2, vec![]);
    let (_, row) = h.app.sidebar_view.result_rows()[2];
    h.click(row.center());
    h.frames(2, vec![]);
    assert_eq!(current_hit_page(&h), Some(10));
    engine.open_gate();
    h.until(|h| h.app.is_searched());
    h.frames(3, vec![]);
    assert_eq!(current_hit_page(&h), Some(10));
    assert_eq!(h.app.view.centre_page(), Some(10));
}

/// The reader moving while the step back waits drops it, as it drops
/// a jump.
#[test]
fn reader_move_cancels_pending_back() {
    let engine = gated_cats();
    let mut h = back_pending(&engine);
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.frames(3, vec![]);
    let offset = h.app.view.offset();
    engine.open_gate();
    h.until(|h| h.app.is_searched());
    h.frames(3, vec![]);
    assert_eq!(h.app.view.offset(), offset);
    assert_eq!(current(&h), None);
}

/// A reload while the step back waits keeps it: the re-run search,
/// when done, goes to the last hit before the page.
#[test]
fn reload_keeps_pending_back() {
    let engine = gated_cats();
    let mut h = back_pending(&engine);
    let reloaded = gated_cats();
    reloaded.open_gate();
    h.reload(Arc::new(reloaded), recompiled_key());
    engine.open_gate();
    h.until(|h| h.app.is_searched());
    h.frames(3, vec![]);
    assert_eq!(current_hit_page(&h), Some(1));
    assert_eq!(h.app.view.centre_page(), Some(1));
}

/// A step on a field emptied in the same frame clears the search
/// rather than stepping through the old hits.
#[test]
fn step_on_emptied_field_clears_search() {
    let mut h = searching(&TextEngine::cats());
    search_for(&mut h, "cat");
    assert_eq!(h.app.view.centre_page(), Some(2));
    let key = |key, pressed| Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    let mut events = Vec::new();
    for _ in 0.."cat".len() {
        events.extend([
            key(egui::Key::Backspace, true),
            key(egui::Key::Backspace, false),
        ]);
    }
    events.extend([key(egui::Key::Enter, true), key(egui::Key::Enter, false)]);
    h.frames(1, events);
    assert_eq!(h.app.search, "");
    assert_eq!(h.app.view.centre_page(), Some(2), "went to an old hit");
    assert_eq!(h.app.session.search().searched(), None);
    assert!(h.app.session.search().hits().is_empty());
}

#[test]
fn next_after_scrolling_goes_from_view() {
    let mut h = searching(&more_cats());
    search_for(&mut h, "cat");
    go_to(&mut h, 6);
    h.press(egui::Key::G, Modifiers::COMMAND);
    assert_eq!(current(&h), Some(3));
    let top = h.app.view.offset().1;
    let bottom = top + h.app.view.viewport_size().1;
    assert!(h.app.view.layout().visible_pages(top, bottom).contains(&7));
}

#[test]
fn previous_after_scrolling_goes_from_view() {
    let mut h = searching(&more_cats());
    search_for(&mut h, "cat");
    go_to(&mut h, 6);
    h.press(egui::Key::G, Modifiers::COMMAND | Modifiers::SHIFT);
    // The last hit starting above the view's bottom: page 5's, or page
    // 6's view reaches page 7's top.
    let page = h
        .app
        .session
        .search()
        .hits()
        .get(current(&h).unwrap())
        .unwrap()
        .page;
    assert!(page == 5 || page == 7, "{page}");
    assert_ne!(current(&h), Some(1));
}

#[test]
fn next_without_hits_does_nothing() {
    let mut h = searching(&more_cats());
    let offset = h.app.view.offset();
    h.press(egui::Key::G, Modifiers::COMMAND);
    h.press(egui::Key::F3, Modifiers::SHIFT);
    assert_eq!(current(&h), None);
    assert_eq!(h.app.view.offset(), offset);
    search_for(&mut h, "zebra");
    h.press(egui::Key::Enter, Modifiers::NONE);
    assert_eq!(current(&h), None);
}

#[test]
fn next_in_paged_mode_flips_to_hit() {
    let mut h = searching(&more_cats());
    h.press(egui::Key::C, Modifiers::NONE);
    assert!(!h.app.view.continuous());
    search_for(&mut h, "cat");
    assert_eq!(h.app.view.current_spread(), Some(2));
    h.press(egui::Key::G, Modifiers::COMMAND);
    h.press(egui::Key::G, Modifiers::COMMAND);
    assert_eq!(h.app.view.current_spread(), Some(5));
}

#[test]
fn mod_f_selects_existing_text() {
    let mut h = searching(&more_cats());
    search_for(&mut h, "cat");
    h.click(pos2(600.0, 500.0));
    focus_search(&mut h);
    h.typed("dog");
    assert_eq!(h.app.search, "dog");
}

#[test]
fn highlights_drawn_for_visible_hits() {
    let mut h = searching(&more_cats());
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    let warning = h.theme().palette(egui::Theme::Dark).warning;
    let current = filled_below_title_bar(&h, search::current_fill(warning));
    assert_eq!(current.len(), 1, "{current:?}");
    // "a cat": "cat" is chars 2..5 of the first line, at 72 + 2 × 6 pt.
    let scale = h.app.view.scale();
    assert!(
        (current[0].width() - 18.0 * scale).abs() < 1.0,
        "{current:?}"
    );
    assert!(
        (current[0].height() - 12.0 * scale).abs() < 1.0,
        "{current:?}"
    );
    let others = filled_below_title_bar(&h, search::highlight_fill(warning));
    assert!(!others.is_empty());
    assert!(others.iter().all(|r| r.min.y > current[0].min.y));
}

#[test]
fn sidebar_shows_results_while_text() {
    let mut h = searching(&more_cats());
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open);
    assert!(h.app.sidebar_view.drawn().is_empty(), "thumbnails drawn");
    let rows: Vec<usize> = h
        .app
        .sidebar_view
        .result_rows()
        .iter()
        .map(|&(i, _)| i)
        .collect();
    assert_eq!(rows, [0, 1, 2, 3]);
}

#[test]
fn click_on_result_goes_to_hit() {
    let mut h = searching(&more_cats());
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    let (_, row) = h.app.sidebar_view.result_rows()[3];
    h.click(row.center());
    h.frames(2, vec![]);
    assert_eq!(current(&h), Some(3));
    assert_eq!(h.app.view.centre_page(), Some(7));
}

#[test]
fn results_follow_current_hit() {
    let pages: Vec<&[&str]> = vec![&["cat"]; 60];
    let mut h = searching(&TextEngine::new(&pages));
    search_for(&mut h, "cat");
    for _ in 0..40 {
        h.press(egui::Key::G, Modifiers::COMMAND);
    }
    h.frames(3, vec![]);
    assert_eq!(current(&h), Some(40));
    let rows = h.app.sidebar_view.result_rows();
    assert!(rows.iter().any(|&(i, _)| i == 40), "{rows:?}");
}

/// The list of matches scrolls with the same solid bar as the
/// thumbnails: its cards beside it, in a groove, with a thin thumb, and
/// a press in the groove scrolls.
#[test]
fn results_have_the_solid_bar() {
    let pages: Vec<&[&str]> = vec![&["cat"]; 60];
    let mut h = searching(&TextEngine::new(&pages)).solid_bars();
    search_for(&mut h, "cat");
    h.frames(3, vec![]);
    // Inside the panel's 1-point border on its right.
    let right = h.app.sidebar.width - 1.0;
    let groove = right - 17.0;
    let rows = h.app.sidebar_view.result_rows().to_vec();
    assert!(!rows.is_empty());
    for (index, row) in &rows {
        assert!(
            row.max.x <= groove + 0.5,
            "card {index} ends at {}, the bar starts at {groove}",
            row.max.x
        );
    }
    let grooves = strips(&h, groove, right);
    assert!(
        grooves.iter().any(|(top, bottom)| bottom - top > 500.0),
        "no groove: {grooves:?}"
    );
    assert_eq!(strips(&h, groove + 5.5, groove + 11.5).len(), 1, "no thumb");

    // Mid-groove: its outer few points are the sidebar's resize handle.
    let first = rows[0].0;
    h.click(pos2(groove + 8.5, 900.0));
    h.frames(3, vec![]);
    assert!(
        h.app.sidebar_view.result_rows()[0].0 > first,
        "a press in the groove did not scroll the matches"
    );
}

/// The matches' cards end left of the scroll bar when the list
/// overflows, solid or floating, at the narrowest sidebar too; a list
/// that fits gets the whole width.
#[test]
fn result_cards_leave_the_scroll_bar_clear() {
    for (solid, bar) in [(false, 12.0), (true, 17.0)] {
        for width in [None, Some(noido_core::SIDEBAR_MIN_WIDTH)] {
            let make = |count: usize| {
                let pages: Vec<&[&str]> = vec![&["cat"]; count];
                let mut h = searching(&TextEngine::new(&pages));
                if solid {
                    h = h.solid_bars();
                }
                if let Some(width) = width {
                    h.app.sidebar.width = width;
                }
                search_for(&mut h, "cat");
                h.frames(4, vec![]);
                h
            };
            let h = make(60);
            let bar_left = h.app.sidebar.width - 1.0 - bar;
            let rows = h.app.sidebar_view.result_rows();
            assert!(rows.len() > 5, "{}", rows.len());
            for (index, row) in rows {
                assert!(
                    row.max.x <= bar_left + 0.5,
                    "solid {solid}, {width:?}: card {index} ends at {}, the bar starts at {bar_left}",
                    row.max.x
                );
            }
            let short = make(2);
            let rows = short.app.sidebar_view.result_rows();
            assert_eq!(rows.len(), 2);
            for (_, row) in rows {
                let edge = short.app.sidebar.width - 1.0;
                assert!(
                    row.max.x >= edge - 0.5,
                    "solid {solid}, {width:?}: a list that fits ends at {}",
                    row.max.x
                );
            }
        }
    }
}

/// The cards' text keeps the panel's colours under the scrollbar role:
/// the matched word is drawn in the strong text colour, whether the bars
/// are solid (where the role makes egui's thumb colours transparent) or
/// overlay.
#[test]
fn results_keep_their_text_colours_under_the_scrollbar_role() {
    for solid in [true, false] {
        let pages: Vec<&[&str]> = vec![&["cat"]; 60];
        let mut h = searching(&TextEngine::new(&pages));
        if solid {
            h = h.solid_bars();
        }
        search_for(&mut h, "cat");
        h.frames(3, vec![]);
        let strong = h.ctx.global_style().visuals.strong_text_color();
        let sidebar = h.app.sidebar.width;
        let colours: Vec<Color32> = h
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.pos.x < sidebar => Some(text),
                _ => None,
            })
            .flat_map(|text| text.galley.job.sections.iter().map(|s| s.format.color))
            .collect();
        assert!(
            colours.contains(&strong),
            "solid {solid}: no match in {strong:?} among {colours:?}"
        );
        assert!(
            !colours.contains(&Color32::TRANSPARENT),
            "solid {solid}: invisible text"
        );
    }
}

/// A few matches need no bar: the cards take the whole width.
#[test]
fn few_results_need_no_solid_bar() {
    let mut h = searching(&more_cats()).solid_bars();
    search_for(&mut h, "cat");
    h.frames(3, vec![]);
    let right = h.app.sidebar.width - 1.0;
    for (index, row) in h.app.sidebar_view.result_rows() {
        assert_eq!(row.max.x, right, "card {index}");
    }
    assert!(strips(&h, right - 17.0, right).is_empty());
}

#[test]
fn results_are_cards_of_one_height() {
    let mut h = searching(&more_cats());
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    let rows = h.app.sidebar_view.result_rows();
    assert!(rows.len() > 1, "{rows:?}");
    let font = egui::TextStyle::Body.resolve(&h.ctx.global_style());
    let body = h.ctx.fonts_mut(|fonts| fonts.row_height(&font));
    for &(_, row) in rows {
        assert_eq!(row.height(), rows[0].1.height());
        // A header and three lines of text.
        assert!(row.height() > 4.0 * body, "{} vs {body}", row.height());
    }
}

#[test]
fn cleared_search_shows_thumbnails_again() {
    let mut h = searching(&more_cats());
    search_for(&mut h, "cat");
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(3, vec![]);
    assert!(h.app.sidebar_view.result_rows().is_empty());
    assert!(!h.app.sidebar_view.drawn().is_empty());
    let warning = h.theme().palette(egui::Theme::Dark).warning;
    assert!(filled_below_title_bar(&h, search::highlight_fill(warning)).is_empty());
    assert!(filled_below_title_bar(&h, search::current_fill(warning)).is_empty());
}

#[test]
fn counter_and_status() {
    let mut h = searching(&more_cats());
    search_for(&mut h, "cat");
    assert_eq!(h.app.session.search().counter(), "1 of 4");
    search_for(&mut h, "zebra");
    assert_eq!(h.app.session.search().counter(), "No matches");
}

const NO_TEXT: &str = "This document has no text to search";

#[test]
fn a_search_without_text_to_search_says_so_in_the_results() {
    let mut h = searching(&no_pages_with_text());
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    assert!(h.app.sidebar.open);
    assert_eq!(drawn(&h, NO_TEXT), 1, "{:?}", h.texts());
    assert_eq!(drawn(&h, "No text"), 1);
    assert_eq!(drawn(&h, "No matches"), 0);
    // Gone with the search.
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(drawn(&h, NO_TEXT) + drawn(&h, "No text"), 0);
}

#[test]
fn the_sentence_wraps_in_a_narrow_sidebar() {
    let mut h = searching(&no_pages_with_text());
    search_for(&mut h, "cat");
    h.app.sidebar.width = noido_core::SIDEBAR_MIN_WIDTH;
    h.frames(3, vec![]);
    let at = h.text_rect(NO_TEXT).expect("said");
    assert!(at.right() < h.app.sidebar.width, "{at:?}");
}

#[test]
fn with_the_sidebar_closed_the_title_bar_says_there_is_no_text() {
    let mut h = searching(&no_pages_with_text());
    search_for(&mut h, "cat");
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(3, vec![]);
    assert!(!h.app.sidebar.open);
    assert_eq!(drawn(&h, NO_TEXT), 1, "{:?}", h.texts());
    let said = h.text_rect(NO_TEXT).unwrap();
    assert!(said.left() >= h.app.bar.search.right());
    assert!(said.right() < h.app.bar.menu.left() - 200.0, "{said:?}");
    // In a narrow window the short form, named by the sentence.
    h.size.x = 480.0;
    h.frames(3, vec![]);
    assert_eq!(drawn(&h, NO_TEXT), 0);
    let said = h.text_rect("No text").expect("the short form");
    assert!(said.right() < h.app.bar.menu.left(), "{said:?}");
    h.node(egui::Role::Label, NO_TEXT);
}

#[test]
fn on_another_tab_than_the_results_the_title_bar_says_there_is_no_text() {
    let mut h = searching(&no_pages_with_text());
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    click_tab(&mut h, SidebarTab::Thumbnails);
    h.frames(3, vec![]);
    assert!(h.app.sidebar.open);
    assert_eq!(drawn(&h, NO_TEXT), 1, "{:?}", h.texts());
    assert_eq!(drawn(&h, "No text"), 0);
    let said = h.text_rect(NO_TEXT).unwrap();
    assert!(said.left() >= h.app.bar.search.right(), "{said:?}");
    // Back in the results, said there.
    click_tab(&mut h, SidebarTab::Results);
    h.frames(3, vec![]);
    assert_eq!(drawn(&h, NO_TEXT), 1);
    assert_eq!(drawn(&h, "No text"), 1);
    // No room for it: the short form, named by the sentence.
    click_tab(&mut h, SidebarTab::Thumbnails);
    h.size.x = 640.0;
    h.frames(3, vec![]);
    assert_eq!(drawn(&h, NO_TEXT), 0);
    assert_eq!(drawn(&h, "No text"), 1, "{:?}", h.texts());
    h.node(egui::Role::Label, NO_TEXT);
}

#[test]
fn no_text_is_not_said_before_every_page_is_read() {
    let engine = no_pages_with_text().gated_pages(&[2]);
    let mut h = searching(&engine);
    focus_search(&mut h);
    h.typed("cat");
    h.until(|h| h.app.session.search().status(3) == "Searching… page 2 of 3");
    h.frames(2, vec![]);
    assert_eq!(drawn(&h, NO_TEXT) + drawn(&h, "No text"), 0);
    engine.open_gate();
    h.until(|h| h.app.is_searched());
    h.frames(2, vec![]);
    assert_eq!(drawn(&h, NO_TEXT), 1);
    // The next letter doesn't take it away while its search runs.
    h.typed("s");
    h.frames(1, vec![]);
    assert_eq!(drawn(&h, NO_TEXT), 1);
    h.until(|h| h.app.session.search().searched() == Some("cats"));
    assert_eq!(h.app.session.search().status(3), NO_TEXT);
}

#[test]
fn text_on_one_page_is_an_ordinary_no_matches() {
    let mut h = searching(&TextEngine::new(&[&[], &["3"], &[]]));
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    // In the results, and beside the field.
    assert_eq!(drawn(&h, "No matches"), 2);
    assert_eq!(drawn(&h, NO_TEXT), 0);
}

#[test]
fn a_reload_that_brings_text_is_searched() {
    let mut h = searching(&no_pages_with_text());
    search_for(&mut h, "cat");
    assert_eq!(h.app.session.search().status(3), NO_TEXT);
    let new = TextEngine::cats().gated();
    h.reload(Arc::new(new.clone()), recompiled_key());
    assert!(h.app.session.search().status(10).starts_with("Searching"));
    assert_eq!(h.app.session.search().counter(), "");
    new.open_gate();
    h.until(|h| h.app.is_searched() && !h.app.session.search().hits().is_empty());
    h.frames(2, vec![]);
    assert_eq!(drawn(&h, NO_TEXT) + drawn(&h, "No text"), 0);
}

const UNREAD: &str = "Some pages couldn't be read";

#[test]
fn a_search_that_missed_pages_says_so_above_its_hits() {
    let mut h = searching(&more_cats().unreadable(&[5]));
    search_for(&mut h, "cat");
    h.frames(2, vec![]);
    assert_eq!(h.app.sidebar_view.result_rows().len(), 3);
    assert_eq!(drawn(&h, UNREAD), 1, "{:?}", h.texts());
    assert_eq!(drawn(&h, "1 of 3+"), 1);
    h.node(egui::Role::Label, "1 of 3+ (some pages couldn't be read)");
    // Gone with the search.
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(drawn(&h, UNREAD), 0);
}

#[test]
fn a_search_that_missed_pages_never_says_no_matches() {
    for engine in [more_cats(), no_pages_with_text()] {
        let mut h = searching(&engine.unreadable(&[1]));
        search_for(&mut h, "zebra");
        h.frames(2, vec![]);
        assert_eq!(drawn(&h, UNREAD), 1, "{:?}", h.texts());
        assert_eq!(drawn(&h, "Incomplete"), 1);
        for untrue in ["No matches", "No text", NO_TEXT] {
            assert_eq!(drawn(&h, untrue), 0, "{untrue}");
        }
    }
}

#[test]
fn with_the_sidebar_closed_the_title_bar_says_pages_were_missed() {
    for (query, long, short) in [
        ("cat", "1 of 3+ (some pages couldn't be read)", "1 of 3+"),
        ("zebra", UNREAD, "Incomplete"),
    ] {
        let mut h = searching(&more_cats().unreadable(&[5]));
        search_for(&mut h, query);
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(3, vec![]);
        assert!(!h.app.sidebar.open);
        assert_eq!(drawn(&h, long), 1, "{:?}", h.texts());
        assert_eq!(drawn(&h, short), 0);
        // In a narrow window the short form, named by the long one.
        h.size.x = 480.0;
        h.frames(3, vec![]);
        assert_eq!(drawn(&h, long), 0);
        let said = h.text_rect(short).expect("the short form");
        assert!(said.right() < h.app.bar.menu.left(), "{said:?}");
        h.node(egui::Role::Label, long);
    }
}

/// The sidebar's row has the short form, named by the long one.
#[test]
fn in_fullscreen_the_counter_says_pages_were_missed() {
    for (query, long, short) in [
        ("cat", "1 of 3+ (some pages couldn't be read)", "1 of 3+"),
        ("zebra", UNREAD, "Incomplete"),
    ] {
        let mut h = searching(&more_cats().unreadable(&[5]));
        h.fullscreen = true;
        search_for(&mut h, query);
        h.frames(2, vec![]);
        // Off the results, which say it themselves.
        click_tab(&mut h, SidebarTab::Thumbnails);
        h.frames(2, vec![]);
        assert_eq!(drawn(&h, short), 1, "{:?}", h.texts());
        h.node(egui::Role::Label, long);
    }
}

#[test]
fn missed_pages_are_told_when_the_search_is_done() {
    let engine = more_cats().unreadable(&[1]).gated_pages(&[9]);
    let mut h = searching(&engine);
    focus_search(&mut h);
    h.typed("cat");
    h.until(|h| h.app.session.search().status(10) == "Searching… page 9 of 10");
    assert_eq!(h.app.session.search().counter(), "1 of 4");
    engine.open_gate();
    h.until(|h| h.app.is_searched());
    assert_eq!(h.app.session.search().status(10), UNREAD);
    assert_eq!(h.app.session.search().counter(), "1 of 4+");
    // The next query misses them too.
    h.app.search = "one".into();
    h.until(|h| h.app.session.search().searched() == Some("one") && h.app.is_searched());
    assert_eq!(h.app.session.search().status(10), UNREAD);
}

#[test]
fn a_reload_that_reads_every_page_forgets_the_missed_ones() {
    let mut h = searching(&more_cats().unreadable(&[5]));
    search_for(&mut h, "cat");
    assert_eq!(h.app.session.search().status(10), UNREAD);
    h.reload(Arc::new(more_cats()), recompiled_key());
    h.until(|h| h.app.is_searched());
    assert_eq!(h.app.session.search().status(10), "");
    assert_eq!(h.app.session.search().counter(), "1 of 4");
    assert_eq!(h.app.session.search().counter_means(), None);
}

/// Also a comic with pages that can't be shown.
#[test]
fn a_comic_has_no_text_to_search() {
    for name in ["comic.cbz", "comic-broken.cbz"] {
        let path = format!("{}/../../../fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
        let bytes = PdfBytes::from(std::fs::read(path).unwrap());
        let mut h = Harness::new();
        h.app.read_text(
            Arc::new(engine_comic::ComicEngine),
            bytes,
            noido_render::Transforms::default(),
        );
        search_for(&mut h, "cat");
        assert_eq!(h.app.session.search().status(1), NO_TEXT, "{name}");
    }
}

/// The lines of a column in [`two_columns`].
const COLUMN: usize = 30;

/// Four pages of two columns, 30 lines from y = 90 to 690 each. Page 1
/// has a hit near the head and the foot of each column, pages 0 and 3
/// one at the head of the left. In text order their tops are:
/// 90 | 130, 630, 150, 650 | 90.
fn two_columns() -> TextEngine {
    let mut lines = vec![vec!["words of a dog"; 2 * COLUMN]; 4];
    lines[0][0] = "cat";
    lines[1][2] = "cat";
    lines[1][27] = "cat";
    lines[1][COLUMN + 3] = "cat";
    lines[1][COLUMN + 28] = "cat";
    lines[3][0] = "cat";
    let pages: Vec<&[&str]> = lines.iter().map(|page| &page[..]).collect();
    TextEngine::new(&pages).placed(|line| {
        let (column, line) = (line / COLUMN, line % COLUMN);
        (72.0 + column as f32 * 240.0, 100.0 + line as f32 * 20.0)
    })
}

/// [`two_columns`] in a low window, "cat" searched, hit `at` current.
fn at_hit_in_columns(at: usize) -> Harness {
    let mut h = searching(&two_columns());
    h.size = vec2(900.0, 500.0);
    search_for(&mut h, "cat");
    assert_eq!(h.app.session.search().hits().len(), 6);
    for _ in 0..at {
        h.press(egui::Key::G, Modifiers::COMMAND);
    }
    h.frames(2, vec![]);
    assert_eq!(current(&h), Some(at));
    h
}

/// Scrolls the pages by `by` points, the pointer over them.
fn scroll_pages(h: &mut Harness, by: f32) {
    let pages = h.app.last_scroll.expect("the pages are drawn").inner;
    let (unit, source) = (
        egui::MouseWheelUnit::Point,
        egui::MouseWheelSource::Trackpad,
    );
    let events = vec![
        Event::PointerMoved(pages.center()),
        wheel(unit, -by, source),
    ];
    h.frames(1, events);
    h.frames(30, vec![]);
}

/// Scrolls until `page`'s height `y` is `down` of the way down the view.
fn look_at(h: &mut Harness, page: usize, y: f32, down: f32) {
    let point = noido_core::DocPoint { page, x: 0.0, y };
    let (_, to) = h.app.view.layout().content_point(point).unwrap();
    let (_, height) = h.app.view.viewport_size();
    scroll_pages(h, to - down * height - h.app.view.offset().1);
    let (_, now) = h.app.view.offset();
    assert!((now + down * height - to).abs() < 1.0, "{now}, not {to}");
    assert!(!h.app.session.search().at_hit());
}

fn previous(h: &mut Harness) -> Option<usize> {
    h.press(egui::Key::G, Modifiers::COMMAND | Modifiers::SHIFT);
    h.frames(2, vec![]);
    current(h)
}

/// Scrolls a little from hit `at`, which stays in view.
fn nudge(h: &mut Harness, at: usize) {
    scroll_pages(h, 30.0);
    assert!(!h.app.session.search().at_hit());
    assert_eq!(current(h), Some(at));
    let hit = h.app.session.search().hits().get(at).unwrap();
    assert!(h.app.hit_in_view(hit), "hit {at}");
}

/// Zoomed and scrolled both ways, a hit counts as in view while a point
/// of it is, at each edge.
#[test]
fn a_hit_is_in_view_up_to_the_last_of_it_at_each_edge() {
    let mut h = at_hit_in_columns(4);
    while h.app.view.scale() < 4.0 {
        h.app.view.apply(Action::ZoomIn);
    }
    let hit = h.app.session.search().hits().get(4).unwrap().clone();
    let rect = hit.text.rects[0];
    let corner = |x, y| {
        let page = hit.page;
        let layout = h.app.view.layout();
        layout
            .content_point(noido_core::DocPoint { page, x, y })
            .unwrap()
    };
    let (left, top) = corner(rect.x, rect.y);
    let (right, bottom) = corner(rect.x + rect.width, rect.y + rect.height);
    let (width, height) = h.app.view.viewport_size();
    let (x, y) = (left - width / 2.0, top - height / 2.0);
    for (edge, offset, seen) in [
        ("left", (right - 1.0, y), true),
        ("left", (right + 1.0, y), false),
        ("right", (left - width + 1.0, y), true),
        ("right", (left - width - 1.0, y), false),
        ("top", (x, bottom - 1.0), true),
        ("top", (x, bottom + 1.0), false),
        ("bottom", (x, top - height + 1.0), true),
        ("bottom", (x, top - height - 1.0), false),
    ] {
        h.app.view.scrolled_to(offset.0, offset.1);
        let now = h.app.view.offset();
        assert!(
            (now.0 - offset.0).abs() < 0.1 && (now.1 - offset.1).abs() < 0.1,
            "{edge}: at {now:?}, not {offset:?}"
        );
        assert_eq!(h.app.hit_in_view(&hit), seen, "past the {edge} edge");
    }
}

/// Also from the foot of the left column to the head of the right one,
/// and back.
#[test]
fn steps_go_on_from_the_current_hit_while_it_is_in_view() {
    for at in 1..5 {
        let mut h = at_hit_in_columns(at);
        nudge(&mut h, at);
        assert_eq!(next(&mut h), Some(at + 1));
        let mut h = at_hit_in_columns(at);
        nudge(&mut h, at);
        assert_eq!(previous(&mut h), Some(at - 1));
    }
}

/// From the foot of the left page to the head of the right one, and
/// back.
#[test]
fn steps_go_on_from_the_current_hit_with_pages_side_by_side() {
    let mut lines = vec![vec!["words of a dog"; COLUMN]; 6];
    for (page, line) in [(0, 0), (2, 27), (3, 3), (5, 0)] {
        lines[page][line] = "cat";
    }
    let pages: Vec<&[&str]> = lines.iter().map(|page| &page[..]).collect();
    for (at, step, to) in [
        (1, next as fn(&mut Harness) -> _, 2),
        (2, next, 3),
        (2, previous, 1),
        (1, previous, 0),
    ] {
        let mut h = searching(&TextEngine::new(&pages));
        h.size = vec2(900.0, 500.0);
        h.press(egui::Key::D, Modifiers::NONE);
        let layout = h.app.view.layout();
        assert_eq!(layout.spread_of(2), layout.spread_of(3));
        search_for(&mut h, "cat");
        for _ in 0..at {
            next(&mut h);
        }
        nudge(&mut h, at);
        assert_eq!(step(&mut h), Some(to), "from hit {at}");
    }
}

/// Whatever the column: the hits at 130 and 150 are above the view, or
/// those at 630 and 650 below it.
#[test]
fn steps_go_by_height_when_the_current_hit_is_out_of_view() {
    for at in [0, 1, 3] {
        let mut h = at_hit_in_columns(at);
        look_at(&mut h, 1, 640.0, 0.0);
        assert_eq!(next(&mut h), Some(4), "from hit {at}");
    }
    for at in [0, 2, 4] {
        let mut h = at_hit_in_columns(at);
        look_at(&mut h, 1, 140.0, 1.0);
        assert_eq!(previous(&mut h), Some(1), "from hit {at}");
    }
}

/// A header in the corner is the last hit of each page's text, a footer
/// there the first: scrolled past, neither is gone to again.
#[test]
fn steps_pass_over_a_header_drawn_last_and_a_footer_drawn_first() {
    let mut lines = vec!["words of a dog"; COLUMN];
    lines.push("cat");
    let header = TextEngine::new(&[&lines[..]; 4]).placed(|line| match line {
        COLUMN => (400.0, 60.0),
        line => (72.0, 100.0 + line as f32 * 20.0),
    });
    lines.rotate_right(1);
    let footer = TextEngine::new(&[&lines[..]; 4]).placed(|line| match line {
        0 => (400.0, 730.0),
        line => (72.0, 80.0 + line as f32 * 20.0),
    });
    for (engine, step, down, to) in [
        (header, next as fn(&mut Harness) -> _, 0.0, 3),
        (footer, previous, 1.0, 1),
    ] {
        let mut h = searching(&engine);
        h.size = vec2(900.0, 500.0);
        search_for(&mut h, "cat");
        next(&mut h);
        assert_eq!(next(&mut h), Some(2));
        look_at(&mut h, 2, 400.0, down);
        // The page's text has come: its order could be gone by.
        h.until(|h| matches!(h.app.session.texts().get(2), PageTextState::Known(_)));
        assert_eq!(step(&mut h), Some(to));
    }
}

#[test]
fn previous_in_dual_mode_finds_visible_right_page_hit() {
    let mut pages: Vec<&[&str]> = vec![&["a dog"]; 12];
    for page in [1, 5, 9] {
        pages[page] = &["cat"];
    }
    let mut h = searching(&TextEngine::new(&pages));
    h.press(egui::Key::C, Modifiers::NONE);
    h.press(egui::Key::D, Modifiers::NONE);
    search_for(&mut h, "cat");
    h.click(pos2(600.0, 500.0));
    for (from, key) in [(0, Modifiers::NONE), (2, Modifiers::SHIFT)] {
        while current(&h) != Some(from) {
            h.press(egui::Key::F3, Modifiers::NONE);
        }
        // A reader move to the spread: next/previous go from the view.
        let turn = if from == 0 {
            egui::Key::PageDown
        } else {
            egui::Key::PageUp
        };
        let shown = |h: &Harness| {
            let spread = h.app.view.current_spread().unwrap();
            h.app.view.layout().spread_pages(spread)
        };
        for _ in 0..20 {
            if !shown(&h).contains(&5) {
                h.press(turn, Modifiers::NONE);
            }
        }
        assert!(shown(&h).contains(&5), "{:?}", shown(&h));
        assert_eq!(current(&h), Some(from));
        h.press(egui::Key::F3, key);
        assert_eq!(current(&h), Some(1), "the visible hit on page 5");
    }
}

#[test]
fn thumbnails_keep_their_place_after_search() {
    let mut pages: Vec<&[&str]> = vec![&["a dog"]; 30];
    pages[25] = &["cat"];
    let mut h = searching(&TextEngine::new(&pages));
    h.press(egui::Key::F9, Modifiers::NONE);
    go_to(&mut h, 25);
    h.frames(5, vec![]);
    assert!(drawn_pages(&h).contains(&25));
    search_for(&mut h, "cat");
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(5, vec![]);
    assert!(drawn_pages(&h).contains(&25), "{:?}", drawn_pages(&h));
    assert_eq!(h.app.browse, None);
}

#[test]
fn blank_query_is_no_search() {
    let mut h = searching(&TextEngine::cats());
    focus_search(&mut h);
    h.typed("  ");
    h.frames(20, vec![]);
    assert_eq!(h.app.session.search().searched(), None);
    assert_eq!(h.app.session.search().counter(), "");
    assert_eq!(h.app.session.search().status(10), "");
}

#[test]
fn results_scroll_to_new_querys_first_hit() {
    let pages: Vec<&[&str]> = vec![&["cat"]; 60];
    let mut h = searching(&TextEngine::new(&pages));
    search_for(&mut h, "ca");
    h.frames(3, vec![]);
    wheel_sidebar(&mut h, -2000.0);
    assert!(
        !h.app
            .sidebar_view
            .result_rows()
            .iter()
            .any(|&(i, _)| i == 0)
    );
    h.typed("t");
    h.until(|h| h.app.session.search().searched() == Some("cat") && h.app.is_searched());
    h.frames(3, vec![]);
    assert_eq!(current(&h), Some(0));
    let rows = h.app.sidebar_view.result_rows();
    assert!(rows.iter().any(|&(i, _)| i == 0), "{rows:?}");
}

/// 200 pages, "cat" on pages 0 and 150.
fn far_cats() -> TextEngine {
    let mut pages: Vec<&[&str]> = vec![&["a dog"]; 200];
    pages[0] = &["cat"];
    pages[150] = &["cat"];
    TextEngine::new(&pages)
}

#[test]
fn next_hit_page_rendered_ahead() {
    let engine = far_cats();
    let mut h = searching(&engine);
    search_for(&mut h, "cat");
    assert_eq!(h.app.view.centre_page(), Some(0));
    h.until(|_| engine.rendered.lock().unwrap().contains(&150));
    assert!(engine.rendered.lock().unwrap().contains(&150));
    h.until(|h| h.app.textures.contains_key(&150));
    assert!(h.app.textures.contains_key(&150));
}

/// Six pages, each of another shape, one spread at a time under `fit`:
/// a document slow enough to keep all of them.
fn mixed_pages(fit: egui::Key) -> Harness {
    let size = |width, height| Size { width, height };
    let engine = TextEngine::new(&[&["a dog"][..]; 6]).with_sizes(vec![
        size(612.0, 792.0),
        size(842.0, 595.0),
        size(300.0, 2000.0),
        size(300.0, 200.0),
        size(1200.0, 900.0),
        size(612.0, 792.0),
    ]);
    let mut h = Harness::build_with(Arc::new(engine), |app| app.with_render_cost(1000.0));
    h.press(egui::Key::C, Modifiers::NONE);
    h.press(fit, Modifiers::NONE);
    h
}

/// The scale each page was last asked for at.
fn asked_last(h: &Harness, page: usize) -> Option<f32> {
    let asked = h.app.renders_asked.iter().rev();
    asked.clone().find(|(p, _)| *p == page).map(|(_, s)| *s)
}

/// Flips through the document and back: every page was asked for at the
/// scale it is shown at (or so near that it is not made again) before it
/// was shown, and nothing is asked again.
fn flips_ask_for_nothing(h: &mut Harness, what: &str) {
    h.press(egui::Key::Home, Modifiers::NONE);
    h.frames(3, vec![]);
    let before = h.app.renders_asked.len();
    let count = h.app.view.layout().spread_count();
    let there = (1..count).map(|spread| (egui::Key::PageDown, spread));
    let back = (0..count - 1)
        .rev()
        .map(|spread| (egui::Key::PageUp, spread));
    for (key, spread) in there.chain(back) {
        // A tall spread is scrolled through first.
        while h.app.view.current_spread() != Some(spread) {
            h.press(key, Modifiers::NONE);
        }
        h.frames(2, vec![]);
        let scale = h.app.view.scale() * h.ctx.pixels_per_point();
        for page in h.app.view.layout().spread_pages(spread) {
            let asked = asked_last(h, page).expect("shown and never asked for");
            assert!(
                (asked / scale - 1.0).abs() < 0.02,
                "{what}: page {page} asked for at {asked}, shown at {scale}"
            );
        }
        let again = &h.app.renders_asked[before..];
        assert!(again.is_empty(), "{what}: at spread {spread}: {again:?}");
    }
}

#[test]
fn a_flip_among_mixed_pages_renders_none_of_them_again() {
    let mut h = mixed_pages(egui::Key::F);
    flips_ask_for_nothing(&mut h, "fit page");
    // They do arrive, and stay.
    h.until(|h| (0..6).all(|page| h.app.textures.contains_key(&page)));
    h.app.set_rotation(1, noido_core::Rotation::R90);
    flips_ask_for_nothing(&mut h, "a turned page");
    h.press(egui::Key::D, Modifiers::NONE);
    flips_ask_for_nothing(&mut h, "two pages");
    h.press(egui::Key::O, Modifiers::NONE);
    flips_ask_for_nothing(&mut h, "page 1 alone");
    h.press(egui::Key::W, Modifiers::NONE);
    flips_ask_for_nothing(&mut h, "fit width");
    h.press(egui::Key::Minus, Modifiers::COMMAND);
    flips_ask_for_nothing(&mut h, "a manual zoom");
}

/// At fit width a tall page has a bar and is narrower for it.
#[test]
fn a_flip_to_a_page_with_a_solid_bar_renders_nothing_again() {
    let mut h = mixed_pages(egui::Key::W).solid_bars();
    // Narrow, so that the bar takes more than the scale's tolerance.
    h.size = vec2(560.0, 420.0);
    h.press(egui::Key::W, Modifiers::NONE);
    h.frames(3, vec![]);
    flips_ask_for_nothing(&mut h, "solid bars, fit width");
    h.press(egui::Key::F, Modifiers::NONE);
    flips_ask_for_nothing(&mut h, "solid bars, fit page");
}

#[test]
fn a_resized_window_renders_each_mixed_page_once_at_its_new_scale() {
    let mut h = mixed_pages(egui::Key::F);
    h.frames(3, vec![]);
    let before = h.app.renders_asked.len();
    h.size = vec2(640.0, 560.0);
    h.frames(3, vec![]);
    let mut asked: Vec<usize> = h.app.renders_asked[before..]
        .iter()
        .map(|(page, _)| *page)
        .collect();
    asked.sort_unstable();
    assert_eq!(asked, (0..6).collect::<Vec<_>>());
    flips_ask_for_nothing(&mut h, "resized");
}

#[test]
fn a_step_between_hits_on_mixed_pages_renders_neither_again() {
    let mut pages: Vec<&[&str]> = vec![&["a dog"]; 60];
    pages[0] = &["cat"];
    pages[40] = &["cat"];
    let mut sizes = vec![
        Size {
            width: 612.0,
            height: 792.0
        };
        60
    ];
    sizes[40] = Size {
        width: 1200.0,
        height: 500.0,
    };
    let engine = TextEngine::new(&pages).with_sizes(sizes);
    let mut h = searching(&engine);
    h.press(egui::Key::C, Modifiers::NONE);
    h.press(egui::Key::F, Modifiers::NONE);
    search_for(&mut h, "cat");
    assert_eq!(h.app.view.current_spread(), Some(0));
    h.until(|h| h.app.textures.contains_key(&40) && h.app.textures.contains_key(&0));
    h.frames(2, vec![]);
    let before = h.app.renders_asked.len();
    for there in [40, 0, 40] {
        h.press(egui::Key::G, Modifiers::COMMAND);
        h.frames(3, vec![]);
        assert_eq!(h.app.view.current_spread(), Some(there));
        let scale = h.app.view.scale() * h.ctx.pixels_per_point();
        let asked = asked_last(&h, there).unwrap();
        assert!((asked / scale - 1.0).abs() < 0.001, "{asked} {scale}");
        let mut again = h.app.renders_asked[before..].iter();
        assert!(
            !again.any(|(page, _)| [0, 40].contains(page)),
            "at page {there}: {:?}",
            &h.app.renders_asked[before..]
        );
    }
}

/// A small page on screen is drawn at a large scale, which the large
/// ones after it don't get: they are no reason to keep fewer.
#[test]
fn the_budget_counts_each_page_at_its_own_scale() {
    let mut sizes = vec![
        Size {
            width: 1700.0,
            height: 2200.0
        };
        10
    ];
    sizes[0] = Size {
        width: 200.0,
        height: 200.0,
    };
    let engine = TextEngine::new(&[&["a dog"][..]; 10]).with_sizes(sizes);
    let mut h = Harness::build_with(Arc::new(engine), |app| app.with_render_cost(1000.0));
    h.press(egui::Key::C, Modifiers::NONE);
    h.press(egui::Key::F, Modifiers::NONE);
    h.press(egui::Key::Home, Modifiers::NONE);
    h.frames(3, vec![]);
    assert_eq!(h.app.view.current_spread(), Some(0));
    assert_eq!(h.app.renderer.keep(), Keep::from(0..KEEP + 1));
}

#[test]
fn stepping_there_and_back_stays_sharp() {
    let engine = far_cats();
    let mut h = searching(&engine);
    search_for(&mut h, "cat");
    h.until(|h| h.app.textures.contains_key(&150));
    h.press(egui::Key::G, Modifiers::COMMAND);
    assert_eq!(h.app.view.centre_page(), Some(150));
    h.frames(10, vec![]);
    assert!(h.app.textures.contains_key(&0), "page 0 dropped");
    h.press(egui::Key::G, Modifiers::COMMAND);
    assert_eq!(h.app.view.centre_page(), Some(0));
    assert!(h.app.textures.contains_key(&150), "page 150 dropped");
}

#[test]
fn without_search_only_the_window_is_kept() {
    let engine = far_cats();
    let mut h = searching(&engine);
    h.frames(30, vec![]);
    // The renderer drops a page outside the keep window before the engine
    // sees it, so the pages rendered say nothing about what was wanted
    // kept; this reads the window the app kept.
    h.until(|_| !engine.rendered.lock().unwrap().is_empty());
    h.frames(2, vec![]);
    let keep = h.app.renderer.keep();
    assert!(
        keep.extra.is_empty(),
        "kept outside the window: {:?}",
        keep.extra
    );
}

#[test]
fn previous_hit_behind_the_prefetch_window_is_rendered() {
    let mut pages: Vec<&[&str]> = vec![&["a dog"]; 40];
    pages[20] = &["cat"];
    pages[26] = &["cat owl"];
    let engine = TextEngine::new(&pages);
    let mut h = searching(&engine);
    // A jump there, not scrolling past page 20.
    search_for(&mut h, "owl");
    assert_eq!(h.app.view.centre_page(), Some(26));
    assert!(!engine.rendered.lock().unwrap().contains(&20));
    search_for(&mut h, "cat");
    assert_eq!(h.app.view.centre_page(), Some(26));
    // Six pages behind: inside the keep window, outside the 3 behind
    // rendered ahead.
    h.until(|_| engine.rendered.lock().unwrap().contains(&20));
    assert!(engine.rendered.lock().unwrap().contains(&20));
}

#[test]
fn dual_mode_renders_hit_spread_ahead() {
    let engine = far_cats();
    let mut h = searching(&engine);
    h.press(egui::Key::D, Modifiers::NONE);
    search_for(&mut h, "cat");
    let layout = h.app.view.layout();
    let spread = layout.spread_pages(layout.spread_of(150));
    h.until(|_| {
        let rendered = engine.rendered.lock().unwrap();
        spread.clone().all(|p| rendered.contains(&p))
    });
    let rendered = engine.rendered.lock().unwrap();
    assert!(spread.clone().all(|p| rendered.contains(&p)), "{spread:?}");
}

/// 200 pages; a link on page 0 jumps to page 150.
fn far_link_engine() -> TextEngine {
    let mut pages: Vec<&[&str]> = vec![&["a dog"]; 200];
    pages[0] = &["first line", "second line"];
    TextEngine::new(&pages).with_links(
        0,
        vec![internal(
            vec![area(72.0, 90.0, 60.0, 12.0)],
            150,
            Some(300.0),
        )],
    )
}

#[test]
fn history_target_kept_after_a_far_jump() {
    let engine = far_link_engine();
    let mut h = linking(&engine);
    h.until(|h| h.app.textures.contains_key(&0));
    click_link(&mut h, 0, 100.0, 96.0);
    assert_eq!(h.app.view.centre_page(), Some(150));
    go_to(&mut h, 155);
    h.frames(5, vec![]);
    assert!(
        h.app.textures.contains_key(&0),
        "page 0 dropped: {:?}",
        h.app.textures.keys().collect::<Vec<_>>()
    );
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(h.app.view.centre_page(), Some(0));
}

#[test]
fn forward_target_kept_after_going_back() {
    let engine = far_link_engine();
    let mut h = linking(&engine);
    h.until(|h| h.app.textures.contains_key(&0));
    click_link(&mut h, 0, 100.0, 96.0);
    h.until(|h| h.app.textures.contains_key(&150));
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(h.app.view.centre_page(), Some(0));
    h.frames(5, vec![]);
    assert!(
        h.app.textures.contains_key(&150),
        "page 150 dropped: {:?}",
        h.app.textures.keys().collect::<Vec<_>>()
    );
    h.press(egui::Key::ArrowRight, Modifiers::ALT);
    assert_eq!(h.app.view.centre_page(), Some(150));
}

#[test]
fn dual_mode_keeps_the_history_targets_spread() {
    let engine = far_link_engine();
    let mut h = linking(&engine);
    h.press(egui::Key::D, Modifiers::NONE);
    h.frames(2, vec![]);
    h.until(|h| {
        let layout = h.app.view.layout();
        let spread = layout.spread_pages(layout.spread_of(0));
        spread
            .clone()
            .all(|page| h.app.textures.contains_key(&page))
    });
    click_link(&mut h, 0, 100.0, 96.0);
    go_to(&mut h, 155);
    h.frames(5, vec![]);
    let layout = h.app.view.layout();
    let spread = layout.spread_pages(layout.spread_of(0));
    assert!(
        spread
            .clone()
            .all(|page| h.app.textures.contains_key(&page)),
        "{spread:?} dropped: {:?}",
        h.app.textures.keys().collect::<Vec<_>>()
    );
}

#[test]
fn a_far_jump_keeps_the_pages_visible_beside_the_history_target() {
    let engine = WideEngine::default();
    let mut h = Harness::build_with(Arc::new(engine), |app| app);
    let band = pages_shown(&h);
    assert!(band.len() >= 3, "only {band:?} shown");
    h.until(|h| band.clone().all(|page| h.app.textures.contains_key(&page)));
    // A page jump, as an open or a wanted page asks for: leave, then go.
    h.app.arrival = Some((Target::Page(150), true));
    h.frames(3, vec![]);
    assert!(h.app.view.centre_page().is_some_and(|page| page >= 150));
    let kept: Vec<usize> = band
        .clone()
        .filter(|page| h.app.textures.contains_key(page))
        .collect();
    assert_eq!(
        kept,
        band.clone().collect::<Vec<_>>(),
        "dropped after the jump: {:?}",
        h.app.textures.keys().collect::<Vec<_>>()
    );
    // Back is sharp at once: nothing was dropped, so nothing re-renders.
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert!(
        band.clone().all(|page| h.app.textures.contains_key(&page)),
        "dropped on the way back: {:?}",
        h.app.textures.keys().collect::<Vec<_>>()
    );
}

#[test]
fn a_history_targets_band_is_kept_but_not_rendered_ahead() {
    let engine = WideEngine::default();
    let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
    let band = pages_shown(&h);
    assert!(band.len() >= 3, "only {band:?} shown");
    h.until(|h| band.clone().all(|page| h.app.textures.contains_key(&page)));
    h.app.arrival = Some((Target::Page(150), true));
    h.frames(3, vec![]);
    // Zooming asks for every page the view keeps at the new scale. The
    // band stays kept, but the pages of it beyond the target's own spread
    // (which is prefetched) are never in the order asked for.
    let before = engine.rendered().len();
    let ctx = h.ctx.clone();
    h.app.apply(&ctx, None, Action::ZoomIn);
    h.frames(3, vec![]);
    let target = h.app.history.back_entries().last().expect("a Back target");
    let layout = h.app.view.layout();
    let page = target.page(&h.app.locations).unwrap();
    let requested = layout.spread_pages(layout.spread_of(page));
    let ahead: Vec<usize> = engine.rendered()[before..]
        .iter()
        .copied()
        .filter(|page| band.contains(page) && !requested.contains(page))
        .collect();
    assert!(ahead.is_empty(), "band rendered ahead: {ahead:?}");
}

#[test]
fn stale_history_entry_survives_a_shorter_reload() {
    // An end-to-end guard on the reload-and-history path: the layout clamps
    // the stale page's spread, so the guard in `render_plan` is not what makes
    // this pass. Its only extra effect is the dual/odd-left-false neighbour.
    let mut h = linking(&link_engine());
    click_link(&mut h, 0, 100.0, 96.0);
    assert_eq!(h.app.view.centre_page(), Some(5));
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(h.app.view.centre_page(), Some(0));
    // A version with four pages: the Forward target, page 5, is gone.
    h.reload(Arc::new(SizedEngine::letter(4)), recompiled_key());
    h.frames(5, vec![]);
    assert_eq!(h.app.view.centre_page(), Some(0));
}

#[test]
fn search_field_has_room_above_and_below_the_text() {
    let h = Harness::new();
    // egui's 20 pt, plus 2 pt above and below.
    assert_eq!(h.app.bar.search.height(), 24.0);
}
