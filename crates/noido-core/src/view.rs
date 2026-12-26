use std::collections::HashMap;
use std::ops::Range;

use noido_engine::{Destination, Location, LocationMap, PageStep, Size};

use crate::layout::FIT_NOISE;
use crate::{
    Action, Centre, Defaults, DocPoint, Layout, LayoutMode, Place, StartZoom, Stop, scroll_bars,
    scroll_target,
};

/// Smallest and largest zoom, in UI points per PDF point.
pub const MIN_ZOOM: f32 = 0.1;
pub const MAX_ZOOM: f32 = 4.0;
/// Factor per keyboard zoom step.
pub const ZOOM_STEP: f32 = 1.25;
/// How far the arrow keys scroll, in points: egui's scroll per mouse wheel
/// line on native.
pub const SCROLL_STEP: f32 = 40.0;

/// How the pages are laid out: one page or a spread, in a continuous strip
/// or one screenful at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewMode {
    /// Two pages side by side.
    pub dual: bool,
    /// All pages in one scrolling strip, rather than one spread at a time.
    pub continuous: bool,
}

impl ViewMode {
    /// The four modes, paged before continuous and single before spread:
    /// the order the page menu's row shows them.
    pub const ALL: [ViewMode; 4] = [
        ViewMode {
            dual: false,
            continuous: false,
        },
        ViewMode {
            dual: true,
            continuous: false,
        },
        ViewMode {
            dual: false,
            continuous: true,
        },
        ViewMode {
            dual: true,
            continuous: true,
        },
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomMode {
    /// Pages fill the viewport width.
    FitWidth,
    /// The page at the viewport centre fits the viewport.
    FitPage,
    /// A fixed scale set by zooming.
    Custom,
}

/// What is remembered about a view between runs: zoom, arrangement and the
/// document point at the viewport centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewState {
    pub zoom: ZoomMode,
    /// The scale; only used to restore custom zoom (fit modes refit).
    pub scale: f32,
    pub continuous: bool,
    pub dual: bool,
    /// Dual mode's pairing: see [`LayoutMode::odd_left`].
    pub odd_left: bool,
    /// No gap between pages.
    pub gapless: bool,
    pub centre: DocPoint,
}

/// Where a view of text that reflows was, beside its [`ViewState`]: the
/// first character in view, and the layout it was laid out in. Its centre
/// point holds only in the same layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewAnchor {
    pub at: Location,
    /// The layout settings' key; `None` for a layout without settings.
    pub layout: Option<String>,
}

/// Offset distance, in UI points, within which the view counts as being at
/// the top or bottom edge.
const EDGE_EPSILON: f32 = 0.5;

/// Offset distance, in UI points, within which the view counts as not having
/// moved. The frontend scrolls to the offset it is given on a grid of its
/// own (egui's is 1/32 of a point), so what it hands back differs by less
/// than this.
pub const OFFSET_EPSILON: f32 = 0.5;

/// A place waiting for the first non-empty viewport: a point for the
/// viewport's centre, or a line's top for a height below its top.
#[derive(Clone, Debug, PartialEq)]
struct Pending {
    point: DocPoint,
    /// UI points below the viewport's top; `None` centres the point.
    height: Option<f32>,
    /// The saved centre and anchor it was restored from, saved again as
    /// they are while it waits: without a viewport there is no scale to
    /// say where a line at a height leaves the centre.
    saved: Option<(DocPoint, Option<ViewAnchor>)>,
}

/// The place kept by the last [`View::reflow`], or gone to by
/// [`View::go_to_text`]. The reader going anywhere lets go of it, also where
/// that moves nothing: it is another place that they want then.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    at: Location,
    /// How far below the viewport's top its line was.
    height: f32,
    /// The first character in view once it was placed. Another one there
    /// means that the view shows something else since, by a zoom, say.
    first: Location,
}

/// What the reader sees: page arrangement, zoom, viewport size and scroll
/// position. Scale changes keep an anchor point of the document still on screen.
pub struct View {
    layout: Layout,
    mode: ZoomMode,
    viewport: (f32, f32),
    offset: (f32, f32),
    /// A restored place waiting for the first non-empty viewport.
    pending: Option<Pending>,
    /// The old view's edge after a PageUp/PageDown scroll: where the
    /// reader goes on reading.
    screen_edge: Option<DocPoint>,
    held: Option<Held>,
}

impl View {
    pub fn new(page_sizes: Vec<Size>) -> Self {
        Self::with_defaults(page_sizes, &Defaults::default())
    }

    /// A view of a document with no saved state, at its top.
    pub fn with_defaults(page_sizes: Vec<Size>, defaults: &Defaults) -> Self {
        let has_pages = !page_sizes.is_empty();
        let mut view = Self {
            layout: Layout::new(page_sizes),
            mode: match defaults.zoom {
                StartZoom::FitWidth => ZoomMode::FitWidth,
                StartZoom::FitPage => ZoomMode::FitPage,
                StartZoom::Fixed => ZoomMode::Custom,
            },
            viewport: (0.0, 0.0),
            offset: (0.0, 0.0),
            pending: None,
            screen_edge: None,
            held: None,
        };
        view.layout.set_mode(LayoutMode {
            dual: defaults.dual,
            odd_left: defaults.odd_left,
            paged: (!defaults.continuous && has_pages).then_some(0),
            gapless: defaults.gapless,
        });
        let scale = match defaults.zoom {
            StartZoom::Fixed => defaults.fixed_scale(),
            _ => view.fit_scale(view.mode),
        };
        view.layout.arrange(scale, 0.0, 0.0);
        view
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn mode(&self) -> ZoomMode {
        self.mode
    }

    /// All pages in one scrolling strip, as opposed to one spread at a time.
    pub fn continuous(&self) -> bool {
        self.layout.mode().paged.is_none()
    }

    /// Two-page spreads.
    pub fn dual(&self) -> bool {
        self.layout.mode().dual
    }

    /// How the pages are laid out.
    pub fn view_mode(&self) -> ViewMode {
        ViewMode {
            dual: self.dual(),
            continuous: self.continuous(),
        }
    }

    /// Lays the pages out the way `mode` says, keeping the reader's place.
    pub fn set_view_mode(&mut self, mode: ViewMode) {
        let (odd_left, gapless) = (self.odd_left(), self.gapless());
        self.switch_mode(mode.dual, odd_left, mode.continuous, gapless);
    }

    /// Dual mode's pairing: see [`LayoutMode::odd_left`].
    pub fn odd_left(&self) -> bool {
        self.layout.mode().odd_left
    }

    /// No gap between pages.
    pub fn gapless(&self) -> bool {
        self.layout.mode().gapless
    }

    /// The spread shown in paged mode.
    pub fn current_spread(&self) -> Option<usize> {
        self.layout.mode().paged
    }

    pub fn scale(&self) -> f32 {
        self.layout.scale()
    }

    /// The content point at the viewport's top-left.
    pub fn offset(&self) -> (f32, f32) {
        self.offset
    }

    /// The last real size, or (0, 0) before the first one.
    pub fn viewport_size(&self) -> (f32, f32) {
        self.viewport
    }

    /// The content's (width, height) if the viewport were `width` × `height`;
    /// the view itself is left as it is.
    pub fn content_size_at(&self, width: f32, height: f32) -> (f32, f32) {
        let scale = self.fit_scale_in(self.mode, self.fit_spread(), (width, height));
        let mut layout = self.layout.clone();
        layout.arrange(scale, width, height);
        (layout.content_width(), layout.content_height())
    }

    /// The scales the spreads are shown at in an `outer` (width, height)
    /// area, where a scroll bar takes `bar` of the room, or none with `None`.
    pub fn spread_scales(&self, outer: (f32, f32), bar: Option<f32>) -> SpreadScales<'_> {
        SpreadScales {
            view: self,
            outer,
            bar,
            layout: None,
            widths: Vec::new(),
            known: HashMap::new(),
        }
    }

    /// Resizes the viewport, refitting in fit modes and keeping the document
    /// point at the centre in place. A size with no room — a hidden window,
    /// a page area squeezed to nothing — or one that isn't finite is no
    /// viewport: the last real size and the reader's place stay.
    pub fn set_viewport_size(&mut self, width: f32, height: f32) {
        if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
            return;
        }
        if (width, height) == self.viewport {
            return;
        }
        let old_centre = self.centre();
        let never_sized = self.viewport.0 <= 0.0 || self.viewport.1 <= 0.0;
        self.viewport = (width, height);
        let scale = self.fit_scale(self.mode);
        if never_sized && self.pending.is_some() {
            self.place_pending();
        } else if never_sized {
            // Nothing was on screen yet: start at the top.
            self.layout.arrange(scale, width, height);
            self.clamp_offset();
        } else {
            self.rescale(scale, old_centre, self.centre());
        }
    }

    /// The page at the viewport centre; `None` with zero pages.
    pub fn centre_page(&self) -> Option<usize> {
        self.place().map(|point| point.page)
    }

    /// The document point at the viewport centre; `None` with zero pages.
    pub fn place(&self) -> Option<DocPoint> {
        if self.layout.page_count() == 0 {
            return None;
        }
        let (cx, cy) = self.centre();
        Some(
            self.pending
                .as_ref()
                .map(|p| p.point)
                .or_else(|| {
                    self.layout
                        .doc_point(self.offset.0 + cx, self.offset.1 + cy)
                })
                .unwrap_or(DocPoint {
                    page: 0,
                    x: 0.0,
                    y: 0.0,
                }),
        )
    }

    /// The point the outline's current entry is measured from. One page per
    /// row: [`View::place`]. In two-page mode the whole spread counts, so
    /// it is the centre's height on the spread's last page. A `chosen`
    /// page (a jump's target) on another spread gives that page's top
    /// instead, clamped to the document; on the same spread it changes
    /// nothing. `None` with zero pages.
    pub fn reading_point(&self, chosen: Option<usize>) -> Option<DocPoint> {
        let place = self.place()?;
        let layout = &self.layout;
        let spread = layout.spread_of(place.page);
        if let Some(page) = chosen.map(|c| c.min(layout.page_count() - 1))
            && layout.spread_of(page) != spread
        {
            return Some(DocPoint {
                page,
                x: 0.0,
                y: 0.0,
            });
        }
        let Some(last) = layout.spread_pages(spread).end.checked_sub(1) else {
            return Some(place);
        };
        if last <= place.page {
            return Some(place);
        }
        let (x, y) = layout.content_point(place)?;
        let rect = layout.page_rect(last)?;
        let scale = layout.scale();
        Some(DocPoint {
            page: last,
            x: (x - rect.x) / scale,
            y: (y - rect.y) / scale,
        })
    }

    /// The pages a view restored to `point` would show: the band a history
    /// target's renders are kept for. In a paged layout the point's page has
    /// no place unless its spread is the one shown, and its spread is all a
    /// restore there shows.
    pub fn band_around(&self, point: &DocPoint) -> Range<usize> {
        let Some(point) = self.clamped_point(point) else {
            return 0..0;
        };
        // A continuous fit-page layout re-fits to the target's own page when
        // it restores, so measure on one that has.
        if self.continuous()
            && self.mode == ZoomMode::FitPage
            && self.viewport.0 > 0.0
            && self.viewport.1 > 0.0
        {
            let mut layout = self.layout.clone();
            let scale = self.fit_scale_for(self.mode, layout.spread_of(point.page));
            layout.arrange(scale, self.viewport.0, self.viewport.1);
            return self.band_in(&layout, point);
        }
        self.band_in(&self.layout, point)
    }

    /// The band around `point` in `layout`: the pages a viewport centred
    /// there and clamped to the document shows, with the point's spread.
    fn band_in(&self, layout: &Layout, point: DocPoint) -> Range<usize> {
        let spread = layout.spread_pages(layout.spread_of(point.page));
        let Some((_, y)) = layout.content_point(point) else {
            return spread;
        };
        // The restore centres the point and clamps the offset to the
        // document; the band is what that leaves on screen.
        let half = self.viewport.1 / 2.0;
        let max = (layout.content_height() - self.viewport.1).max(0.0);
        let top = (y - half).clamp(0.0, max);
        let band = layout.visible_pages(top, top + self.viewport.1);
        band.start.min(spread.start)..band.end.max(spread.end)
    }

    /// A snapshot to restore in a later run; `None` with zero pages. A
    /// place restored by [`View::restore_in`] and still waiting for a
    /// viewport gives the centre it was restored from.
    pub fn state(&self) -> Option<ViewState> {
        let mut centre = self.place()?;
        if let Some((saved, _)) = self.pending.as_ref().and_then(|p| p.saved.as_ref()) {
            centre = *saved;
        }
        Some(ViewState {
            zoom: self.mode,
            scale: self.scale(),
            continuous: self.continuous(),
            dual: self.dual(),
            odd_left: self.layout.mode().odd_left,
            gapless: self.gapless(),
            centre,
        })
    }

    /// Restores a snapshot from [`View::state`], clamped to this document.
    /// The centre point is placed now, or on the first non-empty viewport.
    pub fn restore(&mut self, state: &ViewState) {
        if self.layout.page_count() == 0 {
            return;
        }
        self.layout.set_mode(LayoutMode {
            dual: state.dual,
            odd_left: state.odd_left,
            // A placeholder to mark paged; `restore_place` picks the spread.
            paged: (!state.continuous).then_some(0),
            gapless: state.gapless,
        });
        self.mode = state.zoom;
        if state.zoom == ZoomMode::Custom {
            let scale = if state.scale.is_finite() {
                state.scale.clamp(MIN_ZOOM, MAX_ZOOM)
            } else {
                1.0
            };
            self.layout.arrange(scale, self.viewport.0, self.viewport.1);
        }
        self.restore_place(&state.centre);
    }

    /// Restores a snapshot with its anchor, for the document laid out as
    /// `layout` with characters where `map` says: the centre point if it
    /// was saved in this layout and its page is still there, otherwise the
    /// anchor's line at the top of the view. Without an anchor, as
    /// [`View::restore`].
    pub fn restore_in(
        &mut self,
        state: &ViewState,
        anchor: Option<&ViewAnchor>,
        layout: Option<&str>,
        map: &LocationMap,
    ) {
        self.restore(state);
        if let Some(anchor) = anchor
            && (anchor.layout.as_deref() != layout || state.centre.page >= self.layout.page_count())
        {
            self.go_to_place(&Place::Text(anchor.at), map);
        }
        if let Some(pending) = &mut self.pending {
            pending.saved = Some((state.centre, anchor.cloned()));
        }
    }

    /// Whether a place restored by [`View::restore_in`] still waits for a
    /// viewport: [`View::state`] and [`View::anchor`] then give what it
    /// was restored from, to restore again in another layout.
    pub fn waits_to_restore(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.saved.is_some())
    }

    /// The anchor to save beside [`View::state`] in text that reflows,
    /// laid out as `layout`; `None` on fixed pages. A place restored by
    /// [`View::restore_in`] and still waiting for a viewport gives the
    /// anchor it was restored from.
    pub fn anchor(&self, map: &LocationMap, layout: Option<&str>) -> Option<ViewAnchor> {
        if let Some((_, saved)) = self.pending.as_ref().and_then(|p| p.saved.as_ref()) {
            return saved.clone();
        }
        match self.here(map)? {
            Place::Text(at) => Some(ViewAnchor {
                at,
                layout: layout.map(str::to_owned),
            }),
            Place::Point(_) => None,
        }
    }

    /// Restores just the place, keeping the current zoom and arrangement.
    /// The point is clamped as [`View::restore`] clamps one, and placed now,
    /// or on the first non-empty viewport.
    pub fn restore_place(&mut self, point: &DocPoint) {
        let Some(centre) = self.clamped_point(point) else {
            return;
        };
        self.held = None;
        if let Some(spread) = (!self.continuous()).then(|| self.layout.spread_of(centre.page)) {
            self.layout.set_mode(LayoutMode {
                paged: Some(spread),
                ..self.layout.mode()
            });
        }
        self.pending = Some(Pending {
            point: centre,
            height: None,
            saved: None,
        });
        if self.viewport.0 > 0.0 && self.viewport.1 > 0.0 {
            self.place_pending();
        }
    }

    /// Where the reader is: the centre point on fixed pages, the first
    /// character in view in text that reflows. `None` with zero pages.
    pub fn here(&self, map: &LocationMap) -> Option<Place> {
        if !map.reflows() {
            return self.place().map(Place::Point);
        }
        self.reading_anchor(map)
            .or_else(|| self.pending_text(map))
            .map(|(at, _)| Place::Text(at))
            // A page without text, with none before it (a cover): its point.
            .or_else(|| self.place().map(Place::Point))
    }

    /// Where the reader is, for the history: [`View::here`], and the centre
    /// of the view.
    pub fn stop(&self, map: &LocationMap) -> Option<Stop> {
        Some(Stop {
            place: self.here(map)?,
            centre: self.place().map(|point| Centre {
                point,
                row: self.layout.row_shape(point.page),
            }),
        })
    }

    /// Goes to where the reader was at `stop`. A centre beside its page is
    /// exact only in the row it was left in; in another it goes to the
    /// nearest point of the page, as the saved place does. Without a centre,
    /// or its page, as [`View::go_to_place`].
    pub fn go_to_stop(&mut self, stop: &Stop, map: &LocationMap) {
        match stop.centre {
            Some(Centre { point, row }) if point.page < self.layout.page_count() => {
                if row == self.layout.row_shape(point.page) {
                    self.place_at(point, None);
                } else {
                    self.restore_place(&point);
                }
            }
            _ => self.go_to_place(&stop.place, map),
        }
    }

    /// Does `go` and says whether it moved what is on screen: to another
    /// spread or scale, or by more than [`OFFSET_EPSILON`]. Without a viewport
    /// nothing is on screen, and the place waiting for one counts. Not told
    /// from [`View::here`]: many views can show one character first.
    pub fn moves(&mut self, go: impl FnOnce(&mut View)) -> bool {
        let shown = |view: &View| {
            (
                (view.current_spread(), view.scale()),
                view.offset,
                view.place(),
            )
        };
        let (old_arranged, (old_x, old_y), old_place) = shown(self);
        go(self);
        let (arranged, (x, y), place) = shown(self);
        if self.viewport.0 <= 0.0 || self.viewport.1 <= 0.0 {
            return place != old_place;
        }
        arranged != old_arranged
            || (x - old_x).abs() > OFFSET_EPSILON
            || (y - old_y).abs() > OFFSET_EPSILON
    }

    /// [`View::first_in_view`], or with no text in view (the blank foot of
    /// the last page, say) the last line above it, for the top.
    fn reading_anchor(&self, map: &LocationMap) -> Option<(Location, f32)> {
        self.first_in_view(map).or_else(|| {
            let scale = self.layout.scale();
            if !map.reflows() || self.viewport.1 <= 0.0 || scale <= 0.0 {
                return None;
            }
            let bottom = self.offset.1 + self.viewport.1;
            let end = self.layout.visible_pages(self.offset.1, bottom).end;
            (0..end).rev().find_map(|page| {
                let rect = self.layout.page_rect(page)?;
                let (at, _) = map.last_before(page, (bottom - rect.y) / scale)?;
                Some((at, 0.0))
            })
        })
    }

    /// The first character in view, in reading order (top to bottom, the
    /// left page of a spread before the right), and how far below the
    /// viewport's top its line's top is, in UI points: negative for a line
    /// cut at the top. `None` on fixed pages, or with nothing in view.
    pub fn first_in_view(&self, map: &LocationMap) -> Option<(Location, f32)> {
        if !map.reflows() || self.viewport.0 <= 0.0 || self.viewport.1 <= 0.0 {
            return None;
        }
        let scale = self.layout.scale();
        if scale <= 0.0 {
            return None;
        }
        let (top, bottom) = (self.offset.1, self.offset.1 + self.viewport.1);
        self.layout.visible_pages(top, bottom).find_map(|page| {
            let rect = self.layout.page_rect(page)?;
            // A line whose bottom is at the top, give or take float
            // noise, is out of view.
            let from = (top + EDGE_EPSILON - rect.y) / scale;
            let (at, line_top) = map.first_from(page, from)?;
            let y = rect.y + line_top * scale;
            (y < bottom).then_some((at, y - top))
        })
    }

    /// The pending place as a character and its height, for a view that
    /// has no viewport yet: the first line from the pending point down, at
    /// the height it waits for (the top for a centred point).
    fn pending_text(&self, map: &LocationMap) -> Option<(Location, f32)> {
        let pending = self.pending.as_ref()?;
        let (at, _) = map.first_from(pending.point.page, pending.point.y)?;
        Some((at, pending.height.unwrap_or(0.0)))
    }

    /// Lays the document out again on new pages (`sizes`, with `new` where
    /// the characters are now), keeping the first character in view at
    /// its height on screen if the new layout allows, at the top of the
    /// view otherwise. `old` is where the characters were.
    ///
    /// Reflowed again before the reader has gone anywhere, it keeps the same
    /// character as before: the first in view now is an earlier one when a
    /// line or a page of the new layout starts before it, and layouts in a
    /// row would walk backwards through the text.
    pub fn reflow(&mut self, sizes: Vec<Size>, old: &LocationMap, new: &LocationMap) {
        let first = |view: &View, map| view.reading_anchor(map).or_else(|| view.pending_text(map));
        let anchor = first(self, old).map(|(at, height)| match self.held {
            Some(held) if held.first == at => (held.at, held.height),
            _ => (at, height),
        });
        self.pending = None;
        self.layout.replace_pages(sizes);
        match anchor.and_then(|(at, height)| Some((Place::Text(at).point(new)?, height))) {
            Some((point, height)) => self.wait_for(point, Some(height)),
            None => {
                let scale = self.fit_scale(self.mode);
                self.layout.arrange(scale, self.viewport.0, self.viewport.1);
                self.clamp_offset();
            }
        }
        self.held = anchor
            .zip(first(self, new))
            .map(|((at, height), (first, _))| Held { at, height, first });
    }

    /// Goes to `place`: as [`View::restore_place`] for a point, its line
    /// at the top of the view for a character.
    pub fn go_to_place(&mut self, place: &Place, map: &LocationMap) {
        match place {
            Place::Point(point) => self.restore_place(point),
            Place::Text(_) => {
                if let Some(point) = place.point(map) {
                    self.wait_for(point, Some(0.0));
                }
            }
        }
    }

    /// Goes where a link to the character `at` goes, `page` being the page
    /// it was on when the link was made. If it is the first on that page
    /// here too, the page is shown as [`View::go_to_page`] shows it, also
    /// when a page before it has the same character (a picture has none of
    /// its own). Otherwise its line goes to the top of the view, or without
    /// such a character, the view to `page`. Returns the page gone to;
    /// `None` with zero pages.
    ///
    /// The next [`View::reflow`] keeps this character if the reader hasn't
    /// moved by then, whatever is first in view.
    pub fn go_to_text(&mut self, page: usize, at: Location, map: &LocationMap) -> Option<usize> {
        let last = self.layout.page_count().checked_sub(1)?;
        let first_on_page = map.runs_on(page).next().map(|(_, run)| run);
        let to = match first_on_page.filter(|run| run.start == at) {
            Some(run) => {
                self.go_to_page(page);
                Some((page, run.top))
            }
            None => {
                let line = map.line(at).map(|(page, run)| (page, run.top));
                if line.is_some() {
                    self.go_to_place(&Place::Text(at), map);
                }
                line
            }
        };
        let Some((page, y)) = to else {
            let page = page.min(last);
            self.go_to_page(page);
            return Some(page);
        };
        let height = (self.layout)
            .content_point(DocPoint { page, x: 0.0, y })
            .map(|(_, y)| y - self.offset.1);
        self.held = height
            .zip(self.first_in_view(map))
            .map(|(height, (first, _))| Held { at, height, first });
        Some(page)
    }

    /// The character the next [`View::reflow`] keeps, if the reader hasn't
    /// gone anywhere by then.
    #[cfg(test)]
    pub(crate) fn held_character(&self) -> Option<Location> {
        self.held.map(|held| held.at)
    }

    /// Puts `point` at `height` below the viewport's top (centred for
    /// `None`), showing its spread in paged mode: now, or on the first
    /// non-empty viewport.
    fn wait_for(&mut self, point: DocPoint, height: Option<f32>) {
        if let Some(point) = self.clamped_point(&point) {
            self.place_at(point, height);
        }
    }

    /// As [`View::wait_for`], for a point that needs no clamping.
    fn place_at(&mut self, point: DocPoint, height: Option<f32>) {
        self.held = None;
        if !self.continuous() {
            self.layout.set_mode(LayoutMode {
                paged: Some(self.layout.spread_of(point.page)),
                ..self.layout.mode()
            });
        }
        self.pending = Some(Pending {
            point,
            height,
            saved: None,
        });
        if self.viewport.0 > 0.0 && self.viewport.1 > 0.0 {
            self.place_pending();
        }
    }

    /// `point` clamped to this document: the page to the page count, x and y
    /// to the page, non-finite values to 0. `None` with zero pages. A
    /// hand-edited or damaged value must not move the view off the page.
    fn clamped_point(&self, point: &DocPoint) -> Option<DocPoint> {
        let count = self.layout.page_count();
        if count == 0 {
            return None;
        }
        let page = point.page.min(count - 1);
        let size = self.layout.page_size(page).unwrap_or(Size {
            width: 0.0,
            height: 0.0,
        });
        let on_page = |v: f32, length: f32| {
            if v.is_finite() {
                v.clamp(0.0, length.max(0.0))
            } else {
                0.0
            }
        };
        Some(DocPoint {
            page,
            x: on_page(point.x, size.width),
            y: on_page(point.y, size.height),
        })
    }

    /// Fits the view and puts the pending place where it waits to be: a
    /// point at the centre, a line at its height, or at the top if the
    /// document can't scroll that far.
    fn place_pending(&mut self) {
        let Some(Pending { point, height, .. }) = self.pending.take() else {
            return;
        };
        let scale = self.fit_scale_for(self.mode, self.layout.spread_of(point.page));
        self.layout.arrange(scale, self.viewport.0, self.viewport.1);
        if let Some((x, y)) = self.layout.content_point(point) {
            match height {
                None => {
                    let (cx, cy) = self.centre();
                    self.offset = (x - cx, y - cy);
                }
                Some(height) => {
                    self.offset.1 = y - height;
                    self.clamp_offset();
                    // Where scrolling stops short of the height, the line
                    // stays there if it is in view; otherwise it goes to
                    // the top.
                    let shown = y - self.offset.1;
                    if (shown - height).abs() > EDGE_EPSILON
                        && !(0.0..self.viewport.1).contains(&shown)
                    {
                        self.offset.1 = y;
                    }
                }
            }
        }
        self.clamp_offset();
    }

    /// Gives `page` a new size (a turn of it, say) and re-arranges, keeping
    /// the document point at the viewport centre there. A centre on `page`
    /// itself goes through `remap` first, which carries a point on the old
    /// shape to the same spot on the new one. Fit modes refit; the view
    /// does not move to another page or spread.
    pub fn set_page_size(&mut self, page: usize, size: Size, remap: impl Fn(DocPoint) -> DocPoint) {
        self.set_page_sizes(&[(page, size)], |_, p| remap(p));
    }

    /// Gives several pages new sizes at once, re-arranging once. As
    /// [`View::set_page_size`], with `remap` told which page the point it
    /// carries is on; it is called only for the page the view is on.
    pub fn set_page_sizes(
        &mut self,
        sizes: &[(usize, Size)],
        remap: impl Fn(usize, DocPoint) -> DocPoint,
    ) {
        let anchor = self.place().map(|p| {
            if sizes.iter().any(|&(page, _)| page == p.page) {
                remap(p.page, p)
            } else {
                p
            }
        });
        for &(page, size) in sizes {
            self.layout.set_page_size(page, size);
        }
        match anchor {
            Some(point) => {
                self.pending = Some(Pending {
                    point,
                    height: None,
                    saved: None,
                });
                if self.viewport.0 > 0.0 && self.viewport.1 > 0.0 {
                    self.place_pending();
                }
            }
            None => {
                let scale = self.fit_scale(self.mode);
                self.layout.arrange(scale, self.viewport.0, self.viewport.1);
                self.clamp_offset();
            }
        }
    }

    /// Takes the old view's edge left by the last PageUp/PageDown, if it
    /// scrolled: its bottom edge going down, its top edge going up.
    pub fn take_screen_edge(&mut self) -> Option<DocPoint> {
        self.screen_edge.take()
    }

    /// Records a scroll the frontend performed itself.
    pub fn scrolled_to(&mut self, x: f32, y: f32) {
        let old = self.offset;
        self.offset = (x, y);
        self.clamp_offset();
        let by = (self.offset.0 - old.0)
            .abs()
            .max((self.offset.1 - old.1).abs());
        if by > OFFSET_EPSILON {
            self.held = None;
        }
    }

    pub fn apply(&mut self, action: Action) {
        let centre = self.centre();
        match action {
            Action::ZoomIn => self.zoom_to(self.scale() * ZOOM_STEP, centre),
            Action::ZoomOut => self.zoom_to(self.scale() / ZOOM_STEP, centre),
            Action::FitWidth | Action::FitPage => {
                self.mode = if action == Action::FitWidth {
                    ZoomMode::FitWidth
                } else {
                    ZoomMode::FitPage
                };
                let scale = self.fit_scale(self.mode);
                self.rescale(scale, centre, centre);
            }
            Action::ToggleContinuous => self.switch_mode(
                self.dual(),
                self.odd_left(),
                !self.continuous(),
                self.gapless(),
            ),
            Action::ToggleDual => self.switch_mode(
                !self.dual(),
                self.odd_left(),
                self.continuous(),
                self.gapless(),
            ),
            // Single pages don't pair: nothing on screen changes.
            Action::ToggleOddLeft if !self.dual() => self.layout.set_mode(LayoutMode {
                odd_left: !self.odd_left(),
                ..self.layout.mode()
            }),
            Action::ToggleOddLeft => self.switch_mode(
                self.dual(),
                !self.odd_left(),
                self.continuous(),
                self.gapless(),
            ),
            // One page on screen, with no gap either way: nothing moves.
            Action::ToggleGapless if !self.dual() && !self.continuous() => {
                self.layout.set_mode(LayoutMode {
                    gapless: !self.gapless(),
                    ..self.layout.mode()
                })
            }
            Action::ToggleGapless => self.switch_mode(
                self.dual(),
                self.odd_left(),
                self.continuous(),
                !self.gapless(),
            ),
            Action::ScrollScreenUp | Action::ScrollScreenDown if !self.continuous() => {
                self.page_in_paged_mode(action);
            }
            Action::ScrollScreenUp | Action::ScrollScreenDown => self.scroll_screen(action),
            // Like the wheel: flips where it flips, else a small step.
            // Sideways only when there's no room to scroll sideways either.
            Action::ScrollUp if self.wheel_flips() => self.wheel_flip(false),
            Action::ScrollDown if self.wheel_flips() => self.wheel_flip(true),
            Action::ScrollLeft if self.wheel_flips() && self.fits_width() => self.wheel_flip(false),
            Action::ScrollRight if self.wheel_flips() && self.fits_width() => self.wheel_flip(true),
            Action::ScrollUp => self.scrolled_to(self.offset.0, self.offset.1 - SCROLL_STEP),
            Action::ScrollDown => self.scrolled_to(self.offset.0, self.offset.1 + SCROLL_STEP),
            Action::ScrollLeft => self.scrolled_to(self.offset.0 - SCROLL_STEP, self.offset.1),
            Action::ScrollRight => self.scrolled_to(self.offset.0 + SCROLL_STEP, self.offset.1),
            Action::FirstPage => self.go_to_page(0),
            Action::LastPage => self.go_to_page(self.layout.page_count().saturating_sub(1)),
            // Not about the page view; frontends handle these.
            Action::ToggleSidebar
            | Action::ToggleScaleToFit
            | Action::FitWindowWidth
            | Action::FitWindowPage
            | Action::FocusSearch
            | Action::NextHit
            | Action::PreviousHit
            | Action::Back
            | Action::Forward
            | Action::CopyLink
            | Action::Copy
            | Action::ToggleSelectTool
            | Action::AddNote
            | Action::ToggleNotes
            | Action::CopyMarkdownLink
            | Action::OpenDocument
            | Action::ShowDocumentInfo
            | Action::OpenSettings
            | Action::EditPresets
            | Action::ClearRecent
            | Action::Undo
            | Action::Redo
            | Action::CloseWindow
            | Action::ToggleFullScreen
            | Action::Quit => {}
        }
    }

    /// Zooms by `factor`, keeping the document point under `anchor` (viewport
    /// coordinates; the centre when `None`) in place.
    pub fn zoom_by(&mut self, factor: f32, anchor: Option<(f32, f32)>) {
        if factor.is_finite() && factor > 0.0 {
            let anchor = anchor.unwrap_or_else(|| self.centre());
            self.zoom_to(self.scale() * factor, anchor);
        }
    }

    /// Keeps the scale the view has when the viewport changes: the fit modes
    /// refit, a held zoom doesn't. What fitting the window to the page does
    /// before it resizes the window.
    pub fn hold_zoom(&mut self) {
        self.mode = ZoomMode::Custom;
    }

    /// The viewport that shows the spread the reader is on at the current
    /// scale: its pages, the gap between them and a margin on every side.
    /// `None` with no pages. Changes nothing.
    pub fn spread_viewport_size(&self) -> Option<(f32, f32)> {
        let spread = self.fit_spread();
        let size = self.layout.spread_size(spread)?;
        let scale = self.scale();
        Some((
            size.width * scale + self.layout.spread_gap(spread) + 2.0 * self.layout.margin(),
            size.height * scale + 2.0 * self.layout.margin(),
        ))
    }

    /// Changes the arrangement, keeping the page at the centre: in paged mode
    /// its spread is shown from the top; in continuous mode the centre point
    /// stays in place.
    fn switch_mode(&mut self, dual: bool, odd_left: bool, continuous: bool, gapless: bool) {
        let (cx, cy) = self.centre();
        let (x, y) = (self.offset.0 + cx, self.offset.1 + cy);
        let mut anchor = self.layout.doc_point(x, y);
        if dual && self.dual() && odd_left != self.odd_left() {
            anchor = anchor.map(|p| self.pairing_anchor(p, x, y));
        }
        let page = anchor.map_or(0, |p| p.page);

        self.layout.set_mode(LayoutMode {
            dual,
            odd_left,
            paged: None,
            gapless,
        });
        let paged = (!continuous).then(|| self.layout.spread_of(page));
        self.layout.set_mode(LayoutMode {
            dual,
            odd_left,
            paged,
            gapless,
        });
        let spread = paged.unwrap_or_else(|| self.layout.spread_of(page));
        let scale = self.fit_scale_for(self.mode, spread);
        self.layout.arrange(scale, self.viewport.0, self.viewport.1);

        if continuous {
            if let Some((x, y)) = anchor.and_then(|p| self.layout.content_point(p)) {
                self.offset = (x - cx, y - cy);
            }
        } else {
            self.offset.1 = 0.0;
        }
        self.clamp_offset();
    }

    /// Where to anchor the view at content point (`x`, `y`), on `p`'s
    /// spread, when only the pairing changes: the spread's even-numbered
    /// page, the right page in one pairing and the left in the other, so
    /// toggling twice returns to the same place. The point is kept on the
    /// page.
    fn pairing_anchor(&self, p: DocPoint, x: f32, y: f32) -> DocPoint {
        let pages = self.layout.spread_pages(self.layout.spread_of(p.page));
        let Some(page) = pages.clone().find(|q| q % 2 == 1) else {
            return p;
        };
        match (self.layout.page_rect(page), self.layout.page_size(page)) {
            (Some(rect), Some(size)) => DocPoint {
                page,
                x: ((x - rect.x) / self.scale()).clamp(0.0, size.width),
                y: (y - rect.y) / self.scale(),
            },
            _ => p,
        }
    }

    /// PageUp/PageDown in paged mode: a screenful within the spread, or at the
    /// edge a flip to the adjacent spread, shown from the side facing this one.
    fn page_in_paged_mode(&mut self, action: Action) {
        let Some(spread) = self.current_spread() else {
            return;
        };
        let max_y = self.max_offset().1;
        let down = action == Action::ScrollScreenDown;
        let at_edge = if down {
            self.offset.1 >= max_y - EDGE_EPSILON
        } else {
            self.offset.1 <= EDGE_EPSILON
        };
        if !at_edge {
            self.scroll_screen(action);
            return;
        }
        self.flip(spread, down);
    }

    /// Scrolls a screenful, keeping the old edge facing the new view if
    /// anything moved and the edge is not in the margin above or below
    /// the pages.
    fn scroll_screen(&mut self, action: Action) {
        let (x, top) = self.offset;
        let y = scroll_target(action, top, self.viewport.1, self.layout.content_height());
        self.scrolled_to(x, y);
        if self.offset.1 != top {
            let edge = if action == Action::ScrollScreenDown {
                top + self.viewport.1
            } else {
                top
            };
            let in_margin = self
                .layout
                .pages_span()
                .is_none_or(|(top, bottom)| edge < top || edge > bottom);
            self.screen_edge = if in_margin {
                None
            } else {
                self.layout.doc_point(0.0, edge)
            };
        }
    }

    /// A wheel step in paged mode: flips to the adjacent spread when the
    /// current one fits the viewport vertically. Otherwise the wheel scrolls
    /// within the spread, which the frontend handles, so this does nothing.
    pub fn wheel_flip(&mut self, down: bool) {
        if let Some(spread) = self.current_spread()
            && self.wheel_flips()
        {
            self.flip(spread, down);
        }
    }

    /// Whether the wheel flips spreads ([`View::wheel_flip`]) rather than
    /// scrolling: paged mode with the spread fitting the viewport vertically.
    pub fn wheel_flips(&self) -> bool {
        !self.continuous() && self.max_offset().1 <= FIT_NOISE
    }

    /// Whether the content fits the viewport sideways.
    fn fits_width(&self) -> bool {
        self.max_offset().0 <= FIT_NOISE
    }

    /// Shows the spread after (`down`) or before `spread`, from the side facing
    /// it: the top when going down, the bottom when going up. Does nothing at
    /// either end of the document.
    fn flip(&mut self, spread: usize, down: bool) {
        let next = if down {
            spread + 1
        } else {
            match spread.checked_sub(1) {
                Some(previous) => previous,
                None => return,
            }
        };
        if next >= self.layout.spread_count() {
            return;
        }
        self.show_spread(next, down);
    }

    /// Shows `spread` in paged mode, refitted, from the top or the bottom.
    fn show_spread(&mut self, spread: usize, from_top: bool) {
        self.held = None;
        self.layout.set_mode(LayoutMode {
            paged: Some(spread),
            ..self.layout.mode()
        });
        let scale = self.fit_scale_for(self.mode, spread);
        self.layout.arrange(scale, self.viewport.0, self.viewport.1);
        self.offset.1 = if from_top { 0.0 } else { f32::MAX };
        self.clamp_offset();
    }

    /// Goes to `page` (the last page if past it) without changing zoom or
    /// arrangement: in continuous mode its top lands at the top of the
    /// viewport, as far as scrolling allows; in paged mode its spread is
    /// shown from the top.
    pub fn go_to_page(&mut self, page: usize) {
        self.held = None;
        let Some(last) = self.layout.page_count().checked_sub(1) else {
            return;
        };
        let page = page.min(last);
        if self.continuous() {
            if let Some(rect) = self.layout.page_rect(page) {
                self.scrolled_to(self.offset.0, rect.y - self.layout.margin());
            }
        } else {
            self.show_spread(self.layout.spread_of(page), true);
        }
    }

    /// The page that `step` goes to from `page`: by spreads, so that both
    /// pages of one lead to the same. `None` where there is none further.
    pub fn page_after_step(&self, step: PageStep, page: usize) -> Option<usize> {
        let layout = &self.layout;
        let last = layout.page_count().checked_sub(1)?;
        let spread = layout.spread_of(page.min(last));
        let to = match step {
            PageStep::First => return Some(0),
            PageStep::Last => return Some(last),
            PageStep::Next => spread + 1,
            PageStep::Previous => spread.checked_sub(1)?,
        };
        layout.spread_pages(to).next()
    }

    /// Goes to a link's `target` (the last page if past it) without
    /// changing zoom: in continuous mode its point is centred vertically,
    /// and horizontally only if it is out of view; without a height, the
    /// page's top goes to the top. In paged mode its spread is shown from
    /// the top, then the point brought into view if it isn't.
    pub fn go_to_target(&mut self, target: &Destination) {
        self.held = None;
        let Some(last) = self.layout.page_count().checked_sub(1) else {
            return;
        };
        let page = target.page.min(last);
        if !self.continuous() {
            self.go_to_page(page);
            let at = noido_text::Rect {
                x: target.x.unwrap_or(0.0),
                y: target.y.unwrap_or(0.0),
                width: 0.0,
                height: 0.0,
            };
            self.reveal(page, &[at]);
            return;
        }
        let Some(y) = target.y else {
            self.go_to_page(page);
            return;
        };
        let point = DocPoint {
            page,
            x: target.x.unwrap_or(0.0),
            y,
        };
        let Some((cx, cy)) = self.layout.content_point(point) else {
            return;
        };
        let (width, height) = self.viewport;
        let mut x = self.offset.0;
        if target.x.is_some() && (cx < x || cx > x + width) {
            x = cx - width / 2.0;
        }
        self.scrolled_to(x, cy - height / 2.0);
    }

    /// Brings `rects`, in PDF points on `page`, into view without changing
    /// zoom: in paged mode the page's spread is shown first. Already fully
    /// visible, nothing moves; otherwise their union is centred along each
    /// axis it doesn't fit in already.
    pub fn reveal(&mut self, page: usize, rects: &[noido_text::Rect]) {
        if page >= self.layout.page_count() || rects.is_empty() {
            return;
        }
        self.held = None;
        if self.layout.page_rect(page).is_none() {
            self.show_spread(self.layout.spread_of(page), true);
        }
        let Some(on_page) = self.layout.page_rect(page) else {
            return;
        };
        let scale = self.layout.scale();
        let left = rects.iter().map(|r| r.x).fold(f32::INFINITY, f32::min);
        let top = rects.iter().map(|r| r.y).fold(f32::INFINITY, f32::min);
        let right = rects
            .iter()
            .map(|r| r.x + r.width)
            .fold(f32::NEG_INFINITY, f32::max);
        let bottom = rects
            .iter()
            .map(|r| r.y + r.height)
            .fold(f32::NEG_INFINITY, f32::max);
        let span = |from: f32, to: f32, origin: f32| (origin + from * scale, origin + to * scale);
        let (left, right) = span(left, right, on_page.x);
        let (top, bottom) = span(top, bottom, on_page.y);
        let (mut x, mut y) = self.offset;
        let (width, height) = self.viewport;
        if left < x || right > x + width {
            x = (left + right - width) / 2.0;
        }
        if top < y || bottom > y + height {
            y = (top + bottom - height) / 2.0;
        }
        self.scrolled_to(x, y);
    }

    fn zoom_to(&mut self, scale: f32, anchor: (f32, f32)) {
        self.mode = ZoomMode::Custom;
        self.rescale(scale.clamp(MIN_ZOOM, MAX_ZOOM), anchor, anchor);
    }

    fn centre(&self) -> (f32, f32) {
        (self.viewport.0 / 2.0, self.viewport.1 / 2.0)
    }

    /// Re-arranges at `scale`; the document point that was at viewport point
    /// `from` ends up at viewport point `to`.
    fn rescale(&mut self, scale: f32, from: (f32, f32), to: (f32, f32)) {
        let (ox, oy) = self.offset;
        let anchor = self.layout.doc_point(ox + from.0, oy + from.1);
        self.layout.arrange(scale, self.viewport.0, self.viewport.1);
        if let Some((x, y)) = anchor.and_then(|p| self.layout.content_point(p)) {
            self.offset = (x - to.0, y - to.1);
        }
        self.clamp_offset();
    }

    fn max_offset(&self) -> (f32, f32) {
        (
            (self.layout.content_width() - self.viewport.0).max(0.0),
            (self.layout.content_height() - self.viewport.1).max(0.0),
        )
    }

    fn clamp_offset(&mut self) {
        let (max_x, max_y) = self.max_offset();
        self.offset = (
            self.offset.0.clamp(0.0, max_x),
            self.offset.1.clamp(0.0, max_y),
        );
    }

    /// Gives the pages `margin` around them: [`MARGIN`], or zero when
    /// fullscreen gives them the window's whole area.
    pub fn set_margin(&mut self, margin: f32) {
        if margin == self.layout.margin() {
            return;
        }
        self.layout.set_margin(margin);
        let centre = self.centre();
        let scale = self.fit_scale(self.mode);
        self.rescale(scale, centre, centre);
    }

    /// The fitted scale for `mode`, using the current spread in paged mode or
    /// the spread at the centre in continuous mode.
    fn fit_scale(&self, mode: ZoomMode) -> f32 {
        self.fit_scale_for(mode, self.fit_spread())
    }

    /// The spread a fit fits: the current one in paged mode, the one at the
    /// centre in continuous mode.
    fn fit_spread(&self) -> usize {
        self.current_spread().unwrap_or_else(|| {
            let (cx, cy) = self.centre();
            self.layout
                .doc_point(self.offset.0 + cx, self.offset.1 + cy)
                .map_or(0, |p| self.layout.spread_of(p.page))
        })
    }

    fn fit_scale_for(&self, mode: ZoomMode, spread: usize) -> f32 {
        self.fit_scale_in(mode, spread, self.viewport)
    }

    /// The fitted scale for `mode` and `spread` in a (width, height) viewport.
    fn fit_scale_in(&self, mode: ZoomMode, spread: usize, viewport: (f32, f32)) -> f32 {
        // The gap grows with the scale, so the fit solves for it rather than
        // taking a fixed number of points off its room: a page's room is its
        // length times the scale and the gutter's is the gap times the scale,
        // so `room = (length + gap) * scale`. Only the width has a gutter.
        let gap = self.layout.gap_points(spread);
        let width = viewport.0 - 2.0 * self.layout.margin();
        let height = viewport.1 - 2.0 * self.layout.margin();
        let ratio = |available: f32, length: f32, gap: f32| {
            (length > 0.0).then(|| available / (length + gap))
        };
        let scale = match mode {
            ZoomMode::Custom => Some(self.scale()),
            ZoomMode::FitWidth => ratio(width, self.layout.widest_spread(), gap),
            ZoomMode::FitPage => self.layout.spread_size(spread).and_then(|size| {
                match (
                    ratio(width, size.width, gap),
                    ratio(height, size.height, 0.0),
                ) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                }
            }),
        };
        scale.unwrap_or(1.0).clamp(MIN_ZOOM, MAX_ZOOM)
    }
}

/// The scale of any spread as it will be when it is shown, for rendering its
/// pages ahead: see [`View::spread_scales`]. Each is worked out once.
pub struct SpreadScales<'a> {
    view: &'a View,
    outer: (f32, f32),
    bar: Option<f32>,
    /// The view's layout, to lay other spreads out in.
    layout: Option<Layout>,
    /// The scale that fits the width of each room met: one for all spreads,
    /// and a pass over every page to find.
    widths: Vec<((f32, f32), f32)>,
    known: HashMap<usize, f32>,
}

impl SpreadScales<'_> {
    /// `spread`'s scale: a fit's in paged mode, else the view's own.
    pub fn of(&mut self, spread: usize) -> f32 {
        let view = self.view;
        if view.continuous() || view.mode == ZoomMode::Custom {
            return view.scale();
        }
        if let Some(&scale) = self.known.get(&spread) {
            return scale;
        }
        let widths = &mut self.widths;
        let mut fit = |room: (f32, f32)| {
            let known = widths.iter().find(|(met, _)| *met == room);
            if let Some(&(_, scale)) = known {
                return scale;
            }
            let scale = view.fit_scale_in(view.mode, spread, room);
            if view.mode == ZoomMode::FitWidth {
                widths.push((room, scale));
            }
            scale
        };
        let room = match self.bar {
            None => self.outer,
            Some(bar) => {
                let layout = self.layout.get_or_insert_with(|| view.layout.clone());
                layout.set_mode(LayoutMode {
                    paged: Some(spread),
                    ..layout.mode()
                });
                let bars = scroll_bars(self.outer, bar, |room| {
                    layout.arrange(fit(room), room.0, room.1);
                    (layout.content_width(), layout.content_height())
                });
                bars.inner(self.outer, bar)
            }
        };
        let scale = fit(room);
        self.known.insert(spread, scale);
        scale
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MARGIN, PAGE_GAP};
    use noido_engine::Rotation;

    fn size(width: f32, height: f32) -> Size {
        Size { width, height }
    }

    /// Ten Letter pages in a 636×800 viewport: fit width is exactly 1.0.
    fn letter_view() -> View {
        let mut view = View::new(vec![size(612.0, 792.0); 10]);
        view.set_viewport_size(636.0, 800.0);
        view
    }

    /// Fitted to the width, the pages can come out a float's breadth wider
    /// than the viewport (640.00006 in 640); that is no room to scroll.
    #[test]
    fn fitted_width_float_noise_does_not_scroll() {
        for width in [640.0, 641.0, 653.0, 700.0, 777.0, 1001.0] {
            let mut view = View::new(vec![size(612.0, 792.0); 10]);
            view.set_viewport_size(width, 960.0);
            view.apply(Action::ScrollRight);
            assert_eq!(view.offset().0, 0.0, "at width {width}");
        }
    }

    #[test]
    fn content_size_at_is_the_size_a_viewport_would_give_and_changes_nothing() {
        let view = letter_view();
        let before = (view.offset(), view.scale(), view.viewport_size());
        // Fit width in a narrower viewport: the pages shrink, and so does
        // the content's height.
        let size = view.content_size_at(619.0, 800.0);
        assert_eq!((view.offset(), view.scale(), view.viewport_size()), before);
        let mut resized = letter_view();
        resized.set_viewport_size(619.0, 800.0);
        let layout = resized.layout();
        assert_eq!(size, (layout.content_width(), layout.content_height()));
        assert!(size.1 < view.layout().content_height());
    }

    #[test]
    fn spread_viewport_size_is_the_page_and_its_margins() {
        // Ten Letter pages fitted to a 636-wide viewport: scale 1.0.
        let view = letter_view();
        assert_eq!(view.scale(), 1.0);
        assert_eq!(view.spread_viewport_size(), Some((636.0, 816.0)));
    }

    #[test]
    fn spread_viewport_size_keeps_the_gap_between_a_spread() {
        let mut view = View::new(vec![size(300.0, 400.0); 4]);
        view.set_viewport_size(700.0, 900.0);
        let state = ViewState {
            zoom: ZoomMode::Custom,
            scale: 1.0,
            continuous: true,
            dual: true,
            odd_left: true,
            gapless: false,
            centre: DocPoint {
                page: 0,
                x: 0.0,
                y: 0.0,
            },
        };
        view.restore(&state);
        assert_eq!(
            view.spread_viewport_size(),
            Some((2.0 * 300.0 + PAGE_GAP + 2.0 * MARGIN, 400.0 + 2.0 * MARGIN))
        );
        // No gap: the pages meet.
        view.restore(&ViewState {
            gapless: true,
            ..state
        });
        assert_eq!(
            view.spread_viewport_size(),
            Some((2.0 * 300.0 + 2.0 * MARGIN, 400.0 + 2.0 * MARGIN))
        );
    }

    #[test]
    fn spread_viewport_size_carries_the_gap_at_the_scale_it_has() {
        let mut view = View::new(vec![size(300.0, 400.0); 4]);
        view.set_viewport_size(700.0, 900.0);
        view.restore(&ViewState {
            zoom: ZoomMode::Custom,
            scale: 2.0,
            continuous: true,
            dual: true,
            odd_left: true,
            gapless: false,
            centre: DocPoint {
                page: 0,
                x: 0.0,
                y: 0.0,
            },
        });
        // A 12-point gap is 24 at twice the size, and the window asks for the
        // gutter the spread has.
        assert_eq!(
            view.spread_viewport_size(),
            Some((
                2.0 * 300.0 * 2.0 + 2.0 * PAGE_GAP + 2.0 * MARGIN,
                400.0 * 2.0 + 2.0 * MARGIN
            ))
        );
    }

    #[test]
    fn spread_viewport_size_is_the_spread_the_reader_is_on() {
        let mut view = View::new(vec![
            size(600.0, 800.0),
            size(600.0, 400.0),
            size(600.0, 1200.0),
        ]);
        // Fit width: scale 1.0.
        view.set_viewport_size(624.0, 900.0);
        view.restore_place(&DocPoint {
            page: 1,
            x: 0.0,
            y: 100.0,
        });
        assert_eq!(view.centre_page(), Some(1));
        assert_eq!(view.spread_viewport_size(), Some((624.0, 424.0)));
        view.restore_place(&DocPoint {
            page: 2,
            x: 0.0,
            y: 100.0,
        });
        assert_eq!(view.centre_page(), Some(2));
        assert_eq!(view.spread_viewport_size(), Some((624.0, 1224.0)));
    }

    #[test]
    fn spread_viewport_size_changes_nothing() {
        let view = letter_view();
        let before = (
            view.offset(),
            view.scale(),
            view.mode(),
            view.viewport_size(),
        );
        view.spread_viewport_size();
        assert_eq!(
            (
                view.offset(),
                view.scale(),
                view.mode(),
                view.viewport_size()
            ),
            before
        );
        assert_eq!(View::new(vec![]).spread_viewport_size(), None);
    }

    #[test]
    fn hold_zoom_keeps_the_scale_across_a_resize() {
        let mut view = letter_view();
        let scale = view.scale();
        view.hold_zoom();
        assert_eq!(view.mode(), ZoomMode::Custom);
        assert_eq!(view.scale(), scale);
        view.set_viewport_size(400.0, 800.0);
        assert_eq!(view.scale(), scale);
        assert_eq!(view.mode(), ZoomMode::Custom);
    }

    #[test]
    fn fitting_the_window_moves_nothing() {
        let mut view = letter_view();
        let before = (view.offset(), view.scale(), view.mode());
        view.apply(Action::FitWindowWidth);
        view.apply(Action::FitWindowPage);
        assert_eq!((view.offset(), view.scale(), view.mode()), before);
    }

    /// The document point at viewport point `at`.
    fn doc_at(view: &View, at: (f32, f32)) -> DocPoint {
        let (ox, oy) = view.offset();
        view.layout().doc_point(ox + at.0, oy + at.1).unwrap()
    }

    /// Where document point `p` now appears in the viewport.
    fn on_screen(view: &View, p: DocPoint) -> (f32, f32) {
        let (cx, cy) = view.layout().content_point(p).unwrap();
        let (ox, oy) = view.offset();
        (cx - ox, cy - oy)
    }

    fn turn_on(
        page: usize,
        unturned: Size,
        from: Rotation,
        to: Rotation,
    ) -> impl Fn(DocPoint) -> DocPoint {
        move |p: DocPoint| {
            assert_eq!(p.page, page, "only points on the turned page are remapped");
            let q = Rotation::remap(noido_engine::Point { x: p.x, y: p.y }, from, to, unturned);
            DocPoint {
                page,
                x: q.x,
                y: q.y,
            }
        }
    }

    fn no_remap(_: DocPoint) -> DocPoint {
        panic!("no point on the turned page")
    }

    #[test]
    fn turning_a_landscape_page_lifts_fit_width() {
        let mut view = View::new(vec![
            size(612.0, 792.0),
            size(842.0, 595.0),
            size(612.0, 792.0),
        ]);
        view.set_viewport_size(636.0, 800.0);
        assert_eq!(view.scale(), 612.0 / 842.0);
        view.set_page_size(1, size(595.0, 842.0), no_remap);
        assert_eq!(view.scale(), 1.0);
        assert_eq!(view.layout().page_size(1), Some(size(595.0, 842.0)));
    }

    #[test]
    fn turning_the_page_in_view_keeps_its_spot() {
        let landscape = size(842.0, 595.0);
        let mut view = View::new(vec![size(612.0, 792.0), landscape, size(612.0, 792.0)]);
        view.set_viewport_size(636.0, 800.0);
        view.restore_place(&DocPoint {
            page: 1,
            x: 100.0,
            y: 297.5,
        });
        let before = view.place().unwrap();
        assert_eq!(before.page, 1);
        let remap = turn_on(1, landscape, Rotation::R0, Rotation::R90);
        let want = remap(before);
        view.set_page_size(1, Rotation::R90.size(landscape), remap);
        let after = view.place().unwrap();
        assert_eq!(after.page, 1);
        assert_near((after.x, after.y), (want.x, want.y), 0.5);
    }

    /// Shows `spread` in an `outer` area with solid bars `bar` thick, or
    /// with none that take room: what the window does in a frame.
    fn show_in(view: &mut View, spread: usize, outer: (f32, f32), bar: Option<f32>) {
        let page = view.layout().spread_pages(spread).start;
        view.go_to_page(page);
        let room = bar.map_or(outer, |bar| {
            let bars = crate::scroll_bars(outer, bar, |(w, h)| view.content_size_at(w, h));
            bars.inner(outer, bar)
        });
        view.set_viewport_size(room.0, room.1);
    }

    #[test]
    fn a_spreads_scale_is_known_before_it_is_shown() {
        let sizes = vec![
            size(612.0, 792.0),
            size(842.0, 595.0),
            size(300.0, 2000.0),
            size(300.0, 200.0),
            size(1200.0, 900.0),
            size(612.0, 792.0),
            // A turned page: its size as shown.
            size(792.0, 612.0),
        ];
        for mode in [ZoomMode::FitPage, ZoomMode::FitWidth, ZoomMode::Custom] {
            for (dual, odd_left) in [(false, true), (true, true), (true, false)] {
                for (outer, bar) in [
                    ((900.0, 700.0), None),
                    ((900.0, 700.0), Some(17.0)),
                    ((420.0, 900.0), Some(17.0)),
                ] {
                    let case = format!("{mode:?} {dual} {odd_left} {outer:?} {bar:?}");
                    let mut view = View::new(sizes.clone());
                    view.set_viewport_size(outer.0, outer.1);
                    view.switch_mode(dual, odd_left, false, false);
                    match mode {
                        ZoomMode::FitPage => view.apply(Action::FitPage),
                        ZoomMode::FitWidth => view.apply(Action::FitWidth),
                        ZoomMode::Custom => view.zoom_by(0.7, None),
                    }
                    let count = view.layout().spread_count();
                    let shown: Vec<f32> = (0..count)
                        .map(|spread| {
                            show_in(&mut view, spread, outer, bar);
                            view.scale()
                        })
                        .collect();
                    for from in 0..count {
                        show_in(&mut view, from, outer, bar);
                        let mut scales = view.spread_scales(outer, bar);
                        let ahead: Vec<f32> = (0..count).map(|to| scales.of(to)).collect();
                        assert_eq!(ahead, shown, "{case}, from {from}");
                    }
                    // The cases differ as they should; the narrow window
                    // has room for every spread at fit width.
                    let bars = bar.is_some() && outer.0 > outer.1;
                    let varies = mode == ZoomMode::FitPage || (mode == ZoomMode::FitWidth && bars);
                    let one = shown.iter().all(|&scale| scale == shown[0]);
                    assert_eq!(one, !varies, "{case}: {shown:?}");
                }
            }
        }
    }

    #[test]
    fn in_continuous_mode_every_spread_has_the_views_scale() {
        let mut view = mixed_view();
        view.apply(Action::FitPage);
        assert!(view.continuous());
        let scale = view.scale();
        let mut scales = view.spread_scales((636.0, 800.0), Some(17.0));
        for spread in 0..5 {
            assert_eq!(scales.of(spread), scale);
        }
    }

    fn mixed_view() -> View {
        let landscape = size(842.0, 595.0);
        let letter = size(612.0, 792.0);
        let mut view = View::new(vec![landscape, letter, letter, landscape, letter]);
        view.set_viewport_size(636.0, 800.0);
        view.restore_place(&DocPoint {
            page: 2,
            x: 306.0,
            y: 400.0,
        });
        view
    }

    #[test]
    fn several_pages_change_at_once_and_the_view_stays() {
        let mut view = mixed_view();
        let before = view.place().unwrap();
        let half = |p: usize| (p, size(p_w(p) / 2.0, p_h(p) / 2.0));
        fn p_w(p: usize) -> f32 {
            if p.is_multiple_of(3) { 842.0 } else { 612.0 }
        }
        fn p_h(p: usize) -> f32 {
            if p.is_multiple_of(3) { 595.0 } else { 792.0 }
        }
        let sizes: Vec<_> = (0..5).map(half).collect();
        view.set_page_sizes(&sizes, |page, p| {
            assert_eq!(page, 2, "only points on the viewed page are remapped");
            DocPoint {
                x: p.x / 2.0,
                y: p.y / 2.0,
                ..p
            }
        });
        let after = view.place().unwrap();
        assert_eq!(after.page, before.page);
        assert_near((after.x, after.y), (before.x / 2.0, before.y / 2.0), 0.5);
        assert_eq!(view.layout().page_size(3), Some(size(421.0, 297.5)));
    }

    #[test]
    fn turning_a_page_before_the_view_keeps_the_view() {
        let mut view = mixed_view();
        let before = view.place().unwrap();
        view.set_page_size(0, size(595.0, 842.0), no_remap);
        let after = view.place().unwrap();
        assert_eq!(after.page, before.page);
        assert_near((after.x, after.y), (before.x, before.y), 0.5);
    }

    #[test]
    fn turning_a_page_after_the_view_keeps_the_view() {
        let mut view = mixed_view();
        let before = view.place().unwrap();
        view.set_page_size(3, size(595.0, 842.0), no_remap);
        let after = view.place().unwrap();
        assert_eq!(after.page, before.page);
        assert_near((after.x, after.y), (before.x, before.y), 0.5);
    }

    #[test]
    fn turning_in_a_spread_keeps_the_spread() {
        let defaults = Defaults {
            dual: true,
            continuous: false,
            ..Defaults::default()
        };
        let landscape = size(842.0, 595.0);
        let mut view = View::with_defaults(vec![landscape; 8], &defaults);
        view.set_viewport_size(1200.0, 800.0);
        view.go_to_page(4);
        let spread = view.current_spread();
        let pages = view.layout().spread_pages(spread.unwrap());
        assert_eq!(pages, 4..6);
        let centre = view.place().unwrap().page;
        let other = pages.clone().find(|&p| p != centre).unwrap();
        view.set_page_size(other, size(595.0, 842.0), no_remap);
        assert_eq!(view.current_spread(), spread);
        view.set_page_size(0, size(595.0, 842.0), no_remap);
        assert_eq!(view.current_spread(), spread);
    }

    fn assert_near(a: (f32, f32), b: (f32, f32), tolerance: f32) {
        assert!(
            (a.0 - b.0).abs() <= tolerance && (a.1 - b.1).abs() <= tolerance,
            "{a:?} vs {b:?}"
        );
    }

    #[test]
    fn starts_fit_width_at_top() {
        let view = letter_view();
        assert_eq!(view.scale(), 1.0);
        assert_eq!(view.mode(), ZoomMode::FitWidth);
        assert_eq!(view.offset(), (0.0, 0.0));
    }

    #[test]
    fn zoom_in_steps_and_switches_to_custom() {
        let mut view = letter_view();
        view.apply(Action::ZoomIn);
        assert_eq!(view.scale(), 1.25);
        assert_eq!(view.mode(), ZoomMode::Custom);
    }

    #[test]
    fn zoom_is_clamped() {
        let mut view = letter_view();
        for _ in 0..20 {
            view.apply(Action::ZoomIn);
        }
        assert_eq!(view.scale(), MAX_ZOOM);
        for _ in 0..30 {
            view.apply(Action::ZoomOut);
        }
        assert_eq!(view.scale(), MIN_ZOOM);
    }

    #[test]
    fn keyboard_zoom_keeps_centre() {
        let mut view = letter_view();
        view.scrolled_to(0.0, 2000.0);
        let centre = doc_at(&view, (318.0, 400.0));
        view.apply(Action::ZoomIn);
        assert_near(on_screen(&view, centre), (318.0, 400.0), 0.5);
    }

    #[test]
    fn zoom_by_keeps_pointer_point() {
        let mut view = letter_view();
        view.scrolled_to(0.0, 2000.0);
        let under_pointer = doc_at(&view, (100.0, 100.0));
        view.zoom_by(1.5, Some((100.0, 100.0)));
        assert_eq!(view.scale(), 1.5);
        assert_near(on_screen(&view, under_pointer), (100.0, 100.0), 0.5);
    }

    #[test]
    fn zoom_by_without_anchor_uses_centre() {
        let mut view = letter_view();
        view.scrolled_to(0.0, 2000.0);
        let centre = doc_at(&view, (318.0, 400.0));
        view.zoom_by(1.5, None);
        assert_near(on_screen(&view, centre), (318.0, 400.0), 0.5);
    }

    #[test]
    fn anchor_in_gap_is_stable() {
        let mut view = letter_view();
        view.scrolled_to(0.0, 2000.0);
        // Just short of the page below, in the gap: the point nearest falling
        // through to it, which a gap of a fixed number of UI points does.
        let below = view.layout().page_rect(2).unwrap();
        let pointer = Some((318.0, below.y + below.height - 2000.0 + PAGE_GAP - 1.0));
        view.zoom_by(2.0, pointer);
        view.zoom_by(0.5, pointer);
        // The gap is part of the document, so a point inside one comes back
        // where it was.
        assert_near(view.offset(), (0.0, 2000.0), 0.01);
    }

    /// The gutter between the two pages of a spread is part of the document
    /// too: a point in it keeps its place through zooming, as one in a row gap
    /// does. The content is wider than the viewport at both scales, so the
    /// horizontal offset is free to move either way.
    #[test]
    fn anchor_in_a_gutter_is_stable() {
        let mut view = View::new(vec![size(612.0, 792.0); 10]);
        view.set_viewport_size(636.0, 800.0);
        view.restore(&ViewState {
            zoom: ZoomMode::Custom,
            scale: 1.0,
            continuous: true,
            dual: true,
            odd_left: true,
            gapless: false,
            centre: DocPoint {
                page: 0,
                x: 0.0,
                y: 0.0,
            },
        });
        view.scrolled_to(0.0, 2000.0);
        // Just short of the right page: a point in the gutter at every scale,
        // and the one nearest falling through to the page beside it.
        let pointer = Some((MARGIN + 612.0 + PAGE_GAP - 1.0, 418.0));
        assert_eq!(view.offset(), (0.0, 2000.0));
        view.zoom_by(2.0, pointer);
        view.zoom_by(0.5, pointer);
        assert_near(view.offset(), (0.0, 2000.0), 0.01);
    }

    #[test]
    fn zoom_out_at_bottom_clamps() {
        let mut view = letter_view();
        let bottom = view.layout().content_height() - 800.0;
        view.scrolled_to(0.0, bottom);
        view.apply(Action::ZoomOut);
        let max_y = (view.layout().content_height() - 800.0).max(0.0);
        assert_eq!(view.offset().1, max_y);
    }

    #[test]
    fn fit_page_fits_current_page() {
        let mut view = View::new(vec![size(612.0, 792.0), size(300.0, 300.0)]);
        view.set_viewport_size(636.0, 400.0);
        view.apply(Action::FitPage);
        assert_eq!(view.mode(), ZoomMode::FitPage);
        assert_eq!(view.scale(), (400.0 - 24.0) / 792.0);
    }

    #[test]
    fn fit_width_after_custom() {
        let mut view = letter_view();
        view.apply(Action::ZoomIn);
        view.apply(Action::FitWidth);
        assert_eq!(view.scale(), 1.0);
        assert_eq!(view.mode(), ZoomMode::FitWidth);
    }

    #[test]
    fn resize_refits_in_fit_mode_and_keeps_centre() {
        let mut view = letter_view();
        view.scrolled_to(0.0, 3000.0);
        let centre = doc_at(&view, (318.0, 400.0));
        view.set_viewport_size(1248.0, 800.0);
        assert_eq!(view.scale(), 2.0);
        assert_near(on_screen(&view, centre), (624.0, 400.0), 0.5);
    }

    #[test]
    fn resize_keeps_scale_in_custom() {
        let mut view = letter_view();
        view.apply(Action::ZoomIn);
        view.set_viewport_size(1000.0, 600.0);
        assert_eq!(view.scale(), 1.25);
    }

    /// Fullscreen gives the pages its whole area: no margin above or
    /// below them, so a fit page uses the whole height.
    #[test]
    fn a_tight_margin_fits_the_page_to_the_whole_height() {
        let mut view = View::new(vec![size(612.0, 792.0); 10]);
        view.set_viewport_size(700.0, 800.0);
        view.apply(Action::FitPage);
        // 776 of the 800: the 12 above and 12 below are the fit's room.
        assert!((view.scale() - 776.0 / 792.0).abs() < 1e-4);
        assert_eq!(view.layout().page_rect(0).unwrap().y, MARGIN);

        view.set_margin(0.0);
        assert!((view.scale() - 800.0 / 792.0).abs() < 1e-4);
        let rect = view.layout().page_rect(0).unwrap();
        assert_eq!(rect.y, 0.0);
        assert!((rect.height - 800.0).abs() < 0.01);

        // The margin back, and the page is fitted to the room it leaves.
        view.set_margin(MARGIN);
        assert!((view.scale() - 776.0 / 792.0).abs() < 1e-4);
    }

    /// Fit width uses the whole width, and the pages start at the top.
    #[test]
    fn a_tight_margin_fills_fit_widths_width() {
        let mut view = letter_view();
        assert_eq!(view.scale(), 1.0);
        assert_eq!(view.layout().page_rect(0).unwrap().x, MARGIN);
        view.set_margin(0.0);
        assert!((view.scale() - 636.0 / 612.0).abs() < 1e-4);
        let rect = view.layout().page_rect(0).unwrap();
        assert_eq!(rect.x, 0.0);
        assert_eq!(rect.y, 0.0);
        assert!((rect.width - 636.0).abs() < 0.01);
    }

    #[test]
    fn a_tight_margin_leaves_its_room_out_of_the_spread_viewport() {
        let mut view = letter_view();
        assert_eq!(
            view.spread_viewport_size(),
            Some((612.0 + 2.0 * MARGIN, 792.0 + 2.0 * MARGIN))
        );
        view.set_margin(0.0);
        let scale = view.scale();
        let (width, height) = view.spread_viewport_size().unwrap();
        assert!((width - 612.0 * scale).abs() < 0.01);
        assert!((height - 792.0 * scale).abs() < 0.01);
    }

    /// The space a continuous scroll can reach: without a margin it ends
    /// at the last page's bottom, with one a margin below it.
    #[test]
    fn a_tight_margin_leaves_no_room_below_the_last_page() {
        let mut view = letter_view();
        let last = view.layout().page_rect(9).unwrap();
        assert_eq!(
            view.layout().content_height(),
            last.y + last.height + MARGIN
        );

        view.set_margin(0.0);
        let last = view.layout().page_rect(9).unwrap();
        assert_eq!(view.layout().content_height(), last.y + last.height);
    }

    #[test]
    fn fit_scales_are_clamped() {
        let mut view = letter_view();
        view.set_viewport_size(30_000.0, 30_000.0);
        assert_eq!(view.scale(), MAX_ZOOM);
        view.set_viewport_size(10.0, 10.0);
        assert_eq!(view.scale(), MIN_ZOOM);
    }

    #[test]
    fn a_page_button_steps_to_the_page_beside_or_to_an_end() {
        use PageStep::{First, Last, Next, Previous};
        let mut view = letter_view();
        for paged in [false, true] {
            assert_eq!(view.continuous(), !paged);
            assert_eq!(view.page_after_step(Next, 0), Some(1));
            assert_eq!(view.page_after_step(Previous, 9), Some(8));
            assert_eq!(view.page_after_step(First, 2), Some(0));
            assert_eq!(view.page_after_step(Last, 0), Some(9));
            assert_eq!(view.page_after_step(Next, 9), None);
            assert_eq!(view.page_after_step(Previous, 0), None);
            view.apply(Action::ToggleContinuous);
        }
        let empty = View::new(Vec::new());
        for step in [First, Last, Next, Previous] {
            assert_eq!(empty.page_after_step(step, 0), None);
        }
    }

    #[test]
    fn a_page_button_steps_by_spreads_in_dual_mode() {
        use PageStep::{Last, Next, Previous};
        // 0 | 1 2 | 3 4 | 5
        let mut view = View::new(vec![size(612.0, 792.0); 6]);
        view.set_viewport_size(700.0, 800.0);
        view.apply(Action::ToggleDual);
        if view.odd_left() {
            view.apply(Action::ToggleOddLeft);
        }
        assert_eq!(view.page_after_step(Next, 0), Some(1));
        for page in [1, 2] {
            assert_eq!(view.page_after_step(Next, page), Some(3));
            assert_eq!(view.page_after_step(Previous, page), Some(0));
        }
        assert_eq!(view.page_after_step(Previous, 5), Some(3));
        assert_eq!(view.page_after_step(Next, 5), None);
        assert_eq!(view.page_after_step(Last, 1), Some(5));
    }

    #[test]
    fn home_shows_the_first_page() {
        let mut view = letter_view();
        view.scrolled_to(0.0, 3000.0);
        view.apply(Action::FirstPage);
        assert_eq!(view.offset(), (0.0, 0.0));
        assert_eq!(view.centre_page(), Some(0));
    }

    #[test]
    fn end_shows_the_last_page() {
        let mut view = letter_view();
        view.apply(Action::LastPage);
        let rect = view.layout().page_rect(9).unwrap();
        assert_eq!(view.offset().1, rect.y - MARGIN);
        assert_eq!(view.centre_page(), Some(9));
    }

    #[test]
    fn end_shows_a_tall_last_page_from_its_top() {
        let mut view = letter_view();
        view.apply(Action::ZoomIn);
        view.apply(Action::ZoomIn);
        view.apply(Action::LastPage);
        let rect = view.layout().page_rect(9).unwrap();
        assert_eq!(view.offset().1, rect.y - MARGIN);
        assert_eq!(view.centre_page(), Some(9));
    }

    #[test]
    fn paged_page_ends_show_the_first_and_last_spread() {
        let mut view = paged_view();
        view.apply(Action::LastPage);
        assert_eq!(
            view.current_spread(),
            Some(view.layout().spread_count() - 1)
        );
        assert_eq!(view.offset().1, 0.0);
        view.apply(Action::FirstPage);
        assert_eq!(view.current_spread(), Some(0));
        assert_eq!(view.offset().1, 0.0);
    }

    #[test]
    fn page_keys_scroll_a_screen() {
        let mut view = letter_view();
        view.apply(Action::ScrollScreenDown);
        assert_eq!(view.offset(), (0.0, 784.0));
        view.apply(Action::ScrollScreenUp);
        assert_eq!(view.offset(), (0.0, 0.0));
    }

    #[test]
    fn page_keys_leave_the_old_edge() {
        let mut view = letter_view();
        assert_eq!(view.take_screen_edge(), None);
        view.apply(Action::ScrollScreenDown);
        let bottom = DocPoint {
            page: 0,
            x: -12.0,
            y: 788.0,
        };
        assert_eq!(view.take_screen_edge(), Some(bottom));
        assert_eq!(view.take_screen_edge(), None);
        view.apply(Action::ScrollScreenUp);
        let top = DocPoint {
            page: 0,
            x: -12.0,
            y: 772.0,
        };
        assert_eq!(view.take_screen_edge(), Some(top));
    }

    /// Paging up from inside the margin above page 0 moves the view, but
    /// the old edge is above the first page: there is no line to draw.
    #[test]
    fn no_edge_above_the_first_page() {
        let mut view = letter_view();
        view.scrolled_to(0.0, 5.0);
        view.apply(Action::ScrollScreenUp);
        assert_eq!(view.offset(), (0.0, 0.0));
        assert_eq!(view.take_screen_edge(), None);
    }

    /// In a spread, a short left page sits centred beside a tall right one;
    /// an edge above the short page is still on the tall one and is kept.
    #[test]
    fn edge_beside_a_short_page_in_a_spread() {
        let mut sizes = vec![size(612.0, 792.0); 10];
        sizes[2] = size(612.0, 396.0);
        let mut view = View::new(sizes);
        view.set_viewport_size(636.0, 800.0);
        view.apply(Action::ToggleDual);
        assert_eq!(view.layout().spread_pages(1), 2..4);
        let short = view.layout().page_rect(2).unwrap();
        let tall = view.layout().page_rect(3).unwrap();
        assert!(tall.y < short.y, "page 3 is the tall one");
        let top = tall.y + 1.0;
        view.scrolled_to(0.0, top);
        assert_eq!(view.offset().1, top);
        view.apply(Action::ScrollScreenUp);
        assert_eq!(
            view.take_screen_edge()
                .and_then(|p| view.layout().content_point(p)),
            Some((0.0, top))
        );
    }

    /// Paging down to the end from within a margin's height of it moves
    /// the view, but the old edge is below the last page.
    #[test]
    fn no_edge_below_the_last_page() {
        let mut view = letter_view();
        let end = view.layout().content_height() - 800.0;
        view.scrolled_to(0.0, end - 6.0);
        view.apply(Action::ScrollScreenDown);
        assert_eq!(view.offset(), (0.0, end));
        assert_eq!(view.take_screen_edge(), None);
    }

    /// The same in the first row, where the short page's top is below the
    /// first row's: the edge is on the tall page and is kept.
    #[test]
    fn edge_beside_a_short_first_page_in_a_spread() {
        let mut sizes = vec![size(612.0, 792.0); 10];
        sizes[0] = size(612.0, 396.0);
        let mut view = View::new(sizes);
        view.set_viewport_size(636.0, 800.0);
        view.apply(Action::ToggleDual);
        assert_eq!(view.layout().spread_pages(0), 0..2);
        let short = view.layout().page_rect(0).unwrap();
        let tall = view.layout().page_rect(1).unwrap();
        assert!(tall.y + 1.0 < short.y, "page 1 is the tall one");
        let top = tall.y + 1.0;
        view.scrolled_to(0.0, top);
        view.apply(Action::ScrollScreenUp);
        assert_eq!(view.offset().1, 0.0);
        assert_eq!(
            view.take_screen_edge()
                .and_then(|p| view.layout().content_point(p)),
            Some((0.0, top))
        );
    }

    #[test]
    fn no_edge_without_a_screen_scroll() {
        let mut view = letter_view();
        view.apply(Action::ScrollScreenUp);
        assert_eq!(view.take_screen_edge(), None, "nothing moved");
        view.apply(Action::ScrollDown);
        assert_eq!(view.take_screen_edge(), None, "an arrow step");
    }

    #[test]
    fn paged_edge_when_scrolling_not_when_flipping() {
        let mut view = paged_view();
        view.apply(Action::ScrollScreenDown);
        assert_eq!(view.take_screen_edge().map(|p| p.page), Some(0));
        view.apply(Action::ScrollScreenDown);
        assert_eq!(view.current_spread(), Some(1));
        assert_eq!(view.take_screen_edge(), None);
    }

    /// `letter_view` switched to paged mode at the top of page 0.
    fn paged_view() -> View {
        let mut view = letter_view();
        view.apply(Action::ToggleContinuous);
        view
    }

    #[test]
    fn toggle_continuous_shows_centre_page_from_top() {
        let mut view = letter_view();
        view.scrolled_to(0.0, 3000.0);
        let page = doc_at(&view, (318.0, 400.0)).page;
        view.apply(Action::ToggleContinuous);
        assert!(!view.continuous());
        assert_eq!(view.current_spread(), Some(page));
        assert_eq!(view.offset().1, 0.0);
    }

    #[test]
    fn toggle_back_keeps_centre_page_visible() {
        let mut view = letter_view();
        view.scrolled_to(0.0, 3000.0);
        let page = doc_at(&view, (318.0, 400.0)).page;
        view.apply(Action::ToggleContinuous);
        view.apply(Action::ToggleContinuous);
        assert!(view.continuous());
        let rect = view.layout().page_rect(page).unwrap();
        let top = view.offset().1;
        assert!(rect.y < top + 800.0 && rect.y + rect.height > top);
    }

    #[test]
    fn set_view_mode_takes_both_axes_at_once() {
        let mut view = letter_view();
        view.scrolled_to(0.0, 3000.0);
        for mode in ViewMode::ALL {
            let page = doc_at(&view, (160.0, 400.0)).page;
            view.set_view_mode(mode);
            assert_eq!(view.view_mode(), mode, "{mode:?}");
            assert_eq!(
                doc_at(&view, (160.0, 400.0)).page,
                page,
                "{mode:?} moved off page {page}"
            );
        }
    }

    #[test]
    fn set_view_mode_leaves_pairing_and_gaps_alone() {
        let mut view = letter_view();
        view.apply(Action::ToggleDual);
        view.apply(Action::ToggleGapless);
        let (odd_left, gapless) = (view.odd_left(), view.gapless());
        assert!(gapless, "the toggle left gapless off");
        view.set_view_mode(ViewMode {
            dual: false,
            continuous: false,
        });
        assert!(!view.dual() && !view.continuous());
        assert_eq!((view.odd_left(), view.gapless()), (odd_left, gapless));
    }

    #[test]
    fn paged_page_down_scrolls_then_flips() {
        let mut view = paged_view();
        assert_eq!(view.current_spread(), Some(0));
        view.apply(Action::ScrollScreenDown);
        assert_eq!((view.current_spread(), view.offset().1), (Some(0), 16.0));
        view.apply(Action::ScrollScreenDown);
        assert_eq!((view.current_spread(), view.offset().1), (Some(1), 0.0));
    }

    #[test]
    fn paged_page_up_flips_to_bottom() {
        let mut view = paged_view();
        view.apply(Action::ScrollScreenDown);
        view.apply(Action::ScrollScreenDown);
        view.apply(Action::ScrollScreenUp);
        assert_eq!((view.current_spread(), view.offset().1), (Some(0), 16.0));
    }

    #[test]
    fn paged_flip_stops_at_ends() {
        let mut view = paged_view();
        view.apply(Action::ScrollScreenUp);
        assert_eq!((view.current_spread(), view.offset().1), (Some(0), 0.0));

        let mut view = letter_view();
        view.scrolled_to(0.0, 1e6);
        view.apply(Action::ToggleContinuous);
        assert_eq!(view.current_spread(), Some(9));
        view.apply(Action::ScrollScreenDown);
        view.apply(Action::ScrollScreenDown);
        assert_eq!((view.current_spread(), view.offset().1), (Some(9), 16.0));
    }

    #[test]
    fn paged_zoomed_scrolls_screenfuls() {
        let mut view = paged_view();
        for _ in 0..4 {
            view.apply(Action::ZoomIn);
        }
        view.scrolled_to(0.0, 0.0);
        let max_y = view.layout().content_height() - 800.0;
        view.apply(Action::ScrollScreenDown);
        assert_eq!((view.current_spread(), view.offset().1), (Some(0), 784.0));
        view.apply(Action::ScrollScreenDown);
        assert_eq!((view.current_spread(), view.offset().1), (Some(0), max_y));
        view.apply(Action::ScrollScreenDown);
        assert_eq!((view.current_spread(), view.offset().1), (Some(1), 0.0));
    }

    #[test]
    fn paged_scroll_clamped_to_page() {
        let mut view = paged_view();
        view.scrolled_to(0.0, 99_999.0);
        assert_eq!(view.offset().1, 16.0);
    }

    #[test]
    fn toggle_dual_refits_fit_width() {
        let mut view = letter_view();
        view.apply(Action::ToggleDual);
        assert!(view.dual());
        assert_eq!(view.scale(), (636.0 - 2.0 * MARGIN) / (1224.0 + PAGE_GAP));
    }

    /// The gutter grows with the pages, so the fit divides the room between
    /// the spread and the gutter at the scale it lands on, and no room is
    /// left over.
    #[test]
    fn fit_width_dual_fills_the_room_with_the_scaled_gap() {
        let mut view = letter_view();
        view.apply(Action::ToggleDual);
        assert_eq!(view.layout().content_width(), 636.0);
        let (left, right) = (
            view.layout().page_rect(0).unwrap(),
            view.layout().page_rect(1).unwrap(),
        );
        let drawn = right.x - (left.x + left.width);
        assert!((drawn - PAGE_GAP * view.scale()).abs() < 0.01, "{drawn}");
    }

    #[test]
    fn fit_page_in_paged_dual_fits_spread() {
        let mut view = View::new(vec![size(612.0, 792.0); 10]);
        view.set_viewport_size(1260.0, 600.0);
        view.apply(Action::ToggleDual);
        view.apply(Action::ToggleContinuous);
        view.apply(Action::FitPage);
        // The width has room for the spread and its gutter; the height is the
        // one that binds here.
        let expected =
            ((1260.0 - 2.0 * MARGIN) / (1224.0 + PAGE_GAP)).min((600.0 - 2.0 * MARGIN) / 792.0);
        assert_eq!(view.scale(), expected);
    }

    /// Fit page in dual mode takes the gutter out of the width it fits into,
    /// as fit width does: a width-bound fit fills the room.
    #[test]
    fn fit_page_dual_fits_the_width_when_the_width_binds() {
        let mut view = View::new(vec![size(612.0, 792.0); 10]);
        view.set_viewport_size(700.0, 4000.0);
        view.apply(Action::ToggleDual);
        view.apply(Action::FitPage);
        assert_eq!(view.scale(), (700.0 - 2.0 * MARGIN) / (1224.0 + PAGE_GAP));
        assert_eq!(view.layout().content_width(), 700.0);
    }

    #[test]
    fn wheel_flips_when_page_fits() {
        let mut view = paged_view();
        view.apply(Action::FitPage);
        view.wheel_flip(true);
        assert_eq!(view.current_spread(), Some(1));
        view.wheel_flip(false);
        assert_eq!(view.current_spread(), Some(0));
    }

    #[test]
    fn wheel_does_not_flip_when_page_is_taller() {
        // Fit width leaves the Letter page 16 points taller than the window.
        let mut view = paged_view();
        view.wheel_flip(true);
        assert_eq!(view.current_spread(), Some(0));
    }

    #[test]
    fn wheel_flip_stops_at_ends() {
        let mut view = paged_view();
        view.apply(Action::FitPage);
        view.wheel_flip(false);
        assert_eq!(view.current_spread(), Some(0));
    }

    #[test]
    fn wheel_flip_ignored_in_continuous_mode() {
        let mut view = letter_view();
        view.apply(Action::FitPage);
        let before = view.offset();
        view.wheel_flip(true);
        assert_eq!(view.offset(), before);
    }

    #[test]
    fn arrows_scroll_a_step_in_continuous_mode() {
        let mut view = letter_view();
        view.apply(Action::ScrollDown);
        assert_eq!(view.offset().1, SCROLL_STEP);
        view.apply(Action::ScrollUp);
        view.apply(Action::ScrollUp);
        assert_eq!(view.offset().1, 0.0);
    }

    #[test]
    fn arrows_flip_when_page_fits() {
        let mut view = paged_view();
        view.apply(Action::FitPage);
        view.apply(Action::ScrollDown);
        assert_eq!(view.current_spread(), Some(1));
        view.apply(Action::ScrollRight);
        assert_eq!(view.current_spread(), Some(2));
        view.apply(Action::ScrollLeft);
        assert_eq!(view.current_spread(), Some(1));
        view.apply(Action::ScrollUp);
        assert_eq!(view.current_spread(), Some(0));
        view.apply(Action::ScrollLeft);
        assert_eq!(view.current_spread(), Some(0));
    }

    #[test]
    fn arrows_scroll_tall_page_in_paged_mode() {
        // Fit width leaves the Letter page 16 points taller than the window.
        let mut view = paged_view();
        view.apply(Action::ScrollDown);
        assert_eq!(view.current_spread(), Some(0));
        assert!(view.offset().1 > 0.0);
    }

    #[test]
    fn arrows_scroll_sideways_when_zoomed_in() {
        let mut view = letter_view();
        for _ in 0..3 {
            view.apply(Action::ZoomIn);
        }
        let (x, y) = view.offset();
        view.apply(Action::ScrollRight);
        assert_eq!(view.offset(), (x + SCROLL_STEP, y));
        view.apply(Action::ScrollLeft);
        assert_eq!(view.offset(), (x, y));
    }

    #[test]
    fn left_right_scroll_wide_page_that_fits_vertically() {
        // Landscape pages: zoomed in, wider than the window but not taller.
        let mut view = View::new(vec![size(792.0, 612.0); 10]);
        view.set_viewport_size(636.0, 800.0);
        view.apply(Action::ToggleContinuous);
        view.apply(Action::FitPage);
        view.apply(Action::ZoomIn);
        assert!(view.wheel_flips());
        let (x, y) = view.offset();
        view.apply(Action::ScrollRight);
        assert_eq!(view.current_spread(), Some(0));
        assert_eq!(view.offset(), (x + SCROLL_STEP, y));
    }

    #[test]
    fn left_right_do_nothing_when_page_fits_width() {
        let mut view = letter_view();
        view.scrolled_to(0.0, 1000.0);
        let before = view.offset();
        view.apply(Action::ScrollRight);
        view.apply(Action::ScrollLeft);
        assert_eq!(view.offset(), before);
    }

    fn rect(x: f32, y: f32, width: f32, height: f32) -> noido_text::Rect {
        noido_text::Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// The centre of `r` on `page`, in viewport points.
    fn centre_on_screen(view: &View, page: usize, r: noido_text::Rect) -> (f32, f32) {
        on_screen(
            view,
            DocPoint {
                page,
                x: r.x + r.width / 2.0,
                y: r.y + r.height / 2.0,
            },
        )
    }

    #[test]
    fn reveal_visible_hit_does_not_move() {
        let mut view = letter_view();
        view.reveal(0, &[rect(72.0, 100.0, 50.0, 12.0)]);
        assert_eq!(view.offset(), (0.0, 0.0));
    }

    /// Zoomed and scrolled both ways, on a page away from the content's top
    /// left.
    ///
    /// The view stays where it is while `rects` are inside its edges, if
    /// only by a point. Once they are a point past an edge, they are
    /// centred, along that axis alone.
    #[test]
    fn reveal_moves_a_scrolled_view_only_for_what_is_past_its_edge() {
        let (width, height) = (636.0, 800.0);
        let hit = rect(250.0, 300.0, 50.0, 12.0);
        for dual in [false, true] {
            let mut view = letter_view();
            view.restore(&saved(ZoomMode::Custom, 3.0, true, dual, 3));
            assert_eq!(view.scale(), 3.0);
            let corner = |x, y| {
                let layout = view.layout();
                layout.content_point(DocPoint { page: 3, x, y }).unwrap()
            };
            let (left, top) = corner(250.0, 300.0);
            let (right, bottom) = corner(300.0, 312.0);
            let middle = ((left + right - width) / 2.0, (top + bottom - height) / 2.0);
            let beside = (middle.0 + 40.0, middle.1 + 40.0);
            // The offset, and where the view goes from there.
            for (from, to) in [
                ((left - 1.0, beside.1), None),
                ((right - width + 1.0, beside.1), None),
                ((beside.0, top - 1.0), None),
                ((beside.0, bottom - height + 1.0), None),
                ((left + 1.0, beside.1), Some((middle.0, beside.1))),
                ((right - width - 1.0, beside.1), Some((middle.0, beside.1))),
                ((beside.0, top + 1.0), Some((beside.0, middle.1))),
                (
                    (beside.0, bottom - height - 1.0),
                    Some((beside.0, middle.1)),
                ),
            ] {
                view.scrolled_to(from.0, from.1);
                assert_near(view.offset(), from, 0.01);
                view.reveal(3, &[hit]);
                assert_near(view.offset(), to.unwrap_or(from), 0.1);
            }
        }
    }

    #[test]
    fn reveal_centres_hit_vertically() {
        let mut view = letter_view();
        let hit = rect(72.0, 300.0, 50.0, 12.0);
        view.reveal(5, &[hit]);
        let (_, y) = centre_on_screen(&view, 5, hit);
        assert!((y - 400.0).abs() < 1.0, "{y}");
    }

    #[test]
    fn reveal_keeps_zoom() {
        let mut view = letter_view();
        view.apply(Action::ZoomIn);
        let scale = view.scale();
        view.reveal(5, &[rect(72.0, 300.0, 50.0, 12.0)]);
        assert_eq!(view.scale(), scale);
        assert_eq!(view.mode(), ZoomMode::Custom);
    }

    #[test]
    fn reveal_centres_horizontally_when_zoomed() {
        let mut view = letter_view();
        while view.scale() < 2.0 {
            view.apply(Action::ZoomIn);
        }
        view.scrolled_to(0.0, 0.0);
        // Off screen to the right, but far enough from the edge to centre.
        let hit = rect(380.0, 300.0, 40.0, 12.0);
        view.reveal(2, &[hit]);
        let (x, y) = centre_on_screen(&view, 2, hit);
        assert!((x - 318.0).abs() < 1.0, "{x}");
        assert!((y - 400.0).abs() < 1.0, "{y}");
    }

    #[test]
    fn reveal_two_rects_uses_their_union() {
        let mut view = letter_view();
        let (a, b) = (
            rect(500.0, 300.0, 40.0, 12.0),
            rect(72.0, 320.0, 30.0, 12.0),
        );
        view.reveal(6, &[a, b]);
        let (_, top) = on_screen(
            &view,
            DocPoint {
                page: 6,
                x: 0.0,
                y: 300.0,
            },
        );
        let (_, bottom) = on_screen(
            &view,
            DocPoint {
                page: 6,
                x: 0.0,
                y: 332.0,
            },
        );
        assert!(((top + bottom) / 2.0 - 400.0).abs() < 1.0, "{top} {bottom}");
    }

    #[test]
    fn reveal_in_paged_mode_shows_spread() {
        let mut view = letter_view();
        view.apply(Action::ToggleContinuous);
        view.reveal(7, &[rect(72.0, 300.0, 50.0, 12.0)]);
        assert_eq!(view.current_spread(), Some(7));
        assert!(!view.continuous());
    }

    #[test]
    fn reveal_in_paged_zoomed_scrolls_within_page() {
        let mut view = letter_view();
        view.apply(Action::ToggleContinuous);
        for _ in 0..4 {
            view.apply(Action::ZoomIn);
        }
        // Below the view, but far enough from the bottom to centre.
        let hit = rect(72.0, 400.0, 50.0, 12.0);
        view.reveal(3, &[hit]);
        assert_eq!(view.current_spread(), Some(3));
        let (_, y) = centre_on_screen(&view, 3, hit);
        assert!((y - 400.0).abs() < 1.0, "{y}");
    }

    #[test]
    fn reveal_hit_larger_than_view_centres() {
        let mut view = letter_view();
        let hit = rect(10.0, 0.0, 590.0, 790.0);
        view.reveal(4, &[hit]);
        let (_, y) = centre_on_screen(&view, 4, hit);
        assert!((y - 400.0).abs() < 1.0, "{y}");
    }

    #[test]
    fn reveal_bad_page_is_ignored() {
        let mut view = letter_view();
        view.reveal(99, &[rect(72.0, 300.0, 50.0, 12.0)]);
        view.reveal(3, &[]);
        assert_eq!(view.offset(), (0.0, 0.0));
    }

    fn dest(page: usize, x: Option<f32>, y: Option<f32>) -> Destination {
        Destination { page, x, y }
    }

    fn point(page: usize, x: f32, y: f32) -> DocPoint {
        DocPoint { page, x, y }
    }

    #[test]
    fn go_to_target_centres_point_in_continuous() {
        let mut view = letter_view();
        view.go_to_target(&dest(5, Some(72.0), Some(300.0)));
        let (x, y) = on_screen(&view, point(5, 72.0, 300.0));
        assert!((y - 400.0).abs() < 1.0, "{y}");
        assert!((0.0..636.0).contains(&x), "{x}");
    }

    #[test]
    fn go_to_target_near_end_is_clamped() {
        let mut view = letter_view();
        view.go_to_target(&dest(9, None, Some(700.0)));
        let max = view.layout().content_height() - 800.0;
        assert!((view.offset().1 - max).abs() < 0.01);
    }

    #[test]
    fn go_to_target_without_y_shows_page_top() {
        let mut view = letter_view();
        view.go_to_target(&dest(4, Some(72.0), None));
        let rect = view.layout().page_rect(4).unwrap();
        assert!((view.offset().1 - (rect.y - MARGIN)).abs() < 0.01);
    }

    #[test]
    fn go_to_target_keeps_x_when_visible() {
        let mut view = letter_view();
        while view.scale() < 2.0 {
            view.apply(Action::ZoomIn);
        }
        view.scrolled_to(100.0, 0.0);
        // Page x 85 is at content x 12 + 85 * scale: on screen at scale 2.
        view.go_to_target(&dest(3, Some(85.0), Some(300.0)));
        assert_eq!(view.offset().0, 100.0);
    }

    #[test]
    fn go_to_target_brings_x_into_view_when_zoomed() {
        let mut view = letter_view();
        while view.scale() < 2.0 {
            view.apply(Action::ZoomIn);
        }
        view.scrolled_to(0.0, 0.0);
        view.go_to_target(&dest(2, Some(400.0), Some(300.0)));
        let (x, y) = on_screen(&view, point(2, 400.0, 300.0));
        assert!((x - 318.0).abs() < 1.0, "{x}");
        assert!((y - 400.0).abs() < 1.0, "{y}");
    }

    #[test]
    fn go_to_target_in_paged_shows_spread() {
        let mut view = paged_view();
        view.go_to_target(&dest(6, Some(72.0), Some(300.0)));
        assert!(!view.continuous());
        assert_eq!(view.current_spread(), Some(6));
        assert_eq!(view.offset().1, 0.0);
    }

    #[test]
    fn go_to_target_in_paged_zoomed_reveals_point() {
        let mut view = paged_view();
        for _ in 0..4 {
            view.apply(Action::ZoomIn);
        }
        view.go_to_target(&dest(3, Some(72.0), Some(600.0)));
        assert_eq!(view.current_spread(), Some(3));
        let (x, y) = on_screen(&view, point(3, 72.0, 600.0));
        assert!(
            (0.0..=636.0).contains(&x) && (0.0..=800.0).contains(&y),
            "{x}, {y}"
        );
    }

    #[test]
    fn go_to_target_keeps_zoom() {
        let mut view = letter_view();
        view.apply(Action::ZoomIn);
        let scale = view.scale();
        view.go_to_target(&dest(5, Some(72.0), Some(300.0)));
        assert_eq!(view.scale(), scale);
        assert_eq!(view.mode(), ZoomMode::Custom);
        assert!(view.continuous());
    }

    #[test]
    fn go_to_target_past_end_goes_to_last_page() {
        let mut view = paged_view();
        view.go_to_target(&dest(42, None, None));
        assert_eq!(view.current_spread(), Some(9));
    }

    #[test]
    fn go_to_page_continuous_puts_top_at_top() {
        let mut view = letter_view();
        view.go_to_page(4);
        let rect = view.layout().page_rect(4).unwrap();
        assert!((view.offset().1 - (rect.y - MARGIN)).abs() < 0.01);
        assert_eq!(view.mode(), ZoomMode::FitWidth);
        assert_eq!(view.scale(), 1.0);
        assert!(view.continuous());
    }

    #[test]
    fn go_to_page_keeps_custom_zoom() {
        let mut view = letter_view();
        view.apply(Action::ZoomIn);
        view.apply(Action::ZoomIn);
        let scale = view.scale();
        view.go_to_page(3);
        assert_eq!(view.mode(), ZoomMode::Custom);
        assert_eq!(view.scale(), scale);
        let rect = view.layout().page_rect(3).unwrap();
        assert!((rect.y - view.offset().1 - MARGIN).abs() < 0.01);
    }

    #[test]
    fn go_to_page_paged_shows_spread() {
        let mut view = paged_view();
        view.apply(Action::ScrollScreenDown);
        view.go_to_page(6);
        assert!(!view.continuous());
        assert_eq!(view.current_spread(), Some(6));
        assert_eq!(view.offset().1, 0.0);
    }

    #[test]
    fn go_to_page_paged_dual_shows_spread_of_page() {
        let mut view = paged_view();
        view.apply(Action::ToggleDual);
        view.go_to_page(4);
        assert!(view.dual());
        assert_eq!(view.current_spread(), Some(view.layout().spread_of(4)));
        assert_eq!(view.offset().1, 0.0);
    }

    #[test]
    fn go_to_last_page_clamps() {
        let mut view = letter_view();
        view.go_to_page(99);
        let rect = view.layout().page_rect(9).unwrap();
        assert_eq!(view.offset().1, rect.y - MARGIN);
        // Zoomed out, the last page can't reach the top: scrolled to the end.
        for _ in 0..3 {
            view.apply(Action::ZoomOut);
        }
        view.go_to_page(9);
        assert_eq!(view.offset().1, view.max_offset().1);
        let mut view = paged_view();
        view.go_to_page(99);
        assert_eq!(
            view.current_spread(),
            Some(view.layout().spread_count() - 1)
        );
    }

    #[test]
    fn go_to_page_with_zero_pages_is_safe() {
        let mut view = View::new(vec![]);
        view.set_viewport_size(636.0, 800.0);
        view.go_to_page(0);
        assert_eq!(view.offset(), (0.0, 0.0));
    }

    #[test]
    fn zero_pages_is_safe() {
        let mut view = View::new(vec![]);
        view.set_viewport_size(636.0, 800.0);
        for action in [
            Action::ZoomIn,
            Action::ZoomOut,
            Action::FitWidth,
            Action::FitPage,
            Action::ScrollScreenDown,
            Action::ScrollScreenUp,
            Action::FirstPage,
            Action::LastPage,
            Action::ToggleContinuous,
            Action::ScrollScreenDown,
            Action::ScrollScreenUp,
            Action::ToggleDual,
            Action::FitPage,
            Action::ToggleContinuous,
        ] {
            view.apply(action);
        }
        view.zoom_by(2.0, Some((10.0, 10.0)));
        view.wheel_flip(true);
        view.scrolled_to(100.0, 100.0);
        assert_eq!(view.offset(), (0.0, 0.0));
    }

    fn saved(zoom: ZoomMode, scale: f32, continuous: bool, dual: bool, page: usize) -> ViewState {
        ViewState {
            zoom,
            scale,
            continuous,
            dual,
            odd_left: true,
            gapless: false,
            centre: DocPoint {
                page,
                // The horizontal centre of a fit-width page: reachable.
                x: 306.0,
                y: 400.0,
            },
        }
    }

    fn assert_same_state(a: ViewState, b: ViewState) {
        assert_eq!(
            (
                a.zoom,
                a.continuous,
                a.dual,
                a.odd_left,
                a.gapless,
                a.centre.page
            ),
            (
                b.zoom,
                b.continuous,
                b.dual,
                b.odd_left,
                b.gapless,
                b.centre.page
            )
        );
        assert!((a.scale - b.scale).abs() < 1e-4, "{a:?} vs {b:?}");
        assert_near((a.centre.x, a.centre.y), (b.centre.x, b.centre.y), 0.5);
    }

    #[test]
    fn state_round_trips_in_every_mode() {
        for (continuous, dual, zoom_in) in [
            (true, false, false),
            (true, true, false),
            (false, false, false),
            (false, true, false),
            (true, false, true),
            (false, true, true),
        ] {
            let mut view = letter_view();
            if zoom_in {
                view.apply(Action::ZoomIn);
            }
            view.scrolled_to(0.0, 3000.0);
            if dual {
                view.apply(Action::ToggleDual);
            }
            if !continuous {
                view.apply(Action::ToggleContinuous);
            }
            view.scrolled_to(10.0, 40.0);
            let state = view.state().unwrap();

            let mut restored = letter_view();
            restored.restore(&state);
            assert_same_state(restored.state().unwrap(), state);
        }
    }

    #[test]
    fn state_round_trips_odd_pages_right() {
        for continuous in [true, false] {
            let mut view = letter_view();
            view.apply(Action::ToggleDual);
            view.apply(Action::ToggleOddLeft);
            if !continuous {
                view.apply(Action::ToggleContinuous);
            }
            let state = view.state().unwrap();
            assert!(!state.odd_left);
            let mut restored = letter_view();
            restored.restore(&state);
            assert!(!restored.layout().mode().odd_left);
            assert_same_state(restored.state().unwrap(), state);
        }
    }

    #[test]
    fn toggle_odd_left_in_paged_dual_shows_new_spread_of_page() {
        let mut view = paged_view();
        view.apply(Action::ToggleDual);
        view.go_to_page(4);
        assert_eq!(view.current_spread(), Some(2));
        view.apply(Action::ToggleOddLeft);
        assert!(!view.odd_left());
        // Pages 5|6 become 4|5 and 6|7: the spread holds a page of the old.
        let spread = view.current_spread().unwrap();
        let pages = view.layout().spread_pages(spread);
        assert!(pages.contains(&4) || pages.contains(&5), "{pages:?}");
        assert_eq!(view.offset().1, 0.0);
        // And back to the same spread.
        view.apply(Action::ToggleOddLeft);
        assert!(view.odd_left());
        assert_eq!(view.current_spread(), Some(2));
    }

    #[test]
    fn gapless_is_off_by_default() {
        assert!(!letter_view().gapless());
    }

    #[test]
    fn gapless_fit_width_uses_the_gap_space() {
        let mut view = View::new(vec![size(612.0, 792.0); 4]);
        view.set_viewport_size(1260.0, 800.0);
        view.apply(Action::ToggleDual);
        let with_gap = view.scale();
        view.apply(Action::ToggleGapless);
        assert!(view.gapless());
        assert!(view.scale() > with_gap, "{} vs {with_gap}", view.scale());
    }

    #[test]
    fn toggle_gapless_keeps_centre_in_continuous() {
        let mut view = letter_view();
        view.apply(Action::ToggleDual);
        view.scrolled_to(0.0, 1000.0);
        let before = doc_at(&view, (200.0, 400.0));
        view.apply(Action::ToggleGapless);
        assert!(view.gapless());
        let after = doc_at(&view, (200.0, 400.0));
        assert_eq!(after.page, before.page);
        // Fit width rescales when the gap goes, so only the place on the
        // page vertically, which the anchor pins, stays.
        assert!((after.y - before.y).abs() < 1.0, "{after:?} vs {before:?}");
    }

    #[test]
    fn toggle_gapless_in_single_paged_keeps_view() {
        let mut view = paged_view();
        view.apply(Action::ZoomIn);
        view.scrolled_to(0.0, 300.0);
        let before = view.offset();
        view.apply(Action::ToggleGapless);
        assert!(view.gapless());
        assert_eq!(view.offset(), before);
    }

    #[test]
    fn toggle_gapless_in_paged_keeps_spread_at_top() {
        let mut view = paged_view();
        view.apply(Action::ToggleDual);
        view.go_to_page(4);
        let spread = view.current_spread();
        view.apply(Action::ToggleGapless);
        assert!(view.gapless());
        assert_eq!(view.current_spread(), spread);
        assert_eq!(view.offset().1, 0.0);
    }

    #[test]
    fn state_round_trips_gapless() {
        let mut view = letter_view();
        view.apply(Action::ToggleDual);
        view.apply(Action::ToggleGapless);
        let state = view.state().unwrap();
        assert!(state.gapless);
        let mut restored = letter_view();
        restored.restore(&state);
        assert!(restored.gapless());
        assert_same_state(restored.state().unwrap(), state);
    }

    #[test]
    fn toggle_odd_left_twice_in_continuous_keeps_place() {
        let mut view = letter_view();
        view.apply(Action::ToggleDual);
        view.apply(Action::FitPage);
        view.scrolled_to(0.0, 2000.0);
        let before = view.offset();
        let page = doc_at(&view, (318.0, 400.0)).page;
        view.apply(Action::ToggleOddLeft);
        let (ox, oy) = view.offset();
        let rect = view.layout().page_rect(page).unwrap();
        assert!(rect.x - ox < 636.0 && rect.x + rect.width - ox > 0.0);
        assert!(rect.y - oy < 800.0 && rect.y + rect.height - oy > 0.0);
        view.apply(Action::ToggleOddLeft);
        assert_near(view.offset(), before, 0.5);
    }

    /// Ten Letter pages at one and a half times their size, with `at` in the
    /// middle of the view.
    fn zoomed_on(at: DocPoint, dual: bool) -> View {
        let mut view = letter_view();
        view.restore(&ViewState {
            centre: at,
            ..saved(ZoomMode::Custom, 1.5, true, dual, at.page)
        });
        assert_on(&view, at);
        assert!(view.offset().0 > 1.0 && view.offset().1 > 1.0);
        view
    }

    /// `at` is in the middle of the view.
    fn assert_on(view: &View, at: DocPoint) {
        let middle = doc_at(view, (318.0, 400.0));
        assert_eq!(middle.page, at.page);
        assert_near((middle.x, middle.y), (at.x, at.y), 0.1);
    }

    /// On either page of a spread.
    #[test]
    fn a_new_arrangement_keeps_the_middle_of_a_zoomed_view() {
        for page in [2, 3] {
            let at = DocPoint {
                page,
                x: 300.0,
                y: 250.0,
            };
            for (dual, action) in [
                (true, Action::ToggleGapless),
                (true, Action::ToggleDual),
                (false, Action::ToggleDual),
            ] {
                let mut view = zoomed_on(at, dual);
                view.apply(action);
                assert_eq!(view.scale(), 1.5);
                assert_on(&view, at);
            }
        }
    }

    #[test]
    fn a_single_page_shown_from_a_spread_is_the_one_in_the_middle() {
        for page in [2, 3] {
            let at = DocPoint {
                page,
                x: 300.0,
                y: 250.0,
            };
            let mut view = zoomed_on(at, true);
            view.set_view_mode(ViewMode {
                dual: false,
                continuous: false,
            });
            assert_eq!(view.current_spread(), Some(page));
            assert_near((view.offset().1, 0.0), (0.0, 0.0), 0.01);
        }
    }

    /// Page index 3 is on the right with one pairing and on the left with
    /// the other. It keeps its place; looked at from the page beside it, it
    /// keeps the height, and is the page in view.
    #[test]
    fn another_pairing_keeps_the_place_in_a_zoomed_view() {
        let at = |page| DocPoint {
            page,
            x: 300.0,
            y: 250.0,
        };
        let mut view = zoomed_on(at(3), true);
        let before = view.offset();
        view.apply(Action::ToggleOddLeft);
        assert_on(&view, at(3));
        view.apply(Action::ToggleOddLeft);
        assert_on(&view, at(3));
        assert_near(view.offset(), before, 0.1);

        let mut view = zoomed_on(at(2), true);
        view.apply(Action::ToggleOddLeft);
        let middle = doc_at(&view, (318.0, 400.0));
        assert_eq!(middle.page, 3);
        assert!((middle.y - 250.0).abs() < 0.1, "{middle:?}");
    }

    #[test]
    fn toggle_odd_left_in_single_mode_keeps_view() {
        let mut view = paged_view();
        view.apply(Action::ZoomIn);
        view.scrolled_to(0.0, 300.0);
        let before = view.offset();
        view.apply(Action::ToggleOddLeft);
        assert!(!view.odd_left());
        assert_eq!(view.offset(), before);
    }

    #[test]
    fn restore_before_viewport_lands_on_centre() {
        let state = saved(ZoomMode::FitWidth, 1.0, true, false, 6);
        let mut view = View::new(vec![size(612.0, 792.0); 10]);
        view.restore(&state);
        view.set_viewport_size(636.0, 800.0);
        let centre = doc_at(&view, (318.0, 400.0));
        assert_eq!(centre.page, 6);
        assert_near((centre.x, centre.y), (306.0, 400.0), 0.5);
    }

    /// A viewport with no room, or one that isn't finite, is no viewport:
    /// taking it as real would refit to the smallest zoom and lose the
    /// reader's place, which the next save would keep.
    #[test]
    fn a_viewport_with_no_room_keeps_the_place() {
        let mut view = letter_view();
        view.scrolled_to(0.0, 3000.0);
        let place = view.place().unwrap();
        let before = (view.offset(), view.scale(), view.viewport_size());
        for (width, height) in [
            (0.0, 0.0),
            (0.0, 800.0),
            (-0.0, 800.0),
            (-1.0, 800.0),
            (636.0, 0.0),
            (800.0, -1.0),
            (f32::NAN, 800.0),
            (800.0, f32::NAN),
            (f32::INFINITY, 800.0),
            (800.0, f32::INFINITY),
            (f32::NEG_INFINITY, 800.0),
            (800.0, f32::NEG_INFINITY),
        ] {
            view.set_viewport_size(width, height);
            assert_eq!(
                (view.offset(), view.scale(), view.viewport_size()),
                before,
                "{width}×{height} was taken as a real viewport"
            );
        }
        // A real size after them finds the place still there.
        view.set_viewport_size(700.0, 800.0);
        assert_eq!(view.place().unwrap().page, place.page);
    }

    /// The first real size places a restored place; a first viewport with
    /// no room must leave it pending until a size with room.
    #[test]
    fn a_first_viewport_with_no_room_leaves_the_pending_place() {
        let state = saved(ZoomMode::FitWidth, 1.0, true, false, 6);
        let mut view = View::new(vec![size(612.0, 792.0); 10]);
        view.restore(&state);
        view.set_viewport_size(636.0, 0.0);
        view.set_viewport_size(0.0, 0.0);
        view.set_viewport_size(636.0, 800.0);
        let centre = doc_at(&view, (318.0, 400.0));
        assert_eq!(centre.page, 6);
        assert_near((centre.x, centre.y), (306.0, 400.0), 0.5);
    }

    #[test]
    fn restore_fit_width_refits_new_window() {
        let state = letter_view().state().unwrap();
        let mut view = View::new(vec![size(612.0, 792.0); 10]);
        view.restore(&state);
        view.set_viewport_size(1248.0, 800.0);
        assert_eq!(view.mode(), ZoomMode::FitWidth);
        assert_eq!(view.scale(), 2.0);
    }

    #[test]
    fn restore_clamps_stale_state() {
        let mut view = letter_view();
        view.restore(&saved(ZoomMode::Custom, 50.0, true, false, 99));
        assert_eq!(view.scale(), MAX_ZOOM);
        assert_eq!(doc_at(&view, (318.0, 400.0)).page, 9);
    }

    #[test]
    fn restore_paged_shows_saved_spread() {
        let mut view = letter_view();
        view.restore(&saved(ZoomMode::FitWidth, 1.0, false, true, 5));
        assert!(view.dual());
        assert_eq!(view.current_spread(), Some(2));
    }

    #[test]
    fn restore_ignores_non_finite_values() {
        let mut state = saved(ZoomMode::Custom, f32::NAN, true, false, 4);
        state.centre.x = f32::NAN;
        state.centre.y = f32::INFINITY;
        let mut view = View::new(vec![size(612.0, 792.0); 10]);
        view.restore(&state);
        view.set_viewport_size(636.0, 800.0);
        let restored = view.state().unwrap();
        assert!(restored.scale.is_finite());
        assert!(restored.centre.x.is_finite() && restored.centre.y.is_finite());
        let (x, y) = view.offset();
        assert!(x.is_finite() && y.is_finite());
        assert_eq!(restored.centre.page, 4);
    }

    #[test]
    fn restore_keeps_point_on_its_page() {
        let mut state = saved(ZoomMode::FitWidth, 1.0, true, false, 4);
        state.centre.y = 5000.0;
        let mut view = letter_view();
        view.restore(&state);
        assert_eq!(doc_at(&view, (318.0, 400.0)).page, 4);
    }

    #[test]
    fn centre_page_follows_scroll() {
        let mut view = letter_view();
        view.scrolled_to(0.0, 3000.0);
        assert_eq!(view.centre_page(), Some(doc_at(&view, (318.0, 400.0)).page));
        assert_eq!(view.centre_page(), Some(4));
        assert_eq!(View::new(vec![]).centre_page(), None);
    }

    #[test]
    fn restore_with_zero_pages_does_nothing() {
        let mut view = View::new(vec![]);
        view.restore(&saved(ZoomMode::Custom, 2.0, false, true, 3));
        view.set_viewport_size(636.0, 800.0);
        assert!(view.state().is_none());
        assert!(view.continuous());
        assert_eq!(view.offset(), (0.0, 0.0));
    }

    #[test]
    fn place_is_the_viewport_centre() {
        let mut view = letter_view();
        view.scrolled_to(0.0, 3000.0);
        assert_eq!(view.place(), Some(doc_at(&view, (318.0, 400.0))));
        assert_eq!(View::new(vec![]).place(), None);
    }

    #[test]
    fn restore_place_keeps_zoom_and_modes() {
        let mut view = letter_view();
        view.apply(Action::ZoomIn);
        view.apply(Action::ToggleDual);
        view.apply(Action::ToggleContinuous);
        let before = (view.mode(), view.scale(), view.dual(), view.continuous());
        view.restore_place(&DocPoint {
            page: 5,
            x: 100.0,
            y: 200.0,
        });
        assert_eq!(
            (view.mode(), view.scale(), view.dual(), view.continuous()),
            before
        );
        assert_eq!(view.centre_page(), Some(5));
    }

    #[test]
    fn restore_place_paged_shows_target_spread() {
        let mut view = letter_view();
        view.apply(Action::ToggleContinuous);
        assert!(!view.continuous());
        view.restore_place(&DocPoint {
            page: 5,
            x: 10.0,
            y: 20.0,
        });
        assert_eq!(view.current_spread(), Some(5));
    }

    #[test]
    fn restore_place_clamps_a_stale_page() {
        let mut view = letter_view();
        view.restore_place(&DocPoint {
            page: 99,
            x: 100.0,
            y: 200.0,
        });
        assert_eq!(view.place().unwrap().page, 9);
    }

    #[test]
    fn restore_place_clamps_a_point_to_its_page() {
        let mut edge = letter_view();
        edge.restore_place(&DocPoint {
            page: 4,
            x: 612.0,
            y: 792.0,
        });
        let mut past = letter_view();
        past.restore_place(&DocPoint {
            page: 4,
            x: 1e9,
            y: 1e9,
        });
        assert_eq!(past.place(), edge.place());
        assert_eq!(past.offset(), edge.offset());
    }

    #[test]
    fn restore_place_ignores_non_finite_values() {
        let mut view = letter_view();
        view.restore_place(&DocPoint {
            page: 4,
            x: f32::NAN,
            y: f32::INFINITY,
        });
        let placed = view.place().unwrap();
        assert!(placed.x.is_finite() && placed.y.is_finite());
        assert_eq!(placed.page, 4);
    }

    #[test]
    fn restore_place_with_zero_pages_does_nothing() {
        let mut view = View::new(vec![]);
        view.restore_place(&DocPoint {
            page: 3,
            x: 10.0,
            y: 20.0,
        });
        view.set_viewport_size(636.0, 800.0);
        assert!(view.place().is_none());
        assert_eq!(view.offset(), (0.0, 0.0));
    }

    /// A view zoomed out until three pages fill its viewport.
    fn wide_view() -> View {
        let mut view = letter_view();
        for _ in 0..4 {
            view.apply(Action::ZoomOut);
        }
        view
    }

    #[test]
    fn band_around_a_point_is_what_the_view_shows_there() {
        let mut view = wide_view();
        view.go_to_page(4);
        let point = view.place().unwrap();
        let (_, top) = view.offset();
        let (_, height) = view.viewport_size();
        assert_eq!(
            view.band_around(&point),
            view.layout().visible_pages(top, top + height)
        );
        assert!(view.band_around(&point).len() >= 3, "one page only");
    }

    #[test]
    fn band_around_a_point_in_a_gap_is_where_the_restore_lands() {
        let mut view = wide_view();
        // Past the bottom of page 2: the gap below it, which a restore clamps
        // to the page.
        let point = DocPoint {
            page: 2,
            x: 10.0,
            y: 800.0,
        };
        let band = view.band_around(&point);
        view.restore_place(&point);
        let (_, top) = view.offset();
        let (_, height) = view.viewport_size();
        assert_eq!(band, view.layout().visible_pages(top, top + height));
    }

    #[test]
    fn band_around_near_the_top_is_what_the_clamped_restore_shows() {
        let mut view = wide_view();
        // Above the viewport centre, so the restore clamps its offset up.
        let point = DocPoint {
            page: 0,
            x: 10.0,
            y: 10.0,
        };
        let band = view.band_around(&point);
        view.restore_place(&point);
        let (_, top) = view.offset();
        let (_, height) = view.viewport_size();
        assert_eq!(band, view.layout().visible_pages(top, top + height));
    }

    #[test]
    fn band_around_a_continuous_fit_page_target_uses_the_targets_fit() {
        // Mixed sizes: restoring to the large page re-fits the view, so the
        // band is what the viewport shows at that page's fit, not this one's.
        let mut view = View::new(vec![
            size(306.0, 396.0),
            size(306.0, 396.0),
            size(1224.0, 1584.0),
            size(306.0, 396.0),
            size(306.0, 396.0),
        ]);
        view.set_viewport_size(636.0, 800.0);
        view.apply(Action::FitPage);
        let point = DocPoint {
            page: 2,
            x: 10.0,
            y: 10.0,
        };
        let band = view.band_around(&point);
        view.restore_place(&point);
        let (_, top) = view.offset();
        let (_, height) = view.viewport_size();
        assert_eq!(band, view.layout().visible_pages(top, top + height));
    }

    #[test]
    fn band_around_a_paged_target_is_its_spread() {
        let mut view = letter_view();
        view.apply(Action::ToggleContinuous);
        view.apply(Action::ToggleDual);
        let point = DocPoint {
            page: 7,
            x: 10.0,
            y: 20.0,
        };
        let layout = view.layout();
        assert_eq!(
            view.band_around(&point),
            layout.spread_pages(layout.spread_of(7))
        );
        assert_eq!(view.band_around(&point).len(), 2);
    }

    #[test]
    fn band_around_with_no_pages_is_empty() {
        let view = View::new(vec![]);
        assert_eq!(
            view.band_around(&DocPoint {
                page: 0,
                x: 0.0,
                y: 0.0
            }),
            0..0
        );
    }

    fn defaults_view(defaults: Defaults) -> View {
        let mut view = View::with_defaults(vec![size(612.0, 792.0); 10], &defaults);
        view.set_viewport_size(636.0, 800.0);
        view
    }

    #[test]
    fn with_defaults_paged_starts_on_first_spread() {
        let view = defaults_view(Defaults {
            continuous: false,
            ..Defaults::default()
        });
        assert!(!view.continuous());
        assert_eq!(view.current_spread(), Some(0));
        assert_eq!(view.offset().1, 0.0);
    }

    #[test]
    fn with_defaults_gapless() {
        let view = defaults_view(Defaults {
            dual: true,
            gapless: true,
            ..Defaults::default()
        });
        assert!(view.gapless());
        assert_eq!(
            view.layout().page_rect(1).unwrap().x,
            view.layout().page_rect(0).unwrap().x + 612.0 * view.scale()
        );
    }

    #[test]
    fn with_defaults_dual_and_pairing() {
        let view = defaults_view(Defaults {
            dual: true,
            odd_left: false,
            ..Defaults::default()
        });
        assert!(view.dual());
        assert!(!view.odd_left());
        assert!(view.continuous());
        assert_eq!(view.offset(), (0.0, 0.0));
    }

    #[test]
    fn with_defaults_fit_page() {
        let view = defaults_view(Defaults {
            zoom: StartZoom::FitPage,
            ..Defaults::default()
        });
        let mut fitted = letter_view();
        fitted.apply(Action::FitPage);
        assert_eq!(view.mode(), ZoomMode::FitPage);
        assert_eq!(view.scale(), fitted.scale());
    }

    #[test]
    fn with_defaults_fixed_zoom_survives_first_viewport() {
        let view = defaults_view(Defaults {
            zoom: StartZoom::Fixed,
            zoom_percent: 150,
            dual: true,
            ..Defaults::default()
        });
        assert_eq!(view.mode(), ZoomMode::Custom);
        assert_eq!(view.scale(), 1.5);
        assert_eq!(view.offset().1, 0.0);
    }

    #[test]
    fn with_defaults_on_zero_pages() {
        let mut view = View::with_defaults(
            vec![],
            &Defaults {
                continuous: false,
                zoom: StartZoom::Fixed,
                ..Defaults::default()
            },
        );
        view.set_viewport_size(636.0, 800.0);
        assert!(view.state().is_none());
    }

    #[test]
    fn open_settings_leaves_view_alone() {
        let mut view = letter_view();
        view.apply(Action::ScrollScreenDown);
        let before = (view.offset(), view.scale(), view.mode());
        view.apply(Action::OpenSettings);
        assert_eq!((view.offset(), view.scale(), view.mode()), before);
    }

    #[test]
    fn show_document_info_leaves_view_alone() {
        let mut view = letter_view();
        view.apply(Action::ScrollScreenDown);
        let before = (view.offset(), view.scale(), view.mode());
        view.apply(Action::ShowDocumentInfo);
        assert_eq!((view.offset(), view.scale(), view.mode()), before);
    }
}

#[cfg(test)]
mod reading_point_tests {
    use super::*;
    use crate::PAGE_GAP;

    /// `pages` pages of 300x400 at scale 1, centred on page `page` at
    /// y 200, in a 700-wide viewport of `height` (tall, so the centre stays put).
    fn view_at(
        pages: usize,
        continuous: bool,
        dual: bool,
        odd_left: bool,
        gapless: bool,
        page: usize,
        height: f32,
    ) -> View {
        let mut view = View::new(vec![
            Size {
                width: 300.0,
                height: 400.0
            };
            pages
        ]);
        view.set_viewport_size(700.0, height);
        view.restore(&ViewState {
            zoom: ZoomMode::Custom,
            scale: 1.0,
            continuous,
            dual,
            odd_left,
            gapless,
            centre: DocPoint {
                page,
                x: 150.0,
                y: 200.0,
            },
        });
        view
    }

    fn top(page: usize) -> DocPoint {
        DocPoint {
            page,
            x: 0.0,
            y: 0.0,
        }
    }

    #[test]
    fn reading_point_single_is_place() {
        let view = view_at(20, true, false, true, false, 5, 900.0);
        assert_eq!(view.reading_point(None), view.place());
        assert_eq!(view.place().unwrap().page, 5);
    }

    #[test]
    fn reading_point_dual_is_last_page_of_spread() {
        // Pages 2|3 (the spread "3|4"), centre in the gutter.
        let view = view_at(20, true, true, true, false, 2, 900.0);
        let place = view.place().unwrap();
        assert_eq!(place.page, 2);
        let point = view.reading_point(None).unwrap();
        assert_eq!(point.page, 3);
        assert!((point.y - place.y).abs() < 0.01, "{point:?} {place:?}");
        assert!((point.x - (place.x - 300.0 - PAGE_GAP)).abs() < 0.01);
    }

    #[test]
    fn reading_point_gapless_dual() {
        let view = view_at(20, true, true, true, true, 2, 900.0);
        let place = view.place().unwrap();
        let point = view.reading_point(None).unwrap();
        // Rounding may give the centre to either page; the answer is the same.
        assert_eq!(point.page, 3);
        assert!((point.y - place.y).abs() < 0.01, "{point:?} {place:?}");
        let x = if place.page == 3 {
            place.x
        } else {
            place.x - 300.0
        };
        assert!((point.x - x).abs() < 0.01);
    }

    #[test]
    fn reading_point_paged_dual() {
        let view = view_at(20, false, true, true, false, 2, 900.0);
        let place = view.place().unwrap();
        let point = view.reading_point(None).unwrap();
        assert_eq!(point.page, 3);
        assert!((point.y - place.y).abs() < 0.01, "{point:?} {place:?}");
    }

    #[test]
    fn reading_point_odd_left_lone_first_page() {
        let view = view_at(20, true, true, false, false, 0, 600.0);
        assert_eq!(view.layout().spread_pages(0), 0..1);
        assert_eq!(view.reading_point(None), view.place());
        assert_eq!(view.place().unwrap().page, 0);
    }

    #[test]
    fn reading_point_last_lone_page() {
        // Five pages: the last spread is page 4 alone.
        let view = view_at(5, true, true, true, false, 4, 600.0);
        assert_eq!(view.layout().spread_pages(2), 4..5);
        assert_eq!(view.place().unwrap().page, 4);
        assert_eq!(view.reading_point(None), view.place());
    }

    #[test]
    fn reading_point_chosen_same_spread_is_unchanged() {
        let view = view_at(20, true, true, true, false, 2, 900.0);
        let plain = view.reading_point(None);
        assert_eq!(view.reading_point(Some(2)), plain);
        assert_eq!(view.reading_point(Some(3)), plain);
    }

    #[test]
    fn reading_point_chosen_other_spread_is_its_top() {
        let view = view_at(20, true, true, true, false, 2, 900.0);
        assert_eq!(view.reading_point(Some(7)), Some(top(7)));
        let single = view_at(20, true, false, true, false, 2, 900.0);
        assert_eq!(single.reading_point(Some(9)), Some(top(9)));
        // Past the end clamps to the last page.
        assert_eq!(view.reading_point(Some(99)), Some(top(19)));
    }

    #[test]
    fn reading_point_no_pages_is_none() {
        let mut view = View::new(vec![]);
        view.set_viewport_size(700.0, 900.0);
        assert_eq!(view.reading_point(None), None);
        assert_eq!(view.reading_point(Some(3)), None);
    }
}
