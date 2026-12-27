use super::*;

// ---- Outline ----

const NO_OUTLINE: &str = "This document has no outline";

fn row_entries(h: &Harness) -> Vec<usize> {
    outline_rows(h).into_iter().map(|r| r.entry).collect()
}

/// The titles of the rows filled as the current entry's.
fn marked_rows(h: &Harness) -> Vec<String> {
    let fill = h.ctx.global_style().visuals.selection.bg_fill;
    outline_rows(h)
        .into_iter()
        .filter(|r| {
            h.shapes.iter().any(|c| {
                matches!(&c.shape, egui::Shape::Rect(s) if s.fill == fill && r.row.contains_rect(s.rect))
            })
        })
        .map(|r| r.title)
        .collect()
}

/// Moves the pointer onto the row and runs a frame there.
fn hover_row(h: &mut Harness, title: &str) {
    let row = row_of(h, title);
    h.frames(1, vec![Event::PointerMoved(row.row.center())]);
    h.frames(1, vec![]);
}

/// Where `text` was drawn last frame, within `row`'s height.
fn text_in_row(h: &Harness, text: &str, row: Rect) -> Option<Rect> {
    h.latest_texts()
        .into_iter()
        .find(|(t, r)| t == text && row.y_range().contains(r.center().y))
        .map(|(_, r)| r)
}

fn shows_no_outline(h: &Harness) -> bool {
    h.texts().iter().any(|t| t == NO_OUTLINE)
}

#[test]
fn row_shows_title_and_number() {
    let h = outline_ready(&outline_engine());
    assert_eq!(
        row_titles(&h),
        [
            "Preface",
            "Part One",
            "Chapter 1",
            "Chapter 2",
            "Web",
            "Script",
            "Void"
        ]
    );
    let number = |title: &str| row_of(&h, title).number;
    // The short form: a printed number alone, a file number where the
    // page has no label.
    assert_eq!(number("Chapter 2"), "61");
    assert_eq!(number("Preface"), "(1)");
    // Web and no-target rows have none.
    assert_eq!(number("Web"), "");
    assert_eq!(number("Void"), "");
    assert_eq!(number("Part One"), "");
    assert!(h.texts().contains(&"61".to_owned()), "{:?}", h.texts());
    assert!(h.texts().contains(&"Chapter 2".to_owned()));
    // Deeper rows are indented, and the number is the weak colour.
    let (preface, chapter) = (row_of(&h, "Preface"), row_of(&h, "Chapter 2"));
    let left = |title: &str, row: &crate::sidebar::OutlineRowRects| {
        text_in_row(&h, title, row.row).unwrap().min.x
    };
    assert!(left("Chapter 2", &chapter) > left("Preface", &preface) + 5.0);
    assert_ne!(h.text_color("61"), h.text_color("Chapter 2"));
}

#[test]
fn click_jumps_flashes_and_adds_history() {
    let mut h = outline_ready(&outline_engine());
    hover_row(&mut h, "Chapter 2");
    assert_eq!(h.cursor, egui::CursorIcon::PointingHand);
    click_row(&mut h, "Chapter 2");
    assert_eq!(h.app.chosen, Some(5));
    assert_eq!(h.app.clicked_entry, Some(4));
    assert_eq!(h.centre().page, 5);
    assert_eq!(h.app.history.back_entries().len(), 1);
    h.until(|h| !flash_outlines(h).is_empty());
    assert!(!flash_outlines(&h).is_empty());
    assert_eq!(marked_rows(&h), ["Chapter 2"]);
    h.press(egui::Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(h.centre().page, 0);
}

#[test]
fn click_on_chevron_folds_without_jumping() {
    let mut h = outline_ready(&outline_engine());
    let row = row_of(&h, "Chapter 1");
    let chevron = row.chevron.expect("a branch has a chevron");
    assert!(chevron.width() >= row.row.height(), "{chevron:?}");
    assert!(row_of(&h, "Chapter 2").chevron.is_none());
    assert!(row_of(&h, "Preface").chevron.is_none());
    h.click(chevron.center());
    h.frames(2, vec![]);
    assert!(row_titles(&h).contains(&"Section 1.1".to_owned()));
    assert_eq!(h.app.chosen, None);
    assert_eq!(h.app.clicked_entry, None);
    assert!(h.app.history.back_entries().is_empty());
    assert_eq!(h.centre().page, 0);
    let chevron = row_of(&h, "Chapter 1").chevron.unwrap();
    h.click(chevron.center());
    h.frames(2, vec![]);
    assert!(!row_titles(&h).contains(&"Section 1.1".to_owned()));
    assert!(h.app.history.back_entries().is_empty());
}

#[test]
fn click_on_targetless_parent_toggles() {
    let mut h = outline_ready(&outline_engine());
    hover_row(&mut h, "Part One");
    assert_eq!(h.cursor, egui::CursorIcon::PointingHand);
    click_row(&mut h, "Part One");
    assert_eq!(
        row_titles(&h),
        ["Preface", "Part One", "Web", "Script", "Void"]
    );
    assert_eq!(h.app.chosen, None);
    assert!(h.app.history.back_entries().is_empty());
    click_row(&mut h, "Part One");
    assert!(row_titles(&h).contains(&"Chapter 2".to_owned()));
}

#[test]
fn click_on_targetless_leaf_does_nothing() {
    let mut h = outline_ready(&outline_engine());
    let before = row_titles(&h);
    hover_row(&mut h, "Void");
    assert_ne!(h.cursor, egui::CursorIcon::PointingHand);
    click_row(&mut h, "Void");
    assert_eq!(row_titles(&h), before);
    assert_eq!(h.app.chosen, None);
    assert_eq!(h.app.clicked_entry, None);
    assert!(h.app.history.back_entries().is_empty());
    assert_eq!(h.centre().page, 0);
}

#[test]
fn drag_scrolls_without_jumping() {
    let mut h = outline_ready(&long_outline(100));
    let first = outline_rows(&h)[0].row.center();
    assert_eq!(h.app.sidebar_view.outline_offset(), 0.0);
    h.drag(first + vec2(0.0, 300.0), vec2(0.0, -300.0));
    h.frames(30, vec![]);
    assert!(h.app.sidebar_view.outline_offset() > 100.0);
    assert_eq!(h.app.chosen, None);
    assert_eq!(h.app.clicked_entry, None);
    assert!(h.app.history.back_entries().is_empty());
}

#[test]
fn an_outline_entry_can_lead_to_another_file() {
    let engine = TextEngine::new(&[&["x"] as &[&str]; 10]).with_outline(vec![branch(
        untargeted("Parts"),
        true,
        vec![
            entry("Two", Some(file_target("two.pdf", None))),
            entry("Away", Some(file_target("//host/two.pdf", None))),
        ],
    )]);
    let (mut h, opened) = in_books(engine, |mut app| {
        app.sidebar.open = true;
        app.sidebar.choose(SidebarTab::Outline);
        app
    });
    h.until(|h| h.app.links.outline.is_some());
    h.frames(3, vec![]);
    hover_row(&mut h, "Away");
    assert_ne!(h.cursor, egui::CursorIcon::PointingHand);
    click_row(&mut h, "Away");
    assert!(opened.lock().unwrap().is_empty());
    hover_row(&mut h, "Two");
    assert_eq!(h.cursor, egui::CursorIcon::PointingHand);
    click_row(&mut h, "Two");
    assert_eq!(*opened.lock().unwrap(), [("/books/two.pdf".into(), None)]);
}

#[test]
fn an_outline_entry_can_be_a_page_button() {
    let last = noido_engine::LinkTarget::Step(noido_engine::PageStep::Last);
    let engine =
        TextEngine::new(&[&["x"] as &[&str]; 10]).with_outline(vec![entry("The end", Some(last))]);
    let mut h = outline_ready(&engine);
    hover_row(&mut h, "The end");
    assert_eq!(h.cursor, egui::CursorIcon::PointingHand);
    click_row(&mut h, "The end");
    assert_eq!(h.app.current_page(), Some(9));
}

#[test]
fn web_entry_opens_only_allowed_schemes() {
    let mut h = outline_ready(&outline_engine());
    click_row(&mut h, "Web");
    assert_eq!(h.opened, ["https://example.org/".to_owned()]);
    click_row(&mut h, "Script");
    assert_eq!(h.opened.len(), 1, "{:?}", h.opened);
    assert_eq!(h.app.chosen, None);
    assert!(h.app.history.back_entries().is_empty());
}

/// A reader with branches of each kind, folded and open: with and
/// without targets, one a web address.
fn double_click_engine() -> TextEngine {
    TextEngine::new(&[&["x"] as &[&str]; 10]).with_outline(vec![
        heading("Top", 0),
        branch(heading("Chap", 3), false, vec![heading("Kid", 4)]),
        branch(heading("Open", 6), true, vec![heading("OKid", 7)]),
        branch(untargeted("Folder"), false, vec![heading("FKid", 8)]),
        branch(untargeted("OpenFolder"), true, vec![heading("OFKid", 9)]),
        branch(
            address("WebB", "https://example.org/"),
            false,
            vec![heading("WKid", 9)],
        ),
        heading("Leaf", 8),
    ])
}

/// Two presses in quick succession at `at`.
fn double_click(h: &mut Harness, at: egui::Pos2) {
    h.click(at);
    h.click(at);
    h.frames(2, vec![]);
}

fn double_click_row(h: &mut Harness, title: &str) {
    let at = row_of(h, title).row.center();
    double_click(h, at);
}

#[test]
fn double_click_on_a_folded_branch_with_a_target_jumps_once_and_unfolds() {
    let mut h = outline_ready(&double_click_engine());
    let row = row_of(&h, "Chap").row;
    let offset = h.app.sidebar_view.outline_offset();
    double_click(&mut h, row.center());
    assert_eq!(h.app.history.back_entries().len(), 1);
    assert_eq!(h.app.chosen, Some(3));
    assert!(row_titles(&h).contains(&"Kid".to_owned()));
    assert_eq!(row_of(&h, "Chap").row, row);
    assert_eq!(h.app.sidebar_view.outline_offset(), offset);
}

#[test]
fn double_click_on_an_open_branch_with_a_target_keeps_it_open() {
    let mut h = outline_ready(&double_click_engine());
    double_click_row(&mut h, "Open");
    assert_eq!(h.app.history.back_entries().len(), 1);
    assert!(row_titles(&h).contains(&"OKid".to_owned()));
}

#[test]
fn double_click_on_a_branch_without_a_target_ends_unfolded() {
    let mut h = outline_ready(&double_click_engine());
    double_click_row(&mut h, "Folder");
    assert!(row_titles(&h).contains(&"FKid".to_owned()));
    double_click_row(&mut h, "OpenFolder");
    assert!(row_titles(&h).contains(&"OFKid".to_owned()));
    assert!(h.app.history.back_entries().is_empty());
}

#[test]
fn double_click_on_a_leaf_jumps_once() {
    let mut h = outline_ready(&double_click_engine());
    double_click_row(&mut h, "Leaf");
    assert_eq!(h.app.history.back_entries().len(), 1);
    assert_eq!(h.app.chosen, Some(8));
}

#[test]
fn double_click_on_the_chevron_toggles_twice() {
    let mut h = outline_ready(&double_click_engine());
    let at = row_of(&h, "Chap").chevron.unwrap().center();
    double_click(&mut h, at);
    assert!(!row_titles(&h).contains(&"Kid".to_owned()));
    assert!(h.app.history.back_entries().is_empty());
    let at = row_of(&h, "Open").chevron.unwrap().center();
    double_click(&mut h, at);
    assert!(row_titles(&h).contains(&"OKid".to_owned()));
}

#[test]
fn double_click_on_a_web_branch_opens_once_and_unfolds() {
    let mut h = outline_ready(&double_click_engine());
    double_click_row(&mut h, "WebB");
    assert_eq!(h.opened, ["https://example.org/".to_owned()]);
    assert!(row_titles(&h).contains(&"WKid".to_owned()));
}

#[test]
fn mark_follows_the_pages_without_unfolding() {
    let mut h = outline_ready(&outline_engine());
    let before = row_titles(&h);
    go_to(&mut h, 4);
    h.frames(2, vec![]);
    // Section 1.1 is inside the folded Chapter 1: it stands for it.
    assert_eq!(marked_rows(&h), ["Chapter 1"]);
    assert_eq!(row_titles(&h), before);
    go_to(&mut h, 6);
    h.frames(2, vec![]);
    assert_eq!(marked_rows(&h), ["Chapter 2"]);
    let selection = h.ctx.global_style().visuals.selection.stroke.color;
    assert_eq!(h.text_color("Chapter 2"), Some(selection));
    assert_eq!(h.text_color("61"), Some(selection));
    assert_eq!(row_titles(&h), before);
}

#[test]
fn mark_lands_on_visible_ancestor() {
    let mut h = outline_ready(&outline_engine());
    let chevron = row_of(&h, "Chapter 1").chevron.unwrap();
    h.click(chevron.center());
    go_to(&mut h, 4);
    h.frames(3, vec![]);
    assert_eq!(marked_rows(&h), ["Section 1.1"]);
    let chevron = row_of(&h, "Chapter 1").chevron.unwrap();
    h.click(chevron.center());
    h.frames(2, vec![]);
    assert_eq!(marked_rows(&h), ["Chapter 1"]);
}

#[test]
fn tree_scrolls_to_the_marked_row() {
    let mut h = outline_ready(&long_outline(80));
    assert!(!row_entries(&h).contains(&70));
    go_to(&mut h, 70);
    h.frames(4, vec![]);
    let current = h.app.current_entry().expect("an entry is current");
    assert!(current >= 69, "{current}");
    assert!(row_entries(&h).contains(&current), "{:?}", row_entries(&h));
    assert!(!marked_rows(&h).is_empty());
}

#[test]
fn folding_does_not_scroll() {
    let headings = (0..100)
        .map(|i| match i {
            60 => branch(
                heading("Heading 60", 60),
                true,
                vec![heading_at("60.1", 60, 300.0), heading_at("60.2", 60, 500.0)],
            ),
            i => heading(&format!("Heading {i}"), i),
        })
        .collect();
    let engine = TextEngine::new(&[&["x"] as &[&str]; 100]).with_outline(headings);
    let mut h = outline_ready(&engine);
    go_to(&mut h, 62);
    h.frames(4, vec![]);
    // The reader scrolls the outline until the current entry is just
    // out of sight below, the branch still in view.
    let rows = outline_rows(&h);
    let height = rows[1].row.min.y - rows[0].row.min.y;
    let current = h.app.current_entry().unwrap();
    h.frames(1, vec![Event::PointerMoved(rows[5].row.center())]);
    for _ in 0..40 {
        if !row_entries(&h).contains(&current) {
            break;
        }
        h.frames(
            1,
            vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, height),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            }],
        );
        h.frames(30, vec![]);
    }
    assert!(!row_entries(&h).contains(&current));
    assert!(row_of(&h, "Heading 60").chevron.is_some());
    let offset = h.app.sidebar_view.outline_offset();
    assert!(offset > 100.0, "{offset}");
    let chevron = row_of(&h, "Heading 60").chevron.unwrap();
    h.click(chevron.center());
    h.frames(4, vec![]);
    assert!(!row_titles(&h).contains(&"60.1".to_owned()));
    assert_eq!(h.app.sidebar_view.outline_offset(), offset);
}

#[test]
fn reader_scrolling_stands_until_the_entry_changes() {
    let mut h = outline_ready(&long_outline(100));
    let at = outline_rows(&h)[0].row.center() + vec2(0.0, 300.0);
    h.drag(at, vec2(0.0, -300.0));
    h.frames(120, vec![]);
    let offset = h.app.sidebar_view.outline_offset();
    assert!(offset > 100.0, "{offset}");
    h.frames(30, vec![]);
    assert_eq!(h.app.sidebar_view.outline_offset(), offset);
    // The entry (the first) is out of sight and stays so.
    assert!(!row_entries(&h).contains(&0));
    go_to(&mut h, 90);
    h.frames(4, vec![]);
    let current = h.app.current_entry().unwrap();
    assert!(row_entries(&h).contains(&current), "{current}");
}

#[test]
fn clicked_entry_stays_marked_near_the_end() {
    let engine = TextEngine::new(&[&["x"] as &[&str]; 10]).with_outline(vec![
        heading("Intro", 0),
        heading("Last", 9),
        heading_at("Back", 9, 700.0),
    ]);
    let mut h = outline_ready(&engine);
    click_row(&mut h, "Back");
    h.frames(3, vec![]);
    // The jump stops short of the target at the end of the document.
    assert_eq!(marked_rows(&h), ["Back"]);
}

#[test]
fn clicked_entry_mark_ends_when_the_reader_moves() {
    let mut h = outline_ready(&outline_engine());
    click_row(&mut h, "Chapter 1");
    assert_eq!(marked_rows(&h), ["Chapter 1"]);
    assert_eq!(h.app.clicked_entry, Some(2));
    go_to(&mut h, 6);
    h.frames(2, vec![]);
    assert_eq!(h.app.clicked_entry, None);
    assert_eq!(marked_rows(&h), ["Chapter 2"]);
    // Another way of choosing a page ends it too. A pause first: two
    // clicks on a row in quick succession are a double click.
    h.frames(30, vec![]);
    click_row(&mut h, "Chapter 1");
    assert_eq!(marked_rows(&h), ["Chapter 1"]);
    h.press(egui::Key::Home, Modifiers::NONE);
    h.frames(2, vec![]);
    assert_eq!(h.app.clicked_entry, None);
    assert_eq!(marked_rows(&h), ["Preface"]);
}

#[test]
fn dual_mode_marks_a_right_hand_chapter() {
    let headings = (0..10)
        .map(|i| heading(&format!("P{}", i + 1), i))
        .collect();
    let engine = TextEngine::new(&[&["x"] as &[&str]; 10]).with_outline(headings);
    let mut h = outline_ready(&engine);
    h.press(egui::Key::D, Modifiers::NONE);
    assert!(h.app.view.dual());
    let mut right_hand = 0;
    for spread in 0..h.app.view.layout().spread_count() {
        let pages = h.app.view.layout().spread_pages(spread);
        if pages.len() != 2 {
            continue;
        }
        h.app.view.go_to_page(pages.start);
        h.frames(4, vec![]);
        let point = h.app.view.reading_point(None).unwrap();
        right_hand += usize::from(point.page == pages.end - 1);
        assert_eq!(
            marked_rows(&h),
            [format!("P{}", point.page + 1)],
            "spread {pages:?}"
        );
    }
    assert!(right_hand > 0, "no spread read on its right-hand page");
}

#[test]
fn empty_state_after_the_reply_not_before() {
    let engine = TextEngine::new(&[&["x"] as &[&str]; 3]).gated_links();
    let mut h = outline_harness(&engine);
    h.frames(4, vec![]);
    assert!(h.app.links.outline.is_none());
    assert!(!shows_no_outline(&h), "{:?}", h.texts());
    engine.open_link_gate();
    h.until(shows_no_outline);
    assert!(shows_no_outline(&h), "{:?}", h.texts());
}

/// The empty-state text wraps in a narrow sidebar rather than widening it.
#[test]
fn empty_outline_text_keeps_a_narrow_sidebar_narrow() {
    let bare = TextEngine::new(&[&["x"] as &[&str]; 3]);
    let mut h = outline_harness_at(&bare, Some(noido_core::SIDEBAR_MIN_WIDTH));
    h.until(shows_no_outline);
    h.frames(3, vec![]);
    assert!(shows_no_outline(&h), "{:?}", h.texts());
    assert_eq!(h.app.sidebar.width, 160.0);
}

#[test]
fn no_search_text_keeps_a_narrow_sidebar_narrow() {
    let mut h = Harness::build_with(Arc::new(BlankEngine), |mut app| {
        app.sidebar.open = true;
        app.sidebar.choose(SidebarTab::Results);
        app.sidebar.width = noido_core::SIDEBAR_MIN_WIDTH;
        app
    });
    h.frames(3, vec![]);
    assert!(h.texts().iter().any(|t| t == "No search"));
    assert_eq!(h.app.sidebar.width, 160.0);
}

#[test]
fn saved_outline_tab_with_no_outline_shows_the_empty_state() {
    let mut h = outline_ready(&outline_engine());
    assert_eq!(h.app.sidebar.last, SidebarTab::Outline);
    let bare = TextEngine::new(&[&["x"] as &[&str]; 10]).gated_links();
    h.reload(Arc::new(bare.clone()), recompiled_key());
    h.frames(2, vec![]);
    // The old tree stands until the reply.
    assert!(row_titles(&h).contains(&"Preface".to_owned()));
    bare.open_link_gate();
    h.until(shows_no_outline);
    assert!(shows_no_outline(&h), "{:?}", h.texts());
    assert!(outline_rows(&h).is_empty());
    assert_eq!(h.app.sidebar.tab, SidebarTab::Outline);
}

#[test]
fn reload_same_outline_keeps_folding() {
    let mut h = outline_ready(&outline_engine());
    click_row(&mut h, "Part One");
    let folded = row_titles(&h);
    assert!(!folded.contains(&"Chapter 2".to_owned()));
    let same = outline_engine().gated_links();
    h.reload(Arc::new(same.clone()), recompiled_key());
    same.open_link_gate();
    h.until(|h| h.app.links.outline_replies() > 0);
    h.frames(3, vec![]);
    assert_eq!(row_titles(&h), folded);
}

/// The outline's rows and page numbers end left of the scroll bar when
/// the list overflows, solid or floating; a list that fits gets the
/// whole width.
#[test]
fn outline_rows_leave_the_scroll_bar_clear() {
    for (solid, bar) in [(false, 12.0), (true, 17.0)] {
        let make = |engine: &TextEngine| {
            let mut h = outline_harness(engine);
            if solid {
                h = h.solid_bars();
            }
            h.until(|h| h.app.links.outline.is_some());
            h.frames(4, vec![]);
            h
        };
        let h = make(&long_outline(200));
        // Inside the panel's 1-point border on its right.
        let bar_left = h.app.sidebar.width - 1.0 - bar;
        let rows = outline_rows(&h);
        assert!(rows.len() > 5, "{}", rows.len());
        for row in &rows {
            assert!(
                row.row.max.x <= bar_left + 0.5,
                "solid {solid}: row {} ends at {}, the bar starts at {bar_left}",
                row.title,
                row.row.max.x
            );
            let number = text_in_row(&h, &row.number, row.row)
                .unwrap_or_else(|| panic!("no number {:?}", row.number));
            assert!(number.max.x <= bar_left + 0.5, "solid {solid}: {number:?}");
        }
        let short = make(&long_outline(3));
        let rows = outline_rows(&short);
        assert_eq!(rows.len(), 3);
        for row in &rows {
            assert!(
                row.row.max.x >= short.app.sidebar.width - 1.0 - 0.5,
                "solid {solid}: a list that fits ends at {}",
                row.row.max.x
            );
        }
    }
}

/// Folding starts over with a changed tree, so rows move under an
/// entry index that stays: the sidebar follows the mark again.
#[test]
fn reload_changed_outline_follows_the_mark_again() {
    let tree = |changed: &str| {
        let kids = (0..200)
            .map(|i| {
                let title = if i == 50 {
                    changed.to_owned()
                } else {
                    format!("Kid {i}")
                };
                heading(&title, 1)
            })
            .collect();
        TextEngine::new(&[&["x"] as &[&str]; 10]).with_outline(vec![
            branch(untargeted("Big"), true, kids),
            heading("After", 5),
        ])
    };
    let mut h = outline_ready(&tree("Kid 50"));
    h.click(row_of(&h, "Big").chevron.unwrap().center());
    h.frames(2, vec![]);
    go_to(&mut h, 5);
    h.frames(3, vec![]);
    assert_eq!(marked_rows(&h), ["After"]);
    let changed = tree("Kid fifty").gated_links();
    h.reload(Arc::new(changed.clone()), recompiled_key());
    changed.open_link_gate();
    h.until(|h| h.app.links.outline_replies() > 0);
    h.frames(4, vec![]);
    assert!(
        h.app.sidebar_view.outline_offset() > 0.0,
        "scrolled to the mark"
    );
    assert_eq!(marked_rows(&h), ["After"], "{:?}", row_titles(&h));
}

#[test]
fn reload_shorter_outline_drops_stale_mark() {
    let mut h = outline_ready(&outline_engine());
    let short = TextEngine::new(&[&["x"] as &[&str]; 3])
        .with_outline(vec![heading("A", 0), heading("B", 1)])
        .gated_links();
    h.reload(Arc::new(short.clone()), recompiled_key());
    h.frames(2, vec![]);
    // The old tree is still shown, and the reader clicks in it.
    click_row(&mut h, "Chapter 2");
    assert_eq!(h.app.clicked_entry, Some(4));
    short.open_link_gate();
    h.until(|h| h.app.links.outline_replies() > 0);
    h.frames(3, vec![]);
    assert_eq!(row_titles(&h), ["A", "B"]);
    assert_eq!(h.app.clicked_entry, None);
    assert!(h.app.chosen <= Some(2), "{:?}", h.app.chosen);
    assert!(h.app.current_entry().is_none_or(|entry| entry < 2));
    assert!(marked_rows(&h).len() <= 1);
}

#[test]
fn target_past_the_end_goes_to_the_last_page() {
    let mut labels = [None; 10];
    labels[9] = Some("end");
    let engine = TextEngine::new(&[&["x"] as &[&str]; 10])
        .with_labels(&labels)
        .with_outline(vec![heading("Intro", 0), heading("Beyond", 99)]);
    let mut h = outline_ready(&engine);
    assert_eq!(row_of(&h, "Beyond").number, "end");
    click_row(&mut h, "Beyond");
    assert_eq!(h.app.chosen, Some(9));
    assert_eq!(h.centre().page, 9);
    assert_eq!(marked_rows(&h), ["Beyond"]);
}

#[test]
fn narrow_sidebar_keeps_chevron_and_number() {
    const LONG: &str = "with a title far too long to fit into any outline row";
    let mut node = heading(&format!("Depth 64 {LONG}"), 9);
    for depth in (0..64).rev() {
        node = branch(
            heading(&format!("Depth {depth} {LONG}"), 9),
            true,
            vec![node],
        );
    }
    let mut labels = [None; 10];
    labels[9] = Some("A label far too long for a row");
    let engine = TextEngine::new(&[&["x"] as &[&str]; 10])
        .with_labels(&labels)
        .with_outline(vec![node]);
    let mut h = outline_harness_at(&engine, Some(noido_core::SIDEBAR_MIN_WIDTH));
    h.size = vec2(900.0, 2400.0);
    h.until(|h| h.app.links.outline.is_some() && numbers_known(h));
    h.frames(4, vec![]);
    let rows = outline_rows(&h);
    assert!(rows.len() > 60, "{}", rows.len());
    assert_eq!(h.app.sidebar.width, 160.0);
    assert!(rows[0].row.width() <= 160.0, "{:?}", rows[0].row);
    assert!(rows.last().unwrap().row.width() <= 160.0);
    for row in &rows {
        let inside = |rect: Rect| row.row.contains_rect(rect.expand(-0.01));
        let number = text_in_row(&h, &row.number, row.row)
            .unwrap_or_else(|| panic!("no number {:?}", row.number));
        assert!(inside(number), "{number:?} in {:?}", row.row);
        assert!(number.width() <= row.row.width() / 3.0 + 1.0, "{number:?}");
        let title = text_in_row(&h, &row.title, row.row)
            .unwrap_or_else(|| panic!("no title {:?}", row.title));
        assert!(inside(title), "{title:?} in {:?}", row.row);
        assert!(title.max.x <= number.min.x + 0.5, "{title:?} {number:?}");
        if let Some(chevron) = row.chevron {
            assert!(inside(chevron), "{chevron:?} in {:?}", row.row);
            assert!(chevron.max.x <= title.min.x + 0.5, "{chevron:?} {title:?}");
        }
    }
    let deepest = rows.last().unwrap();
    assert!(deepest.title.starts_with("Depth 64"), "{}", deepest.title);
}

#[test]
fn hundred_thousand_rows_draw_only_the_visible() {
    let headings = (0..100_000)
        .map(|i| heading(&format!("Heading {i}"), i % 10))
        .collect();
    let engine = TextEngine::new(&[&["x"] as &[&str]; 10]).with_outline(headings);
    let h = outline_ready(&engine);
    let drawn = outline_rows(&h).len();
    assert!(drawn > 0 && drawn < 100, "{drawn}");
    assert_eq!(h.app.links.outline.as_ref().unwrap().rows().len(), 100_000);
}
