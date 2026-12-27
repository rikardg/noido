use super::*;

// ---- Notes ----

#[test]
fn a_note_icon_is_large_and_outlined_in_black() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "a note");
    let icon = icon_of(&h, index);
    assert_eq!(icon.size(), vec2(22.0, 22.0));
    fn outline(shape: &egui::Shape, icon: Rect) -> bool {
        match shape {
            egui::Shape::Rect(r) => {
                icon.contains_rect(r.rect)
                    && r.rect.width() > icon.width() - 4.0
                    && r.stroke.color == egui::Color32::BLACK
                    && r.stroke.width >= 1.5
            }
            egui::Shape::Vec(shapes) => shapes.iter().any(|s| outline(s, icon)),
            _ => false,
        }
    }
    assert!(
        h.shapes.iter().any(|c| outline(&c.shape, icon)),
        "no black outline"
    );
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
    assert_eq!(h.app.note_at(icon.center()), Some(second));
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
            // The pointer is still on the icon: no peek over the open
            // one, and the newest's as ever with none open.
            let drawn = if open.is_empty() { vec![second] } else { open };
            assert_eq!(notes_drawn(&h), drawn);
        }
    }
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
    assert_eq!(h.app.annotations.items().len(), 1, "not taken away");
    assert_eq!(note_text(&h, first).as_deref(), Some("first"));
    assert_eq!(h.app.cards.open, vec![first]);
}

/// Deletes the text in `emptied`'s open card and clicks its icon, which
/// takes the note away: from then on only `here`, a note left at that
/// spot, is peeked at.
fn click_away_an_emptied_note(h: &mut Harness, emptied: usize, here: Option<usize>) {
    type_in(h, emptied, "");
    h.press(egui::Key::End, Modifiers::NONE);
    h.press(egui::Key::Backspace, Modifiers::NONE);
    h.frames(1, vec![]);
    let count = h.app.annotations.items().len();
    let icon = icon_of(h, emptied).center();
    h.click(icon);
    for frame in 0..5 {
        assert_eq!(h.app.annotations.items().len(), count - 1, "not taken away");
        let peek = h.app.cards.peek;
        assert!(
            peek.is_none() || peek == here,
            "a peek at {peek:?}, frame {frame}"
        );
        let drawn = notes_drawn(h);
        assert!(
            drawn.iter().all(|&i| Some(i) == here),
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
    click_away_an_emptied_note(&mut h, emptied, Some(over - 1));
}

#[test]
fn a_click_on_a_peeked_cards_body_opens_it() {
    for show_notes in [false, true] {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "one line");
        h.app
            .annotations
            .set_card(index, Some([360.0, 160.0]), None);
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
        assert!(h.app.annotations.items()[index].colour.is_some());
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
            assert_eq!(h.app.cards.draft, None, "written in");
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
