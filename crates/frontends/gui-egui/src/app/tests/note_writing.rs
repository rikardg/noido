use super::*;

/// Its page was shown while it could still be read.
#[test]
fn text_that_can_not_be_read_is_asked_for_once_for_a_new_note() {
    let (mut h, _) = selecting();
    let pages: [&[&str]; 3] = [&["the cat sat", "on the mat"], &["a dog"], &["one more"]];
    let gone = TextEngine::new(&pages).unreadable(&[0, 1, 2]);
    h.app.read_text(
        Arc::new(gone.clone()),
        PdfBytes::default(),
        noido_render::Transforms::default(),
    );
    let shown = TextEngine::new(&pages).text(0).unwrap();
    let shown = Arc::new(noido_text::PageText::new(shown));
    h.app.session.put_text(0, shown);
    begin_note_at_the_cat(&mut h, "x");
    let calls = gone.calls();
    assert!(calls > 0, "never asked");
    for _ in 0..20 {
        keep_typing(&mut h, CardId::New, 1);
        answered(&mut h);
    }
    assert_eq!(gone.calls(), calls, "asked again");
    let draft = h.app.session.draft().unwrap();
    assert_eq!(draft.spot().unwrap().quote, None);
}

/// The new version came before there was a quote: one taken from it could
/// be of any text.
#[test]
fn a_new_note_takes_no_quote_from_a_later_version() {
    let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"]]);
    let mut h = searching(&engine.clone().gated_pages(&[1]));
    h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
    begin_note_unread(&mut h, "x");
    let moved = TextEngine::new(&[&["so the cat sat", "on the mat"], &["a dog"]]);
    h.reload(Arc::new(moved), recompiled_key());
    answered(&mut h);
    let spot = h.app.session.draft().unwrap().spot().unwrap();
    assert_eq!((spot.quote, spot.old_place), (None, true));
    write_and_leave(&mut h, "y");
    answered(&mut h);
    assert_eq!(quotes(&h), [None]);
}

#[test]
fn a_new_note_being_written_follows_its_text_through_a_reload() {
    for typed in ["", "here"] {
        let (mut h, _) = selecting();
        begin_note_at_the_cat(&mut h, typed);
        let from = drafted_at(&h);
        let moved =
            TextEngine::new(&[&["so the cat sat", "on the mat"], &["a dog"], &["one more"]]);
        h.reload(Arc::new(moved), recompiled_key());
        assert!(
            h.app.session.annotations().items().is_empty(),
            "written already"
        );
        // A window closed now loses nothing.
        let saved = h.app.session.whole_state().unwrap_or_default().annotations;
        assert_eq!(saved.len(), typed.len().min(1));
        assert!(saved.iter().all(|note| note.quote.is_some()), "no quote");
        answered(&mut h);
        let at = drafted_at(&h);
        assert_eq!((at.part, at.char), (0, from.char + 3), "{typed:?}");
        let draft = h.app.session.draft().unwrap();
        assert_eq!(draft.text, typed);
        assert!(
            h.app.session.annotations().items().is_empty(),
            "written already"
        );
    }
}

#[test]
fn a_new_note_written_through_a_reload_is_one_step_to_undo() {
    let (mut h, _) = selecting();
    begin_note_at_the_cat(&mut h, "here");
    let from = drafted_at(&h);
    let moved = TextEngine::new(&[&["so the cat sat", "on the mat"], &["a dog"], &["one more"]]);
    h.reload(Arc::new(moved), recompiled_key());
    answered(&mut h);
    let app = &mut h.app;
    assert!(app.cards.commit(&mut app.session).changed);
    h.frames(1, vec![]);
    answered(&mut h);
    assert_eq!(places(&h), [((0, from.char + 3), false)]);
    assert_eq!(note_text(&h, 0).as_deref(), Some("here"));
    assert!(h.app.session.annotations_mut().undo());
    assert!(h.app.session.annotations().items().is_empty());
    assert!(!h.app.session.annotations_mut().undo());
}

/// Written before the answer, it is looked for as any other.
#[test]
fn a_new_note_finished_before_the_answer_follows_its_text() {
    let (mut h, _) = selecting();
    begin_note_at_the_cat(&mut h, "here");
    let from = drafted_at(&h);
    let moved = cat_further_on();
    h.reload(Arc::new(moved.clone()), recompiled_key());
    let app = &mut h.app;
    assert!(app.cards.commit(&mut app.session).changed);
    moved.open_gate();
    h.frames(1, vec![]);
    answered(&mut h);
    assert_eq!(places(&h), [((0, from.char + 3), false)]);
}

// A note being written while the document is read again (#460).

/// "the cat sat" on page 0, three characters further on than in
/// [`selecting`], unread until its gate opens.
fn cat_further_on() -> TextEngine {
    TextEngine::new(&[&["so the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated()
}

/// No cat anywhere.
fn no_cat() -> TextEngine {
    TextEngine::new(&[&["nothing", "of it"], &["is"], &["left"]]).gated()
}

/// Has the new version come and read, with a letter typed in each frame.
fn reload_while_typing(h: &mut Harness, engine: &TextEngine, key: DocKey, card: impl Which) {
    h.bring(Arc::new(engine.clone()), PdfBytes::from(vec![1]), key);
    keep_typing(h, card, 4);
    engine.open_gate();
    let deadline = std::time::Instant::now() + Harness::UNTIL;
    while h.app.session.is_looking()
        || !matches!(h.app.session.texts().get(0), PageTextState::Known(_))
    {
        assert!(std::time::Instant::now() < deadline, "never read");
        std::thread::sleep(std::time::Duration::from_millis(5));
        keep_typing(h, card, 1);
    }
    keep_typing(h, card, 4);
}

/// A note at the cat whose card is written in: a new one or one there was,
/// in a window and with notes shown or not. Where the card is, by name.
fn written_cards() -> Vec<(String, Harness, CardId)> {
    let mut all = Vec::new();
    for (size, fit) in [
        (vec2(700.0, 1000.0), egui::Key::W),
        (vec2(1600.0, 1000.0), egui::Key::F),
    ] {
        for shown in [false, true] {
            for new in [false, true] {
                let (mut h, _) = selecting();
                h.size = size;
                h.press(fit, Modifiers::NONE);
                h.frames(2, vec![]);
                if shown {
                    showing(&mut h);
                }
                let card = if new {
                    begin_note_at_the_cat(&mut h, "new");
                    CardId::New
                } else {
                    let index = add_spot(&mut h, 0, 4, "old");
                    h.app.session.look_again(false);
                    answered(&mut h);
                    if !shown {
                        open_card(&mut h, index);
                    }
                    type_in(&mut h, index, "er");
                    index.into()
                };
                let name = format!("{size:?}, all shown: {shown}, new: {new}");
                all.push((name, h, card));
            }
        }
    }
    all
}

#[test]
fn what_is_typed_through_a_reload_goes_into_the_note() {
    for (name, mut h, card) in written_cards() {
        let (before, icon) = (card_rect_of(&h, card), icon_of(&h, card));
        let engine = cat_further_on();
        h.bring(
            Arc::new(engine.clone()),
            PdfBytes::default(),
            recompiled_key(),
        );
        keep_typing(&mut h, card, 3);
        let unread = card_rect_of(&h, card);
        assert_eq!(unread.min, before.min, "{name}: moved too early");
        assert_eq!(unread.width(), before.width(), "{name}");
        reload_while_typing(&mut h, &engine, new_version(), card);
        // With its text, as far as that moved.
        let by = icon_of(&h, card).min - icon.min;
        assert!(by.x > 10.0, "{name}: {by:?}");
        assert_eq!(h.app.cards.held, None, "{name}");
        let moved = card_rect_of(&h, card).min - before.min;
        // In a margin only the height on the page is the icon's.
        let beside = before.min.x >= page_on_screen(&h, 0).max.x;
        let expected = if beside { vec2(0.0, by.y) } else { by };
        assert!((moved - expected).length() < 1.0, "{name}: {moved:?}");
        // Esc writes it.
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(h.app.session.draft(), None, "{name}");
        let text = note_text(&h, 0).unwrap();
        assert!(text.ends_with("ddd"), "{name}: {text}");
    }
}

#[test]
fn a_letter_typed_between_two_changes_in_a_row_is_kept() {
    let (mut h, _) = selecting();
    begin_note_at_the_cat(&mut h, "one");
    let at = card_rect_of(&h, CardId::New).min;
    change_twice(&mut h, |h| {
        keep_typing(h, CardId::New, 2);
        assert_eq!(card_rect_of(h, CardId::New).min, at);
    });
    keep_typing(&mut h, CardId::New, 1);
    assert_eq!(h.app.session.draft().unwrap().text, "oneddd");
}

#[test]
fn the_cursor_and_the_selection_stay_through_a_reload() {
    let (mut h, _) = selecting();
    begin_note_at_the_cat(&mut h, "abcd");
    h.press(egui::Key::ArrowLeft, Modifiers::NONE);
    h.press(egui::Key::ArrowLeft, Modifiers::SHIFT);
    let engine = cat_further_on();
    h.reload(Arc::new(engine.clone()), recompiled_key());
    h.frames(3, vec![]);
    engine.open_gate();
    answered(&mut h);
    h.frames(3, vec![]);
    // C is selected, and D after it.
    h.typed("x");
    assert_eq!(h.app.session.draft().unwrap().text, "abxd");
}

#[test]
fn half_composed_input_is_finished_after_a_reload() {
    let preedit = |text: &str| {
        Event::Ime(egui::ImeEvent::Preedit {
            text: text.into(),
            active_range_chars: None,
        })
    };
    let (mut h, _) = selecting();
    begin_note_at_the_cat(&mut h, "a");
    h.frames(1, vec![preedit("n")]);
    let engine = cat_further_on();
    h.reload(Arc::new(engine.clone()), recompiled_key());
    h.frames(1, vec![preedit("ni")]);
    engine.open_gate();
    answered(&mut h);
    h.frames(3, vec![]);
    h.frames(1, vec![Event::Ime(egui::ImeEvent::Commit("に".into()))]);
    assert_eq!(h.app.session.draft().unwrap().text, "aに");
}

/// Then the note is as any other whose text is gone.
#[test]
fn a_card_whose_text_is_gone_stays_until_the_note_is_done() {
    for (name, mut h, card) in written_cards() {
        let before = card_rect_of(&h, card).min;
        reload_while_typing(&mut h, &no_cat(), recompiled_key(), card);
        h.frames(30, vec![]);
        keep_typing(&mut h, card, 2);
        assert_eq!(card_rect_of(&h, card).min, before, "{name}");
        // In what is left of a smaller window.
        h.size = vec2(500.0, 400.0);
        h.frames(2, vec![]);
        keep_typing(&mut h, card, 2);
        let window = Rect::from_min_size(egui::Pos2::ZERO, h.size);
        assert!(window.contains(card_rect_of(&h, card).min), "{name}");
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        answered(&mut h);
        assert_eq!(hidden(&h), [true], "{name}");
        assert!(cards_drawn(&h).is_empty(), "{name}");
        let text = note_text(&h, 0).unwrap();
        assert!(text.ends_with("dd"), "{name}: {text}");
        // The text is back, and the note with it.
        let engine = cat_further_on();
        engine.open_gate();
        h.reload(Arc::new(engine), new_version());
        answered(&mut h);
        assert_eq!(places(&h), [((0, 7), false)], "{name}");
    }
}

#[test]
fn a_card_on_a_page_that_is_gone_stays_until_the_note_is_done() {
    let (mut h, _) = selecting();
    go_to(&mut h, 1);
    h.until(|h| matches!(h.app.session.texts().get(1), PageTextState::Known(_)));
    h.frames(2, vec![]);
    let index = add_spot(&mut h, 1, 2, "on the dog");
    h.app.session.look_again(false);
    answered(&mut h);
    open_card(&mut h, index);
    type_in(&mut h, index, "x");
    let shorter = TextEngine::new(&[&["the cat sat"]]).gated();
    reload_while_typing(&mut h, &shorter, recompiled_key(), index);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(hidden(&h), [true]);
    assert!(note_text(&h, index).unwrap().ends_with("dd"));
}

/// The reader didn't ask to go there.
#[test]
fn a_card_whose_text_moved_out_of_view_stays_until_that_is_in_view() {
    let (mut h, _) = selecting();
    begin_note_at_the_cat(&mut h, "x");
    let card = CardId::New;
    let before = card_rect_of(&h, card).min;
    let mut pages: Vec<&[&str]> = vec![&["another"]; 6];
    pages.push(&["the cat sat", "on the mat"]);
    pages.push(&["a dog"]);
    pages.push(&["one more"]);
    let engine = TextEngine::new(&pages).gated();
    reload_while_typing(&mut h, &engine, recompiled_key(), card);
    assert_eq!(drafted_at(&h).part, 6);
    assert_eq!(h.app.view.centre_page(), Some(0));
    assert_eq!(card_rect_of(&h, card).min, before);
    h.app.arrival = Some((Target::Page(6), true));
    h.until(|h| h.app.note_icons.len() == 1);
    h.frames(2, vec![]);
    assert_eq!(h.app.cards.held, None);
    let (at, icon) = (card_rect_of(&h, card), icon_of(&h, card));
    assert!((at.min.x - icon.min.x).abs() < 1.0, "{at:?} {icon:?}");
    keep_typing(&mut h, card, 2);
}

/// With no field on the screen there is no focus to keep.
#[test]
fn a_note_left_out_of_view_is_written_if_its_text_is_gone() {
    for new in [false, true] {
        let (mut h, _) = selecting();
        if new {
            begin_note_at_the_cat(&mut h, "x");
        } else {
            let index = add_spot(&mut h, 0, 4, "old");
            h.app.session.look_again(false);
            answered(&mut h);
            open_card(&mut h, index);
            type_in(&mut h, index, "x");
        }
        go_to(&mut h, 2);
        h.frames(3, vec![]);
        assert!(cards_drawn(&h).is_empty());
        let engine = no_cat();
        engine.open_gate();
        h.reload(Arc::new(engine), recompiled_key());
        assert_eq!(h.app.cards.held, None);
        answered(&mut h);
        h.frames(2, vec![]);
        answered(&mut h);
        assert_eq!(h.app.session.draft(), None);
        assert_eq!(hidden(&h), [true]);
        assert!(note_text(&h, 0).unwrap().contains('x'));
    }
}

/// The field has the focus and no draft yet, or is to get it when it is
/// first drawn.
#[test]
fn a_reload_just_as_writing_begins_leaves_the_card() {
    for first_drawn in [false, true] {
        let (mut h, _) = selecting();
        if first_drawn {
            highlight_the_cat(&mut h);
            h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
            h.app.select.clear();
            let app = &mut h.app;
            app.cards
                .write(app.session.annotations().ids()[0], &mut app.session);
            app.cards.focus = Some(app.session.annotations().ids()[0].into());
        } else {
            let index = add_spot(&mut h, 0, 4, "old");
            h.app.session.look_again(false);
            answered(&mut h);
            open_card(&mut h, index);
            let field = crate::notes::field_id(index.into());
            h.ctx.memory_mut(|m| m.request_focus(field));
            assert_eq!(h.app.session.draft(), None, "begun already");
        }
        let engine = cat_further_on();
        let bytes = PdfBytes::from(vec![1]);
        h.bring(Arc::new(engine.clone()), bytes, recompiled_key());
        if first_drawn {
            h.frames(1, vec![]);
            let icon = h.app.cards.held.unwrap().1.icon;
            let cat = caret_was_at_the_cats_end(&h);
            assert!((icon.min.x - cat).abs() < 1.0, "{icon:?} {cat}");
        } else {
            assert!(!d_is_a_shortcut(&mut h));
            assert_eq!(h.app.session.draft().unwrap().text, "oldd");
        }
        keep_typing(&mut h, 0, 3);
        engine.open_gate();
        answered(&mut h);
        keep_typing(&mut h, 0, 3);
    }
}

/// The page's text is there, and the rest is still being searched.
#[test]
fn a_card_opened_before_the_answer_stays_when_its_text_is_gone() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 4, "old");
    h.app.session.look_again(false);
    answered(&mut h);
    let text = noido_text::testing::page(&["the cat sat", "on the mat"]);
    let text = Arc::new(noido_text::PageText::new(text));
    let engine = no_cat();
    h.reload(Arc::new(engine.clone()), recompiled_key());
    // As if that page had not been edited yet.
    h.app.session.put_text(0, text);
    h.frames(1, vec![]);
    open_card(&mut h, index);
    type_in(&mut h, index, "x");
    assert!(h.app.session.is_looking(), "answered already");
    engine.open_gate();
    let deadline = std::time::Instant::now() + Harness::UNTIL;
    while h.app.session.is_looking() {
        assert!(std::time::Instant::now() < deadline, "never answered");
        std::thread::sleep(std::time::Duration::from_millis(5));
        keep_typing(&mut h, index, 1);
    }
    assert_eq!(hidden(&h), [true]);
    keep_typing(&mut h, index, 3);
}

/// Where "the cat" ends on page 0 of [`selecting`], on screen.
fn caret_was_at_the_cats_end(h: &Harness) -> f32 {
    screen_pos(h, 0, 72.0 + 7.0 * 6.0, 95.0).x
}

#[test]
fn a_note_finished_before_the_text_is_read_is_as_it_was_left() {
    for emptied in [false, true] {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 4, "old");
        h.app.session.look_again(false);
        answered(&mut h);
        open_card(&mut h, index);
        type_in(&mut h, index, "x");
        let engine = cat_further_on();
        h.reload(Arc::new(engine.clone()), recompiled_key());
        if emptied {
            h.press(egui::Key::A, Modifiers::COMMAND);
            h.press(egui::Key::Backspace, Modifiers::NONE);
            assert_eq!(h.app.session.draft().unwrap().text, "");
        }
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(cards_drawn(&h).is_empty(), "still there");
        engine.open_gate();
        answered(&mut h);
        h.frames(2, vec![]);
        if emptied {
            assert!(h.app.session.annotations().items().is_empty());
        } else {
            assert_eq!(places(&h), [((0, 7), false)]);
            assert!(note_text(&h, 0).unwrap().contains('x'));
        }
    }
}

/// Typed in each frame.
#[test]
fn a_note_being_written_in_markdown_stays_through_edits_of_the_file() {
    for (edited, gone, moved) in [
        (PARAGRAPHS.replace("are said", "are written"), false, false),
        (PARAGRAPHS.replace("A fox", "A red fox"), false, true),
        (PARAGRAPHS.replace("lazy", "idle"), true, false),
    ] {
        let bytes = markdown_bytes(PARAGRAPHS);
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = quoted_in(&bytes, &["lazy dog"], dir.path());
        let id = h.app.session.annotations().ids()[0];
        h.app.session.annotations_mut().set_note_text(id, "dog");
        h.until(|h| h.app.note_icons.len() == 1);
        open_card(&mut h, 0);
        type_in(&mut h, 0, "x");
        let before = card_rect_of(&h, 0).min;
        let bytes = markdown_bytes(&edited);
        let key = markdown_key(&bytes);
        h.bring(Arc::new(noido_session::AnyEngine::default()), bytes, key);
        keep_typing(&mut h, 0, 1);
        let deadline = std::time::Instant::now() + Harness::UNTIL;
        while h.app.session.is_looking() || (!gone && h.app.cards.held.is_some()) {
            assert!(std::time::Instant::now() < deadline, "never read");
            std::thread::sleep(std::time::Duration::from_millis(5));
            keep_typing(&mut h, 0, 1);
        }
        keep_typing(&mut h, 0, 3);
        assert_eq!(hidden(&h), [gone]);
        // Along with its words, on the same line.
        let by = card_rect_of(&h, 0).min - before;
        assert!(by.y.abs() < 1.0 && (by.x > 1.0) == moved, "{by:?}");
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(note_text(&h, 0).unwrap().ends_with("ddd"));
        assert_eq!(h.app.note_icons.is_empty(), gone);
    }
}

/// A preset can be changed in another window.
#[test]
fn a_note_being_written_stays_through_a_new_layout() {
    let bytes = markdown_bytes(PARAGRAPHS);
    let dir = tempfile::TempDir::new().unwrap();
    let (mut h, engines) = typeset_harness(&bytes, &feed(), PresetId::pocketbook(), dir.path());
    h.app
        .session
        .annotations_mut()
        .add(highlight_on(&bytes, "lazy dog"));
    let id = h.app.session.annotations().ids()[0];
    h.app.session.annotations_mut().set_note_text(id, "dog");
    h.app.session.look_again(false);
    answered(&mut h);
    h.until(|h| h.app.note_icons.len() == 1);
    open_card(&mut h, 0);
    type_in(&mut h, 0, "x");
    engines.shut(false);
    h.app.choose_preset(PresetId::a4());
    let deadline = std::time::Instant::now() + Harness::UNTIL;
    while !is_a4(&h) || h.app.cards.held.is_some() {
        assert!(std::time::Instant::now() < deadline, "never laid out");
        std::thread::sleep(std::time::Duration::from_millis(5));
        keep_typing(&mut h, 0, 1);
    }
    keep_typing(&mut h, 0, 3);
    assert_eq!(h.app.note_icons.len(), 1);
}

/// The card was scrolled away and back: its field has let go.
#[test]
fn a_card_nobody_writes_in_is_not_held() {
    for new in [false, true] {
        let (mut h, _) = selecting();
        let card = if new {
            begin_note_at_the_cat(&mut h, "x");
            CardId::New
        } else {
            let index = add_spot(&mut h, 0, 4, "old");
            h.app.session.look_again(false);
            answered(&mut h);
            open_card(&mut h, index);
            type_in(&mut h, index, "x");
            index.into()
        };
        go_to(&mut h, 2);
        h.frames(3, vec![]);
        assert!(cards_drawn(&h).is_empty());
        h.press(egui::Key::Home, Modifiers::NONE);
        h.frames(3, vec![]);
        assert_eq!(cards_drawn(&h).len(), 1);
        assert!(notes::draft_is(&h.app.session, card) && !focused_on(&h, card));
        let engine = no_cat();
        engine.open_gate();
        h.reload(Arc::new(engine), recompiled_key());
        answered(&mut h);
        h.frames(2, vec![]);
        answered(&mut h);
        assert!(cards_drawn(&h).is_empty(), "over the pages for good");
        assert_eq!(hidden(&h), [true]);
        assert!(note_text(&h, 0).unwrap().contains('x'));
    }
}

/// Its field lets go behind the page: after that nothing would close it.
#[test]
fn a_held_card_is_let_go_of_by_a_page_over_the_document() {
    for (name, mut h, card) in written_cards() {
        reload_while_typing(&mut h, &no_cat(), recompiled_key(), card);
        open_settings(&mut h);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(3, vec![]);
        answered(&mut h);
        assert!(h.app.settings_page.is_none());
        assert!(cards_drawn(&h).is_empty(), "{name}");
        assert_eq!(h.app.session.draft(), None, "{name}");
        assert_eq!(hidden(&h), [true], "{name}");
        assert!(note_text(&h, 0).unwrap().ends_with("dddd"), "{name}");
    }
}

/// Esc and the new version in the same frame.
#[test]
fn esc_closes_the_card_in_the_frame_of_a_reload() {
    let (mut h, _) = selecting();
    begin_note_at_the_cat(&mut h, "x");
    let engine = cat_further_on();
    let bytes = PdfBytes::from(vec![1]);
    h.bring(Arc::new(engine.clone()), bytes, recompiled_key());
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(h.app.session.draft(), None);
    engine.open_gate();
    answered(&mut h);
    assert_eq!(places(&h), [((0, 7), false)]);
}

/// Whatever is left of the window: the colours, the buttons and two lines
/// of the text.
#[test]
fn a_held_card_stays_where_it_can_be_written_in() {
    for (name, mut h, card) in written_cards() {
        let before = card_rect_of(&h, card);
        reload_while_typing(&mut h, &no_cat(), recompiled_key(), card);
        let full = h.size;
        let mut checked = |size: Vec2| {
            h.size = size;
            h.frames(3, vec![]);
            let c = controls_of(&h, card);
            let view = h.app.last_scroll.unwrap().inner;
            let what = format!("{name}, {size:?}: {:?} in {view:?}", c.card);
            assert!(c.card.min.x >= view.min.x, "{what}");
            assert!(c.card.max.x <= view.max.x + 0.5, "{what}");
            assert!(view.contains_rect(c.close), "{what}");
            let lines = view.intersect(c.text).height();
            assert!(lines >= c.text.height().min(24.0), "{what}");
            keep_typing(&mut h, card, 1);
        };
        for step in 0..60 {
            let less = step as f32 * 20.0;
            checked(vec2((full.x - less).max(420.0), full.y));
            checked(vec2(full.x, (full.y - less).max(240.0)));
        }
        checked(full);
        assert_eq!(card_rect_of(&h, card).min, before.min, "{name}");
    }
}

/// Scrolled half away it stays as it is; with a sliver left it comes back.
#[test]
fn a_held_card_cut_off_by_the_top_of_the_view_shows_enough_to_write_in() {
    for enough in [true, false] {
        let (mut h, _) = selecting();
        h.size = vec2(700.0, 1000.0);
        h.press(egui::Key::W, Modifiers::NONE);
        h.press(egui::Key::Home, Modifiers::NONE);
        // For its buttons and two lines, or not.
        let least = crate::notes::card_least_height(&h.ctx, 330.0, true);
        let left = if enough { least + 10.0 } else { 20.0 };
        let index = add_spot(&mut h, 0, 4, "old");
        assert!(h.app.session.set_card(index, Some([330.0, 200.0]), None));
        h.app.session.look_again(false);
        answered(&mut h);
        showing(&mut h);
        type_in(&mut h, index, "x");
        let view = h.app.last_scroll.unwrap().inner;
        let by = card_rect_of(&h, index).max.y - view.min.y - left;
        let at = away(&h);
        hover(&mut h, at);
        let (unit, source) = (egui::MouseWheelUnit::Point, MouseWheelSource::Wheel);
        h.frames(30, vec![wheel(unit, -by, source)]);
        assert!(focused_on(&h, index), "{left}: scrolled out");
        let before = card_rect_of(&h, index);
        assert!((before.max.y - view.min.y - left).abs() < 1.0, "{before:?}");
        reload_while_typing(&mut h, &no_cat(), recompiled_key(), index);
        let now = card_rect_of(&h, index);
        if enough {
            assert_eq!(now, before);
        } else {
            assert!(view.contains_rect(now), "{now:?}");
        }
    }
}

/// The new page is read before the rest of the text: its icon is at the
/// old place in it for a while.
#[test]
fn a_card_waits_for_the_answer_though_its_page_is_read() {
    for (name, mut h, card) in written_cards() {
        let before = card_rect_of(&h, card).min;
        let page = ["at first", "the cat sat", "on the mat"];
        let engine = TextEngine::new(&[&page, &["a dog"], &["one more"]]).gated();
        h.bring(
            Arc::new(engine.clone()),
            PdfBytes::from(vec![1]),
            recompiled_key(),
        );
        keep_typing(&mut h, card, 1);
        let text = noido_text::testing::page(&page);
        let text = Arc::new(noido_text::PageText::new(text));
        h.app.session.put_text(0, text);
        keep_typing(&mut h, card, 3);
        assert_eq!(h.app.note_icons.len(), 1, "{name}");
        assert!(h.app.session.is_looking(), "{name}: answered");
        assert!(h.app.cards.held.is_some(), "{name}");
        assert_eq!(card_rect_of(&h, card).min, before, "{name}");
        engine.open_gate();
        answered(&mut h);
        keep_typing(&mut h, card, 3);
        assert_eq!(h.app.cards.held, None, "{name}");
    }
}

/// A highlight's first note has an icon only while it is written.
#[test]
fn a_highlights_first_note_has_no_icon_once_its_text_is_gone() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    press_note(&mut h);
    h.typed("x");
    assert_eq!(h.app.note_icons.len(), 1);
    reload_while_typing(&mut h, &no_cat(), recompiled_key(), 0);
    assert_eq!(hidden(&h), [true]);
    assert!(h.app.note_icons.is_empty(), "{:?}", h.app.note_icons);
}

/// The line to the icon is there until the answer: then there is no icon.
#[test]
fn a_card_held_for_good_has_no_line() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 4, "old");
    h.app.session.look_again(false);
    answered(&mut h);
    open_card(&mut h, index);
    let header = header_of(&h, index);
    h.drag(header, vec2(60.0, 40.0));
    type_in(&mut h, index, "x");
    let icon = icon_of(&h, index).center();
    assert!(line_from(&h, icon), "no line");
    let engine = no_cat();
    h.reload(Arc::new(engine.clone()), recompiled_key());
    h.frames(2, vec![]);
    assert!(line_from(&h, icon), "gone before the answer");
    engine.open_gate();
    answered(&mut h);
    h.frames(2, vec![]);
    assert!(cards_drawn(&h).len() == 1 && !line_from(&h, icon));
}

/// There the layout places a card: no A puts it back.
#[test]
fn a_held_card_in_a_margin_is_as_the_others_there() {
    let (mut h, _) = selecting();
    h.size = vec2(1600.0, 1000.0);
    h.press(egui::Key::F, Modifiers::NONE);
    let index = add_spot(&mut h, 0, 4, "old");
    h.app.session.look_again(false);
    answered(&mut h);
    showing(&mut h);
    type_in(&mut h, index, "x");
    assert!(in_the_margin(&h, index));
    assert_eq!(controls_of(&h, index).auto, None);
    reload_while_typing(&mut h, &no_cat(), recompiled_key(), index);
    let c = controls_of(&h, index);
    assert!(c.stand.in_margin);
    assert_eq!(c.auto, None);
}

#[test]
fn a_held_card_can_be_moved() {
    for shown in [false, true] {
        let (mut h, _) = selecting();
        h.size = vec2(700.0, 1000.0);
        h.press(egui::Key::W, Modifiers::NONE);
        let index = add_spot(&mut h, 0, 4, "old");
        h.app.session.look_again(false);
        answered(&mut h);
        if shown {
            showing(&mut h);
        } else {
            open_card(&mut h, index);
        }
        type_in(&mut h, index, "x");
        let engine = no_cat();
        engine.open_gate();
        h.reload(Arc::new(engine), recompiled_key());
        answered(&mut h);
        h.frames(2, vec![]);
        let c = controls_of(&h, index);
        let header = pos2(
            (c.swatches[4].max.x + c.delete.min.x) / 2.0,
            c.delete.center().y,
        );
        let by = vec2(40.0, 60.0);
        h.drag(header, by);
        h.frames(2, vec![]);
        let moved = card_rect_of(&h, index).min - c.card.min;
        assert!((moved - by).length() < 1.0, "shown {shown}: {moved:?}");
    }
}

/// Its place is kept from the frame that it is first drawn in.
#[test]
fn a_page_turn_right_after_a_note_is_begun_takes_its_card_away() {
    let (mut h, _) = selecting();
    h.size = vec2(700.0, 700.0);
    h.press(egui::Key::W, Modifiers::NONE);
    h.frames(2, vec![]);
    let at = noido_engine::Location { part: 0, char: 4 };
    let app = &mut h.app;
    app.cards.write_new(at, &mut app.session);
    h.frames(1, vec![]);
    assert_eq!(cards_drawn(&h).len(), 1);
    h.press(egui::Key::PageDown, Modifiers::NONE);
    h.frames(1, vec![]);
    assert_eq!(cards_drawn(&h), []);
}

/// Scrolls so that `card` ends `left` below the top of the pages.
fn scroll_to_leave(h: &mut Harness, card: impl Which, left: f32) {
    let view = h.app.last_scroll.unwrap().inner;
    let by = card_rect_of(h, card).max.y - view.min.y - left;
    hover(h, pos2(view.max.x - 30.0, view.center().y));
    let (unit, source) = (egui::MouseWheelUnit::Point, MouseWheelSource::Wheel);
    h.frames(30, vec![wheel(unit, -by, source)]);
    let now = card_rect_of(h, card).max.y - view.min.y;
    assert!((now - left).abs() <= 1.0, "{now}, not {left}");
}

/// Begins writing at the end of a note of nine lines, with every card
/// shown on the page or `in_margin`, and scrolls until only `left`
/// points of its card show at the top of the pages.
fn written_cut_off(in_margin: bool, left: f32) -> (Harness, AnnotationId) {
    let (mut h, _) = selecting();
    let (width, fit) = [(700.0, egui::Key::W), (1600.0, egui::Key::F)][in_margin as usize];
    h.size = vec2(width, 1000.0);
    h.press(fit, Modifiers::NONE);
    h.frames(2, vec![]);
    let lines: Vec<String> = (0..9).map(|n| format!("line {n}")).collect();
    let index = add_spot(&mut h, 0, 4, &lines.join("\n"));
    h.app.session.look_again(false);
    answered(&mut h);
    showing(&mut h);
    let c = controls_of(&h, index);
    assert_eq!(c.stand.in_margin, in_margin);
    h.click(c.text.intersect(c.card.shrink(10.0)).center());
    h.frames(2, vec![]);
    h.press(egui::Key::A, Modifiers::COMMAND);
    h.press(egui::Key::ArrowRight, Modifiers::NONE);
    h.frames(2, vec![]);
    scroll_to_leave(&mut h, index, left);
    assert!(focused_on(&h, index));
    (h, index)
}

/// The card gets lower with its text, and is cut off at the top.
#[test]
fn a_card_that_shrinks_while_written_in_can_be_written_in() {
    for in_margin in [false, true] {
        for left in [0.0, 30.0, 60.0, 90.0] {
            let name = format!("in margin: {in_margin}, {left}");
            let (mut h, index) = written_cut_off(in_margin, left);
            h.press(egui::Key::A, Modifiers::COMMAND);
            h.press(egui::Key::Backspace, Modifiers::NONE);
            keep_typing(&mut h, index, 4);
            can_be_written_in(&h, index, &name);
            assert_eq!(text_with_draft(&h, index), "dddd", "{name}");

            let (mut h, index) = written_cut_off(in_margin, left);
            for _ in 0..80 {
                h.press(egui::Key::Backspace, Modifiers::NONE);
                assert!(focused_on(&h, index), "{name}: let go of the keys");
            }
            assert_eq!(text_with_draft(&h, index), "", "{name}");
            keep_typing(&mut h, index, 1);
            can_be_written_in(&h, index, &name);
        }
    }
}

/// The pages are wider than the window, and most of the card is past its right
/// edge too.
#[test]
fn a_card_that_shrinks_past_the_right_edge_can_be_written_in() {
    let line = "x".repeat(80);
    let page: &[&str] = &[&line];
    let mut h = searching(&TextEngine::new(&[page, page]).placed(|_| (72.0, 300.0)));
    h.size = vec2(700.0, 900.0);
    h.press(egui::Key::W, Modifiers::NONE);
    h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
    let lines: Vec<String> = (0..9).map(|n| format!("line {n}")).collect();
    let index = add_spot(&mut h, 0, 40, &lines.join("\n"));
    h.app.session.look_again(false);
    answered(&mut h);
    showing(&mut h);
    for _ in 0..2 {
        h.press(egui::Key::Equals, Modifiers::COMMAND);
        h.frames(3, vec![]);
    }
    let view = h.app.last_scroll.unwrap().inner;
    let by = view.max.x - 150.0 - card_rect_of(&h, index).min.x;
    hover(&mut h, view.max - vec2(30.0, 5.0));
    let event = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(by, 0.0),
        phase: egui::TouchPhase::Move,
        source: MouseWheelSource::Trackpad,
        modifiers: Modifiers::NONE,
    };
    h.frames(30, vec![event]);
    let c = controls_of(&h, index);
    let shows = view.max.x - c.card.min.x;
    assert!((shows - 150.0).abs() < 1.0, "{shows} shows");
    h.click(c.text.intersect(view.shrink(10.0)).center());
    h.frames(2, vec![]);
    scroll_to_leave(&mut h, index, 30.0);
    assert!(focused_on(&h, index));
    h.press(egui::Key::A, Modifiers::COMMAND);
    h.press(egui::Key::Backspace, Modifiers::NONE);
    keep_typing(&mut h, index, 4);
    let card = card_rect_of(&h, index);
    assert!(view.expand(0.5).contains_rect(card), "{card:?} in {view:?}");
    assert_eq!(text_with_draft(&h, index), "dddd");
}

#[test]
fn a_card_that_shrank_while_written_in_is_scrolled_out_of_view() {
    let (mut h, index) = written_cut_off(false, 60.0);
    h.press(egui::Key::A, Modifiers::COMMAND);
    h.press(egui::Key::Backspace, Modifiers::NONE);
    keep_typing(&mut h, index, 2);
    let before = card_rect_of(&h, index);
    assert_eq!(h.app.cards.held, None);
    scroll_by(&mut h, 30.0);
    let by = card_rect_of(&h, index).min - before.min;
    assert!((by - vec2(0.0, -30.0)).length() < 1.0, "moved by {by:?}");
    scroll_by(&mut h, 60.0);
    assert_eq!(cards_drawn(&h), []);
    assert_eq!(text_with_draft(&h, index), "dd");
}

#[test]
fn a_card_that_shrinks_and_shows_enough_stays_where_it_is() {
    let (mut h, index) = written_cut_off(false, 150.0);
    h.press(egui::Key::Backspace, Modifiers::NONE);
    let before = card_rect_of(&h, index);
    for _ in 0..7 {
        h.press(egui::Key::Backspace, Modifiers::NONE);
    }
    let now = card_rect_of(&h, index);
    assert!(now.height() < before.height(), "no lower");
    assert_eq!(now.min, before.min);
}

/// The quote of a new note is asked for as it is begun.
#[test]
fn a_new_note_scrolled_away_before_its_answer_is_not_pulled_back() {
    let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]])
        .gated_pages(&[2]);
    let mut h = searching(&engine);
    h.size = vec2(700.0, 1000.0);
    h.until(|h| matches!(h.app.session.texts().get(1), PageTextState::Known(_)));
    h.press(egui::Key::W, Modifiers::NONE);
    h.frames(2, vec![]);
    let at = noido_engine::Location { part: 1, char: 2 };
    let app = &mut h.app;
    app.cards.write_new(at, &mut app.session);
    go_to(&mut h, 1);
    h.frames(3, vec![]);
    let card = CardId::New;
    assert!(h.app.session.is_looking(), "answered already");
    scroll_to_leave(&mut h, card, 30.0);
    let before = card_rect_of(&h, card);
    assert!(h.app.session.is_looking(), "answered already");
    engine.open_gate();
    answered(&mut h);
    h.frames(2, vec![]);
    assert_eq!(h.app.cards.held, None);
    assert_eq!(card_rect_of(&h, card), before);
}

// A note being written while the pages are laid out another way.

/// Says that `card` shows enough to be written in.
#[track_caller]
fn can_be_written_in(h: &Harness, card: impl Which, name: &str) {
    let view = h.app.last_scroll.unwrap().inner;
    let c = controls_of(h, card);
    let lines = view.intersect(c.text);
    assert!(
        lines.height() >= c.text.height().min(24.0) && lines.width() >= 100.0,
        "{name}: {:?} in {view:?}",
        c.card
    );
}

/// Makes each of `changes`, by name, to each of [`written_cards`], and
/// types on in the frame that shows it and those after it.
fn typed_through(changes: &[(&str, Change)]) {
    for (change, make) in changes {
        for (name, mut h, card) in written_cards() {
            let name = format!("{change}, {name}");
            println!("{name}");
            make(&mut h);
            keep_typing(&mut h, card, 6);
            can_be_written_in(&h, card, &name);
            h.press(egui::Key::Escape, Modifiers::NONE);
            h.frames(2, vec![]);
            assert_eq!(h.app.session.draft(), None, "{name}");
            assert!(note_text(&h, 0).unwrap().ends_with("dddddd"), "{name}");
        }
    }
}

#[test]
fn a_card_is_written_in_through_another_size_of_the_window() {
    typed_through(&[
        ("wide", |h| h.size = vec2(1600.0, 1000.0)),
        ("wide and low", |h| h.size = vec2(1600.0, 400.0)),
        ("narrow", |h| h.size = vec2(700.0, 1000.0)),
        ("narrow and low", |h| h.size = vec2(500.0, 300.0)),
        ("fullscreen", |h| {
            h.size = vec2(1920.0, 1200.0);
            h.fullscreen = true;
        }),
        ("in steps", |h| {
            let card = notes::draft_card(&h.app.session).unwrap();
            let by = if h.size.x < 1000.0 { 30.0 } else { -30.0 };
            for _ in 0..30 {
                h.size.x += by;
                keep_typing(h, card, 1);
                can_be_written_in(h, card, "in steps");
            }
        }),
    ]);
}

/// The keys are the field's: these come from the native menu, or another
/// window.
#[test]
fn a_card_is_written_in_through_another_arrangement_of_the_pages() {
    typed_through(&[
        ("sidebar", |h| h.app.queue(Action::ToggleSidebar)),
        ("sidebar and back", |h| {
            let card = notes::draft_card(&h.app.session).unwrap();
            h.app.queue(Action::ToggleSidebar);
            keep_typing(h, card, 2);
            h.app.queue(Action::ToggleSidebar);
        }),
        ("notes", |h| h.app.queue(Action::ToggleNotes)),
        ("notes twice", |h| {
            h.app.queue(Action::ToggleNotes);
            h.app.queue(Action::ToggleNotes);
        }),
        ("notes elsewhere", |h| {
            let mut settings = h.app.settings;
            settings.show_notes = !settings.show_notes;
            change_elsewhere(h, settings);
        }),
        ("width", |h| h.app.queue(Action::FitWidth)),
        ("page", |h| h.app.queue(Action::FitPage)),
        // Now, not in the frame that is to tell what D does.
        ("dual", |h| at_once(h, &[Action::ToggleDual])),
        ("continuous", |h| h.app.queue(Action::ToggleContinuous)),
        ("gapless", |h| h.app.queue(Action::ToggleGapless)),
        ("scale to fit", |h| h.app.queue(Action::ToggleScaleToFit)),
        ("window to page", |h| h.app.queue(Action::FitWindowPage)),
        ("turned", |h| {
            h.app.set_rotation(0, noido_core::Rotation::R180);
        }),
    ]);
}

/// Scrolled to from a larger page, a page has that one's scale until it is
/// asked to be fitted again.
#[test]
fn a_card_is_written_in_when_its_page_is_fitted_again() {
    let sizes = [(612.0, 792.0), (900.0, 1100.0)];
    let sizes = sizes.map(|(width, height)| Size { width, height });
    let lines: &[&str] = &["the cat sat", "on the mat"];
    let engine = TextEngine::new(&[lines, &["a dog"]]).with_sizes(sizes.to_vec());
    let mut h = searching(&engine);
    h.size = vec2(700.0, 700.0);
    h.press(egui::Key::F, Modifiers::NONE);
    h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
    let index = add_spot(&mut h, 0, 4, "old");
    h.app.session.set_card(index, Some([330.0, 200.0]), None);
    h.app.session.look_again(false);
    answered(&mut h);
    showing(&mut h);
    h.app.arrival = Some((Target::Page(1), true));
    h.frames(30, vec![]);
    h.app.queue(Action::FitPage);
    h.frames(30, vec![]);
    let small = h.app.view.scale();
    // Back by the wheel, which leaves the scale as it is.
    let view = h.app.last_scroll.unwrap().inner;
    hover(&mut h, view.max - vec2(20.0, 5.0));
    let (unit, source) = (egui::MouseWheelUnit::Point, MouseWheelSource::Trackpad);
    h.frames(30, vec![wheel(unit, 5000.0, source)]);
    assert_eq!(h.app.view.scale(), small);
    type_in(&mut h, index, "x");
    scroll_to_leave(&mut h, index, 140.0);
    let before = card_rect_of(&h, index);
    h.app.queue(Action::FitPage);
    keep_typing(&mut h, index, 6);
    assert!(h.app.view.scale() > small + 0.1, "no other scale");
    assert_eq!(card_rect_of(&h, index), before);
}

#[test]
fn a_card_is_written_in_through_a_zoom() {
    typed_through(&[
        ("in", |h| {
            for _ in 0..8 {
                h.app.queue(Action::ZoomIn);
            }
        }),
        ("in by steps", |h| {
            let card = notes::draft_card(&h.app.session).unwrap();
            for _ in 0..12 {
                h.app.queue(Action::ZoomIn);
                keep_typing(h, card, 1);
            }
        }),
        ("out", |h| {
            for _ in 0..8 {
                h.app.queue(Action::ZoomOut);
            }
        }),
    ]);
}

/// Its field has the focus and no draft yet.
#[test]
fn a_change_of_the_layout_just_as_writing_begins_leaves_the_card() {
    let wide: Change = |h| h.size = vec2(1600.0, 1000.0);
    let switched: Change = |h| h.app.queue(Action::ToggleNotes);
    for (shown, change, gone_at) in [
        (false, wide, 2),
        (true, wide, 2),
        (false, wide, 14),
        (false, switched, 2),
        (true, switched, 2),
    ] {
        // The second line stays in view in a wide window.
        let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"]])
            .placed(|line| (72.0, 100.0 + 330.0 * line as f32));
        let mut h = searching(&engine);
        h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
        h.size = vec2(700.0, 1000.0);
        h.press(egui::Key::W, Modifiers::NONE);
        // Emptied, it goes as the other card is written in.
        let emptied = add_spot(&mut h, 0, gone_at, "gone");
        let index = add_spot(&mut h, 0, 7, "old");
        let others = [12, 20].map(|char| add_spot(&mut h, 0, char, "other"));
        h.app.session.look_again(false);
        answered(&mut h);
        if shown {
            showing(&mut h);
        } else {
            h.app.cards.open = vec![others[0], others[1], index, emptied];
            h.frames(1, vec![]);
        }
        let app = &mut h.app;
        app.cards.write(emptied, &mut app.session);
        app.session.write_text("");
        let field = crate::notes::field_id(index.into());
        h.ctx.memory_mut(|m| m.request_focus(field));
        change(&mut h);
        assert!(!d_is_a_shortcut(&mut h));
        assert_eq!(h.app.session.annotations().items().len(), 3);
        assert_eq!(h.app.session.draft().unwrap().text, "oldd");
        assert!(notes::draft_is(&h.app.session, h.id(0).into()));
        // None of the others has the place of another meanwhile.
        for (id, c) in &h.app.cards.controls {
            let place = [index, others[0], others[1]].iter().position(|i| *id == *i);
            let char = [7, 12, 20][place.unwrap()];
            let icon = crate::notes::icon_rect(caret_on_screen(&h, 0, char));
            let off = (c.stand.icon.min - icon.min).length();
            assert!(*id == index || off < 1.0, "{shown}, {id:?}: {off}");
        }
        keep_typing(&mut h, 0, 4);
    }
}

/// In paged mode only the page in the middle shows, or its spread.
#[test]
fn a_card_is_written_in_when_its_page_is_not_the_one_shown() {
    let changes: [(Action, bool); 2] = [
        (Action::ToggleContinuous, false),
        (Action::ToggleOddLeft, true),
    ];
    for (action, dual) in changes {
        let (mut h, _) = selecting();
        h.size = vec2(700.0, 900.0);
        if dual {
            h.app.queue(Action::ToggleDual);
            h.app.queue(Action::ToggleContinuous);
            h.app.queue(Action::FitPage);
        } else {
            h.app.queue(Action::FitWidth);
            for _ in 0..4 {
                h.app.queue(Action::ZoomOut);
            }
        }
        h.frames(3, vec![]);
        let index = add_spot(&mut h, 0, 14, "old");
        h.app.session.look_again(false);
        answered(&mut h);
        if !dual {
            let at = away(&h);
            hover(&mut h, at);
            while h.app.view.centre_page() == Some(0) {
                let (unit, source) = (egui::MouseWheelUnit::Point, MouseWheelSource::Wheel);
                h.frames(10, vec![wheel(unit, -10.0, source)]);
            }
        }
        open_card(&mut h, index);
        type_in(&mut h, index, "x");
        h.app.queue(action);
        keep_typing(&mut h, index, 4);
        assert!(h.app.note_icons.is_empty(), "{action:?}: still shown");
        can_be_written_in(&h, index, &format!("{action:?}"));
        h.app.queue(action);
        keep_typing(&mut h, index, 4);
    }
}

/// A card that every card shown has on the page may be in view without
/// its icon, and hang from that when they are hidden.
#[test]
fn a_card_is_written_in_when_the_others_are_hidden_and_its_icon_is_not_in_view() {
    let mut h = three_notes(vec2(700.0, 700.0), egui::Key::W);
    assert!(h.app.session.set_card(
        h.app.session.annotations().ids()[0],
        None,
        Some([20.0, 300.0])
    ));
    showing(&mut h);
    type_in(&mut h, 0, "x");
    let view = h.app.last_scroll.unwrap().inner;
    let by = icon_of(&h, 0).max.y - view.min.y + 40.0;
    let at = pos2(view.max.x - 30.0, view.center().y);
    hover(&mut h, at);
    let (unit, source) = (egui::MouseWheelUnit::Point, MouseWheelSource::Wheel);
    h.frames(30, vec![wheel(unit, -by, source)]);
    assert!(!view.intersects(icon_of(&h, 0)));
    keep_typing(&mut h, 0, 1);
    h.app.queue(Action::ToggleNotes);
    keep_typing(&mut h, 0, 4);
    assert!(!h.app.settings.show_notes);
    assert_eq!(cards_drawn(&h).len(), 1);
}

/// As those not written in go there.
#[test]
fn a_card_written_in_goes_to_its_page_when_the_margin_goes() {
    for size in [11.0, 14.67, 20.0] {
        let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
        text_size(&mut h, size);
        showing(&mut h);
        type_in(&mut h, 1, "x");
        assert!(in_the_margin(&h, 1));
        h.size = vec2(700.0, 1000.0);
        keep_typing(&mut h, 1, 3);
        assert_eq!(h.app.cards.held, None);
        let card = card_rect_of(&h, 1);
        assert!(!in_the_margin(&h, 1), "{card:?}");
        can_be_written_in(&h, 1, &format!("{size}"));
        let icon = icon_of(&h, 1);
        assert!((card.min - icon.min).length() < 150.0, "{card:?} {icon:?}");
        assert!(line_from(&h, icon_of(&h, 1).center()), "no line");
        h.size = vec2(1600.0, 1000.0);
        keep_typing(&mut h, 1, 3);
        assert!(in_the_margin(&h, 1));
    }
}

/// A window `size` large, its text at `points`, with the note `text` near
/// the top of `page`, its icon `y` points below the top of the view. Its
/// card is moved to `offset`.
fn long_note(
    (size, points): (Vec2, f32),
    (page, char, y): (usize, usize, f32),
    text: &str,
    offset: Option<[f32; 2]>,
) -> (Harness, AnnotationId) {
    let line = "x".repeat(80);
    let lines: &[&str] = &[&line];
    let engine = TextEngine::new(&[lines, lines, lines]).placed(|_| (72.0, 100.0));
    let mut h = searching(&engine);
    text_size(&mut h, points);
    h.size = size;
    h.press(egui::Key::W, Modifiers::NONE);
    go_to(&mut h, page);
    h.until(|h| matches!(h.app.session.texts().get(page), PageTextState::Known(_)));
    let index = add_spot(&mut h, page, char, text);
    h.app.session.set_card(index, None, offset);
    h.app.session.look_again(false);
    answered(&mut h);
    h.frames(2, vec![]);
    let from_top = |h: &Harness| icon_of(h, index).min.y - h.app.last_scroll.unwrap().inner.min.y;
    let by = from_top(&h) - y;
    scroll_from_the_corner(&mut h, by);
    let off = from_top(&h) - y;
    assert!(off.abs() <= 1.0, "{off} from {y}");
    (h, index)
}

/// Scrolls the pages by `by` points, down for a positive one, with the
/// pointer in the lower right corner of the view.
fn scroll_from_the_corner(h: &mut Harness, by: f32) {
    let view = h.app.last_scroll.unwrap().inner;
    hover(h, view.max - vec2(5.0, 5.0));
    let (unit, source) = (egui::MouseWheelUnit::Point, MouseWheelSource::Trackpad);
    h.frames(30, vec![wheel(unit, -by, source)]);
}

/// Clicks into `index`'s text, of which some can be out of view, and goes
/// to its start.
fn write_at_the_top(h: &mut Harness, index: impl Which) {
    let c = controls_of(h, index);
    let view = h.app.last_scroll.unwrap().inner;
    let shown = c.text.intersect(c.card.shrink(10.0)).intersect(view);
    h.click(shown.center());
    h.frames(2, vec![]);
    h.press(egui::Key::ArrowUp, Modifiers::COMMAND);
    assert!(focused_on(h, index), "not written in");
}

/// Where the reader moved it is past both the left edge and the top of the
/// view.
#[test]
fn a_card_written_in_isnt_cut_off_by_the_top_when_all_are_shown() {
    for points in [11.0, 14.67, 20.0] {
        for offset in [[-199.0, -117.0], [20.0, -117.0], [-199.0, -40.0]] {
            let window = (vec2(891.0, 748.0), points);
            let text = vec!["line"; 30].join("\n");
            let (mut h, index) = long_note(window, (0, 20, 4.0), &text, Some(offset));
            open_card(&mut h, index);
            write_at_the_top(&mut h, index);
            h.app.queue(Action::ToggleNotes);
            keep_typing(&mut h, index, 3);
            h.frames(10, vec![]);
            let view = h.app.last_scroll.unwrap().inner;
            let name = format!("{points}, {offset:?}");
            let card = card_rect_of(&h, index);
            assert!(
                view.expand(0.5).contains_rect(card),
                "{name}: {card:?} in {view:?}"
            );
            assert_eq!(h.app.cards.held, None, "{name}");
            assert!(
                h.app.session.draft().unwrap().text.starts_with("ddd"),
                "{name}"
            );
            // It goes with its page.
            scroll_from_the_corner(&mut h, 20.0);
            let by = card_rect_of(&h, index).min - card.min;
            assert!((by - vec2(0.0, -20.0)).length() < 1.0, "{name}: {by:?}");
        }
    }
}

/// The reader's place stays in the middle of the view, so that the icon
/// above it goes out as the view gets lower, and the card halfway.
#[test]
fn a_card_written_in_isnt_cut_off_by_the_top_without_its_icon() {
    for points in [11.0, 14.67, 20.0] {
        for offset in [[0.0, 30.0], [-100.0, 40.0]] {
            let window = (vec2(700.0, 1000.0), points);
            let text = vec!["line"; 30].join("\n");
            let (mut h, index) = long_note(window, (1, 20, 120.0), &text, Some(offset));
            showing(&mut h);
            write_at_the_top(&mut h, index);
            h.size.y = 580.0;
            keep_typing(&mut h, index, 3);
            h.frames(10, vec![]);
            let view = h.app.last_scroll.unwrap().inner;
            let name = format!("{points}, {offset:?}");
            assert!(
                !view.intersects(icon_of(&h, index)),
                "{name}: the icon shows"
            );
            let card = card_rect_of(&h, index);
            assert!(
                view.expand(0.5).contains_rect(card),
                "{name}: {card:?} in {view:?}"
            );
            assert_eq!(h.app.cards.held, None, "{name}");
            scroll_from_the_corner(&mut h, 20.0);
            let by = card_rect_of(&h, index).min - card.min;
            assert!((by - vec2(0.0, -20.0)).length() < 1.0, "{name}: {by:?}");
        }
    }
}

/// Says that none of the buttons and colours of `card` is on its icon, and
/// that the line being written shows.
#[track_caller]
fn written_off_its_icon(h: &Harness, card: impl Which, name: &str) {
    let view = h.app.last_scroll.unwrap().inner;
    let (at, icon) = (card_rect_of(h, card), icon_of(h, card));
    for part in buttons_of(h, card) {
        assert!(!part.intersects(icon), "{name}: {at:?} on {icon:?}");
    }
    let line = h.text_cursor.expect("no cursor");
    let shows = at.intersect(view).expand(1.0).contains_rect(line);
    assert!(shows, "{name}: {line:?} in {at:?}, {view:?}");
}

/// The edge of the view would push it over the icon.
#[test]
fn a_card_written_in_stays_off_its_icon_when_the_sidebar_opens() {
    let mut pushed = 0;
    for points in [11.0, 14.67, 20.0] {
        for char in (0..80).step_by(4) {
            for offset in [[62.0, -9.0], [30.0, -60.0], [30.0, 5.0]] {
                let window = (vec2(1279.0, 735.0), points);
                let at = (1, char, 300.0);
                let (mut h, index) = long_note(window, at, "one\ntwo", Some(offset));
                showing(&mut h);
                let name = format!("{points}, {char}, {offset:?}");
                let from_icon = |h: &Harness| card_rect_of(h, index).min - icon_of(h, index).min;
                if (from_icon(&h) - Vec2::from(offset)).length() > 1.0
                    || !h
                        .app
                        .last_scroll
                        .unwrap()
                        .inner
                        .contains_rect(card_rect_of(&h, index))
                {
                    continue;
                }
                type_in(&mut h, index, "x");
                h.app.queue(Action::ToggleSidebar);
                keep_typing(&mut h, index, 3);
                h.frames(30, vec![]);
                written_off_its_icon(&h, index, &name);
                pushed += ((from_icon(&h) - Vec2::from(offset)).length() > 1.0) as usize;
                h.app.queue(Action::ToggleNotes);
                keep_typing(&mut h, index, 2);
                written_off_its_icon(&h, index, &name);
            }
        }
    }
    assert!(pushed > 0, "none was moved");
}

/// On the first page, with another card in the place below.
#[test]
fn a_card_written_in_is_off_its_icon_when_the_margin_goes() {
    let line = "x".repeat(80);
    let page: &[&str] = &[&line];
    let places: [fn(usize) -> (f32, f32); 3] =
        [|_| (72.0, 40.0), |_| (72.0, 80.0), |_| (72.0, 360.0)];
    for points in [11.0, 14.67, 20.0] {
        for (place, height) in places.into_iter().zip([900.0, 600.0, 600.0]) {
            for (char, lines) in [(10, 1), (30, 4), (52, 12), (60, 1), (78, 10)] {
                let engine = TextEngine::new(&[page, page, page]).placed(place);
                let mut h = searching(&engine);
                text_size(&mut h, points);
                h.size = vec2(1600.0, height);
                h.press(egui::Key::F, Modifiers::NONE);
                h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
                add_spot(&mut h, 0, char - 7, "other\nnote\nhere");
                let index = add_spot(&mut h, 0, char, &vec!["line"; lines].join("\n"));
                h.app.session.look_again(false);
                answered(&mut h);
                showing(&mut h);
                write_at_the_top(&mut h, index);
                let name = format!("{points}, {height}, {char}, {lines}");
                assert!(controls_of(&h, index).stand.in_margin, "{name}");
                h.size.x = 703.0;
                keep_typing(&mut h, index, 3);
                h.frames(10, vec![]);
                assert!(!controls_of(&h, index).stand.in_margin, "{name}");
                written_off_its_icon(&h, index, &name);
            }
        }
    }
}

/// The card gets lower, or narrower in a margin, so that its text wraps.
#[test]
fn the_line_being_written_stays_in_view_as_the_window_gets_smaller() {
    let words = vec!["some words that fill a line of the card"; 24].join(" ");
    let low = (vec2(700.0, 1000.0), vec2(700.0, 380.0), 440.0);
    let narrow = (vec2(1700.0, 900.0), vec2(1000.0, 900.0), 200.0);
    for (points, (from, to, y)) in [11.0, 14.67, 20.0]
        .into_iter()
        .flat_map(|points| [low, narrow].map(|sizes| (points, sizes)))
    {
        let mut resized = false;
        for shown in [false, true] {
            let (mut h, index) = long_note((from, points), (1, 20, y), &words, None);
            if from.x > from.y {
                h.press(egui::Key::F, Modifiers::NONE);
                h.frames(30, vec![]);
            }
            if shown {
                showing(&mut h);
            } else {
                open_card(&mut h, index);
            }
            write_at_the_top(&mut h, index);
            h.press(egui::Key::ArrowDown, Modifiers::COMMAND);
            keep_typing(&mut h, index, 2);
            h.frames(30, vec![]);
            let line_shows = |h: &Harness| {
                let c = controls_of(h, index);
                let view = h.app.last_scroll.unwrap().inner;
                // It is a little higher than the line.
                let line = h.text_cursor.expect("no cursor").shrink2(vec2(0.0, 2.0));
                let shows = c.card.intersect(view).contains_rect(line);
                let name = format!("{points}, {to:?}, {shown}");
                assert!(shows, "{name}: {line:?} in {:?}, {view:?}", c.card);
            };
            line_shows(&h);
            let before = card_rect_of(&h, index).size();
            for step in 1..=20 {
                h.size = from + (to - from) * step as f32 / 20.0;
                h.frames(3, vec![]);
                line_shows(&h);
                resized |= card_rect_of(&h, index).size() != before;
            }
        }
        assert!(resized, "{points}, {to:?}");
    }
}

/// The sidebar, or a window that is made smaller for a moment.
#[test]
fn a_card_is_back_at_its_icon_when_the_window_is_as_it_was() {
    let mut h = three_notes(vec2(700.0, 1000.0), egui::Key::W);
    open_card(&mut h, 0);
    type_in(&mut h, 0, "x");
    let before = card_rect_of(&h, 0).min;
    h.size = vec2(1600.0, 1000.0);
    keep_typing(&mut h, 0, 3);
    assert!(h.app.cards.held.is_some());
    h.size = vec2(700.0, 1000.0);
    keep_typing(&mut h, 0, 3);
    assert_eq!(h.app.cards.held, None);
    let now = card_rect_of(&h, 0).min;
    assert!((now - before).length() < 1.0, "{now:?}, not {before:?}");
}

/// In paged mode another page has another scale, too.
#[test]
fn the_readers_own_moves_take_a_card_out_of_view() {
    fn wheel_away(h: &mut Harness) {
        let at = away(h);
        hover(h, at);
        let (unit, source) = (egui::MouseWheelUnit::Point, MouseWheelSource::Wheel);
        for _ in 0..9 {
            h.frames(10, vec![wheel(unit, -100.0, source)]);
        }
    }
    fn flip(h: &mut Harness) {
        h.press(egui::Key::PageDown, Modifiers::NONE);
        h.frames(3, vec![]);
    }
    fn jump(h: &mut Harness) {
        h.app.arrival = Some((Target::Page(2), true));
        h.frames(3, vec![]);
    }
    let sizes = [(612.0, 792.0), (300.0, 300.0), (900.0, 1400.0)];
    let sizes = sizes.map(|(width, height)| Size { width, height });
    let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]])
        .with_sizes(sizes.to_vec());
    let moves: [Change; 3] = [wheel_away, flip, jump];
    for (paged, away) in [false, true]
        .into_iter()
        .flat_map(|paged| moves.map(|away| (paged, away)))
    {
        for shown in [false, true] {
            let mut h = searching(&engine);
            h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
            h.size = vec2(700.0, 700.0);
            if paged {
                h.app.queue(Action::ToggleContinuous);
                h.app.queue(Action::FitPage);
            }
            h.frames(3, vec![]);
            let index = add_spot(&mut h, 0, 4, "old");
            h.app.session.look_again(false);
            answered(&mut h);
            if shown {
                showing(&mut h);
            } else {
                open_card(&mut h, index);
            }
            type_in(&mut h, index, "x");
            away(&mut h);
            assert_eq!(h.app.cards.held, None, "{paged} {shown}");
            assert!(cards_drawn(&h).is_empty(), "{paged} {shown}");
            assert!(
                notes::draft_is(&h.app.session, index.into()),
                "{paged} {shown}"
            );
        }
    }
}

/// With solid bars a short page and a long one leave the pages another
/// width.
#[test]
fn a_page_turn_takes_a_card_out_of_view_beside_solid_bars() {
    let sizes = [700.0, 300.0, 700.0].map(|height| Size {
        width: 612.0,
        height,
    });
    let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]])
        .with_sizes(sizes.to_vec());
    for shown in [false, true] {
        let mut h = searching(&engine).solid_bars();
        h.size = vec2(700.0, 700.0);
        h.app.queue(Action::ToggleContinuous);
        h.app.queue(Action::FitWidth);
        h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
        h.frames(3, vec![]);
        let index = add_spot(&mut h, 0, 4, "old");
        h.app.session.look_again(false);
        answered(&mut h);
        if shown {
            showing(&mut h);
        } else {
            open_card(&mut h, index);
        }
        type_in(&mut h, index, "x");
        let width = |h: &Harness| h.app.last_scroll.unwrap().inner.width();
        let before = width(&h);
        for page in 1..3 {
            h.press(egui::Key::PageDown, Modifiers::NONE);
            h.frames(3, vec![]);
            while h.app.view.current_spread() != Some(page) {
                h.press(egui::Key::PageDown, Modifiers::NONE);
                h.frames(3, vec![]);
            }
            assert_eq!(width(&h) == before, page == 2, "no other width");
            assert_eq!(h.app.cards.held, None, "{shown}, {page}");
            assert!(cards_drawn(&h).is_empty(), "{shown}, {page}");
        }
    }
}

/// A note asked for out of view waits for the keys until it is drawn.
#[test]
fn a_card_that_comes_into_view_takes_no_keys_from_another() {
    let (mut h, _) = selecting();
    h.size = vec2(700.0, 1200.0);
    h.press(egui::Key::W, Modifiers::NONE);
    h.until(|h| matches!(h.app.session.texts().get(1), PageTextState::Known(_)));
    let above = add_spot(&mut h, 0, 4, "above");
    let below = add_spot(&mut h, 1, 2, "below");
    h.app.session.look_again(false);
    answered(&mut h);
    open_card(&mut h, below);
    let scroll = |h: &mut Harness, by: f32| {
        hover(h, pos2(680.0, 600.0));
        let (unit, source) = (egui::MouseWheelUnit::Point, MouseWheelSource::Wheel);
        h.frames(30, vec![wheel(unit, by, source)]);
    };
    let shown = |h: &Harness, note: AnnotationId| cards_drawn(h).iter().any(|(i, _)| *i == note);
    scroll(&mut h, -200.0);
    let app = &mut h.app;
    app.cards.write(above, &mut app.session);
    app.cards.focus = Some(above.into());
    h.frames(2, vec![]);
    assert!(!shown(&h, above));
    type_in(&mut h, below, "x");
    scroll(&mut h, 200.0);
    assert!(shown(&h, above));
    assert!(focused_on(&h, below));
}

/// Fitted, each page has its own scale, and one that is wider than the
/// view at that of the page in the middle needs a bar.
#[test]
fn a_jump_to_a_page_of_another_scale_takes_a_card_out_of_view() {
    let sizes = [(612.0, 792.0), (300.0, 300.0), (900.0, 1400.0)];
    let sizes = sizes.map(|(width, height)| Size { width, height });
    let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]])
        .with_sizes(sizes.to_vec());
    for shown in [false, true] {
        let mut h = searching(&engine).solid_bars();
        h.size = vec2(700.0, 700.0);
        h.app.queue(Action::FitPage);
        h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
        h.frames(3, vec![]);
        let index = add_spot(&mut h, 0, 4, "old");
        h.app.session.look_again(false);
        answered(&mut h);
        if shown {
            showing(&mut h);
        } else {
            open_card(&mut h, index);
        }
        type_in(&mut h, index, "x");
        let before = h.app.last_scroll.unwrap().inner;
        h.app.arrival = Some((Target::Page(1), true));
        for _ in 0..30 {
            h.frames(1, vec![]);
            assert_eq!(h.app.cards.held, None, "{shown}");
        }
        assert_ne!(h.app.last_scroll.unwrap().inner, before, "no other bars");
    }
}

/// The card would move under the pointer, and select what comes there.
#[test]
fn a_press_in_a_card_that_is_cut_off_leaves_it_where_it_is() {
    const TEXT: &str = "first\nsecond\nthird\nfourth";
    for left in [45.0, 60.0, 75.0] {
        let (mut h, _) = selecting();
        h.size = vec2(700.0, 1000.0);
        h.press(egui::Key::W, Modifiers::NONE);
        h.frames(2, vec![]);
        let index = add_spot(&mut h, 0, 4, TEXT);
        h.app.session.look_again(false);
        answered(&mut h);
        showing(&mut h);
        scroll_to_leave(&mut h, index, left);
        let before = card_rect_of(&h, index);
        let view = h.app.last_scroll.unwrap().inner;
        let at = view.intersect(controls_of(&h, index).text).center();
        hover(&mut h, at);
        h.frames(1, vec![primary(at, true)]);
        for _ in 0..6 {
            h.frames(1, vec![]);
            assert_eq!(card_rect_of(&h, index), before, "{left}");
        }
        h.frames(1, vec![primary(at, false)]);
        h.typed("Z");
        assert_eq!(h.app.cards.held, None, "{left}");
        let text = h.app.session.draft().unwrap().text.clone();
        assert_eq!(text.replacen('Z', "", 1), TEXT, "{left}: {text}");
        assert_eq!(text.len(), TEXT.len() + 1, "{left}: {text}");
    }
}

/// Only the pages after the one written on get another scale, or it alone
/// keeps its own.
#[test]
fn a_card_is_written_in_through_scale_to_fit_among_pages_of_other_sizes() {
    let sizes = [(612.0, 792.0), (300.0, 300.0), (900.0, 1400.0)];
    let sizes = sizes.map(|(width, height)| Size { width, height });
    let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]])
        .with_sizes(sizes.to_vec());
    for shown in [false, true] {
        let mut h = searching(&engine);
        h.size = vec2(700.0, 700.0);
        h.app.queue(Action::FitWidth);
        h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
        h.frames(3, vec![]);
        let index = add_spot(&mut h, 0, 4, "old");
        h.app.session.look_again(false);
        answered(&mut h);
        if shown {
            showing(&mut h);
        } else {
            open_card(&mut h, index);
        }
        type_in(&mut h, index, "x");
        for _ in 0..2 {
            h.app.queue(Action::ToggleScaleToFit);
            keep_typing(&mut h, index, 6);
            can_be_written_in(&h, index, &format!("{shown}"));
        }
    }
}

/// The spot in the middle of the view stays, with a gap more for each of
/// the low pages above it.
#[test]
fn a_card_is_written_in_when_gaps_move_its_page_out_of_view() {
    let mut pages: Vec<&[&str]> = vec![&["another"]; 40];
    pages[20] = &["the cat sat"];
    let low = Size {
        width: 612.0,
        height: 120.0,
    };
    let engine = TextEngine::new(&pages).with_sizes(vec![low; pages.len()]);
    let mut h = searching(&engine);
    h.size = vec2(700.0, 1000.0);
    h.app.queue(Action::FitWidth);
    h.app.queue(Action::ToggleGapless);
    go_to(&mut h, 20);
    h.until(|h| matches!(h.app.session.texts().get(20), PageTextState::Known(_)));
    h.frames(2, vec![]);
    let index = add_spot(&mut h, 20, 4, "old");
    open_card(&mut h, index);
    type_in(&mut h, index, "x");
    assert!(h.app.view.gapless());
    let view = h.app.last_scroll.unwrap().inner;
    let by = icon_of(&h, index).max.y - view.min.y - 6.0;
    hover(&mut h, pos2(view.max.x - 30.0, view.center().y));
    let (unit, source) = (egui::MouseWheelUnit::Point, MouseWheelSource::Wheel);
    h.frames(30, vec![wheel(unit, -by, source)]);
    assert!(focused_on(&h, index), "scrolled out");
    h.app.queue(Action::ToggleGapless);
    keep_typing(&mut h, index, 4);
    assert!(!view.intersects(icon_of(&h, index)), "in view");
    can_be_written_in(&h, index, "gaps");
}

#[test]
fn a_double_click_in_a_card_selects_a_word() {
    let mut h = three_notes(vec2(700.0, 900.0), egui::Key::W);
    let id = h.app.session.annotations().ids()[0];
    assert!(
        h.app
            .session
            .annotations_mut()
            .set_note_text(id, "wonderful")
    );
    open_card(&mut h, 0);
    let field = controls_of(&h, 0).text;
    let at = field.min + vec2(20.0, 8.0);
    hover(&mut h, at);
    for _ in 0..2 {
        h.frames(2, vec![primary(at, true)]);
        h.frames(2, vec![primary(at, false)]);
    }
    h.typed("x");
    assert_eq!(h.app.session.draft().unwrap().text, "x");
}

/// Where the layout puts a card depends on the others, and on which of
/// them is written in.
#[test]
fn a_card_stays_under_the_pointer_when_another_is_written_in() {
    for size in [vec2(1600.0, 1000.0), vec2(700.0, 1000.0)] {
        for (first, second) in [(0, 1), (1, 0), (0, 2), (2, 0), (1, 2), (2, 1)] {
            for emptied in [false, true] {
                let name = format!("{size:?}, {first} then {second}, {emptied}");
                let mut h = three_notes(size, egui::Key::W);
                if size.x > 1000.0 {
                    h.press(egui::Key::F, Modifiers::NONE);
                }
                showing(&mut h);
                type_in(&mut h, first, &"line\n".repeat(6));
                if emptied {
                    h.press(egui::Key::A, Modifiers::COMMAND);
                    h.press(egui::Key::Backspace, Modifiers::NONE);
                }
                h.frames(1, vec![]);
                let before = card_rect_of(&h, second);
                let at = controls_of(&h, second).text.center();
                hover(&mut h, at);
                h.frames(1, vec![primary(at, true)]);
                for _ in 0..4 {
                    h.frames(1, vec![]);
                    let mut cards = cards_drawn(&h).into_iter();
                    let there = cards.any(|(_, card)| card.min == before.min);
                    assert!(there, "{name}: {before:?} {:?}", cards_drawn(&h));
                }
                h.frames(1, vec![primary(at, false)]);
                h.typed("Z");
                let left = h.app.session.annotations().items().len();
                assert_eq!(left, if emptied { 2 } else { 3 }, "{name}");
                let draft = h.app.session.draft().unwrap();
                let old = ["one", "two", "three"][second];
                assert_eq!(draft.text.replacen('Z', "", 1), old, "{name}");
            }
        }
    }
}

/// The quote of a new note may be there in the frame after the press.
#[test]
fn a_card_stays_under_the_pointer_when_an_answer_comes() {
    let deadline = std::time::Instant::now() + Harness::UNTIL;
    // Longer each time: a slow machine takes longer to answer.
    let mut wait = std::time::Duration::from_millis(20);
    loop {
        assert!(std::time::Instant::now() < deadline, "never in that frame");
        let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["last"]])
            .gated_pages(&[1]);
        let mut h = searching(&engine);
        h.size = vec2(700.0, 1000.0);
        h.press(egui::Key::W, Modifiers::NONE);
        h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
        let index = add_spot(&mut h, 0, 4, "old");
        showing(&mut h);
        let app = &mut h.app;
        let at = noido_engine::Location { part: 0, char: 4 };
        app.cards.write_new(at, &mut app.session);
        h.frames(1, vec![]);
        h.typed("line\nline\nline\nline");
        h.frames(3, vec![]);
        let before = card_rect_of(&h, index);
        let at = controls_of(&h, index).text.center();
        hover(&mut h, at);
        h.frames(1, vec![primary(at, true)]);
        let waits = h.app.session.is_looking();
        engine.open_gate();
        std::thread::sleep(wait);
        wait *= 2;
        h.frames(1, vec![]);
        if waits && !h.app.session.is_looking() {
            h.frames(2, vec![]);
            assert_eq!(card_rect_of(&h, index).min, before.min);
            return;
        }
    }
}

/// With the button held for long, egui takes the pointer for dragging,
/// also when it is still and the card or the text moves under it.
#[test]
fn a_pointer_that_is_still_selects_nothing_in_a_card() {
    let selected = |h: &Harness, index: usize| {
        let id = crate::notes::field_id(index.card(h));
        let state = egui::TextEdit::load_state(&h.ctx, id).unwrap();
        let range = state.cursor.char_range().unwrap().as_sorted_char_range();
        range.end.0 - range.start.0
    };
    for shown in [false, true] {
        let mut h = three_notes(vec2(700.0, 900.0), egui::Key::W);
        let text = "one line\ntwo lines\nthree lines\nfour lines";
        let id = h.app.session.annotations().ids()[0];
        assert!(h.app.session.annotations_mut().set_note_text(id, text));
        if shown {
            showing(&mut h);
        } else {
            open_card(&mut h, 0);
        }
        let at = controls_of(&h, 0).text.center();
        hover(&mut h, at);
        h.frames(1, vec![primary(at, true)]);
        for _ in 0..80 {
            h.frames(1, vec![]);
            assert_eq!(selected(&h, 0), 0, "{shown}");
        }
        // Written while the button is down.
        h.typed("X");
        h.typed("Y");
        let (unit, source) = (egui::MouseWheelUnit::Point, MouseWheelSource::Wheel);
        h.frames(10, vec![wheel(unit, -30.0, source)]);
        h.typed("Z");
        let draft = h.app.session.draft().unwrap().text.clone();
        assert_eq!(draft.replacen("XYZ", "", 1), text, "{shown}: {draft}");
        assert_eq!(selected(&h, 0), 0, "{shown}");
        // Moved after all, it selects as ever.
        hover(&mut h, at + vec2(0.0, 30.0));
        h.frames(1, vec![]);
        assert!(selected(&h, 0) > 0, "{shown}");
        h.frames(1, vec![primary(at + vec2(0.0, 30.0), false)]);
        h.typed("!");
        assert_eq!(selected(&h, 0), 0, "{shown}");
    }
}

// Notes written while anything happens, in an order drawn from a seed.

/// What a frame left on the screen and in the notes.
struct Seen {
    cards: Vec<(CardId, crate::notes::Controls)>,
    /// The card whose field has the keys.
    written: Option<CardId>,
    /// The text there.
    text: String,
    /// What is selected in it, or where its cursor is.
    cursor: std::ops::Range<usize>,
    /// The text of every note, with what is being written, in order.
    texts: Vec<String>,
    held: Option<CardId>,
    view: Rect,
    /// The notes whose icons were drawn.
    icons: Vec<CardId>,
    /// The pages drawn, and where.
    pages: Vec<(usize, Rect)>,
    scale: f32,
    dual: bool,
}

/// The text of note `index` with what is being written.
fn text_with_draft(h: &Harness, index: impl Which) -> String {
    match h.app.session.draft() {
        Some(draft) if notes::draft_is(&h.app.session, index.card(h)) => draft.text.clone(),
        _ => note_text(h, index).unwrap_or_default(),
    }
}

fn in_order(texts: impl IntoIterator<Item = String>) -> Vec<String> {
    // A new note with nothing typed isn't one yet.
    let mut texts: Vec<_> = texts.into_iter().filter(|t| !t.is_empty()).collect();
    texts.sort();
    texts
}

impl Seen {
    fn of(h: &Harness) -> Self {
        let cards = h.app.cards.controls.clone();
        let written = cards.iter().map(|(i, _)| *i).find(|&i| focused_on(h, i));
        let range = written
            .and_then(|id| egui::TextEdit::load_state(&h.ctx, crate::notes::field_id(id)))
            .and_then(|state| state.cursor.char_range())
            .map(|range| range.as_sorted_char_range());
        let mut texts: Vec<String> = (0..h.app.session.annotations().items().len())
            .map(|index| text_with_draft(h, index))
            .collect();
        if notes::draft_is(&h.app.session, CardId::New) {
            texts.push(text_with_draft(h, CardId::New));
        }
        let last = h.app.last_scroll.unwrap();
        Self {
            cards,
            written,
            text: written.map_or_else(String::new, |index| text_with_draft(h, index)),
            cursor: range.map_or(0..0, |r| r.start.0..r.end.0),
            texts: in_order(texts),
            held: h.app.cards.held(&h.app.session).map(|(index, _)| index),
            view: last.inner,
            icons: h.app.note_icons.iter().map(|(i, _)| *i).collect(),
            pages: (h.app.drawn_pages.iter())
                .map(|&(page, rect, _)| (page, rect))
                .collect(),
            scale: h.app.view.scale(),
            dual: h.app.view.dual(),
        }
    }

    /// How far the pages have moved since `before`; `None` if they are all
    /// others.
    fn moved_since(&self, before: &Self) -> Option<Vec2> {
        self.pages.iter().find_map(|(page, now)| {
            let mut then = before.pages.iter().filter(|(p, _)| p == page);
            then.next().map(|(_, was)| now.min - was.min)
        })
    }

    fn card(&self, id: CardId) -> Option<&crate::notes::Controls> {
        self.cards.iter().find(|(i, _)| *i == id).map(|(_, c)| c)
    }

    /// Says that `card` can be written in: a large one may be cut off at
    /// its text.
    #[track_caller]
    fn can_write_in(&self, card: &crate::notes::Controls) {
        let shows = self.view.intersect(card.card).height();
        let lines = self.view.intersect(card.text);
        assert!(
            shows >= card.card.height().min(79.0) - 1.0 && lines.width() > 100.0,
            "{:?} can't be written in in {:?}",
            card.card,
            self.view
        );
    }
}

/// What a key does to the text of the field that has the keys.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Typed {
    Nothing,
    D,
    Backspace,
    SelectAll,
}

fn key_with(key: egui::Key, modifiers: Modifiers, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}

/// Someone who writes in the cards of a document and does all else there
/// is to do meanwhile.
struct Writer {
    h: Harness,
    dice: Dice,
    /// What was done, for a failure to say.
    log: Vec<String>,
    /// Where the button went down, while it is held.
    pressed: Option<egui::Pos2>,
    /// Frames in which another layout may still show.
    laying_out: usize,
    /// Whether the pages were still at the last change of the layout, and
    /// the reader hasn't scrolled since.
    at_rest: bool,
    /// Whether all of the text being written is selected.
    selected: bool,
    /// The version of the document whose text isn't read yet.
    unread: Option<TextEngine>,
    versions: usize,
}

impl Writer {
    fn new(seed: u64) -> Self {
        let mut dice = Dice(seed);
        let mut h = searching(&pages_of(&mut dice, 0));
        let solid = dice.one_in(2);
        if solid {
            h = h.solid_bars();
        }
        h.size = vec2(700.0, 700.0);
        let mut log = vec![format!("solid bars: {solid}")];
        if dice.one_in(2) {
            h.app.queue(Action::ToggleContinuous);
            log.push("paged".into());
        }
        let fit = [Action::FitWidth, Action::FitWidth, Action::FitPage][dice.below(3)];
        log.push(format!("{fit:?}"));
        h.app.queue(fit);
        h.frames(2, vec![]);
        let long = "first line\nsecond line\nthird line\nfourth line";
        let longer = [long; 4].join("\n");
        for (page, char, text) in [
            (0, 4, long),
            (0, 11, "short"),
            (0, 30, longer.as_str()),
            (1, 2, long),
            (2, 5, "another"),
        ] {
            let index = add_spot(&mut h, page, char, text);
            let size = [None, Some([330.0, 200.0])][dice.below(2)];
            let offset = [None, Some([dice.between(-60.0, 200.0), 60.0])][dice.below(2)];
            h.app.session.set_card(index, size, offset);
            log.push(format!("note {index:?}: {size:?} {offset:?}"));
        }
        h.app.session.look_again(false);
        answered(&mut h);
        if !dice.one_in(3) {
            showing(&mut h);
            log.push("notes shown".into());
        }
        Self {
            h,
            dice,
            log,
            pressed: None,
            laying_out: 0,
            at_rest: true,
            selected: false,
            unread: None,
            versions: 0,
        }
    }

    /// Runs a frame with `events` and checks what it did. `typed` says
    /// which key is among them, and `leaving` that they may take the keys
    /// from the field.
    #[track_caller]
    fn frame(&mut self, events: Vec<Event>, typed: Typed, leaving: bool) {
        let before = Seen::of(&self.h);
        let waited = self.h.app.session.undo_waits();
        self.h.frames(1, events);
        let after = Seen::of(&self.h);
        let waits = self.h.app.session.undo_waits();
        let laying_out = self.laying_out > 0 || waited || waits;
        self.laying_out = self.laying_out.saturating_sub(1);
        let by = after.moved_since(&before);
        let moved = by.is_none_or(|by| by.abs().max_elem() > 0.01);

        // No text changes but by what is typed.
        let mut texts = before.texts.clone();
        assert!(!leaving || typed == Typed::Nothing);
        self.selected &= !leaving && matches!(typed, Typed::Nothing | Typed::SelectAll);
        self.selected |= typed == Typed::SelectAll;
        let edits = matches!(typed, Typed::D | Typed::Backspace);
        if edits && let Some(index) = before.written {
            assert_eq!(after.dual, before.dual, "D reached the shortcuts");
            let swallowed = moved && after.written.is_none() && after.texts == before.texts;
            if !swallowed {
                // None yet for a new note with nothing typed.
                let text = match texts.iter().position(|t| *t == before.text) {
                    Some(at) => &mut texts[at],
                    None => {
                        assert_eq!(before.text, "", "no note {index:?}");
                        texts.push(String::new());
                        texts.last_mut().unwrap()
                    }
                };
                let at = |char: usize| {
                    let mut starts = text.char_indices().map(|(byte, _)| byte);
                    starts.nth(char).unwrap_or(text.len())
                };
                let std::ops::Range { start, end } = before.cursor;
                match typed {
                    Typed::D => text.replace_range(at(start)..at(end), "d"),
                    // The letter before the cursor.
                    _ if start == end => {
                        text.replace_range(at(start.saturating_sub(1))..at(end), "");
                    }
                    _ => text.replace_range(at(start)..at(end), ""),
                }
            }
        }
        assert_eq!(after.texts, in_order(texts), "a note's text changed");
        // The pointer is never moved with the button held.
        let selected = self.selected || after.cursor.is_empty();
        assert!(selected, "selected {:?}", after.cursor);

        let Some(index) = before.written.filter(|_| !leaving) else {
            return;
        };
        let was = before.card(index).unwrap();
        let now = after.card(index).copied();
        let writes = after.written == Some(index);
        if laying_out {
            if self.at_rest || !moved || before.held == Some(index) {
                assert!(writes, "another layout took the keys");
                let card = now.expect("another layout closed the card");
                if after.view != before.view || after.scale != before.scale {
                    after.can_write_in(&card);
                }
            }
            return;
        }
        if before.held == Some(index) {
            assert!(now.is_some(), "a held card is gone");
            return;
        }
        assert_eq!(after.held, None, "held though no layout changed");
        let Some(by) = by else {
            assert!(now.is_none(), "over another page");
            return;
        };
        if after.scale != before.scale {
            // Where the pages are fitted, each at its own scale.
            return;
        }
        // A new one hangs from its icon while that shows, and then goes
        // with its page.
        let new = index == CardId::New;
        let icon = was.stand.icon.translate(by);
        let hangs = was.stand.place.is_none() || new && after.view.intersects(icon);
        let there = (was.stand.place.filter(|_| !hangs)).map_or(icon, |place| place.translate(by));
        let shows = there.intersect(after.view.expand(1.5));
        if !shows.is_positive() || !after.icons.contains(&index) {
            // A card goes with its page.
            assert!(now.is_none(), "drawn out of view");
        } else if after.view.shrink(1.5).intersects(there) {
            assert!(writes, "it let go of the keys");
            let now = now.expect("gone though in view");
            if now.card.height() < was.card.height() - 0.5 && now.card.min != was.card.min + by {
                // It got lower with its text.
                after.can_write_in(&now);
                return;
            }
            // One that hangs from its icon is kept inside the view, and
            // grows as it is typed in.
            if !(hangs || new) || !(moved || edits) {
                let off = now.card.min - (was.card.min + by);
                assert!(off.abs().max_elem() < 1.01, "moved by {off:?} by itself");
            }
        }
    }

    fn idle(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(vec![], Typed::Nothing, false);
        }
    }

    /// Runs frames until the pages have stopped scrolling: what then
    /// moves a card isn't the reader's scrolling.
    fn come_to_rest(&mut self) {
        for _ in 0..200 {
            let before = self.h.app.last_scroll.unwrap().offset;
            self.idle(2);
            // At an edge the rest of a wheel's turn is still to come: it
            // scrolls the pages once another layout gives them room.
            let turning = self.h.ctx.input(|i| i.smooth_scroll_delta() != Vec2::ZERO);
            if !turning && self.h.app.last_scroll.unwrap().offset == before {
                self.at_rest = true;
                return;
            }
        }
        panic!("the pages never stop");
    }

    /// Presses a key in the field that has the keys, if one has.
    fn write(&mut self, typed: Typed) {
        if !self.h.app.cards.controls.iter().any(|(_, c)| c.focused) {
            return;
        }
        let (key, modifiers) = match typed {
            Typed::Nothing => return,
            Typed::D => (egui::Key::D, Modifiers::NONE),
            Typed::Backspace => (egui::Key::Backspace, Modifiers::NONE),
            Typed::SelectAll => (egui::Key::A, Modifiers::COMMAND),
        };
        let mut events = vec![key_with(key, modifiers, true)];
        if typed == Typed::D {
            events.push(Event::Text("d".into()));
        }
        events.push(key_with(key, modifiers, false));
        self.frame(events, typed, false);
    }

    fn release(&mut self) {
        if let Some(at) = self.pressed.take() {
            self.log.push("release".into());
            self.frame(vec![primary(at, false)], Typed::Nothing, false);
        }
    }

    fn wheel(&mut self, by: f32) {
        let frames = 1 + self.dice.below(12);
        self.log.push(format!("wheel {by} in {frames}"));
        let event = wheel(egui::MouseWheelUnit::Point, by, MouseWheelSource::Wheel);
        self.scroll(vec![event]);
        self.idle(frames);
    }

    /// Scrolls until little of the card being written shows at the top of
    /// the view, where a change of its height or the layout can take it
    /// out of view, and makes one.
    fn cut_off(&mut self) {
        // Where the pages can be scrolled.
        self.queue(Action::FitWidth);
        self.idle(4);
        let now = Seen::of(&self.h);
        let Some(card) = now.written.and_then(|index| now.card(index)) else {
            return;
        };
        // Over the card, the wheel would scroll its text.
        self.release();
        let aside = now.view.max - vec2(20.0, 5.0);
        self.frame(vec![Event::PointerMoved(aside)], Typed::Nothing, false);
        let left = self.dice.between(5.0, 80.0);
        self.wheel(now.view.min.y + left - card.card.max.y);
        if self.dice.one_in(2) {
            self.log.push("write it anew".into());
            self.come_to_rest();
            self.write(Typed::SelectAll);
            self.write(Typed::D);
            self.write(Typed::D);
        } else {
            for _ in 0..2 {
                self.queue(Action::ZoomIn);
            }
        }
    }

    /// The reader's own scrolling.
    fn scroll(&mut self, events: Vec<Event>) {
        self.at_rest = false;
        self.frame(events, Typed::Nothing, false);
    }

    /// Presses the button in the text of a card, and says whether there
    /// was one.
    fn press_in_a_card(&mut self) -> bool {
        let view = self.h.app.last_scroll.unwrap().inner;
        let cards = self.h.app.cards.controls.clone();
        if cards.is_empty() {
            return false;
        }
        let card = cards[self.dice.below(cards.len())].1;
        let text = card.text.intersect(card.card.shrink(8.0));
        let mut text = text.intersect(view.shrink(4.0));
        if card.scrolls {
            // Its scroll bar.
            text.max.x -= 16.0;
        }
        if !text.is_positive() {
            return false;
        }
        let at = pos2(
            self.dice.between(text.min.x, text.max.x),
            self.dice.between(text.min.y, text.max.y),
        );
        // Not the second click of two.
        self.h.time += 1.0;
        self.log.push(format!("press at {at:?}"));
        self.frame(vec![Event::PointerMoved(at)], Typed::Nothing, false);
        // A card takes no presses in the first frame that it is in.
        self.idle(1);
        // The pages may scroll still, and other cards lie over it.
        let was = Seen::of(&self.h);
        let mut under = was
            .cards
            .iter()
            .filter(|(_, c)| c.card.expand(6.0).contains(at));
        let (Some(&(index, controls)), None) = (under.next(), under.next()) else {
            return false;
        };
        // Text scrolled away lies under the buttons.
        let inside = controls
            .text
            .shrink(1.0)
            .intersect(controls.card.shrink(8.0));
        if !inside.contains(at) || at.y < controls.delete.max.y + 12.0 {
            return false;
        }
        self.frame(vec![primary(at, true)], Typed::Nothing, true);
        self.pressed = Some(at);
        if self.laying_out == 0
            && was.held.is_none()
            && let now = Seen::of(&self.h)
            && now.moved_since(&was) == Some(Vec2::ZERO)
        {
            assert_eq!(now.written, Some(index), "the press began nothing");
            let (was, now) = (was.card(index).unwrap(), now.card(index).unwrap());
            assert_eq!(was.card.min, now.card.min, "moved under the pointer");
        }
        true
    }

    /// Begins writing in a card, half of the times that none is written in.
    fn begin_perhaps(&mut self) {
        if self.pressed.is_none() && self.dice.one_in(2) && Seen::of(&self.h).written.is_none() {
            self.press_in_a_card();
        }
    }

    fn lay_out(&mut self, name: String, change: impl FnOnce(&mut Harness)) {
        self.begin_perhaps();
        self.log.push(name);
        self.come_to_rest();
        change(&mut self.h);
        self.laying_out = 4;
        self.idle(1);
    }

    fn queue(&mut self, action: Action) {
        self.lay_out(format!("{action:?}"), |h| h.app.queue(action));
    }

    fn step(&mut self) {
        if self.dice.one_in(3) {
            self.release();
        }
        match self.dice.below(29) {
            0..6 => {
                let selects = self.dice.one_in(4);
                let typed = [Typed::D, Typed::D, Typed::Backspace][self.dice.below(3)];
                let most = [4, 12][self.dice.below(2)];
                let times = self.dice.below(most);
                self.log
                    .push(format!("select all: {selects}, {times} {typed:?}"));
                if selects {
                    self.write(Typed::SelectAll);
                }
                for _ in 0..times {
                    self.write(typed);
                }
            }
            6..10 if self.pressed.is_none() => {
                self.press_in_a_card();
            }
            10 | 11 => {
                let frames = self.dice.below(60);
                self.log.push(format!("wait {frames}"));
                self.idle(frames);
            }
            12..14 => {
                self.begin_perhaps();
                let by = self.dice.between(-300.0, 300.0);
                self.wheel(by);
            }
            26..29 => self.cut_off(),
            14 | 24 | 25 => {
                self.begin_perhaps();
                if self.dice.one_in(2) {
                    let page = self.dice.below(self.h.app.view.layout().page_count());
                    self.log.push(format!("go to {page}"));
                    self.come_to_rest();
                    self.h.app.arrival = Some((Target::Page(page), true));
                    self.scroll(vec![]);
                    self.idle(3);
                    return;
                }
                let key = [egui::Key::PageDown, egui::Key::PageUp][self.dice.below(2)];
                self.log.push(format!("{key:?}"));
                let event = |pressed| key_with(key, Modifiers::NONE, pressed);
                self.scroll(vec![event(true), event(false)]);
            }
            15 => {
                let size = vec2(
                    self.dice.between(420.0, 1700.0).round(),
                    self.dice.between(300.0, 1100.0).round(),
                );
                self.lay_out(format!("{size:?}"), |h| h.size = size);
            }
            16 => {
                let action = [Action::ToggleSidebar, Action::ToggleNotes][self.dice.below(2)];
                self.queue(action);
            }
            17 => self.queue(Action::ToggleScaleToFit),
            18 => {
                let zooms = [
                    Action::ZoomIn,
                    Action::ZoomOut,
                    Action::FitWidth,
                    Action::FitPage,
                ];
                let action = zooms[self.dice.below(4)];
                for _ in 0..=self.dice.below(3) {
                    self.queue(action);
                }
            }
            19 => {
                let modes = [
                    Action::ToggleContinuous,
                    Action::ToggleDual,
                    Action::ToggleOddLeft,
                    Action::ToggleGapless,
                ];
                let action = modes[self.dice.below(4)];
                self.log.push(format!("{action:?}"));
                self.come_to_rest();
                at_once(&mut self.h, &[action]);
                self.laying_out = 4;
                self.idle(1);
            }
            20 | 21 => match self.unread.take() {
                Some(engine) => {
                    self.log.push("read".into());
                    engine.open_gate();
                    let deadline = std::time::Instant::now() + Harness::UNTIL;
                    while self.h.app.session.is_looking() {
                        assert!(std::time::Instant::now() < deadline, "never read");
                        std::thread::sleep(std::time::Duration::from_millis(1));
                        self.idle(1);
                    }
                }
                None => {
                    self.versions += 1;
                    let version = self.versions;
                    self.log.push(format!("version {version}"));
                    self.come_to_rest();
                    let engine = pages_of(&mut self.dice, version).gated();
                    let key = format!("version {version}");
                    let key = DocKey::new(key.as_bytes(), std::path::Path::new("/test.pdf"));
                    let bytes = PdfBytes::from(vec![version as u8]);
                    self.h.bring(Arc::new(engine.clone()), bytes, key);
                    self.unread = Some(engine);
                    self.laying_out = 4;
                    self.idle(1);
                }
            },
            22 if self.pressed.is_none()
                && !self.h.app.session.annotations().items().is_empty() =>
            {
                let count = self.h.app.session.annotations().items().len();
                let place = self.dice.below(count);
                let index = self.h.id(place);
                if !self.h.app.cards.open.contains(&index) {
                    self.log.push(format!("open {place}"));
                    self.h.app.cards.open.push(index);
                    self.idle(2);
                }
            }
            23 if self.pressed.is_none() => {
                if self.dice.one_in(2) {
                    self.log.push("Esc".into());
                    let event = key_with(egui::Key::Escape, Modifiers::NONE, true);
                    self.frame(vec![event], Typed::Nothing, true);
                } else if let Some(page) = self.h.app.view.centre_page()
                    && matches!(
                        self.h.app.session.texts().get(page),
                        PageTextState::Known(_)
                    )
                {
                    self.log.push(format!("new on {page}"));
                    let at = noido_engine::Location {
                        part: page,
                        char: self.dice.below(5),
                    };
                    // By a click on the page, which first takes the keys
                    // from a field.
                    self.frame(
                        vec![Event::PointerMoved(pos2(1.0, 1.0))],
                        Typed::Nothing,
                        false,
                    );
                    if let Some(id) = self.h.ctx.memory(|m| m.focused()) {
                        self.h.ctx.memory_mut(|m| m.surrender_focus(id));
                    }
                    self.frame(vec![], Typed::Nothing, true);
                    let app = &mut self.h.app;
                    app.cards.write_new(at, &mut app.session);
                    self.frame(vec![], Typed::Nothing, true);
                }
            }
            _ => {}
        }
    }
}

/// Has a writer do `steps` things for each of `seeds`. Prints what they
/// did before a failure.
fn write_at_random(seeds: std::ops::Range<u64>, steps: usize) {
    for seed in seeds {
        let mut writer = Writer::new(seed);
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for _ in 0..steps {
                writer.step();
            }
        }));
        if let Some(engine) = &writer.unread {
            engine.open_gate();
        }
        if let Err(why) = done {
            println!("seed {seed}: {}", writer.log.join("; "));
            std::panic::resume_unwind(why);
        }
    }
}

/// Whatever comes in between: what is typed goes into the note and
/// nowhere else, no other text changes, a card moves only when it has to,
/// and only the reader's own scrolling takes it away.
///
/// `NOIDO_SEEDS=0..5000` runs those instead, by hand.
#[test]
fn notes_are_written_whole_whatever_happens_meanwhile() {
    let seeds = std::env::var("NOIDO_SEEDS").ok().map(|seeds| {
        let (from, to) = seeds.split_once("..").expect("a range, as 0..5000");
        from.parse().unwrap()..to.parse().unwrap()
    });
    write_at_random(seeds.unwrap_or(0..60), 60);
}

#[test]
fn a_draft_is_saved_with_the_document() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "old");
    open_card(&mut h, index);
    type_in(&mut h, index, "typed");
    let state = h.app.session.whole_state().unwrap();
    let text = &state.annotations[0].note.as_ref().unwrap().text;
    assert!(text.contains("typed"), "{text}");
    assert_eq!(
        note_text(&h, index).as_deref(),
        Some("old"),
        "the draft was written"
    );
}

#[test]
fn an_anchoring_answer_keeps_the_draft() {
    let (mut h, engine) = selecting_gated();
    highlight_the_cat(&mut h);
    h.app.select.clear();
    let id = h.app.session.annotations().ids()[0];
    assert!(h.app.session.annotations_mut().set_note_text(id, "old"));
    h.frames(1, vec![]);
    open_card(&mut h, 0);
    type_in(&mut h, 0, "typed");
    engine.open_gate();
    h.until(|h| h.app.session.annotations().items()[0].quote.is_some());
    h.frames(2, vec![]);
    assert!(notes::draft_is(&h.app.session, h.id(0).into()));
    assert_eq!(note_text(&h, 0).as_deref(), Some("old"));
    assert!(h.app.session.draft().unwrap().text.contains("typed"));
}
