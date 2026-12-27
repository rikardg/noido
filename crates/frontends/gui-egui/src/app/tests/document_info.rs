use super::*;

#[test]
fn comic_info_shows_where_in_its_series_the_comic_is() {
    let mut h = with_comic_info_source();
    h.press(egui::Key::I, Modifiers::COMMAND);
    h.until(|h| h.text_rect("CBZ comic archive").is_some());
    let mut above = h.text_rect("The Test Comic").expect("the title");
    for (key, value) in [
        ("Series", "Harbour Lights"),
        ("Volume", "2"),
        ("Number", "5 of 12"),
        ("Publisher", "Small Press"),
    ] {
        let k = h.text_rect(key).unwrap_or_else(|| panic!("no {key}"));
        let v = h.text_rect(value).unwrap_or_else(|| panic!("no {value}"));
        assert!(k.top() > above.top(), "{key} out of order");
        assert!((k.top() - v.top()).abs() < 1.0, "{value} not beside {key}");
        above = k;
    }
}

#[test]
fn comic_info_hides_pdf_rows() {
    let mut h = with_comic_info_source();
    h.press(egui::Key::I, Modifiers::COMMAND);
    h.until(|h| h.text_rect("CBZ comic archive").is_some());
    assert!(h.text_rect("2456 × 3375 px").is_some());
    for text in ["PDF version", "Tagged", "Outline", "Fonts"] {
        assert!(h.text_rect(text).is_none(), "{text:?} drawn");
    }
}

#[test]
fn ctrl_i_shows_document_info() {
    let mut h = with_info_source(b"Info Title");
    show_info(&mut h);
    for text in [
        "paper.pdf",
        "/docs",
        "10 bytes",
        "Info Title",
        "Åsa Olson",
        "2024-03-05 14:22 +01:00",
        "10",
        "216 × 279 mm (612 × 792 pt)",
        "1.7",
        "Minion Pro",
        "Regular, Italic",
        "Helvetica",
        "Regular (not embedded)",
    ] {
        assert!(h.text_rect(text).is_some(), "{text:?} not drawn");
    }
}

/// An engine whose properties thread panics as it opens the document.
struct PanickingProps;

impl PdfEngine for PanickingProps {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        panic!("the properties thread fell over");
    }
}

#[test]
fn document_info_says_so_when_the_properties_thread_dies() {
    let source = crate::info::Source {
        engine: Arc::new(PanickingProps),
        bytes: PdfBytes::from(b"%PDF".to_vec()),
        path: "/docs/paper.pdf".into(),
    };
    let mut h = Harness::build(|app| app.with_source(source));
    h.press(egui::Key::I, Modifiers::COMMAND);
    h.until(|h| h.text_rect("Couldn't read").is_some());
    assert!(h.text_rect("Reading…").is_none(), "still reading");
}

/// Like [`PropsEngine`], each open waiting for a go-ahead on `0`.
struct GatedProps(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);

impl PdfEngine for GatedProps {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        let _ = self.0.lock().unwrap().recv();
        Ok(Box::new(BookDocument))
    }
}

/// Properties like a typeset book's: long names, many styles.
struct BookDocument;

impl Document for BookDocument {
    fn page_count(&self) -> usize {
        BlankDocument.page_count()
    }
    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        BlankDocument.page_size(page)
    }
    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        rect: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        BlankDocument.render_tile(page, scale, rect)
    }
    fn properties(&self) -> noido_engine::Properties {
        let fonts = [
            "Intervogue-BlackOblq",
            "Intervogue-MedOblq",
            "Intervogue-BoldOblq",
            "Intervogue-Reg",
            "Intervogue-Black",
            "Intervogue-Med",
            "Intervogue-Bold",
            "MinionPro-SemiboldSubh",
            "MinionPro-Semibold",
            "MinionPro-SemiboldIt",
            "DeutscheZierschrift",
            "AlbertusMedium-Regular",
            "MrsEavesOT-BoldItalic",
        ];
        noido_engine::Properties {
            creator: Some("Adobe InDesign 17.1 (Windows)".into()),
            producer: Some("Adobe PDF Library 16.0.5".into()),
            version: Some("1.7".into()),
            fonts: fonts
                .iter()
                .map(|name| noido_engine::Font {
                    name: format!("ABCDEF+{name}"),
                    embedded: true,
                })
                .collect(),
            ..Default::default()
        }
    }
}

#[test]
fn info_stays_still_when_the_properties_arrive() {
    let (go, gate) = std::sync::mpsc::channel();
    let title = "A title long enough that it has to wrap onto a second line in the dialog";
    let source = crate::info::Source {
        engine: Arc::new(GatedProps(std::sync::Mutex::new(gate))),
        bytes: PdfBytes::from(title.as_bytes().to_vec()),
        path: "/docs/paper.pdf".into(),
    };
    let mut h = Harness::build(|app| app.with_source(source));
    for _ in 0..2 {
        h.press(egui::Key::I, Modifiers::COMMAND);
        h.frames(3, vec![]);
        go.send(()).unwrap();
        let seen = std::cell::RefCell::new(vec![]);
        let left = |h: &Harness| h.text_rect("Document info").unwrap().min.x;
        h.until(|h| {
            seen.borrow_mut().push(left(h));
            h.text_rect("Intervogue").is_some()
        });
        let mut seen = seen.into_inner();
        for _ in 0..10 {
            h.frames(1, vec![]);
            seen.push(left(&h));
        }
        assert!(seen.iter().all(|&x| x == seen[0]), "dialog moved: {seen:?}");
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
    }
}

#[test]
fn info_scroll_bar_runs_along_the_right_edge() {
    let (go, gate) = std::sync::mpsc::channel();
    go.send(()).unwrap();
    let source = crate::info::Source {
        engine: Arc::new(GatedProps(std::sync::Mutex::new(gate))),
        bytes: PdfBytes::default(),
        path: "/docs/paper.pdf".into(),
    };
    let mut h = Harness::build(|app| app.with_source(source));
    h.size = vec2(900.0, 500.0);
    h.press(egui::Key::I, Modifiers::COMMAND);
    // Without the properties, the page is short enough to need no bar.
    h.until(|h| h.app.info_page.as_ref().is_some_and(|page| page.is_read()));
    h.frames(3, vec![]);
    let modal = h
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("document-info")))
        .unwrap();
    h.frames(
        10,
        vec![Event::PointerMoved(pos2(
            modal.right() - 4.0,
            modal.center().y,
        ))],
    );
    fn rects(shape: &egui::Shape, out: &mut Vec<Rect>) {
        match shape {
            egui::Shape::Rect(r) => out.push(r.rect),
            egui::Shape::Vec(v) => v.iter().for_each(|s| rects(s, out)),
            _ => {}
        }
    }
    let mut out = vec![];
    h.shapes.iter().for_each(|c| rects(&c.shape, &mut out));
    // The scroll bar: narrow and tall, inside the page.
    out.retain(|r| r.width() < 20.0 && r.height() > 30.0 && modal.x_range().contains(r.center().x));
    assert!(!out.is_empty(), "no scroll bar");
    for bar in out {
        assert!(
            modal.right() - bar.right() <= 4.0,
            "bar ends at {}, the page at {}",
            bar.right(),
            modal.right()
        );
    }
}

#[test]
fn info_shows_the_folder_without_the_way_there() {
    let source = crate::info::Source {
        engine: Arc::new(PropsEngine),
        bytes: PdfBytes::from(b"Info Title".to_vec()),
        path: "/docs/scans/../papers/./paper.pdf".into(),
    };
    let mut h = Harness::build(|app| app.with_source(source));
    show_info(&mut h);
    assert!(h.text_rect("/docs/papers").is_some(), "folder not folded");
    assert!(
        h.text_rect("/docs/scans/../papers").is_none(),
        "the way there is shown"
    );
}

/// A harness whose document is `engine`'s pages, with a searcher on it,
/// so Document info can count.
fn info_with_text(engine: &TextEngine) -> Harness {
    let searcher = engine.clone();
    let source = crate::info::Source {
        engine: Arc::new(engine.clone()),
        bytes: PdfBytes::default(),
        path: "/docs/paper.pdf".into(),
    };
    Harness::build_with(Arc::new(engine.clone()), move |app| {
        // The thread shares the app's transforms, as the window's do.
        let transforms = app.transforms.clone();
        app.with_source(source).with_searcher(TextSearcher::start(
            Arc::new(searcher),
            PdfBytes::default(),
            transforms,
            Box::new(|| {}),
        ))
    })
}

#[test]
fn document_info_shows_the_statistics() {
    // Two pages: 3 + 2 words, 11 + 5 characters, 9 + 4 without spaces.
    let engine = TextEngine::new(&[&["the cat sat"], &["a dog"]]);
    let mut h = info_with_text(&engine);
    h.press(egui::Key::I, Modifiers::COMMAND);
    h.until(|h| h.text_rect("Words").is_some());
    h.until(|h| h.text_rect("Counting…").is_none());
    for text in [
        "Statistics",
        "Pages",
        "2",
        "Words",
        "5",
        "Characters",
        "16",
        "Characters (no spaces)",
        "13",
    ] {
        assert!(h.text_rect(text).is_some(), "{text:?} not drawn");
    }
}

#[test]
fn info_headings_are_spaced_alike() {
    let engine = TextEngine::new(&[&["the cat sat"]]);
    let mut h = info_with_text(&engine);
    h.press(egui::Key::I, Modifiers::COMMAND);
    h.until(|h| h.text_rect("Words").is_some());
    h.frames(3, vec![]);
    fn rects(shape: &egui::Shape, out: &mut Vec<Rect>) {
        match shape {
            egui::Shape::Text(t) => out.push(Rect::from_min_size(t.pos, t.galley.size())),
            egui::Shape::Vec(v) => v.iter().for_each(|s| rects(s, out)),
            _ => {}
        }
    }
    let mut texts = vec![];
    h.shapes.iter().for_each(|c| rects(&c.shape, &mut texts));
    // From the heading to the first row under it: the nearest text
    // below that starts at the heading's left edge. Rows are found by
    // place, not by name: a "Pages" tab elsewhere would match too.
    let gap = |heading: &str| {
        let heading = h.text_rect(heading).unwrap();
        let row = texts
            .iter()
            .filter(|r| r.left() == heading.left() && r.top() > heading.bottom())
            .map(|r| r.top())
            .fold(f32::INFINITY, f32::min);
        row - heading.bottom()
    };
    assert_eq!(gap("File"), gap("Statistics"));
}

#[test]
fn document_info_counts_until_the_pages_are_read() {
    let engine = TextEngine::new(&[&["the cat sat"]]).gated();
    let mut h = info_with_text(&engine);
    h.press(egui::Key::I, Modifiers::COMMAND);
    h.frames(10, vec![]);
    assert!(h.text_rect("Counting…").is_some(), "no placeholder");
    engine.open_gate();
    h.until(|h| h.text_rect("3").is_some());
    assert!(h.text_rect("Counting…").is_none(), "still counting");
}

#[test]
fn nothing_is_counted_until_the_page_asks() {
    // The visible pages' text is read on open, for picking; what must
    // wait for Document info is the counting.
    let engine = TextEngine::new(&[&["the cat sat"], &["a dog"]]);
    let mut h = info_with_text(&engine);
    h.frames(20, vec![]);
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(h.app.search_state.counts().is_none(), "counted unasked");
    h.press(egui::Key::I, Modifiers::COMMAND);
    h.until(|h| h.app.search_state.counts().is_some_and(|c| c.done()));
    assert!(engine.calls() >= 2, "not every page was read");
}

#[test]
fn format_no_longer_lists_the_pages() {
    let engine = TextEngine::new(&[&["the cat sat"], &["a dog"]]);
    let mut h = info_with_text(&engine);
    h.press(egui::Key::I, Modifiers::COMMAND);
    h.until(|h| h.text_rect("Words").is_some());
    let pages = h.texts().iter().filter(|t| *t == "Pages").count();
    assert_eq!(pages, 1, "Pages drawn {pages} times");
}

#[test]
fn document_info_counts_the_new_version_after_a_reload() {
    let engine = TextEngine::new(&[&["x"]]);
    let mut h = info_with_text(&engine);
    h.press(egui::Key::I, Modifiers::COMMAND);
    h.until(|h| h.text_rect("Words").is_some());
    h.until(|h| h.text_rect("Counting…").is_none());
    // "alpha beta gamma delta": 4 words, 22 characters.
    h.reload(
        Arc::new(TextEngine::new(&[&["alpha beta gamma delta"]])),
        recompiled_key(),
    );
    h.until(|h| h.text_rect("22").is_some());
    assert!(h.text_rect("4").is_some(), "the new words");
}

#[test]
fn rows_without_values_are_left_out() {
    let mut h = with_info_source(b"Info Title");
    show_info(&mut h);
    for text in [
        "Series",
        "Volume",
        "Number",
        "Publisher",
        "Subject",
        "Keywords",
        "Modified",
        "Outline",
    ] {
        assert!(h.text_rect(text).is_none(), "{text:?} drawn");
    }
}

/// The settings file the document in `h` is kept in.
fn settings_file(dir: &std::path::Path) -> String {
    Store::at(dir)
        .state_path(&test_slot(dir))
        .display()
        .to_string()
}

#[test]
fn info_shows_where_the_settings_are_kept() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = info_with_settings(dir.path(), Arc::default());
    show_info(&mut h);
    assert!(h.text_rect("Settings").is_some(), "no settings row");
    let path = settings_file(dir.path());
    assert!(h.text_rect(&path).is_some(), "{path:?} not drawn");
}

#[test]
fn the_settings_buttons_end_where_the_page_does() {
    let dir = tempfile::TempDir::new().unwrap();
    // Long enough that the path fills the row and wraps where no break
    // is wanted.
    let folder_dir = dir.path().join("a".repeat(40));
    let mut h = info_with_settings(&folder_dir, Arc::default());
    // Short enough that the page scrolls, so its bar takes its room.
    h.size = vec2(900.0, 500.0);
    show_info(&mut h);
    h.frames(3, vec![]);
    // The page's columns end where its text does.
    let edge = h.text_rect("Document info").unwrap().left() + crate::info::WIDTH;
    let copy = h.widget_rect(egui::Id::unique(crate::info::COPY_BUTTON));
    let folder = h.widget_rect(egui::Id::unique(crate::info::FOLDER_BUTTON));
    assert!(copy.right() < folder.left(), "{copy:?} and {folder:?}");
    assert!(
        folder.right() <= edge + 0.5,
        "the folder button ends at {}, the page at {edge}",
        folder.right()
    );
    let path = h.text_rect(&settings_file(&folder_dir)).expect("no path");
    assert!(
        path.right() <= copy.left(),
        "the path runs under the buttons: {path:?} and {copy:?}"
    );
}

#[test]
fn the_settings_path_copies() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = info_with_settings(dir.path(), Arc::default());
    show_info(&mut h);
    h.click_id(egui::Id::unique(crate::info::COPY_BUTTON));
    h.frames(1, vec![]);
    assert_eq!(h.copied.last(), Some(&settings_file(dir.path())));
}

#[test]
fn the_settings_folder_opens() {
    let dir = tempfile::TempDir::new().unwrap();
    let opened = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut h = info_with_settings(dir.path(), opened.clone());
    show_info(&mut h);
    h.click_id(egui::Id::unique(crate::info::FOLDER_BUTTON));
    h.frames(1, vec![]);
    let file = Store::at(dir.path()).state_path(&test_slot(dir.path()));
    assert_eq!(*opened.lock().unwrap(), vec![file]);
}

/// Finding the file lists a directory, which is not for every frame.
#[test]
fn the_settings_file_is_not_looked_up_while_the_page_stays_open() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = info_with_settings(dir.path(), Arc::default());
    show_info(&mut h);
    let shown = settings_file(dir.path());
    name_settings_otherwise(dir.path());
    assert_ne!(settings_file(dir.path()), shown);
    h.frames(3, vec![]);
    assert!(h.text_rect(&shown).is_some(), "looked up again");
}

/// As a second window does, for a copy of the document with another name.
fn name_settings_otherwise(dir: &std::path::Path) {
    let name = test_key().file_name();
    let renamed = format!("renamed-{}", name.rsplit('-').next().unwrap());
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("docs").join(renamed), "").unwrap();
}

#[test]
fn the_settings_buttons_go_by_the_name_the_file_has_now() {
    for button in [crate::info::COPY_BUTTON, crate::info::FOLDER_BUTTON] {
        let dir = tempfile::TempDir::new().unwrap();
        let opened = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut h = info_with_settings(dir.path(), opened.clone());
        show_info(&mut h);
        name_settings_otherwise(dir.path());
        h.click_id(egui::Id::unique(button));
        h.frames(1, vec![]);
        let file = settings_file(dir.path());
        if button == crate::info::COPY_BUTTON {
            assert_eq!(h.copied.last(), Some(&file));
        } else {
            assert_eq!(*opened.lock().unwrap(), [std::path::PathBuf::from(&file)]);
        }
        h.frames(1, vec![]);
        assert!(h.text_rect(&file).is_some(), "the old name is still drawn");
    }
}

#[test]
fn the_settings_row_follows_the_document_to_its_new_hash() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = info_with_settings(dir.path(), Arc::default());
    show_info(&mut h);
    assert!(h.text_rect(&settings_file(dir.path())).is_some());
    // An in-place edit refiles the state under the document's new hash.
    let key = DocKey::new(b"new version", std::path::Path::new("/test.pdf"));
    h.reload(Arc::new(PropsEngine), key.clone());
    let moved = Store::at(dir.path())
        .state_path(&Store::at(dir.path()).load(key).0)
        .display()
        .to_string();
    h.until(|h| h.text_rect(&moved).is_some());
    assert!(h.text_rect(&moved).is_some(), "the old name stays");
    assert!(
        h.text_rect(&settings_file(dir.path())).is_none(),
        "the old name is still drawn"
    );
}

/// The info page shows the pages the layout has now, not a copy taken
/// when it opened: a version with other pages reaches its rows, and so
/// does a page turned under the open dialog.
#[test]
fn the_info_page_shows_the_pages_the_layout_has_now() {
    let mut h = with_info_source(b"Info Title");
    show_info(&mut h);
    assert!(
        h.text_rect("216 × 279 mm (612 × 792 pt)").is_some(),
        "the page size is not the document's"
    );
    let a4 = Size {
        width: 595.0,
        height: 842.0,
    };
    h.reload(Arc::new(SizedEngine(1000, a4)), test_key());
    assert!(h.app.info_page.is_some(), "the info page closed on reload");
    h.until(|h| h.text_rect("1 000").is_some());
    assert!(h.text_rect("1 000").is_some(), "the page count is stale");
    assert!(
        h.text_rect("210 × 297 mm (595 × 842 pt)").is_some(),
        "the page size is stale"
    );
    // A view action reaches the document under the open dialog — the
    // menu and the title bar still work — and turning one page makes
    // the sizes differ. The row follows the layout, not a copy of it
    // taken when the page opened.
    h.app.pending_rotations.push((1, noido_core::Rotation::R90));
    h.frames(2, vec![]);
    assert!(
        h.text_rect("mixed").is_some(),
        "the page size is a snapshot"
    );
}

#[test]
fn info_leaves_out_the_settings_row_without_a_store() {
    let mut h = with_info_source(b"Info Title");
    show_info(&mut h);
    assert!(h.text_rect("Settings").is_none(), "a settings row is drawn");
    assert!(
        h.ctx
            .read_response(egui::Id::unique(crate::info::COPY_BUTTON))
            .is_none(),
        "a copy button is drawn"
    );
}

#[test]
fn menu_entry_shows_document_info() {
    let mut h = with_info_source(b"Info Title");
    let entry = noido_core::menu()
        .into_iter()
        .flatten()
        .find(|entry| entry.label == "Document info…")
        .unwrap();
    let ctx = h.ctx.clone();
    h.app.apply(&ctx, None, entry.action);
    h.until(|h| h.text_rect("Info Title").is_some());
    assert!(h.text_rect("Info Title").is_some());
}

#[test]
fn escape_closes_document_info_only() {
    let mut h = with_info_source(b"Info Title");
    h.press(egui::Key::F9, Modifiers::NONE);
    show_info(&mut h);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.info_page.is_none());
    assert!(h.app.sidebar.open);
}

#[test]
fn view_keys_do_nothing_while_info_is_shown() {
    let mut h = with_info_source(b"Info Title");
    show_info(&mut h);
    let before = (h.app.view.offset(), h.app.view.scale(), h.app.view.mode());
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.press(egui::Key::D, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(
        (h.app.view.offset(), h.app.view.scale(), h.app.view.mode()),
        before
    );
}

#[test]
fn info_shown_during_a_reload_reads_the_new_version() {
    let mut h = with_info_source(b"Info Title");
    show_info(&mut h);
    let engine = h.app.source_engine().unwrap();
    h.reload(engine, recompiled_key());
    h.until(|h| h.text_rect("new version").is_some());
    assert!(h.text_rect("new version").is_some());
    assert!(h.text_rect("Info Title").is_none());
}

#[test]
fn ctrl_i_without_a_source_does_nothing() {
    let mut h = Harness::new();
    h.press(egui::Key::I, Modifiers::COMMAND);
    h.frames(2, vec![]);
    assert!(h.app.info_page.is_none());
}
