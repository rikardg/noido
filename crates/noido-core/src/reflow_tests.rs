//! The view across a reflow, on a fake reflowable document.

use noido_engine::{Destination, Location, LocationMap, Run, Size};

use crate::{
    Action, Defaults, DocPoint, Place, StartZoom, Stop, View, ViewAnchor, ViewState, ZoomMode,
};

const MARGIN_Y: f32 = 36.0;
const LINE: f32 = 20.0;
const TEXT: usize = 20_000;

/// `chars` characters of part 0 set on pages of `page` size, `per_line`
/// characters a line, lines `line` high between top and bottom margins of
/// 36: what a reflowable engine hands over.
fn flow(chars: usize, page: Size, line: f32, per_line: usize) -> (Vec<Size>, LocationMap) {
    let per_page = ((page.height - 2.0 * MARGIN_Y) / line).floor() as usize;
    let lines: Vec<Run> = (0..chars.div_ceil(per_line))
        .map(|i| Run {
            start: at(i * per_line),
            chars: per_line.min(chars - i * per_line),
            drawn: per_line.min(chars - i * per_line),
            top: MARGIN_Y + (i % per_page) as f32 * line,
            bottom: MARGIN_Y + (i % per_page + 1) as f32 * line,
        })
        .collect();
    let pages: Vec<Vec<Run>> = lines.chunks(per_page).map(<[Run]>::to_vec).collect();
    (vec![page; pages.len()], LocationMap::from_lines(pages))
}

fn at(char: usize) -> Location {
    Location { part: 0, char }
}

/// 26 lines of 50 a page: 1300 characters, 16 pages.
fn wide() -> (Vec<Size>, LocationMap) {
    flow(
        TEXT,
        Size {
            width: 400.0,
            height: 600.0,
        },
        LINE,
        50,
    )
}

/// 26 lines of 37 a page: 962 characters, 21 pages.
fn narrow() -> (Vec<Size>, LocationMap) {
    flow(
        TEXT,
        Size {
            width: 300.0,
            height: 600.0,
        },
        LINE,
        37,
    )
}

fn view_with(sizes: Vec<Size>, defaults: Defaults) -> View {
    let mut view = View::with_defaults(sizes, &defaults);
    view.set_viewport_size(800.0, 600.0);
    view
}

fn view(sizes: Vec<Size>) -> View {
    view_with(sizes, Defaults::default())
}

/// Scrolls so `y` on `page` is `h` below the viewport's top.
fn scroll_to(view: &mut View, page: usize, y: f32, h: f32) {
    let (_, cy) = view
        .layout()
        .content_point(DocPoint { page, x: 0.0, y })
        .unwrap();
    view.scrolled_to(view.offset().0, cy - h);
}

/// How far below the viewport's top the line holding `at` is.
fn height_of(view: &View, map: &LocationMap, at: Location) -> f32 {
    let (page, run) = map.line(at).unwrap();
    let (_, y) = view
        .layout()
        .content_point(DocPoint {
            page,
            x: 0.0,
            y: run.top,
        })
        .unwrap();
    y - view.offset().1
}

/// The line `at` is on in `map`: its start.
fn line_start(map: &LocationMap, at: Location) -> Location {
    map.line(at).unwrap().1.start
}

#[test]
fn the_fake_keeps_locations_across_a_page_size_change() {
    let ((wide_sizes, wide), (narrow_sizes, narrow)) = (wide(), narrow());
    assert_eq!((wide_sizes.len(), narrow_sizes.len()), (16, 21));
    for char in (0..=TEXT).step_by(97).chain([TEXT]) {
        assert!(wide.page_char(at(char)).is_some(), "{char}");
        assert!(narrow.page_char(at(char)).is_some(), "{char}");
    }
}

#[test]
fn first_in_view_is_the_first_line_below_the_viewport_top() {
    let (sizes, map) = wide();
    let mut v = view(sizes);
    let scale = v.scale();
    // Line 3 of page 2 (36 + 40 .. 36 + 60) cut 5 points down.
    scroll_to(&mut v, 2, MARGIN_Y + 2.0 * LINE + 5.0, 0.0);
    let (first, h) = v.first_in_view(&map).unwrap();
    assert_eq!(first, at(2 * 1300 + 2 * 50));
    assert!((h + 5.0 * scale).abs() < 0.5, "{h}");
    // At line 3's bottom: line 4.
    scroll_to(&mut v, 2, MARGIN_Y + 3.0 * LINE, 0.0);
    assert_eq!(v.first_in_view(&map).unwrap().0, at(2 * 1300 + 3 * 50));
}

#[test]
fn reflow_keeps_the_line_at_its_height() {
    let ((wide_sizes, wide), (narrow_sizes, narrow)) = (wide(), narrow());
    let mut v = view(wide_sizes);
    scroll_to(&mut v, 7, MARGIN_Y + 10.0 * LINE, 100.0);
    let (first, h) = v.first_in_view(&wide).unwrap();
    v.reflow(narrow_sizes, &wide, &narrow);
    assert_eq!(v.layout().page_count(), 21);
    let (now, h_now) = v.first_in_view(&narrow).unwrap();
    assert_eq!(now, line_start(&narrow, first));
    assert!((h_now - h).abs() < 0.5, "{h} → {h_now}");
}

#[test]
fn reflow_to_fewer_pages_does_not_panic() {
    let ((wide_sizes, wide), (narrow_sizes, narrow)) = (wide(), narrow());
    let mut v = view(narrow_sizes);
    scroll_to(&mut v, 19, MARGIN_Y, 50.0);
    let (first, h) = v.first_in_view(&narrow).unwrap();
    assert!((h - 50.0).abs() < 0.5, "{h}");
    v.reflow(wide_sizes, &narrow, &wide);
    assert_eq!(v.layout().page_count(), 16);
    // Its line is 50 down; the line before it now shows above.
    let h_now = height_of(&v, &wide, first);
    assert!((h_now - 50.0).abs() < 0.5, "{h_now}");
}

#[test]
fn reflow_at_the_end_of_the_text_keeps_it_in_view() {
    let ((wide_sizes, wide), (narrow_sizes, narrow)) = (wide(), narrow());
    let mut v = view(wide_sizes);
    v.scrolled_to(0.0, f32::MAX);
    assert_eq!(v.first_in_view(&wide), None, "only the page's foot shows");
    let first = v.here(&wide).unwrap();
    assert_eq!(first, Place::Text(at(TEXT - 50)));
    v.reflow(narrow_sizes, &wide, &narrow);
    let h = height_of(&v, &narrow, at(TEXT - 50));
    assert!((0.0..600.0).contains(&h), "{h}");
}

#[test]
fn reflow_in_fit_page_shows_the_page_holding_it() {
    let ((wide_sizes, wide), (narrow_sizes, narrow)) = (wide(), narrow());
    let defaults = Defaults {
        zoom: StartZoom::FitPage,
        continuous: false,
        ..Defaults::default()
    };
    let mut v = view_with(wide_sizes, defaults);
    v.go_to_page(5);
    assert_eq!(v.first_in_view(&wide).unwrap().0, at(5 * 1300));
    v.reflow(narrow_sizes, &wide, &narrow);
    // Character 6500 is on page 6 of 962 characters a page.
    assert_eq!(v.current_spread(), Some(6));
    let (now, _) = v.first_in_view(&narrow).unwrap();
    assert_eq!(narrow.page_char(now).unwrap().0, 6);
}

#[test]
fn reflow_in_dual_reads_left_before_right() {
    let ((wide_sizes, wide), (narrow_sizes, narrow)) = (wide(), narrow());
    let defaults = Defaults {
        dual: true,
        ..Defaults::default()
    };
    let mut v = view_with(wide_sizes, defaults);
    let spread = v.layout().spread_pages(v.layout().spread_of(4));
    scroll_to(&mut v, spread.start, MARGIN_Y + 4.0 * LINE, 30.0);
    let (first, h) = v.first_in_view(&wide).unwrap();
    assert_eq!(wide.page_char(first).unwrap().0, spread.start);
    v.reflow(narrow_sizes, &wide, &narrow);
    // Its line is at the same height, on whichever page of the spread.
    let h_now = height_of(&v, &narrow, first);
    assert!((h_now - h).abs() < 0.5, "{h} → {h_now}");
}

/// The page of a computer screen: 45 lines of 83, 3735 characters, 6 pages.
fn large() -> (Vec<Size>, LocationMap) {
    flow(
        TEXT,
        Size {
            width: 600.0,
            height: 972.0,
        },
        LINE,
        83,
    )
}

/// Views of [`narrow`], paged with a page in the window and continuous.
fn paged_and_continuous() -> [View; 2] {
    [false, true].map(|continuous| {
        let defaults = Defaults {
            zoom: StartZoom::FitPage,
            continuous,
            ..Defaults::default()
        };
        view_with(narrow().0, defaults)
    })
}

#[test]
fn there_and_back_ends_where_it_began() {
    let ((narrow_sizes, narrow), (large_sizes, large)) = (narrow(), large());
    for mut v in paged_and_continuous() {
        v.go_to_page(10);
        let first = v.first_in_view(&narrow).unwrap();
        for _ in 0..10 {
            v.reflow(large_sizes.clone(), &narrow, &large);
            let shown = height_of(&v, &large, first.0);
            assert!((0.0..600.0).contains(&shown), "{shown}");
            v.reflow(narrow_sizes.clone(), &large, &narrow);
            let now = v.first_in_view(&narrow).unwrap();
            assert_eq!(now.0, first.0, "continuous: {}", v.continuous());
            assert!((now.1 - first.1).abs() < 1.0, "{now:?} is not {first:?}");
        }
    }
}

#[test]
fn moving_between_two_layouts_moves_the_held_place() {
    let ((narrow_sizes, narrow), (large_sizes, large)) = (narrow(), large());
    for mut v in paged_and_continuous() {
        v.go_to_page(10);
        v.reflow(large_sizes.clone(), &narrow, &large);
        v.go_to_page(4);
        let first = v.first_in_view(&large).unwrap().0;
        assert_eq!(first, at(4 * 3735));
        v.reflow(narrow_sizes.clone(), &large, &narrow);
        let shown = height_of(&v, &narrow, first);
        assert!((0.0..600.0).contains(&shown), "{shown}");
        let now = v.first_in_view(&narrow).unwrap().0;
        assert_eq!(
            narrow.page_char(now).unwrap().0,
            narrow.page_char(first).unwrap().0
        );
    }
}

#[test]
fn a_place_held_without_a_viewport_is_kept() {
    let ((narrow_sizes, narrow), (large_sizes, large)) = (narrow(), large());
    let mut v = View::new(narrow_sizes.clone());
    // In the middle of a line of the other layout.
    let place = at(10 * 962 + 5 * 37);
    v.go_to_place(&Place::Text(place), &narrow);
    for _ in 0..3 {
        v.reflow(large_sizes.clone(), &narrow, &large);
        v.reflow(narrow_sizes.clone(), &large, &narrow);
    }
    v.set_viewport_size(800.0, 600.0);
    assert_eq!(v.first_in_view(&narrow).unwrap().0, place);
}

#[test]
fn reflow_without_a_viewport_waits_for_one() {
    let ((wide_sizes, wide), (narrow_sizes, narrow)) = (wide(), narrow());
    let mut v = View::new(wide_sizes);
    v.restore_place(&DocPoint {
        page: 5,
        x: 0.0,
        y: MARGIN_Y,
    });
    assert_eq!(v.first_in_view(&wide), None);
    v.reflow(narrow_sizes, &wide, &narrow);
    v.set_viewport_size(800.0, 600.0);
    let (now, h) = v.first_in_view(&narrow).unwrap();
    assert_eq!(now, line_start(&narrow, at(5 * 1300)));
    assert!(h.abs() < 0.5, "{h}");
}

#[test]
fn here_on_an_identity_map_is_the_centre_point() {
    let mut v = view(vec![
        Size {
            width: 612.0,
            height: 792.0
        };
        4
    ]);
    v.go_to_page(2);
    let identity = LocationMap::identity();
    assert_eq!(v.here(&identity), Some(Place::Point(v.place().unwrap())));
    assert_eq!(v.first_in_view(&identity), None);
}

#[test]
fn here_in_text_is_the_first_character_in_view() {
    let (sizes, map) = wide();
    let mut v = view(sizes);
    scroll_to(&mut v, 3, MARGIN_Y + 5.0 * LINE, 0.0);
    assert_eq!(v.here(&map), Some(Place::Text(at(3 * 1300 + 5 * 50))));
}

#[test]
fn going_to_text_puts_its_line_at_the_top() {
    let (sizes, map) = wide();
    let mut v = view(sizes);
    v.go_to_place(&Place::Text(at(4 * 1300 + 7 * 50 + 3)), &map);
    let (now, h) = v.first_in_view(&map).unwrap();
    assert_eq!(now, at(4 * 1300 + 7 * 50));
    assert!(h.abs() < 0.5, "{h}");
}

/// Three pages of a picture each, then a page of text, all at character 0.
fn pictures() -> (Vec<Size>, LocationMap) {
    let page = Size {
        width: 400.0,
        height: 600.0,
    };
    let run = |chars| Run {
        start: at(0),
        chars,
        drawn: chars,
        top: MARGIN_Y,
        bottom: page.height - MARGIN_Y,
    };
    let pages = [0, 0, 0, 50].map(|chars| vec![run(chars)]);
    (vec![page; 4], LocationMap::from_lines(pages.to_vec()))
}

#[test]
fn a_jump_between_pictures_at_one_character_moves() {
    let (sizes, map) = pictures();
    for continuous in [true, false] {
        let defaults = Defaults {
            continuous,
            ..Defaults::default()
        };
        let mut v = view_with(sizes.clone(), defaults);
        assert!(v.moves(|v| v.go_to_page(1)));
        let (stop, offset, spread) = (v.stop(&map).unwrap(), v.offset(), v.current_spread());
        assert!(v.moves(|v| v.go_to_page(2)));
        assert_eq!(v.here(&map), Some(stop.place), "one character");
        assert!(!v.moves(|v| v.go_to_page(2)));
        assert!(v.moves(|v| v.go_to_stop(&stop, &map)));
        assert!((v.offset().1 - offset.1).abs() < 0.5);
        assert_eq!(v.current_spread(), spread);
    }
}

#[test]
fn a_grid_step_of_the_frontend_is_no_move() {
    let mut v = view(wide().0);
    v.apply(Action::LastPage);
    let (x, y) = v.offset();
    v.scrolled_to(x, y - 1.0 / 32.0);
    assert!(!v.moves(|v| v.apply(Action::LastPage)));
    v.scrolled_to(x, y - 1.0);
    assert!(v.moves(|v| v.apply(Action::LastPage)));
}

#[test]
fn a_refit_at_the_same_offset_moves() {
    let page = |width| Size {
        width,
        height: 250.0,
    };
    let map = LocationMap::identity();
    let mut v = view(vec![page(400.0), page(800.0)]);
    v.apply(Action::FitPage);
    v.scrolled_to(0.0, 0.0);
    assert_eq!(v.centre_page(), Some(0));
    let scale = v.scale();
    // Fitted to the narrow page; going to the wide one fits that, and both
    // pages then have room in the view.
    let there = Place::Point(DocPoint {
        page: 1,
        x: 400.0,
        y: 100.0,
    });
    assert!(v.moves(|v| v.go_to_stop(&there.into(), &map)));
    assert_eq!(v.offset(), (0.0, 0.0));
    assert_ne!(v.scale(), scale);
}

/// Pages as high as `heights`, at 100% in one column, or in two with page 1
/// on the left. The short ones are wide, so the centre is on them.
fn column(heights: &[f32], dual: bool) -> View {
    let sizes = heights.iter().map(|&height| Size {
        width: if height < 1000.0 { 500.0 } else { 200.0 },
        height,
    });
    let mut v = view(sizes.collect());
    v.restore(&ViewState {
        zoom: ZoomMode::Custom,
        scale: 1.0,
        continuous: true,
        dual,
        odd_left: true,
        gapless: false,
        centre: DocPoint {
            page: 0,
            x: 0.0,
            y: 0.0,
        },
    });
    v
}

/// Scrolls `v` until its centre is `y` down `page`, or past its end beside a
/// higher one, and returns the stop there.
fn stop_at(v: &mut View, page: usize, y: f32) -> Stop {
    let rect = v.layout().page_rect(page).unwrap();
    let height = v.viewport_size().1;
    v.scrolled_to(0.0, rect.y + y - height / 2.0);
    let place = v.place().unwrap();
    assert_eq!(place.page, page);
    assert!((place.y - y).abs() < 0.5, "at {place:?}");
    v.stop(&LocationMap::identity()).unwrap()
}

/// Goes to `stop`, which must be where going to its saved place is.
fn goes_to_the_place(v: &mut View, stop: &Stop) {
    let map = LocationMap::identity();
    v.go_to_place(&stop.place, &map);
    let place = v.offset();
    v.go_to_stop(stop, &map);
    assert_eq!(v.offset(), place, "not where the place is");
    let page = stop.place.page(&map).unwrap();
    let (top, bottom) = (v.offset().1, v.offset().1 + v.viewport_size().1);
    let rect = v.layout().page_rect(page).unwrap();
    assert!(rect.y < bottom && rect.y + rect.height > top, "out of view");
}

#[test]
fn back_after_the_pages_got_shorter_is_on_the_same_page() {
    let stop = stop_at(&mut column(&[400.0; 12], false), 4, 201.0);
    let mut v = column(&[150.0; 12], false);
    goes_to_the_place(&mut v, &stop);
    assert_eq!(v.centre_page(), Some(4));
}

#[test]
fn back_beside_a_short_page_after_leaving_two_columns_is_on_the_same_page() {
    let heights = [1000.0, 300.0, 1000.0, 1000.0];
    let mut v = column(&heights, true);
    let stop = stop_at(&mut v, 1, 404.0);
    v.apply(Action::ToggleDual);
    goes_to_the_place(&mut v, &stop);
    assert_eq!(v.centre_page(), Some(1));
}

/// Beside a short page the reader sees the page next to it: with another
/// page there, the same height on the short page is a spot never read.
#[test]
fn back_beside_a_short_page_with_a_new_neighbour_goes_to_the_page() {
    let heights = [3000.0, 300.0, 3000.0, 3000.0, 3000.0];
    let mut v = column(&heights, true);
    let stop = stop_at(&mut v, 1, 1200.0);
    let offset = v.offset();
    v.apply(Action::ToggleOddLeft);
    goes_to_the_place(&mut v, &stop);
    // Paired as they were, the pages lie as they did: exact again.
    v.apply(Action::ToggleOddLeft);
    v.go_to_stop(&stop, &LocationMap::identity());
    assert_eq!(v.offset(), offset);
}

#[test]
fn back_beside_a_page_that_changed_size_goes_to_the_short_page() {
    let mut v = column(&[3000.0, 300.0, 3000.0, 3000.0], true);
    let stop = stop_at(&mut v, 1, 700.0);
    let shorter = Size {
        width: 200.0,
        height: 2400.0,
    };
    v.set_page_size(0, shorter, |p| p);
    goes_to_the_place(&mut v, &stop);
}

/// Pages elsewhere may change: the stop's own row is what it lies in.
#[test]
fn back_beside_a_short_page_is_exact_when_other_pages_changed() {
    let mut v = column(&[1000.0, 300.0, 1000.0, 1000.0], true);
    let stop = stop_at(&mut v, 1, 404.0);
    let offset = v.offset();
    let taller = Size {
        width: 200.0,
        height: 1200.0,
    };
    v.set_page_size(3, taller, |p| p);
    v.go_to_page(3);
    v.go_to_stop(&stop, &LocationMap::identity());
    assert_eq!(v.offset(), offset);
}

#[test]
fn without_a_viewport_a_waiting_place_is_the_move() {
    let point = |page| {
        Place::Point(DocPoint {
            page,
            x: 0.0,
            y: 0.0,
        })
    };
    let map = LocationMap::identity();
    let mut v = View::new(wide().0);
    assert!(v.moves(|v| v.go_to_place(&point(3), &map)));
    assert!(!v.moves(|v| v.go_to_place(&point(3), &map)));
}

#[test]
fn here_on_a_page_without_text_is_its_point() {
    // A cover: a page with no text before the text.
    let (mut sizes, map) = wide();
    sizes.insert(0, sizes[0]);
    let mut pages: Vec<Vec<Run>> = vec![vec![]];
    pages.extend((0..sizes.len() - 1).map(|page| {
        (0..26)
            .filter_map(|line| {
                let start = at(page * 1300 + line * 50);
                map.line(start)
                    .map(|(_, run)| run)
                    .filter(|run| run.start == start)
            })
            .collect()
    }));
    let map = LocationMap::from_lines(pages);
    let v = view(sizes);
    assert_eq!(v.first_in_view(&map), None);
    assert_eq!(v.here(&map), Some(Place::Point(v.place().unwrap())));
}

#[test]
fn reflow_at_the_top_stays_at_the_top() {
    // Narrow pages fill the width at a larger scale: on wider ones the
    // first line sits higher than before, so its old height can't be kept.
    let ((wide_sizes, wide), (narrow_sizes, narrow)) = (wide(), narrow());
    let mut v = view(narrow_sizes);
    let (first, h) = v.first_in_view(&narrow).unwrap();
    assert_eq!(first, at(0));
    v.reflow(wide_sizes, &narrow, &wide);
    assert_eq!(v.offset().1, 0.0, "the page's head stays in view");
    let h_now = height_of(&v, &wide, first);
    assert!(h_now < h && h_now > 0.0, "{h} → {h_now}");
}

/// A saved view of `view` centred on `page`, `y`, with an anchor at
/// character 9000 laid out as "a".
fn saved_at(view: &View, page: usize, y: f32) -> (ViewState, ViewAnchor) {
    let mut state = view.state().unwrap();
    state.centre = DocPoint { page, x: 0.0, y };
    let anchor = ViewAnchor {
        at: at(9000),
        layout: Some("a".into()),
    };
    (state, anchor)
}

#[test]
fn restore_uses_the_point_when_the_layout_matches() {
    let (sizes, map) = wide();
    let mut v = view(sizes);
    let (state, anchor) = saved_at(&v, 3, 300.0);
    v.restore_in(&state, Some(&anchor), Some("a"), &map);
    assert_eq!(v.place().unwrap().page, 3);
}

#[test]
fn restore_uses_the_anchor_when_the_layout_differs() {
    let (sizes, map) = wide();
    let mut v = view(sizes);
    let (state, anchor) = saved_at(&v, 3, 300.0);
    v.restore_in(&state, Some(&anchor), Some("b"), &map);
    let (now, h) = v.first_in_view(&map).unwrap();
    assert_eq!(now, at(9000));
    assert!(h.abs() < 0.5, "{h}");
}

#[test]
fn restore_uses_the_anchor_when_the_page_is_gone() {
    let (sizes, map) = wide();
    let mut v = view(sizes);
    let (state, anchor) = saved_at(&v, 40, 300.0);
    v.restore_in(&state, Some(&anchor), Some("a"), &map);
    assert_eq!(v.first_in_view(&map).unwrap().0, at(9000));
}

#[test]
fn a_restored_place_waiting_for_a_viewport_is_saved_as_it_was() {
    let (sizes, map) = wide();
    for layout in ["a", "b"] {
        let mut v = View::new(sizes.clone());
        let (state, anchor) = saved_at(&v, 3, 300.0);
        v.restore_in(&state, Some(&anchor), Some(layout), &map);
        assert_eq!(v.state().unwrap().centre, state.centre, "in {layout}");
        assert_eq!(v.anchor(&map, Some(layout)), Some(anchor), "in {layout}");
        // Once placed, the view reports its own place again: the first
        // line in view, in the layout it is laid out in now.
        v.set_viewport_size(800.0, 600.0);
        let (first, _) = v.first_in_view(&map).unwrap();
        let now = v.anchor(&map, Some(layout)).unwrap();
        assert_eq!(now.at, first, "in {layout}");
        assert_eq!(now.layout.as_deref(), Some(layout));
    }
}

#[test]
fn a_restored_place_waits_to_be_restored_until_a_viewport() {
    let (sizes, map) = wide();
    let mut v = View::new(sizes.clone());
    let (state, anchor) = saved_at(&v, 3, 300.0);
    assert!(!v.waits_to_restore());
    v.restore(&state);
    assert!(!v.waits_to_restore(), "only a restore with its layout");
    v.restore_in(&state, Some(&anchor), Some("b"), &map);
    assert!(v.waits_to_restore());
    v.set_viewport_size(800.0, 600.0);
    assert!(!v.waits_to_restore());
}

#[test]
fn restore_without_an_anchor_is_the_point() {
    let mut v = view(vec![
        Size {
            width: 612.0,
            height: 792.0
        };
        8
    ]);
    let (state, _) = saved_at(&v, 5, 300.0);
    v.restore_in(&state, None, None, &LocationMap::identity());
    assert_eq!(v.place().unwrap().page, 5);
}

#[test]
fn the_anchor_is_the_first_character_in_view() {
    let (sizes, map) = wide();
    let mut v = view(sizes);
    scroll_to(&mut v, 3, MARGIN_Y + 5.0 * LINE, 0.0);
    assert_eq!(
        v.anchor(&map, Some("a")),
        Some(ViewAnchor {
            at: at(3 * 1300 + 5 * 50),
            layout: Some("a".into())
        })
    );
    assert_eq!(v.anchor(&LocationMap::identity(), None), None);
}

// Links to a place in text.

/// The arrangements a link can arrive in: one column and two, scrolling
/// and paged.
fn arrangements(sizes: &[Size]) -> Vec<View> {
    [(true, false), (true, true), (false, false), (false, true)]
        .into_iter()
        .map(|(continuous, dual)| {
            view_with(
                sizes.to_vec(),
                Defaults {
                    continuous,
                    dual,
                    ..Defaults::default()
                },
            )
        })
        .collect()
}

#[test]
fn a_link_to_a_page_s_first_character_shows_the_page() {
    let (sizes, map) = wide();
    for (mut v, mut by_page) in arrangements(&sizes).into_iter().zip(arrangements(&sizes)) {
        for page in [0, 5, 6, 15] {
            by_page.go_to_page(page);
            let start = map.page_start(page).unwrap();
            assert_eq!(v.go_to_text(page, start, &map), Some(page));
            assert_eq!(v.offset(), by_page.offset(), "page {page}");
            assert_eq!(v.current_spread(), by_page.current_spread());
        }
    }
}

/// The pictures on the first three pages share a character with the text on
/// the fourth.
#[test]
fn a_link_from_a_page_that_shares_its_character_shows_that_page() {
    let (sizes, map) = pictures();
    let mut v = view(sizes.clone());
    let mut by_page = view(sizes);
    for page in 0..map_pages(&map) {
        by_page.go_to_page(page);
        let start = map.page_start(page).unwrap();
        assert_eq!(v.go_to_text(page, start, &map), Some(page));
        assert_eq!(v.offset(), by_page.offset(), "page {page}");
    }
}

fn map_pages(map: &LocationMap) -> usize {
    (0..).take_while(|&p| map.page_start(p).is_some()).count()
}

#[test]
fn a_link_from_another_layout_shows_its_line_at_the_top() {
    let (_, from) = wide();
    let (sizes, map) = narrow();
    for mut v in arrangements(&sizes) {
        for page in [1, 7, 14] {
            let linked = from.page_start(page).unwrap();
            let on = map.page_char(linked).unwrap().0;
            assert_eq!(v.go_to_text(page, linked, &map), Some(on));
            let height = height_of(&v, &map, linked);
            assert!((0.0..600.0).contains(&height), "{height}");
            if v.continuous() {
                assert!(height < 1.0, "{height}");
            } else {
                assert_eq!(v.current_spread(), Some(v.layout().spread_of(on)));
            }
        }
    }
}

#[test]
fn a_link_to_text_that_is_not_there_goes_to_its_page() {
    let (sizes, map) = wide();
    let huge = usize::MAX;
    let nowhere = [
        at(TEXT + 1),
        at(huge),
        Location { part: 1, char: 0 },
        Location {
            part: huge,
            char: huge,
        },
    ];
    for linked in nowhere {
        for (page, shown) in [(3, 3), (99, 15), (huge, 15)] {
            let mut v = view(sizes.clone());
            let mut by_page = view(sizes.clone());
            by_page.go_to_page(shown);
            assert_eq!(v.go_to_text(page, linked, &map), Some(shown));
            assert_eq!(v.offset(), by_page.offset(), "{linked:?}");
        }
    }
    // Fixed pages have no such places.
    let mut v = view(sizes);
    assert_eq!(v.go_to_text(3, at(5), &LocationMap::identity()), Some(3));
    let mut none = view(Vec::new());
    assert_eq!(none.go_to_text(3, at(5), &map), None);
}

/// The last character of a page: in a paged mode with the page in the window,
/// the first in view is another, far before it on narrower pages.
#[test]
fn a_new_layout_right_after_keeps_the_linked_character() {
    let (narrow_sizes, narrow) = narrow();
    let (wide_sizes, wide) = wide();
    let linked = at(wide.page_start(6).unwrap().char - 1);
    let (from, _) = wide.page_char(linked).unwrap();
    for mut v in arrangements(&wide_sizes) {
        v.apply(Action::FitPage);
        v.go_to_text(from, linked, &wide);
        v.reflow(narrow_sizes.clone(), &wide, &narrow);
        let shown = |v: &View, map: &LocationMap| {
            let on = map.page_char(linked).unwrap().0;
            assert!(v.layout().page_rect(on).is_some(), "page {on} isn't shown");
            let height = height_of(v, map, linked);
            assert!((0.0..600.0).contains(&height), "{height}");
        };
        shown(&v, &narrow);
        v.reflow(wide_sizes.clone(), &narrow, &wide);
        shown(&v, &wide);
    }
}

fn go_to_the_page_s_text(v: &mut View) {
    let (_, map) = wide();
    v.go_to_place(&Place::Text(map.page_start(5).unwrap()), &map);
}

/// Going to the page that the link's text is on shows what following the
/// link did, but it is the page's start that the reader asked for then.
#[test]
fn going_somewhere_after_a_link_lets_go_of_its_character() {
    type Go = fn(&mut View);
    let (narrow_sizes, narrow) = narrow();
    let (wide_sizes, wide) = wide();
    let linked = at(wide.page_start(6).unwrap().char - 1);
    let defaults = Defaults {
        zoom: StartZoom::FitPage,
        continuous: false,
        ..Defaults::default()
    };
    let goes: [(&str, Go); 7] = [
        ("the page", |v| v.go_to_page(5)),
        ("a heading", |v| {
            v.go_to_target(&Destination {
                page: 5,
                x: None,
                y: Some(MARGIN_Y),
            })
        }),
        ("a hit in view", |v| {
            let hit = noido_text::Rect {
                x: 50.0,
                y: 50.0,
                width: 20.0,
                height: 10.0,
            };
            v.reveal(5, &[hit]);
        }),
        ("a place", |v| {
            v.restore_place(&DocPoint {
                page: 5,
                x: 0.0,
                y: 300.0,
            })
        }),
        ("a character", go_to_the_page_s_text),
        ("there and back", |v| {
            v.apply(Action::ScrollScreenUp);
            v.apply(Action::ScrollScreenDown);
        }),
        ("the wheel", |v| {
            v.wheel_flip(true);
            v.wheel_flip(false);
        }),
    ];
    for (what, go) in goes {
        let mut v = view_with(wide_sizes.clone(), defaults);
        v.go_to_text(5, linked, &wide);
        let (offset, spread) = (v.offset(), v.current_spread());
        go(&mut v);
        assert_eq!((v.offset(), v.current_spread()), (offset, spread), "{what}");
        v.reflow(narrow_sizes.clone(), &wide, &narrow);
        let start = narrow.page_char(wide.page_start(5).unwrap()).unwrap().0;
        assert_eq!(v.current_spread(), Some(start), "{what}");
    }
}

/// In one strip too, where the page or the place gone to is where the view
/// already is, so that nothing scrolls.
#[test]
fn going_where_the_view_is_lets_go_of_a_link_s_character_in_one_strip() {
    let (wide_sizes, wide) = wide();
    let linked = wide.page_start(5).unwrap();
    let mut v = view(wide_sizes);
    let follow = |v: &mut View| {
        v.go_to_text(5, linked, &wide);
        assert!(v.continuous());
        assert_eq!(v.held_character(), Some(linked));
        v.offset()
    };
    let there = follow(&mut v);
    v.go_to_page(5);
    assert_eq!(v.offset(), there);
    assert_eq!(v.held_character(), None, "the page");
    let there = follow(&mut v);
    let middle = there.1 + v.viewport_size().1 / 2.0;
    let place = v.layout().doc_point(there.0, middle).unwrap();
    v.go_to_target(&Destination {
        page: place.page,
        x: None,
        y: Some(place.y),
    });
    assert!((v.offset().1 - there.1).abs() < 0.1, "{:?}", v.offset());
    assert_eq!(v.held_character(), None, "a heading");
}

/// The same after a scroll away and back, and after a new layout, which
/// holds its place too.
#[test]
fn scrolling_away_and_back_lets_go_of_the_held_character() {
    let ((narrow_sizes, narrow), (wide_sizes, wide)) = (narrow(), wide());
    let mut v = view(wide_sizes.clone());
    scroll_to(&mut v, 5, MARGIN_Y + 10.0 * LINE, 100.0);
    let held = v.first_in_view(&wide).unwrap().0;
    v.reflow(narrow_sizes, &wide, &narrow);
    let there = v.offset();
    // What the frontend hands back unasked, on its own grid.
    v.scrolled_to(there.0, there.1 + 1.0 / 32.0);
    assert_eq!(v.held_character(), Some(held));
    v.scrolled_to(there.0, there.1 + 400.0);
    v.scrolled_to(there.0, there.1);
    assert_eq!(v.held_character(), None);
}
