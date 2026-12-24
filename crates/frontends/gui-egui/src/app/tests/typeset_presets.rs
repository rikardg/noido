use super::*;

// Markdown, through the engine the windows use.

fn fixture_markdown() -> PdfBytes {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/sample.md");
    PdfBytes::from(std::fs::read(path).unwrap())
}

// Presets: the document laid out again.

fn is_pocketbook(h: &Harness) -> bool {
    (page_width(h) - 365.67).abs() < 0.01
}

fn first_in_view(h: &Harness) -> noido_engine::Location {
    h.app.view.first_in_view(&h.app.locations).unwrap().0
}

#[test]
fn choosing_a_preset_lays_out_again_and_keeps_the_place() {
    let dir = tempfile::TempDir::new().unwrap();
    let bytes = numbered_markdown(1500);
    let (mut h, engines) = typeset_harness(&bytes, &feed(), PresetId::pocketbook(), dir.path());
    let pages = h.app.view.layout().page_count();
    assert!(pages >= 30, "{pages}");
    go_to(&mut h, 20);
    let place = first_in_view(&h);
    let height = line_top(&h, place);
    assert!(page_with(&h, place) >= 19);
    engines.shut(true);
    h.app.choose_preset(PresetId::a4());
    h.frames(5, vec![]);
    assert!(is_pocketbook(&h), "the old pages stay meanwhile");
    assert_eq!(h.app.doc_state().unwrap().preset, Some(PresetId::a4()));
    engines.shut(false);
    h.until(is_a4);
    h.frames(3, vec![]);
    let pages_a4 = h.app.view.layout().page_count();
    assert!(pages_a4 < pages);
    // Where no text is above it now, the lines before it can be.
    let now = line_top(&h, place);
    assert!((now - height).abs() < 1.0, "{place:?}: {height}, {now}");
    h.app.choose_preset(PresetId::pocketbook());
    h.until(is_pocketbook);
    h.frames(3, vec![]);
    assert_eq!(first_in_view(&h), place);
}

#[test]
fn the_last_of_two_quick_choices_wins() {
    let dir = tempfile::TempDir::new().unwrap();
    let feed = feed();
    feed.change(noido_settings::Change::Add(my_preset(20.0)));
    let bytes = numbered_markdown(300);
    let (mut h, engines) = typeset_harness(&bytes, &feed, PresetId::pocketbook(), dir.path());
    engines.shut(true);
    h.app.choose_preset(PresetId::a4());
    h.frames(2, vec![]);
    let a4_pages = {
        let any = crate::document::AnyEngine::for_document(
            std::path::Path::new("/nowhere/text.md"),
            &noido_core::Typography::a4(),
        );
        any.open(bytes.clone()).unwrap().page_count()
    };
    h.app.choose_preset(my_preset(20.0).id);
    h.frames(2, vec![]);
    engines.shut(false);
    let old = h.app.view.layout().page_count();
    h.until(|h| {
        let pages = h.app.view.layout().page_count();
        assert_ne!(pages, a4_pages, "the first choice was shown");
        pages != old
    });
    assert_eq!(engines.count(), 3);
    // And back before anything is ready: nothing is laid out.
    engines.shut(true);
    let pages = h.app.view.layout().page_count();
    h.app.choose_preset(PresetId::a4());
    h.frames(2, vec![]);
    h.app.choose_preset(my_preset(20.0).id);
    h.frames(2, vec![]);
    engines.shut(false);
    h.frames(20, vec![]);
    assert_eq!(h.app.view.layout().page_count(), pages);
    assert_eq!(engines.count(), 4);
}

#[test]
fn highlights_notes_and_undo_survive_a_new_layout() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, _) = typeset_harness(
        &numbered_markdown(300),
        &feed(),
        PresetId::pocketbook(),
        dir.path(),
    );
    let page = 3;
    go_to(&mut h, page);
    h.until(|h| matches!(h.app.texts.get(page), noido_core::PageTextState::Known(_)));
    let words = |h: &Harness| -> String {
        let item = &h.app.annotations.items()[0];
        let mut words = String::new();
        for page in item.pages(&h.app.locations) {
            if let noido_core::PageTextState::Known(text) = h.app.texts.get(page)
                && let Some(range) = item.on_page(page, text.char_count(), &h.app.locations)
            {
                words += &text
                    .text()
                    .chars()
                    .skip(range.start)
                    .take(range.len())
                    .collect::<String>();
            }
        }
        words.replace('\n', "")
    };
    let at = |char| Caret { page, char };
    let highlight = Annotation::from_carets(
        at(40),
        at(60),
        HighlightColour::Pink,
        &h.app.locations,
        |page| h.app.texts.get(page),
    );
    h.app.annotations.add(highlight.unwrap());
    h.app.anchor(false);
    h.until(|h| h.app.annotations.items()[0].quote.is_some());
    let covered = words(&h);
    assert!(covered.contains("much at all"), "{covered}");
    h.app.save_now();
    let items = h.app.annotations.items().to_vec();
    let edited = |h: &Harness| h.app.persistence.as_ref().unwrap().slot.edited();
    let before = edited(&h);
    h.app.choose_preset(PresetId::a4());
    h.until(is_a4);
    h.until(|h| {
        let item = &h.app.annotations.items()[0];
        item.pages(&h.app.locations)
            .all(|page| matches!(h.app.texts.get(page), noido_core::PageTextState::Known(_)))
    });
    assert_eq!(words(&h), covered);
    assert_eq!(h.app.annotations.items(), items);
    assert_eq!(h.app.anchoring.sent, None);
    assert!(!h.app.old_steps);
    assert_eq!(edited(&h), before);
    h.app.apply(&h.ctx.clone(), None, Action::Undo);
    assert!(h.app.annotations.items().is_empty());
}

#[test]
fn a_link_followed_while_the_preset_changes_ends_at_its_text() {
    for paged in [false, true] {
        let dir = tempfile::TempDir::new().unwrap();
        let bytes = numbered_markdown(600);
        let (mut h, engines) = typeset_harness(&bytes, &feed(), PresetId::a4(), dir.path());
        if paged {
            h.press(egui::Key::C, Modifiers::NONE);
            h.app.view.apply(Action::FitPage);
            h.frames(2, vec![]);
            assert!(!h.app.view.continuous());
        }
        // The last line of a page: not what the page starts with, and on
        // a page of its own on the smaller paper.
        let (_, run) = h.app.locations.runs_on(5).last().unwrap();
        engines.shut(true);
        h.app.choose_preset(PresetId::pocketbook());
        h.frames(2, vec![]);
        let at = run.start;
        h.app.arrive_at(Some(Target::Text { page: 3, at }));
        h.frames(2, vec![]);
        assert!(is_a4(&h) && shows(&h, at), "paged {paged}");
        engines.shut(false);
        h.until(is_pocketbook);
        h.frames(3, vec![]);
        assert!(shows(&h, at), "paged {paged}");
    }
}

#[test]
fn a_heading_gone_to_after_a_link_is_where_a_new_preset_ends() {
    let dir = tempfile::TempDir::new().unwrap();
    let bytes = numbered_markdown(600);
    let (mut h, _) = typeset_harness(&bytes, &feed(), PresetId::a4(), dir.path());
    h.press(egui::Key::C, Modifiers::NONE);
    h.app.view.apply(Action::FitPage);
    h.frames(2, vec![]);
    let (_, run) = h.app.locations.runs_on(5).last().unwrap();
    let at = run.start;
    h.app.arrive_at(Some(Target::Text { page: 5, at }));
    h.frames(2, vec![]);
    // The page's start, which the window shows already.
    let start = h.app.locations.page_start(5).unwrap();
    assert!(shows(&h, at) && shows(&h, start));
    h.app.jump_to_page(5);
    h.frames(2, vec![]);
    h.app.choose_preset(PresetId::pocketbook());
    h.until(is_pocketbook);
    h.frames(3, vec![]);
    assert!(shows(&h, start) && !shows(&h, at));
}

#[test]
fn a_changed_preset_reaches_every_window_that_uses_it() {
    let dirs = [(); 2].map(|()| tempfile::TempDir::new().unwrap());
    let feed = feed();
    let mine = my_preset(12.0);
    feed.change(noido_settings::Change::Add(mine.clone()));
    let bytes = numbered_markdown(300);
    let (mut h, engines) = typeset_harness(&bytes, &feed, mine.id.clone(), dirs[0].path());
    let (mut other, others) = typeset_harness(&bytes, &feed, PresetId::a4(), dirs[1].path());
    let pages = h.app.view.layout().page_count();
    let larger = my_preset(20.0);
    feed.change(noido_settings::Change::Edit {
        old: mine,
        new: larger.clone(),
    });
    h.until(|h| h.app.view.layout().page_count() > pages);
    other.frames(5, vec![]);
    assert_eq!((engines.count(), others.count()), (2, 1));
    // A name or a default lays out nothing.
    let named = noido_core::Preset {
        name: "Ours".into(),
        ..larger.clone()
    };
    feed.change(noido_settings::Change::Edit {
        old: larger.clone(),
        new: named,
    });
    let kind = noido_core::TextKind::Markdown;
    feed.change(noido_settings::Change::Default(kind, larger.id));
    h.frames(5, vec![]);
    other.frames(5, vec![]);
    assert_eq!((engines.count(), others.count()), (2, 1));
}

#[test]
fn deleting_the_preset_in_use_goes_to_the_default() {
    let dir = tempfile::TempDir::new().unwrap();
    let feed = feed();
    let mut mine = my_preset(12.0);
    mine.typography.set_paper(148.0, 210.0);
    feed.change(noido_settings::Change::Add(mine.clone()));
    let bytes = numbered_markdown(100);
    let (mut h, _) = typeset_harness(&bytes, &feed, mine.id.clone(), dir.path());
    assert!(!is_a4(&h));
    feed.change(noido_settings::Change::Delete(mine.id.clone()));
    h.until(is_a4);
    assert_eq!(h.app.doc_state().unwrap().preset, Some(mine.id));
}

#[test]
fn a_file_that_changes_during_a_new_layout_ends_in_both() {
    let (old, new) = (numbered_markdown(300), numbered_markdown(900));
    let pages_of = |typography: &noido_core::Typography, bytes: &PdfBytes| {
        let path = std::path::Path::new("/nowhere/text.md");
        crate::document::AnyEngine::for_document(path, typography)
            .open(bytes.clone())
            .unwrap()
            .page_count()
    };
    let both = pages_of(&noido_core::Typography::a4(), &new);
    for with_the_old_engine in [true, false] {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut h, engines) = typeset_harness(&old, &feed(), PresetId::pocketbook(), dir.path());
        let engine = h.app.source_engine().unwrap();
        engines.shut(true);
        h.app.choose_preset(PresetId::a4());
        h.frames(2, vec![]);
        engines.shut(false);
        // The watcher read the file before the choice, or after it.
        let engine = match with_the_old_engine {
            true => engine,
            false => h.app.watcher.as_ref().unwrap().engine(),
        };
        let transforms = h.app.transforms.clone();
        let waker: crate::watch::Waker = Arc::new(|| {});
        let version = crate::watch::open_bytes(&engine, &transforms, new.clone(), &waker).ok();
        h.put(version.unwrap(), recompiled_key());
        h.until(|h| is_a4(h) && h.app.view.layout().page_count() == both);
        // It stays so.
        h.frames(20, vec![]);
        assert_eq!(h.app.view.layout().page_count(), both);
    }
    // The new layout first, then the file.
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, _) = typeset_harness(&old, &feed(), PresetId::pocketbook(), dir.path());
    let engine = h.app.source_engine().unwrap();
    h.app.choose_preset(PresetId::a4());
    h.until(is_a4);
    let waker: crate::watch::Waker = Arc::new(|| {});
    let transforms = h.app.transforms.clone();
    let version = crate::watch::open_bytes(&engine, &transforms, new, &waker).ok();
    h.put(version.unwrap(), recompiled_key());
    h.until(|h| is_a4(h) && h.app.view.layout().page_count() == both);
}

#[test]
fn a_new_pagelet_on_the_same_page_number_follows_its_own_text() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, _) = typeset_harness(
        &numbered_markdown(1500),
        &feed(),
        PresetId::pocketbook(),
        dir.path(),
    );
    h.app.pending_pagelet = Some(20);
    h.frames(3, vec![]);
    h.app.choose_preset(PresetId::a4());
    h.until(is_a4);
    h.frames(3, vec![]);
    let page = h.app.pin_preview.as_ref().unwrap().page;
    // The reader closes it, and goes back to Pocketbook.
    h.app.close_pagelet();
    h.app.choose_preset(PresetId::pocketbook());
    h.until(is_pocketbook);
    h.frames(3, vec![]);
    // Another pagelet, on the page with that number.
    h.app.pending_pagelet = Some(page);
    h.frames(3, vec![]);
    let text = h.app.locations.page_start(page).unwrap();
    h.app.choose_preset(PresetId::a4());
    h.until(is_a4);
    h.frames(3, vec![]);
    assert_eq!(
        h.app.pin_preview.as_ref().unwrap().page,
        page_with(&h, text)
    );
}

/// Has the preset and the file change at once, the file read with the
/// engine from before, after the new layout is shown, or with the new
/// one, before.
fn both_changed(late_old_engine: bool) {
    let dir = tempfile::TempDir::new().unwrap();
    let old = numbered_markdown(1500);
    let new = PdfBytes::from([&old[..], &b"\n\nOne more line.\n"[..]].concat());
    let (mut h, engines) = typeset_harness(&old, &feed(), PresetId::pocketbook(), dir.path());
    go_to(&mut h, 20);
    let place = first_in_view(&h);
    h.app.pending_pagelet = Some(9);
    h.frames(3, vec![]);
    let pinned = h.app.locations.page_start(9).unwrap();
    h.until(|h| h.app.textures.contains_key(&9));
    let pocketbook = h.app.source_engine().unwrap();
    let waker: crate::watch::Waker = Arc::new(|| {});
    let transforms = h.app.transforms.clone();
    let engine = if late_old_engine {
        h.app.choose_preset(PresetId::a4());
        h.until(is_a4);
        h.frames(3, vec![]);
        h.until(|h| !h.app.textures.is_empty());
        pocketbook
    } else {
        engines.shut(true);
        h.app.choose_preset(PresetId::a4());
        h.frames(3, vec![]);
        engines.shut(false);
        h.app.watcher.as_ref().unwrap().engine()
    };
    let version = crate::watch::open_bytes(&engine, &transforms, new, &waker).ok();
    h.put(version.unwrap(), recompiled_key());
    h.frames(1, vec![]);
    assert!(images_fit(&h), "an image of the old layout is shown");
    let page = h.app.pin_preview.as_ref().map(|p| p.page);
    assert_eq!(page, Some(page_with(&h, pinned)));
    h.until(is_a4);
    h.frames(20, vec![]);
    h.until(is_a4);
    let page = h.app.pin_preview.as_ref().map(|p| p.page);
    assert_eq!(page, Some(page_with(&h, pinned)));
    let first = first_in_view(&h);
    assert!(
        first.char.abs_diff(place.char) < 1500,
        "{first:?} {place:?}"
    );
}

#[test]
fn the_places_are_kept_when_the_file_and_the_preset_change_at_once() {
    both_changed(false);
    both_changed(true);
}

/// Its text is past the end of what the file has now.
#[test]
fn a_pagelet_whose_text_is_gone_stays_at_its_page_number() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, engines) = typeset_harness(
        &numbered_markdown(1500),
        &feed(),
        PresetId::pocketbook(),
        dir.path(),
    );
    h.app.pending_pagelet = Some(20);
    h.frames(3, vec![]);
    let text = h.app.locations.page_start(20).unwrap();
    engines.shut(true);
    h.app.choose_preset(PresetId::a4());
    h.frames(3, vec![]);
    engines.shut(false);
    let short: String = (0..1500).map(|n| format!("Line {n}.\n\n")).collect();
    let engine = h.app.watcher.as_ref().unwrap().engine();
    h.reload_as(engine, markdown_bytes(&short), recompiled_key());
    assert!(is_a4(&h));
    h.frames(3, vec![]);
    assert_eq!(h.app.locations.page_char(text), None, "not gone");
    assert!(pagelet_on(&h, 20));
}

/// Whether every page image shown is of the page's shape.
fn images_fit(h: &Harness) -> bool {
    h.app.textures.iter().all(|(page, image)| {
        let page = h.app.view.layout().page_size(*page).unwrap();
        let size = image.texture.size_vec2();
        (size.x / size.y - page.width / page.height).abs() < 0.01
    })
}

/// The text it came to the page with is not the page's any more.
#[test]
fn a_pagelet_follows_the_text_a_reload_left_on_its_page() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, _) = typeset_harness(
        &numbered_markdown(1500),
        &feed(),
        PresetId::pocketbook(),
        dir.path(),
    );
    h.app.pending_pagelet = Some(20);
    h.frames(3, vec![]);
    h.app.choose_preset(PresetId::a4());
    h.until(is_a4);
    h.frames(3, vec![]);
    let page = h.app.pin_preview.as_ref().unwrap().page;
    // Fewer characters to a page.
    let short: String = (0..1500).map(|n| format!("Line {n}.\n\n")).collect();
    let engine = h.app.source_engine().unwrap();
    h.reload_as(engine, markdown_bytes(&short), recompiled_key());
    h.frames(3, vec![]);
    assert!(pagelet_on(&h, page));
    let text = h.app.locations.page_start(page).unwrap();
    h.app.choose_preset(PresetId::pocketbook());
    h.until(is_pocketbook);
    h.frames(3, vec![]);
    let shown = h.app.pin_preview.as_ref().map(|p| p.page);
    assert_eq!(shown, Some(page_with(&h, text)));
}

#[test]
fn a_new_layout_leaves_nothing_of_the_old_pages() {
    let dir = tempfile::TempDir::new().unwrap();
    let bytes = numbered_markdown(1500);
    let (mut h, _) = typeset_harness(&bytes, &feed(), PresetId::pocketbook(), dir.path());
    go_to(&mut h, 20);
    h.until(|h| h.app.textures.contains_key(&20));
    // A place past the end of a file that got shorter.
    let engine = h.app.source_engine().unwrap();
    let transforms = h.app.transforms.clone();
    let waker: crate::watch::Waker = Arc::new(|| {});
    let short = numbered_markdown(300);
    let version = crate::watch::open_bytes(&engine, &transforms, short, &waker).ok();
    h.put(version.unwrap(), recompiled_key());
    h.frames(2, vec![]);
    assert!(h.app.clamped.is_some());
    h.until(|h| !h.app.textures.is_empty());
    h.app.choose_preset(PresetId::a4());
    h.until(is_a4);
    assert!(h.app.clamped.is_none());
    // The file is read by it from now on.
    let reads = h.app.watcher.as_ref().unwrap().engine();
    assert!(Arc::ptr_eq(&reads, &h.app.source_engine().unwrap()));
}

#[test]
fn a_page_of_the_old_size_is_not_drawn_on_the_new_one() {
    let dir = tempfile::TempDir::new().unwrap();
    let bytes = numbered_markdown(1500);
    let (mut h, _) = typeset_harness(&bytes, &feed(), PresetId::pocketbook(), dir.path());
    h.until(|h| h.app.textures.contains_key(&0));
    h.app.choose_preset(PresetId::a4());
    h.until(is_a4);
    assert!(images_fit(&h));
}

#[test]
fn a_new_layout_needs_no_file() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("text.md");
    std::fs::write(&path, &*numbered_markdown(100)).unwrap();
    let bytes = crate::load::load_document(&path).unwrap();
    let state = tempfile::TempDir::new().unwrap();
    let (mut h, _) = typeset_harness(&bytes, &feed(), PresetId::pocketbook(), state.path());
    std::fs::remove_file(&path).unwrap();
    h.app.choose_preset(PresetId::a4());
    h.until(is_a4);
}

#[test]
fn fewer_pages_keep_pins_turns_and_the_pagelet_for_later() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, _) = typeset_harness(
        &numbered_markdown(1500),
        &feed(),
        PresetId::pocketbook(),
        dir.path(),
    );
    let last = h.app.view.layout().page_count() - 1;
    assert!(h.app.pins.toggle(last, &h.app.locations));
    let turned = noido_core::Rotation::R90;
    h.app.set_rotation(last, turned);
    h.app.pending_pagelet = Some(last);
    h.frames(3, vec![]);
    let text = h.app.locations.page_start(last).unwrap();
    for _ in 0..2 {
        h.app.choose_preset(PresetId::a4());
        h.until(is_a4);
        h.frames(3, vec![]);
        assert!(h.app.view.layout().page_count() <= last);
        let page = page_with(&h, text);
        assert_eq!(pinned_pages(&h), [page]);
        assert_eq!(h.app.pin_preview.as_ref().map(|p| p.page), Some(page));
        h.app.choose_preset(PresetId::pocketbook());
        h.until(is_pocketbook);
        h.frames(3, vec![]);
        assert_eq!(pinned_pages(&h), [last]);
        assert_eq!(h.app.pin_preview.as_ref().map(|p| p.page), Some(last));
        assert_eq!(h.app.transforms.get(last).rotation, turned);
    }
}

/// Opens "Typeset as" in the menu that is open.
fn open_typeset_as(h: &mut Harness) {
    let entry = h.text_rect("Typeset as").expect("no Typeset as");
    h.click(entry.center());
    h.frames(3, vec![]);
}

#[test]
fn the_page_menu_offers_the_presets_of_a_markdown_file() {
    let dir = tempfile::TempDir::new().unwrap();
    let feed = feed();
    feed.change(noido_settings::Change::Add(my_preset(12.0)));
    let bytes = numbered_markdown(100);
    let (mut h, _) = typeset_harness(&bytes, &feed, PresetId::a4(), dir.path());
    for menu in [open_typeset_page_menu, open_menu] {
        menu(&mut h);
        open_typeset_as(&mut h);
        let tops = ["Pocketbook", "A4", "Mine"].map(|name| {
            let rect = h.text_rect(name).unwrap_or_else(|| panic!("no {name}"));
            assert_eq!(checked(&h, name), name == "A4", "{name}");
            rect.top()
        });
        assert!(tops.is_sorted(), "{tops:?}");
        assert!(!h.is_on(egui::Role::RadioButton, "Pocketbook"));
        assert!(h.is_on(egui::Role::RadioButton, "A4"));
        h.node(egui::Role::RadioGroup, "Typeset as");
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(3, vec![]);
        assert!(h.text_rect("Typeset as").is_none());
    }
}

#[test]
fn choosing_one_typesets_the_document() {
    let dir = tempfile::TempDir::new().unwrap();
    let bytes = numbered_markdown(100);
    let (mut h, _) = typeset_harness(&bytes, &feed(), PresetId::a4(), dir.path());
    open_typeset_page_menu(&mut h);
    open_typeset_as(&mut h);
    h.click_text("Pocketbook");
    h.until(is_pocketbook);
    assert!(h.text_rect("Typeset as").is_none(), "the menu stayed open");
    open_menu(&mut h);
    open_typeset_as(&mut h);
    h.click_text("A4");
    h.until(is_a4);
}

#[test]
fn a_pdf_has_no_typeset_as() {
    let mut h = Harness::new();
    open_page_menu(&mut h);
    assert!(h.text_rect("Select text").is_some());
    assert!(h.text_rect("Typeset as").is_none());
    h.press(egui::Key::Escape, Modifiers::NONE);
    // Tall enough for all of the menu.
    h.size.y = 1600.0;
    h.frames(2, vec![]);
    open_menu(&mut h);
    assert!(h.text_rect("Edit presets…").is_some(), "{:?}", h.texts());
    assert!(h.text_rect("Typeset as").is_none());
}

#[test]
fn a_document_whose_preset_is_gone_checks_the_default_it_is_typeset_by() {
    use noido_core::TextKind::Markdown;
    let dir = tempfile::TempDir::new().unwrap();
    let feed = feed();
    feed.change(noido_settings::Change::Add(my_preset(12.0)));
    let bytes = numbered_markdown(100);
    let (mut h, _) = typeset_harness(&bytes, &feed, mine(), dir.path());
    feed.change(noido_settings::Change::Delete(mine()));
    h.until(is_a4);
    for (default, name) in [
        (PresetId::pocketbook(), "Pocketbook"),
        (PresetId::a4(), "A4"),
    ] {
        feed.change(noido_settings::Change::Default(Markdown, default));
        h.until(|h| is_a4(h) == (name == "A4"));
        for menu in [open_typeset_page_menu, open_menu] {
            menu(&mut h);
            open_typeset_as(&mut h);
            for entry in ["Pocketbook", "A4"] {
                assert_eq!(checked(&h, entry), entry == name, "{entry}, not {name}");
            }
            h.press(egui::Key::Escape, Modifiers::NONE);
            h.press(egui::Key::Escape, Modifiers::NONE);
            h.frames(3, vec![]);
        }
    }
    // In case the file with it comes back.
    assert_eq!(h.app.doc_state().unwrap().preset, Some(mine()));
}

#[test]
fn choosing_the_checked_default_makes_it_the_documents_own() {
    use noido_core::TextKind::Markdown;
    for menu in [open_typeset_page_menu, open_menu] {
        let dir = tempfile::TempDir::new().unwrap();
        let feed = feed();
        let bytes = numbered_markdown(100);
        let (mut h, _) = typeset_harness(&bytes, &feed, mine(), dir.path());
        menu(&mut h);
        open_typeset_as(&mut h);
        h.click_text("A4");
        h.frames(3, vec![]);
        assert_eq!(h.app.doc_state().unwrap().preset, Some(PresetId::a4()));
        let pocketbook = PresetId::pocketbook();
        feed.change(noido_settings::Change::Default(Markdown, pocketbook));
        h.frames(3, vec![]);
        open_typeset_page_menu(&mut h);
        open_typeset_as(&mut h);
        assert!(checked(&h, "A4") && !checked(&h, "Pocketbook"));
    }
}

#[test]
fn a_long_list_scrolls() {
    let dir = tempfile::TempDir::new().unwrap();
    let feed = feed();
    for n in 0..60 {
        let preset = noido_core::Preset {
            id: PresetId(format!("{n}")),
            name: format!("Number {n}"),
            ..my_preset(12.0)
        };
        feed.change(noido_settings::Change::Add(preset));
    }
    let bytes = numbered_markdown(100);
    let (mut h, _) = typeset_harness(&bytes, &feed, PresetId::pocketbook(), dir.path());
    h.size = vec2(700.0, 640.0);
    h.frames(3, vec![]);
    h.right_click(pos2(350.0, 250.0));
    h.frames(3, vec![]);
    open_typeset_as(&mut h);
    let screen = Rect::from_min_size(pos2(0.0, 0.0), h.size);
    let edit = h
        .text_rect("Edit presets…")
        .unwrap_or_else(|| panic!("{:?}", h.texts()));
    assert!(screen.contains_rect(edit), "{edit:?}");
    let first = h.text_rect("Pocketbook").unwrap();
    h.frames(1, vec![Event::PointerMoved(first.center())]);
    for _ in 0..40 {
        h.frames(
            1,
            vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -200.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            }],
        );
    }
    h.frames(20, vec![]);
    let last = h.text_rect("Number 59").expect("not reached");
    assert!(
        screen.contains_rect(last) && last.bottom() <= edit.top(),
        "{last:?}"
    );
    h.click(last.center());
    h.until(is_a4);
    assert_eq!(
        h.app.doc_state().unwrap().preset,
        Some(PresetId("59".into()))
    );
}

/// The control with `role` called `name`, on the screen.
fn control(h: &mut Harness, role: egui::Role, name: &str) -> Rect {
    let bounds = h.node(role, name).bounds().expect("no bounds");
    Rect::from_min_max(
        pos2(bounds.x0 as f32, bounds.y0 as f32),
        pos2(bounds.x1 as f32, bounds.y1 as f32),
    )
}

fn click_control(h: &mut Harness, role: egui::Role, name: &str) {
    let at = control(h, role, name).center();
    h.click(at);
    h.frames(3, vec![]);
}

fn click_button(h: &mut Harness, name: &str) {
    click_control(h, egui::Role::Button, name);
}

/// Clicks the text `text` that was painted last: over the page.
fn click_last(h: &mut Harness, text: &str) {
    fn find(shape: &egui::Shape, text: &str) -> Option<Rect> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == text => {
                Some(Rect::from_min_size(t.pos, t.galley.size()))
            }
            egui::Shape::Vec(shapes) => shapes.iter().rev().find_map(|s| find(s, text)),
            _ => None,
        }
    }
    let at = h.shapes.iter().rev().find_map(|c| find(&c.shape, text));
    let at = at.unwrap_or_else(|| panic!("no {text}: {:?}", h.texts()));
    h.click(at.center());
}

/// Chooses `entry` in the list that `name` opens.
fn choose_in(h: &mut Harness, name: &str, entry: &str) {
    click_control(h, egui::Role::ComboBox, name);
    click_last(h, entry);
    h.frames(3, vec![]);
}

fn is_disabled(h: &mut Harness, role: egui::Role, name: &str) -> bool {
    h.node(role, name).is_disabled()
}

fn number_in(h: &mut Harness, name: &str) -> f64 {
    h.node(egui::Role::SpinButton, name)
        .numeric_value()
        .unwrap()
}

fn preset_names(feed: &crate::presets::PresetsFeed) -> Vec<String> {
    feed.latest().1.all().map(|p| p.name.clone()).collect()
}

fn saved_presets(dir: &std::path::Path) -> Arc<noido_core::Presets> {
    let file = noido_settings::PresetsFile::at(dir);
    let feed = crate::presets::PresetsFeed::load(Some(file));
    feed.settle();
    feed.latest().1
}

#[test]
fn it_opens_on_the_documents_preset() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, ..) = typesetting_page(dir.path(), PresetId::a4(), None);
    assert_eq!(number_in(&mut h, "Paper width"), 210.0);
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert!(h.app.typesetting_page.is_none());
    let (mut h, ..) = typesetting_page(dir.path(), PresetId::pocketbook(), None);
    assert!((number_in(&mut h, "Paper width") - 129.0).abs() < 0.1);
}

#[test]
fn the_page_is_drawn_with_letters_there_are() {
    let dir = tempfile::TempDir::new().unwrap();
    let (h, ..) = typesetting_page(dir.path(), mine(), Some(my_preset(12.5)));
    let texts = h.texts();
    let font = egui::TextStyle::Body.resolve(&h.ctx.global_style());
    for text in &texts {
        let drawn = h.ctx.fonts_mut(|fonts| fonts.has_glyphs(&font, text));
        assert!(drawn, "{text:?}");
    }
    // Whole numbers without decimals.
    for value in ["30", "12.5"] {
        assert!(texts.iter().any(|text| text == value), "{texts:?}");
    }
}

#[test]
fn the_name_is_in_the_middle_of_its_field() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, ..) = typesetting_page(dir.path(), PresetId::a4(), Some(my_preset(12.0)));
    click_button(&mut h, "Mine");
    let field = control(&mut h, egui::Role::TextInput, "Name");
    let label = h.text_rect("Name").unwrap();
    let mut name = None;
    for shape in &h.shapes {
        if let egui::Shape::Text(t) = &shape.shape
            && t.galley.text() == "Mine"
            && field.contains(t.pos)
        {
            name = Some(Rect::from_min_size(t.pos, t.galley.size()));
        }
    }
    let name = name.expect("no name in the field");
    assert!(
        (name.center().y - label.center().y).abs() < 1.5,
        "{name:?} {label:?}"
    );
}

#[test]
fn a_built_in_preset_cannot_be_changed() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, ..) = typesetting_page(dir.path(), PresetId::a4(), Some(my_preset(12.0)));
    assert!(h.text_rect("Copy this preset to change it.").is_some());
    assert!(is_disabled(&mut h, egui::Role::TextInput, "Name"));
    for name in [
        "Paper width",
        "Paper height",
        "Top margin",
        "Bottom margin",
        "Left margin",
        "Right margin",
        "Text size",
        "Line spacing",
    ] {
        assert!(is_disabled(&mut h, egui::Role::SpinButton, name), "{name}");
    }
    for name in ["Paper", "Text", "Headings"] {
        assert!(is_disabled(&mut h, egui::Role::ComboBox, name), "{name}");
    }
    assert!(is_disabled(&mut h, egui::Role::Button, "Delete"));
    assert!(!is_disabled(&mut h, egui::Role::Button, "Copy"));
    click_button(&mut h, "Mine");
    assert!(h.text_rect("Copy this preset to change it.").is_none());
    assert!(!is_disabled(&mut h, egui::Role::SpinButton, "Text size"));
    assert!(!is_disabled(&mut h, egui::Role::Button, "Delete"));
}

#[test]
fn copy_makes_one_and_selects_its_name() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, _, feed) = typesetting_page(dir.path(), PresetId::pocketbook(), None);
    click_button(&mut h, "Copy");
    assert_eq!(preset_names(&feed), ["Pocketbook", "A4", "Pocketbook 2"]);
    h.typed("Small");
    h.press(egui::Key::Enter, Modifiers::NONE);
    h.frames(2, vec![]);
    let saved = saved_presets(dir.path());
    let small = saved.all().last().unwrap();
    assert_eq!(small.name, "Small");
    assert_eq!(small.typography, noido_core::Typography::pocketbook());
}

#[test]
fn new_starts_from_a4() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, ..) = typesetting_page(dir.path(), PresetId::pocketbook(), None);
    click_button(&mut h, "New");
    let saved = saved_presets(dir.path());
    assert_eq!(saved.all().count(), 3);
    let new = saved.all().last().unwrap();
    assert_eq!(new.typography, noido_core::Typography::a4());
}

#[test]
fn an_empty_name_goes_back_to_the_last_one() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, _, feed) = typesetting_page(dir.path(), mine(), Some(my_preset(12.0)));
    click_control(&mut h, egui::Role::TextInput, "Name");
    h.press(egui::Key::A, Modifiers::COMMAND);
    h.press(egui::Key::Backspace, Modifiers::NONE);
    h.press(egui::Key::Enter, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(preset_names(&feed), ["Pocketbook", "A4", "Mine"]);
    assert_eq!(h.node(egui::Role::TextInput, "Name").value(), Some("Mine"));
}

#[test]
fn a_dragged_size_is_saved_when_let_go() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, engines, feed) = typesetting_page(dir.path(), mine(), Some(my_preset(12.0)));
    let (before, version) = (engines.count(), feed.latest().0);
    let at = control(&mut h, egui::Role::SpinButton, "Text size").center();
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frames(1, vec![Event::PointerMoved(at)]);
    h.frames(1, vec![button(at, true)]);
    for step in 1..=10 {
        h.frames(
            1,
            vec![Event::PointerMoved(at + vec2(4.0 * step as f32, 0.0))],
        );
    }
    let shown = number_in(&mut h, "Text size");
    assert!(shown > 12.0, "{shown}");
    assert_eq!((engines.count(), feed.latest().0), (before, version));
    h.frames(1, vec![button(at + vec2(40.0, 0.0), false)]);
    h.frames(3, vec![]);
    assert_eq!(
        (engines.count(), feed.latest().0),
        (before + 1, version + 1)
    );
    let saved = saved_presets(dir.path()).get(&mine()).unwrap().clone();
    assert_eq!(saved.typography.size, shown);
    // The lines go along.
    assert!((saved.typography.leading - 15.0 * shown / 12.0).abs() < 1e-9);
}

fn type_top_margin(h: &mut Harness, text: &str) {
    click_control(h, egui::Role::SpinButton, "Top margin");
    for digit in text.chars() {
        h.typed(&digit.to_string());
    }
}

#[test]
fn a_typed_margin_is_saved_when_left() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, engines, feed) = typesetting_page(dir.path(), mine(), Some(my_preset(12.0)));
    let (before, version) = (engines.count(), feed.latest().0);
    type_top_margin(&mut h, "25");
    assert_eq!((engines.count(), feed.latest().0), (before, version));
    h.press(egui::Key::Tab, Modifiers::NONE);
    h.frames(3, vec![]);
    assert_eq!(
        (engines.count(), feed.latest().0),
        (before + 1, version + 1)
    );
    let saved = saved_presets(dir.path());
    assert_eq!(saved.get(&mine()).unwrap().typography.top, 25.0);
}

#[test]
fn closing_saves_a_half_typed_margin() {
    for close in [egui::Key::Escape, egui::Key::Q, egui::Key::Comma] {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut h, ..) = typesetting_page(dir.path(), mine(), Some(my_preset(12.0)));
        type_top_margin(&mut h, "25");
        match close {
            egui::Key::Escape => h.press(close, Modifiers::NONE),
            egui::Key::Q => h.app.save_now(),
            // As the macOS menu does.
            _ => h.app.queued.push(Action::OpenSettings),
        }
        h.frames(2, vec![]);
        let saved = saved_presets(dir.path());
        assert_eq!(
            saved.get(&mine()).unwrap().typography.top,
            25.0,
            "{close:?}"
        );
        assert_eq!(h.app.typesetting_page.is_some(), close == egui::Key::Q);
    }
}

#[test]
fn passing_through_the_fields_rounds_nothing() {
    let dir = tempfile::TempDir::new().unwrap();
    let copy = noido_core::Preset {
        typography: noido_core::Typography::pocketbook(),
        ..my_preset(12.0)
    };
    let (mut h, engines, feed) = typesetting_page(dir.path(), mine(), Some(copy));
    let (before, version) = (engines.count(), feed.latest().0);
    click_control(&mut h, egui::Role::SpinButton, "Paper width");
    for _ in 0..12 {
        h.press(egui::Key::Tab, Modifiers::NONE);
        h.frames(1, vec![]);
    }
    assert_eq!((engines.count(), feed.latest().0), (before, version));
}

#[test]
fn choosing_a_smaller_paper_shrinks_the_margins_shown() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut wide = my_preset(12.0);
    (wide.typography.left, wide.typography.right) = (80.0, 80.0);
    let (mut h, ..) = typesetting_page(dir.path(), mine(), Some(wide));
    choose_in(&mut h, "Paper", "B-format");
    assert_eq!(number_in(&mut h, "Paper width"), 129.0);
    assert_eq!(number_in(&mut h, "Left margin"), 44.5);
}

#[test]
fn a_chosen_font_is_saved() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, ..) = typesetting_page(dir.path(), mine(), Some(my_preset(12.0)));
    choose_in(&mut h, "Text", "New Computer Modern");
    choose_in(&mut h, "Headings", "Alegreya Sans");
    let saved = saved_presets(dir.path()).get(&mine()).unwrap().clone();
    assert_eq!(saved.typography.text, "New Computer Modern");
    assert_eq!(saved.typography.headings, "Alegreya Sans");
}

#[test]
fn a_sans_serif_font_can_be_chosen_for_text() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, ..) = typesetting_page(dir.path(), mine(), Some(my_preset(12.0)));
    for font in ["Libertinus Sans", "Alegreya Sans"] {
        choose_in(&mut h, "Text", font);
        let saved = saved_presets(dir.path()).get(&mine()).unwrap().clone();
        assert_eq!(saved.typography.text, font);
    }
}

#[test]
fn delete_asks_first() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, _, feed) = typesetting_page(dir.path(), mine(), Some(my_preset(12.0)));
    let question = "Delete “Mine”? Documents that use it go back to the default.";
    for keep in ["Cancel", "Escape"] {
        click_button(&mut h, "Delete");
        assert!(h.text_rect(question).is_some(), "{:?}", h.texts());
        match keep {
            "Cancel" => click_button(&mut h, "Cancel"),
            _ => h.press(egui::Key::Escape, Modifiers::NONE),
        }
        h.frames(3, vec![]);
        assert!(h.text_rect(question).is_none(), "{keep}");
        assert!(h.app.typesetting_page.is_some(), "{keep}");
        assert_eq!(preset_names(&feed).len(), 3, "{keep}");
    }
    click_button(&mut h, "Delete");
    // The question's button.
    click_last(&mut h, "Delete");
    h.frames(3, vec![]);
    assert_eq!(preset_names(&feed), ["Pocketbook", "A4"]);
    assert!(h.app.typesetting_page.is_some());
    h.until(is_a4);
}

#[test]
fn use_for_this_document_typesets_it() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, ..) = typesetting_page(dir.path(), PresetId::a4(), None);
    assert!(is_disabled(
        &mut h,
        egui::Role::Button,
        "Use for this document"
    ));
    click_button(&mut h, "Pocketbook");
    click_button(&mut h, "Use for this document");
    h.until(is_pocketbook);
}

#[test]
fn a_document_whose_preset_is_gone_can_take_the_default_for_good() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, ..) = typesetting_page(dir.path(), PresetId("gone".into()), None);
    let a4 = h.node(egui::Role::Button, "A4");
    let selected = a4.toggled() == Some(egui::accesskit::Toggled::True);
    assert!(selected, "the page opens on another");
    assert_eq!(a4.description(), Some("used by this document"));
    click_button(&mut h, "Use for this document");
    assert_eq!(h.app.doc_state().unwrap().preset, Some(PresetId::a4()));
    assert!(is_disabled(
        &mut h,
        egui::Role::Button,
        "Use for this document"
    ));
}

/// A PDF's harness with the Typesetting page open.
fn page_over_a_pdf() -> Harness {
    let mut h = Harness::build(|app| app.with_typesetting(pdf_typesetting()));
    h.app.queued.push(Action::EditPresets);
    h.frames(4, vec![]);
    h
}

#[test]
fn over_a_pdf_it_opens_on_pocketbook() {
    let mut h = page_over_a_pdf();
    assert!((number_in(&mut h, "Paper width") - 129.0).abs() < 0.1);
    assert!(h.text_rect("Use for this document").is_none());
}

#[test]
fn the_defaults_are_chosen_here() {
    use noido_core::TextKind::{Epub, Markdown};
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, ..) = typesetting_page(dir.path(), mine(), Some(my_preset(12.0)));
    choose_in(&mut h, "New EPUBs", "Mine");
    choose_in(&mut h, "New markdown", "Pocketbook");
    let saved = saved_presets(dir.path());
    assert_eq!(saved.default_for(Epub), &mine());
    assert_eq!(saved.default_for(Markdown), &PresetId::pocketbook());
}

#[test]
fn the_document_scrolls_behind_the_page_and_nothing_else_answers() {
    let mut h = linking_everywhere();
    h.app.typesetting = Some(pdf_typesetting());
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(20, vec![]);
    let link = screen_pos(&h, 0, 120.0, 95.0);
    h.click(link);
    h.frames(3, vec![]);
    assert_eq!(h.opened.len(), 1, "no link there to begin with");
    h.app.queued.push(Action::EditPresets);
    h.frames(4, vec![]);
    // Out of the way of what is tried.
    let page = h
        .ctx
        .memory(|m| m.area_rect(crate::typesetting::id()).unwrap());
    assert!(!page.contains(link), "{page:?} {link:?}");

    let state = h.app.view.state();
    let open = h.app.sidebar.open;
    h.click(link);
    h.drag(link + vec2(80.0, 0.0), vec2(90.0, 0.0));
    h.modifiers = Modifiers::SHIFT;
    h.drag(link + vec2(80.0, 0.0), vec2(90.0, 0.0));
    h.modifiers = Modifiers::NONE;
    h.right_click(link);
    h.frames(3, vec![]);
    assert!(!egui::Popup::is_any_open(&h.ctx), "a menu opened");
    h.press(egui::Key::W, Modifiers::NONE);
    h.press(egui::Key::Z, Modifiers::COMMAND);
    let card = thumb_rect(&h, 1).center();
    h.click(card);
    let (menu, search) = (h.app.bar.menu.center(), h.app.bar.search.center());
    h.click(menu);
    h.frames(3, vec![]);
    assert!(!egui::Popup::is_any_open(&h.ctx), "the menu opened");
    h.click(search);
    h.frames(2, vec![]);
    assert!(!h.ctx.text_edit_focused(), "the search field took the keys");
    for action in [Action::FitWidth, Action::LastPage, Action::ToggleSidebar] {
        // As the macOS menu sends them.
        h.app.queued.push(action);
    }
    h.frames(3, vec![]);
    assert_eq!(h.app.view.state(), state);
    assert_eq!(h.app.sidebar.open, open);
    assert_eq!(h.opened.len(), 1);
    assert!(h.app.select.selection.is_none());

    let before = h.app.view.offset().1;
    wheel_at(&mut h, link);
    assert!(h.app.view.offset().1 > before, "the wheel did nothing");
    // Over the page itself it doesn't reach the document.
    h.frames(60, vec![]);
    let before = h.app.view.offset().1;
    wheel_at(&mut h, page.center_top() + vec2(0.0, 12.0));
    assert_eq!(h.app.view.offset().1, before);
}

#[test]
fn the_fullscreen_search_field_does_not_answer_behind_the_page() {
    let mut h = linking_everywhere();
    h.app.typesetting = Some(pdf_typesetting());
    h.fullscreen = true;
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(20, vec![]);
    let search = h.app.bar.search.center();
    h.click(search);
    h.frames(2, vec![]);
    assert!(h.ctx.text_edit_focused(), "no field there to begin with");
    h.app.queued.push(Action::EditPresets);
    h.frames(4, vec![]);
    h.click(search);
    h.frames(2, vec![]);
    assert!(!h.ctx.text_edit_focused(), "the search field took the keys");
}

#[test]
fn a_flip_behind_the_page_in_fullscreen_shows_the_page_number() {
    let mut h = paged_fullscreen();
    h.app.typesetting = Some(pdf_typesetting());
    h.app.queued.push(Action::EditPresets);
    h.frames(4, vec![]);
    assert!(h.app.typesetting_page.is_some());
    let corner = h.app.last_scroll.unwrap().inner.left_bottom() + vec2(30.0, -30.0);
    wheel_at(&mut h, corner);
    assert_eq!(floating_number(&h).as_deref(), Some("2 / 30"));
}

#[test]
fn the_wheel_flips_pages_behind_the_page() {
    let dir = tempfile::TempDir::new().unwrap();
    let bytes = numbered_markdown(300);
    let (mut h, _) = typeset_harness(&bytes, &feed(), PresetId::a4(), dir.path());
    h.press(egui::Key::C, Modifiers::NONE);
    h.press(egui::Key::F, Modifiers::NONE);
    h.frames(3, vec![]);
    h.app.queued.push(Action::EditPresets);
    h.frames(4, vec![]);
    let spread = h.app.view.current_spread().unwrap();
    let corner = h.app.last_scroll.unwrap().inner.left_bottom() + vec2(30.0, -30.0);
    wheel_at(&mut h, corner);
    assert_eq!(h.app.view.current_spread(), Some(spread + 1));
}

#[test]
fn a_file_that_cannot_be_used_says_why() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("presets.toml");
    std::fs::write(&path, "not [ toml").unwrap();
    let (mut h, _, feed) = typesetting_page(dir.path(), PresetId::a4(), None);
    let said = h.texts().join("\n");
    assert!(said.contains("presets.toml"), "{said}");
    click_button(&mut h, "New");
    assert_eq!(feed.latest().1.all().count(), 3, "it holds for this run");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "not [ toml");
    click_button(&mut h, "Replace it");
    assert_eq!(saved_presets(dir.path()).all().count(), 3);
    assert!(h.text_rect("Replace it").is_none());
}

fn page_rect_of(h: &Harness) -> Rect {
    h.ctx
        .memory(|m| m.area_rect(crate::typesetting::id()).unwrap())
}

#[test]
fn the_pagelet_is_still_behind_the_page() {
    let mut h = pagelet_linking(&[0], 0);
    h.app.typesetting = Some(pdf_typesetting());
    h.app.queued.push(Action::EditPresets);
    h.frames(5, vec![]);
    let dialog = page_rect_of(&h);
    let before = h.app.pin_preview.as_ref().unwrap().rect;
    let state = h.app.view.state();
    let free = |at: egui::Pos2| !dialog.expand(3.0).contains(at);
    let mut tried = 0;
    for fx in [0.03, 0.2, 0.5, 0.8, 0.97] {
        for fy in [0.03, 0.2, 0.5, 0.8, 0.97] {
            let at = before.min + before.size() * vec2(fx, fy);
            if free(at) {
                tried += 1;
                h.click(at);
                h.drag(at, vec2(15.0, 20.0));
                h.right_click(at);
                h.frames(2, vec![]);
                assert!(!egui::Popup::is_any_open(&h.ctx));
            }
        }
    }
    // A drag doesn't pan.
    let edge = h.app.last_scroll.unwrap().inner.right_bottom() - vec2(40.0, 40.0);
    assert!(free(edge));
    h.drag(edge, vec2(0.0, -300.0));
    h.frames(10, vec![]);
    assert!(tried > 3);
    assert_eq!(h.app.pin_preview.as_ref().unwrap().rect, before);
    assert_eq!(h.app.view.state(), state);
    assert!(h.opened.is_empty());
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(3, vec![]);
    h.drag(edge, vec2(0.0, -300.0));
    h.frames(10, vec![]);
    assert_ne!(h.app.view.state(), state, "the pan doesn't come back");
}

#[test]
fn a_notes_icon_is_still_behind_the_page() {
    let (mut h, _) = selecting();
    h.app.typesetting = Some(pdf_typesetting());
    let index = add_spot(&mut h, 0, 2, "short");
    h.frames(3, vec![]);
    let icon = h
        .app
        .note_icons
        .iter()
        .find(|(i, _)| *i == index)
        .unwrap()
        .1
        .center();
    h.click(icon);
    h.frames(3, vec![]);
    assert!(!h.app.cards.open.is_empty(), "opens to begin with");
    h.click(icon);
    h.frames(3, vec![]);
    h.app.queued.push(Action::EditPresets);
    h.frames(4, vec![]);
    assert!(!page_rect_of(&h).contains(icon));
    let open = h.app.cards.open.clone();
    h.click(icon);
    h.drag(icon, vec2(30.0, 30.0));
    h.frames(5, vec![]);
    assert_eq!(h.app.cards.open, open);
    assert!(h.app.annotations.items().len() == 1);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(5, vec![]);
    h.click(icon);
    h.frames(3, vec![]);
    assert_ne!(h.app.cards.open, open);
}

#[test]
fn the_document_is_not_dimmed_behind_the_page() {
    let dir = tempfile::TempDir::new().unwrap();
    let bytes = numbered_markdown(300);
    let (mut h, _) = typeset_harness(&bytes, &feed(), PresetId::pocketbook(), dir.path());
    h.until(|h| !h.app.textures.is_empty());
    h.frames(60, vec![]);
    let meshes = |h: &Harness| -> Vec<Color32> {
        fn walk(s: &egui::Shape, out: &mut Vec<Color32>) {
            match s {
                egui::Shape::Mesh(m) => out.extend(m.vertices.first().map(|v| v.color)),
                egui::Shape::Rect(r) if r.brush.is_some() => out.push(r.fill),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        h.shapes.iter().for_each(|c| walk(&c.shape, &mut out));
        out
    };
    let before = meshes(&h);
    h.app.queued.push(Action::EditPresets);
    h.frames(30, vec![]);
    let after = meshes(&h);
    assert!(!before.is_empty());
    assert_eq!(before[..], after[..before.len()]);
}

#[test]
fn the_sidebar_keeps_its_width_behind_the_page() {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    h.app.typesetting = Some(pdf_typesetting());
    let edge = |h: &Harness| pos2(h.app.last_scroll.unwrap().inner.min.x, h.size.y - 30.0);
    for open in [false, true] {
        if open {
            h.app.queued.push(Action::EditPresets);
            h.frames(4, vec![]);
        }
        let before = h.app.sidebar.width;
        for x in [-3.0, -1.0, 0.0, 1.0] {
            let at = edge(&h) + vec2(x, 0.0);
            h.drag(at, vec2(30.0, 0.0));
            h.frames(2, vec![]);
        }
        if open {
            assert!(!page_rect_of(&h).expand(10.0).contains(edge(&h)));
        }
        assert_eq!(h.app.sidebar.width == before, open);
    }
}

#[test]
fn opening_the_page_ends_a_search_being_typed_and_a_note_being_placed() {
    let mut h = Harness::build(|app| app.with_typesetting(pdf_typesetting()));
    h.app.placing_note = true;
    let search = h.app.bar.search.center();
    h.click(search);
    h.typed("cat");
    h.app.placing_note = true;
    h.app.queued.push(Action::EditPresets);
    h.frames(3, vec![]);
    assert!(!h.app.placing_note);
    assert!(!h.ctx.text_edit_focused());
    h.press(egui::Key::Escape, Modifiers::NONE);
    assert!(h.app.typesetting_page.is_none());
    assert_eq!(h.app.search, "cat");
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_replaced_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::TempDir::new().unwrap();
    let state = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join("presets.toml"), "not [ toml").unwrap();
    let feed = crate::presets::PresetsFeed::load(Some(noido_settings::PresetsFile::at(dir.path())));
    let bytes = numbered_markdown(100);
    let (mut h, _) = typeset_harness(&bytes, &feed, PresetId::a4(), state.path());
    h.app.queued.push(Action::EditPresets);
    h.frames(4, vec![]);
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
    click_button(&mut h, "Replace it");
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let error = h.app.typesetting_page.as_ref().unwrap().error.clone();
    assert!(error.is_some(), "no error at all");
    let said = h.texts().join("\n");
    assert!(
        said.contains("Couldn't save presets"),
        "error is {error:?}, shown: {said}"
    );
}

#[cfg(unix)]
#[test]
fn a_typed_value_that_cannot_be_saved_as_the_page_closes_is_said() {
    use std::os::unix::fs::PermissionsExt;
    for by_escape in [true, false] {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut h, _, _) = typesetting_page(dir.path(), PresetId::a4(), None);
        click_button(&mut h, "New");
        h.press(egui::Key::Enter, Modifiers::NONE);
        click_control(&mut h, egui::Role::TextInput, "Name");
        h.press(egui::Key::A, Modifiers::COMMAND);
        h.typed("Novel");
        let mode = std::fs::Permissions::from_mode;
        std::fs::set_permissions(dir.path(), mode(0o555)).unwrap();
        if by_escape {
            h.app.close_typesetting_page();
            h.frames(3, vec![]);
        } else {
            h.click_text("Close");
            h.frames(3, vec![]);
        }
        std::fs::set_permissions(dir.path(), mode(0o755)).unwrap();
        assert!(h.app.typesetting_page.is_none());
        let said = h.texts().join("\n");
        assert!(
            said.contains("Couldn't save presets"),
            "{by_escape}: {said}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_failed_save_is_said_and_the_change_holds() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, _, feed) = typesetting_page(dir.path(), PresetId::a4(), None);
    let mode = std::fs::Permissions::from_mode;
    std::fs::set_permissions(dir.path(), mode(0o555)).unwrap();
    click_button(&mut h, "New");
    let said = h.texts().join("\n");
    assert!(said.contains("Couldn't save presets"), "{said}");
    assert_eq!(feed.latest().1.all().count(), 3);
    // Pressing on changes nothing about that.
    click_button(&mut h, "Copy");
    assert_eq!(feed.latest().1.all().count(), 4);
    // Closing doesn't say it once more.
    h.press(egui::Key::Enter, Modifiers::NONE);
    h.click_text("Close");
    h.frames(3, vec![]);
    std::fs::set_permissions(dir.path(), mode(0o755)).unwrap();
    assert!(h.app.typesetting_page.is_none());
    assert!(h.app.notice.is_none());
}

/// The disk answers when the page is long closed.
#[cfg(unix)]
#[test]
fn a_preset_that_fails_to_save_after_the_page_closed_is_said() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, _, feed) = typesetting_page(dir.path(), PresetId::a4(), None);
    feed.hold(true);
    click_button(&mut h, "New");
    assert_eq!(feed.latest().1.all().count(), 3, "waits for the disk");
    h.press(egui::Key::Enter, Modifiers::NONE);
    h.click_text("Close");
    h.frames(3, vec![]);
    assert!(h.app.typesetting_page.is_none());
    assert!(h.app.notice.is_none());
    {
        let _read_only = ReadOnly::new(dir.path());
        feed.hold(false);
        h.frames(3, vec![]);
    }
    let said = h.texts().join("\n");
    assert!(said.contains("Couldn't save presets"), "{said}");
}

#[test]
fn a_file_that_cannot_be_read_is_said_once() {
    let dir = tempfile::TempDir::new().unwrap();
    let state = tempfile::TempDir::new().unwrap();
    // A file where the folder should be.
    let blocked = dir.path().join("config");
    std::fs::write(&blocked, "").unwrap();
    let file = noido_settings::PresetsFile::at(&blocked);
    let feed = crate::presets::PresetsFeed::load(Some(file));
    let bytes = numbered_markdown(100);
    let (mut h, _) = typeset_harness(&bytes, &feed, PresetId::a4(), state.path());
    h.app.queued.push(Action::EditPresets);
    h.frames(4, vec![]);
    click_button(&mut h, "New");
    let said = h.texts().join("\n");
    assert!(said.contains("Can't use"), "{said}");
    assert!(!said.contains("Couldn't save"), "{said}");
    assert_eq!(feed.latest().1.all().count(), 3);
}

#[test]
fn the_page_fits_a_small_window() {
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, ..) = typesetting_page(dir.path(), mine(), Some(my_preset(12.0)));
    h.size = vec2(600.0, 300.0);
    h.frames(20, vec![]);
    let page = h
        .ctx
        .memory(|m| m.area_rect(crate::typesetting::id()).unwrap());
    let window = Rect::from_min_size(pos2(0.0, 0.0), h.size);
    assert!(window.contains_rect(page), "{page:?}");
}

#[test]
fn a_markdown_fixture_opens_and_searches() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = markdown_harness(&fixture_markdown(), dir.path());
    assert!(h.app.locations.reflows());
    search_for(&mut h, "strong");
    assert_eq!(h.app.search_state.hits.len(), 1);
}

#[test]
fn a_search_finds_words_split_at_a_hyphen_in_the_source() {
    // Words of every length before it, so that some line ends at the
    // hyphen; few enough to stay on one page, as a search is by page.
    let source: String = (0..50)
        .map(|i| format!("{} well-known ", "o".repeat(i % 13 + 1)))
        .collect();
    let dir = tempfile::TempDir::new().unwrap();
    let bytes = markdown_bytes(&source);
    // A line really ends at a source hyphen, and the next starts with
    // the rest of the word.
    let document = crate::document::AnyEngine::new()
        .open(bytes.clone())
        .unwrap();
    assert_eq!(document.page_count(), 1);
    let broken = noido_text::PageText::new(document.text(0).unwrap())
        .text()
        .contains("well-\nknown");
    assert!(broken, "no line ends in \"well-\" before \"known\"");
    let mut h = markdown_harness(&bytes, dir.path());
    search_for(&mut h, "well-known");
    assert_eq!(h.app.search_state.hits.len(), 50);
    search_for(&mut h, "wellknown");
    assert_eq!(h.app.search_state.hits.len(), 0);
}

#[test]
fn a_highlight_on_markdown_comes_back_on_the_same_characters() {
    let dir = tempfile::TempDir::new().unwrap();
    let bytes = fixture_markdown();
    let mut h = markdown_harness(&bytes, dir.path());
    // The glyphs of "heading" (the first page is the title) from the
    // engine itself.
    let document = crate::document::AnyEngine::new()
        .open(bytes.clone())
        .unwrap();
    let glyphs = document.text(0).unwrap();
    let all: String = glyphs.iter().map(|g| g.text.as_str()).collect();
    let word = "heading";
    let starts: Vec<usize> = glyphs
        .iter()
        .scan(0, |at, g| {
            let start = *at;
            *at += g.text.len();
            Some(start)
        })
        .collect();
    let at = all.find(word).unwrap();
    let first = starts.iter().position(|s| *s == at).unwrap();
    let last = starts
        .iter()
        .position(|s| *s == at + word.len() - 1)
        .unwrap();
    let (from, _) = glyphs[first].quad.bounds();
    let (_, to) = glyphs[last].quad.bounds();
    let y = (from.y + to.y) / 2.0;
    drag_text(
        &mut h,
        0,
        (from.x + 0.5, y),
        (to.x - 0.5, y),
        Modifiers::SHIFT,
    );
    h.frames(1, vec![]);
    let swatch = h.app.select.swatches[0].expect("the bar offers the colours");
    h.click(swatch.center());
    h.frames(1, vec![]);
    let made = h.app.annotations.items().to_vec();
    assert_eq!(made.len(), 1);

    let state = h.app.doc_state().unwrap();
    let store = Store::at(dir.path());
    store.save(&test_slot(dir.path()), &state).unwrap();
    store.flush();
    drop(h);
    let again = markdown_harness(&bytes, dir.path());
    let restored = again.app.annotations.items();
    assert_eq!(
        (restored[0].span().0, restored[0].span().1),
        (made[0].span().0, made[0].span().1)
    );
    assert!(!restored[0].orphaned);

    let map = document.locations();
    let selected = |highlight: &Annotation| {
        let text = noido_text::PageText::new(glyphs.clone());
        let range = highlight.on_page(0, text.char_count(), &map).unwrap();
        text.text()
            .chars()
            .skip(range.start)
            .take(range.len())
            .collect::<String>()
    };
    assert_eq!(selected(&made[0]), "heading");
    assert_eq!(selected(&restored[0]), "heading");
}
