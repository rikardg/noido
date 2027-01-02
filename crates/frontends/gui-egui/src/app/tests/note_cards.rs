use super::*;

// ---- Note cards ----

#[test]
fn hovering_an_icon_peeks_and_leaving_closes_after_the_grace() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "peeked at");
    let at = icon_of(&h, index).center();
    hover(&mut h, at);
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.peek, Some(index));
    assert!(
        h.texts().iter().any(|t| t == "peeked at"),
        "{:?}",
        h.texts()
    );
    let at = away(&h);
    hover(&mut h, at);
    h.frames(5, vec![]);
    assert_eq!(h.app.cards.peek, Some(index), "gone before the grace");
    h.frames(30, vec![]);
    assert_eq!(h.app.cards.peek, None);
    assert!(!h.texts().iter().any(|t| t == "peeked at"));
}

#[test]
fn the_pointer_can_move_from_icon_into_the_peek() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "a long read");
    let at = icon_of(&h, index).center();
    hover(&mut h, at);
    h.frames(1, vec![]);
    let card = controls_of(&h, index).card;
    let at = card.center();
    hover(&mut h, at);
    h.frames(30, vec![]);
    assert_eq!(h.app.cards.peek, Some(index));
}

/// A window `size` large, with a note above character `char` of a long
/// line. Its icon is `y` points below the top of the pages.
fn noted_at(size: Vec2, y: f32, char: usize, text: &str) -> (Harness, AnnotationId) {
    let line = "x".repeat(80);
    let page: &[&str] = &[&line];
    let engine = TextEngine::new(&[page, page, page]).placed(|_| (72.0, 700.0));
    let mut h = searching(&engine);
    h.size = size;
    h.press(egui::Key::W, Modifiers::NONE);
    go_to(&mut h, 1);
    h.until(|h| matches!(h.app.session.texts().get(1), PageTextState::Known(_)));
    let index = add_spot(&mut h, 1, char, text);
    h.app.session.look_again(false);
    answered(&mut h);
    h.frames(2, vec![]);
    let view = h.app.last_scroll.unwrap().inner;
    let icon = crate::notes::icon_rect(caret_on_screen(&h, 1, char));
    let by = icon.min.y - view.min.y - y;
    hover(&mut h, view.max - vec2(30.0, 5.0));
    let (unit, source) = (egui::MouseWheelUnit::Point, MouseWheelSource::Trackpad);
    h.frames(30, vec![wheel(unit, -by, source)]);
    let off = icon_of(&h, index).min.y - view.min.y - y;
    assert!(off.abs() <= 1.0, "{off} from {y}");
    (h, index)
}

/// Hovers the icon of `index`, checks that its card stays where it is and
/// keeps its buttons and colours off the icon, and that the pointer gets
/// to them.
#[track_caller]
fn peeks_off_its_icon(h: &mut Harness, index: AnnotationId, name: &str) {
    let icon = icon_of(h, index);
    let view = h.app.last_scroll.unwrap().inner;
    hover(h, icon.center());
    assert_eq!(h.app.cards.peek, Some(index), "{name}: no peek");
    let first = controls_of(h, index);
    for part in first.swatches.iter().chain([&first.delete, &first.close]) {
        assert!(!part.intersects(icon), "{name}: {part:?} on {icon:?}");
        assert!(view.contains_rect(*part), "{name}: {part:?} in {view:?}");
    }
    assert!(!first.auto.unwrap().0.intersects(icon), "{name}");
    for _ in 0..5 {
        h.frames(1, vec![]);
        let now = controls_of(h, index).card.min;
        assert_eq!(now, first.card.min, "{name}: it moved");
    }
    let first = controls_of(h, index);
    // In steps slower than the time it stays for after the pointer left.
    for to in [first.delete, first.grip] {
        for step in 1..=2 {
            let at = icon.center() + (to.center() - icon.center()) * step as f32 / 2.0;
            hover(h, at);
            h.frames(20, vec![]);
            assert_eq!(h.app.cards.peek, Some(index), "{name}: closed at {at:?}");
            let now = controls_of(h, index).card;
            assert_eq!(now, first.card, "{name}: it moved");
        }
    }
    hover(h, icon.center());
    h.frames(1, vec![]);
}

/// Its card is pushed off the icon by no edge of the pages, however large
/// it is and wherever it was moved to.
#[test]
fn a_click_on_an_icon_hits_no_button_of_its_peek() {
    let long = ["a line"; 20].join("\n");
    let window = vec2(700.0, 900.0);
    let lowest = vec2(480.0, 300.0);
    for size in [window, lowest] {
        let bottom = size.y - 60.0 - 8.0;
        for y in [
            1.0,
            bottom / 2.0 - 11.0,
            bottom - 110.0,
            bottom - 60.0,
            bottom - 23.0,
        ] {
            for char in [0, 74] {
                for (text, given, offset) in [
                    ("something worth keeping\nand more", None, None),
                    (long.as_str(), None, None),
                    ("large", Some([330.0, 700.0]), None),
                    ("narrow", Some([200.0, 80.0]), None),
                    ("moved", None, Some([-40.0, 60.0])),
                    ("moved onto its icon", None, Some([-250.0, -10.0])),
                ] {
                    let name = format!("{size:?}, {y}, {char}, {text:.10}");
                    let (mut h, index) = noted_at(size, y, char, text);
                    h.app.session.set_card(index, given, offset);
                    peeks_off_its_icon(&mut h, index, &name);
                    let peek = controls_of(&h, index);
                    let icon = icon_of(&h, index).center();
                    let on_icon = !peek.card.contains(icon);
                    h.click(icon);
                    h.frames(2, vec![]);
                    let note = h
                        .app
                        .session
                        .annotations()
                        .get(index)
                        .unwrap()
                        .note
                        .as_ref();
                    assert_eq!(note.map(|n| n.text.as_str()), Some(text), "{name}");
                    if on_icon {
                        assert_eq!(h.app.cards.open, [index], "{name}: not opened");
                    }
                    let opened = controls_of(&h, index).card;
                    assert_eq!(opened.min, peek.card.min, "{name}: it moved");
                }
            }
        }
    }
}

/// Scrolls the pages by `by` points, down for a positive one, with the
/// pointer in a lower corner of the view, away from the cards: over one,
/// its text would scroll.
fn scroll_in_the_corner(h: &mut Harness, by: f32) {
    let view = h.app.last_scroll.unwrap().inner.shrink(5.0);
    let cards = cards_drawn(h);
    let corner = [view.right_bottom(), view.left_bottom()]
        .into_iter()
        .find(|at| !cards.iter().any(|(_, card)| card.contains(*at)))
        .expect("a corner without a card");
    hover(h, corner);
    let (unit, source) = (egui::MouseWheelUnit::Point, MouseWheelSource::Trackpad);
    h.frames(20, vec![wheel(unit, -by, source)]);
}

/// The reader moved it off its icon; the edges of the pages don't push it
/// back over that, whether or not it is written in.
#[test]
fn an_open_card_moved_by_hand_stays_off_its_icon_as_the_pages_scroll() {
    let text = "moved\nand kept";
    for offset in [[-200.0, 40.0], [-250.0, 40.0], [-200.0, -130.0]] {
        for given in [None, Some([330.0, 200.0])] {
            for (y, write) in [(400.0, false), (832.0 - 60.0, false), (400.0, true)] {
                let (mut h, index) = noted_at(vec2(700.0, 900.0), y, 40, text);
                h.app.session.set_card(index, given, Some(offset));
                open_card(&mut h, index);
                if write {
                    type_in(&mut h, index, "x");
                }
                let name = format!("{offset:?}, {given:?}, {y}, {write}");
                let view = h.app.last_scroll.unwrap().inner;
                let aside = controls_of(&h, index).card.min.x - icon_of(&h, index).min.x;
                let mut y = y;
                for by in [-7.0, 7.0] {
                    loop {
                        if !(10.0..view.height() - 30.0).contains(&(y - by)) {
                            break;
                        }
                        y -= by;
                        scroll_in_the_corner(&mut h, by);
                        let icon = icon_of(&h, index);
                        let card = controls_of(&h, index).card;
                        for part in buttons_of(&h, index) {
                            assert!(!part.intersects(icon), "{name}, {y}: {card:?}");
                        }
                        let now = card.min.x - icon.min.x;
                        assert!((now - aside).abs() < 1.0, "{name}, {y}: {now}");
                        assert!(view.expand(0.5).contains_rect(card), "{name}, {y}");
                    }
                }
                let icon = icon_of(&h, index);
                h.click(icon.center());
                h.frames(2, vec![]);
                if !write {
                    assert_eq!(h.app.cards.open, [], "{name}: not closed");
                }
                let left = note_text(&h, index).expect("the note is gone");
                assert_eq!(left.replace('x', ""), text, "{name}");
            }
        }
    }
}

/// Nor does it jump to another side as it grows.
#[test]
fn a_card_moved_by_hand_stays_off_its_icon_as_it_grows() {
    for (y, offset) in [(640.0, [-200.0, 40.0]), (150.0, [-200.0, -100.0])] {
        let (mut h, index) = noted_at(vec2(700.0, 900.0), y, 40, "line");
        h.app.session.set_card(index, None, Some(offset));
        open_card(&mut h, index);
        type_in(&mut h, index, "x");
        let view = h.app.last_scroll.unwrap().inner;
        let icon = icon_of(&h, index);
        let before = card_rect_of(&h, index);
        for line in 0..20 {
            h.press(egui::Key::Enter, Modifiers::NONE);
            keep_typing(&mut h, index, 1);
            let card = card_rect_of(&h, index);
            assert_eq!(card.min.x, before.min.x, "{y}, {line}");
            let below = |card: Rect| card.center().y > icon.center().y;
            assert_eq!(below(card), below(before), "{y}, {line}: {card:?}");
            assert!(view.expand(0.5).contains_rect(card), "{y}, {line}");
            assert!(!card.intersects(icon), "{y}, {line}: {card:?} on {icon:?}");
        }
    }
}

/// Its icon only keeps its text from growing: the reader may make it as large
/// as they like.
#[test]
fn a_card_above_its_icon_follows_the_grip_past_that() {
    let (mut h, index) = noted_at(vec2(700.0, 900.0), 300.0, 40, "line");
    h.app.session.set_card(index, None, Some([-200.0, -100.0]));
    open_card(&mut h, index);
    let before = controls_of(&h, index);
    let at = before.grip.center();
    hover(&mut h, at);
    h.frames(1, vec![primary(at, true)]);
    for down in (20..=140).step_by(20) {
        let by = vec2(0.0, down as f32);
        h.frames(1, vec![Event::PointerMoved(at + by)]);
        h.frames(2, vec![]);
        let card = card_rect_of(&h, index);
        assert_eq!(card.min, before.card.min, "{down}: it moved");
        let grown = card.height() - before.card.height();
        assert!((grown - by.y).abs() < 1.0, "{down}: {grown}");
    }
    let resized = card_rect_of(&h, index);
    assert!(resized.intersects(icon_of(&h, index)), "{resized:?}");
    h.frames(1, vec![primary(at + vec2(0.0, 140.0), false)]);
    h.frames(2, vec![]);
    assert_eq!(card_rect_of(&h, index), resized, "it changed when let go");
}

/// Writes 14 more lines in `card`, and says that the last one, its buttons
/// and its icon always show.
#[track_caller]
fn write_lines_in_view(h: &mut Harness, card: impl Which, name: &str) {
    let view = h.app.last_scroll.unwrap().inner.expand(0.5);
    for line in 0..14 {
        h.press(egui::Key::Enter, Modifiers::NONE);
        keep_typing(h, card, 1);
        h.frames(20, vec![]);
        let c = controls_of(h, card);
        let name = format!("{name}, {line}: {:?}", c.card);
        assert!(view.contains_rect(c.card), "{name} in {view:?}");
        let last = c.text.max.y;
        assert!(
            last <= c.card.max.y && last > c.delete.max.y,
            "{name}: {last}"
        );
        for part in buttons_of(h, card) {
            assert!(!part.intersects(icon_of(h, card)), "{name}");
        }
    }
}

/// How far below the top of the pages it is `up` points from their bottom,
/// in a window 900 points high.
fn from_the_bottom(up: f32) -> f32 {
    // The title bar and the margins above and below the pages.
    900.0 - TITLE_BAR_HEIGHT - 2.0 * 8.0 - up
}

/// Begins a new note whose icon is `y` points below the top of the pages.
fn new_note_at(y: f32, shown: bool) -> Harness {
    let (mut h, _) = noted_at(vec2(700.0, 900.0), y, 40, "gone");
    let at = h.app.session.annotations().items()[0].span().0;
    h.app.session.remove(h.app.session.annotations().ids()[0]);
    if shown {
        showing(&mut h);
    }
    let app = &mut h.app;
    app.cards.write_new(at, &mut app.session);
    h.frames(3, vec![]);
    h
}

#[test]
fn the_line_written_in_a_new_note_low_in_the_view_shows() {
    let card = CardId::New;
    for shown in [false, true] {
        for up in [23.0, 60.0, 110.0, 150.0] {
            let mut h = new_note_at(from_the_bottom(up), shown);
            let name = format!("shown: {shown}, {up}");
            let (icon, before) = (icon_of(&h, card), card_rect_of(&h, card));
            assert!(!before.intersects(icon), "{name}: {before:?} on {icon:?}");
            write_lines_in_view(&mut h, card, &name);
            let now = card_rect_of(&h, card);
            let below = |card: Rect| card.min.y > icon.max.y;
            assert_eq!(below(now), below(before), "{name}: it jumped");
        }
    }
}

/// It goes with its page, and doesn't stay at the edge of the view.
#[test]
fn a_new_note_scrolls_out_of_view_with_its_page() {
    let card = CardId::New;
    for (up, by) in [(700.0, 20.0), (60.0, -20.0)] {
        let mut h = new_note_at(from_the_bottom(up), false);
        h.press(egui::Key::Enter, Modifiers::NONE);
        // Its new height is known a frame later.
        h.frames(1, vec![]);
        let from = from_icon(&h, card);
        let mut steps = 0;
        while !cards_drawn(&h).is_empty() {
            let now = from_icon(&h, card);
            assert!((now - from).length() < 1.0, "{up}, {steps}: {now:?}");
            scroll_in_the_corner(&mut h, by);
            steps += 1;
            assert!(steps < 40, "{up}: it stays");
        }
    }
}

/// The place of a card written in is kept by the layout.
#[test]
fn the_line_written_low_in_the_view_shows_with_every_card_shown() {
    let ctx = selecting().0.ctx.clone();
    let least = crate::notes::card_least_height(&ctx, crate::notes::card_width(&ctx), true);
    // Below its icon the card has room for two lines, just, or for more.
    let just = 22.0 + noido_core::note_layout::GAP + least.ceil();
    for up in [just, just + 40.0] {
        let (mut h, index) = noted_at(vec2(700.0, 900.0), from_the_bottom(up), 40, "line");
        showing(&mut h);
        let before = card_rect_of(&h, index);
        type_in(&mut h, index, "x");
        write_lines_in_view(&mut h, index, &format!("{up}"));
        assert_eq!(card_rect_of(&h, index).min, before.min, "{up}: it moved");
        // The reader's own scrolling still takes it away, with its page.
        let view = h.app.last_scroll.unwrap().inner;
        let steps = ((view.max.y - before.min.y) / 20.0).ceil() as usize + 1;
        for _ in 0..steps {
            scroll_in_the_corner(&mut h, -20.0);
        }
        assert_eq!(cards_drawn(&h), [], "{up}");
    }
}

/// The reader can put the card so that Delete lies over its icon.
#[test]
fn a_click_on_delete_over_its_own_icon_deletes_nothing() {
    for shown in [false, true] {
        let begin = || {
            let (mut h, index) = noted_at(vec2(700.0, 900.0), 400.0, 40, "kept");
            open_card(&mut h, index);
            let c = controls_of(&h, index);
            let offset = vec2(11.0, 11.0) - (c.delete.center() - c.card.min);
            h.app.session.set_card(index, None, Some(offset.into()));
            if shown {
                showing(&mut h);
            }
            scroll_in_the_corner(&mut h, 3.0);
            h.time += 1.0;
            let delete = controls_of(&h, index).delete;
            assert!(delete.contains(icon_of(&h, index).center()));
            (h, index, delete)
        };
        let (mut h, index, delete) = begin();
        h.click(delete.center());
        assert_eq!(note_text(&h, index).as_deref(), Some("kept"), "{shown}");
        // As a click on the icon.
        assert!(!h.app.cards.open.contains(&index), "{shown}");
        assert_eq!(h.app.cards.hidden.contains(&index), shown);
        h.frames(30, vec![]);
        assert_eq!(notes_drawn(&h).is_empty(), !shown);
        // Beside the icon it is a click on Delete.
        let (mut h, index, delete) = begin();
        let beside = pos2(delete.min.x + 2.0, delete.center().y);
        assert!(!icon_of(&h, index).contains(beside));
        h.click(beside);
        assert!(h.app.session.annotations().items().is_empty(), "{shown}");
    }
}

/// The icon at the end of a line as long as its page is wide stands past
/// the page's edge, where the cards of the margin are.
#[test]
fn a_peek_in_a_margin_is_clear_of_an_icon_past_the_pages_edge() {
    let line = "x".repeat(80);
    let engine = TextEngine::new(&[&[line.as_str()]]).placed(|_| (130.0, 200.0));
    let mut h = searching(&engine);
    h.size = vec2(1600.0, 1000.0);
    h.press(egui::Key::F, Modifiers::NONE);
    h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
    let index = add_spot(&mut h, 0, 80, "at the edge");
    h.app.session.look_again(false);
    answered(&mut h);
    let icon = icon_of(&h, index);
    hover(&mut h, icon.center());
    h.frames(2, vec![]);
    let peek = controls_of(&h, index);
    assert!(peek.stand.in_margin);
    assert!(!peek.card.intersects(icon), "{:?} on {icon:?}", peek.card);
    // Nor does it move as it is written in.
    h.click(peek.text.center());
    h.frames(2, vec![]);
    keep_typing(&mut h, index, 2);
    assert_eq!(card_rect_of(&h, index).min, peek.card.min);
}

/// In a margin only just wide enough, beside an icon past the page's edge.
#[test]
fn a_card_in_a_tight_margin_is_scrolled_out_of_view_while_written_in() {
    let line = "x".repeat(80);
    let page: &[&str] = &[&line];
    let changes: [fn(&mut Harness); 2] = [
        |h| h.app.queue(Action::ToggleNotes),
        |h| h.app.queue(Action::ToggleGapless),
    ];
    let mut tight = 0;
    for width in (1050..1300).step_by(4) {
        let engine = TextEngine::new(&[page, page, page]).placed(|_| (130.0, 200.0));
        let mut h = searching(&engine);
        h.size = vec2(width as f32, 1000.0);
        h.press(egui::Key::F, Modifiers::NONE);
        h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
        let index = add_spot(&mut h, 0, 80, "at the edge");
        h.app.session.look_again(false);
        answered(&mut h);
        open_card(&mut h, index);
        if !controls_of(&h, index).stand.in_margin {
            continue;
        }
        tight += 1;
        if tight > 6 {
            break;
        }
        let view = h.app.last_scroll.unwrap().inner;
        let icon = icon_of(&h, index);
        let card = card_rect_of(&h, index);
        assert!(view.expand(0.5).contains_rect(card), "{width}: {card:?}");
        for part in buttons_of(&h, index) {
            assert!(!part.intersects(icon), "{width}: {part:?} on {icon:?}");
        }
        type_in(&mut h, index, "x");
        changes[tight % 2](&mut h);
        keep_typing(&mut h, index, 6);
        assert_eq!(h.app.cards.held, None, "{width}");
        for _ in 0..3 {
            scroll_in_the_corner(&mut h, 400.0);
        }
        assert_eq!(cards_drawn(&h), [], "{width}");
    }
    assert!(tight > 6, "no margin");
}

/// Two pages of eight full lines, 25 points apart on the page, with a note at
/// each of `chars` on the first page, in a window 700 points wide where cards
/// go on the page. The first note's icon is `y` points below the top of the
/// view.
fn noted_lines(height: f32, y: f32, chars: &[usize]) -> Harness {
    let line = "x".repeat(80);
    let page: &[&str] = &[line.as_str(); 8];
    let place = |line| (72.0, 280.0 + 25.0 * line as f32);
    let engine = TextEngine::new(&[page, page]).placed(place);
    let mut h = searching(&engine);
    h.size = vec2(700.0, height);
    h.press(egui::Key::W, Modifiers::NONE);
    h.until(|h| matches!(h.app.session.texts().get(0), PageTextState::Known(_)));
    for (i, char) in chars.iter().enumerate() {
        add_spot(&mut h, 0, *char, &format!("note {i}\nmore"));
    }
    h.app.session.look_again(false);
    answered(&mut h);
    let view = h.app.last_scroll.unwrap().inner;
    let by = icon_of(&h, 0).min.y - view.min.y - y;
    scroll_in_the_corner(&mut h, by);
    let off = icon_of(&h, 0).min.y - view.min.y - y;
    assert!(off.abs() <= 1.0, "{off} from {y}");
    h
}

/// Its card goes above its icon then, and stays there.
#[test]
fn a_card_keeps_off_the_icon_of_the_note_below() {
    for text in [11.0, 14.67] {
        let (first, second) = (3 * 80 + 72, 4 * 80 + 72);
        let mut h = noted_lines(900.0, 350.0, &[first, second]);
        text_size(&mut h, text);
        let (icon, other) = (icon_of(&h, 0).center(), icon_of(&h, 1));
        hover(&mut h, icon);
        h.frames(2, vec![]);
        let peek = card_rect_of(&h, 0);
        assert!(!peek.intersects(other), "{text}: {peek:?} on {other:?}");
        h.click(icon);
        h.frames(2, vec![]);
        assert_eq!(card_rect_of(&h, 0).min, peek.min, "{text}: it moved");
        for _ in 0..10 {
            scroll_in_the_corner(&mut h, 12.0);
            let card = card_rect_of(&h, 0);
            assert!(card.max.y < icon_of(&h, 0).min.y, "{text}: {card:?}");
        }
    }
}

/// So does the card of a new note, and the cards of the others keep clear of
/// it from the first frame.
#[test]
fn a_new_note_keeps_off_the_icon_of_the_note_below() {
    for shown in [false, true] {
        let (first, new) = (4 * 80 + 40, 3 * 80 + 40);
        let mut h = noted_lines(900.0, 350.0, &[first]);
        if shown {
            showing(&mut h);
        }
        let at = noido_core::Location { part: 0, char: new };
        h.app.cards.write_new(at, &mut h.app.session);
        for frame in 0..10 {
            h.frames(1, vec![]);
            let (card, other) = (card_rect_of(&h, CardId::New), icon_of(&h, 0));
            assert!(!card.intersects(other), "{shown}: {card:?} on {other:?}");
            assert!(none_overlap(&cards_drawn(&h)), "{shown}, {frame}");
        }
        let before = card_rect_of(&h, CardId::New).max;
        keep_typing(&mut h, CardId::New, 5);
        assert_eq!(card_rect_of(&h, CardId::New).max, before, "{shown}");
    }
}

type Button = fn(&crate::notes::Controls) -> Rect;

const BUTTONS: [Button; 4] = [
    |c| c.delete,
    |c| c.close,
    |c| c.swatches[0],
    |c| c.auto.expect("no A").0,
];

/// Where the second note of [`near_the_first`] has its icon under `button`
/// of the card of the first, and a point on both.
fn under_a_button(text: f32, button: Button) -> (usize, egui::Pos2) {
    let first = 3 * 80 + 40;
    let mut h = noted_lines(900.0, 30.0, &[first]);
    text_size(&mut h, text);
    hover_the_icon(&mut h, 0);
    let part = button(&controls_of(&h, 0)).shrink(2.0);
    let icon = |char| crate::notes::icon_rect(caret_on_screen(&h, 0, char));
    let under = |char| icon(char).shrink(2.0).intersect(part);
    let second = (first..8 * 80).find(|&char| under(char).is_positive());
    (second.unwrap(), under(second.unwrap()).center())
}

/// The other note whose icon is under a button of the first's card.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Other {
    Closed,
    Open,
    /// With Show notes on, and hidden.
    Hidden,
    /// Being made, with this written so far.
    New(&'static str),
}

/// Two notes with no room above the first icon: its card has to go over the
/// `other`, at `second`.
fn near_the_first(text: f32, second: usize, other: Other) -> Harness {
    let first = 3 * 80 + 40;
    let new = matches!(other, Other::New(_));
    let chars = [first, second];
    let mut h = noted_lines(900.0, 30.0, &chars[..if new { 1 } else { 2 }]);
    text_size(&mut h, text);
    match other {
        Other::Closed => {}
        Other::Open => open_card(&mut h, 1),
        Other::Hidden => {
            showing(&mut h);
            h.app.cards.hidden = h.app.session.annotations().ids().to_vec();
        }
        Other::New(text) => {
            let at = noido_core::Location {
                part: 0,
                char: second,
            };
            let app = &mut h.app;
            app.cards.write_new(at, &mut app.session);
            h.frames(4, vec![]);
            if !text.is_empty() {
                h.typed(text);
            }
        }
    }
    h.time += 1.0;
    let view = h.app.last_scroll.unwrap().inner;
    hover(&mut h, view.max - vec2(30.0, 5.0));
    h.frames(30, vec![]);
    assert_eq!(h.app.cards.peek, None);
    h
}

/// The highlights and notes but for their ids and dates, which one that a test
/// puts in the list itself gets at the next change.
fn without_records(h: &Harness) -> Vec<Annotation> {
    let items = h.app.session.annotations().items().iter().cloned();
    items
        .map(|annotation| Annotation {
            record: noido_core::Record::default(),
            ..annotation
        })
        .collect()
}

/// A reader who saw the icon may click it before noticing the card over it:
/// as the card comes up, or later, with the pointer's events in one frame or
/// in several.
#[test]
fn a_click_on_an_icon_under_the_buttons_of_a_peek_is_one_on_the_icon() {
    let others = [
        Other::Closed,
        Other::Open,
        Other::Hidden,
        Other::New("new"),
        Other::New(""),
    ];
    for (nth, button) in BUTTONS.into_iter().enumerate() {
        for text in [11.0, 14.67] {
            let (second, at) = under_a_button(text, button);
            let (to, press, release) = (
                Event::PointerMoved(at),
                primary(at, true),
                primary(at, false),
            );
            // The events of each frame.
            let apart = vec![vec![to.clone()], vec![press.clone()], vec![release.clone()]];
            let at_once = vec![vec![to.clone(), press.clone(), release.clone()]];
            let mut ways = vec![(2, apart.clone()), (2, at_once.clone())];
            if nth == 0 && text == 11.0 {
                let tapped = vec![vec![to.clone()], vec![press.clone(), release.clone()]];
                let moving = vec![vec![to.clone(), press.clone()], vec![release.clone()]];
                let held = vec![vec![to, press], vec![], vec![], vec![release]];
                ways.extend([(1, apart), (1, at_once), (1, tapped.clone())]);
                ways.extend([(2, tapped), (2, moving), (2, held)]);
            }
            for (other, (hovered, way)) in others.iter().flat_map(|o| ways.iter().map(|w| (*o, w)))
            {
                let name = format!("{text}, button {nth}, {other:?}, {hovered} frames, {way:?}");
                let mut h = near_the_first(text, second, other);
                let before = without_records(&h);
                let icon = icon_of(&h, 0).center();
                hover(&mut h, icon);
                h.frames(hovered - 1, vec![]);
                assert_eq!(h.app.cards.peek, Some(h.id(0)), "{name}");
                assert!(button(&controls_of(&h, 0)).contains(at), "{name}");
                for events in way {
                    h.frames(1, events.clone());
                }
                h.frames(3, vec![]);
                let now = without_records(&h);
                assert!(now.starts_with(&before), "{name}: {now:?}");
                let made: Vec<_> = (now.iter().skip(before.len()))
                    .map(|a| a.note.as_ref().unwrap().text.as_str())
                    .collect();
                let (new, open, hidden): (&[&str], _, _) = match other {
                    Other::Closed => (&[], vec![h.id(1)], vec![]),
                    Other::Open => (&[], vec![], vec![]),
                    Other::Hidden => (&[], vec![], vec![h.id(0)]),
                    Other::New("") => (&[], vec![], vec![]),
                    Other::New(text) => (&[text], vec![], vec![]),
                };
                let cards = &h.app.cards;
                assert_eq!(made, new, "{name}");
                assert_eq!((&cards.open, &cards.hidden), (&open, &hidden), "{name}");
                assert_eq!(h.app.session.draft(), None, "{name}");
            }
        }
    }
}

/// In a card that was opened the button is what the reader sees.
#[test]
fn delete_works_over_an_icon_in_a_card_that_was_opened() {
    for text in [11.0, 14.67] {
        let (second, at) = under_a_button(text, BUTTONS[0]);
        let mut h = near_the_first(text, second, Other::Closed);
        hover_the_icon(&mut h, 0);
        h.click(icon_of(&h, 0).center());
        h.frames(2, vec![]);
        h.time += 1.0;
        assert!(controls_of(&h, 0).delete.contains(at), "{text}");
        assert!(icon_of(&h, 1).contains(at), "{text}");
        h.click(at);
        assert_eq!(
            h.app.session.annotations().items().len(),
            1,
            "{text}: not deleted"
        );
    }
}

fn hover_the_icon(h: &mut Harness, index: usize) {
    h.time += 1.0;
    let at = icon_of(h, index).center();
    hover(h, at);
    h.frames(2, vec![]);
    assert_eq!(h.app.cards.peek, Some(h.id(index)), "no peek");
}

/// It is about as high as it was placed with, or the gap would grow with the
/// text.
#[test]
fn a_card_above_its_icon_stays_beside_it_while_it_is_typed_in() {
    let bottom = 900.0 - 60.0 - 8.0;
    for size in [11.0, 14.67] {
        let (mut h, index) = noted_at(vec2(700.0, 900.0), bottom - 60.0, 40, "line");
        text_size(&mut h, size);
        open_card(&mut h, index);
        let text = controls_of(&h, index).text;
        h.click(text.center());
        h.frames(2, vec![]);
        let before = card_rect_of(&h, index);
        for line in 0..12 {
            let gap = icon_of(&h, index).min.y - card_rect_of(&h, index).max.y;
            // It is measured with some slack.
            assert!((4.0..=15.0).contains(&gap), "{size}, {line}: {gap}");
            h.press(egui::Key::Enter, Modifiers::NONE);
            keep_typing(&mut h, index, 1);
        }
        assert!(card_rect_of(&h, index).height() > before.height() + 50.0);
    }
}

/// The bars cover the rest of it.
#[test]
fn an_icon_half_under_the_title_bar_opens_its_card_only_where_it_shows() {
    let (mut h, index) = noted_at(vec2(700.0, 900.0), 30.0, 40, "half hidden");
    scroll_in_the_corner(&mut h, 41.0);
    let view = h.app.last_scroll.unwrap().inner;
    let icon = icon_of(&h, index);
    assert!(icon.min.y < view.min.y && view.min.y < icon.max.y);
    hover(&mut h, pos2(icon.center().x, view.min.y - 3.0));
    h.frames(2, vec![]);
    assert_eq!((h.app.cards.peek, h.app.cards.lit), (None, None));
    hover(&mut h, pos2(icon.center().x, view.min.y + 3.0));
    h.frames(2, vec![]);
    assert_eq!(h.app.cards.peek, Some(index));
}

/// It grows away from the icon, on the side it was on, up to the edge of
/// the pages.
#[test]
fn a_card_hanging_low_in_the_view_stays_off_its_icon_as_it_grows() {
    let bottom = 900.0 - 60.0 - 8.0;
    // Below its icon with little room, and above it.
    for y in [bottom - 150.0, bottom - 60.0] {
        let (mut h, index) = noted_at(vec2(700.0, 900.0), y, 40, "line");
        let icon = icon_of(&h, index);
        h.click(icon.center());
        h.frames(2, vec![]);
        let below = controls_of(&h, index).card.min.y > icon.max.y;
        assert_eq!(below, y == bottom - 150.0);
        let text = controls_of(&h, index).text;
        h.click(text.center());
        h.frames(2, vec![]);
        let view = h.app.last_scroll.unwrap().inner;
        for line in 0..20 {
            h.press(egui::Key::Enter, Modifiers::NONE);
            keep_typing(&mut h, index, 1);
            let card = card_rect_of(&h, index);
            assert!(!card.intersects(icon), "{y}, {line}: {card:?} on {icon:?}");
            assert_eq!(card.min.y > icon.max.y, below, "{y}, {line}: {card:?}");
            assert!(
                view.expand(0.5).contains_rect(card),
                "{y}, {line}: {card:?}"
            );
        }
    }
}

/// With every note shown, scrolls a card's top 20 points past the top
/// of the pages, under the title bar: a laid-out card scrolls with
/// its page.
fn card_under_the_bar(h: &mut Harness) -> (AnnotationId, Rect) {
    h.app.settings.show_notes = true;
    let index = add_spot(h, 0, 7, "under the bar");
    h.frames(1, vec![]);
    let view = h.app.last_scroll.unwrap().inner;
    let card = controls_of(h, index).card;
    scroll_by(h, card.top() - view.top() + 20.0);
    let card = controls_of(h, index).card;
    assert!(
        card.top() < view.top() && card.bottom() > view.top(),
        "not half under the bar: {card:?} in {view:?}"
    );
    (index, view)
}

#[test]
fn a_card_scrolled_under_the_title_bar_is_cut_off_at_the_pages() {
    let (mut h, _) = selecting();
    let (index, view) = card_under_the_bar(&mut h);
    let card = controls_of(&h, index).card;
    // The card's frame: from its corner, as large as the card.
    let frame = h
        .shapes
        .iter()
        .find(|s| {
            let bounds = s.shape.visual_bounding_rect();
            (bounds.min - card.min).length() < 3.0 && bounds.contains_rect(card)
        })
        .expect("the card's frame is drawn");
    assert!(
        frame.clip_rect.top() >= view.top() - 0.5,
        "drawn over the title bar: clip {:?}, pages {view:?}",
        frame.clip_rect
    );
}

#[test]
fn the_pointer_over_a_cards_hidden_part_is_not_on_the_card() {
    let (mut h, _) = selecting();
    let (index, view) = card_under_the_bar(&mut h);
    let card = controls_of(&h, index).card;
    hover(&mut h, pos2(card.center().x, card.bottom() - 10.0));
    assert_eq!(
        h.app.cards.lit,
        Some(index.into()),
        "not lit on its shown part"
    );
    hover(
        &mut h,
        pos2(card.center().x, (card.top() + view.top()) / 2.0),
    );
    assert_eq!(h.app.cards.lit, None, "lit from under the title bar");
}

/// The sidebar scrolls where a card's hidden part lies under it, and
/// the card stays as it was: written in, or on its way somewhere.
#[test]
fn the_wheel_over_the_sidebar_passes_a_card_hidden_under_it() {
    let (mut h, _) = selecting();
    h.size = vec2(900.0, 400.0);
    h.press(egui::Key::W, Modifiers::NONE);
    h.press(egui::Key::F9, Modifiers::NONE);
    h.press(egui::Key::Home, Modifiers::NONE);
    h.frames(4, vec![]);
    let index = add_spot(&mut h, 0, 2, "under the sidebar");
    let view = h.app.last_scroll.unwrap().inner;
    let to_sidebar = view.left() - icon_of(&h, index).left() - 200.0;
    h.app
        .session
        .set_card(index, None, Some([to_sidebar, 40.0]));
    showing(&mut h);
    let c = controls_of(&h, index);
    assert!(c.card.left() < view.left() && c.card.right() > view.left());
    let under = pos2((c.card.left() + view.left()) / 2.0, c.card.center().y);
    let before = h.app.sidebar_view.offset();
    let shown = pos2((view.left() + c.card.right()) / 2.0, c.text.center().y);
    h.click(shown);
    h.frames(1, vec![]);
    wheel_at(&mut h, under);
    h.frames(30, vec![]);
    assert!(h.app.sidebar_view.offset() > before + 1.0, "stayed put");
    // Still written in.
    h.typed("!");
    h.frames(1, vec![]);
    let draft = h.app.session.draft().expect("the field let go");
    assert!(draft.text.contains('!'), "{draft:?}");
    // A drag goes on out there.
    let grip = controls_of(&h, index).grip.center();
    let width = controls_of(&h, index).card.width();
    h.drag(grip, pos2(view.left() - 20.0, grip.y) - grip);
    h.frames(2, vec![]);
    let narrower = controls_of(&h, index).card.width();
    assert!(narrower < width - 50.0, "{narrower} from {width}");
}

#[test]
fn a_card_under_the_title_bar_takes_no_press_there() {
    let (mut h, _) = selecting();
    let (index, view) = card_under_the_bar(&mut h);
    let card = controls_of(&h, index).card;
    // A drag on the header, hidden by the bar, doesn't move the card.
    let from = pos2(card.center().x, (card.top() + view.top()) / 2.0);
    h.frames(1, vec![Event::PointerMoved(from)]);
    h.frames(
        1,
        vec![Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
    );
    h.frames(1, vec![Event::PointerMoved(from + vec2(0.0, 100.0))]);
    assert_eq!(
        h.app.cards.dragging, None,
        "the hidden header took the drag"
    );
    h.frames(
        1,
        vec![Event::PointerButton {
            pos: from + vec2(0.0, 100.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    h.frames(2, vec![]);
    assert_eq!(controls_of(&h, index).card, card);
}

#[test]
fn a_click_opens_and_a_second_closes() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "opened");
    open_card(&mut h, index);
    let at = away(&h);
    hover(&mut h, at);
    h.frames(30, vec![]);
    assert!(h.texts().iter().any(|t| t == "opened"), "closed by leaving");
    open_card_again_closes(&mut h, index);
}

fn open_card_again_closes(h: &mut Harness, index: AnnotationId) {
    let icon = icon_of(h, index);
    h.click(icon.center());
    h.frames(1, vec![]);
    assert!(!h.app.cards.open.contains(&index), "still open");
}

#[test]
fn typing_and_leaving_commits_one_undo_step() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "old");
    open_card(&mut h, index);
    type_in(&mut h, index, "abc");
    assert_eq!(
        note_text(&h, index).as_deref(),
        Some("old"),
        "written early"
    );
    let at = away(&h);
    h.click(at);
    h.frames(1, vec![]);
    let text = note_text(&h, index).unwrap();
    assert!(text.contains("abc") && text.contains("old"), "{text}");
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert_eq!(note_text(&h, index).as_deref(), Some("old"));
}

#[test]
fn mod_z_in_the_field_undoes_typing_not_the_document() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "old");
    open_card(&mut h, index);
    type_in(&mut h, index, "abc");
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert_eq!(
        h.app.session.annotations().items().len(),
        1,
        "the document was undone"
    );
    assert!(h.app.session.draft().is_some());
}

/// The card stays open over the undo, and its field with it.
#[test]
fn mod_z_in_the_field_does_not_bring_back_what_was_undone_in_the_document() {
    for typed in ["", "x"] {
        for delete in [false, true] {
            let (mut h, _) = selecting();
            let index = add_spot(&mut h, 0, 7, "old");
            open_card(&mut h, index);
            type_in(&mut h, index, "abc");
            // For the field to take it as something to undo.
            h.frames(120, vec![]);
            let at = away(&h);
            h.click(at);
            h.frames(1, vec![]);
            if delete {
                h.app.session.remove(index);
                h.frames(1, vec![]);
                h.press(egui::Key::Z, Modifiers::COMMAND);
                h.frames(1, vec![]);
            }
            h.press(egui::Key::Z, Modifiers::COMMAND);
            h.frames(1, vec![]);
            assert_eq!(note_text(&h, index).as_deref(), Some("old"));
            if delete {
                open_card(&mut h, index);
            }
            type_in(&mut h, index, typed);
            h.press(egui::Key::Z, Modifiers::COMMAND);
            h.frames(1, vec![]);
            let draft = h.app.session.draft().expect("in the field");
            assert_eq!(draft.text, "old", "typed {typed:?}, deleted: {delete}");
        }
    }
}

#[test]
fn esc_in_the_field_commits_and_closes() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "old");
    open_card(&mut h, index);
    type_in(&mut h, index, "abc");
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(1, vec![]);
    assert!(note_text(&h, index).unwrap().contains("abc"));
    assert!(!h.app.cards.shown(&h.app.session).contains(&index.into()));
}

#[test]
fn delete_on_a_spot_card_removes_the_spot() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "going");
    open_card(&mut h, index);
    let at = controls_of(&h, index).delete.center();
    h.click(at);
    h.frames(1, vec![]);
    assert!(h.app.session.annotations().items().is_empty());
    assert!(h.app.cards.open.is_empty());
}

#[test]
fn deleting_an_earlier_spot_keeps_the_highlight_being_edited() {
    let (mut h, _) = selecting();
    let spot = add_spot(&mut h, 0, 18, "going");
    let caret = |char| Caret { page: 0, char };
    for (start, end) in [(0, 3), (8, 11)] {
        h.app.session.annotations_mut().add(Annotation::new(
            caret(start),
            caret(end),
            HighlightColour::Yellow,
        ));
    }
    let [_, the, sat] = without_records(&h).try_into().unwrap();
    open_card(&mut h, spot);
    past_double_click(&mut h);
    let at = screen_pos(&h, 0, 81.0, 95.0);
    h.click(at);
    h.frames(1, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(1)));
    assert!(h.app.select.bar_rect.is_some(), "the bar is open");
    let at = controls_of(&h, spot).delete.center();
    h.click(at);
    h.frames(1, vec![]);
    assert_eq!(without_records(&h), [the, sat.clone()]);
    assert_eq!(selected_on(&h, 0), Some(0..3));
    h.press(egui::Key::Backspace, Modifiers::NONE);
    h.frames(1, vec![]);
    assert_eq!(without_records(&h), [sat]);
}

#[test]
fn delete_on_a_highlight_card_keeps_the_highlight() {
    let (mut h, _) = selecting();
    noted_cat(&mut h, "going");
    open_card(&mut h, 0);
    let at = controls_of(&h, 0).delete.center();
    h.click(at);
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items().len(), 1);
    assert_eq!(h.app.session.annotations().items()[0].note, None);
    assert!(h.app.cards.open.is_empty());
}

#[test]
fn a_swatch_on_a_spot_card_colours_it() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "pink");
    open_card(&mut h, index);
    let pink = HighlightColour::ALL
        .iter()
        .position(|c| *c == HighlightColour::Pink)
        .unwrap();
    let at = controls_of(&h, index).swatches[pink].center();
    h.click(at);
    h.frames(1, vec![]);
    assert_eq!(
        h.app.session.annotations().get(index).unwrap().colour,
        Some(HighlightColour::Pink)
    );
    assert!(h.app.cards.open.contains(&index), "the card stays open");
}

#[test]
fn a_card_rings_its_colour_in_the_text_colour() {
    let (mut h, _) = selecting();
    h.ctx.set_theme(egui::ThemePreference::Light);
    let index = add_spot(&mut h, 0, 7, "pink");
    open_card(&mut h, index);
    let pink = HighlightColour::ALL
        .iter()
        .position(|c| *c == HighlightColour::Pink)
        .unwrap();
    let at = controls_of(&h, index).swatches[pink].center();
    h.click(at);
    // The card may fade in; let it reach full strength.
    h.frames(20, vec![]);
    let ring = h.ctx.global_style().visuals.text_color();
    let circles = stroked_circles(&h, ring);
    for (i, swatch) in controls_of(&h, index).swatches.iter().enumerate() {
        let ringed = circles
            .iter()
            .any(|(centre, _)| centre.distance(swatch.center()) < 0.5);
        assert_eq!(ringed, i == pink, "swatch {i}: {circles:?}");
    }
}

#[test]
fn hovering_a_card_brightens_its_icon() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "lit");
    open_card(&mut h, index);
    let full = h.ctx.global_style().visuals.window_fill;
    let at = away(&h);
    hover(&mut h, at);
    h.frames(1, vec![]);
    let icon = icon_of(&h, index);
    let lit = |h: &Harness| filled_with(h, full).iter().any(|r| icon.contains_rect(*r));
    assert!(!lit(&h), "lit without the pointer");
    let at = controls_of(&h, index).card.center();
    hover(&mut h, at);
    h.frames(1, vec![]);
    assert!(lit(&h), "not lit with the pointer on the card");
}

#[test]
fn an_open_card_scrolls_with_the_page() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 15, "scrolls");
    open_card(&mut h, index);
    let at = away(&h);
    hover(&mut h, at);
    let (card, icon) = (controls_of(&h, index).card, icon_of(&h, index));
    h.press(egui::Key::ArrowDown, Modifiers::NONE);
    h.frames(10, vec![]);
    let moved = icon_of(&h, index).min - icon.min;
    assert!(moved.y < -1.0, "the page did not scroll: {moved:?}");
    let card_moved = controls_of(&h, index).card.min - card.min;
    assert!(
        (card_moved - moved).length() < 0.5,
        "{card_moved:?} vs {moved:?}"
    );
}

#[test]
fn undo_leaves_the_cards_of_the_other_notes_open() {
    let (mut h, _) = selecting();
    let first = add_spot(&mut h, 0, 7, "first");
    let second = add_spot(&mut h, 0, 15, "second");
    open_card(&mut h, first);
    open_card(&mut h, second);
    let at = away(&h);
    hover(&mut h, at);
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert_eq!(
        h.app.session.annotations().items().len(),
        1,
        "the second was undone"
    );
    assert_eq!(notes_drawn(&h), [first]);
    assert_eq!(note_text(&h, first).as_deref(), Some("first"));
    h.press(egui::Key::Z, Modifiers::COMMAND.plus(Modifiers::SHIFT));
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items().len(), 2);
    assert_eq!(notes_drawn(&h), [first], "one brought back is closed");
}

#[test]
fn undoing_a_deletion_leaves_each_card_with_its_own_note() {
    let (mut h, _) = selecting();
    let first = add_spot(&mut h, 0, 2, "first");
    let second = add_spot(&mut h, 0, 15, "second");
    open_card(&mut h, second);
    let at = away(&h);
    hover(&mut h, at);
    h.app.session.remove(first);
    let texts = |h: &Harness| -> Vec<_> {
        (notes_drawn(h).into_iter())
            .map(|card| note_text(h, card).unwrap())
            .collect()
    };
    h.frames(2, vec![]);
    assert_eq!(texts(&h), ["second"]);
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items().len(), 2, "not undone");
    assert_eq!(texts(&h), ["second"]);
}

// ---- Moving and resizing cards; drafts kept ----

fn card_of(h: &Harness, index: impl Which) -> Option<noido_core::Note> {
    h.app
        .session
        .annotations()
        .get(index.card(h).note()?)
        .and_then(|a| a.note.clone())
}

#[test]
fn dragging_an_open_cards_header_moves_it_and_draws_a_line() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "moved");
    open_card(&mut h, index);
    let before = controls_of(&h, index).card;
    let icon = icon_of(&h, index);
    assert!(!line_from(&h, icon.center()), "a line before moving");
    let at = header_of(&h, index);
    h.drag(at, vec2(60.0, 40.0));
    h.frames(1, vec![]);
    let after = controls_of(&h, index).card;
    assert!(
        (after.min - before.min - vec2(60.0, 40.0)).length() < 1.0,
        "{before:?} to {after:?}"
    );
    assert!(card_of(&h, index).unwrap().offset.is_some());
    assert!(line_from(&h, icon.center()), "no line to the icon");
    // Where a card sits is no undo step: undo takes the note's writing,
    // and redo brings the card back where it was moved to.
    let offset = card_of(&h, index).unwrap().offset;
    let at = away(&h);
    hover(&mut h, at);
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert_eq!(card_of(&h, index), None, "undo took the move");
    h.press(egui::Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    h.frames(1, vec![]);
    assert_eq!(card_of(&h, index).unwrap().offset, offset);
}

#[test]
fn the_line_to_a_moved_card_is_clipped_to_the_view() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "tied");
    open_card(&mut h, index);
    let at = header_of(&h, index);
    h.drag(at, vec2(60.0, 40.0));
    h.frames(1, vec![]);
    let view = h.app.last_scroll.unwrap().inner;
    let from = icon_of(&h, index).center();
    let clips: Vec<Rect> = h
        .shapes
        .iter()
        .filter(|c| match &c.shape {
            egui::Shape::LineSegment { points, .. } => {
                points.iter().any(|p| p.distance(from) < 1.0)
            }
            _ => false,
        })
        .map(|c| c.clip_rect)
        .collect();
    assert!(!clips.is_empty(), "no line");
    for clip in clips {
        assert!(view.contains_rect(clip), "{clip:?} beyond {view:?}");
    }
}

#[test]
fn a_card_moved_past_the_view_stays_in_it_while_moving() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "far");
    open_card(&mut h, index);
    let view = h.app.last_scroll.unwrap().inner;
    let at = header_of(&h, index);
    let past = at + vec2(view.width() * 2.0, view.height() * 2.0);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frames(1, vec![Event::PointerMoved(at)]);
    h.frames(1, vec![button(at, true)]);
    for step in 1..=4 {
        let pos = at + (past - at) * (step as f32 / 4.0);
        h.frames(1, vec![Event::PointerMoved(pos)]);
    }
    let moving = controls_of(&h, index).card;
    assert!(view.contains_rect(moving), "{moving:?} out of {view:?}");
    h.frames(1, vec![button(past, false)]);
    h.frames(1, vec![]);
    let placed = controls_of(&h, index).card;
    assert!(
        (placed.min - moving.min).length() < 1.0,
        "jumped from {moving:?} to {placed:?}"
    );
}

/// Makes the window `height` high, at the top of the document.
fn at_the_top(h: &mut Harness, height: f32) {
    h.size.y = height;
    h.frames(2, vec![]);
    h.press(egui::Key::Home, Modifiers::NONE);
    h.frames(2, vec![]);
}

/// Makes the window so low that `index`'s open card has no room where
/// it was, and is drawn further up.
fn push_up(h: &mut Harness, index: impl Which) {
    let before = from_icon(h, index).y;
    let room = h.app.last_scroll.unwrap().inner.max.y - controls_of(h, index).card.max.y;
    let height = h.size.y - room - 20.0;
    at_the_top(h, height);
    let held = from_icon(h, index).y;
    assert!(held < before - 5.0, "not pushed: {before} to {held}");
}

#[test]
fn a_press_on_a_cards_header_leaves_it_placed_automatically() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "pressed");
    open_card(&mut h, index);
    let height = h.size.y;
    let before = from_icon(&h, index);
    push_up(&mut h, index);
    let at = header_of(&h, index);
    h.click(at);
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.dragging, None, "still dragged");
    assert_eq!(card_of(&h, index).unwrap().offset, None, "a press moved it");
    assert_eq!(controls_of(&h, index).auto.map(|(_, lit)| lit), Some(true));
    // With room again it hangs below its icon, as before the press.
    at_the_top(&mut h, height);
    let after = from_icon(&h, index);
    assert!((after - before).length() < 0.1, "{before:?} to {after:?}");
}

#[test]
fn a_press_on_a_laid_out_cards_header_leaves_it_to_the_layout() {
    let mut h = three_notes(vec2(700.0, 1000.0), egui::Key::W);
    showing(&mut h);
    let before = cards_drawn(&h);
    let at = header_of(&h, 1);
    h.click(at);
    h.frames(2, vec![]);
    assert_eq!(card_of(&h, 1).unwrap().offset, None, "a press moved it");
    assert_eq!(cards_drawn(&h), before);
}

/// The place a card was given is kept while the view has no room for
/// it there: a press on it held at the edge doesn't make that its place.
#[test]
fn a_press_on_a_moved_card_keeps_the_place_it_was_given() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "pressed");
    open_card(&mut h, index);
    let at = header_of(&h, index);
    h.drag(at, vec2(30.0, 40.0));
    h.frames(1, vec![]);
    let offset = card_of(&h, index).unwrap().offset;
    assert!(offset.is_some(), "not moved");
    push_up(&mut h, index);
    let at = header_of(&h, index);
    h.click(at);
    h.frames(1, vec![]);
    assert_eq!(card_of(&h, index).unwrap().offset, offset);
}

#[test]
fn a_card_dragged_out_and_back_is_not_moved() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "back");
    open_card(&mut h, index);
    let before = controls_of(&h, index).card;
    let at = header_of(&h, index);
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frames(1, vec![Event::PointerMoved(at)]);
    h.frames(1, vec![button(true)]);
    // Steps that don't add up to exactly nothing.
    for by in [vec2(20.1, 10.7), vec2(47.3, 33.3), vec2(0.7, 0.1)] {
        h.frames(1, vec![Event::PointerMoved(at + by)]);
    }
    assert_ne!(controls_of(&h, index).card, before, "not dragged");
    h.frames(1, vec![Event::PointerMoved(at)]);
    h.frames(1, vec![button(false)]);
    h.frames(1, vec![]);
    assert_eq!(card_of(&h, index).unwrap().offset, None, "kept as moved");
    assert_eq!(controls_of(&h, index).card, before);
}

#[test]
fn a_card_dragged_against_the_edge_that_holds_it_is_not_moved() {
    let (mut h, index) = noted_at(vec2(700.0, 900.0), 100.0, 74, "pressed");
    open_card(&mut h, index);
    let right = h.app.last_scroll.unwrap().inner.max.x;
    assert!((controls_of(&h, index).card.max.x - right).abs() < 1.0);
    let at = header_of(&h, index);
    h.drag(at, vec2(15.0, 0.0));
    h.frames(1, vec![]);
    assert_eq!(card_of(&h, index).unwrap().offset, None, "it never moved");
    // Along the edge it does move, and is kept where it was put.
    let before = controls_of(&h, index).card;
    h.drag(at, vec2(15.0, 15.0));
    h.frames(1, vec![]);
    assert!(card_of(&h, index).unwrap().offset.is_some(), "not kept");
    let after = controls_of(&h, index).card;
    assert!(
        (after.min - before.min - vec2(0.0, 15.0)).length() < 1.0,
        "{before:?} to {after:?}"
    );
}

#[test]
fn a_card_dragged_by_one_point_is_kept_there() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "nudged");
    open_card(&mut h, index);
    let at = header_of(&h, index);
    h.drag(at, vec2(1.0, 0.0));
    h.frames(1, vec![]);
    assert!(card_of(&h, index).unwrap().offset.is_some(), "not kept");
}

/// Presses and releases `index`'s resize grip without moving.
fn press_the_grip(h: &mut Harness, index: impl Which) {
    let grip = controls_of(h, index).grip.center();
    h.click(grip);
    h.frames(2, vec![]);
    assert_eq!(h.app.cards.dragging, None, "still dragged");
}

#[test]
fn a_press_on_a_cards_grip_leaves_it_fitting_its_text() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "pressed");
    open_card(&mut h, index);
    let before = controls_of(&h, index).card;
    // Lower than a card is resized to: a press doesn't make it that.
    let min = crate::notes::card_min(&h.ctx);
    assert!(before.height() < min.y - 1.0, "not low: {before:?}");
    press_the_grip(&mut h, index);
    assert_eq!(card_of(&h, index).unwrap().size, None, "a press sized it");
    assert_eq!(controls_of(&h, index).auto.map(|(_, lit)| lit), Some(true));
    assert_eq!(controls_of(&h, index).card, before);
}

#[test]
fn a_press_on_a_peeked_cards_grip_leaves_it_fitting_its_text() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "peeked");
    let at = icon_of(&h, index).center();
    hover(&mut h, at);
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.peek, Some(index));
    press_the_grip(&mut h, index);
    assert_eq!(card_of(&h, index).unwrap().size, None, "a press sized it");
}

/// The size a card was given is kept while it is shown at another: a
/// press on its grip doesn't make the one shown its size.
#[test]
fn a_press_on_a_sized_cards_grip_keeps_the_size_it_was_given() {
    // Narrower than its buttons need, so shown wider.
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "narrow");
    let given = Some([150.0, 120.0]);
    h.app.session.set_card(index, given, None);
    open_card(&mut h, index);
    assert!(controls_of(&h, index).card.width() > 160.0);
    press_the_grip(&mut h, index);
    assert_eq!(card_of(&h, index).unwrap().size, given);
    // Wider than the margin has room for, so shown narrower.
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    let given = Some([900.0, 200.0]);
    h.app
        .session
        .set_card(h.app.session.annotations().ids()[1], given, None);
    showing(&mut h);
    let shown = controls_of(&h, 1).card;
    assert!(shown.width() < 800.0, "not held narrower: {shown:?}");
    press_the_grip(&mut h, 1);
    assert_eq!(card_of(&h, 1).unwrap().size, given);
}

/// How much of the text `text` shows, top to bottom, and how tall it is.
fn text_shown(h: &Harness, text: &str) -> (f32, f32) {
    h.shapes
        .iter()
        .find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text() == text => {
                let rect = Rect::from_min_size(t.pos, t.galley.size());
                Some((rect.intersect(c.clip_rect).height(), rect.height()))
            }
            _ => None,
        })
        .expect("the text is not drawn")
}

/// Lines numbered from one, as many as `count`.
fn numbered(count: usize) -> String {
    let lines: Vec<String> = (1..=count).map(|n| format!("line {n}")).collect();
    lines.join("\n")
}

#[test]
fn a_sized_card_shows_all_the_text_it_has_room_for() {
    for peek in [false, true] {
        let (mut h, _) = selecting();
        let text = numbered(10);
        let index = add_spot(&mut h, 0, 7, &text);
        let given = Some([330.0, 300.0]);
        h.app.session.set_card(index, given, None);
        if peek {
            let at = icon_of(&h, index).center();
            hover(&mut h, at);
            h.frames(2, vec![]);
            assert_eq!(h.app.cards.peek, Some(index));
        } else {
            open_card(&mut h, index);
        }
        let (shown, tall) = text_shown(&h, &text);
        assert!(shown >= tall - 0.5, "peek {peek}: {shown} of {tall}");
        let controls = controls_of(&h, index);
        assert!(!controls.scrolls, "peek {peek}: it scrolls");
        assert!(
            (controls.card.size() - vec2(330.0, 300.0)).length() < 1.0,
            "peek {peek}: {:?}",
            controls.card
        );
    }
}

#[test]
fn a_sized_cards_long_text_scrolls_in_all_the_room_it_has() {
    let (mut h, _) = selecting();
    let text = numbered(60);
    let index = add_spot(&mut h, 0, 7, &text);
    let given = Some([330.0, 300.0]);
    h.app.session.set_card(index, given, None);
    open_card(&mut h, index);
    let controls = controls_of(&h, index);
    assert!(controls.scrolls);
    assert!(
        (controls.card.size() - vec2(330.0, 300.0)).length() < 1.0,
        "{:?}",
        controls.card
    );
    let (shown, _) = text_shown(&h, &text);
    let room = controls.card.bottom() - controls.delete.bottom();
    assert!(shown > room - 20.0, "{shown} of {room}");
}

#[test]
fn a_card_keeps_showing_its_text_while_its_grip_is_pressed() {
    let (mut h, _) = selecting();
    let text = numbered(5);
    let index = add_spot(&mut h, 0, 7, &text);
    open_card(&mut h, index);
    let before = text_shown(&h, &text);
    let card = controls_of(&h, index).card;
    let at = controls_of(&h, index).grip.center();
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frames(1, vec![Event::PointerMoved(at)]);
    h.frames(1, vec![button(true)]);
    h.frames(2, vec![]);
    assert!(h.app.cards.dragging.is_some(), "not pressed");
    assert_eq!(text_shown(&h, &text), before);
    assert_eq!(controls_of(&h, index).card, card);
    h.frames(1, vec![button(false)]);
}

#[test]
fn a_card_resized_out_and_back_is_not_resized() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "back");
    open_card(&mut h, index);
    let before = controls_of(&h, index).card;
    let at = controls_of(&h, index).grip.center();
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frames(1, vec![Event::PointerMoved(at)]);
    h.frames(1, vec![button(true)]);
    // Steps that don't add up to exactly nothing.
    for by in [vec2(20.1, 10.7), vec2(47.3, 33.3), vec2(0.7, 0.1)] {
        h.frames(1, vec![Event::PointerMoved(at + by)]);
    }
    assert_ne!(controls_of(&h, index).card, before, "not dragged");
    h.frames(1, vec![Event::PointerMoved(at)]);
    h.frames(1, vec![button(false)]);
    h.frames(2, vec![]);
    assert_eq!(card_of(&h, index).unwrap().size, None, "kept as resized");
    assert_eq!(controls_of(&h, index).card, before);
}

#[test]
fn a_card_resized_by_one_point_is_kept_so() {
    for by in [vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(1.0, 1.0)] {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "one\ntwo\nthree\nfour\nfive");
        open_card(&mut h, index);
        let before = controls_of(&h, index).card.size();
        let grip = controls_of(&h, index).grip.center();
        h.drag(grip, by);
        h.frames(2, vec![]);
        let [w, height] = card_of(&h, index).unwrap().size.expect("not kept");
        let size = vec2(w, height);
        assert!((size - before - by).length() < 0.1, "{by:?} gave {size:?}");
    }
}

/// Two fingers on a trackpad are never quite level: a sideways drag
/// wobbles by a point or two.
#[test]
fn a_low_card_dragged_sideways_keeps_its_height() {
    for text in ["one", "one\ntwo"] {
        for by in [vec2(40.0, 0.0), vec2(40.0, 1.0), vec2(40.0, -2.0)] {
            let (mut h, _) = selecting();
            let index = add_spot(&mut h, 0, 7, text);
            open_card(&mut h, index);
            let before = controls_of(&h, index).card.size();
            let min = crate::notes::card_min(&h.ctx);
            assert!(before.y < min.y - 1.0, "not low: {before:?}");
            let shown = text_shown(&h, text);
            let grip = controls_of(&h, index).grip.center();
            h.drag(grip, by);
            h.frames(2, vec![]);
            let want = before + vec2(by.x, 0.0);
            let [w, height] = card_of(&h, index).unwrap().size.expect("not kept");
            assert!((vec2(w, height) - want).length() < 0.1, "{w} × {height}");
            let after = controls_of(&h, index).card.size();
            assert!((after - want).length() < 0.6, "{after:?} for {want:?}");
            assert_eq!(text_shown(&h, text), shown, "the text is cut");
        }
    }
}

/// A card of one line fits it by itself. Made narrow, its buttons take
/// a second row: where the layout places it, it can't be as low.
#[test]
fn a_low_card_laid_out_shows_two_lines_below_its_buttons() {
    let (mut h, _) = selecting();
    let text = "one\ntwo";
    let index = add_spot(&mut h, 0, 7, text);
    open_card(&mut h, index);
    let grip = controls_of(&h, index).grip.center();
    h.drag(grip, vec2(-400.0, 0.0));
    h.frames(2, vec![]);
    let given = card_of(&h, index).unwrap().size.expect("not kept");
    assert!(given[1] < crate::notes::CARD_MIN.y, "{given:?}");
    h.app.settings.show_notes = true;
    h.frames(3, vec![]);
    let c = controls_of(&h, index);
    assert!(c.delete.top() > c.swatches[0].top() + 10.0, "one row");
    let (shown, whole) = text_shown(&h, text);
    assert!(shown > whole - 0.5, "{shown} of {whole}, {:?}", c.card);
    assert_eq!(card_of(&h, index).unwrap().size, Some(given), "written");
    // Pulled lower, it stays so while it is dragged and after.
    let button = |at, pressed| Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let at = c.grip.center();
    let to = at - vec2(0.0, 60.0);
    h.frames(1, vec![Event::PointerMoved(at)]);
    h.frames(1, vec![button(at, true)]);
    h.frames(2, vec![Event::PointerMoved(to)]);
    assert!(h.app.cards.dragging.is_some(), "not dragged");
    let dragged = controls_of(&h, index).card;
    h.frames(1, vec![button(to, false)]);
    h.frames(2, vec![]);
    assert_eq!(dragged.height(), c.card.height());
    assert_eq!(controls_of(&h, index).card.height(), c.card.height());
    assert_eq!(text_shown(&h, text).0, shown);
}

/// What a drag shows is what the card is once it is let go, also on
/// the axis left alone: that keeps the size it was given, which may be
/// lower than the card is shown, or wider.
#[test]
fn a_resized_laid_out_card_keeps_its_size_as_it_is_let_go() {
    let page = vec2(700.0, 1000.0);
    let margin = vec2(1600.0, 1000.0);
    for (what, window, given, by) in [
        // Made wide, its buttons need one row and no longer two.
        ("wider", page, [200.0, 60.0], vec2(200.0, 0.0)),
        ("narrower", page, [400.0, 60.0], vec2(-190.0, 0.0)),
        (
            "higher, in a margin",
            margin,
            [500.0, 90.0],
            vec2(0.0, 50.0),
        ),
        ("past the margin", margin, [300.0, 90.0], vec2(250.0, 0.0)),
    ] {
        let mut h = three_notes(window, egui::Key::F);
        h.app
            .session
            .set_card(h.app.session.annotations().ids()[1], Some(given), None);
        showing(&mut h);
        let before = controls_of(&h, 1);
        let button = |at, pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let at = before.grip.center();
        h.frames(1, vec![Event::PointerMoved(at)]);
        h.frames(1, vec![button(at, true)]);
        h.frames(3, vec![Event::PointerMoved(at + by)]);
        assert!(h.app.cards.dragging.is_some(), "{what}: not dragged");
        let dragged = controls_of(&h, 1).card.size();
        assert_ne!(dragged, before.card.size(), "{what}: not resized");
        h.frames(1, vec![button(at + by, false)]);
        h.frames(2, vec![]);
        let after = controls_of(&h, 1).card.size();
        assert!(
            (dragged - after).length() < 0.1,
            "{what}: {dragged} {after}"
        );
    }
}

#[test]
fn a_low_card_dragged_past_the_minimum_height_is_that_high() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "one");
    open_card(&mut h, index);
    let before = controls_of(&h, index).card.size();
    let grip = controls_of(&h, index).grip.center();
    h.drag(grip, vec2(30.0, 60.0));
    h.frames(2, vec![]);
    let [w, height] = card_of(&h, index).unwrap().size.expect("not kept");
    assert!((vec2(w, height) - before - vec2(30.0, 60.0)).length() < 0.1);
}

/// The axis a drag leaves alone keeps the size it was given, not the
/// one it is shown at.
#[test]
fn dragging_one_axis_saves_only_that_one() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "narrow");
    // Narrower than its buttons need, so shown wider.
    let given = Some([150.0, 120.0]);
    h.app.session.set_card(index, given, None);
    open_card(&mut h, index);
    let before = controls_of(&h, index).card;
    assert!(before.width() > 160.0);
    let grip = controls_of(&h, index).grip.center();
    h.drag(grip, vec2(0.0, 30.0));
    h.frames(2, vec![]);
    let [w, height] = card_of(&h, index).unwrap().size.unwrap();
    assert_eq!(w, 150.0);
    assert!((height - before.height() - 30.0).abs() < 0.1, "{height}");
    let now = controls_of(&h, index).card;
    assert!((now.width() - before.width()).abs() < 0.1, "{now:?}");
}

#[test]
fn a_smallest_card_dragged_smaller_is_not_resized() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "small");
    // Narrower than it is shown, as an earlier version could leave it.
    let given = Some([150.0, 80.0]);
    h.app.session.set_card(index, given, None);
    open_card(&mut h, index);
    let before = controls_of(&h, index).card;
    let grip = controls_of(&h, index).grip.center();
    h.drag(grip, vec2(-30.0, 0.0));
    h.frames(2, vec![]);
    assert_eq!(card_of(&h, index).unwrap().size, given);
    assert_eq!(controls_of(&h, index).card, before);
}

#[test]
fn the_grip_resizes_a_peek_card_but_its_header_does_not_move_it() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "peeked");
    let at = icon_of(&h, index).center();
    hover(&mut h, at);
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.peek, Some(index));
    let before = controls_of(&h, index).card;
    let grip = controls_of(&h, index).grip.center();
    h.drag(grip, vec2(40.0, 30.0));
    h.frames(1, vec![]);
    let size = card_of(&h, index).unwrap().size.expect("resized");
    assert!(
        (size[0] - (before.width() + 40.0)).abs() < 1.0,
        "{size:?} from {before:?}"
    );
    assert!(h.app.cards.peek == Some(index), "the peek closed");
    let at = header_of(&h, index);
    h.drag(at, vec2(60.0, 40.0));
    h.frames(1, vec![]);
    assert_eq!(card_of(&h, index).unwrap().offset, None, "a peek moved");
}

#[test]
fn a_card_keeps_its_offset_when_reopened() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "here");
    open_card(&mut h, index);
    let at = header_of(&h, index);
    h.drag(at, vec2(50.0, 30.0));
    h.frames(1, vec![]);
    let moved = controls_of(&h, index).card;
    let close = controls_of(&h, index).close.center();
    h.click(close);
    h.frames(1, vec![]);
    assert!(h.app.cards.open.is_empty());
    open_card(&mut h, index);
    assert!((controls_of(&h, index).card.min - moved.min).length() < 1.0);
}

#[test]
fn deleting_a_highlight_closes_its_card_not_another() {
    let (mut h, _) = selecting();
    noted_cat(&mut h, "on the cat");
    let spot = add_spot(&mut h, 0, 15, "on the mat");
    open_card(&mut h, 0);
    open_card(&mut h, spot);
    let at = away(&h);
    hover(&mut h, at);
    click_the_highlight(&mut h);
    h.press(egui::Key::Backspace, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(h.app.session.annotations().items().len(), 1);
    assert_eq!(h.app.cards.open, [h.id(0)]);
    assert!(h.texts().iter().any(|t| t == "on the mat"));
    assert!(!h.texts().iter().any(|t| t == "on the cat"));
}

/// The page beside it was never in view, so the window hasn't its text.
#[test]
fn a_new_note_has_its_quote_while_it_is_written() {
    for from_menu in [false, true] {
        let (mut h, _) = selecting();
        assert!(!matches!(
            h.app.session.texts().get(1),
            PageTextState::Known(_)
        ));
        if from_menu {
            h.right_click(screen_pos(&h, 0, 95.0, 95.0));
            h.click_text("Add note here");
            h.frames(2, vec![]);
        } else {
            begin_note_unread(&mut h, "x");
        }
        let quoted = |h: &Harness| {
            let draft = h.app.session.draft().expect("no draft");
            draft.spot().unwrap().quote.is_some()
        };
        h.until(quoted);
    }
}

// ---- Making notes ----

#[test]
fn note_on_a_fresh_selection_makes_a_highlight_and_opens_its_note() {
    let (mut h, _) = selecting();
    select_the_cat(&mut h);
    h.frames(1, vec![]);
    press_note(&mut h);
    assert_eq!(h.app.session.annotations().items().len(), 1);
    assert!(focused_on(&h, 0), "the note's field has no focus");
    write_and_leave(&mut h, "x");
    let item = &h.app.session.annotations().items()[0];
    assert_eq!(item.colour, Some(HighlightColour::Yellow));
    assert_eq!(item.note.as_ref().map(|n| n.text.as_str()), Some("x"));
    assert!(item.is_highlight());
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert_eq!(h.app.session.annotations().items()[0].note, None);
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(1, vec![]);
    assert!(h.app.session.annotations().items().is_empty());
}

#[test]
fn note_uses_the_colour_last_picked() {
    let (mut h, _) = selecting();
    highlight_the_cat_in(&mut h, HighlightColour::Pink);
    h.press(egui::Key::Backspace, Modifiers::NONE);
    h.frames(1, vec![]);
    assert!(h.app.session.annotations().items().is_empty());
    select_the_cat(&mut h);
    h.frames(1, vec![]);
    press_note(&mut h);
    assert_eq!(
        h.app.session.annotations().items()[0].colour,
        Some(HighlightColour::Pink)
    );
}

#[test]
fn note_on_a_selected_highlight_opens_its_card_with_its_text() {
    let (mut h, _) = selecting();
    noted_cat(&mut h, "hello");
    click_the_highlight(&mut h);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
    press_note(&mut h);
    assert_eq!(h.app.select.editing, None, "the bar stayed");
    assert!(h.app.cards.open.contains(&h.id(0)));
    assert!(notes::draft_is(&h.app.session, h.id(0).into()));
    assert_eq!(h.app.session.draft().unwrap().text, "hello");
    assert!(focused_on(&h, 0));
}

#[test]
fn n_then_a_click_on_text_starts_a_note_there() {
    let (mut h, _) = selecting();
    h.press(egui::Key::N, Modifiers::NONE);
    assert!(h.app.placing_note);
    let at = screen_pos(&h, 0, 112.0, 95.0);
    h.click(at);
    h.frames(1, vec![]);
    assert!(!h.app.placing_note);
    let draft = h.app.session.draft().cloned().expect("a draft");
    let cat = noido_core::Location { part: 0, char: 7 };
    assert_eq!(draft.target, noido_session::DraftTarget::NewSpot(cat));
    assert!(
        focused_on(&h, CardId::New),
        "the new note's field has no focus"
    );
    assert_eq!(h.app.select.selection, None, "the click selected");
    write_and_leave(&mut h, "here");
    let item = &h.app.session.annotations().items()[0];
    assert_eq!(item.span(), (cat, cat));
    assert_eq!(item.note.as_ref().unwrap().text, "here");
}

#[test]
fn n_then_a_click_on_a_note_opens_it_and_places_nothing() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "there");
    h.press(egui::Key::N, Modifiers::NONE);
    h.click(icon_of(&h, index).center());
    h.frames(1, vec![]);
    assert!(!h.app.placing_note, "still placing");
    assert_eq!(h.app.session.draft(), None, "a new note was started");
    assert!(h.app.cards.open.contains(&index), "the note did not open");
    assert_eq!(h.app.session.annotations().items().len(), 1);
}

/// Whether no two of `cards` share more than an edge.
fn none_overlap(cards: &[(CardId, Rect)]) -> bool {
    cards.iter().enumerate().all(|(i, (_, a))| {
        cards[i + 1..]
            .iter()
            .all(|(_, b)| !a.shrink(0.5).intersects(b.shrink(0.5)))
    })
}

#[test]
fn the_wheel_over_a_short_card_scrolls_the_document() {
    let (mut h, _) = selecting();
    h.size = vec2(700.0, 500.0);
    h.press(egui::Key::W, Modifiers::NONE);
    h.press(egui::Key::Home, Modifiers::NONE);
    h.frames(2, vec![]);
    let index = add_spot(&mut h, 0, 2, "short");
    open_card(&mut h, index);
    let before = h.app.view.offset().1;
    let controls = controls_of(&h, index);
    wheel_at(&mut h, controls.text.intersect(controls.card).center());
    assert!(h.app.view.offset().1 > before, "the document stayed put");
}

#[test]
fn scrolling_over_a_card_is_the_reader_moving() {
    let (mut h, _) = selecting();
    h.size = vec2(700.0, 500.0);
    h.press(egui::Key::W, Modifiers::NONE);
    h.press(egui::Key::Home, Modifiers::NONE);
    h.frames(2, vec![]);
    let index = add_spot(&mut h, 0, 2, "short");
    open_card(&mut h, index);
    // As after going to a search hit.
    h.app.searched_away = true;
    h.app.session.hit_shown();
    let spread = h.app.view.current_spread();
    let before = h.app.view.offset().1;
    let controls = controls_of(&h, index);
    wheel_at(&mut h, controls.text.intersect(controls.card).center());
    assert!(h.app.view.offset().1 > before, "no scroll");
    assert_eq!(h.app.view.current_spread(), spread, "the spread changed");
    assert!(!h.app.searched_away);
    assert!(!h.app.session.search().at_hit());
}

#[test]
fn the_wheel_over_a_long_cards_text_scrolls_the_text() {
    let (mut h, _) = selecting();
    h.size = vec2(700.0, 500.0);
    h.press(egui::Key::W, Modifiers::NONE);
    h.press(egui::Key::Home, Modifiers::NONE);
    h.frames(2, vec![]);
    let long = (1..=30).map(|n| format!("line {n}")).collect::<Vec<_>>();
    let index = add_spot(&mut h, 0, 2, &long.join("\n"));
    open_card(&mut h, index);
    let before = h.app.view.offset().1;
    let controls = controls_of(&h, index);
    wheel_at(&mut h, controls.text.intersect(controls.card).center());
    assert_eq!(h.app.view.offset().1, before, "the document scrolled");
}

#[test]
fn the_wheel_over_a_long_card_on_top_of_a_short_one_scrolls_only_the_text() {
    let (mut h, _) = selecting();
    h.size = vec2(700.0, 500.0);
    h.press(egui::Key::W, Modifiers::NONE);
    h.press(egui::Key::Home, Modifiers::NONE);
    h.frames(2, vec![]);
    let short = add_spot(&mut h, 0, 2, "short");
    open_card(&mut h, short);
    let long = (1..=30).map(|n| format!("line {n}")).collect::<Vec<_>>();
    let long = add_spot(&mut h, 0, 3, &long.join("\n"));
    open_card(&mut h, long);
    let under = controls_of(&h, short).card;
    let top = controls_of(&h, long);
    let both = top.text.intersect(top.card).intersect(under);
    assert!(both.is_positive(), "the cards don't overlap");
    let before = h.app.view.offset().1;
    wheel_at(&mut h, both.center());
    assert_eq!(h.app.view.offset().1, before, "the document scrolled");
}

#[test]
fn shift_n_shows_every_card_and_hides_them_all() {
    let (mut h, _) = selecting();
    let a = add_spot(&mut h, 0, 2, "one");
    let b = add_spot(&mut h, 0, 7, "two");
    open_card(&mut h, a);
    h.press(egui::Key::N, Modifiers::SHIFT);
    h.frames(2, vec![]);
    assert!(h.app.settings.show_notes);
    let drawn = notes_drawn(&h);
    assert!(drawn == [a, b], "{drawn:?}");
    let at = away(&h);
    hover(&mut h, at);
    h.press(egui::Key::N, Modifiers::SHIFT);
    h.frames(30, vec![]);
    assert!(!h.app.settings.show_notes);
    assert!(cards_drawn(&h).is_empty(), "{:?}", cards_drawn(&h));
    assert!(h.app.cards.open.is_empty(), "a card opened by hand stayed");
}

#[test]
fn with_room_cards_sit_beside_the_page() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    showing(&mut h);
    let page = page_on_screen(&h, 0);
    let drawn = cards_drawn(&h);
    assert_eq!(drawn.len(), 3, "{drawn:?}");
    for (i, card) in &drawn {
        assert!(card.min.x >= page.max.x, "{i:?}: {card:?} beside {page:?}");
        let text = controls_of(&h, *i).text;
        assert!(text.height() >= 30.0, "{i:?}: its text has {text:?}");
        assert!(
            card.contains_rect(text),
            "{i:?}: text {text:?} out of {card:?}"
        );
    }
    assert!(none_overlap(&drawn), "{drawn:?}");
}

#[test]
fn without_room_cards_sit_on_the_page_apart() {
    let mut h = three_notes(vec2(700.0, 1000.0), egui::Key::W);
    showing(&mut h);
    let page = page_on_screen(&h, 0);
    let drawn = cards_drawn(&h);
    assert_eq!(drawn.len(), 3, "{drawn:?}");
    for (i, card) in &drawn {
        assert!(card.intersects(page), "{i:?}: {card:?} off {page:?}");
    }
    assert!(none_overlap(&drawn), "{drawn:?}");
}

#[test]
fn clicking_an_icon_hides_and_shows_its_card() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    showing(&mut h);
    h.click(icon_of(&h, 1).center());
    h.frames(1, vec![]);
    // Off the icon, so its card isn't peeked at.
    let at = away(&h);
    hover(&mut h, at);
    h.frames(30, vec![]);
    let drawn = notes_drawn(&h);
    assert_eq!(drawn.len(), 2, "{drawn:?}");
    assert!(!drawn.contains(&h.id(1).into()));
    h.click(icon_of(&h, 1).center());
    h.frames(1, vec![]);
    assert_eq!(cards_drawn(&h).len(), 3);
}

#[test]
fn the_close_button_hides_a_laid_out_card() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    showing(&mut h);
    h.click(controls_of(&h, 2).close.center());
    h.frames(1, vec![]);
    let drawn = notes_drawn(&h);
    assert_eq!(drawn, [h.id(0), h.id(1)]);
    assert!(h.app.cards.hidden.contains(&h.id(2)));
}

#[test]
fn esc_in_a_laid_out_card_hides_it() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    showing(&mut h);
    type_in(&mut h, 2, "!");
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    let drawn = notes_drawn(&h);
    assert_eq!(drawn, [h.id(0), h.id(1)]);
    assert!(h.app.cards.hidden.contains(&h.id(2)));
    assert_eq!(card_of(&h, 2).unwrap().text, "three!", "not written");
}

#[test]
fn show_notes_switched_in_another_window_starts_the_cards_afresh() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    showing(&mut h);
    h.click(controls_of(&h, 2).close.center());
    h.frames(1, vec![]);
    assert!(h.app.cards.hidden.contains(&h.id(2)));
    let mut off = h.app.settings;
    off.show_notes = false;
    change_elsewhere(&h, off);
    h.frames(1, vec![]);
    let mut on = off;
    on.show_notes = true;
    change_elsewhere(&h, on);
    h.frames(2, vec![]);
    assert!(h.app.cards.hidden.is_empty(), "{:?}", h.app.cards.hidden);
    assert_eq!(cards_drawn(&h).len(), 3);
    // Off hides every card, those opened by hand too.
    let mut off = h.app.settings;
    off.show_notes = false;
    change_elsewhere(&h, off);
    h.frames(1, vec![]);
    open_card(&mut h, 0);
    change_elsewhere(&h, on);
    h.frames(1, vec![]);
    change_elsewhere(&h, off);
    let at = away(&h);
    hover(&mut h, at);
    h.frames(30, vec![]);
    assert!(cards_drawn(&h).is_empty(), "{:?}", cards_drawn(&h));
}

/// Unsaved here, Show notes stays over what another noido saves, and so
/// do the cards; switched in another window, they follow it.
#[test]
fn show_notes_kept_over_what_is_saved_elsewhere_leaves_the_cards_alone() {
    let dir = tempfile::TempDir::new().unwrap();
    let file = SettingsFile::at(dir.path());
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    let mut none = h.app.settings;
    none.show_notes = false;
    file.save(&none).unwrap();
    h.app.choices = choices_in(dir.path());
    h.frames(1, vec![]);
    failed_show_notes(&mut h, dir.path());
    h.frames(2, vec![]);
    h.click(controls_of(&h, 2).close.center());
    h.frames(1, vec![]);
    assert!(h.app.cards.hidden.contains(&h.id(2)));
    none.paper = noido_core::Paper::Sepia;
    file.save(&none).unwrap();
    switch_away_and_back(&mut h);
    assert_eq!(h.app.settings.paper, none.paper);
    assert!(h.app.settings.show_notes, "undone");
    assert!(h.app.cards.hidden.contains(&h.id(2)), "started afresh");
    let mut all = none;
    all.show_notes = true;
    file.save(&all).unwrap();
    switch_away_and_back(&mut h);
    assert!(h.app.cards.hidden.contains(&h.id(2)), "started afresh");
    change_elsewhere(&h, none);
    h.frames(1, vec![]);
    assert!(!h.app.settings.show_notes);
    assert!(h.app.cards.hidden.is_empty(), "not started afresh");
}

/// Off macOS another window's change comes by way of the file.
#[test]
fn show_notes_reread_from_the_file_starts_the_cards_afresh() {
    fn comes_back(h: &mut Harness) {
        h.focus(false);
        h.focus(true);
    }
    fn opens_settings(h: &mut Harness) {
        open_settings(h);
        h.press(egui::Key::Escape, Modifiers::NONE);
    }
    for reread in [comes_back, opens_settings] {
        let dir = tempfile::TempDir::new().unwrap();
        let file = SettingsFile::at(dir.path());
        let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
        h.focus(true);
        h.app.choices = choices_in(dir.path());
        showing(&mut h);
        h.click(controls_of(&h, 2).close.center());
        h.frames(1, vec![]);
        assert!(h.app.cards.hidden.contains(&h.id(2)));
        let shown = h.app.settings;
        let mut none = shown;
        none.show_notes = false;
        file.save(&none).unwrap();
        reread(&mut h);
        assert!(!h.app.settings.show_notes, "not reread");
        file.save(&shown).unwrap();
        reread(&mut h);
        h.frames(2, vec![]);
        assert_eq!(cards_drawn(&h).len(), 3, "one stayed hidden");
    }
}

#[test]
fn scrolling_moves_cards_with_the_page() {
    let mut h = three_notes(vec2(700.0, 1000.0), egui::Key::W);
    showing(&mut h);
    let offsets = |h: &Harness| -> Vec<Vec2> {
        cards_drawn(h)
            .iter()
            .map(|(i, card)| card.min - icon_of(h, *i).min)
            .collect()
    };
    let before = offsets(&h);
    let icon = icon_of(&h, 0);
    h.press(egui::Key::ArrowDown, Modifiers::NONE);
    h.frames(3, vec![]);
    assert_ne!(icon_of(&h, 0), icon, "did not scroll");
    // Equal but for float rounding, which differs with how far down
    // the pages start: under a taller title bar on macOS.
    let after = offsets(&h);
    assert_eq!(after.len(), before.len());
    assert!(
        after
            .iter()
            .zip(&before)
            .all(|(a, b)| (*a - *b).length() < 0.01),
        "{after:?} from {before:?}"
    );
}

#[test]
fn undo_while_shown_brings_back_the_card_deleted_and_no_hidden_one() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    showing(&mut h);
    h.click(controls_of(&h, 0).close.center());
    h.frames(1, vec![]);
    assert!(h.app.cards.hidden.contains(&h.id(0)));
    h.click(controls_of(&h, 1).delete.center());
    h.frames(1, vec![]);
    assert_eq!(cards_drawn(&h).len(), 1);
    let at = away(&h);
    hover(&mut h, at);
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(2, vec![]);
    assert_eq!(notes_drawn(&h), [h.id(1), h.id(2)]);
    assert_eq!(h.app.cards.hidden, [h.id(0)]);
}

#[test]
fn a_newer_settings_file_is_not_saved_over_by_shift_n() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("settings.toml");
    let newer = "version = 2\nshow_notes = true\n";
    std::fs::write(&path, newer).unwrap();
    let mut h = settings_in(dir.path());
    let was = h.app.settings.show_notes;
    h.press(egui::Key::N, Modifiers::SHIFT);
    h.frames(2, vec![]);
    assert_eq!(h.app.settings.show_notes, !was, "not toggled for this run");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
}

#[test]
fn the_toggle_is_saved_and_shared() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut windows = two_windows(dir.path());
    assert!(windows[0].app.settings.show_notes);
    windows[0].press(egui::Key::N, Modifiers::SHIFT);
    assert_eq!(hand_over(&mut windows), 1);
    let saved = SettingsFile::at(dir.path()).load().unwrap();
    assert!(!saved.show_notes, "not saved");
    let other = windows[1].app.settings;
    assert!(!other.show_notes, "other windows not told");
}

/// Three notes at one word near the top of the first page or the bottom
/// of the last.
#[test]
fn with_every_card_shown_each_can_be_scrolled_to() {
    let line = "x".repeat(80);
    let page: &[&str] = &[&line];
    let places: [fn(usize) -> (f32, f32); 2] = [|_| (72.0, 80.0), |_| (72.0, 770.0)];
    for size in [11.0, 14.67, 20.0] {
        for lines in [1, 3, 12] {
            for paged in [false, true] {
                for (at_end, place) in [false, true].into_iter().zip(places) {
                    let engine = TextEngine::new(&[page, page]).placed(place);
                    let mut h = searching(&engine);
                    text_size(&mut h, size);
                    h.size = vec2(700.0, 900.0);
                    h.app.queue(Action::FitWidth);
                    if paged {
                        h.app.queue(Action::ToggleContinuous);
                    }
                    let (on, key) = [(0, egui::Key::Home), (1, egui::Key::End)][at_end as usize];
                    go_to(&mut h, on);
                    h.until(|h| matches!(h.app.session.texts().get(on), PageTextState::Known(_)));
                    for char in [30, 34, 38] {
                        add_spot(&mut h, on, char, &vec!["line"; lines].join("\n"));
                    }
                    h.app.session.look_again(false);
                    answered(&mut h);
                    showing(&mut h);
                    h.press(key, Modifiers::NONE);
                    h.frames(30, vec![]);
                    let view = h.app.last_scroll.unwrap().inner;
                    let cards = cards_drawn(&h);
                    let name = format!("{size}, {lines} lines, paged: {paged}, {on}");
                    assert_eq!(cards.len(), 3, "{name}");
                    for (_, card) in &cards {
                        let within = if at_end {
                            card.max.y <= view.max.y + 0.5
                        } else {
                            card.min.y >= view.min.y - 0.5
                        };
                        assert!(within, "{name}: {card:?} in {view:?}");
                    }
                    assert!(none_overlap(&cards), "{name}: {cards:?}");
                }
            }
        }
    }
}

#[test]
fn a_moved_card_on_the_page_stays_where_it_was_put() {
    let mut h = three_notes(vec2(700.0, 1000.0), egui::Key::W);
    showing(&mut h);
    let laid = controls_of(&h, 1).card;
    let by = vec2(40.0, 300.0);
    let at = header_of(&h, 1);
    h.drag(at, by);
    h.frames(2, vec![]);
    assert!(card_of(&h, 1).unwrap().offset.is_some(), "no offset kept");
    let moved = controls_of(&h, 1).card;
    assert!(
        (moved.min - laid.min - by).length() < 1.0,
        "{laid:?} to {moved:?}"
    );
    assert!(none_overlap(&cards_drawn(&h)), "{:?}", cards_drawn(&h));
    // Undo leaves it: where a card sits is no undo step.
    let at = away(&h);
    hover(&mut h, at);
    h.press(egui::Key::Z, Modifiers::COMMAND);
    h.frames(3, vec![]);
    assert_eq!(controls_of(&h, 1).card.min, moved.min, "undo moved it");
}

#[test]
fn the_a_button_is_lit_until_a_card_is_moved_and_puts_it_back() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "placed");
    open_card(&mut h, index);
    let auto = controls_of(&h, index).card;
    assert_eq!(controls_of(&h, index).auto.map(|(_, lit)| lit), Some(true));
    let at = header_of(&h, index);
    h.drag(at, vec2(60.0, 40.0));
    h.frames(1, vec![]);
    assert_eq!(controls_of(&h, index).auto.map(|(_, lit)| lit), Some(false));
    let (button, _) = controls_of(&h, index).auto.unwrap();
    h.click(button.center());
    h.frames(2, vec![]);
    let note = card_of(&h, index).unwrap();
    assert_eq!((note.offset, note.size), (None, None));
    assert_eq!(controls_of(&h, index).card, auto, "not back in place");
    assert_eq!(controls_of(&h, index).auto.map(|(_, lit)| lit), Some(true));
}

#[test]
fn a_default_cards_header_is_one_row() {
    for size in [11.0, 14.67, 20.0] {
        let (mut h, _) = selecting();
        text_size(&mut h, size);
        let index = add_spot(&mut h, 0, 7, "default");
        open_card(&mut h, index);
        let c = controls_of(&h, index);
        let (auto, _) = c.auto.expect("no A");
        assert!(
            auto.min.x >= c.swatches[4].max.x,
            "{size}: {auto:?} on the colours"
        );
        assert!(
            auto.top() < c.swatches[4].bottom(),
            "{size}: the buttons on a second row"
        );
        assert!(c.card.contains_rect(auto), "{size}: {auto:?} outside");
    }
}

#[test]
fn a_narrowest_cards_header_controls_do_not_overlap() {
    for size in [11.0, 14.67, 20.0] {
        let (mut h, _) = selecting();
        text_size(&mut h, size);
        let index = add_spot(&mut h, 0, 7, "narrow");
        open_card(&mut h, index);
        let grip = controls_of(&h, index).grip.center();
        h.drag(grip, vec2(-400.0, 0.0));
        h.frames(2, vec![]);
        let c = controls_of(&h, index);
        assert!(
            (c.card.width() - crate::notes::card_min(&h.ctx).x).abs() < 1.0,
            "{size}: {:?}",
            c.card
        );
        let mut rects: Vec<Rect> = c.swatches.to_vec();
        rects.extend([c.delete, c.close, c.auto.expect("no A").0]);
        for (i, a) in rects.iter().enumerate() {
            assert!(
                c.card.contains_rect(*a),
                "{size}: {a:?} outside {:?}",
                c.card
            );
            for b in &rects[i + 1..] {
                assert!(
                    !a.intersects(*b) || a.intersect(*b).area() < 0.01,
                    "{size}: {a:?} on {b:?}"
                );
            }
        }
        assert!(
            !c.text.intersects(c.delete),
            "{size}: the text under the buttons"
        );
    }
}

/// The window made narrower until the cards leave the margin: the last
/// card in it, the narrowest there is, still has room for its header.
#[test]
fn the_narrowest_margin_cards_header_fits_at_any_text_size() {
    for size in [11.0, 14.67, 20.0] {
        let mut h = three_notes(vec2(1200.0, 700.0), egui::Key::F);
        text_size(&mut h, size);
        showing(&mut h);
        let mut last = None;
        while in_the_margin(&h, 1) {
            let room = h.size.x - page_on_screen(&h, 0).right();
            last = Some((controls_of(&h, 1), room));
            h.size.x -= 4.0;
            h.frames(3, vec![]);
        }
        let (c, room) = last.expect("never in the margin");
        assert!(c.card.width() < 200.0, "{size}: {:?}", c.card);
        // Buttons too wide for a card push its edge out.
        assert!(
            c.card.width() <= room - 2.0 * noido_core::note_layout::GAP,
            "{size}: {:?} in {room}",
            c.card
        );
        let mut rects: Vec<Rect> = c.swatches.to_vec();
        rects.extend([c.delete, c.close]);
        for (i, a) in rects.iter().enumerate() {
            assert!(
                c.card.contains_rect(*a),
                "{size}: {a:?} outside {:?}",
                c.card
            );
            for b in &rects[i + 1..] {
                assert!(
                    !a.intersects(*b) || a.intersect(*b).area() < 0.01,
                    "{size}: {a:?} on {b:?}"
                );
            }
        }
        assert!(!c.text.intersects(c.delete), "{size}: text under a button");
    }
}

/// Two pages side by side, the left one with a note, whose card goes in
/// the left margin.
fn note_in_the_left_margin() -> Harness {
    let size = |height| Size {
        width: 612.0,
        height,
    };
    let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"]])
        .with_sizes(vec![size(792.0), size(500.0)]);
    let mut h = searching(&engine);
    h.until(|h| {
        matches!(
            h.app.session.texts().get(0),
            noido_core::PageTextState::Known(_)
        )
    });
    h.size = vec2(2200.0, 700.0);
    h.press(egui::Key::D, Modifiers::NONE);
    h.press(egui::Key::F, Modifiers::NONE);
    h.frames(3, vec![]);
    add_spot(&mut h, 0, 2, "left");
    h
}

/// Makes the window as narrow as it can be with `index`'s card still in
/// the margin.
fn narrowest_margin(h: &mut Harness, index: impl Which) {
    assert!(in_the_margin(h, index), "never in the margin");
    while in_the_margin(h, index) {
        h.size.x -= 4.0;
        h.frames(3, vec![]);
    }
    h.size.x += 4.0;
    h.frames(3, vec![]);
    assert!(in_the_margin(h, index), "not back in the margin");
}

/// Written in, and resized meanwhile, a card in the narrowest margin
/// stays as wide as the margin has room for, and where it was.
#[test]
fn a_card_written_in_stays_within_a_narrow_margin() {
    for size in [11.0, 14.67, 20.0] {
        let right = three_notes(vec2(1200.0, 700.0), egui::Key::F);
        for (side, mut h, index) in [("right", right, 1), ("left", note_in_the_left_margin(), 0)] {
            let what = format!("{side}, {size}");
            text_size(&mut h, size);
            showing(&mut h);
            narrowest_margin(&mut h, index);
            let before = controls_of(&h, index).card;
            assert!(before.width() < 200.0, "{what}: {before:?}");
            let kept = |h: &Harness, when: &str| {
                let c = controls_of(h, index);
                let near = |a: f32, b: f32| (a - b).abs() < 1.0;
                assert!(
                    near(c.card.left(), before.left())
                        && near(c.card.right(), before.right())
                        && near(c.card.top(), before.top()),
                    "{what}, {when}: {:?}, not {before:?}",
                    c.card
                );
                for button in [c.close, c.delete] {
                    assert!(c.card.contains_rect(button), "{what}, {when}: {button:?}");
                }
                c.card.height()
            };
            type_in(&mut h, index, "x");
            h.frames(2, vec![]);
            assert!(focused_on(&h, index), "{what}: not writing");
            let height = kept(&h, "writing");
            assert!((height - before.height()).abs() < 1.0, "{what}: {height}");
            let grip = controls_of(&h, index).grip.center();
            h.drag(grip, vec2(60.0, 30.0));
            h.frames(2, vec![]);
            assert!(focused_on(&h, index), "{what}: writing ended");
            let resized = kept(&h, "resized");
            assert!(resized > height + 20.0, "{what}: not resized");
            let at = away(&h);
            h.click(at);
            h.frames(2, vec![]);
            assert!(!focused_on(&h, index), "{what}: still writing");
            assert!((kept(&h, "written") - resized).abs() < 1.0, "{what}");
        }
    }
}

/// A card made narrower or wider while it is written in stays beside
/// its page in the left margin, as one that isn't.
#[test]
fn a_card_resized_while_written_in_stays_beside_its_page() {
    let mut h = note_in_the_left_margin();
    showing(&mut h);
    type_in(&mut h, 0, "x");
    for by in [-80.0, 60.0] {
        let width = controls_of(&h, 0).card.width();
        let grip = controls_of(&h, 0).grip.center();
        h.drag(grip, vec2(by, 0.0));
        h.frames(2, vec![]);
        assert!(focused_on(&h, 0), "writing ended");
        let card = controls_of(&h, 0).card;
        assert!((card.width() - width - by).abs() < 1.0, "{card:?}");
        let gap = page_on_screen(&h, 0).left() - card.right();
        assert!((gap - noido_core::note_layout::GAP).abs() < 1.0, "{gap}");
    }
}

#[test]
fn a_card_kept_narrower_than_its_buttons_need_is_shown_wide_enough() {
    for size in [11.0, 14.67] {
        let (mut h, _) = selecting();
        text_size(&mut h, size);
        let index = add_spot(&mut h, 0, 7, "narrow");
        // Resized by an earlier version, at a smaller text size.
        h.app.session.set_card(index, Some([150.0, 120.0]), None);
        open_card(&mut h, index);
        let c = controls_of(&h, index);
        assert!(
            c.card.width() >= crate::notes::card_min(&h.ctx).x - 0.5,
            "{size}: {:?}",
            c.card
        );
        let mut rects: Vec<Rect> = c.swatches.to_vec();
        rects.extend([c.delete, c.close, c.auto.expect("no A").0]);
        for r in rects {
            assert!(
                c.card.contains_rect(r),
                "{size}: {r:?} outside {:?}",
                c.card
            );
        }
        // Shown so, not written so.
        let note = card_of(&h, index).unwrap();
        assert_eq!(note.size, Some([150.0, 120.0]), "{size}");
    }
}

#[test]
fn the_a_button_puts_back_a_resized_card() {
    let (mut h, _) = selecting();
    let index = add_spot(&mut h, 0, 7, "sized");
    open_card(&mut h, index);
    let auto = controls_of(&h, index).card;
    let grip = controls_of(&h, index).grip.center();
    h.drag(grip, vec2(40.0, 30.0));
    h.frames(1, vec![]);
    assert!(card_of(&h, index).unwrap().size.is_some(), "not resized");
    assert_eq!(controls_of(&h, index).auto.map(|(_, lit)| lit), Some(false));
    let (button, _) = controls_of(&h, index).auto.unwrap();
    h.click(button.center());
    h.frames(2, vec![]);
    assert_eq!(card_of(&h, index).unwrap().size, None);
    assert_eq!(controls_of(&h, index).card, auto);
}

#[test]
fn a_card_in_the_margin_stays_put_when_dragged_and_has_no_a() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    showing(&mut h);
    let page = page_on_screen(&h, 0);
    let laid = controls_of(&h, 1).card;
    assert!(laid.min.x >= page.max.x, "not in the margin: {laid:?}");
    assert_eq!(controls_of(&h, 1).auto, None, "an A in the margin");
    let at = header_of(&h, 1);
    h.drag(at, vec2(-300.0, 60.0));
    h.frames(2, vec![]);
    assert_eq!(card_of(&h, 1).unwrap().offset, None);
    assert_eq!(controls_of(&h, 1).card, laid, "it moved");
}

#[test]
fn a_moved_card_goes_to_the_margin_when_there_is_room_and_back_when_not() {
    let mut h = three_notes(vec2(700.0, 1000.0), egui::Key::F);
    showing(&mut h);
    let at = header_of(&h, 1);
    h.drag(at, vec2(40.0, 300.0));
    h.frames(2, vec![]);
    let offset = card_of(&h, 1).unwrap().offset.expect("not moved");
    let from_icon = |h: &Harness| controls_of(h, 1).card.min - icon_of(h, 1).min;
    assert!((from_icon(&h) - vec2(offset[0], offset[1])).length() < 1.0);
    h.size = vec2(1600.0, 1000.0);
    h.frames(4, vec![]);
    let page = page_on_screen(&h, 0);
    let card = controls_of(&h, 1).card;
    assert!(card.min.x >= page.max.x, "not in the margin: {card:?}");
    assert!(none_overlap(&cards_drawn(&h)), "{:?}", cards_drawn(&h));
    h.size = vec2(700.0, 1000.0);
    h.frames(4, vec![]);
    assert!(
        (from_icon(&h) - vec2(offset[0], offset[1])).length() < 1.0,
        "not back where it was put"
    );
}

#[test]
fn a_peek_beside_a_margin_goes_to_the_margin_without_an_a() {
    let mut h = three_notes(vec2(700.0, 1000.0), egui::Key::F);
    showing(&mut h);
    let at = header_of(&h, 1);
    h.drag(at, vec2(40.0, 300.0));
    h.frames(2, vec![]);
    assert!(card_of(&h, 1).unwrap().offset.is_some(), "not moved");
    h.size = vec2(1600.0, 1000.0);
    h.frames(4, vec![]);
    h.click(controls_of(&h, 1).close.center());
    h.frames(1, vec![]);
    let icon = icon_of(&h, 1);
    hover(&mut h, icon.center());
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.peek, Some(h.id(1)), "no peek");
    assert_eq!(controls_of(&h, 1).auto, None, "an A beside a margin");
    assert!(in_the_margin(&h, 1), "{:?}", controls_of(&h, 1).card);
    assert!(none_overlap(&cards_drawn(&h)), "{:?}", cards_drawn(&h));
}

#[test]
fn with_notes_hidden_an_opened_card_goes_to_the_margin() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    assert!(!h.app.settings.show_notes);
    open_card(&mut h, 1);
    open_card(&mut h, 2);
    assert!(in_the_margin(&h, 1), "{:?}", controls_of(&h, 1).card);
    assert!(in_the_margin(&h, 2), "{:?}", controls_of(&h, 2).card);
    assert_eq!(controls_of(&h, 1).auto, None, "an A in the margin");
    assert!(none_overlap(&cards_drawn(&h)), "{:?}", cards_drawn(&h));
    assert_eq!(cards_drawn(&h).len(), 2, "more than the opened ones");
}

/// A card on a wide page, moved to beside the narrow page under it,
/// which has room there for its own.
#[test]
fn with_notes_hidden_margin_cards_keep_clear_of_one_hanging_on_a_page() {
    let size = |width, height| Size { width, height };
    let engine = TextEngine::new(&[&["the cat sat"], &["a dog"]])
        .with_sizes(vec![size(1200.0, 200.0), size(400.0, 900.0)]);
    // Whichever is opened first.
    for hanging_first in [true, false] {
        let mut h = searching(&engine);
        h.size = vec2(1200.0, 700.0);
        h.press(egui::Key::W, Modifiers::NONE);
        h.press(egui::Key::Home, Modifiers::NONE);
        h.until(|h| {
            (0..2).all(|page| {
                matches!(
                    h.app.session.texts().get(page),
                    noido_core::PageTextState::Known(_)
                )
            })
        });
        let hanging = add_spot(&mut h, 0, 2, "hanging");
        let margin = add_spot(&mut h, 1, 2, "in the margin");
        let icons = icon_of(&h, margin).min - icon_of(&h, hanging).min;
        let beside = page_on_screen(&h, 1).right() - icon_of(&h, hanging).left() + 20.0;
        let offset = [beside, icons.y - 30.0];
        h.app.session.set_card(hanging, None, Some(offset));
        for index in if hanging_first {
            [hanging, margin]
        } else {
            [margin, hanging]
        } {
            open_card(&mut h, index);
        }
        let card = |h: &Harness, index| controls_of(h, index).card;
        let place = card(&h, hanging).min - icon_of(&h, hanging).min;
        assert!((place - Vec2::from(offset)).length() < 1.0, "{place}");
        let at = card(&h, margin);
        assert!(at.left() > page_on_screen(&h, 1).right(), "{at:?}");
        assert!(none_overlap(&cards_drawn(&h)), "{:?}", cards_drawn(&h));
        // A scroll takes it along with its page, and no further.
        let from_page = |h: &Harness| card(h, margin).min - page_on_screen(h, 1).min;
        let before = from_page(&h);
        scroll_by(&mut h, 40.0);
        assert!((from_page(&h) - before).length() < 1.0, "it moved");
        // Closed, it is no more in the way.
        let close = controls_of(&h, hanging).close.center();
        h.click(close);
        h.frames(2, vec![]);
        let icon = icon_of(&h, margin);
        assert!((card(&h, margin).top() - icon.top()).abs() < 1.0);
    }
}

#[test]
fn with_notes_hidden_a_card_in_the_margin_closes_every_time() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    for round in 0..3 {
        open_card(&mut h, 1);
        assert!(in_the_margin(&h, 1), "round {round}");
        h.click(controls_of(&h, 1).close.center());
        h.frames(2, vec![]);
        assert!(
            !h.app.cards.open.contains(&h.id(1)),
            "still open, round {round}"
        );
        assert!(
            !cards_drawn(&h).iter().any(|(i, _)| *i == h.id(1)),
            "still drawn, round {round}"
        );
    }
}

#[test]
fn closing_a_peek_at_a_hidden_card_in_the_margin_keeps_it_hidden() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    showing(&mut h);
    h.click(controls_of(&h, 1).close.center());
    h.frames(1, vec![]);
    assert!(h.app.cards.hidden.contains(&h.id(1)), "not hidden");
    let icon = icon_of(&h, 1);
    hover(&mut h, icon.center());
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.peek, Some(h.id(1)), "no peek");
    let close = controls_of(&h, 1).close.center();
    h.click(close);
    h.frames(2, vec![]);
    assert!(h.app.cards.hidden.contains(&h.id(1)), "shown again");
}

#[test]
fn a_peek_in_the_margin_moves_no_other_card() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    open_card(&mut h, 2);
    let at = icon_of(&h, 1).center();
    let before = controls_of(&h, 2).card;
    hover(&mut h, at);
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.peek, Some(h.id(1)), "no peek");
    assert!(in_the_margin(&h, 1), "{:?}", controls_of(&h, 1).card);
    assert_eq!(controls_of(&h, 2).card, before, "moved by the peek");
    assert!(none_overlap(&cards_drawn(&h)), "{:?}", cards_drawn(&h));
    // Opened, it stays where it peeked, and the other card too.
    let peeked = controls_of(&h, 1).card;
    h.click(at);
    h.frames(2, vec![]);
    assert_eq!(controls_of(&h, 1).card, peeked);
    assert_eq!(controls_of(&h, 2).card, before);
}

#[test]
fn a_peek_in_the_margin_can_be_reached_slowly_past_other_icons() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    let from = icon_of(&h, 1).center();
    hover(&mut h, from);
    h.frames(1, vec![]);
    assert!(in_the_margin(&h, 1), "{:?}", controls_of(&h, 1).card);
    let to = controls_of(&h, 1).card.center();
    // Over the next note's icon on the way, slower than the grace.
    let past = icon_of(&h, 2).center();
    assert!(past.x > from.x && past.x < to.x, "{from:?} {past:?} {to:?}");
    let steps = 20;
    let mut path = vec![past];
    path.extend((1..=steps).map(|k| from + (to - from) * (k as f32 / steps as f32)));
    for at in path {
        hover(&mut h, at);
        h.frames(2, vec![]);
        assert_eq!(h.app.cards.peek, Some(h.id(1)), "lost at {at:?}");
    }
}

#[test]
fn with_notes_hidden_a_peek_goes_to_the_margin() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    let icon = icon_of(&h, 1);
    hover(&mut h, icon.center());
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.peek, Some(h.id(1)), "no peek");
    assert!(in_the_margin(&h, 1), "{:?}", controls_of(&h, 1).card);
    // Opening it doesn't move it.
    let peeked = controls_of(&h, 1).card;
    h.click(icon.center());
    h.frames(2, vec![]);
    assert!(h.app.cards.open.contains(&h.id(1)), "not opened");
    assert_eq!(controls_of(&h, 1).card, peeked);
}

#[test]
fn with_notes_hidden_and_no_margin_an_opened_card_hangs_from_its_icon() {
    let mut h = three_notes(vec2(700.0, 1000.0), egui::Key::F);
    open_card(&mut h, 1);
    let icon = icon_of(&h, 1);
    let card = controls_of(&h, 1);
    let view = h.app.last_scroll.unwrap().inner;
    let gap = noido_core::note_place::CARD_GAP;
    let hanging = pos2(icon.min.x, icon.max.y + gap);
    assert!(view.contains(hanging + card.card.size()));
    assert!(
        (card.card.min - hanging).length() < 1.0,
        "{:?}, not at {hanging:?}",
        card.card
    );
    assert!(card.auto.is_some(), "no A on the page");
}

#[test]
fn a_card_being_written_does_not_move_when_a_note_is_added() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    showing(&mut h);
    type_in(&mut h, 2, "x");
    assert!(focused_on(&h, 2), "not writing");
    let writing = controls_of(&h, 2).card;
    // First in reading order: the stack would push the others down.
    let first = add_spot(&mut h, 0, 0, "first");
    h.frames(2, vec![]);
    assert!(focused_on(&h, 2), "the field lost focus");
    assert_eq!(controls_of(&h, 2).card.min, writing.min, "it moved");
    assert!(cards_drawn(&h).iter().any(|(i, _)| *i == first));
    assert!(none_overlap(&cards_drawn(&h)), "{:?}", cards_drawn(&h));
}

#[test]
fn a_card_rejoins_the_layout_when_writing_ends_without_an_offset() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    showing(&mut h);
    type_in(&mut h, 2, "x");
    add_spot(&mut h, 0, 0, "first");
    h.frames(2, vec![]);
    let at = away(&h);
    h.click(at);
    h.frames(2, vec![]);
    assert!(!focused_on(&h, 2));
    assert_eq!(card_of(&h, 2).unwrap().offset, None, "kept as moved");
    assert!(none_overlap(&cards_drawn(&h)), "{:?}", cards_drawn(&h));
}

#[test]
fn a_note_deleted_from_its_card_keeps_the_others_shown() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    showing(&mut h);
    h.click(controls_of(&h, 2).close.center());
    h.frames(1, vec![]);
    h.click(controls_of(&h, 0).delete.center());
    h.frames(2, vec![]);
    let drawn = notes_drawn(&h);
    assert_eq!(drawn, [h.id(0)], "the note after it was lost");
    assert_eq!(h.app.cards.hidden, [h.id(1)], "the hidden one moved");
}

#[test]
fn hiding_an_emptied_card_hides_no_other() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    showing(&mut h);
    backspace_in(&mut h, 1);
    for _ in 0..3 {
        h.press(egui::Key::Backspace, Modifiers::NONE);
    }
    h.frames(1, vec![]);
    h.click(controls_of(&h, 1).close.center());
    h.frames(2, vec![]);
    assert_eq!(
        h.app.session.annotations().items().len(),
        2,
        "the emptied spot stayed"
    );
    assert!(h.app.cards.hidden.is_empty(), "{:?}", h.app.cards.hidden);
    let drawn = notes_drawn(&h);
    assert_eq!(drawn, [h.id(0), h.id(1)]);
}

#[test]
fn a_hidden_card_peeked_at_can_be_written_in() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    showing(&mut h);
    h.click(controls_of(&h, 1).close.center());
    h.frames(1, vec![]);
    let icon = icon_of(&h, 1).center();
    hover(&mut h, icon);
    h.frames(1, vec![]);
    assert_eq!(h.app.cards.peek, Some(h.id(1)), "no peek");
    type_in(&mut h, 1, "z");
    let at = away(&h);
    hover(&mut h, at);
    h.frames(30, vec![]);
    assert!(focused_on(&h, 1), "the field lost focus");
    assert!(
        cards_drawn(&h).iter().any(|(i, _)| *i == h.id(1)),
        "the card being written vanished"
    );
}

#[test]
fn the_left_page_of_a_spread_of_unequal_pages_uses_the_left_margin() {
    let size = |height| Size {
        width: 612.0,
        height,
    };
    let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"]])
        .with_sizes(vec![size(792.0), size(500.0)]);
    let mut h = searching(&engine);
    h.until(|h| {
        matches!(
            h.app.session.texts().get(0),
            noido_core::PageTextState::Known(_)
        )
    });
    h.size = vec2(2200.0, 1000.0);
    h.press(egui::Key::D, Modifiers::NONE);
    h.press(egui::Key::F, Modifiers::NONE);
    h.frames(3, vec![]);
    let (left, right) = (page_on_screen(&h, 0), page_on_screen(&h, 1));
    assert!(
        left.max.x <= right.min.x,
        "not a spread: {left:?} {right:?}"
    );
    let index = add_spot(&mut h, 0, 2, "left");
    showing(&mut h);
    let card = controls_of(&h, index).card;
    assert!(card.max.x <= left.min.x, "{card:?} not left of {left:?}");
}

#[test]
fn a_new_note_near_the_bottom_opens_in_view() {
    let (mut h, _) = selecting();
    h.size = vec2(700.0, 260.0);
    h.press(egui::Key::W, Modifiers::NONE);
    h.frames(2, vec![]);
    showing(&mut h);
    h.press(egui::Key::Home, Modifiers::NONE);
    h.frames(3, vec![]);
    let at = screen_pos(&h, 0, 112.0, 95.0);
    let view = h.app.last_scroll.unwrap().inner;
    assert!(
        view.contains(at) && at.y > view.center().y,
        "{at:?} in {view:?}"
    );
    h.press(egui::Key::N, Modifiers::NONE);
    h.click(at);
    h.frames(2, vec![]);
    assert!(h.app.session.draft().is_some(), "no note started");
    let card = controls_of(&h, CardId::New).card;
    let view = h.app.last_scroll.unwrap().inner;
    assert!(view.contains_rect(card), "{card:?} out of {view:?}");
}

#[test]
fn narrowing_the_window_moves_cards_onto_the_page() {
    let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
    showing(&mut h);
    h.size = vec2(700.0, 1000.0);
    h.press(egui::Key::W, Modifiers::NONE);
    h.frames(3, vec![]);
    let page = page_on_screen(&h, 0);
    let drawn = cards_drawn(&h);
    assert_eq!(drawn.len(), 3, "{drawn:?}");
    for (i, card) in &drawn {
        assert!(card.intersects(page), "{i:?}: {card:?} off {page:?}");
    }
    assert!(none_overlap(&drawn), "{drawn:?}");
}

#[test]
fn n_then_esc_places_nothing() {
    let (mut h, _) = selecting();
    h.press(egui::Key::N, Modifiers::NONE);
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(1, vec![]);
    assert!(!h.app.placing_note);
    let at = screen_pos(&h, 0, 112.0, 95.0);
    h.click(at);
    h.frames(1, vec![]);
    assert_eq!(h.app.session.draft(), None);
}

#[test]
fn n_then_a_click_on_a_page_without_text_keeps_placing() {
    let mut h = textless();
    h.press(egui::Key::N, Modifiers::NONE);
    let at = screen_pos(&h, 0, 300.0, 400.0);
    h.click(at);
    h.frames(1, vec![]);
    assert!(h.app.placing_note);
    assert_eq!(h.app.session.draft(), None);
}

#[test]
fn a_new_note_left_empty_leaves_nothing() {
    let (mut h, _) = selecting();
    h.press(egui::Key::N, Modifiers::NONE);
    let at = screen_pos(&h, 0, 112.0, 95.0);
    h.click(at);
    h.frames(1, vec![]);
    assert!(h.app.session.draft().is_some());
    write_and_leave(&mut h, "");
    assert_eq!(h.app.session.draft(), None);
    assert!(h.app.session.annotations().items().is_empty());
    assert!(
        !h.app.session.annotations_mut().undo(),
        "an undo step for nothing"
    );
}

#[test]
fn add_note_here_places_at_the_right_click() {
    let (mut h, _) = selecting();
    let at = screen_pos(&h, 0, 112.0, 95.0);
    h.right_click(at);
    let entry = h.text_rect("Add note here").expect("the menu offers it");
    h.click(entry.center());
    h.frames(1, vec![]);
    let draft = h.app.session.draft().cloned().expect("a draft");
    let cat = noido_core::Location { part: 0, char: 7 };
    assert_eq!(draft.target, noido_session::DraftTarget::NewSpot(cat));
    assert!(focused_on(&h, CardId::New));
}
