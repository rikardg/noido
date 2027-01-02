use super::*;

// ---- Anchoring highlights ----

#[test]
fn made_highlight_gains_a_quote() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    assert_eq!(quotes(&h), vec![Some("the cat".to_owned())]);
}

#[test]
fn reload_moves_a_highlight_with_its_text() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    let moved = TextEngine::new(&[&["so the cat sat", "on the mat"], &["a dog"], &["one more"]]);
    h.reload(Arc::new(moved), recompiled_key());
    h.until(|h| h.app.session.annotations().items()[0].span().0.char == 3);
    let item = &h.app.session.annotations().items()[0];
    assert_eq!((item.span().0.char, item.span().1.char), (3, 10));
    assert!(!item.orphaned);
}

#[test]
fn a_highlight_made_during_a_reload_gets_its_quote() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    let moved =
        TextEngine::new(&[&["so the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated();
    h.reload(Arc::new(moved.clone()), recompiled_key());
    h.app.session.annotations_mut().add(Annotation::new(
        Caret { page: 1, char: 0 },
        Caret { page: 1, char: 5 },
        HighlightColour::Yellow,
    ));
    h.app.session.look_again(false);
    assert_eq!(h.app.session.annotations().items().len(), 2);
    moved.open_gate();
    h.until(|h| {
        let items = h.app.session.annotations().items();
        items[0].span().0.char == 3 && items[1].quote.is_some()
    });
    let items = h.app.session.annotations().items();
    assert_eq!(items[0].span().0.char, 3);
    assert!(items[1].quote.is_some(), "no quote: {:?}", quotes(&h));
}

#[test]
fn reload_orphans_a_highlight_whose_text_went() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    let gone = TextEngine::new(&[&["a dog sat", "on the mat"], &["a dog"], &["one more"]]);
    h.reload(Arc::new(gone), recompiled_key());
    h.until(|h| h.app.session.annotations().items()[0].orphaned);
    assert!(h.app.session.annotations().items()[0].orphaned);
    h.frames(2, vec![]);
    let dark = h.ctx.global_style().visuals.dark_mode;
    let fill = select::highlight_fill(HighlightColour::Yellow, dark);
    assert!(filled_with(&h, fill).is_empty(), "still drawn");
    assert_eq!(h.app.session.whole_state().unwrap().annotations.len(), 1);
}

#[test]
fn reload_with_fewer_pages_keeps_drawing() {
    let (mut h, _) = selecting();
    h.app.session.annotations_mut().add(Annotation::new(
        Caret { page: 2, char: 0 },
        Caret { page: 2, char: 3 },
        HighlightColour::Yellow,
    ));
    h.app.session.look_again(false);
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    let shorter = TextEngine::new(&[&["the cat sat", "on the mat"]]);
    h.reload(Arc::new(shorter), recompiled_key());
    h.until(|h| {
        let item = &h.app.session.annotations().items()[0];
        item.orphaned || item.span().0.part == 0
    });
    let item = &h.app.session.annotations().items()[0];
    assert!(item.orphaned || item.span().0.part == 0, "{item:?}");
}

#[test]
fn change_during_anchoring_is_kept() {
    let engine =
        TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated();
    engine.open_gate();
    let mut h = searching(&engine);
    h.until(|h| {
        matches!(
            h.app.session.texts().get(0),
            noido_core::PageTextState::Known(_)
        )
    });
    // The text thread forgets the page, and reads it again behind the gate.
    h.app.session.forget_on_thread(0);
    engine.close_gate();
    highlight_the_cat(&mut h);
    // A second highlight, on the line below, while the first waits.
    h.app.select.clear();
    drag_text(&mut h, 0, (73.0, 115.0), (100.0, 115.0), Modifiers::SHIFT);
    h.frames(1, vec![]);
    let index = HighlightColour::ALL.len() - 1;
    let swatch = h.app.select.swatches[index].expect("the bar offers the colours");
    h.click(swatch.center());
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items().len(), 2);
    engine.open_gate();
    h.until(|h| {
        h.app
            .session
            .annotations()
            .items()
            .iter()
            .all(|i| i.quote.is_some())
    });
    assert!(quotes(&h).iter().all(Option::is_some), "{:?}", quotes(&h));
    assert_eq!(h.app.session.annotations().items().len(), 2);
}

/// Makes a second highlight on "on the" with the last swatch.
fn highlight_on_the(h: &mut Harness) {
    h.app.select.clear();
    drag_text(h, 0, (73.0, 115.0), (100.0, 115.0), Modifiers::SHIFT);
    h.frames(1, vec![]);
    let index = HighlightColour::ALL.len() - 1;
    let swatch = h.app.select.swatches[index].expect("the bar offers the colours");
    h.click(swatch.center());
    h.frames(1, vec![]);
}

#[test]
fn a_colour_changed_during_anchoring_is_kept() {
    let (mut h, engine) = selecting_gated();
    highlight_the_cat(&mut h);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    let swatch = h.app.select.swatches[1].expect("the bar offers the colours");
    h.click(swatch.center());
    h.frames(1, vec![]);
    assert_eq!(
        h.app.session.annotations().items()[0].colour,
        Some(HighlightColour::ALL[1])
    );
    engine.open_gate();
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    assert!(
        h.app.session.annotations().items()[0].quote.is_some(),
        "no quote"
    );
    assert_eq!(
        h.app.session.annotations().items()[0].colour,
        Some(HighlightColour::ALL[1])
    );
}

#[test]
fn a_removal_during_anchoring_is_kept() {
    let (mut h, engine) = selecting_gated();
    highlight_the_cat(&mut h);
    highlight_on_the(&mut h);
    assert_eq!(h.app.session.annotations().items().len(), 2);
    let delete = h.app.select.delete_rect.expect("the bar offers delete");
    h.click(delete.center());
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items().len(), 1);
    engine.open_gate();
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    assert_eq!(h.app.session.annotations().items().len(), 1);
    assert_eq!(quotes(&h), vec![Some("the cat".to_owned())]);
}

#[test]
fn a_relocation_drops_editing() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    let moved =
        TextEngine::new(&[&["so the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated();
    h.reload(Arc::new(moved.clone()), recompiled_key());
    let (start, end) = {
        let item = &h.app.session.annotations().items()[0];
        (item.span().0, item.span().1)
    };
    h.app.select.editing = Some(h.id(0));
    h.app.select.selection = Some(noido_core::Selection {
        anchor: noido_core::Spot::At(start.into()),
        focus: noido_core::Spot::At(end.into()),
    });
    moved.open_gate();
    h.until(|h| h.app.session.annotations().items()[0].span().0.char == 3);
    assert_eq!(h.app.session.annotations().items()[0].span().0.char, 3);
    assert_eq!(h.app.select.editing, None);
    assert_eq!(h.app.select.selection, None);
}

/// A harness for a document opened with `highlight` saved, its file
/// `edited` since or not.
fn opened_with(
    engine: TextEngine,
    highlight: Annotation,
    edited: bool,
) -> (Harness, tempfile::TempDir) {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let saved_as = if edited {
        DocKey::new(b"the old version", std::path::Path::new("/test.pdf"))
    } else {
        test_key()
    };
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
        sidebar: SidebarState::default(),
        history: History::default(),
        annotations: vec![highlight],
        pins: Pins::default(),
        pagelet: None,
        anchor: None,
        transforms: noido_core::PageTransforms::default(),
    };
    let first = store.load(saved_as).0;
    store.save(&first, &state).unwrap();
    let (slot, restored) = store.load(test_key());
    assert_eq!(slot.edited(), edited);
    let searcher = engine.clone();
    let path = dir.path().to_owned();
    let h = Harness::build_with(Arc::new(engine), move |app| {
        app.with_text(
            Arc::new(searcher),
            PdfBytes::default(),
            noido_render::Transforms::default(),
        )
        .with_persistence(Store::at(&path), slot, restored)
    });
    (h, dir)
}

// Quotes in text that reflows.

/// What "number400 says" of `numbered_markdown` gets, from the paragraph
/// before it too.
fn quote_of_400() -> Option<noido_core::Quote> {
    Some(noido_core::Quote {
        prefix: "t nothing much at all. Sentence ".into(),
        exact: "number400 says".into(),
        suffix: " a little about nothing much at ".into(),
    })
}

#[test]
fn a_highlight_in_text_that_reflows_gets_a_quote() {
    let bytes = numbered_markdown(500);
    for preset in [PresetId::pocketbook(), PresetId::a4()] {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut h, _) = typeset_harness(&bytes, &feed(), preset, dir.path());
        // Its page isn't in view, so its text isn't at hand.
        h.app
            .session
            .annotations_mut()
            .add(highlight_on(&bytes, "number400 says"));
        h.app.session.look_again(false);
        h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
        assert_eq!(h.app.session.annotations().items()[0].quote, quote_of_400());
    }
}

#[test]
fn a_highlight_on_pages_at_hand_has_its_quote_at_once() {
    let bytes = numbered_markdown(100);
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = markdown_harness(&bytes, dir.path());
    h.app
        .session
        .annotations_mut()
        .add(highlight_on(&bytes, "number2 says"));
    h.app.session.look_again(false);
    assert_eq!(quotes(&h), [Some("number2 says".into())]);
    assert!(!h.app.session.is_looking());
}

#[test]
fn a_quote_asked_for_before_the_pages_changed_still_comes() {
    let bytes = numbered_markdown(500);
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, _) = typeset_harness(&bytes, &feed(), PresetId::pocketbook(), dir.path());
    // As if the answer from the old pages' thread was still to come.
    h.app
        .session
        .annotations_mut()
        .add(highlight_on(&bytes, "number400 says"));
    h.app.choose_preset(PresetId::a4());
    h.until(is_a4);
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    assert_eq!(h.app.session.annotations().items()[0].quote, quote_of_400());
}

/// The state saved in `dir` for `bytes` as they are, with a highlight
/// from before quotes were kept.
fn save_without_quote(dir: &std::path::Path, bytes: &PdfBytes) {
    let h = markdown_harness(bytes, dir);
    let mut state = h.app.doc_state().unwrap();
    state.annotations = vec![highlight_on(bytes, "number400 says")];
    let store = Store::at(dir);
    store.save(&test_slot(dir), &state).unwrap();
    store.flush();
}

#[test]
fn a_saved_highlight_in_text_that_reflows_gets_a_quote_once() {
    let bytes = numbered_markdown(500);
    let dir = tempfile::TempDir::new().unwrap();
    save_without_quote(dir.path(), &bytes);
    let mut h = markdown_harness(&bytes, dir.path());
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    assert_eq!(h.app.session.annotations().items()[0].quote, quote_of_400());
    h.app.save_now();
    h.app.flush_saves();
    drop(h);
    // From now on there is nothing to ask for, nor to save.
    let h = markdown_harness(&bytes, dir.path());
    assert_eq!(h.app.session.annotations().items()[0].quote, quote_of_400());
    assert!(!h.app.session.is_looking());
    assert!(h.app.session.is_saved());
}

#[test]
fn a_highlight_in_text_that_was_edited_takes_no_quote() {
    let bytes = numbered_markdown(500);
    let edited = markdown_bytes(&format!(
        "New. {}",
        std::str::from_utf8(bytes.as_ref()).unwrap()
    ));
    let made = highlight_on(&bytes, "number400 says");
    // While noido was closed.
    let dir = tempfile::TempDir::new().unwrap();
    save_without_quote(dir.path(), &bytes);
    let store = Store::at(dir.path());
    let (_, restored) = store.load(recompiled_key());
    assert!(restored.unwrap().annotations[0].old_place);
    store.flush();
    let mut h = markdown_harness_for(&edited, dir.path(), recompiled_key());
    h.app.session.look_again(true);
    h.app.session.fill_quotes();
    assert!(!h.app.session.is_looking());
    let old = &h.app.session.annotations().items()[0];
    assert_eq!((old.span(), &old.quote), (made.span(), &None));
    assert!(!old.orphaned);
    // One made in the text as it is now gets one.
    h.app
        .session
        .annotations_mut()
        .add(highlight_on(&edited, "number400 says"));
    h.app.session.look_again(false);
    h.until(|h| h.app.session.annotations().items()[1].quote.is_some());
    assert_eq!(h.app.session.annotations().items()[1].quote, quote_of_400());
    assert_eq!(h.app.session.annotations().items()[0].quote, None);
}

/// An older noido named the file anew when the text was edited, and left
/// no word of it: its highlights can be over other text by now.
#[test]
fn a_highlight_that_an_older_noido_left_takes_no_quote() {
    let bytes = numbered_markdown(500);
    let dir = tempfile::TempDir::new().unwrap();
    save_without_quote(dir.path(), &bytes);
    let docs = dir.path().join("docs");
    let file = docs.join(test_key().file_name());
    let text = fs::read_to_string(&file).unwrap();
    let bare: Vec<&str> = text
        .lines()
        .filter(|line| !line.starts_with("anchored_in"))
        .collect();
    fs::remove_file(&file).unwrap();
    let old = docs.join(format!("{}.toml", test_key().hex()));
    fs::write(&old, bare.join("\n")).unwrap();
    // The first opening saves nothing, the second does.
    for opening in 1..=3 {
        let mut h = markdown_harness(&bytes, dir.path());
        h.app.session.fill_quotes();
        if opening == 3 {
            // The second opening's highlight has a quote, which is looked for.
            h.until(|h| !h.app.session.is_looking());
        }
        assert!(!h.app.session.is_looking(), "{opening}");
        assert_eq!(quotes(&h)[0], None, "{opening}");
        assert!(
            h.app.session.annotations().items()[0].old_place,
            "{opening}"
        );
        if opening == 2 {
            // One made in the text as it is now gets one.
            h.app
                .session
                .annotations_mut()
                .add(highlight_on(&bytes, "number410 says"));
            h.app.session.look_again(false);
            h.until(|h| h.app.session.annotations().items()[1].quote.is_some());
            h.app.save_now();
            h.app.flush_saves();
        }
        if opening == 3 {
            assert_eq!(quotes(&h)[1], Some("number410 says".into()));
        }
        h.app.session.stop_saving();
    }
}

// Text that reflows and was edited: highlights are where their words are
// now, and hidden while those are nowhere.

/// How many areas of highlights the last frame drew.
fn highlights_drawn(h: &Harness) -> usize {
    let dark = h.ctx.global_style().visuals.dark_mode;
    filled_with(h, select::highlight_fill(HighlightColour::Yellow, dark)).len()
}

/// The words that each highlight that is shown is on in `source`, in ASCII.
fn shown_on<'a>(h: &Harness, source: &'a str) -> Vec<&'a str> {
    let items = h.app.session.annotations().items().iter();
    let shown = items.filter(|a| !a.orphaned).map(|a| a.span());
    shown
        .map(|(from, to)| &source[from.char..to.char])
        .collect()
}

#[test]
fn a_highlight_is_on_its_words_and_hidden_while_they_are_gone() {
    let bytes = markdown_bytes(PARAGRAPHS);
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = quoted_in(&bytes, &["lazy dog"], dir.path());
    h.until(|h| highlights_drawn(h) == 1);
    let made = h.app.session.annotations().items().to_vec();
    for edited in [
        format!("Added. {PARAGRAPHS}"),
        format!("# Added\n\nAnd more.\n\n{PARAGRAPHS}"),
        PARAGRAPHS.replace("A fox", "A brown fox"),
    ] {
        edit(&mut h, &edited);
        h.until(|h| highlights_drawn(h) == 1);
        assert_eq!(shown_on(&h, &edited), ["lazy dog"]);
        assert!(!edited_on_disk(&mut h, &dir), "to be looked for again");
    }
    let last = h.app.session.annotations().items().to_vec();
    for edited in [
        PARAGRAPHS.replace("lazy", "idle"),
        "The first line.\n".to_owned(),
    ] {
        edit(&mut h, &edited);
        h.until(|h| highlights_drawn(h) == 0);
        assert_eq!(hidden(&h), [true], "{edited}");
        let kept = &h.app.session.annotations().items()[0];
        assert_eq!((kept.target, &kept.quote), (last[0].target, &last[0].quote));
        assert!(!edited_on_disk(&mut h, &dir), "to be looked for again");
    }
    edit(&mut h, PARAGRAPHS);
    h.until(|h| highlights_drawn(h) == 1);
    assert_eq!(h.app.session.annotations().items(), made);
}

#[test]
fn a_highlight_beside_an_edit_stays_and_renews_its_quote() {
    let bytes = markdown_bytes(PARAGRAPHS);
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = quoted_in(&bytes, &["lazy dog"], dir.path());
    // First after it, then before it: together both sides are other.
    let after = PARAGRAPHS.replace("today. The", "at noon. One");
    let after = after.replace("dog today", "dog at noon, they say");
    edit(&mut h, &after);
    assert_eq!(hidden(&h), [false]);
    let quote = h.app.session.annotations().items()[0]
        .quote
        .clone()
        .unwrap();
    assert_eq!(quote.suffix, " at noon, they say. The last wor");
    edit(&mut h, &after.replace("jumps over", "stood near"));
    assert_eq!(hidden(&h), [false]);
}

#[test]
fn text_after_a_highlight_to_a_paragraphs_end_leaves_it_there() {
    let bytes = markdown_bytes(PARAGRAPHS);
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = markdown_harness(&bytes, dir.path());
    h.until(|h| {
        matches!(
            h.app.session.texts().get(0),
            noido_core::PageTextState::Known(_)
        )
    });
    let noido_core::PageTextState::Known(text) = h.app.session.texts().get(0) else {
        unreachable!()
    };
    let text = text.text();
    let words = "over the lazy dog today.";
    let start = text[..text.find(words).unwrap()].chars().count();
    let at = |char| Spot::At(Caret { page: 0, char });
    let select = |h: &mut Harness, end: usize| {
        h.app.select.selection = Some(noido_core::Selection {
            anchor: at(start),
            focus: at(end),
        });
    };
    // Made to the words' end, and resized to where the next line starts.
    let end = start + words.len();
    select(&mut h, end);
    assert_eq!(
        h.app.highlight_selection(HighlightColour::Yellow),
        Some(h.id(0))
    );
    select(&mut h, end - 7);
    assert_eq!(
        h.app.highlight_selection(HighlightColour::Yellow),
        Some(h.id(1))
    );
    let next = Caret {
        page: 0,
        char: end + 1,
    };
    let from = Caret {
        page: 0,
        char: start,
    };
    let app = &mut h.app;
    let second = app.session.annotations().ids()[1];
    assert!(app.session.resize(second, from, next));
    h.until(|h| {
        quotes(h)
            .iter()
            .all(|quote| quote.as_deref() == Some(words))
    });
    for (from, to) in [
        ("today.", "today. It was fun."),
        ("today.", "today.)"),
        ("today.\n\nThe", "today.\nThe"),
    ] {
        edit(&mut h, &PARAGRAPHS.replace(from, to));
        assert_eq!(hidden(&h), [false, false], "{to:?}");
        edit(&mut h, PARAGRAPHS);
    }
}

#[test]
fn each_highlight_goes_with_its_own_words() {
    let bytes = markdown_bytes(PARAGRAPHS);
    let dir = tempfile::TempDir::new().unwrap();
    let words = ["last words", "first line", "lazy dog"];
    let mut h = quoted_in(&bytes, &words, dir.path());
    let edited = PARAGRAPHS.replace("today", "this very day");
    edit(&mut h, &edited);
    assert_eq!(shown_on(&h, &edited), words);
    let edited = edited.replace("first line", "first row") + "The end.\n";
    edit(&mut h, &edited);
    assert_eq!(shown_on(&h, &edited), ["last words", "lazy dog"]);
    assert_eq!(hidden(&h), [false, true, false]);
}

#[test]
fn a_note_goes_with_its_words_and_is_hidden_while_they_are_gone() {
    let bytes = markdown_bytes(PARAGRAPHS);
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = quoted_in(&bytes, &["lazy dog"], dir.path());
    let id = h.app.session.annotations().ids()[0];
    h.app
        .session
        .annotations_mut()
        .set_note(id, Some(noido_core::Note::new("on the dog")));
    // One in a paragraph, and one right before one.
    for words in ["words are", "The last"] {
        let char = PARAGRAPHS.find(words).unwrap();
        let at = noido_engine::Location { part: 0, char };
        let spot = Annotation::spot(at, noido_core::Note::new("at a spot"));
        h.app.session.annotations_mut().add(spot);
    }
    h.app.session.look_again(false);
    h.until(|h| {
        h.app
            .session
            .annotations()
            .items()
            .iter()
            .all(|a| a.quote.is_some())
    });
    h.until(|h| h.app.note_icons.len() == 3);
    let edited = format!("Added.\n\n{PARAGRAPHS}");
    edit(&mut h, &edited);
    h.until(|h| h.app.note_icons.len() == 3);
    let starts = |h: &Harness, source: &str| -> Vec<String> {
        let items = h.app.session.annotations().items().iter();
        items
            .map(|a| source[a.span().0.char..].chars().take(8).collect())
            .collect()
    };
    assert_eq!(starts(&h, &edited), ["lazy dog", "words ar", "The last"]);
    edit(&mut h, "Nothing of it is there.\n");
    h.until(|h| h.app.note_icons.is_empty());
    assert_eq!(hidden(&h), [true, true, true]);
    edit(&mut h, PARAGRAPHS);
    h.until(|h| h.app.note_icons.len() == 3);
    assert_eq!(starts(&h, PARAGRAPHS), ["lazy dog", "words ar", "The last"]);
    let texts = h.app.session.annotations().items().iter();
    let texts: Vec<_> = texts
        .map(|a| a.note.as_ref().unwrap().text.as_str())
        .collect();
    assert_eq!(texts, ["on the dog", "at a spot", "at a spot"]);
}

/// Opens what is saved in `dir` for the file, which has the text
/// `source` now, and waits for the check if there is one.
fn open_edited(source: &str, dir: &std::path::Path) -> Harness {
    let bytes = markdown_bytes(source);
    let mut h = markdown_harness_for(&bytes, dir, markdown_key(&bytes));
    h.until(|h| !h.app.session.is_looking());
    h
}

#[test]
fn a_file_edited_between_two_runs_is_searched_once() {
    let bytes = markdown_bytes(PARAGRAPHS);
    let dir = tempfile::TempDir::new().unwrap();
    close(quoted_in(&bytes, &["lazy dog", "first line"], dir.path()));
    let moved = PARAGRAPHS.replace("A fox", "A brown fox");
    let gone = moved.replace("lazy", "idle");
    for (source, shown) in [
        (&*moved, &["lazy dog", "first line"][..]),
        (&gone, &["first line"]),
        (&moved, &["lazy dog", "first line"]),
    ] {
        for opening in 1..=3 {
            let bytes = markdown_bytes(source);
            let slot = Store::at(dir.path()).load(markdown_key(&bytes)).0;
            assert_eq!(slot.edited(), opening == 1, "{opening}");
            let mut h = markdown_harness_for(&bytes, dir.path(), markdown_key(&bytes));
            answered(&mut h);
            assert_eq!(shown_on(&h, source), shown, "{opening}");
            if opening > 1 {
                assert!(h.app.session.is_saved(), "saved again");
            }
            close(h);
        }
    }
}

/// A document of 40 pages that reflows, `words` on page 30 of it.
fn flowing_with(words: &str) -> TextEngine {
    let mut pages: Vec<&[&str]> = vec![&["a dog sat", "by the door"]; 40];
    let page = [words, "and that was all"];
    pages[30] = &page;
    TextEngine::new(&pages).flowing(&[])
}

/// Its place as an older noido left it, which hid what had moved.
fn hidden_cat() -> Annotation {
    let quote = Some(noido_core::Quote {
        exact: "the cat".into(),
        prefix: "there was nothing to see, and so ".into(),
        suffix: " sat down for good".into(),
    });
    Annotation {
        quote,
        orphaned: true,
        ..the_cat()
    }
}

#[test]
fn what_an_older_noido_has_hidden_is_found_at_the_first_opening() {
    let engine = flowing_with("so the cat sat down for good");
    let (mut h, dir) = opened_after_a_lost_save(&engine, hidden_cat());
    answered(&mut h);
    let item = &h.app.session.annotations().items()[0];
    assert!(!item.orphaned);
    assert_eq!(h.app.locations.page_char(item.span().0), Some((30, 3)));
    assert!(!edited_on_disk(&mut h, &dir));
    close(h);
    assert!(!searches_at_the_next_opening(&engine, &dir));
}

/// Whether what is saved in `dir` is looked for in the text of `engine`.
fn searches_at_the_next_opening(engine: &TextEngine, dir: &tempfile::TempDir) -> bool {
    // Nothing is answered meanwhile.
    let engine = engine.clone().gated();
    let h = text_opened_from(&engine, &Store::at(dir.path()));
    let asked = h.app.session.is_looking();
    engine.open_gate();
    asked
}

#[test]
fn text_that_is_missing_elsewhere_settles_what_is_in_place_only() {
    let find = "so the cat sat down for good";
    for (unreadable, disordered) in [(&[5][..], &[][..]), (&[], &[5]), (&[5], &[8, 9])] {
        let mut in_place = hidden_cat();
        in_place.orphaned = false;
        let whole = flowing_with(find);
        let start = whole.locations().location(30, 3).unwrap();
        let end = noido_engine::Location {
            char: start.char + 7,
            ..start
        };
        in_place.set_span(start, end);
        let broken = whole.clone().flowing(disordered).unreadable(unreadable);
        let (mut h, dir) = opened_after_a_lost_save(&broken, in_place.clone());
        answered(&mut h);
        assert_eq!(hidden(&h), [false]);
        assert!(!edited_on_disk(&mut h, &dir), "in place, so settled");
        close(h);
        assert!(!searches_at_the_next_opening(&broken, &dir));

        // Its words are on another page, and not all of its neighbours.
        let (mut h, dir) = opened_after_a_lost_save(&broken, hidden_cat());
        for opening in 1..=2 {
            answered(&mut h);
            assert_eq!(hidden(&h), [true], "{opening}");
            assert!(edited_on_disk(&mut h, &dir), "{opening}: taken for settled");
            close(h);
            assert!(searches_at_the_next_opening(&broken, &dir));
            h = text_opened_from(&broken, &Store::at(dir.path()));
        }
        close(h);
        // The text can be read again.
        let mut h = text_opened_from(&whole, &Store::at(dir.path()));
        answered(&mut h);
        assert_eq!(hidden(&h), [false]);
        assert!(!edited_on_disk(&mut h, &dir));
    }
}

/// Random changes, Undo and Redo, while the paragraphs change places and
/// others come between them. All words stay, so each step is one that can be
/// seen, and has its highlights on their own words.
#[test]
fn undo_and_redo_follow_the_words_wherever_they_go() {
    const WORDS: [&str; 5] = ["harbour", "keeper", "lantern", "anchor", "breeze"];
    let paragraph = |word: &str| {
        format!(
            "Long ago someone wrote about the {word} on the {word} page \
             of an old book on the {word} and other things.\n\n"
        )
    };
    let phrase = |word: &str| format!("the {word} page");
    for seed in 0..6 {
        let mut dice = Dice(seed);
        let mut order: Vec<usize> = (0..WORDS.len()).collect();
        let write = |order: &[usize], dice: &mut Dice| {
            let mut text = String::new();
            for &n in order {
                if dice.one_in(3) {
                    text += &format!(
                        "- Something new, {}.\n\n",
                        "and more ".repeat(dice.below(30))
                    );
                }
                text += &paragraph(WORDS[n]);
            }
            text
        };
        let mut source = write(&order, &mut dice);
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = markdown_harness(&markdown_bytes(&source), dir.path());
        // The list after each change, and where in that Undo has gone.
        let mut states: Vec<Vec<(String, HighlightColour)>> = vec![vec![]];
        let mut now = 0;
        for n in 0..40 {
            let ids = h.app.session.annotations().ids().to_vec();
            let colour = HighlightColour::ALL[dice.below(5)];
            let before = states[now].clone();
            let mut after = before.clone();
            match dice.below(8) {
                0 | 1 => {
                    let on = phrase(WORDS[dice.below(WORDS.len())]);
                    let mut made = highlight_on(&markdown_bytes(&source), &on);
                    made.colour = Some(colour);
                    if h.app.session.annotations_mut().add(made).is_some() {
                        after.push((on, colour));
                    }
                }
                2 if !ids.is_empty() => {
                    let index = dice.below(ids.len());
                    h.app.session.set_colour(ids[index], colour);
                    after[index].1 = colour;
                }
                3 if !ids.is_empty() => {
                    let index = dice.below(ids.len());
                    h.app.session.remove(ids[index]);
                    after.remove(index);
                }
                4 => {
                    h.press(UNDO.0, UNDO.1);
                    now = now.saturating_sub(1);
                    after = states[now].clone();
                }
                5 => {
                    h.press(REDO.0, REDO.1);
                    now = (now + 1).min(states.len() - 1);
                    after = states[now].clone();
                }
                _ => {
                    let from = order.remove(dice.below(order.len()));
                    order.insert(dice.below(order.len() + 1), from);
                    source = write(&order, &mut dice);
                    edit(&mut h, &source);
                }
            }
            if after != states[now] {
                states.truncate(now + 1);
                states.push(after);
                now += 1;
            }
            h.app.session.look_again(false);
            h.until(|h| !h.app.session.is_looking() && quotes(h).iter().all(Option::is_some));
            let on = shown_on(&h, &source);
            let colours = h
                .app
                .session
                .annotations()
                .items()
                .iter()
                .map(|a| a.colour.unwrap());
            let shown: Vec<_> = on.into_iter().map(str::to_owned).zip(colours).collect();
            assert_eq!(shown, states[now], "seed {seed}, {n}");
        }
        assert!(states.len() > 5, "seed {seed}: {} states", states.len());
    }
}

/// Else a test that compares highlights fails when a second passes in it.
#[test]
fn the_clock_stands_still_in_a_harness() {
    let bytes = markdown_bytes(PARAGRAPHS);
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = quoted_in(&bytes, &["lazy dog"], dir.path());
    let id = h.app.session.annotations().ids()[0];
    h.app.session.set_colour(id, HighlightColour::Pink);
    let record = &h.app.session.annotations().items()[0].record;
    assert_eq!(record.created, Some(HARNESS_TIME));
    assert_eq!(record.changed, Some(HARNESS_TIME));
}

#[test]
fn undo_and_redo_pass_over_what_is_hidden() {
    let bytes = markdown_bytes(PARAGRAPHS);
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = quoted_in(&bytes, &["lazy dog", "first line"], dir.path());
    let id = h.app.session.annotations().ids()[0];
    h.app
        .session
        .annotations_mut()
        .set_note(id, Some(noido_core::Note::new("mine")));
    h.app
        .session
        .set_colour(h.app.session.annotations().ids()[1], HighlightColour::Pink);
    let id = h.app.session.annotations().ids()[0];
    h.app
        .session
        .annotations_mut()
        .set_note(id, Some(noido_core::Note::new("mine still")));
    edit(&mut h, &PARAGRAPHS.replace("lazy", "idle"));
    assert_eq!(hidden(&h), [true, false]);
    let kept = h.app.session.annotations().items()[0].clone();
    let press = |h: &mut Harness, key: (egui::Key, Modifiers)| {
        h.press(key.0, key.1);
        h.until(|h| !h.app.session.is_looking());
    };
    press(&mut h, UNDO);
    let colour = |h: &Harness, index: usize| h.app.session.annotations().items()[index].colour;
    assert_eq!(colour(&h, 1), Some(HighlightColour::Yellow));
    press(&mut h, UNDO);
    assert_eq!(hidden(&h), [true], "not the one that is shown");
    press(&mut h, UNDO);
    assert_eq!(
        h.app.session.annotations().items(),
        std::slice::from_ref(&kept),
        "undone unseen"
    );
    // What is made now leaves nothing to redo, and the hidden one alone.
    h.app
        .session
        .annotations_mut()
        .add(highlight_on(&markdown_bytes(PARAGRAPHS), "first line"));
    press(&mut h, REDO);
    assert_eq!(hidden(&h), [true, false]);
    assert_eq!(h.app.session.annotations().items()[0], kept);
    // Shown again, its steps are there.
    edit(&mut h, PARAGRAPHS);
    assert_eq!(hidden(&h), [false, false]);
    press(&mut h, UNDO);
    assert_eq!(hidden(&h), [false]);
    press(&mut h, UNDO);
    let note = h.app.session.annotations().items()[0].note.clone();
    assert_eq!(note.unwrap().text, "mine");
}

/// Whether its text is there isn't known until it is looked for.
#[test]
fn a_removal_whose_text_is_gone_is_not_undone_unseen() {
    let bytes = markdown_bytes(PARAGRAPHS);
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = quoted_in(&bytes, &["lazy dog", "first line"], dir.path());
    h.app
        .session
        .set_colour(h.app.session.annotations().ids()[1], HighlightColour::Pink);
    h.app.session.remove(h.app.session.annotations().ids()[0]);
    edit(&mut h, &PARAGRAPHS.replace("lazy", "idle"));
    let press = |h: &mut Harness, key: (egui::Key, Modifiers)| {
        h.press(key.0, key.1);
        h.until(|h| !h.app.session.is_looking());
    };
    press(&mut h, UNDO);
    assert_eq!(hidden(&h), [false], "back unseen");
    let colour = |h: &Harness| h.app.session.annotations().items()[0].colour;
    assert_eq!(colour(&h), Some(HighlightColour::Yellow));
    press(&mut h, REDO);
    assert_eq!(colour(&h), Some(HighlightColour::Pink));
    // Its text is there again.
    edit(&mut h, PARAGRAPHS);
    press(&mut h, UNDO);
    assert_eq!(colour(&h), Some(HighlightColour::Yellow));
    press(&mut h, UNDO);
    assert_eq!(hidden(&h), [false, false]);
}

/// One highlight on "fox jumps over the lazy dog" with a note, "draft"
/// and then "final", and one on "first line". Then the first was resized
/// to "lazy dog", and the file edited where it was: undoing the resize
/// would hide it.
fn resized_off_an_edit(h: &mut Harness) {
    let bytes = markdown_bytes(PARAGRAPHS);
    for words in ["fox jumps over the lazy dog", "first line"] {
        h.app
            .session
            .annotations_mut()
            .add(highlight_on(&bytes, words));
    }
    let id = h.app.session.annotations().ids()[0];
    h.app.session.annotations_mut().set_note_text(id, "draft");
    let id = h.app.session.annotations().ids()[0];
    h.app.session.annotations_mut().set_note_text(id, "final");
    h.app.session.look_again(false);
    h.until(|h| quotes(h).iter().all(Option::is_some));
    let app = &mut h.app;
    let to = highlight_on(&bytes, "lazy dog").carets(&app.locations);
    let (start, end) = to.unwrap();
    let first = app.session.annotations().ids()[0];
    assert!(app.session.resize(first, start, end));
    h.until(|h| quotes(h)[0].as_deref() == Some("lazy dog"));
}

const CAT: (&str, &str) = ("A fox", "A cat");

/// [`resized_off_an_edit`] in a window with the file open, edited.
fn undo_would_hide(dir: &std::path::Path) -> Harness {
    let mut h = markdown_harness(&markdown_bytes(PARAGRAPHS), dir);
    resized_off_an_edit(&mut h);
    edit(&mut h, &PARAGRAPHS.replace(CAT.0, CAT.1));
    assert_eq!(hidden(&h), [false, false]);
    h
}

/// The words that highlight `index` is on, and its note.
fn words_and_note(h: &Harness, index: usize) -> (String, Option<String>) {
    let item = &h.app.session.annotations().items()[index];
    let (start, end) = item.span();
    let words = PARAGRAPHS[start.char..end.char].to_owned();
    (words, item.note.as_ref().map(|note| note.text.clone()))
}

fn lazy_dog(note: &str) -> (String, Option<String>) {
    ("lazy dog".to_owned(), Some(note.to_owned()))
}

#[test]
fn undo_pressed_again_before_the_answer_hides_nothing() {
    for presses in 2..5 {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = undo_would_hide(dir.path());
        h.app.session.look_again(true);
        at_once(&mut h, &vec![Action::Undo; presses]);
        answered(&mut h);
        // The latest that can be seen is what was made first.
        assert_eq!(hidden(&h), [false], "{presses}");
        assert_eq!(words_and_note(&h, 0), lazy_dog("final"));
        at_once(&mut h, &[Action::Redo, Action::Redo]);
        answered(&mut h);
        assert_eq!(hidden(&h), [false, false]);
        // The text is back: all of it can be undone.
        edit(&mut h, PARAGRAPHS);
        at_once(&mut h, &[Action::Undo; 3]);
        answered(&mut h);
        assert_eq!(hidden(&h), [false]);
        let (words, note) = words_and_note(&h, 0);
        assert_eq!(words, "fox jumps over the lazy dog");
        assert_eq!(note.as_deref(), Some("draft"));
    }
}

#[test]
fn a_removal_undone_twice_before_the_answer_does_not_come_back_unseen() {
    let bytes = markdown_bytes(PARAGRAPHS);
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = quoted_in(&bytes, &["lazy dog", "first line"], dir.path());
    h.app
        .session
        .set_colour(h.app.session.annotations().ids()[1], HighlightColour::Pink);
    h.app
        .session
        .set_colour(h.app.session.annotations().ids()[1], HighlightColour::Green);
    h.app.session.remove(h.app.session.annotations().ids()[0]);
    edit(&mut h, &PARAGRAPHS.replace("lazy", "idle"));
    h.app.session.look_again(true);
    at_once(&mut h, &[Action::Undo, Action::Undo]);
    answered(&mut h);
    assert_eq!(hidden(&h), [false], "back unseen");
    let colour = |h: &Harness, i: usize| h.app.session.annotations().items()[i].colour;
    assert_eq!(colour(&h, 0), Some(HighlightColour::Yellow));
    // It is still to be undone once its text is there.
    edit(&mut h, PARAGRAPHS);
    at_once(&mut h, &[Action::Undo]);
    answered(&mut h);
    assert_eq!(hidden(&h), [false, false]);
}

/// Whatever the reader does before the text has answered, what they did is
/// kept, and the presses before it are dropped: not to undo that.
#[test]
fn a_change_before_the_answer_is_not_undone_by_an_earlier_press() {
    type Change = fn(&mut Harness);
    let recolour: Change = |h| {
        h.app
            .session
            .set_colour(h.app.session.annotations().ids()[1], HighlightColour::Pink);
    };
    let recolour_it: Change = |h| {
        h.app
            .session
            .set_colour(h.app.session.annotations().ids()[0], HighlightColour::Pink);
    };
    let add: Change = |h| {
        let words = highlight_on(&markdown_bytes(PARAGRAPHS), "last words");
        h.app.session.annotations_mut().add(words);
        h.app.session.look_again(false);
    };
    let write: Change = |h| {
        let app = &mut h.app;
        app.cards
            .write(app.session.annotations().ids()[0], &mut app.session);
        app.session.write_text("written");
    };
    let write_and_commit: Change = |h| {
        let app = &mut h.app;
        app.cards
            .write(app.session.annotations().ids()[0], &mut app.session);
        app.session.write_text("written");
        app.cards.commit(&mut app.session);
    };
    let changes = [
        ("another recoloured", recolour, "final"),
        ("it recoloured", recolour_it, "final"),
        ("one made", add, "final"),
        ("a note being written", write, "written"),
        ("a note written", write_and_commit, "written"),
    ];
    for (name, change, note) in changes {
        for presses in [1, 2] {
            let dir = tempfile::TempDir::new().unwrap();
            let mut h = undo_would_hide(dir.path());
            h.app.session.look_again(true);
            at_once(&mut h, &vec![Action::Undo; presses]);
            change(&mut h);
            let colours = |h: &Harness| -> Vec<_> {
                let items = h.app.session.annotations().items().iter();
                items.map(|a| a.colour).collect()
            };
            let after = colours(&h);
            answered(&mut h);
            let app = &mut h.app;
            app.cards.commit(&mut app.session);
            assert!(!hidden(&h).contains(&true), "{name}: hidden");
            assert_eq!(words_and_note(&h, 0), lazy_dog(note), "{name}");
            assert_eq!(colours(&h), after, "{name}");
        }
    }
}

#[test]
fn a_note_begun_before_the_answer_is_not_undone_by_an_earlier_press() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = markdown_harness(&markdown_bytes(PARAGRAPHS), dir.path());
    resized_off_an_edit(&mut h);
    edit(&mut h, &PARAGRAPHS.replace("are said", "are written"));
    h.app.session.look_again(true);
    at_once(&mut h, &[Action::Undo, Action::Undo]);
    let app = &mut h.app;
    app.cards
        .write(app.session.annotations().ids()[0], &mut app.session);
    app.session.write_text("written");
    answered(&mut h);
    assert_eq!(words_and_note(&h, 0), lazy_dog("final"), "written already");
    let app = &mut h.app;
    assert!(app.cards.commit(&mut app.session).changed);
    assert_eq!(words_and_note(&h, 0).1.as_deref(), Some("written"));
}

/// Nothing typed yet is a note being written too: the steps that the
/// presses ask for would close its card.
#[test]
fn a_card_opened_before_the_answer_stays_open_whatever_is_typed() {
    for typed in ["", "wri"] {
        for new in [false, true] {
            let dir = tempfile::TempDir::new().unwrap();
            let mut h = markdown_harness(&markdown_bytes(PARAGRAPHS), dir.path());
            resized_off_an_edit(&mut h);
            edit(&mut h, &PARAGRAPHS.replace("are said", "are written"));
            h.frames(2, vec![]);
            h.app.session.look_again(true);
            at_once(&mut h, &[Action::Undo, Action::Undo]);
            let app = &mut h.app;
            let card = if new {
                let at = noido_engine::Location { part: 0, char: 4 };
                app.cards.write_new(at, &mut app.session);
                CardId::New
            } else {
                app.cards
                    .write(app.session.annotations().ids()[0], &mut app.session);
                app.cards.focus = Some(app.session.annotations().ids()[0].into());
                CardId::Note(app.session.annotations().ids()[0])
            };
            let begun = format!("{}{typed}", app.session.draft().unwrap().text);
            app.session.write_text(&begun);
            answered(&mut h);
            h.frames(3, vec![]);
            let case = format!("typed {typed:?}, new: {new}");
            assert!(notes::draft_is(&h.app.session, card), "{case}: closed");
            assert!(!d_is_a_shortcut(&mut h), "{case}");
            let draft = h.app.session.draft().unwrap();
            assert_eq!(draft.text.len(), begun.len() + 1, "{case}");
            assert_eq!(words_and_note(&h, 0), lazy_dog("final"), "{case}");
            assert!(!h.app.session.annotations().holds());
        }
    }
}

/// The note was written before the press, whose step is due.
#[test]
fn undo_while_a_note_is_written_is_carried_out_after_the_answer() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = markdown_harness(&markdown_bytes(PARAGRAPHS), dir.path());
    resized_off_an_edit(&mut h);
    edit(&mut h, &PARAGRAPHS.replace("are said", "are written"));
    h.until(|h| h.app.note_icons.len() == 1);
    open_card(&mut h, 0);
    type_in(&mut h, 0, "more");
    // An answer is waited for, and no frame has taken it.
    h.app.session.look_again(true);
    at_once(&mut h, &[Action::Undo]);
    answered(&mut h);
    h.frames(3, vec![]);
    assert_eq!(words_and_note(&h, 0), lazy_dog("final"));
    assert_eq!(h.app.session.draft(), None);
    assert_eq!(h.app.cards.open, [h.id(0)]);
}

#[test]
fn a_new_version_before_the_answer_to_an_undo_hides_nothing() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = undo_would_hide(dir.path());
    h.app.session.look_again(true);
    at_once(&mut h, &[Action::Undo, Action::Undo]);
    let edited = PARAGRAPHS.replace(CAT.0, CAT.1);
    edit(&mut h, &edited.replace("are said", "are written"));
    assert_eq!(hidden(&h), [false], "the second press is lost");
    assert_eq!(words_and_note(&h, 0), lazy_dog("final"));
}

#[test]
fn a_new_layout_before_the_answer_to_an_undo_hides_nothing() {
    let bytes = markdown_bytes(PARAGRAPHS);
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, _) = typeset_harness(&bytes, &feed(), PresetId::pocketbook(), dir.path());
    resized_off_an_edit(&mut h);
    let engine = h.app.source.as_ref().unwrap().engine.clone();
    let edited = markdown_bytes(&PARAGRAPHS.replace(CAT.0, CAT.1));
    h.reload_as(engine, edited.clone(), markdown_key(&edited));
    answered(&mut h);
    h.app.session.look_again(true);
    at_once(&mut h, &[Action::Undo, Action::Undo]);
    h.app.choose_preset(PresetId::a4());
    h.until(is_a4);
    answered(&mut h);
    assert_eq!(hidden(&h), [false], "the second press is lost");
    assert_eq!(words_and_note(&h, 0), lazy_dog("final"));
}

#[test]
fn a_window_closed_before_the_answer_to_an_undo_hides_nothing() {
    for writing in [false, true] {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = undo_would_hide(dir.path());
        h.app.session.look_again(true);
        at_once(&mut h, &[Action::Undo, Action::Undo]);
        if writing {
            let app = &mut h.app;
            app.cards
                .write(app.session.annotations().ids()[1], &mut app.session);
            app.session.write_text("written");
        }
        close(h);
        let h = open_edited(&PARAGRAPHS.replace(CAT.0, CAT.1), dir.path());
        assert_eq!(hidden(&h), [false, false]);
        assert_eq!(words_and_note(&h, 0), lazy_dog("final"));
        let written = writing.then(|| "written".to_owned());
        assert_eq!(words_and_note(&h, 1), ("first line".to_owned(), written));
    }
}

/// Nothing says where anything is then: each press is a step.
#[test]
fn undo_is_not_held_for_good_where_the_text_can_not_be_read() {
    struct NeverOpens;
    impl PdfEngine for NeverOpens {
        fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
            Err(EngineError::Render("no more".into()))
        }
    }
    for opens in [true, false] {
        let bytes = markdown_bytes(PARAGRAPHS);
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = quoted_in(&bytes, &["lazy dog"], dir.path());
        h.app
            .session
            .set_colour(h.app.session.annotations().ids()[0], HighlightColour::Pink);
        h.app
            .session
            .set_colour(h.app.session.annotations().ids()[0], HighlightColour::Green);
        h.reload(Arc::new(UnreadableEngine), recompiled_key());
        if !opens {
            h.app.read_text(
                Arc::new(NeverOpens),
                PdfBytes::default(),
                noido_render::Transforms::default(),
            );
            h.app.session.look_again(true);
        }
        at_once(&mut h, &[Action::Undo, Action::Undo]);
        h.until(|h| h.app.session.annotations().items()[0].colour == Some(HighlightColour::Yellow));
    }
}

#[test]
fn a_hidden_highlight_stays_hidden_in_another_preset() {
    let bytes = numbered_markdown(500);
    let source = std::str::from_utf8(bytes.as_ref()).unwrap().to_owned();
    let edited = markdown_bytes(&source.replace("number400", "number four hundred"));
    for answered in [true, false] {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut h, _) = typeset_harness(&bytes, &feed(), PresetId::pocketbook(), dir.path());
        for words in ["number400 says", "number100 says"] {
            h.app
                .session
                .annotations_mut()
                .add(highlight_on(&bytes, words));
        }
        h.app.session.look_again(false);
        h.until(|h| quotes(h).iter().all(Option::is_some));
        let engine = h.app.source.as_ref().unwrap().engine.clone();
        h.reload_as(engine, edited.clone(), markdown_key(&edited));
        if answered {
            h.until(|h| !h.app.session.is_looking());
            assert_eq!(hidden(&h), [true, false]);
        } else {
            // As if the old pages' thread was still to answer.
            h.app.session.look_again(true);
            assert!(h.app.session.is_looking());
        }
        h.app.choose_preset(PresetId::a4());
        h.until(is_a4);
        h.until(|h| !h.app.session.is_looking());
        assert_eq!(hidden(&h), [true, false], "answered: {answered}");
        assert_eq!(h.app.session.annotations().items()[0].quote, quote_of_400());
    }
}

#[test]
fn a_highlight_without_a_quote_stays_shown() {
    let bytes = numbered_markdown(500);
    let dir = tempfile::TempDir::new().unwrap();
    save_without_quote(dir.path(), &bytes);
    let source = std::str::from_utf8(bytes.as_ref()).unwrap();
    let edited = markdown_bytes(&format!("New. {source}"));
    let mut h = markdown_harness_for(&edited, dir.path(), recompiled_key());
    assert!(!h.app.session.is_looking(), "nothing to check");
    // Beside one that is checked, it doesn't hold back the mark, and
    // keeps one of its own.
    h.app
        .session
        .annotations_mut()
        .add(highlight_on(&edited, "number10 says"));
    h.app.session.look_again(true);
    h.until(|h| !h.app.session.is_looking());
    assert_eq!(hidden(&h), [false, false]);
    assert!(!edited_on_disk(&mut h, &dir));
    close(h);
    let h = markdown_harness_for(&edited, dir.path(), recompiled_key());
    let bare = &h.app.session.annotations().items()[0];
    assert!(bare.old_place && bare.quote.is_none() && !bare.orphaned);
}

fn the_cat() -> Annotation {
    Annotation::new(
        Caret { page: 0, char: 0 },
        Caret { page: 0, char: 7 },
        HighlightColour::Yellow,
    )
}

#[test]
fn opening_fills_a_missing_quote() {
    let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]);
    let (mut h, _dir) = opened_with(engine, the_cat(), false);
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    assert_eq!(quotes(&h), vec![Some("the cat".to_owned())]);
}

#[test]
fn opening_an_edited_file_takes_no_new_quote() {
    let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]);
    let (mut h, _dir) = opened_with(engine, the_cat(), true);
    // Asked for, and answered.
    h.until(|h| !edited(h));
    assert_eq!(quotes(&h), vec![None]);
}

/// A harness for the document `engine` has now, which was rebuilt while
/// it was open with `highlight` in it: noido ended before the save after
/// that.
fn opened_after_a_lost_save(
    engine: &TextEngine,
    highlight: Annotation,
) -> (Harness, tempfile::TempDir) {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let old = DocKey::new(b"the old version", std::path::Path::new("/test.pdf"));
    let slot = store.load(old).0;
    let state = DocState {
        annotations: vec![highlight],
        ..blank_state()
    };
    store.save(&slot, &state).unwrap();
    (text_opened_from(engine, &store), dir)
}

/// A harness for the test document as `store` has it, with `engine`'s
/// text.
fn text_opened_from(engine: &TextEngine, store: &Store) -> Harness {
    let (slot, restored) = store.load(test_key());
    assert!(restored.is_some(), "not found");
    let (searcher, store) = (engine.clone(), store.clone());
    Harness::build_with(Arc::new(engine.clone()), move |app| {
        app.with_text(
            Arc::new(searcher),
            PdfBytes::default(),
            noido_render::Transforms::default(),
        )
        .with_persistence(store, slot, restored)
    })
}

fn quoted_cat() -> Annotation {
    Annotation {
        quote: Some(noido_core::Quote {
            exact: "the cat".into(),
            prefix: String::new(),
            suffix: " sat on the mat".into(),
        }),
        ..the_cat()
    }
}

#[test]
fn a_highlight_is_looked_for_again_after_a_save_that_was_lost() {
    let gone = TextEngine::new(&[&["a dog sat", "on the mat"], &["a dog"], &["one more"]]);
    let (mut h, _dir) = opened_after_a_lost_save(&gone, quoted_cat());
    h.until(|h| h.app.session.annotations().items()[0].orphaned);
    assert!(
        h.app.session.annotations().items()[0].orphaned,
        "over other text"
    );

    let moved = TextEngine::new(&[&["a dog"], &["so the cat sat on the mat"], &["one more"]]);
    let (mut h, _dir) = opened_after_a_lost_save(&moved, quoted_cat());
    h.until(|h| h.app.session.annotations().items()[0].span().0.part == 1);
    let item = &h.app.session.annotations().items()[0];
    assert_eq!((item.span().0.part, item.span().0.char), (1, 3));
    assert!(!item.orphaned);
}

#[test]
fn a_highlight_without_a_quote_takes_none_after_a_save_that_was_lost() {
    let engine = TextEngine::new(&[&["a dog sat", "on the mat"], &["a dog"], &["one more"]]);
    let (mut h, _dir) = opened_after_a_lost_save(&engine, the_cat());
    h.until(|h| !h.app.session.is_looking());
    assert_eq!(quotes(&h), vec![None]);
}

/// Looking through the whole text is for the opening after a change, not
/// for each one after that: not even for a highlight that isn't found.
#[test]
fn the_whole_text_is_searched_once_after_a_change() {
    let pages: Vec<[&str; 1]> = vec![["a dog sat"]; 40];
    let pages: Vec<&[&str]> = pages.iter().map(|page| &page[..]).collect();
    let engine = TextEngine::new(&pages);
    let (mut h, dir) = opened_after_a_lost_save(&engine, quoted_cat());
    h.until(|h| h.app.session.annotations().items()[0].orphaned);
    assert!(engine.calls() >= 40, "{} page reads", engine.calls());
    h.app.save_now();
    drop(h);

    let again = TextEngine::new(&pages).gated();
    let mut h = text_opened_from(&again, &Store::at(dir.path()));
    assert!(h.app.session.is_looking(), "anchoring was asked for");
    again.open_gate();
    h.until(|h| !h.app.session.is_looking());
    assert!(h.app.session.annotations().items()[0].orphaned);
    assert!(again.calls() < 10, "{} page reads", again.calls());
}

/// A sampled key doesn't see every change, but a reload is one: the entry
/// says so before the answer, with nothing else to save.
#[test]
fn a_highlight_is_looked_for_again_after_a_reload_under_the_same_key() {
    let before = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]);
    let (mut h, dir) = opened_with(before, quoted_cat(), false);
    h.until(|h| !h.app.session.is_looking());
    h.frames(3, vec![]);
    assert!(!edited_on_disk(&mut h, &dir));
    let pages: &[&[&str]] = &[&["a dog"], &["so the cat sat on the mat"], &["one more"]];
    let gated = TextEngine::new(pages).gated();
    h.reload(Arc::new(gated.clone()), test_key());
    assert!(edited_on_disk(&mut h, &dir), "taken for anchored");
    gated.open_gate();
    drop(h);

    let mut h = text_opened_from(&TextEngine::new(pages), &Store::at(dir.path()));
    h.until(|h| !h.app.session.is_looking());
    assert_eq!(places(&h), [((1, 3), false)]);
    assert!(!edited_on_disk(&mut h, &dir));
}

/// An entry as an older noido left it, named by all of the hash and
/// without a mark, gets its new name when it is saved. That is no change of
/// the contents, at that opening or the next.
#[test]
fn the_first_opening_of_an_older_noidos_entry_searches_only_what_changed() {
    let pages: Vec<[&str; 1]> = vec![["a dog sat"]; 40];
    let pages: Vec<&[&str]> = pages.iter().map(|page| &page[..]).collect();
    for (contents, changed) in [(test_key(), false), (recompiled_key(), true)] {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        // Its text isn't at its place, so only a search would find it.
        let state = DocState {
            annotations: vec![quoted_cat()],
            ..blank_state()
        };
        store.save(&store.load(contents.clone()).0, &state).unwrap();
        store.flush();
        let docs = dir.path().join("docs");
        let text = fs::read_to_string(docs.join(contents.file_name())).unwrap();
        let bare: Vec<&str> = text
            .lines()
            .filter(|line| !line.starts_with("anchored_in") && !line.starts_with("contents"))
            .collect();
        fs::remove_file(docs.join(contents.file_name())).unwrap();
        let old = docs.join(format!("{}.toml", contents.hex()));
        fs::write(&old, bare.join("\n")).unwrap();
        // At the second, the first has saved nothing.
        for opening in 1..=2 {
            let engine = TextEngine::new(&pages).gated();
            let mut h = text_opened_from(&engine, &Store::at(dir.path()));
            assert!(h.app.session.is_looking(), "anchoring was asked for");
            h.app.session.stop_saving();
            engine.open_gate();
            h.until(|h| !h.app.session.is_looking());
            let reads = engine.calls();
            assert_eq!(reads >= 40, changed, "{opening}: {reads} page reads");
        }
        // Saved, though nothing changes.
        let store = Store::at(dir.path());
        let mut h = text_opened_from(&TextEngine::new(&pages), &store);
        h.until(|h| !h.app.session.is_looking());
        h.frames(150, vec![]);
        store.flush();
        assert!(!old.exists(), "not renamed");
        assert!(docs.join(test_key().file_name()).exists());
    }
}

/// Nothing moved, so nothing but the mark is new.
#[test]
fn anchoring_that_changes_nothing_is_saved_too() {
    let engine =
        TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated();
    let (mut h, dir) = opened_after_a_lost_save(&engine, quoted_cat());
    // All else that opening changes is saved before the answer.
    h.frames(3, vec![]);
    assert!(edited_on_disk(&mut h, &dir));
    let before = h.app.session.whole_state();
    engine.open_gate();
    h.until(|h| !h.app.session.is_looking());
    assert_eq!(h.app.session.whole_state(), before);
    assert!(!edited_on_disk(&mut h, &dir));
}

/// Not all pages could be read: what was found is where it was found, and
/// the document isn't done with. At the next start there is only what is
/// to be done still.
#[test]
fn a_highlight_found_beside_unread_pages_moves() {
    let moved = TextEngine::new(&[
        &["a dog"],
        &["so the cat sat on the mat"],
        &["one more"],
        &["the end"],
    ])
    .unreadable(&[3]);
    let (mut h, dir) = opened_after_a_lost_save(&moved, quoted_cat());
    h.until(|h| !h.app.session.is_looking());
    let item = &h.app.session.annotations().items()[0];
    assert_eq!((item.span().0.part, item.span().0.char), (1, 3));
    assert!(!item.orphaned);
    assert!(edited_on_disk(&mut h, &dir), "taken for anchored");
    drop(h);
    let mut h = text_opened_from(&moved, &Store::at(dir.path()));
    h.until(|h| !h.app.session.is_looking());
    assert!(!edited_on_disk(&mut h, &dir));
    assert_eq!(h.app.session.annotations().items()[0].span().0.part, 1);
}

/// What wasn't found may be on the page that can't be read. That one is
/// tried at each start, and the rest is read again only once it can be.
#[test]
fn a_highlight_that_may_be_on_an_unread_page_is_found_once_it_reads() {
    let mut pages: Vec<&[&str]> = vec![&["a dog sat"]; 40];
    pages[30] = &["so the cat sat on the mat"];
    let engine = TextEngine::new(&pages);
    let broken = engine.clone().unreadable(&[30]);
    let (mut h, dir) = opened_after_a_lost_save(&broken, quoted_cat());
    h.until(|h| !h.app.session.is_looking());
    assert!(
        h.app.session.annotations().items()[0].orphaned,
        "over other text"
    );
    assert!(edited_on_disk(&mut h, &dir), "taken for anchored");
    drop(h);
    for _ in 0..2 {
        let again = TextEngine::new(&pages).unreadable(&[30]).gated();
        let mut h = text_opened_from(&again, &Store::at(dir.path()));
        assert!(h.app.session.is_looking());
        again.open_gate();
        h.until(|h| !h.app.session.is_looking());
        assert!(again.calls() < 10, "{} page reads", again.calls());
        assert!(h.app.session.annotations().items()[0].orphaned);
        assert!(edited_on_disk(&mut h, &dir));
    }
    let mut h = text_opened_from(&TextEngine::new(&pages), &Store::at(dir.path()));
    h.until(|h| !h.app.session.is_looking());
    let item = &h.app.session.annotations().items()[0];
    assert_eq!((item.span().0.part, item.span().0.char), (30, 3));
    assert!(!item.orphaned);
    assert!(!edited_on_disk(&mut h, &dir));
}

const UNDO: (egui::Key, Modifiers) = (egui::Key::Z, Modifiers::COMMAND);
const REDO: (egui::Key, Modifiers) = (egui::Key::Y, Modifiers::COMMAND);

/// Deletes the only highlight, on "the cat", and has the document
/// rebuilt as `engine`: only the step is left to look for in it.
fn rebuilt_after_a_deletion(
    engine: &TextEngine,
    highlight: Annotation,
) -> (Harness, tempfile::TempDir) {
    let before = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]);
    let (mut h, dir) = opened_with(before, highlight, false);
    h.until(|h| !h.app.session.is_looking());
    h.app.session.remove(h.app.session.annotations().ids()[0]);
    h.frames(2, vec![]);
    h.reload(Arc::new(engine.clone()), recompiled_key());
    answered(&mut h);
    assert!(!edited(&h), "all is looked for");
    (h, dir)
}

#[test]
fn a_highlight_undone_after_a_reload_is_looked_for() {
    let gone = TextEngine::new(&[&["a dog sat", "on the mat"], &["a dog"], &["one more"]]);
    let (mut h, dir) = rebuilt_after_a_deletion(&gone, quoted_cat());
    h.press(UNDO.0, UNDO.1);
    h.until(|h| !h.app.session.is_looking());
    assert!(
        h.app.session.annotations().items().is_empty(),
        "over other text"
    );
    assert!(!edited_on_disk(&mut h, &dir));

    let moved = TextEngine::new(&[&["a dog"], &["so the cat sat on the mat"], &["one more"]]);
    let (mut h, _dir) = rebuilt_after_a_deletion(&moved, quoted_cat());
    h.press(UNDO.0, UNDO.1);
    h.until(|h| !h.app.session.is_looking());
    let item = &h.app.session.annotations().items()[0];
    assert_eq!((item.span().0.part, item.span().0.char), (1, 3));
    assert!(!item.orphaned);
}

/// A save before the answer doesn't say that it was looked for.
#[test]
fn a_step_after_a_reload_is_not_anchored_before_the_answer() {
    let before = TextEngine::new(&[&["the cat sat"], &["a dog"], &["one more"]]);
    let (mut h, dir) = opened_with(before, quoted_cat(), false);
    answered(&mut h);
    h.app.session.remove(h.app.session.annotations().ids()[0]);
    let engine = TextEngine::new(&[&["a dog sat"], &["a dog"], &["one more"]]).gated();
    h.reload(Arc::new(engine.clone()), recompiled_key());
    h.press(UNDO.0, UNDO.1);
    assert!(
        h.app.session.annotations().items().is_empty(),
        "back unseen"
    );
    assert!(edited_on_disk(&mut h, &dir), "taken for anchored");
    engine.open_gate();
    answered(&mut h);
    assert!(
        h.app.session.annotations().items().is_empty(),
        "over other text"
    );
    assert!(!edited_on_disk(&mut h, &dir));
}

#[test]
fn a_highlight_undone_after_a_reload_takes_no_new_quote() {
    // Deleted before the text thread gave it one in the old text.
    let before = TextEngine::new(&[&["the cat sat"], &["a dog"], &["one more"]]).gated();
    let (mut h, _dir) = opened_with(before.clone(), the_cat(), false);
    h.app.session.remove(h.app.session.annotations().ids()[0]);
    let engine = TextEngine::new(&[&["a dog sat"], &["a dog"], &["one more"]]);
    h.reload(Arc::new(engine), recompiled_key());
    before.open_gate();
    h.press(UNDO.0, UNDO.1);
    h.until(|h| !h.app.session.is_looking());
    assert_eq!(quotes(&h), vec![None]);
}

/// Redo brings back a list from before the change as undo does.
#[test]
fn a_highlight_redone_after_a_reload_is_looked_for() {
    let before = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]);
    let (mut h, _dir) = opened_with(before, quoted_cat(), false);
    h.until(|h| !h.app.session.is_looking());
    h.app.session.remove(h.app.session.annotations().ids()[0]);
    h.app.session.annotations_mut().add(quoted_cat());
    h.press(UNDO.0, UNDO.1);
    let gone = TextEngine::new(&[&["a dog sat", "on the mat"], &["a dog"], &["one more"]]);
    assert!(h.app.session.annotations().items().is_empty());
    h.reload(Arc::new(gone), recompiled_key());
    h.press(REDO.0, REDO.1);
    h.until(|h| !h.app.session.is_looking());
    assert!(
        h.app.session.annotations().items().is_empty(),
        "over other text"
    );
}

#[test]
fn a_highlight_deleted_during_the_search_is_looked_for_once_undone() {
    let gone = TextEngine::new(&[&["a dog sat", "on the mat"], &["a dog"], &["one more"]]).gated();
    let (mut h, dir) = opened_after_a_lost_save(&gone, quoted_cat());
    h.frames(1, vec![]);
    assert!(h.app.session.is_looking());
    h.app.session.remove(h.app.session.annotations().ids()[0]);
    gone.open_gate();
    h.until(|h| !h.app.session.is_looking());
    assert!(!edited(&h), "nothing to look for");
    h.press(UNDO.0, UNDO.1);
    h.until(|h| !h.app.session.is_looking());
    assert!(
        h.app.session.annotations().items().is_empty(),
        "over other text"
    );
    assert!(!edited_on_disk(&mut h, &dir));
}

/// With nothing left from before the change to undo, a list that comes
/// back is of this text: its highlights take their quotes from it, and
/// not all of it is read.
#[test]
fn undo_reads_no_more_once_the_old_lists_are_gone() {
    let pages: Vec<[&str; 1]> = vec![["the cat sat on the mat"]; 40];
    let pages: Vec<&[&str]> = pages.iter().map(|page| &page[..]).collect();
    let engine = TextEngine::new(&pages);
    let (mut h, _dir) = opened_after_a_lost_save(&engine, quoted_cat());
    h.until(|h| !h.app.session.is_looking());
    h.app.session.annotations_mut().add(Annotation::new(
        Caret { page: 1, char: 0 },
        Caret { page: 1, char: 7 },
        HighlightColour::Green,
    ));
    h.app.session.remove(h.app.session.annotations().ids()[0]);
    let read = engine.calls();
    h.press(UNDO.0, UNDO.1);
    h.until(|h| !h.app.session.is_looking());
    assert_eq!(quotes(&h), vec![Some("the cat".to_owned()); 2]);
    assert!(engine.calls() - read < 10);
    assert!(!edited(&h));
}

/// A highlight on `chars` of `page`, with the quote `exact` between
/// `prefix` and `suffix`.
fn quoted_on(
    page: usize,
    chars: std::ops::Range<usize>,
    (prefix, exact, suffix): (&str, &str, &str),
) -> Annotation {
    Annotation {
        quote: Some(noido_core::Quote {
            exact: exact.into(),
            prefix: prefix.into(),
            suffix: suffix.into(),
        }),
        ..Annotation::new(
            Caret {
                page,
                char: chars.start,
            },
            Caret {
                page,
                char: chars.end,
            },
            HighlightColour::Yellow,
        )
    }
}

/// The highlight on "dog" in "a dog ran", on `page`.
fn quoted_dog(page: usize) -> Annotation {
    quoted_on(page, 2..5, ("a ", "dog", " ran"))
}

/// A line with neighbours enough for a quote of "the cat" to go by.
const CAT_LINE: &str = "the cat sat on the mat until the day was done";

/// "dog" on page 1, where [`CAT_LINE`] is on the page before.
fn dog_after_the_cat() -> Annotation {
    quoted_on(1, 2..5, ("day was done a ", "dog", " ran"))
}

/// Has the document rebuilt with other words where "the cat" was, and
/// waits until its highlights are looked for.
fn rebuilt_with_the_cat_on_page_two(h: &mut Harness) {
    let pages: &[&[&str]] = &[&["other words"], &[CAT_LINE], &["a dog ran"]];
    let key = DocKey::new(b"the third", std::path::Path::new("/test.pdf"));
    h.reload(Arc::new(TextEngine::new(pages)), key);
    h.until(|h| !h.app.session.is_looking());
}

/// Has the PDF saved again with `pages`, and waits until its highlights are
/// looked for in them.
fn saved_again_with(h: &mut Harness, pages: &[&[&str]]) {
    let key = format!("{pages:?}");
    let key = DocKey::new(key.as_bytes(), std::path::Path::new("/test.pdf"));
    h.reload(Arc::new(TextEngine::new(pages)), key);
    answered(h);
}

/// The words that each highlight is on in `pages`, and its colour.
fn words_in(h: &Harness, pages: &[&[&str]]) -> Vec<(String, HighlightColour)> {
    let items = h.app.session.annotations().items().iter();
    items
        .map(|item| {
            let (start, end) = item.span();
            let words = &pages[start.part][0][start.char..end.char];
            (words.to_owned(), item.colour.unwrap())
        })
        .collect()
}

#[test]
fn changes_from_before_a_pdf_was_saved_again_are_undone_where_the_text_is() {
    use HighlightColour::{Pink, Yellow};
    let before = TextEngine::new(&[&[CAT_LINE], &["a dog ran"]]);
    let (mut h, _dir) = opened_with(before, quoted_dog(1), false);
    answered(&mut h);
    // A new highlight, another colour, another end, and a deletion.
    let dog = h.id(0);
    let cat = h.app.session.annotations_mut().add(the_cat()).unwrap();
    h.app.session.look_again(false);
    answered(&mut h);
    h.app.session.set_colour(cat, Pink);
    let app = &mut h.app;
    let [from, to] = [0, 11].map(|char| Caret { page: 0, char });
    assert!(app.session.resize(cat, from, to));
    answered(&mut h);
    h.app.session.remove(dog);
    let was = [
        vec![("dog", Yellow), ("the cat sat", Pink)],
        vec![("dog", Yellow), ("the cat", Pink)],
        vec![("dog", Yellow), ("the cat", Yellow)],
        vec![("dog", Yellow)],
    ];
    let line = format!("and then {CAT_LINE}");
    let pages: &[&[&str]] = &[&["a preface"], &[&line], &["so a dog ran"]];
    saved_again_with(&mut h, pages);
    let check = |h: &mut Harness, was: &[(&str, HighlightColour)]| {
        answered(h);
        let was: Vec<_> = was.iter().map(|(on, c)| ((*on).to_owned(), *c)).collect();
        assert_eq!(words_in(h, pages), was);
        assert!(
            h.app
                .session
                .annotations()
                .items()
                .iter()
                .all(|a| !a.orphaned)
        );
    };
    check(&mut h, &[("the cat sat", Pink)]);
    for was in &was {
        h.press(UNDO.0, UNDO.1);
        check(&mut h, was);
    }
    for was in was.iter().rev().skip(1) {
        h.press(REDO.0, REDO.1);
        check(&mut h, was);
    }
    h.press(REDO.0, REDO.1);
    check(&mut h, &[("the cat sat", Pink)]);
}

#[test]
fn undo_passes_over_what_a_pdf_no_longer_has_until_it_is_back() {
    use HighlightColour::{Pink, Yellow};
    let before = TextEngine::new(&[&[CAT_LINE], &["a dog ran"]]);
    let (mut h, _dir) = opened_with(before, quoted_dog(1), false);
    answered(&mut h);
    let dog = h.id(0);
    let cat = h.app.session.annotations_mut().add(the_cat()).unwrap();
    h.app.session.look_again(false);
    answered(&mut h);
    h.app.session.set_colour(dog, Pink);
    h.app.session.remove(cat);
    let colour = |h: &Harness| h.app.session.annotations().get(dog).unwrap().colour;

    saved_again_with(&mut h, &[&["other words"], &["a dog ran"]]);
    h.press(UNDO.0, UNDO.1);
    answered(&mut h);
    assert_eq!(
        h.app.session.annotations().ids(),
        [dog],
        "brought back unseen"
    );
    assert_eq!(colour(&h), Some(Yellow), "the change before isn't undone");
    h.press(REDO.0, REDO.1);
    answered(&mut h);
    assert_eq!(colour(&h), Some(Pink));

    let pages: &[&[&str]] = &[&["a preface"], &[CAT_LINE], &["a dog ran"]];
    saved_again_with(&mut h, pages);
    // The colour first, as it was the last to change.
    step(&mut h, &[UNDO, UNDO]);
    let on = [("dog", Yellow), ("the cat", Yellow)];
    assert_eq!(words_in(&h, pages), on.map(|(on, c)| (on.to_owned(), c)));
}

/// Those would otherwise be looked for one after the other, in all of the
/// document or beside every highlight there is.
#[test]
fn what_undo_passes_over_is_looked_for_once_with_the_reload() {
    const PAGES: usize = 60;
    for unreadable in [false, true] {
        let pages: Vec<&[&str]> = vec![&["a dog ran"]; PAGES];
        let (mut h, _dir) = opened_with(TextEngine::new(&pages), quoted_dog(0), false);
        for page in 1..20 {
            h.app.session.annotations_mut().add(quoted_dog(page));
        }
        answered(&mut h);
        for word in ["one", "two", "six", "ten", "red", "tan", "sky", "sea"] {
            let id = h
                .app
                .session
                .annotations_mut()
                .add(quoted_on(30, 0..3, ("", word, "")));
            h.app.session.remove(id.unwrap());
        }
        let after = TextEngine::new(&pages);
        let after = if unreadable {
            after.unreadable(&[40])
        } else {
            after
        };
        h.reload(Arc::new(after.clone()), recompiled_key());
        answered(&mut h);
        let read = after.calls();
        // Each at its place and the pages beside it, and one time all.
        assert!(read < 28 * 3 + PAGES + 10, "{read} page reads");
        h.press(UNDO.0, UNDO.1);
        answered(&mut h);
        let read = after.calls() - read;
        assert!(read < 20 * 3 + 10, "{read} page reads for undo");
        assert_eq!(
            h.app.session.annotations().items().len(),
            19,
            "undone the last seen"
        );
    }
}

/// The search for text that has moved doesn't find every text that is
/// still in its place: not every match of one that overlaps itself, nor a
/// hyphen at the end of a line.
#[test]
fn undo_keeps_a_highlight_that_never_moved() {
    let cases: [(&[&str], std::ops::Range<usize>); 4] = [
        (&["a banana split"], 5..8),
        (&["row 0 0 0 0 end"], 6..9),
        (&["a line with an exam-", "ple of it"], 7..20),
        (&["a plain line of words"], 2..7),
    ];
    for (lines, on) in cases {
        // More than a quote has of what is after it.
        let far: &[&str] = &["a page in between, with all of the neighbours"];
        let before = TextEngine::new(&[lines, far, &["a dog ran"]]);
        let (mut h, _dir) = opened_with(before, quoted_dog(2), false);
        answered(&mut h);
        let made = Annotation::new(
            Caret {
                page: 0,
                char: on.start,
            },
            Caret {
                page: 0,
                char: on.end,
            },
            HighlightColour::Yellow,
        );
        let id = h.app.session.annotations_mut().add(made).unwrap();
        h.app.session.look_again(false);
        answered(&mut h);
        h.app.session.set_colour(id, HighlightColour::Pink);
        // The one on "dog" is to be searched for.
        saved_again_with(&mut h, &[lines, far, &["nothing here"]]);
        for (key, colour) in [
            (UNDO, HighlightColour::Yellow),
            (REDO, HighlightColour::Pink),
        ] {
            step(&mut h, &[key]);
            let item = h.app.session.annotations().get(id).unwrap();
            assert_eq!(item.colour, Some(colour), "{lines:?}");
            assert!(!item.orphaned, "{lines:?}: hidden");
        }
    }
}

#[test]
fn a_highlight_deleted_inside_another_is_undone_where_it_moved() {
    use HighlightColour::{Pink, Yellow};
    let line = "and then the cat sat on the mat until the day was done";
    let outer = quoted_on(0, 9..20, ("and then ", "the cat sat", " on the mat"));
    let (mut h, _dir) = opened_with(TextEngine::new(&[&[line]]), outer, false);
    answered(&mut h);
    let on = |char| Caret { page: 0, char };
    let inner = h
        .app
        .session
        .annotations_mut()
        .add(Annotation::new(on(13), on(16), Pink));
    h.app.session.look_again(false);
    answered(&mut h);
    h.app.session.remove(inner.unwrap());
    let pages: &[&[&str]] = &[&["a preface"], &[line]];
    saved_again_with(&mut h, pages);
    step(&mut h, &[UNDO]);
    let on = [("the cat sat", Yellow), ("cat", Pink)];
    assert_eq!(words_in(&h, pages), on.map(|(on, c)| (on.to_owned(), c)));
}

#[test]
fn a_highlight_undone_and_redone_during_the_search_gets_its_quote() {
    let before = TextEngine::new(&[&[CAT_LINE], &["a dog ran"]]);
    let (mut h, _dir) = opened_with(before, quoted_dog(1), false);
    h.until(|h| !h.app.session.is_looking());
    let rebuilt = TextEngine::new(&[&[CAT_LINE, "on"], &["a dog ran"]]).gated();
    h.reload(Arc::new(rebuilt.clone()), recompiled_key());
    h.app.session.annotations_mut().add(the_cat());
    h.app.session.look_again(false);
    h.press(UNDO.0, UNDO.1);
    h.press(REDO.0, REDO.1);
    rebuilt.open_gate();
    h.until(|h| !h.app.session.is_looking());
    assert_eq!(quotes(&h)[1].as_deref(), Some("the cat"));
    rebuilt_with_the_cat_on_page_two(&mut h);
    assert_eq!(places(&h), [((2, 2), false), ((1, 0), false)]);
}

/// The highlights it opened with are from the contents before, and the
/// one made since is not.
#[test]
fn a_highlight_made_during_the_search_gets_its_quote_at_the_next_start() {
    let pages: &[&[&str]] = &[&[CAT_LINE, "on"], &["a dog ran"]];
    let gated = TextEngine::new(pages).gated();
    let (mut h, dir) = opened_after_a_lost_save(&gated, quoted_dog(1));
    h.app.session.annotations_mut().add(the_cat());
    h.app.save_now();
    gated.open_gate();
    drop(h);
    let mut h = text_opened_from(&TextEngine::new(pages), &Store::at(dir.path()));
    h.until(|h| !h.app.session.is_looking());
    assert_eq!(quotes(&h)[1].as_deref(), Some("the cat"));
    assert!(!edited_on_disk(&mut h, &dir));
    rebuilt_with_the_cat_on_page_two(&mut h);
    assert_eq!(places(&h), [((2, 2), false), ((1, 0), false)]);
}

/// With a page that stays broken, the document counts as edited at each
/// start: what is made in it is in its text all the same.
#[test]
fn a_highlight_made_beside_unread_pages_gets_its_quote_at_the_next_start() {
    let pages: &[&[&str]] = &[&[CAT_LINE], &["a dog ran"], &["end"], &["broken"]];
    let engine = TextEngine::new(pages).unreadable(&[3]);
    // Its text went, so all of the pages are tried.
    let gone = quoted_on(1, 0..4, ("", "gone", ""));
    let (mut h, dir) = opened_after_a_lost_save(&engine, gone);
    h.until(|h| !h.app.session.is_looking());
    assert!(edited(&h), "with a page that was missed");
    h.app.session.annotations_mut().add(the_cat());
    h.app.save_now();
    drop(h);
    let mut h = text_opened_from(&engine, &Store::at(dir.path()));
    assert!(edited(&h));
    h.until(|h| !h.app.session.is_looking());
    assert_eq!(quotes(&h)[1].as_deref(), Some("the cat"));
}

/// One without a quote whose place is from the contents before takes none
/// from the text there is: not with the next highlight that is made, nor
/// at a later start.
#[test]
fn a_place_from_older_contents_never_gets_a_quote() {
    let engine = TextEngine::new(&[&["a dog sat"], &["the cat ran"]]);
    let (mut h, dir) = opened_after_a_lost_save(&engine, the_cat());
    h.until(|h| !h.app.session.is_looking());
    h.app.session.annotations_mut().add(Annotation::new(
        Caret { page: 1, char: 0 },
        Caret { page: 1, char: 7 },
        HighlightColour::Yellow,
    ));
    h.app.session.look_again(false);
    h.until(|h| !h.app.session.is_looking());
    assert_eq!(quotes(&h), [None, Some("the cat".to_owned())]);
    assert!(!edited_on_disk(&mut h, &dir));
    drop(h);
    let mut h = text_opened_from(&engine, &Store::at(dir.path()));
    h.until(|h| !h.app.session.is_looking());
    assert_eq!(quotes(&h), [None, Some("the cat".to_owned())]);
}

/// The window has the text it was made over: the quote waits for no
/// thread, which may be searching when the document is built anew.
#[test]
fn a_highlight_has_its_quote_as_soon_as_it_is_made() {
    let engine = TextEngine::new(&[&[CAT_LINE], &["a dog"], &["one more"]]).gated();
    engine.open_gate();
    let mut h = searching(&engine);
    let known =
        |h: &Harness, page| matches!(h.app.session.texts().get(page), PageTextState::Known(_));
    h.until(|h| known(h, 0));
    assert!(!known(&h, 1), "out of view");
    select_the_cat(&mut h);
    h.until(|h| known(h, 1));
    h.app.session.forget_on_thread(0);
    engine.close_gate();
    highlight_the_cat(&mut h);
    assert_eq!(quotes(&h), [Some("the cat".to_owned())]);
    let quote = h.app.session.annotations().items()[0]
        .quote
        .clone()
        .unwrap();
    // Resized, too: at the latest when the document changes.
    let end = h.app.select.handles[1].expect("the end's handle shows");
    let step = screen_pos(&h, 0, 126.0, 95.0).x - screen_pos(&h, 0, 114.0, 95.0).x;
    h.drag(end, vec2(step, 0.0));
    rebuilt_with_the_cat_on_page_two(&mut h);
    assert_eq!(quotes(&h), [Some("the cat s".to_owned())]);
    assert_eq!(places(&h), [((1, 0), false)]);
    // The thread would have given it the same.
    engine.open_gate();
    let mut h = searching(&engine);
    h.app.session.forget_texts();
    h.app.session.annotations_mut().add(the_cat());
    h.app.session.look_again(false);
    assert_eq!(quotes(&h), [None], "the text is not at hand");
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    assert_eq!(h.app.session.annotations().items()[0].quote, Some(quote));
}

/// A document whose highlights on "the cat", with a note, and on "dog"
/// were deleted, in that order, and which was then rebuilt as `engine`.
fn rebuilt_after_two_deletions(engine: &TextEngine) -> (Harness, tempfile::TempDir) {
    let before = TextEngine::new(&[&[CAT_LINE], &["a dog ran"], &["end"]]);
    let cat = Annotation {
        note: Some(noido_core::Note::new("on the cat")),
        ..quoted_on(0, 0..7, ("", "the cat", " sat on the mat"))
    };
    let (mut h, dir) = opened_with(before, cat, false);
    h.app.session.annotations_mut().add(dog_after_the_cat());
    h.until(|h| !h.app.session.is_looking());
    h.app.session.remove(h.app.session.annotations().ids()[0]);
    h.app.session.remove(h.app.session.annotations().ids()[0]);
    h.reload(Arc::new(engine.clone()), recompiled_key());
    (h, dir)
}

/// Those deletions' document with a page in front.
fn with_a_preface() -> TextEngine {
    TextEngine::new(&[&["preface"], &[CAT_LINE], &["a dog ran"], &["end"]])
}

#[test]
fn each_step_back_after_a_reload_brings_its_highlight_back() {
    let (cat, dog) = (((1, 0), false), ((2, 2), false));
    let (mut h, dir) = rebuilt_after_two_deletions(&with_a_preface());
    step(&mut h, &[UNDO]);
    assert_eq!(places(&h), [dog]);
    step(&mut h, &[UNDO]);
    assert_eq!(places(&h), [cat, dog]);
    assert!(
        h.app.session.annotations().items()[0].note.is_some(),
        "without its note"
    );
    // The steps forward are still there, and then those back again.
    step(&mut h, &[REDO]);
    assert_eq!(places(&h), [dog]);
    step(&mut h, &[REDO]);
    assert_eq!(places(&h), []);
    step(&mut h, &[UNDO, UNDO]);
    assert_eq!(places(&h), [cat, dog]);
    assert!(!edited_on_disk(&mut h, &dir));
}

#[test]
fn a_step_back_after_a_reload_passes_over_an_orphan() {
    let gone = TextEngine::new(&[&["preface"], &[CAT_LINE], &["end"]]);
    let (mut h, _dir) = rebuilt_after_two_deletions(&gone);
    step(&mut h, &[UNDO]);
    assert_eq!(places(&h), [((1, 0), false)]);
    step(&mut h, &[UNDO]);
    assert_eq!(places(&h), [((1, 0), false)]);
}

/// Whatever comes while the answer to the first step is on its way.
#[test]
fn steps_before_the_answer_to_the_last_one_lose_nothing() {
    let (cat, dog) = (((1, 0), false), ((2, 2), false));
    let engine = with_a_preface().gated();
    let (mut h, _dir) = rebuilt_after_two_deletions(&engine);
    h.press(UNDO.0, UNDO.1);
    h.press(UNDO.0, UNDO.1);
    h.press(REDO.0, REDO.1);
    engine.open_gate();
    step(&mut h, &[]);
    assert_eq!(places(&h), [dog]);
    step(&mut h, &[UNDO]);
    assert_eq!(places(&h), [cat, dog]);
}

/// A change of colour asks for nothing, and is not what the press before it
/// was to undo.
#[test]
fn a_colour_changed_before_the_answer_leaves_the_steps() {
    use HighlightColour::{Pink, Yellow};
    let before = TextEngine::new(&[&[CAT_LINE], &["a dog ran"], &["end"]]);
    let cat = quoted_on(0, 0..7, ("", "the cat", " sat on the mat"));
    let (mut h, _dir) = opened_with(before, cat, false);
    let dog = h
        .app
        .session
        .annotations_mut()
        .add(dog_after_the_cat())
        .unwrap();
    answered(&mut h);
    h.app.session.remove(h.app.session.annotations().ids()[0]);
    let engine = with_a_preface().gated();
    h.reload(Arc::new(engine.clone()), recompiled_key());
    h.press(UNDO.0, UNDO.1);
    assert!(h.app.session.set_colour(dog, Pink));
    engine.open_gate();
    step(&mut h, &[]);
    let pages: &[&[&str]] = &[&["preface"], &[CAT_LINE], &["a dog ran"], &["end"]];
    let on = |words: &str, colour| (words.to_owned(), colour);
    assert_eq!(words_in(&h, pages), [on("dog", Pink)]);
    step(&mut h, &[UNDO]);
    assert_eq!(words_in(&h, pages), [on("dog", Yellow)]);
    step(&mut h, &[UNDO]);
    assert_eq!(
        words_in(&h, pages),
        [on("the cat", Yellow), on("dog", Yellow)]
    );
}

/// The text of a deleted highlight stays gone through two new versions, or
/// more. With `again`, there is another highlight on the same words, which
/// is looked for in its place.
#[test]
fn a_deleted_highlight_does_not_come_back_on_other_words() {
    let with: &[&[&str]] = &[&[CAT_LINE], &["a dog ran"], &["end"]];
    let without: &[&[&str]] = &[&["some other line of words"], &["a dog ran"], &["end"]];
    for again in [false, true] {
        for versions in 1..4 {
            let cat = Annotation {
                note: Some(noido_core::Note::new("on the cat")),
                ..quoted_on(0, 0..7, ("", "the cat", " sat on the mat"))
            };
            let bare = Annotation {
                note: None,
                ..cat.clone()
            };
            let (mut h, _dir) = opened_with(TextEngine::new(with), cat, false);
            answered(&mut h);
            h.app.session.remove(h.app.session.annotations().ids()[0]);
            if again {
                h.app.session.annotations_mut().add(bare);
            }
            for _ in 0..versions {
                saved_again_with(&mut h, without);
            }
            let case = format!("again {again}, {versions} versions");
            step(&mut h, &[UNDO, UNDO]);
            let shown = |h: &Harness| {
                h.app
                    .session
                    .annotations()
                    .items()
                    .iter()
                    .any(|a| !a.orphaned)
            };
            assert!(!shown(&h), "{case}: on other words");
            saved_again_with(&mut h, with);
            step(&mut h, &[UNDO, UNDO]);
            let items = h.app.session.annotations().items();
            assert_eq!(items.len(), 1, "{case}");
            assert!(items[0].note.is_some() && !items[0].orphaned, "{case}");
        }
    }
}

/// The new one asks for its quote, and the answer to that is for the steps
/// too. The press before it is dropped: it isn't to undo the new one.
#[test]
fn a_highlight_made_before_the_answer_leaves_the_steps() {
    let (cat, dog) = (((1, 0), false), ((2, 2), false));
    let engine = with_a_preface().gated();
    let (mut h, _dir) = rebuilt_after_two_deletions(&engine);
    h.press(UNDO.0, UNDO.1);
    h.app.session.annotations_mut().add(Annotation::new(
        Caret { page: 0, char: 0 },
        Caret { page: 0, char: 7 },
        HighlightColour::Green,
    ));
    h.app.session.look_again(false);
    engine.open_gate();
    step(&mut h, &[]);
    assert_eq!(places(&h), [((0, 0), false)]);
    step(&mut h, &[UNDO]);
    assert_eq!(places(&h), []);
    step(&mut h, &[UNDO]);
    assert_eq!(places(&h), [dog]);
    step(&mut h, &[UNDO]);
    assert_eq!(places(&h), [cat, dog]);
}

/// The lists around a new highlight have the others where they are now.
#[test]
fn a_highlight_made_after_a_step_back_can_be_undone_and_redone() {
    let (cat, dog) = (((1, 0), false), ((2, 2), false));
    let (mut h, dir) = rebuilt_after_two_deletions(&with_a_preface());
    step(&mut h, &[UNDO]);
    h.app.session.annotations_mut().add(Annotation::new(
        Caret { page: 0, char: 0 },
        Caret { page: 0, char: 7 },
        HighlightColour::Green,
    ));
    h.app.session.look_again(false);
    step(&mut h, &[UNDO]);
    assert_eq!(places(&h), [dog]);
    step(&mut h, &[UNDO]);
    assert_eq!(places(&h), [cat, dog]);
    step(&mut h, &[REDO, REDO]);
    assert_eq!(places(&h), [dog, ((0, 0), false)]);
    assert_eq!(quotes(&h)[1].as_deref(), Some("preface"));
    assert!(!edited_on_disk(&mut h, &dir));
}

/// Undo leaves the cards as the reader left them, each on its own note:
/// also from a list whose highlights moved to one from before that.
#[test]
fn a_step_back_after_a_reload_keeps_each_card_with_its_note() {
    let before = TextEngine::new(&[&[CAT_LINE], &["a dog ran"], &["end"]]);
    let noted = |highlight, text| Annotation {
        note: Some(noido_core::Note::new(text)),
        ..highlight
    };
    let cat = noted(
        quoted_on(0, 0..7, ("", "the cat", " sat on the mat")),
        "cat",
    );
    let (mut h, _dir) = opened_with(before, cat, false);
    h.app
        .session
        .annotations_mut()
        .add(noted(dog_after_the_cat(), "dog"));
    let end = quoted_on(2, 0..3, ("done a dog ran ", "end", ""));
    h.app.session.annotations_mut().add(noted(end, "end"));
    h.until(|h| !h.app.session.is_looking());
    h.app.session.remove(h.app.session.annotations().ids()[2]);
    h.app.session.remove(h.app.session.annotations().ids()[1]);
    h.reload(Arc::new(with_a_preface()), recompiled_key());
    step(&mut h, &[UNDO]);
    h.app.session.set_card(
        h.app.session.annotations().ids()[0],
        Some([300.0, 200.0]),
        None,
    );
    step(&mut h, &[UNDO]);
    let sizes: Vec<_> = h
        .app
        .session
        .annotations()
        .items()
        .iter()
        .map(|a| a.note.as_ref().unwrap().size)
        .collect();
    assert_eq!(sizes, [Some([300.0, 200.0]), None, None]);
}

/// What isn't in the text is looked for once, not again for each step
/// that has it in its list.
#[test]
fn steps_after_a_reload_search_no_more_for_an_orphan() {
    let pages: Vec<[&str; 1]> = vec![["a dog ran"]; 60];
    let pages: Vec<&[&str]> = pages.iter().map(|page| &page[..]).collect();
    let (mut h, _dir) = opened_with(TextEngine::new(&pages), quoted_dog(0), false);
    h.app
        .session
        .annotations_mut()
        .add(quoted_on(3, 0..5, ("", "xyzzy", "")));
    for colour in [HighlightColour::Green, HighlightColour::Blue] {
        h.app
            .session
            .set_colour(h.app.session.annotations().ids()[0], colour);
    }
    h.app
        .session
        .annotations_mut()
        .add(quoted_on(7, 0..4, ("", "else", "")));
    h.app.session.remove(h.app.session.annotations().ids()[2]);
    let after = TextEngine::new(&pages);
    h.reload(Arc::new(after.clone()), recompiled_key());
    let mut read = 0;
    // Each step, and whether it brings something new.
    let steps = [
        (UNDO, true),
        (UNDO, false),
        (UNDO, false),
        (REDO, false),
        (REDO, false),
    ];
    for (n, (key, new)) in steps.into_iter().enumerate() {
        step(&mut h, &[key]);
        let before = std::mem::replace(&mut read, after.calls());
        let reads = read - before;
        assert_eq!(reads >= 60, new, "step {n}: {reads} page reads");
        assert!(new || reads < 10, "step {n}: {reads} page reads");
        let gone = places(&h).iter().filter(|(_, orphaned)| *orphaned).count();
        assert_eq!(gone, 1, "step {n}");
    }
}

/// What is made and undone after the search has nothing to do with the
/// pages that it missed: they are for the next start to try.
#[test]
fn undo_beside_unread_pages_reads_no_more_and_keeps_what_was_missed() {
    let mut pages: Vec<&[&str]> = vec![&["a dog ran"]; 40];
    pages[30] = &["so the cat sat on the mat"];
    let engine = TextEngine::new(&pages).unreadable(&[30]);
    let (mut h, dir) = opened_after_a_lost_save(&engine, quoted_cat());
    h.until(|h| !h.app.session.is_looking());
    assert_eq!(places(&h), [((0, 0), true)]);
    h.app.session.annotations_mut().add(quoted_dog(1));
    h.app.session.remove(h.app.session.annotations().ids()[1]);
    for (key, count) in [(UNDO, 2), (UNDO, 1), (REDO, 2)] {
        let read = engine.calls();
        step(&mut h, &[key]);
        assert_eq!(h.app.session.annotations().items().len(), count);
        let read = engine.calls() - read;
        assert!(read < 10, "{read} page reads");
        let slot = h.app.session.slot().unwrap();
        assert_eq!(slot.unread_pages(), [30]);
    }
    h.app.save_now();
    drop(h);
    let mut h = text_opened_from(&TextEngine::new(&pages), &Store::at(dir.path()));
    h.until(|h| !h.app.session.is_looking());
    assert_eq!(places(&h), [((30, 3), false), ((1, 2), false)]);
    assert!(!edited_on_disk(&mut h, &dir));
}

#[test]
fn a_reload_without_annotations_has_nothing_to_look_for() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h =
        Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
    h.reload(Arc::new(BlankEngine), recompiled_key());
    assert!(!h.app.session.slot().unwrap().edited());
}

#[test]
fn a_resized_highlight_gets_a_quote_for_its_new_range() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    h.frames(1, vec![]);
    let end = h.app.select.handles[1].expect("the end's handle shows");
    let step = screen_pos(&h, 0, 126.0, 95.0).x - screen_pos(&h, 0, 114.0, 95.0).x;
    h.drag(end, vec2(step, 0.0));
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items()[0].span().1.char, 9);
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    assert_eq!(quotes(&h), vec![Some("the cat s".to_owned())]);
}

#[test]
fn undo_to_a_list_without_a_quote_fills_it_again() {
    let (mut h, engine) = selecting_gated();
    highlight_the_cat(&mut h);
    highlight_on_the(&mut h);
    engine.open_gate();
    h.until(|h| {
        h.app
            .session
            .annotations()
            .items()
            .iter()
            .all(|i| i.quote.is_some())
    });
    // The list before the second highlight was kept without a quote.
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.until(|h| h.app.session.annotations().items().len() == 1 && !h.app.session.is_looking());
    assert_eq!(quotes(&h), vec![Some("the cat".to_owned())]);
}
