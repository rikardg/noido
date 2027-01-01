use super::*;

// ---- Notes ----

#[test]
fn a_note_icon_is_large_and_outlined_in_black() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "a note");
    let icon = icon_of(&h, index);
    assert_eq!(icon.size(), vec2(22.0, 22.0));
    let is_outline = |r: &egui::epaint::RectShape| {
        icon.contains_rect(r.rect)
            && r.rect.width() > icon.width() - 4.0
            && r.stroke.color == egui::Color32::BLACK
            && r.stroke.width >= 1.5
    };
    assert!(h.painted_rects().any(is_outline), "no black outline");
}

#[test]
fn a_spot_note_draws_an_icon_above_its_caret() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "a note");
    let icon = icon_of(&h, index);
    let caret = caret_on_screen(&h, 0, 7);
    assert!(
        (icon.width() - crate::notes::ICON_SIZE).abs() < 0.01,
        "{icon:?}"
    );
    assert!(
        (icon.height() - crate::notes::ICON_SIZE).abs() < 0.01,
        "{icon:?}"
    );
    assert!((icon.max.y - caret.min.y).abs() < 0.5, "{icon:?} {caret:?}");
    assert!((icon.min.x - caret.min.x).abs() < 0.5, "{icon:?} {caret:?}");
    h.press(egui::Key::Equals, Modifiers::COMMAND);
    h.frames(3, vec![]);
    let zoomed = icon_of(&h, index);
    assert!(
        (zoomed.width() - crate::notes::ICON_SIZE).abs() < 0.01,
        "{zoomed:?}"
    );
    let caret = caret_on_screen(&h, 0, 7);
    assert!(
        (zoomed.max.y - caret.min.y).abs() < 0.5,
        "{zoomed:?} {caret:?}"
    );
}

#[test]
fn a_highlight_note_draws_its_icon_at_the_highlights_end() {
    let (mut h, _) = selecting();
    noted_cat(&mut h, "why");
    let icon = icon_of(&h, 0);
    let end = caret_on_screen(&h, 0, 7);
    assert!((icon.min.x - end.min.x).abs() < 0.5, "{icon:?} {end:?}");
    assert!((icon.max.y - end.min.y).abs() < 0.5, "{icon:?} {end:?}");
}

#[test]
fn a_plain_highlight_has_no_icon() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    h.frames(1, vec![]);
    assert!(h.app.note_icons.is_empty(), "{:?}", h.app.note_icons);
}

#[test]
fn a_press_on_an_icon_is_not_the_texts() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 12, "here");
    let icon = icon_of(&h, index);
    // Shift+drag from the icon across the line under it selects
    // nothing: the press was the note's.
    let to = screen_pos(&h, 0, 200.0, 115.0);
    h.modifiers = Modifiers::SHIFT;
    h.drag(icon.center(), to - icon.center());
    h.frames(1, vec![]);
    h.modifiers = Modifiers::NONE;
    assert_eq!(h.app.select.selection, None);
    assert_eq!(h.app.select.editing, None);
}

#[test]
fn two_notes_at_one_spot_pick_the_newest() {
    let (mut h, _) = selecting();
    add_spot(&mut h, 0, 7, "first");
    let second = add_spot(&mut h, 0, 7, "second");
    let icon = icon_of(&h, second);
    assert_eq!(h.app.note_at(icon.center()), Some(second.into()));
}

#[test]
fn clicks_on_one_icon_go_through_the_notes_at_its_spot() {
    let (mut h, _) = selecting();
    let first = add_spot(&mut h, 0, 7, "first");
    let second = add_spot(&mut h, 0, 7, "second");
    let near = add_spot(&mut h, 0, 5, "another spot");
    let icon = icon_of(&h, second).right_center() - vec2(1.0, 0.0);
    assert!(!icon_of(&h, near).contains(icon), "not apart");
    for _ in 0..2 {
        for open in [vec![second], vec![first], vec![]] {
            h.click(icon);
            h.frames(1, vec![]);
            assert_eq!(h.app.cards.open, open);
            // The pointer is still on the icon, but nothing is peeked at.
            assert_eq!(notes_drawn(&h), open);
            hover(&mut h, icon - vec2(2.0, 0.0));
            h.frames(30, vec![]);
            assert_eq!(notes_drawn(&h), open);
        }
    }
    let off = away(&h);
    hover(&mut h, off);
    hover(&mut h, icon);
    h.frames(1, vec![]);
    assert_eq!(notes_drawn(&h), [second]);
}

/// Opens `index`'s card by its icon and closes it the same way, the
/// pointer left on the icon.
fn open_and_close(h: &mut Harness, index: impl Which) -> egui::Pos2 {
    open_card(h, index);
    let at = icon_of(h, index).center();
    h.click(at);
    assert!(notes_drawn(h).is_empty(), "still shown");
    h.frames(30, vec![]);
    assert!(notes_drawn(h).is_empty(), "shown again");
    at
}

#[test]
fn a_card_closed_by_its_icon_is_peeked_at_once_the_icon_moves_away_and_back() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "here");
    let at = open_and_close(&mut h, index);
    let before = icon_of(&h, index);
    let wheel = |down: f32| {
        let unit = egui::MouseWheelUnit::Point;
        wheel(unit, -down, egui::MouseWheelSource::Unknown)
    };
    h.frames(30, vec![wheel(60.0)]);
    assert!(!icon_of(&h, index).contains(at), "it didn't scroll");
    assert!(notes_drawn(&h).is_empty());
    h.frames(30, vec![wheel(-60.0)]);
    assert!((icon_of(&h, index).min - before.min).length() < 2.0);
    assert_eq!(notes_drawn(&h), [index]);
}

#[test]
fn after_a_card_is_closed_by_its_icon_another_ones_icon_is_peeked_at() {
    let (mut h, _) = selecting();
    let under = add_spot(&mut h, 0, 6, "under");
    let over = add_spot(&mut h, 0, 7, "over");
    let (a, b) = (icon_of(&h, under), icon_of(&h, over));
    assert!(a.intersects(b) && a.min.x < b.min.x, "{a:?} {b:?}");
    let on = |h: &mut Harness, at: egui::Pos2| {
        hover(h, at);
        h.frames(1, vec![]);
        notes_drawn(h)
    };
    open_card(&mut h, over);
    h.click(b.center());
    h.frames(1, vec![]);
    assert!(notes_drawn(&h).is_empty());
    let left = a.left_center() + vec2(1.0, 0.0);
    assert_eq!(on(&mut h, left), [under]);
}

#[test]
fn a_card_in_the_margin_closed_by_its_icon_is_not_peeked_at() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    let at = open_and_close(&mut h, 1);
    h.click(at);
    h.frames(1, vec![]);
    assert_eq!(notes_drawn(&h), [h.id(1)]);
    assert!(in_the_margin(&h, 1));
}

#[test]
fn an_emptied_note_clicked_away_leaves_no_peek_at_those_under_it() {
    // At the same spot, and under a part of its icon.
    for char in [7, 6] {
        let (mut h, _) = selecting();
        let emptied = add_spot(&mut h, 0, 7, "x");
        let other = add_spot(&mut h, 0, char, "still there");
        // The last at its spot, and where only its icon is.
        let shared = icon_of(&h, emptied).intersect(icon_of(&h, other));
        assert!(shared.is_positive());
        let icon = if char == 7 {
            shared.center()
        } else {
            shared.right_center() + vec2(1.0, 0.0)
        };
        while h.app.cards.open != [emptied] {
            h.click(icon);
            h.frames(1, vec![]);
        }
        h.app.cards.write(emptied, &mut h.app.session);
        h.app.session.write_text("");
        h.click(icon);
        for _ in 0..30 {
            assert_eq!(h.app.session.annotations().items().len(), 1, "{char}");
            assert!(notes_drawn(&h).is_empty(), "{char}");
            h.frames(1, vec![]);
        }
        let off = away(&h);
        hover(&mut h, off);
        let icon = icon_of(&h, 0).center();
        hover(&mut h, icon);
        h.frames(1, vec![]);
        assert_eq!(notes_drawn(&h), [h.id(0)], "{char}");
    }
}

#[test]
fn a_new_note_at_a_spot_closed_by_a_click_can_be_opened() {
    let (mut h, _) = selecting();
    let first = add_spot(&mut h, 0, 7, "first");
    let at = open_and_close(&mut h, first);
    let second = add_spot(&mut h, 0, 7, "second");
    h.frames(2, vec![]);
    assert!(notes_drawn(&h).is_empty());
    h.click(at);
    h.frames(1, vec![]);
    assert_eq!(notes_drawn(&h), [second]);
}

#[test]
fn a_note_emptied_at_a_spot_gives_way_to_the_one_before_it() {
    let (mut h, _) = selecting();
    let first = add_spot(&mut h, 0, 7, "first");
    let second = add_spot(&mut h, 0, 7, "x");
    open_card(&mut h, second);
    type_in(&mut h, second, "");
    h.press(egui::Key::End, Modifiers::NONE);
    h.press(egui::Key::Backspace, Modifiers::NONE);
    h.frames(1, vec![]);
    let icon = icon_of(&h, second).center();
    h.click(icon);
    h.frames(2, vec![]);
    assert_eq!(
        h.app.session.annotations().items().len(),
        1,
        "not taken away"
    );
    assert_eq!(note_text(&h, first).as_deref(), Some("first"));
    assert_eq!(h.app.cards.open, vec![first]);
}

/// Begins a new note in "the cat", where a note at char 7 is too, and
/// types `text`. Returns the middle of its icon.
fn begin_note(h: &mut Harness, text: &str) -> egui::Pos2 {
    h.press(egui::Key::N, Modifiers::NONE);
    let at = screen_pos(h, 0, 112.0, 95.0);
    h.click(at);
    h.frames(2, vec![]);
    if !text.is_empty() {
        h.typed(text);
    }
    h.frames(1, vec![]);
    assert!(notes::draft_is(&h.app.session, CardId::New), "not begun");
    icon_of(h, CardId::New).center()
}

/// Clicks at `at`, and returns the notes whose cards were drawn at any
/// time from the press until well after the release.
fn drawn_during_a_click(h: &mut Harness, at: egui::Pos2) -> Vec<CardId> {
    let mut drawn = Vec::new();
    let mut frame = |h: &mut Harness, events| {
        h.frames(1, events);
        drawn.extend(notes_drawn(h));
    };
    frame(h, vec![Event::PointerMoved(at)]);
    frame(h, vec![primary(at, true)]);
    frame(h, vec![]);
    frame(h, vec![]);
    frame(h, vec![primary(at, false)]);
    for _ in 0..30 {
        frame(h, vec![]);
    }
    drawn.retain(|&i| i != CardId::New);
    drawn.sort_unstable();
    drawn.dedup();
    drawn
}

#[test]
fn a_click_on_the_icon_of_a_new_note_saves_it_and_closes_its_card() {
    for in_margin in [false, true] {
        let (mut h, _) = selecting();
        if in_margin {
            h.size = vec2(1600.0, 1000.0);
            h.press(egui::Key::F, Modifiers::NONE);
            h.frames(2, vec![]);
        }
        let icon = begin_note(&mut h, "ab");
        for _ in 0..2 {
            h.click(icon);
            assert_eq!(note_text(&h, 0).as_deref(), Some("ab"));
            for _ in 0..30 {
                assert!(notes_drawn(&h).is_empty(), "margin: {in_margin}");
                h.frames(1, vec![]);
            }
            assert_eq!(h.app.cards.open, []);
            h.click(icon);
            h.frames(1, vec![]);
            assert_eq!(h.app.cards.open, [h.id(0)]);
            assert_eq!(notes_drawn(&h), [h.id(0)]);
            assert_eq!(in_the_margin(&h, 0), in_margin);
        }
        assert_eq!(h.app.session.annotations().items().len(), 1);
    }
}

#[test]
fn a_click_on_the_icon_of_a_new_note_goes_on_to_the_older_one_there() {
    for older_open in [false, true] {
        let (mut h, _) = selecting();
        let older = add_spot(&mut h, 0, 7, "older");
        if older_open {
            open_card(&mut h, older);
        }
        let icon = begin_note(&mut h, "ab");
        for open in [vec![0], vec![], vec![1], vec![0]] {
            h.click(icon);
            h.frames(30, vec![]);
            assert_eq!(note_text(&h, 1).as_deref(), Some("ab"));
            let open: Vec<_> = open.into_iter().map(|place| h.id(place)).collect();
            assert_eq!(h.app.cards.open, open, "older open: {older_open}");
            assert_eq!(notes_drawn(&h), open, "older open: {older_open}");
        }
    }
}

#[test]
fn a_click_on_the_icon_of_an_empty_new_note_shows_no_other() {
    for show_notes in [false, true] {
        // None there, one at the same spot, and one partly under it.
        for char in [None, Some(7), Some(6)] {
            let name = format!("shown: {show_notes}, {char:?}");
            let (mut h, _) = selecting();
            if let Some(char) = char {
                let older = add_spot(&mut h, 0, char, "older");
                if show_notes {
                    // Hidden, so that it could be peeked at.
                    showing(&mut h);
                    h.click(icon_of(&h, older).center());
                    let off = away(&h);
                    hover(&mut h, off);
                    h.frames(30, vec![]);
                    assert!(notes_drawn(&h).is_empty());
                }
            }
            let icon = begin_note(&mut h, "");
            // Where the icon of the older one is too.
            let icon = icon - vec2(2.0, 0.0);
            let count = h.app.session.annotations().items().len();
            let drawn = drawn_during_a_click(&mut h, icon);
            assert!(drawn.is_empty(), "{name}: {drawn:?}");
            assert_eq!(h.app.session.annotations().items().len(), count, "{name}");
            assert_eq!(h.app.session.draft(), None, "{name}");
            if char.is_some() {
                let off = away(&h);
                hover(&mut h, off);
                hover(&mut h, icon);
                h.frames(1, vec![]);
                assert_eq!(notes_drawn(&h), [h.id(0)], "{name}");
            }
        }
    }
}

#[test]
fn a_press_on_the_icon_of_a_new_note_let_go_elsewhere_closes_nothing() {
    let (mut h, _) = selecting();
    add_spot(&mut h, 0, 7, "older");
    let icon = begin_note(&mut h, "ab");
    let to = away(&h);
    h.drag(icon, to - icon);
    h.frames(30, vec![]);
    // It is still written in, as after any drag on the pages.
    assert_eq!(notes_drawn(&h), [CardId::New]);
    h.typed("c");
    h.click(to);
    h.frames(30, vec![]);
    assert_eq!(note_text(&h, 1).as_deref(), Some("abc"));
    assert!(notes_drawn(&h).is_empty());
}

#[test]
fn with_notes_shown_a_click_on_the_icon_of_a_new_note_saves_and_hides_it() {
    for older in [false, true] {
        let (mut h, _) = selecting();
        if older {
            add_spot(&mut h, 0, 7, "older");
        }
        showing(&mut h);
        let icon = begin_note(&mut h, "ab");
        let made = usize::from(older);
        let all: Vec<usize> = (0..=made).collect();
        let off = away(&h);
        for shown in [vec![], all.clone(), vec![], all] {
            h.click(icon);
            // A hidden one is peeked at while the pointer is there.
            hover(&mut h, off);
            h.frames(30, vec![]);
            assert_eq!(note_text(&h, made).as_deref(), Some("ab"));
            let shown: Vec<_> = shown.into_iter().map(|place| h.id(place)).collect();
            assert_eq!(notes_drawn(&h), shown, "older: {older}");
        }
    }
}

#[test]
fn with_notes_shown_a_click_on_the_icon_of_an_empty_new_note_hides_no_other() {
    let (mut h, _) = selecting();
    let older = add_spot(&mut h, 0, 7, "older");
    showing(&mut h);
    let icon = begin_note(&mut h, "");
    h.click(icon);
    h.frames(30, vec![]);
    assert_eq!(h.app.session.annotations().items().len(), 1);
    assert_eq!(notes_drawn(&h), [older]);
}

#[test]
fn a_tap_on_a_note_icon_opens_and_closes_its_card() {
    for show_notes in [false, true] {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "here");
        if show_notes {
            showing(&mut h);
        }
        let icon = icon_of(&h, index).center();
        let off = away(&h);
        for times in 1..=4 {
            h.tap(icon);
            if !show_notes {
                h.frames(30, vec![]);
                let shown = if times % 2 == 1 { vec![index] } else { vec![] };
                assert_eq!(notes_drawn(&h), shown, "tap {times}");
            }
            hover(&mut h, off);
            h.frames(30, vec![]);
            let open = (times % 2 == 1) != show_notes;
            let shown = if open { vec![index] } else { vec![] };
            assert_eq!(notes_drawn(&h), shown, "shown: {show_notes}, tap {times}");
        }
    }
}

#[test]
fn a_tap_on_the_icon_of_a_new_note_saves_it_and_closes_its_card() {
    for show_notes in [false, true] {
        let (mut h, _) = selecting();
        if show_notes {
            showing(&mut h);
        }
        let icon = begin_note(&mut h, "ab");
        let off = away(&h);
        for shown in [vec![], vec![0], vec![]] {
            h.tap(icon);
            hover(&mut h, off);
            h.frames(30, vec![]);
            assert_eq!(note_text(&h, 0).as_deref(), Some("ab"));
            let shown: Vec<_> = shown.into_iter().map(|place: usize| h.id(place)).collect();
            assert_eq!(notes_drawn(&h), shown, "shown: {show_notes}");
        }
    }
    // Left empty, with one under it.
    let (mut h, _) = selecting();
    add_spot(&mut h, 0, 7, "older");
    let icon = begin_note(&mut h, "");
    h.tap(icon);
    for _ in 0..30 {
        assert!(notes_drawn(&h).is_empty());
        h.frames(1, vec![]);
    }
    assert_eq!(h.app.session.annotations().items().len(), 1);
    assert_eq!(h.app.session.draft(), None);
}

#[test]
fn a_tap_that_closes_a_menu_opens_no_note() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "here");
    let icon = icon_of(&h, index).center();
    open_menu(&mut h);
    h.tap(icon);
    h.frames(2, vec![]);
    assert!(!egui::Popup::is_any_open(&h.ctx), "menu still open");
    assert_eq!(h.app.cards.open, []);
    h.tap(icon);
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.open, [index]);
}

/// Deletes the text in `emptied`'s open card and clicks its icon, which
/// takes the note away: from then on only `here`, a note left at that
/// spot, is peeked at.
fn click_away_an_emptied_note(h: &mut Harness, emptied: AnnotationId, here: Option<AnnotationId>) {
    type_in(h, emptied, "");
    h.press(egui::Key::End, Modifiers::NONE);
    h.press(egui::Key::Backspace, Modifiers::NONE);
    h.frames(1, vec![]);
    let count = h.app.session.annotations().items().len();
    let icon = icon_of(h, emptied).center();
    h.click(icon);
    for frame in 0..5 {
        assert_eq!(
            h.app.session.annotations().items().len(),
            count - 1,
            "not taken away"
        );
        let peek = h.app.cards.peek;
        assert!(
            peek.is_none() || peek == here,
            "a peek at {peek:?}, frame {frame}"
        );
        let drawn = notes_drawn(h);
        assert!(
            drawn.iter().all(|i| i.note() == here),
            "{drawn:?}, frame {frame}"
        );
        h.frames(1, vec![]);
    }
}

#[test]
fn a_click_that_takes_an_emptied_note_away_peeks_at_no_other() {
    for show_notes in [false, true] {
        let (mut h, _) = selecting();
        let emptied = add_spot(&mut h, 0, 2, "x");
        let other = add_spot(&mut h, 0, 7, "elsewhere");
        assert!(emptied < other);
        if show_notes {
            // The other one hidden, so that it could be peeked at.
            showing(&mut h);
            h.click(icon_of(&h, other).center());
            let at = away(&h);
            hover(&mut h, at);
            h.frames(30, vec![]);
            assert_eq!(notes_drawn(&h), [emptied]);
        } else {
            open_card(&mut h, emptied);
        }
        click_away_an_emptied_note(&mut h, emptied, None);
    }
}

#[test]
fn an_emptied_note_under_another_ones_icon_peeks_at_none_elsewhere() {
    let (mut h, _) = selecting();
    let emptied = add_spot(&mut h, 0, 2, "x");
    let over = add_spot(&mut h, 0, 2, "at the same spot");
    add_spot(&mut h, 0, 7, "elsewhere");
    // On to the older of the two.
    open_card(&mut h, over);
    h.click(icon_of(&h, over).center());
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.open, [emptied]);
    click_away_an_emptied_note(&mut h, emptied, Some(over));
}

#[test]
fn a_click_on_a_peeked_cards_body_opens_it() {
    for show_notes in [false, true] {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "one line");
        h.app.session.set_card(index, Some([360.0, 160.0]), None);
        if show_notes {
            // Hidden by a click, it peeks all the same.
            showing(&mut h);
            h.click(icon_of(&h, index).center());
            let at = away(&h);
            hover(&mut h, at);
            h.frames(30, vec![]);
            assert!(cards_drawn(&h).is_empty());
        }
        let peek = |h: &mut Harness| {
            hover(h, icon_of(h, index).center());
            h.frames(2, vec![]);
            assert_eq!(h.app.cards.peek, Some(index), "no peek");
            controls_of(h, index)
        };
        // Its controls do what they did, and no more.
        let c = peek(&mut h);
        h.click(c.swatches[2].center());
        h.frames(1, vec![]);
        h.click(c.grip.center());
        h.frames(1, vec![]);
        assert_eq!(h.app.cards.peek, Some(index), "opened by a control");
        assert!(
            h.app
                .session
                .annotations()
                .get(index)
                .unwrap()
                .colour
                .is_some()
        );
        // Between the colours and the buttons, and under the text.
        for at in [
            pos2(
                (c.swatches[4].right() + c.auto.unwrap().0.left()) / 2.0,
                c.close.center().y,
            ),
            pos2(c.card.left() + 40.0, c.card.bottom() - 20.0),
        ] {
            let c = peek(&mut h);
            assert!(!c.text.contains(at) && c.card.contains(at), "{at} {c:?}");
            h.click(at);
            h.frames(1, vec![]);
            assert_eq!(h.app.cards.peek, None, "still a peek, clicked at {at}");
            let away = away(&h);
            hover(&mut h, away);
            h.frames(30, vec![]);
            assert_eq!(notes_drawn(&h), vec![index], "{at}");
            assert_eq!(h.app.session.draft(), None, "written in");
            // On an open card it does nothing.
            h.click(at);
            h.frames(1, vec![]);
            assert_eq!(notes_drawn(&h), vec![index], "{at}");
            let close = controls_of(&h, index).close.center();
            h.click(close);
            hover(&mut h, away);
            h.frames(30, vec![]);
            assert!(cards_drawn(&h).is_empty());
        }
    }
}

/// The card peeked at is opened, not the older one its icon goes on to.
#[test]
fn a_click_on_the_peek_at_a_shared_spot_opens_only_that_one() {
    let (mut h, _) = selecting();
    add_spot(&mut h, 0, 7, "first");
    let second = add_spot(&mut h, 0, 7, "second");
    let icon = icon_of(&h, second).center();
    hover(&mut h, icon);
    h.frames(2, vec![]);
    let card = controls_of(&h, second).card;
    h.click(card.left_center() + vec2(4.0, 0.0));
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.open, vec![second]);
}

/// Every card is shown, so the older one can be read; its icon is
/// under the newer one's all the same.
#[test]
fn with_notes_shown_an_icon_hides_and_shows_all_at_its_spot() {
    let (mut h, _) = selecting();
    h.size = vec2(1600.0, 1000.0);
    h.press(egui::Key::F, Modifiers::NONE);
    let first = add_spot(&mut h, 0, 7, "first");
    let second = add_spot(&mut h, 0, 7, "second");
    let other = add_spot(&mut h, 0, 2, "elsewhere");
    showing(&mut h);
    let icon = icon_of(&h, second).center();
    let all = vec![first, second, other];
    assert_eq!(notes_drawn(&h), all);
    let away = away(&h);
    let click = |h: &mut Harness| {
        h.click(icon);
        hover(h, away);
        h.frames(30, vec![]);
        notes_drawn(h)
    };
    assert_eq!(click(&mut h), vec![other]);
    assert_eq!(click(&mut h), all);
    // The older one closed by itself comes back too.
    let close = controls_of(&h, first).close.center();
    h.click(close);
    h.frames(1, vec![]);
    assert_eq!(notes_drawn(&h), vec![second, other]);
    assert_eq!(click(&mut h), vec![other]);
    assert_eq!(click(&mut h), all);
}

#[test]
fn a_note_on_a_list_item_has_its_icon_and_handle_at_the_items_end() {
    icon_and_handle_are_after_the_seeds("- Clean the tools\n- Order the seeds\n- Mend the gate\n");
}

/// The text shown for an image that is missing is longer than its place in
/// the source.
#[test]
fn a_note_that_ends_with_a_missing_image_has_its_icon_and_handle_after_its_text() {
    icon_and_handle_are_after_the_seeds(
        "- Clean the tools\n- Order ![the seeds](none.png)\n- Mend the gate\n",
    );
}

/// The second item of the list in `source` is highlighted and has a note: the
/// icon and the handle are at its end, not by the next item.
fn icon_and_handle_are_after_the_seeds(source: &str) {
    let bytes = markdown_bytes(source);
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = markdown_harness(&bytes, dir.path());
    let known = |h: &Harness| match h.app.session.texts().get(0) {
        noido_core::PageTextState::Known(text) => text.text().to_owned(),
        noido_core::PageTextState::Unknown => panic!("no text"),
    };
    let text = known(&h);
    let char_of = |words: &str| text[..text.find(words).unwrap()].chars().count();
    let (start, end) = (char_of("Order"), char_of("seeds") + "seeds".len());
    let caret = |char| Caret { page: 0, char };
    let mut item = Annotation::from_carets(
        caret(start),
        caret(end),
        HighlightColour::Yellow,
        &h.app.locations,
        |page| h.app.session.texts().get(page),
    )
    .unwrap();
    item.note = Some(noido_core::Note::new("in March"));
    h.app.session.annotations_mut().add(item);
    h.until(|h| h.app.note_icons.len() == 1);
    let icon = icon_of(&h, 0);
    let last = caret_on_screen(&h, 0, end);
    assert!((icon.min.x - last.min.x).abs() < 0.5, "{icon:?} {last:?}");
    assert!((icon.max.y - last.min.y).abs() < 0.5, "{icon:?} {last:?}");

    let span = |h: &Harness| h.app.session.annotations().items()[0].span();
    let whole = span(&h);
    let middle = caret_on_screen(&h, 0, start).center() + vec2(3.0, 0.0);
    h.click(middle);
    h.frames(1, vec![]);
    let handle = |h: &Harness| h.app.select.handles[1].expect("the end's handle shows");
    assert!((handle(&h).x - last.min.x).abs() < 0.5);
    assert!(handle(&h).y - last.max.y < last.height());
    // Shorter, on into the next item, and back.
    for (to, chars) in [
        (char_of("der the"), None),
        (char_of("the gate"), None),
        (end, Some(whole)),
    ] {
        let from = handle(&h);
        let by = caret_on_screen(&h, 0, to).max - caret_on_screen(&h, 0, shown_end(&h)).max;
        h.drag(from, by);
        h.frames(1, vec![]);
        match chars {
            Some(whole) => assert_eq!(span(&h), whole),
            None => assert_ne!(span(&h), whole),
        }
        assert_eq!(span(&h).0, whole.0);
    }
}

/// The character on the page where the first highlight ends.
fn shown_end(h: &Harness) -> usize {
    let item = &h.app.session.annotations().items()[0];
    item.carets(&h.app.locations).unwrap().1.char
}

/// On top of the others, as it is the one that the reader writes.
#[test]
fn the_icon_of_a_first_note_is_drawn_last() {
    let (mut h, _) = selecting();
    highlight_the_cat(&mut h);
    h.app.select.clear();
    add_spot(&mut h, 0, 8, "other");
    let (cat, other) = (h.id(0), h.id(1));
    assert!(h.app.session.begin_note(cat));
    h.frames(2, vec![]);
    let drawn: Vec<_> = h.app.note_icons.iter().map(|(id, _)| *id).collect();
    assert_eq!(drawn, [CardId::from(other), CardId::from(cat)]);
}
