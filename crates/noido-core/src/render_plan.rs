//! Which pages to render, in which order and how sharp, and which renders to
//! keep.

use std::ops::Range;

use crate::{
    Direction, DocPoint, Keep, Layout, View, render_bytes, render_scale, window_keep, window_order,
};

/// Spreads (pages in single mode) rendered at full resolution around the
/// current one, after the visible ones: the current spread, then six ahead
/// and three behind in the direction of travel (see [`window_order`]).
pub const PREFETCH_BUDGET: usize = 10;
/// Spreads on each side of the current one whose full renders are kept, as
/// far as [`Situation::budget`] allows.
pub const KEEP: usize = 8;
/// The fewest spreads kept whatever the budget: the one on screen and the two
/// beside it, since a turn can go either way. A floor, not a promise: at a
/// zoom where a page is 124 MB the three of them are over the budget, and the
/// budget caps only what is kept beyond them.
const KEEP_MIN_SPREADS: usize = 1;

/// What the plan depends on, beside the view.
#[derive(Clone, Debug)]
pub struct Situation {
    /// The top and bottom of what is shown, in the coordinates of the layout.
    pub shown: (f32, f32),
    /// The page area (width, height) without a scroll bar, and the room that a
    /// bar takes of it: see [`View::spread_scales`].
    pub outer: (f32, f32),
    pub bar: Option<f32>,
    pub pixels_per_point: f32,
    /// The most pixels that a render may have on a side.
    pub max_side: u32,
    /// The page that the reader is at; `None` for the first one shown.
    pub focus: Option<usize>,
    pub direction: Direction,
    /// The pages of the next and the previous search hit: rendered ahead so
    /// that a far hit is sharp at once.
    pub hits: Vec<usize>,
    /// Where the nearest Back and Forward go: kept sharp, so that a jump there
    /// is never a thumbnail.
    pub history: Vec<DocPoint>,
    /// The page in the pagelet, and how wide it is there, in UI points.
    pub pagelet: Option<(usize, f32)>,
    /// How many bytes of renders to keep.
    pub budget: u64,
    /// What a megapixel takes to render, in milliseconds; `None` until that is
    /// known.
    pub cost_per_megapixel: Option<f32>,
    /// How long a frame lasts, in milliseconds.
    pub frame_ms: f32,
}

/// What to render and what to keep.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RenderPlan {
    /// The pages on screen, with the whole of each spread.
    pub visible: Range<usize>,
    pub keep: Keep,
    /// The pages to render and the scale for each, the most urgent first. No
    /// page is there twice, and all are kept.
    pub renders: Vec<(usize, f32)>,
}

/// What to render and what to keep for `view` as things are `now`.
pub fn plan(view: &View, now: &Situation) -> RenderPlan {
    let layout = view.layout();
    let spread_count = layout.spread_count();
    let visible = whole_spreads(layout, layout.visible_pages(now.shown.0, now.shown.1));
    let focus = layout.spread_of(now.focus.unwrap_or(visible.start));

    // A page off screen is rendered, and counted, at the scale it will be
    // shown at: in paged mode a fit gives each spread its own.
    let display_scale = view.scale() * now.pixels_per_point;
    let mut spread_scales = view.spread_scales(now.outer, now.bar);
    let mut scale_of = |page: usize| {
        if visible.contains(&page) {
            display_scale
        } else {
            spread_scales.of(layout.spread_of(page)) * now.pixels_per_point
        }
    };
    let window = kept_window(view, now, focus, &visible, |page| {
        let size = layout.page_size(page).expect("page in range");
        render_bytes(size, scale_of(page), now.max_side)
    });

    // The pagelet's page is kept sharp even when it is far from the reader,
    // at the scale the panel draws it. One whose page is gone (a shorter
    // version arrived) is about to be closed.
    let pagelet = now.pagelet.and_then(|(page, width)| {
        let size = layout.page_size(page)?;
        Some((page, width / size.width * now.pixels_per_point))
    });

    // The pages on screen first, then the pagelet's page, then the
    // neighbouring hits' (stepping to one is likely while searching), then
    // where Back and Forward go, then the window around the current spread,
    // nearest first and mostly ahead.
    let mut order: Vec<usize> = visible.clone().collect();
    let mut add = |pages: Range<usize>| {
        for page in pages {
            if !order.contains(&page) {
                order.push(page);
            }
        }
    };
    if let Some((page, _)) = pagelet {
        add(page..page + 1);
    }
    let spread_with = |page| layout.spread_pages(layout.spread_of(page));
    for &page in &now.hits {
        add(spread_with(page));
    }
    // A saved history entry may be past the end of a shorter version. With two
    // pages side by side its spread can still have a page that exists, which
    // would be rendered for nothing.
    let history = (now.history.iter()).filter(|point| point.page < layout.page_count());
    for point in history {
        add(spread_with(point.page));
    }

    let mut extra: Vec<usize> = (order.iter().copied())
        .filter(|page| !window.contains(page))
        .collect();
    // The pages on screen at the nearest Back and Forward targets: kept so a
    // return is sharp, but not rendered ahead, so a jump renders nothing it
    // does not show.
    for point in &now.history {
        for page in view.band_around(point) {
            if !window.contains(&page) && !extra.contains(&page) {
                extra.push(page);
            }
        }
    }
    let keep = Keep { window, extra };

    // Only what would be kept is worth asking for: a page the budget would
    // drop on arrival is a page rendered for nothing.
    for spread in window_order(spread_count, focus, now.direction, PREFETCH_BUDGET) {
        let pages = layout.spread_pages(spread);
        for page in pages.filter(|page| keep.contains(*page)) {
            if !order.contains(&page) {
                order.push(page);
            }
        }
    }

    let renders = order.into_iter().map(|page| {
        let scale = match pagelet {
            // A page both on screen and in the pagelet is rendered once, at
            // whichever scale needs more pixels.
            Some((in_pagelet, scale)) if in_pagelet == page => {
                if visible.contains(&page) {
                    scale.max(display_scale)
                } else {
                    scale
                }
            }
            _ => scale_of(page),
        };
        let size = layout.page_size(page).expect("page in range");
        (page, render_scale(size, scale, now.max_side))
    });
    let renders = renders.collect();
    RenderPlan {
        visible,
        keep,
        renders,
    }
}

/// `pages` with the rest of their spreads, so a spread is never half rendered.
fn whole_spreads(layout: &Layout, pages: Range<usize>) -> Range<usize> {
    if pages.is_empty() {
        return pages;
    }
    let (first, last) = (pages.start, pages.end - 1);
    let spread = |page| layout.spread_pages(layout.spread_of(page));
    spread(first).start..spread(last).end
}

/// The pages around the spread `focus` whose renders are kept, and those that
/// are `visible`. A page's render takes `bytes_of` it.
///
/// What is kept is bounded by bytes as much as by spreads: a page costs its
/// size at its display scale. A document whose pages are ready within a frame
/// makes them again for less than a turn would wait, so it keeps only what is
/// on screen and beside it. The renderer reports its cost per megapixel, which
/// is what makes the answer hold when a zoom changes how many pixels a page is.
fn kept_window(
    view: &View,
    now: &Situation,
    focus: usize,
    visible: &Range<usize>,
    mut bytes_of: impl FnMut(usize) -> u64,
) -> Range<usize> {
    let layout = view.layout();
    let spread_count = layout.spread_count();
    // In paged mode the spreads can differ in what they take, each at its own
    // scale: a small one on screen says nothing of those around it.
    let judged = if view.continuous() {
        focus..focus + 1
    } else {
        window_keep(spread_count, focus, KEEP)
    };
    let spread_megapixels = judged
        .map(|spread| layout.spread_pages(spread).map(&mut bytes_of).sum::<u64>())
        .max()
        .unwrap_or(0) as f32
        / 4.0
        / 1e6;
    let cheap = (now.cost_per_megapixel).is_none_or(|cost| cost * spread_megapixels < now.frame_ms);
    let kept = if cheap {
        KEEP_MIN_SPREADS
    } else {
        kept_spreads(now.budget, focus, layout, bytes_of)
    };
    let window = window_keep(spread_count, focus, kept);
    if window.is_empty() {
        return visible.clone();
    }
    let first = layout.spread_pages(window.start).start;
    let end = layout.spread_pages(window.end - 1).end;
    first.min(visible.start)..end.max(visible.end)
}

/// The spreads on each side of `focus` whose renders fit `budget`, a page's
/// taking `bytes_of` it: as many as [`KEEP`] allows, and never fewer than
/// [`KEEP_MIN_SPREADS`].
fn kept_spreads(
    budget: u64,
    focus: usize,
    layout: &Layout,
    mut bytes_of: impl FnMut(usize) -> u64,
) -> usize {
    let mut spreads = KEEP;
    while spreads > KEEP_MIN_SPREADS {
        let bytes: u64 = window_keep(layout.spread_count(), focus, spreads)
            .flat_map(|spread| layout.spread_pages(spread))
            .map(&mut bytes_of)
            .sum();
        if bytes <= budget {
            break;
        }
        spreads -= 1;
    }
    spreads
}

#[cfg(test)]
mod tests {
    use noido_engine::Size;

    use super::*;
    use crate::{Action, Defaults};

    const LETTER: Size = Size {
        width: 612.0,
        height: 792.0,
    };

    /// The window of these tests.
    const WINDOW: (f32, f32) = (800.0, 600.0);

    fn view_of(sizes: Vec<Size>, continuous: bool, dual: bool) -> View {
        let defaults = Defaults {
            continuous,
            dual,
            ..Defaults::default()
        };
        let mut view = View::with_defaults(sizes, &defaults);
        view.set_viewport_size(WINDOW.0, WINDOW.1);
        view
    }

    /// Thirty pages, one at a time, at `page`.
    fn paged_at(page: usize) -> View {
        let mut view = view_of(vec![LETTER; 30], false, false);
        view.go_to_page(page);
        view
    }

    /// Going forward through pages that are slow to render, with room for all.
    fn reading(view: &View) -> Situation {
        let top = view.offset().1;
        Situation {
            shown: (top, top + view.viewport_size().1),
            outer: WINDOW,
            bar: None,
            pixels_per_point: 1.0,
            max_side: 8192,
            focus: None,
            direction: Direction::Forward,
            hits: Vec::new(),
            history: Vec::new(),
            pagelet: None,
            budget: u64::MAX,
            cost_per_megapixel: Some(1000.0),
            frame_ms: 16.0,
        }
    }

    fn pages(plan: &RenderPlan) -> Vec<usize> {
        plan.renders.iter().map(|&(page, _)| page).collect()
    }

    fn scale_of(plan: &RenderPlan, page: usize) -> f32 {
        let render = plan.renders.iter().find(|render| render.0 == page);
        render.expect("it is rendered").1
    }

    fn top_of(page: usize) -> DocPoint {
        DocPoint {
            page,
            x: 0.0,
            y: 0.0,
        }
    }

    #[test]
    fn the_page_shown_comes_first_and_more_ahead_than_behind() {
        let view = paged_at(12);
        let mut now = reading(&view);
        let forward = plan(&view, &now);
        assert_eq!(forward.visible, 12..13);
        assert_eq!(pages(&forward), [12, 13, 14, 11, 15, 16, 10, 17, 18, 9]);
        assert_eq!(forward.keep, Keep::from(4..21));
        now.direction = Direction::Backward;
        let back = plan(&view, &now);
        assert_eq!(pages(&back), [12, 11, 10, 13, 9, 8, 14, 7, 6, 15]);
    }

    #[test]
    fn the_window_is_around_the_page_the_reader_is_at_and_has_those_shown() {
        let view = paged_at(12);
        let mut now = reading(&view);
        // Near ones only, so that the window doesn't reach by itself.
        now.cost_per_megapixel = None;
        now.focus = Some(20);
        let ahead = plan(&view, &now);
        assert_eq!(pages(&ahead)[..3], [12, 20, 21]);
        assert_eq!(ahead.keep, Keep::from(12..22));
        now.focus = Some(4);
        assert_eq!(plan(&view, &now).keep, Keep::from(3..13));
    }

    #[test]
    fn pages_that_render_within_a_frame_are_kept_only_near() {
        let view = paged_at(12);
        let mut now = reading(&view);
        for cost in [Some(0.1), None] {
            now.cost_per_megapixel = cost;
            let plan = plan(&view, &now);
            assert_eq!(plan.keep, Keep::from(11..14), "{cost:?}");
            assert_eq!(pages(&plan), [12, 13, 11], "{cost:?}");
        }
    }

    #[test]
    fn whether_a_page_renders_within_a_frame_goes_by_its_pixels() {
        let view = paged_at(12);
        let mut now = reading(&view);
        let bytes = render_bytes(LETTER, view.scale(), now.max_side);
        let takes_a_frame = now.frame_ms / (bytes as f32 / 4.0 / 1e6);
        for (share, kept) in [(0.9, 11..14), (1.1, 4..21)] {
            now.cost_per_megapixel = Some(share * takes_a_frame);
            assert_eq!(plan(&view, &now).keep, Keep::from(kept), "{share}");
        }
    }

    #[test]
    fn a_small_page_among_large_ones_does_not_let_go_of_them() {
        let size = |height| Size {
            width: 612.0,
            height,
        };
        let mut sizes = vec![size(1584.0); 30];
        sizes[12] = size(50.0);
        let mut view = view_of(sizes, false, false);
        view.go_to_page(12);
        let mut now = reading(&view);
        now.cost_per_megapixel = Some(100.0);
        assert_eq!(plan(&view, &now).keep, Keep::from(4..21));
    }

    #[test]
    fn what_is_kept_fits_the_budget_but_for_the_nearest() {
        let view = paged_at(12);
        let mut now = reading(&view);
        let page = render_bytes(LETTER, view.scale(), now.max_side);
        for (budget, kept) in [
            (5 * page, 10..15),
            (5 * page - 1, 11..14),
            (0, 11..14),
            (u64::MAX, 4..21),
        ] {
            now.budget = budget;
            assert_eq!(plan(&view, &now).keep, Keep::from(kept), "{budget} bytes");
        }
    }

    #[test]
    fn the_budget_counts_each_page_as_it_will_be_rendered() {
        let wide = Size {
            width: 1224.0,
            height: 792.0,
        };
        // A wide page shown, and narrower ones, at a larger scale, around it.
        let mut sizes = vec![LETTER; 30];
        sizes[12] = wide;
        let mut view = view_of(sizes.clone(), false, false);
        view.apply(Action::FitPage);
        view.go_to_page(12);
        for max_side in [8192, 396] {
            let mut now = reading(&view);
            now.max_side = max_side;
            let mut scales = view.spread_scales(now.outer, now.bar);
            let bytes = |page| render_bytes(sizes[page], scales.of(page), max_side);
            now.budget = (10..15).map(bytes).sum();
            assert_eq!(plan(&view, &now).keep, Keep::from(10..15), "{max_side}");
            now.budget -= 1;
            assert_eq!(plan(&view, &now).keep, Keep::from(11..14), "{max_side}");
        }
    }

    #[test]
    fn the_pages_of_the_neighbouring_hits_come_after_those_shown() {
        let view = paged_at(12);
        let mut now = reading(&view);
        now.hits = vec![25, 2];
        let far = plan(&view, &now);
        assert_eq!(pages(&far)[..4], [12, 25, 2, 13]);
        assert_eq!(far.keep.window, 4..21);
        assert_eq!(far.keep.extra, [25, 2]);
        // Near ones are in the window, and are rendered once.
        now.hits = vec![15, 12];
        let near = plan(&view, &now);
        assert_eq!(pages(&near), [12, 15, 13, 14, 11, 16, 10, 17, 18, 9]);
        assert_eq!(near.keep.extra, []);
    }

    #[test]
    fn where_back_and_forward_go_is_rendered_after_the_hits() {
        let view = paged_at(12);
        let mut now = reading(&view);
        now.hits = vec![25];
        // The last is from a longer version of the document: Back would show the
        // last page there is.
        now.history = vec![top_of(2), top_of(28), top_of(99)];
        let plan = plan(&view, &now);
        assert_eq!(pages(&plan)[..5], [12, 25, 2, 28, 13]);
        assert_eq!(plan.keep.extra, [25, 2, 28, 29]);
    }

    #[test]
    fn the_pages_beside_a_place_in_history_are_kept_but_not_rendered() {
        let mut view = view_of(vec![LETTER; 30], true, false);
        for _ in 0..8 {
            view.apply(Action::ZoomOut);
        }
        let mut now = reading(&view);
        now.cost_per_megapixel = None;
        now.history = vec![top_of(25)];
        let band = view.band_around(&top_of(25));
        assert!(band.len() > 1, "only one page would be shown there");
        let plan = plan(&view, &now);
        assert!(band.clone().all(|page| plan.keep.contains(page)));
        let there: Vec<_> = pages(&plan).into_iter().filter(|p| *p > 20).collect();
        assert_eq!(there, [25]);
    }

    #[test]
    fn the_page_in_the_pagelet_is_rendered_at_its_size_there() {
        let view = paged_at(12);
        let mut now = reading(&view);
        now.pixels_per_point = 2.0;
        now.hits = vec![2];
        now.pagelet = Some((25, 306.0));
        let plan = plan(&view, &now);
        assert_eq!(pages(&plan)[..4], [12, 25, 2, 13]);
        assert_eq!(scale_of(&plan, 25), 1.0);
        assert!(plan.keep.contains(25));
    }

    #[test]
    fn a_page_shown_and_in_the_pagelet_is_rendered_once_at_the_larger_scale() {
        let view = paged_at(12);
        let mut now = reading(&view);
        for (width, larger) in [(61.2, view.scale()), (6120.0, 10.0)] {
            now.pagelet = Some((12, width));
            let plan = plan(&view, &now);
            assert_eq!(pages(&plan)[..2], [12, 13]);
            assert!((scale_of(&plan, 12) - larger).abs() < 1e-4, "{width} wide");
        }
    }

    #[test]
    fn a_page_in_the_pagelet_that_is_gone_is_left_out() {
        let view = paged_at(12);
        let mut now = reading(&view);
        let without = plan(&view, &now);
        now.pagelet = Some((99, 306.0));
        assert_eq!(plan(&view, &now), without);
    }

    #[test]
    fn both_pages_of_a_spread_are_shown_and_kept() {
        let mut view = view_of(vec![LETTER; 30], true, true);
        view.go_to_page(12);
        let spread = view.layout().spread_pages(view.layout().spread_of(12));
        assert_eq!(spread.len(), 2);
        let mut now = reading(&view);
        now.cost_per_megapixel = None;
        let plan = plan(&view, &now);
        for range in [&plan.visible, &plan.keep.window] {
            let layout = view.layout();
            assert_eq!(
                layout.spread_pages(layout.spread_of(range.start)).start,
                range.start
            );
            assert_eq!(
                layout.spread_pages(layout.spread_of(range.end - 1)).end,
                range.end
            );
        }
        assert!(plan.visible.contains(&spread.start) && plan.visible.contains(&(spread.end - 1)));
    }

    #[test]
    fn a_far_spread_is_rendered_whole_if_it_is_there() {
        let defaults = Defaults {
            continuous: false,
            dual: true,
            odd_left: false,
            ..Defaults::default()
        };
        let mut view = View::with_defaults(vec![LETTER; 30], &defaults);
        view.set_viewport_size(WINDOW.0, WINDOW.1);
        view.go_to_page(12);
        let mut now = reading(&view);
        now.cost_per_megapixel = None;
        now.hits = vec![21];
        // The last page is alone; its other half would be page 30.
        now.history = vec![top_of(4), top_of(30)];
        let mut far = pages(&plan(&view, &now));
        far.retain(|page| !(9..15).contains(page));
        assert_eq!(far, [21, 22, 3, 4]);
    }

    #[test]
    fn a_page_ahead_has_the_pixels_of_the_screen_beside_a_scroll_bar() {
        let view = paged_at(12);
        let mut now = reading(&view);
        now.outer = (WINDOW.0 + 40.0, WINDOW.1);
        now.pixels_per_point = 2.0;
        let mut scale = |bar| {
            now.bar = bar;
            let expected = 2.0 * view.spread_scales(now.outer, bar).of(13);
            assert_eq!(scale_of(&plan(&view, &now), 13), expected);
            expected
        };
        let (without, with) = (scale(None), scale(Some(12.0)));
        assert!(with < without, "the bar takes no room");
        assert!(with > 2.0 * view.scale(), "as large as the page shown");
    }

    #[test]
    fn a_page_ahead_is_rendered_at_the_scale_it_will_be_shown_at() {
        let wide = Size {
            width: 1224.0,
            height: 792.0,
        };
        let sizes = (0..6).map(|page| if page % 2 == 0 { LETTER } else { wide });
        let mut view = view_of(sizes.collect(), false, false);
        view.apply(Action::FitPage);
        let here = view.scale();
        let ahead = scale_of(&plan(&view, &reading(&view)), 1);
        view.go_to_page(1);
        assert_ne!(here, view.scale());
        assert_eq!(ahead, view.scale());
    }

    #[test]
    fn a_render_has_the_pixels_of_the_screen_up_to_the_limit() {
        let view = paged_at(12);
        let mut now = reading(&view);
        now.pixels_per_point = 2.0;
        assert_eq!(scale_of(&plan(&view, &now), 12), 2.0 * view.scale());
        now.max_side = 396;
        assert_eq!(scale_of(&plan(&view, &now), 12), 0.5);
    }

    #[test]
    fn a_document_without_pages_needs_nothing() {
        let view = view_of(Vec::new(), true, false);
        assert_eq!(plan(&view, &reading(&view)), RenderPlan::default());
    }
}
