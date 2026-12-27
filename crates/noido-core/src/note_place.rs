//! The final place of a note's card where that isn't simply where the
//! [layout](crate::note_layout) has it: by its icon in the view, or where it
//! can be written in. Pure, and only about places and sizes: which note a
//! card or an icon belongs to is the window's to know.

use crate::note_layout::Area;

/// Between an icon and the card hanging from it, in points.
pub const CARD_GAP: f32 = 4.0;

/// Where a card is from its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Below,
    Above,
    /// In a view with too little room on either side: at the top, with only
    /// its text over the icon.
    Over,
    /// Where the reader moved it.
    Moved,
}

/// How a card was placed by its icon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hung {
    pub side: Side,
    pub icon: Area,
    pub view: Area,
}

impl Hung {
    /// Whether the icon and the view are still where they were.
    pub fn is_at(&self, icon: &Area, view: &Area) -> bool {
        let same = |a: &Area, b: &Area| {
            let near = |a: f32, b: f32| (a - b).abs() < 0.5;
            near(a.x, b.x)
                && near(a.y, b.y)
                && near(a.right(), b.right())
                && near(a.bottom(), b.bottom())
        };
        same(&self.icon, icon) && same(&self.view, view)
    }
}

/// What a card is placed for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stand {
    /// By its icon, all of it in the view; `peek` if it only shows while the
    /// pointer is near.
    ByIcon { peek: bool },
    /// To be written in, as near as it can be to `at`, where the layout has
    /// it: in a margin, which is clear of its icon, or on its page.
    Written { at: Area, in_margin: bool },
    /// To be written in as near as it can be to `at`, its icon being nowhere
    /// on the screen.
    Held { at: Area },
}

/// A card to place, and what it goes by.
#[derive(Clone, Copy, Debug)]
pub struct Card<'a> {
    pub icon: Area,
    pub width: f32,
    /// Its height where there is room for all of it.
    pub height: f32,
    /// The height of its header and two lines, the least it gets.
    pub least: f32,
    /// How much of `least` the two lines take.
    pub lines: f32,
    /// From the icon's corner to the card's, once the reader has moved it.
    pub offset: Option<[f32; 2]>,
    /// Whether it is as high as its text, rather than as the reader made it.
    pub fits: bool,
    /// The icons that are drawn, which it had better not cover. Its own can be
    /// among them.
    pub icons: &'a [Area],
}

impl Card<'_> {
    /// Where the card goes in `view`, and how it hangs from its icon there;
    /// `last` is how it did when it was last drawn, if it did.
    pub fn place(&self, stand: Stand, last: Option<Hung>, view: &Area) -> (Hung, Area) {
        match stand {
            Stand::ByIcon { peek } => self.by_icon(peek, last, view),
            Stand::Written { at, in_margin } => {
                let to = self.written(&at, in_margin, view);
                (self.hung(Side::Moved, view), to)
            }
            Stand::Held { at } => (self.hung(Side::Moved, view), self.in_reach(&at, view)),
        }
    }

    fn hung(&self, side: Side, view: &Area) -> Hung {
        Hung {
            side,
            icon: self.icon,
            view: *view,
        }
    }

    /// The part of the card at `area` that has its colours and its buttons.
    fn header(&self, area: &Area) -> Area {
        Area {
            height: self.least - self.lines,
            ..*area
        }
    }

    /// Where the reader moved it, or [hanging](Self::hang) from its icon. One
    /// that was moved hangs too while the edge of the view would push it over
    /// its icon, as far to the side as it was moved; and while it is peeked at
    /// where the reader put it over the icon, until the pages move.
    fn by_icon(&self, peek: bool, last: Option<Hung>, view: &Area) -> (Hung, Area) {
        let Self { icon, .. } = self;
        let Some([x, y]) = self.offset else {
            let last = last.filter(|last| last.side != Side::Moved);
            return self.hang(icon.x, last, view);
        };
        let mut own = Area {
            x: icon.x + x,
            y: icon.y + y,
            width: self.width,
            height: self.height,
        };
        // Put above its icon, it doesn't grow down over that with its text.
        let above = icon.y - CARD_GAP - own.y;
        if self.fits && above >= self.least && own.overlaps(icon) {
            own.height = above;
        }
        let height = own.height.min(view.height).max(self.least);
        let kept = kept_in(&Area { height, ..own }, view);
        let was_moved = (kept.x, kept.y) != (own.x, own.y);
        let pushed = kept.overlaps(icon)
            && (peek || !own.overlaps(icon) || self.header(&kept).overlaps(icon) && was_moved);
        let stays = last.is_some_and(|last| last.side != Side::Moved && last.is_at(icon, view));
        if !pushed && !stays {
            return (self.hung(Side::Moved, view), kept);
        }
        // Pushed from the side it was moved to, it stays there if it can.
        let middle = |area: &Area| area.y + area.height / 2.0;
        let last = last.map(|last| match last.side {
            Side::Moved if middle(&own) >= middle(icon) => Hung {
                side: Side::Below,
                ..last
            },
            Side::Moved => Hung {
                side: Side::Above,
                ..last
            },
            _ => last,
        });
        self.hang(kept.x, last, view)
    }

    /// Where the card hangs from its icon, at `x` or as near as it has room
    /// for: off it, so that a click on the icon
    /// hits no button of the card. It is lower than its height where `view`
    /// has no room for all of it, but no lower than `least`. It stays on the
    /// side it was on `last`, or it would jump as it is typed in; once the
    /// icon or the view has moved it goes back below if all of it has room
    /// there, unless it keeps off other `icons` better above.
    fn hang(&self, x: f32, last: Option<Hung>, view: &Area) -> (Hung, Area) {
        let Self {
            icon,
            height,
            least,
            ..
        } = *self;
        let top = (icon.bottom() + CARD_GAP).max(view.y);
        let bottom = (icon.y - CARD_GAP).min(view.bottom());
        let room = |side: Side| match side {
            Side::Below => view.bottom() - top,
            Side::Above => bottom - view.y,
            Side::Over | Side::Moved => 0.0,
        };
        let x = x.min(view.right() - self.width).max(view.x);
        // Where all of it is in view, with no icon under it if it can be, or
        // at least none under its buttons.
        let best = [(Side::Below, top), (Side::Above, bottom - height)]
            .into_iter()
            .filter(|&(side, _)| room(side) >= height)
            .min_by_key(|&(_, y)| {
                let width = self.width;
                let area = Area {
                    x,
                    y,
                    width,
                    height,
                };
                let over = |area: Area| self.icons.iter().any(|icon| area.overlaps(icon));
                (over(self.header(&area)), over(area))
            })
            .map(|(side, _)| side);
        let still = last.is_some_and(|last| last.is_at(&icon, view));
        let roomier = if room(Side::Below) >= room(Side::Above) {
            Side::Below
        } else {
            Side::Above
        };
        let side = (last.map(|last| last.side))
            .filter(|_| still || best != Some(Side::Below))
            .filter(|&side| room(side) >= least)
            .or(best)
            .or_else(|| Some(roomier).filter(|&side| room(side) >= least))
            .unwrap_or(Side::Over);
        let (y, height) = match side {
            Side::Below => (top, height.min(room(side))),
            Side::Above => {
                let height = height.min(room(side));
                (bottom - height, height)
            }
            Side::Over if bottom - view.y >= least - self.lines => {
                (view.y, height.min(view.height).max(least))
            }
            // Cut off by the bottom of the view rather than over the icon.
            Side::Over | Side::Moved => (top, least),
        };
        let area = Area {
            x,
            y,
            width: self.width,
            height,
        };
        (self.hung(side, view), area)
    }

    /// Where the card would be on the `side` it is on, `view` being endless up
    /// and down: the layout keeps other cards clear of that, or they would
    /// move with a scroll.
    pub fn unbounded(&self, side: Option<Side>, view: &Area) -> Area {
        let Self { icon, height, .. } = *self;
        let below = icon.height + CARD_GAP;
        let [x, y] = self.offset.unwrap_or([0.0, below]);
        let y = match side {
            Some(Side::Above) => -CARD_GAP - height,
            Some(Side::Below | Side::Over) => below,
            Some(Side::Moved) | None => y,
        };
        Area {
            x: (icon.x + x).min(view.right() - self.width).max(view.x),
            y: icon.y + y,
            width: self.width,
            height,
        }
    }

    /// `at` moved to where a card can be written in: with all of its width in
    /// `view`, and all of its height if too little shows there for its buttons
    /// and two lines.
    fn in_reach(&self, at: &Area, view: &Area) -> Area {
        let inside = kept_in(at, view);
        let shows = at.bottom().min(view.bottom()) - at.y.max(view.y);
        if shows + 1.0 >= self.least.min(at.height) {
            Area { y: at.y, ..inside }
        } else {
            inside
        }
    }

    /// `at` moved [in reach](Self::in_reach), and with its top in view: the
    /// line being written can be the first, and above the first page nothing
    /// can be scrolled to. Then above or below its icon rather than over it.
    /// Only where the reader put it is its own place, as long as that shows.
    fn written(&self, at: &Area, in_margin: bool, view: &Area) -> Area {
        let mut to = self.in_reach(at, view);
        if to.y < view.y - 0.5 {
            to = kept_in(at, view);
        }
        let Self { icon, .. } = *self;
        let near = |a: f32, b: f32| (a - b).abs() < 1.0;
        let theirs = self
            .offset
            .is_some_and(|[x, y]| near(x, at.x - icon.x) && near(y, at.y - icon.y));
        // Its text can be over the icon if it grew while it was written in.
        let over = if (to.x, to.y) == (at.x, at.y) {
            !theirs && self.header(&to).overlaps(&icon)
        } else {
            to.overlaps(&icon)
        };
        if in_margin || !over {
            return to;
        }
        let moved = Self {
            offset: Some([to.x - icon.x, to.y - icon.y]),
            fits: false,
            ..*self
        };
        let (_, by_icon) = moved.by_icon(true, None, view);
        Area {
            height: to.height,
            ..by_icon
        }
    }
}

/// `area` moved into `view`, its top left corner first.
pub fn kept_in(area: &Area, view: &Area) -> Area {
    Area {
        x: area.x.min(view.right() - area.width).max(view.x),
        y: area.y.min(view.bottom() - area.height).max(view.y),
        ..*area
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ICON_SIZE: f32 = 22.0;
    const LEAST: f32 = 80.0;
    const LINES: f32 = 30.0;
    const VIEW: &Area = &Area {
        x: 0.0,
        y: 0.0,
        width: 800.0,
        height: 600.0,
    };

    fn icon_at(x: f32, y: f32) -> Area {
        Area {
            x,
            y,
            width: ICON_SIZE,
            height: ICON_SIZE,
        }
    }

    fn card(x: f32, y: f32, height: f32) -> Card<'static> {
        Card {
            icon: icon_at(x, y),
            width: 330.0,
            height,
            least: LEAST,
            lines: LINES,
            offset: None,
            fits: false,
            icons: &[],
        }
    }

    fn header(area: &Area) -> Area {
        Area {
            height: LEAST - LINES,
            ..*area
        }
    }

    fn contains(view: &Area, area: &Area) -> bool {
        kept_in(area, view) == *area && area.right() <= view.right()
    }

    const OPEN: Stand = Stand::ByIcon { peek: false };

    fn hung(y: f32, height: f32, last: Option<Side>, view: &Area) -> (Side, Area) {
        let card = card(100.0, y, height);
        let last = last.map(|side| Hung {
            side,
            icon: card.icon,
            view: *view,
        });
        let (hung, area) = card.place(OPEN, last, view);
        (hung.side, area)
    }

    #[test]
    fn a_card_hangs_below_its_icon() {
        let (side, area) = hung(100.0, 200.0, None, VIEW);
        assert_eq!(side, Side::Below);
        assert_eq!((area.x, area.y), (100.0, 100.0 + ICON_SIZE + CARD_GAP));
        assert_eq!((area.width, area.height), (330.0, 200.0));
    }

    #[test]
    fn a_card_above_its_icon_goes_below_once_that_moves_to_where_it_has_room() {
        let at = |y: f32, last| card(100.0, y, 150.0).place(OPEN, last, VIEW).0;
        let above = at(500.0, None);
        assert_eq!(above.side, Side::Above);
        assert_eq!(at(450.0, Some(above)).side, Side::Above);
        assert_eq!(at(400.0, Some(above)).side, Side::Below);
    }

    #[test]
    fn a_card_hangs_above_its_icon_where_there_is_no_room_below() {
        for height in [80.0, 150.0, 200.0] {
            // Below as long as all of it has room there.
            let lowest = 600.0 - height - CARD_GAP - ICON_SIZE;
            let (side, area) = hung(lowest, height, None, VIEW);
            assert_eq!((side, area.bottom()), (Side::Below, 600.0));
            let (side, area) = hung(lowest + 1.0, height, None, VIEW);
            assert_eq!(side, Side::Above);
            assert_eq!(area.bottom(), lowest + 1.0 - CARD_GAP);
            assert_eq!((area.width, area.height), (330.0, height));
        }
    }

    #[test]
    fn a_card_too_high_for_either_side_is_as_high_as_the_roomier_one() {
        let (side, area) = hung(300.0, 700.0, None, VIEW);
        assert_eq!((side, area.y, area.bottom()), (Side::Above, 0.0, 296.0));
        let (side, area) = hung(200.0, 700.0, None, VIEW);
        assert_eq!((side, area.y, area.bottom()), (Side::Below, 226.0, 600.0));
    }

    #[test]
    fn a_growing_card_stays_on_its_side() {
        for (last, y) in [(Side::Below, 490.0), (Side::Above, 90.0)] {
            for height in [80.0, 120.0, 200.0] {
                let (side, area) = hung(y, height, Some(last), VIEW);
                assert_eq!(side, last);
                assert!(contains(VIEW, &area), "{area:?}");
                assert!(!area.overlaps(&icon_at(100.0, y)), "{area:?}");
            }
        }
        // Until it has no room there for two lines.
        assert_eq!(hung(510.0, 200.0, Some(Side::Below), VIEW).0, Side::Above);
        assert_eq!(hung(80.0, 200.0, Some(Side::Above), VIEW).0, Side::Below);
    }

    #[test]
    fn a_card_in_a_low_view_has_only_text_over_its_icon() {
        let low = &Area {
            height: 150.0,
            ..*VIEW
        };
        for y in 0..128 {
            let icon = icon_at(100.0, y as f32);
            let (_, area) = hung(icon.y, 100.0, None, low);
            let header = header(&area);
            assert!(!header.overlaps(&icon), "{area:?} on {icon:?}");
            assert!(contains(low, &header), "{area:?}");
        }
    }

    #[test]
    fn a_card_whose_icon_is_out_of_view_hangs_in_it() {
        for y in [-500.0, -30.0, 610.0, 2000.0] {
            for last in [None, Some(Side::Below), Some(Side::Above)] {
                let (_, area) = hung(y, 200.0, last, VIEW);
                assert!(contains(VIEW, &area), "{y}, {last:?}: {area:?}");
            }
        }
        for x in [-500.0, 780.0, 2000.0] {
            let (_, area) = card(x, 100.0, 200.0).place(OPEN, None, VIEW);
            assert!(contains(VIEW, &area), "{x}: {area:?}");
        }
    }

    fn moved(y: f32, offset: [f32; 2], peek: bool, last: Option<Hung>) -> (Hung, Area) {
        let card = Card {
            offset: Some(offset),
            ..card(300.0, y, 150.0)
        };
        card.place(Stand::ByIcon { peek }, last, VIEW)
    }

    #[test]
    fn a_moved_card_is_where_the_reader_put_it() {
        // Also over its icon, once it isn't only peeked at.
        for offset in [[40.0, -30.0], [-200.0, 60.0], [-250.0, -10.0]] {
            let (hung, area) = moved(200.0, offset, false, None);
            assert_eq!(hung.side, Side::Moved);
            assert_eq!([area.x, area.y], [300.0 + offset[0], 200.0 + offset[1]]);
        }
        let (hung, area) = moved(200.0, [-250.0, -10.0], true, None);
        assert_eq!(hung.side, Side::Below);
        assert_eq!(area.x, 50.0);
    }

    #[test]
    fn a_moved_card_is_pushed_off_its_icon_up_or_down() {
        // The last with its text over the icon, and never its header.
        for offset in [[-200.0, 40.0], [-200.0, -160.0], [-200.0, -120.0]] {
            let mut last = None;
            for y in (0..578).chain((0..578).rev()) {
                let (hung, area) = moved(y as f32, offset, false, last);
                last = Some(hung);
                let icon = icon_at(300.0, y as f32);
                assert!(!header(&area).overlaps(&icon), "{y}: {area:?}");
                assert!(contains(VIEW, &area), "{y}: {area:?}");
                assert_eq!(area.x, 100.0, "{y}");
            }
        }
    }

    /// The reader put its header on the icon, with no button there.
    #[test]
    fn a_moved_card_is_pushed_by_the_edge_off_the_icon_it_was_on() {
        for offset in [[-310.0, -10.0], [-310.0, 5.0]] {
            let (hung, area) = moved(200.0, offset, false, None);
            assert_eq!((hung.side, area.x), (Side::Below, 0.0));
            assert!(!area.overlaps(&icon_at(300.0, 200.0)), "{area:?}");
        }
    }

    #[test]
    fn a_moved_card_larger_than_the_view_is_as_high_as_that() {
        let card = Card {
            offset: Some([60.0, 0.0]),
            ..card(100.0, 200.0, 900.0)
        };
        let (_, area) = card.place(OPEN, None, VIEW);
        assert_eq!((area.y, area.bottom()), (0.0, 600.0));
    }

    #[test]
    fn a_card_is_kept_in_the_view() {
        let corner = Area {
            width: 330.0,
            height: 200.0,
            ..icon_at(780.0, 590.0)
        };
        let area = kept_in(&corner, VIEW);
        assert_eq!((area.right(), area.bottom()), (800.0, 600.0));
    }

    /// Numbers that a seed gives, the same ones each time.
    struct Dice(u32);

    impl Dice {
        fn between(&mut self, from: f32, to: f32) -> f32 {
            self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12345);
            from + (to - from) * (self.0 >> 8) as f32 / (1u32 << 24) as f32
        }
    }

    /// A view, and the icons of notes near each other in it. The card is that
    /// of the first.
    fn neighbours(dice: &mut Dice) -> (Area, Vec<Area>, Card<'static>) {
        let view = Area {
            x: 0.0,
            y: 40.0,
            width: dice.between(400.0, 1000.0),
            height: dice.between(250.0, 1000.0),
        };
        let x = dice.between(0.0, view.width - ICON_SIZE);
        let y = dice.between(view.y, view.bottom() - ICON_SIZE);
        let mut icons = vec![icon_at(x, y)];
        for _ in 0..1 + dice.between(0.0, 3.0) as usize {
            let dx = dice.between(-300.0, 300.0);
            icons.push(icon_at(x + dx, y + dice.between(-150.0, 150.0)));
        }
        (view, icons, card(x, y, dice.between(LEAST, 200.0)))
    }

    #[test]
    fn a_card_covers_no_other_icon_if_it_is_clear_of_them_on_the_other_side() {
        let mut dice = Dice(482);
        let (mut covering, mut buttons) = (0, 0);
        for round in 0..2000 {
            let (view, icons, card) = neighbours(&mut dice);
            let card = Card {
                icons: &icons,
                ..card
            };
            let (_, area) = card.place(OPEN, None, &view);
            let name = format!("{round}: {area:?} in {view:?}, {icons:?}");
            let on = |area: &Area| icons[1..].iter().any(|icon| area.overlaps(icon));
            assert!(!area.overlaps(&card.icon) || view.height < 300.0, "{name}");
            assert!(!header(&area).overlaps(&card.icon), "{name}");
            assert!(area.height >= LEAST && area.y >= view.y, "{name}");
            covering += usize::from(on(&area));
            buttons += usize::from(on(&header(&area)));
            for y in [
                card.icon.bottom() + CARD_GAP,
                card.icon.y - CARD_GAP - card.height,
            ] {
                let side = Area {
                    y,
                    height: card.height,
                    ..area
                };
                let whole = y >= view.y && side.bottom() <= view.bottom();
                assert!(!whole || on(&side) || !on(&area), "{name}");
                let clear = whole && !on(&header(&side));
                assert!(!clear || !on(&header(&area)), "{name}");
            }
        }
        // Below their icons where there is room, 861 do and 447 with a button.
        assert!(covering <= 578 && buttons <= 249, "{covering}, {buttons}");
    }

    #[test]
    fn a_card_near_others_changes_sides_once_as_the_pages_scroll() {
        let mut dice = Dice(4820);
        for round in 0..200 {
            let (view, icons, card) = neighbours(&mut dice);
            for down in [true, false] {
                let mut last: Option<Hung> = None;
                let mut changes = 0;
                let steps = (view.height - ICON_SIZE) as usize;
                for step in 0..steps {
                    let to = if down { step } else { steps - step };
                    let by = view.y + to as f32 - card.icon.y;
                    let shifted = |a: &Area| Area { y: a.y + by, ..*a };
                    let icons: Vec<Area> = icons.iter().map(shifted).collect();
                    let card = Card {
                        icon: icons[0],
                        icons: &icons,
                        ..card
                    };
                    let (hung, _) = card.place(OPEN, last, &view);
                    changes += usize::from(last.is_some_and(|last| last.side != hung.side));
                    last = Some(hung);
                    // Typed in, it stays there.
                    let typed = Card {
                        height: card.height + 50.0,
                        ..card
                    };
                    assert_eq!(typed.place(OPEN, last, &view).0.side, hung.side);
                }
                let most = if view.height < 2.0 * LEAST + 50.0 {
                    2
                } else {
                    1
                };
                assert!(changes <= most, "{round}, {down}: {changes} in {view:?}");
            }
        }
    }

    /// Another icon beside it on its side is no reason to, though the other
    /// side has become clear.
    #[test]
    fn a_card_only_changes_sides_as_the_pages_scroll_when_it_has_to() {
        let mut dice = Dice(4821);
        let (mut changed, mut kept) = (0, 0);
        for round in 0..2000 {
            let (view, icons, card) = neighbours(&mut dice);
            let at = |by: f32, last| {
                let shifted = |a: &Area| Area { y: a.y + by, ..*a };
                let icons: Vec<Area> = icons.iter().map(shifted).collect();
                let card = Card {
                    icon: icons[0],
                    icons: &icons,
                    ..card
                };
                card.place(OPEN, last, &view).0
            };
            let last = at(0.0, None);
            let by = dice.between(view.y, view.bottom() - ICON_SIZE) - card.icon.y;
            let hung = at(by, Some(last));
            let below = view.bottom() - hung.icon.bottom() - CARD_GAP;
            let above = hung.icon.y - CARD_GAP - view.y;
            let too_little = match last.side {
                Side::Below => below < LEAST,
                Side::Above => above < LEAST,
                _ => true,
            };
            if last.side == hung.side {
                assert!(!too_little || last.side == Side::Over, "{round}");
                kept += usize::from(at(by, None).side != hung.side);
            } else {
                changed += 1;
                let fits_below = hung.side == Side::Below && below >= card.height;
                assert!(too_little || fits_below, "{round}: {last:?}, {hung:?}");
            }
        }
        assert!(changed > 100 && kept > 100, "{changed}, {kept}");
    }

    #[test]
    fn a_card_moved_above_its_icon_grows_no_further_than_that() {
        let area = |height: f32, y: f32, fits: bool| {
            let card = Card {
                offset: Some([-200.0, y]),
                fits,
                ..card(300.0, 300.0, height)
            };
            card.place(OPEN, None, VIEW).1
        };
        assert_eq!(area(90.0, -100.0, true).bottom(), 290.0);
        let grown = area(200.0, -100.0, true);
        assert_eq!((grown.y, grown.bottom()), (200.0, 300.0 - CARD_GAP));
        // Unless the reader made it that high, or put it too near.
        assert_eq!(area(200.0, -100.0, false).height, 200.0);
        assert_eq!(area(200.0, -70.0, true).height, 200.0);
    }

    /// Where a card of the layout's goes to be written in; the icon is at
    /// (300, `y`), and the card at `at` and 150 high.
    fn written(y: f32, at: [f32; 2], offset: Option<[f32; 2]>, in_margin: bool) -> Area {
        let card = Card {
            offset,
            ..card(300.0, y, 150.0)
        };
        let at = Area {
            x: at[0],
            y: at[1],
            width: card.width,
            height: card.height,
        };
        let (_, area) = card.place(Stand::Written { at, in_margin }, None, VIEW);
        assert_eq!((area.width, area.height), (at.width, at.height));
        area
    }

    #[test]
    fn a_card_written_in_only_moves_where_it_shows_too_little() {
        // Its last lines are past the bottom of the view.
        assert_eq!(written(470.0, [300.0, 500.0], None, false).y, 500.0);
        // The header and one line show; and the first line doesn't.
        assert_eq!(written(300.0, [300.0, 540.0], None, false).y, 450.0);
        assert_eq!(written(300.0, [300.0, -20.0], None, false).y, 0.0);
    }

    #[test]
    fn a_card_written_in_goes_beside_its_icon_rather_than_over_it() {
        // In the view it would be over its icon.
        let area = written(560.0, [300.0, 586.0], None, false);
        assert_eq!(area.bottom(), 560.0 - CARD_GAP);
        // A margin is clear of the icon.
        assert_eq!(written(560.0, [300.0, 586.0], None, true).y, 450.0);
        // Its header is where the reader put it, and otherwise isn't.
        let over = [100.0, 290.0];
        assert_eq!(written(300.0, over, Some([-200.0, -10.0]), false).y, 290.0);
        assert_eq!(written(300.0, over, None, false).y, 326.0);
    }

    #[test]
    fn a_card_is_held_in_reach_wherever_its_icon_was() {
        let card = card(300.0, 560.0, 150.0);
        let at = Area {
            width: card.width,
            height: card.height,
            ..icon_at(600.0, 586.0)
        };
        let (_, area) = card.place(Stand::Held { at }, None, VIEW);
        assert_eq!((area.x, area.y), (470.0, 450.0));
        let at = Area { y: -20.0, ..at };
        let (_, area) = card.place(Stand::Held { at }, None, VIEW);
        assert_eq!((area.x, area.y), (470.0, -20.0));
    }
}
