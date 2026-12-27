//! Where notes' cards go when every card is shown: beside their page when
//! the wallpaper there has room, on the page otherwise, and never over one
//! another. Pure: the window measures, this decides.

/// The least room beside a page, after the gaps, for its cards to go there,
/// where a card's header needs no more.
pub const MARGIN_MIN: f32 = 160.0;
/// The space between a card and the page, its icon, or another card.
pub const GAP: f32 = 8.0;

/// A rectangle in screen points; y grows downward.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Area {
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    /// Whether the two share more than an edge.
    pub fn overlaps(&self, other: &Area) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }
}

/// Which side of its page a page's margin cards go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// A page shown, as the layout sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaidPage {
    pub page: usize,
    pub rect: Area,
    pub side: Side,
}

/// A card to place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaidCard {
    /// The window's name for it: the note's index.
    pub key: usize,
    pub page: usize,
    pub icon: Area,
    /// The card's own width: stored, or the default.
    pub width: f32,
    /// Where it is kept, as given: moved by hand, being written, or new.
    pub fixed: Option<Area>,
}

/// What bounds the margins beside the pages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Margins {
    /// The view's left and right edges.
    pub view_x: (f32, f32),
    /// The least room, after the gaps, for cards to go there.
    pub least: f32,
}

/// Every card's place, in the order of `cards`. `margins` bounds the cards
/// beside a page; `doc`, all that can be scrolled to, those on one.
/// `height` gives a card's height at a width: the window measures text, this
/// doesn't.
///
/// Fixed cards are kept and the rest go around them. A page with room
/// beside it stacks its cards there, each at its icon's height if it can
/// be, sliding the stack up to stay within the page; a stack taller than
/// its page runs on and pushes the next page's down. A page without room
/// gives each card the first free place below, above, right or left of
/// its icon, or else below or above the cards in its way, or where there is
/// room on its page. That stays within `doc`: a card past its top or bottom
/// couldn't be scrolled to.
pub fn lay_out(
    pages: &[LaidPage],
    cards: &[LaidCard],
    margins: &Margins,
    doc: &Area,
    height: impl Fn(usize, f32) -> f32,
) -> Vec<(usize, Area)> {
    let mut placed: Vec<(usize, Area)> = cards
        .iter()
        .filter_map(|c| c.fixed.map(|f| (c.key, f)))
        .collect();
    let mut order: Vec<&LaidCard> = cards.iter().filter(|c| c.fixed.is_none()).collect();
    order.sort_by(|a, b| {
        (a.page, a.icon.y, a.icon.x, a.key)
            .partial_cmp(&(b.page, b.icon.y, b.icon.x, b.key))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut start = 0;
    while start < order.len() {
        let page_no = order[start].page;
        let end = start
            + order[start..]
                .iter()
                .take_while(|c| c.page == page_no)
                .count();
        let group = &order[start..end];
        let page = pages.iter().find(|p| p.page == page_no);
        match page.and_then(|p| margin_room(p, margins).map(|room| (p, room))) {
            Some((page, room)) => margin(page, room, margins, group, &height, &mut placed),
            None => {
                for card in group {
                    on_page(card, page, doc, &height, &mut placed);
                }
            }
        }
        start = end;
    }
    cards
        .iter()
        .filter_map(|c| placed.iter().find(|(k, _)| *k == c.key).copied())
        .collect()
}

/// Whether `page` has room beside it, on its side, for a margin of cards.
pub fn has_margin(page: &LaidPage, margins: &Margins) -> bool {
    margin_room(page, margins).is_some()
}

/// The room beside `page` on its side, after the gaps, if enough: no card
/// there is wider.
pub fn margin_room(page: &LaidPage, margins: &Margins) -> Option<f32> {
    let room = match page.side {
        Side::Right => margins.view_x.1 - page.rect.right(),
        Side::Left => page.rect.x - margins.view_x.0,
    } - 2.0 * GAP;
    (room >= margins.least).then_some(room)
}

/// The left edge and the width of a card in the margin beside `page`, which
/// has `room`: `width` wide if it can be, and clear of its `icon`, which can
/// stand past the page's right edge.
pub fn margin_place(
    page: &LaidPage,
    room: f32,
    icon: &Area,
    width: f32,
    margins: &Margins,
) -> (f32, f32) {
    match page.side {
        Side::Right => {
            let past = (icon.right() - page.rect.right()).max(0.0);
            let width = width.min((room - past).max(margins.least));
            // Into the gaps rather than past the edge of the view.
            let x = (page.rect.right() + past + GAP).min(margins.view_x.1 - width);
            (x, width)
        }
        Side::Left => {
            let width = width.min(room);
            (page.rect.x - GAP - width, width)
        }
    }
}

/// The lowest bottom among `placed` that `area` overlaps.
fn lowest_in_the_way(area: &Area, placed: &[(usize, Area)]) -> Option<f32> {
    placed
        .iter()
        .filter(|(_, p)| p.overlaps(area))
        .map(|(_, p)| p.bottom())
        .reduce(f32::max)
}

/// `area` moved down until it overlaps nothing in `placed`.
fn below_the_rest(mut area: Area, placed: &[(usize, Area)]) -> Area {
    while let Some(bottom) = lowest_in_the_way(&area, placed) {
        area.y = bottom + GAP;
    }
    area
}

/// `area` moved up until it overlaps nothing in `placed`.
fn above_the_rest(mut area: Area, placed: &[(usize, Area)]) -> Area {
    while let Some((_, other)) = placed.iter().find(|(_, p)| p.overlaps(&area)) {
        area.y = other.y - GAP - area.height;
    }
    area
}

/// Stacks `group`, one page's cards in reading order, in its margin.
fn margin(
    page: &LaidPage,
    room: f32,
    margins: &Margins,
    group: &[&LaidCard],
    height: &impl Fn(usize, f32) -> f32,
    placed: &mut Vec<(usize, Area)>,
) {
    let before = placed.len();
    let mut last_bottom = f32::NEG_INFINITY;
    for card in group {
        let (x, width) = margin_place(page, room, &card.icon, card.width, margins);
        let y = card.icon.y.max(last_bottom + GAP);
        let area = Area {
            x,
            y,
            width,
            height: height(card.key, width),
        };
        let area = below_the_rest(area, placed);
        last_bottom = area.bottom();
        placed.push((card.key, area));
    }
    // Past the page's bottom: the stack slides up as a whole, as far as the
    // page's top, unless that would take it into a card already there.
    let stack = &placed[before..];
    let (Some(first), Some(_)) = (stack.first(), stack.last()) else {
        return;
    };
    let over = last_bottom - page.rect.bottom();
    let up = over.min(first.1.y - page.rect.y);
    if up <= 0.0 {
        return;
    }
    let slid: Vec<(usize, Area)> = stack
        .iter()
        .map(|&(k, a)| (k, Area { y: a.y - up, ..a }))
        .collect();
    let others = &placed[..before];
    if slid
        .iter()
        .all(|(_, a)| others.iter().all(|(_, o)| !o.overlaps(a)))
    {
        placed.truncate(before);
        placed.extend(slid);
    }
}

/// Puts `card` on `page`, by its icon: a free place within the page's
/// height first, so a card doesn't hang into the next page and make that
/// page's cards depend on whether this one is drawn.
fn on_page(
    card: &LaidCard,
    page: Option<&LaidPage>,
    doc: &Area,
    height: &impl Fn(usize, f32) -> f32,
    placed: &mut Vec<(usize, Area)>,
) {
    let width = card.width;
    let h = height(card.key, width);
    let icon = card.icon;
    let clamp = |x: f32| x.min(doc.right() - width).max(doc.x);
    let at = |x: f32, y: f32| Area {
        x: clamp(x),
        y,
        width,
        height: h,
    };
    let below = at(icon.x, icon.bottom() + GAP);
    let above = at(icon.x, icon.y - GAP - h);
    let candidates = [
        below,
        above,
        at(icon.right() + GAP, icon.y),
        at(icon.x - GAP - width, icon.y),
    ];
    let inside = |a: &Area, b: &Area| a.y >= b.y && a.bottom() <= b.bottom();
    let within = |a: &Area| page.is_none_or(|p| inside(a, &p.rect));
    // Beside the icon, a card held within the document can lie over it.
    let free = |a: &Area| lowest_in_the_way(a, placed).is_none() && !a.overlaps(&icon);
    let area = candidates
        .into_iter()
        .find(|a| within(a) && free(a))
        .or_else(|| candidates.into_iter().find(|a| inside(a, doc) && free(a)))
        .unwrap_or_else(|| {
            let lower = below_the_rest(below, placed);
            let higher = above_the_rest(above, placed);
            // With room for all of it nowhere, its top is what has to show.
            let up = !inside(&lower, doc) && inside(&higher, doc);
            if up { higher } else { lower }
        });
    // Nothing free by its icon but on the page before: the nearest free place
    // on its own of those above and below the other cards, and at the top and
    // the bottom of the page. There can be room that none of them has.
    let area = page
        .filter(|page| area.y < page.rect.y)
        .and_then(|page| {
            let ends = [page.rect.y, page.rect.bottom() - h];
            let beside = placed
                .iter()
                .flat_map(|(_, p)| [p.y - GAP - h, p.bottom() + GAP]);
            let away = |a: &Area| (a.x - icon.x).abs() + (a.y - icon.y).abs();
            beside
                .chain(ends)
                .flat_map(|y| [icon.x, doc.x, doc.right()].map(|x| at(x, y)))
                .filter(|a| within(a) && free(a))
                .min_by(|a, b| away(a).total_cmp(&away(b)))
        })
        .unwrap_or(area);
    placed.push((card.key, area));
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: Area = Area {
        x: 100.0,
        y: 0.0,
        width: 600.0,
        height: 800.0,
    };
    /// Room on the right: 1100 − 700 − 2 gaps.
    const WIDE: &Margins = &Margins {
        view_x: (0.0, 1100.0),
        least: MARGIN_MIN,
    };
    /// Room on the right: 150 − 2 gaps, under the threshold.
    const NARROW: &Margins = &Margins {
        view_x: (0.0, 850.0),
        least: MARGIN_MIN,
    };
    /// Two pages, 20 apart.
    const DOC: &Area = &Area {
        x: 0.0,
        y: 0.0,
        width: 1000.0,
        height: 1620.0,
    };

    fn page(page: usize, y: f32, side: Side) -> LaidPage {
        LaidPage {
            page,
            rect: Area { y, ..PAGE },
            side,
        }
    }

    fn card(key: usize, page: usize, x: f32, y: f32) -> LaidCard {
        LaidCard {
            key,
            page,
            icon: Area {
                x,
                y,
                width: 16.0,
                height: 16.0,
            },
            width: 280.0,
            fixed: None,
        }
    }

    fn fixed(key: usize, page: usize, area: Area) -> LaidCard {
        LaidCard {
            fixed: Some(area),
            ..card(key, page, area.x, area.y)
        }
    }

    fn tall(_: usize, _: f32) -> f32 {
        100.0
    }

    fn place(out: &[(usize, Area)], key: usize) -> Area {
        out.iter()
            .find(|(k, _)| *k == key)
            .map(|(_, a)| *a)
            .expect("the card is placed")
    }

    fn apart(out: &[(usize, Area)], cards: &[LaidCard]) {
        let fixed = |key| cards.iter().any(|c| c.key == key && c.fixed.is_some());
        for (i, (a, ra)) in out.iter().enumerate() {
            for (b, rb) in &out[i + 1..] {
                if fixed(*a) && fixed(*b) {
                    continue;
                }
                assert!(!ra.overlaps(rb), "{a} {ra:?} overlaps {b} {rb:?}");
            }
        }
    }

    #[test]
    fn margin_cards_sit_at_their_icons_heights() {
        let cards = [card(0, 0, 200.0, 100.0), card(1, 0, 300.0, 400.0)];
        let out = lay_out(&[page(0, 0.0, Side::Right)], &cards, WIDE, DOC, tall);
        assert_eq!(place(&out, 0).y, 100.0);
        assert_eq!(place(&out, 1).y, 400.0);
        assert_eq!(place(&out, 0).x, PAGE.right() + GAP);
        assert_eq!(place(&out, 0).width, 280.0);
    }

    #[test]
    fn margin_cards_stack_when_they_would_overlap() {
        let cards = [card(0, 0, 200.0, 100.0), card(1, 0, 300.0, 110.0)];
        let out = lay_out(&[page(0, 0.0, Side::Right)], &cards, WIDE, DOC, tall);
        assert_eq!(place(&out, 1).y, place(&out, 0).bottom() + GAP);
    }

    /// Kept within the document's width, a place beside an icon near its
    /// edge would lie over the icon.
    #[test]
    fn a_card_on_a_page_never_covers_its_own_icon() {
        let doc = &Area {
            x: PAGE.x,
            width: PAGE.width,
            ..*DOC
        };
        let pages = [page(0, 0.0, Side::Right)];
        for x in [PAGE.x + 4.0, PAGE.right() - 20.0] {
            // So high that neither below nor above keeps to the page.
            let cards = [card(0, 0, x, 395.0)];
            let out = lay_out(&pages, &cards, NARROW, doc, |_, _| 390.0);
            let at = place(&out, 0);
            assert!(!at.overlaps(&cards[0].icon), "icon at {x}: {at:?}");
        }
    }

    #[test]
    fn a_stack_past_the_page_bottom_slides_up() {
        let cards = [card(0, 0, 200.0, 700.0), card(1, 0, 300.0, 720.0)];
        let out = lay_out(&[page(0, 0.0, Side::Right)], &cards, WIDE, DOC, tall);
        assert!(place(&out, 1).bottom() <= PAGE.bottom(), "{out:?}");
        assert!(place(&out, 0).y >= PAGE.y);
        assert_eq!(place(&out, 1).y, place(&out, 0).bottom() + GAP);
    }

    #[test]
    fn a_stack_taller_than_its_page_pushes_the_next_pages_stack() {
        let mut cards: Vec<_> = (0..10)
            .map(|i| card(i, 0, 200.0, i as f32 * 50.0))
            .collect();
        cards.push(card(10, 1, 200.0, 830.0));
        let pages = [page(0, 0.0, Side::Right), page(1, 820.0, Side::Right)];
        let out = lay_out(&pages, &cards, WIDE, DOC, tall);
        assert_eq!(place(&out, 0).y, PAGE.y, "slid up to the top");
        let last = place(&out, 9);
        assert!(last.bottom() > PAGE.bottom());
        assert!(place(&out, 10).y >= last.bottom() + GAP);
        apart(&out, &cards);
    }

    /// The icon stands to the right of its place in the text, past the page's
    /// edge at the end of a long line.
    #[test]
    fn a_card_in_a_margin_is_clear_of_an_icon_past_the_pages_edge() {
        // Also slid up from the page's bottom, beside the icon.
        for y in [100.0, 780.0] {
            let inside = card(0, 0, 680.0, y);
            let past = card(1, 0, 698.0, y);
            for (card, x) in [(inside, 708.0), (past, 722.0)] {
                let pages = [page(0, 0.0, Side::Right)];
                let placed = lay_out(&pages, &[card], WIDE, DOC, |_, _| 100.0);
                let area = placed[0].1;
                assert_eq!(area.x, x);
                assert!(!area.overlaps(&card.icon), "{area:?}");
            }
        }
        // As wide as there is room for beside it.
        let margins = Margins {
            view_x: (0.0, 1000.0),
            ..*WIDE
        };
        let wide = LaidCard {
            width: 400.0,
            ..card(0, 0, 698.0, 100.0)
        };
        let placed = lay_out(
            &[page(0, 0.0, Side::Right)],
            &[wide],
            &margins,
            DOC,
            |_, _| 100.0,
        );
        assert_eq!((placed[0].1.x, placed[0].1.right()), (722.0, 992.0));
    }

    /// Its gaps get smaller where the margin has only just enough room.
    #[test]
    fn a_card_beside_an_icon_past_the_pages_edge_stays_in_the_view() {
        let icon = card(0, 0, 698.0, 100.0);
        for right in [876.0, 880.0, 884.0, 900.0] {
            let margins = Margins {
                view_x: (0.0, right),
                ..*WIDE
            };
            let pages = [page(0, 0.0, Side::Right)];
            let placed = lay_out(&pages, &[icon], &margins, DOC, |_, _| 100.0);
            let area = placed[0].1;
            assert!(area.right() <= right, "{right}: {area:?}");
            assert!(area.width >= MARGIN_MIN, "{right}: {area:?}");
            assert!(!area.overlaps(&icon.icon), "{right}: {area:?}");
        }
    }

    #[test]
    fn the_left_page_of_a_spread_uses_the_left_margin() {
        let cards = [card(0, 0, 200.0, 100.0)];
        let out = lay_out(
            &[page(0, 0.0, Side::Left)],
            &cards,
            &Margins {
                view_x: (-400.0, 1100.0),
                ..*WIDE
            },
            DOC,
            tall,
        );
        assert_eq!(place(&out, 0).right(), PAGE.x - GAP);
    }

    #[test]
    fn below_the_threshold_cards_go_on_the_page() {
        let cards = [card(0, 0, 200.0, 100.0)];
        let out = lay_out(&[page(0, 0.0, Side::Right)], &cards, NARROW, DOC, tall);
        let at = place(&out, 0);
        assert_eq!((at.x, at.y), (200.0, 116.0 + GAP));
        // Exactly the threshold is room enough.
        let view = &Margins {
            view_x: (0.0, PAGE.right() + MARGIN_MIN + 2.0 * GAP),
            ..*WIDE
        };
        let out = lay_out(&[page(0, 0.0, Side::Right)], &cards, view, DOC, tall);
        assert_eq!(place(&out, 0).x, PAGE.right() + GAP);
        assert_eq!(place(&out, 0).width, MARGIN_MIN);
        // And none where a card's header needs a little more.
        let more = &Margins {
            least: MARGIN_MIN + 1.0,
            ..*view
        };
        let out = lay_out(&[page(0, 0.0, Side::Right)], &cards, more, DOC, tall);
        assert_eq!(place(&out, 0).x, 200.0);
    }

    #[test]
    fn a_margin_card_is_narrowed_to_the_room() {
        let cards = [card(0, 0, 200.0, 100.0)];
        let view = &Margins {
            view_x: (0.0, PAGE.right() + 200.0 + 2.0 * GAP),
            ..*WIDE
        };
        let height = |_: usize, width: f32| if width < 280.0 { 150.0 } else { 100.0 };
        let out = lay_out(&[page(0, 0.0, Side::Right)], &cards, view, DOC, height);
        assert_eq!(place(&out, 0).width, 200.0);
        assert_eq!(place(&out, 0).height, 150.0);
    }

    #[test]
    fn page_cards_try_below_above_right_left() {
        let icon = card(0, 0, 300.0, 300.0);
        let w = 280.0;
        let below = Area {
            x: 300.0,
            y: 316.0 + GAP,
            width: w,
            height: 100.0,
        };
        let above = Area {
            x: 300.0,
            y: 300.0 - GAP - 100.0,
            width: w,
            height: 100.0,
        };
        let right = Area {
            x: 316.0 + GAP,
            y: 300.0,
            width: w,
            height: 100.0,
        };
        let left = Area {
            x: 300.0 - GAP - w,
            y: 300.0,
            width: w,
            height: 100.0,
        };
        // A small block inside each candidate and no other, so blocking one
        // leaves the next free.
        let only = |x: f32, y: f32| Area {
            x,
            y,
            width: 2.0,
            height: 2.0,
        };
        let blocks = [
            only(310.0, 410.0),
            only(310.0, 200.0),
            only(590.0, 350.0),
            only(100.0, 350.0),
        ];
        let candidates = [below, above, right, left];
        for (i, (expected, block)) in candidates.iter().zip(&blocks).enumerate() {
            for (j, other) in candidates.iter().enumerate() {
                assert_eq!(other.overlaps(block), i == j, "block {i} in candidate {j}");
            }
            let mut cards = vec![icon];
            cards.extend(
                blocks[..i]
                    .iter()
                    .enumerate()
                    .map(|(j, a)| fixed(10 + j, 0, *a)),
            );
            let out = lay_out(&[page(0, 0.0, Side::Right)], &cards, NARROW, DOC, tall);
            assert_eq!(place(&out, 0), *expected, "candidate {i}");
        }
    }

    #[test]
    fn a_page_card_with_no_free_candidate_goes_below() {
        let wall = Area {
            x: 0.0,
            y: 0.0,
            width: 1000.0,
            height: 600.0,
        };
        let cards = [card(0, 0, 300.0, 300.0), fixed(1, 0, wall)];
        let out = lay_out(&[page(0, 0.0, Side::Right)], &cards, NARROW, DOC, tall);
        assert_eq!(place(&out, 0).y, wall.bottom() + GAP);
        apart(&out, &cards);
    }

    #[test]
    fn fixed_cards_are_kept_and_avoided() {
        let held = Area {
            x: 710.0,
            y: 90.0,
            width: 280.0,
            height: 120.0,
        };
        let cards = [card(0, 0, 200.0, 100.0), fixed(1, 0, held)];
        for view in [WIDE, NARROW] {
            let out = lay_out(&[page(0, 0.0, Side::Right)], &cards, view, DOC, tall);
            assert_eq!(place(&out, 1), held);
            apart(&out, &cards);
        }
    }

    #[test]
    fn a_page_has_a_margin_with_room_beside_it_on_its_side() {
        assert!(has_margin(&page(0, 0.0, Side::Right), WIDE));
        assert!(!has_margin(&page(0, 0.0, Side::Right), NARROW));
        assert!(
            !has_margin(&page(0, 0.0, Side::Left), WIDE),
            "100 left of it"
        );
    }

    #[test]
    fn a_page_card_near_its_pages_bottom_stays_on_its_page() {
        // Below would run past the page into the next one, whose cards
        // would then depend on whether this page is drawn.
        let cards = [card(0, 0, 300.0, 760.0)];
        let out = lay_out(&[page(0, 0.0, Side::Right)], &cards, NARROW, DOC, tall);
        let at = place(&out, 0);
        assert!(at.bottom() <= PAGE.bottom(), "{at:?} past the page");
        assert_eq!(at.y, 760.0 - GAP - 100.0, "not above its icon");
    }

    /// Nothing can be scrolled to above the first page or below the last.
    #[test]
    fn a_page_card_stays_where_it_can_be_scrolled_to() {
        let last = page(1, 820.0, Side::Right);
        let pages = [page(0, 0.0, Side::Right), last];
        let doc = &Area {
            x: PAGE.x,
            width: PAGE.width,
            ..*DOC
        };
        for x in [300.0, 330.0, 420.0, 560.0] {
            for from_edge in [0.0, 20.0, 64.0, 120.0, 180.0] {
                for (page, y) in [(0, from_edge), (1, last.rect.bottom() - 16.0 - from_edge)] {
                    let cards: Vec<_> = (0..3)
                        .map(|key| card(key, page, x + key as f32 * 30.0, y))
                        .collect();
                    let out = lay_out(&pages, &cards, NARROW, doc, |_, _| 200.0);
                    for (key, at) in &out {
                        assert!(
                            at.y >= doc.y && at.bottom() <= doc.bottom(),
                            "{key} at {x}, {y}: {at:?}"
                        );
                    }
                    apart(&out, &cards);
                }
            }
        }
    }

    /// Generated notes at the end of a document of two pages.
    #[test]
    fn long_notes_at_the_end_stay_on_their_page_while_it_has_room() {
        let last = page(1, 820.0, Side::Right);
        let pages = [page(0, 0.0, Side::Right), last];
        let mut seed: u32 = 482;
        let mut next = |from: f32, to: f32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            from + (to - from) * (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        let mut before = [0; 7];
        for round in 0..200 {
            for (count, before) in before.iter_mut().enumerate().skip(2) {
                let cards: Vec<_> = (0..count)
                    .map(|key| card(key, 1, next(100.0, 680.0), next(1400.0, 1590.0)))
                    .collect();
                let out = lay_out(&pages, &cards, NARROW, DOC, |_, _| 200.0);
                apart(&out, &cards);
                for ((_, at), card) in out.iter().zip(&cards) {
                    assert!(!at.overlaps(&card.icon), "{round}: {at:?}");
                    assert!(at.bottom() <= DOC.bottom(), "{round}: {at:?}");
                }
                *before += usize::from(out.iter().any(|(_, at)| at.y < last.rect.y));
            }
        }
        // Of 200 documents with 2 to 6 notes each; six of them just fit.
        let most = [0, 0, 0, 2, 22];
        let kept = before[2..].iter().zip(&most).all(|(now, most)| now <= most);
        assert!(kept, "{before:?}");
    }

    #[test]
    fn page_cards_stay_within_the_document_width() {
        let cards = [card(0, 0, DOC.right() - 10.0, 300.0)];
        let out = lay_out(&[page(0, 0.0, Side::Right)], &cards, NARROW, DOC, tall);
        assert!(place(&out, 0).right() <= DOC.right());
        assert!(place(&out, 0).x >= DOC.x);
    }

    /// 40 cards over two pages at pseudo-random places, and two fixed.
    fn crowd() -> Vec<LaidCard> {
        let mut seed: u32 = 12345;
        let mut next = move || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        let mut cards: Vec<_> = (0..40)
            .map(|i| {
                let page = i % 2;
                let x = PAGE.x + next() * (PAGE.width - 16.0);
                let y = page as f32 * 820.0 + next() * (PAGE.height - 16.0);
                card(i, page, x, y)
            })
            .collect();
        cards.push(fixed(
            40,
            0,
            Area {
                x: 150.0,
                y: 200.0,
                width: 280.0,
                height: 90.0,
            },
        ));
        cards.push(fixed(
            41,
            1,
            Area {
                x: 710.0,
                y: 900.0,
                width: 280.0,
                height: 90.0,
            },
        ));
        cards
    }

    #[test]
    fn crowded_notes_never_overlap() {
        let cards = crowd();
        let pages = [page(0, 0.0, Side::Right), page(1, 820.0, Side::Right)];
        let height = |key: usize, _: f32| 60.0 + (key % 5) as f32 * 30.0;
        for view in [WIDE, NARROW] {
            let out = lay_out(&pages, &cards, view, DOC, height);
            assert_eq!(out.len(), cards.len());
            apart(&out, &cards);
        }
    }

    #[test]
    fn a_translated_input_gives_a_translated_layout() {
        let cards = crowd();
        let pages = [page(0, 0.0, Side::Right), page(1, 820.0, Side::Right)];
        let moved = |by: f32| -> (Vec<LaidPage>, Vec<LaidCard>) {
            let pages = pages
                .iter()
                .map(|p| LaidPage {
                    rect: Area {
                        y: p.rect.y + by,
                        ..p.rect
                    },
                    ..*p
                })
                .collect();
            let cards = cards
                .iter()
                .map(|c| LaidCard {
                    icon: Area {
                        y: c.icon.y + by,
                        ..c.icon
                    },
                    fixed: c.fixed.map(|f| Area { y: f.y + by, ..f }),
                    ..*c
                })
                .collect();
            (pages, cards)
        };
        for view in [WIDE, NARROW] {
            let before = lay_out(&pages, &cards, view, DOC, tall);
            let (p, c) = moved(300.0);
            let doc = &Area {
                y: DOC.y + 300.0,
                ..*DOC
            };
            let after = lay_out(&p, &c, view, doc, tall);
            for ((k, a), (l, b)) in before.iter().zip(&after) {
                assert_eq!(k, l);
                assert_eq!(a.x, b.x);
                assert!((b.y - a.y - 300.0).abs() < 0.01, "{k}: {a:?} to {b:?}");
            }
        }
    }
}
