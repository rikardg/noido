use noido_engine::LocationMap;

use crate::{DocPoint, Place, RowShape};

/// How many places Back can go to; the oldest go first.
pub const HISTORY_LIMIT: usize = 100;

/// Where the reader was when they jumped away.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    /// Holds on any layout, and is what is saved.
    pub place: Place,
    /// Going there is exact where going to `place` is not: pages of
    /// pictures share one character, and a point beside its page is moved
    /// onto it. Its page holds only as long as the characters are where
    /// they were; `None` for a saved place.
    pub centre: Option<Centre>,
}

/// The centre of the view when the reader jumped away.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Centre {
    /// May be beside its page ([`crate::View::place`]).
    pub point: DocPoint,
    /// The row its page was in. Beside the page, the point holds only in
    /// this row: it says where the reader was on the page next to it, or
    /// in the gap below.
    pub row: RowShape,
}

impl From<Place> for Stop {
    fn from(place: Place) -> Self {
        Self {
            place,
            centre: None,
        }
    }
}

impl Stop {
    /// The point the view goes to, which may be beside its page.
    pub fn point(&self, map: &LocationMap) -> Option<DocPoint> {
        self.centre
            .map(|centre| centre.point)
            .or_else(|| self.place.point(map))
    }
}

/// Stops, the newest last. Their places are apart from the centres, which
/// are not saved.
#[derive(Clone, Debug, Default, PartialEq)]
struct Stops {
    places: Vec<Place>,
    /// As long as `places`.
    centres: Vec<Option<Centre>>,
}

impl Stops {
    /// Saved places, the newest [`HISTORY_LIMIT`] of them.
    fn saved(places: Vec<Place>) -> Self {
        let mut stops = Self {
            centres: vec![None; places.len()],
            places,
        };
        stops.trim();
        stops
    }

    fn trim(&mut self) {
        let extra = self.places.len().saturating_sub(HISTORY_LIMIT);
        self.places.drain(..extra);
        self.centres.drain(..extra);
    }

    fn push(&mut self, stop: Stop) {
        self.places.push(stop.place);
        self.centres.push(stop.centre);
    }

    fn pop(&mut self) -> Option<Stop> {
        Some(Stop {
            place: self.places.pop()?,
            centre: self.centres.pop()?,
        })
    }

    fn clear(&mut self) {
        self.places.clear();
        self.centres.clear();
    }

    /// The newest first.
    fn newest(&self) -> impl Iterator<Item = Stop> {
        let stops = self.places.iter().zip(&self.centres).rev();
        stops.map(|(&place, &centre)| Stop { place, centre })
    }
}

/// The places the reader jumped away from, for Back and Forward. Each entry
/// is where the reader was when they left it, not where a jump landed; the
/// document's zoom and arrangement are not part of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    back: Stops,
    /// The next place Forward goes to is last.
    forward: Stops,
}

impl History {
    /// Restores saved entries, keeping the newest [`HISTORY_LIMIT`] of each.
    pub fn from_parts(back: Vec<Place>, forward: Vec<Place>) -> Self {
        Self {
            back: Stops::saved(back),
            forward: Stops::saved(forward),
        }
    }

    /// The reader jumps away from `here`. Forward is forgotten. Only for a
    /// jump that moved the view ([`crate::View::moves`]): otherwise nothing
    /// was left.
    pub fn leave(&mut self, here: impl Into<Stop>) {
        let here = here.into();
        self.forward.clear();
        if self.back.newest().next() != Some(here) {
            self.back.push(here);
            self.back.trim();
        }
    }

    /// Goes back from `here` with `go`, which says whether it moved the
    /// view. An entry that moves nothing is passed over for the one before
    /// it, so a press is never spent on it. It is kept for Forward, nearer
    /// than `here`: it may move nothing only at this zoom. Forward then
    /// returns to the view at `here`. If no entry moves the view, the
    /// history stays as it was. Returns whether the view moved.
    pub fn back(&mut self, here: impl Into<Stop>, go: impl FnMut(Stop) -> bool) -> bool {
        Self::step(&mut self.back, &mut self.forward, here.into(), go)
    }

    /// As [`Self::back`], to the place Back left; Back then returns to
    /// `here`.
    pub fn forward(&mut self, here: impl Into<Stop>, go: impl FnMut(Stop) -> bool) -> bool {
        Self::step(&mut self.forward, &mut self.back, here.into(), go)
    }

    fn step(from: &mut Stops, to: &mut Stops, here: Stop, go: impl FnMut(Stop) -> bool) -> bool {
        let Some(passed) = from.newest().position(go) else {
            return false;
        };
        to.push(here);
        for stop in (0..passed).map_while(|_| from.pop()) {
            if stop != here {
                to.push(stop);
            }
        }
        from.pop();
        true
    }

    /// Applies `f` to every point on `page`, Back's and Forward's: for a
    /// page that changed shape, so they keep pointing at the same spot.
    /// A character in text is where it was on any shape.
    pub fn map_points(&mut self, page: usize, f: impl Fn(DocPoint) -> DocPoint) {
        for stops in [&mut self.back, &mut self.forward] {
            let places = stops.places.iter_mut().filter_map(|place| match place {
                Place::Point(p) => Some(p),
                Place::Text(_) => None,
            });
            let centres = stops.centres.iter_mut().flatten();
            for p in places.chain(centres.map(|centre| &mut centre.point)) {
                if p.page == page {
                    *p = f(*p);
                }
            }
        }
    }

    /// The characters are on other pages now: only the places still hold.
    pub fn forget_centres(&mut self) {
        self.back.centres.fill(None);
        self.forward.centres.fill(None);
    }

    /// Where Back goes, the nearest first.
    pub fn back_stops(&self) -> impl Iterator<Item = Stop> {
        self.back.newest()
    }

    /// Where Forward goes, the nearest first.
    pub fn forward_stops(&self) -> impl Iterator<Item = Stop> {
        self.forward.newest()
    }

    /// The places Back goes to, the oldest first, to save.
    pub fn back_entries(&self) -> &[Place] {
        &self.back.places
    }

    /// The places Forward goes to, the nearest last, to save.
    pub fn forward_entries(&self) -> &[Place] {
        &self.forward.places
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn map_points_touches_only_that_page() {
        let at = |page, x, y| Place::Point(DocPoint { page, x, y });
        let mut history = History::from_parts(
            vec![at(1, 1.0, 2.0), at(2, 3.0, 4.0)],
            vec![at(1, 5.0, 6.0)],
        );
        history.map_points(1, |p| DocPoint {
            x: p.y,
            y: p.x,
            ..p
        });
        assert_eq!(history.back_entries(), &[at(1, 2.0, 1.0), at(2, 3.0, 4.0)]);
        assert_eq!(history.forward_entries(), &[at(1, 6.0, 5.0)]);
    }

    use super::*;
    use crate::DocPoint;

    fn at(page: usize) -> Place {
        Place::Point(DocPoint {
            page,
            x: 0.0,
            y: 0.0,
        })
    }

    fn text(char: usize) -> Place {
        Place::Text(noido_engine::Location { part: 0, char })
    }

    #[test]
    fn map_points_leaves_text_alone() {
        let mut h = History::from_parts(vec![text(1), at(0)], vec![]);
        h.map_points(0, |p| DocPoint { y: 9.0, ..p });
        assert_eq!(h.back_entries()[0], text(1));
        assert_ne!(h.back_entries()[1], at(0));
    }

    #[test]
    fn leave_twice_at_the_same_text_keeps_one() {
        let mut h = History::default();
        h.leave(text(40));
        h.leave(text(40));
        assert_eq!(h.back_entries(), &[text(40)]);
        assert_eq!(back(&mut h, text(90)), Some(text(40)));
    }

    /// Back from `here`, as if every entry moved the view: where it went.
    fn back(h: &mut History, here: Place) -> Option<Place> {
        let mut to = None;
        h.back(here, |stop| {
            to.replace(stop.centre.map_or(stop.place, |c| Place::Point(c.point)))
                .is_none()
        });
        to
    }

    /// As [`back`], for Forward.
    fn forward(h: &mut History, here: Place) -> Option<Place> {
        let mut to = None;
        h.forward(here, |stop| {
            to.replace(stop.centre.map_or(stop.place, |c| Place::Point(c.point)))
                .is_none()
        });
        to
    }

    /// Text at `char`, with `page` at the centre of the view.
    fn picture(char: usize, page: usize) -> Stop {
        Stop {
            place: text(char),
            centre: Some(Centre {
                point: DocPoint {
                    page,
                    x: 0.0,
                    y: 0.0,
                },
                row: RowShape::default(),
            }),
        }
    }

    #[test]
    fn pictures_at_one_character_are_entries_of_their_own() {
        let mut h = History::default();
        h.leave(picture(40, 2));
        h.leave(picture(40, 3));
        h.leave(picture(40, 3));
        assert_eq!(h.back_entries(), &[text(40), text(40)]);
        assert_eq!(back(&mut h, text(90)), Some(at(3)));
        assert_eq!(back(&mut h, text(40)), Some(at(2)));
    }

    #[test]
    fn a_new_layout_leaves_only_the_characters() {
        let mut h = History::default();
        h.leave(picture(40, 2));
        h.leave(picture(50, 3));
        back(&mut h, text(90));
        h.forget_centres();
        assert_eq!(h.back_stops().next(), Some(text(40).into()));
        assert_eq!(h.forward_stops().next(), Some(text(90).into()));
        assert_eq!(back(&mut h, text(50)), Some(text(40)));
    }

    #[test]
    fn map_points_moves_centres() {
        let mut h = History::default();
        h.leave(picture(40, 2));
        h.map_points(2, |p| DocPoint { page: 7, ..p });
        assert_eq!(back(&mut h, text(90)), Some(at(7)));
    }

    #[test]
    fn an_entry_that_moves_nothing_is_passed_over() {
        let mut h = History::from_parts(vec![at(1), at(3), at(3)], vec![]);
        let not_3 = |stop: Stop| stop.place != at(3);
        assert!(h.back(at(3), not_3));
        assert_eq!(h.back_entries(), &[]);
        assert_eq!(h.forward_entries(), &[at(3)], "once");
    }

    /// Zoomed out, say: zoomed in again they are places of their own.
    #[test]
    fn entries_passed_over_are_kept_for_the_way_back() {
        let mut h = History::from_parts(vec![at(1), at(4), at(5)], vec![at(8)]);
        assert!(h.back(at(6), |stop| stop.place == at(1)));
        assert_eq!(h.back_entries(), &[]);
        assert_eq!(h.forward_entries(), &[at(8), at(6), at(5), at(4)]);
        for (here, to) in [(1, 4), (4, 5), (5, 6), (6, 8)] {
            assert_eq!(forward(&mut h, at(here)), Some(at(to)));
        }
        assert_eq!(h.back_entries(), &[at(1), at(4), at(5), at(6)]);
        assert!(h.back(at(8), |stop| stop.place == at(4)));
        assert_eq!(h.back_entries(), &[at(1)]);
        assert_eq!(h.forward_entries(), &[at(8), at(6), at(5)]);
    }

    #[test]
    fn when_no_entry_moves_the_history_stays() {
        let mut h = History::default();
        h.leave(picture(40, 2));
        h.leave(picture(40, 3));
        h.leave(at(5));
        back(&mut h, at(8));
        let was = h.clone();
        assert!(!h.back(at(4), |_| false));
        assert_eq!(h, was);
        assert!(!h.forward(at(4), |_| false));
        assert_eq!(h, was);
    }

    /// The character and the page of the centre of each, the nearest first.
    fn centred(stops: impl Iterator<Item = Stop>) -> Vec<(Place, Option<usize>)> {
        stops
            .map(|stop| (stop.place, stop.centre.map(|c| c.point.page)))
            .collect()
    }

    #[test]
    fn past_the_limit_each_place_keeps_its_centre() {
        let mut h = History::default();
        for page in 0..HISTORY_LIMIT + 5 {
            h.leave(picture(page, page));
        }
        let last = HISTORY_LIMIT + 4;
        assert_eq!(back(&mut h, text(900)), Some(at(last)));
        h.leave(picture(901, 901));
        let mut pages: Vec<usize> = (5..last).chain([901]).collect();
        pages.reverse();
        let expected: Vec<_> = pages.iter().map(|&p| (text(p), Some(p))).collect();
        assert_eq!(centred(h.back_stops()), expected);
    }

    #[test]
    fn after_a_jump_drops_forward_each_place_keeps_its_centre() {
        let mut h = History::default();
        h.leave(picture(1, 1));
        h.leave(picture(2, 2));
        h.back(picture(3, 3), |_| true);
        h.leave(picture(4, 4));
        h.back(picture(5, 5), |_| true);
        assert_eq!(centred(h.forward_stops()), [(text(5), Some(5))]);
        assert_eq!(centred(h.back_stops()), [(text(1), Some(1))]);
    }

    #[test]
    fn a_stop_s_point_is_its_centre_while_it_has_one() {
        let map = LocationMap::identity();
        let mut stop = picture(40, 2);
        stop.place = at(7);
        assert_eq!(stop.point(&map).map(|p| p.page), Some(2));
        stop.centre = None;
        assert_eq!(stop.point(&map).map(|p| p.page), Some(7));
    }

    #[test]
    fn back_returns_where_you_left() {
        let mut h = History::default();
        h.leave(at(3));
        assert_eq!(back(&mut h, at(40)), Some(at(3)));
    }

    #[test]
    fn forward_returns_where_you_read_on_to() {
        let mut h = History::default();
        h.leave(at(3));
        back(&mut h, at(45));
        assert_eq!(forward(&mut h, at(3)), Some(at(45)));
    }

    #[test]
    fn empty_back_and_forward_do_nothing() {
        let mut h = History::default();
        assert_eq!(back(&mut h, at(1)), None);
        assert_eq!(forward(&mut h, at(1)), None);
        assert_eq!(h, History::default());
    }

    #[test]
    fn a_jump_after_back_drops_forward() {
        let mut h = History::default();
        h.leave(at(3));
        back(&mut h, at(40));
        h.leave(at(3));
        assert_eq!(forward(&mut h, at(8)), None);
    }

    #[test]
    fn the_same_place_left_twice_is_one_entry() {
        let mut h = History::default();
        h.leave(at(3));
        h.leave(at(3));
        assert_eq!(h.back_entries(), &[at(3)]);
    }

    #[test]
    fn at_most_the_limit_going_back() {
        let mut h = History::default();
        for page in 0..HISTORY_LIMIT + 5 {
            h.leave(at(page));
        }
        assert_eq!(h.back_entries().len(), HISTORY_LIMIT);
        assert_eq!(h.back_entries()[0], at(5));
    }

    #[test]
    fn from_parts_keeps_the_newest() {
        let back = (0..HISTORY_LIMIT + 2).map(at).collect();
        let h = History::from_parts(back, vec![at(1)]);
        assert_eq!(h.back_entries()[0], at(2));
        assert_eq!(h.forward_entries(), &[at(1)]);
    }
}
