use std::ops::Range;

use noido_engine::Size;

/// Space between pages at 100% zoom, in PDF points. The layout gives it
/// `scale` UI points per point, so it keeps its size against the pages at
/// every zoom.
pub const PAGE_GAP: f32 = 8.0;
/// Space around the column of pages, in UI points.
pub const MARGIN: f32 = 12.0;
/// How far content may come out larger than its room and still fit it, in
/// UI points: float noise from fitting, never a real overflow. The layout,
/// the scroll bars and the view's fit questions all use this one.
pub(crate) const FIT_NOISE: f32 = 0.5;
/// Longest side a page may be rendered at, in pixels: the frontend renders
/// at [`render_side_limit`], the smaller of this and the backend's texture
/// limit.
pub const MAX_RENDER_SIDE: u32 = 8192;

/// A page's place in the scroll content, in UI points, origin top-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// A point on a page in PDF points from the page's top-left. Points in the
/// margins or gaps around pages are relative to the nearest page above, so
/// `x` and `y` may lie outside the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DocPoint {
    pub page: usize,
    pub x: f32,
    pub y: f32,
}

/// How pages are arranged: one per row or two-page spreads, and in paged
/// mode which spread is shown (`None` shows all, stacked).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutMode {
    pub dual: bool,
    /// In dual mode, spreads are 1|2, 3|4, …; else page 1 is alone on the
    /// right, as in a book, then 2|3, 4|5, …
    pub odd_left: bool,
    pub paged: Option<usize>,
    /// No [`PAGE_GAP`] between rows or between the pages of a spread.
    pub gapless: bool,
}

impl Default for LayoutMode {
    fn default() -> Self {
        Self {
            dual: false,
            odd_left: true,
            paged: None,
            gapless: false,
        }
    }
}

/// One laid-out row: a page or a spread.
#[derive(Clone)]
struct Row {
    top: f32,
    height: f32,
    pages: Range<usize>,
}

/// How the pages of one row lie beside each other: as long as it is the
/// same, a point beside a page is beside the same thing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RowShape {
    dual: bool,
    odd_left: bool,
    gapless: bool,
    /// The sizes of the row's pages, left to right.
    sizes: [Option<Size>; 2],
}

/// Rows of pages (single pages or spreads) stacked top to bottom at a given
/// scale, each centred horizontally.
#[derive(Clone)]
pub struct Layout {
    page_sizes: Vec<Size>,
    mode: LayoutMode,
    scale: f32,
    /// The margin around the rows: [`MARGIN`], unless the window gives
    /// the pages its whole area.
    margin: f32,
    content_width: f32,
    content_height: f32,
    rects: Vec<Option<PageRect>>,
    rows: Vec<Row>,
}

impl Layout {
    pub fn new(page_sizes: Vec<Size>) -> Self {
        let mut layout = Self {
            page_sizes,
            mode: LayoutMode::default(),
            scale: 0.0,
            margin: MARGIN,
            content_width: 0.0,
            content_height: 0.0,
            rects: Vec::new(),
            rows: Vec::new(),
        };
        layout.arrange(0.0, 0.0, 0.0);
        layout
    }

    /// Takes effect at the next [`Layout::arrange`].
    pub fn set_mode(&mut self, mode: LayoutMode) {
        self.mode = mode;
    }

    /// The margin around the rows, in UI points.
    pub fn margin(&self) -> f32 {
        self.margin
    }

    /// Takes effect at the next [`Layout::arrange`]. Zero gives the rows
    /// the whole area, as fullscreen does.
    pub fn set_margin(&mut self, margin: f32) {
        self.margin = margin.max(0.0);
    }

    pub fn mode(&self) -> LayoutMode {
        self.mode
    }

    /// Lays the shown rows out at `scale` UI points per PDF point. The content
    /// is at least `available_width` × `available_height`; rows that are
    /// narrower or shorter are centred.
    pub fn arrange(&mut self, scale: f32, available_width: f32, available_height: f32) {
        self.scale = scale;
        let shown = match self.mode.paged {
            Some(spread) => spread.min(self.spread_count())..(spread + 1).min(self.spread_count()),
            None => 0..self.spread_count(),
        };
        let row_widths: Vec<(usize, f32)> = shown
            .map(|spread| {
                let width = self.spread_size(spread).map_or(0.0, |s| s.width);
                (spread, width * scale + self.spread_gap(spread))
            })
            .collect();
        let widest_row = row_widths.iter().map(|&(_, w)| w).fold(0.0, f32::max);
        // A fitted row comes out a float's breadth wider than the room it
        // was fitted to; that is no room to scroll.
        let row_width = widest_row + 2.0 * self.margin;
        self.content_width = if row_width > available_width + FIT_NOISE {
            row_width
        } else {
            available_width
        };

        self.rects = vec![None; self.page_sizes.len()];
        self.rows.clear();
        let rows_height: f32 = row_widths
            .iter()
            .map(|&(spread, _)| self.spread_size(spread).map_or(0.0, |s| s.height) * scale)
            .sum::<f32>()
            + self.row_gap() * row_widths.len().saturating_sub(1) as f32;
        let mut y =
            self.margin + ((available_height - rows_height - 2.0 * self.margin) / 2.0).max(0.0);
        for (spread, row_width) in row_widths {
            let pages = self.spread_pages(spread);
            let height = self.spread_size(spread).map_or(0.0, |s| s.height) * scale;
            let mut x = (self.content_width - row_width) / 2.0;
            for page in pages.clone() {
                let size = self.page_sizes[page];
                let (w, h) = (size.width * scale, size.height * scale);
                // Alone in its spread, a right-hand page keeps its side.
                if self.mode.dual && pages.len() == 1 && self.on_right(page) {
                    x += self.empty_half(page) * scale + self.spread_gap(spread);
                }
                self.rects[page] = Some(PageRect {
                    x,
                    y: y + (height - h) / 2.0,
                    width: w,
                    height: h,
                });
                x += w + self.spread_gap(spread);
            }
            self.rows.push(Row {
                top: y,
                height,
                pages,
            });
            y += height + self.row_gap();
        }
        self.content_height = match self.rows.last() {
            Some(last) => available_height.max(last.top + last.height + self.margin),
            None => 0.0,
        };
    }

    /// UI points per PDF point, as last arranged.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn page_count(&self) -> usize {
        self.page_sizes.len()
    }

    pub fn page_sizes(&self) -> &[Size] {
        &self.page_sizes
    }

    /// New pages, as many as `sizes` (text laid out again); the mode is
    /// kept, a shown spread past the end becomes the last. Takes effect at
    /// the next [`Layout::arrange`].
    pub fn replace_pages(&mut self, sizes: Vec<Size>) {
        self.page_sizes = sizes;
        if let Some(spread) = self.mode.paged {
            self.mode.paged = Some(spread.min(self.spread_count().saturating_sub(1)));
        }
    }

    /// Changes `page`'s size; takes effect at the next [`Layout::arrange`].
    pub fn set_page_size(&mut self, page: usize, size: Size) {
        if let Some(s) = self.page_sizes.get_mut(page) {
            *s = size;
        }
    }

    pub fn page_size(&self, page: usize) -> Option<Size> {
        self.page_sizes.get(page).copied()
    }

    pub fn spread_count(&self) -> usize {
        // No pages, no spreads: the shift alone is no page to show.
        if self.page_sizes.is_empty() {
            0
        } else if self.mode.dual {
            (self.page_sizes.len() + self.shift()).div_ceil(2)
        } else {
            self.page_sizes.len()
        }
    }

    pub fn spread_of(&self, page: usize) -> usize {
        if self.mode.dual {
            (page + self.shift()) / 2
        } else {
            page
        }
    }

    pub fn spread_pages(&self, spread: usize) -> Range<usize> {
        let n = self.page_sizes.len();
        if self.mode.dual {
            let start = (spread * 2).saturating_sub(self.shift());
            let end = (spread * 2 + 2 - self.shift()).max(start);
            start.min(n)..end.min(n)
        } else {
            spread.min(n)..(spread + 1).min(n)
        }
    }

    /// Pages before page 1 in dual mode's pairing: the missing left page
    /// beside a page 1 shown alone.
    fn shift(&self) -> usize {
        usize::from(!self.mode.odd_left)
    }

    /// Whether `page` is a right-hand page of its spread in dual mode.
    fn on_right(&self, page: usize) -> bool {
        (page + self.shift()) % 2 == 1
    }

    /// The shape of the row `page` is in.
    pub fn row_shape(&self, page: usize) -> RowShape {
        let LayoutMode {
            dual,
            odd_left,
            gapless,
            // The row is laid out the same alone.
            paged: _,
        } = self.mode;
        let mut pages = self.spread_pages(self.spread_of(page));
        RowShape {
            dual,
            odd_left,
            gapless,
            sizes: [(); 2].map(|()| self.page_size(pages.next()?)),
        }
    }

    /// The spread's size in PDF points without the gap between its pages. A
    /// page alone in its spread in dual mode keeps the other half empty, as
    /// wide as the page beside it in the document (its own width when it is
    /// the only page).
    pub fn spread_size(&self, spread: usize) -> Option<Size> {
        let pages = self.spread_pages(spread);
        if pages.is_empty() {
            return None;
        }
        let sizes = &self.page_sizes[pages.clone()];
        let mut width: f32 = sizes.iter().map(|s| s.width).sum();
        if self.mode.dual && pages.len() == 1 {
            width += self.empty_half(pages.start);
        }
        let height = sizes.iter().map(|s| s.height).fold(0.0, f32::max);
        Some(Size { width, height })
    }

    /// The width in PDF points of the empty half beside `page`, alone in
    /// its spread: the width of the page beside it in the document, the
    /// next one for a right-hand page and the one before for a left-hand
    /// page; its own width when there is no page there.
    fn empty_half(&self, page: usize) -> f32 {
        let beside = if self.on_right(page) {
            Some(page + 1)
        } else {
            page.checked_sub(1)
        };
        beside
            .and_then(|p| self.page_sizes.get(p))
            .unwrap_or(&self.page_sizes[page])
            .width
    }

    /// The gap between the pages of a spread, in UI points.
    pub fn spread_gap(&self, _spread: usize) -> f32 {
        if self.mode.dual { self.gap() } else { 0.0 }
    }

    /// The page gap in PDF points: the number a fit solves with, since it is
    /// in the room the fit has at the scale it is solving for. Zero in single
    /// mode, whose rows have no gutter, and when gapless.
    pub fn gap_points(&self, _spread: usize) -> f32 {
        if self.mode.dual && !self.mode.gapless {
            PAGE_GAP
        } else {
            0.0
        }
    }

    /// The gap between rows, in UI points.
    fn row_gap(&self) -> f32 {
        self.gap()
    }

    /// The page gap at the arranged scale, in UI points; zero when gapless.
    fn gap(&self) -> f32 {
        if self.mode.gapless {
            0.0
        } else {
            PAGE_GAP * self.scale
        }
    }

    /// Width of the widest spread in PDF points, gap excluded.
    pub fn widest_spread(&self) -> f32 {
        (0..self.spread_count())
            .filter_map(|s| self.spread_size(s))
            .map(|s| s.width)
            .fold(0.0, f32::max)
    }

    /// `None` for pages not shown (outside the current spread in paged mode).
    pub fn page_rect(&self, page: usize) -> Option<PageRect> {
        self.rects.get(page).copied().flatten()
    }

    pub fn content_width(&self) -> f32 {
        self.content_width
    }

    pub fn content_height(&self) -> f32 {
        self.content_height
    }

    /// The top of the first row of pages and the bottom of the last in the
    /// scroll content: what is outside is margin. None when no page is
    /// shown.
    pub fn pages_span(&self) -> Option<(f32, f32)> {
        let (first, last) = (self.rows.first()?, self.rows.last()?);
        Some((first.top, last.top + last.height))
    }

    /// Shown pages in rows intersecting the vertical span `[top, bottom)`.
    pub fn visible_pages(&self, top: f32, bottom: f32) -> Range<usize> {
        let start = self.rows.partition_point(|r| r.top + r.height <= top);
        let end = self.rows.partition_point(|r| r.top < bottom).max(start);
        match (self.rows.get(start), end > start) {
            (Some(first), true) => first.pages.start..self.rows[end - 1].pages.end,
            (Some(first), false) => first.pages.start..first.pages.start,
            (None, _) => {
                let after = self.rows.last().map_or(0, |r| r.pages.end);
                after..after
            }
        }
    }

    /// The document point at content point (`x`, `y`).
    pub fn doc_point(&self, x: f32, y: f32) -> Option<DocPoint> {
        if self.scale <= 0.0 || self.rows.is_empty() {
            return None;
        }
        let row = &self.rows[self.rows.partition_point(|r| r.top <= y).saturating_sub(1)];
        let page = row
            .pages
            .clone()
            .rev()
            .find(|&p| self.page_rect(p).is_some_and(|r| r.x <= x))
            .unwrap_or(row.pages.start);
        let rect = self.page_rect(page)?;
        Some(DocPoint {
            page,
            x: (x - rect.x) / self.scale,
            y: (y - rect.y) / self.scale,
        })
    }

    /// The content point of document point `p`, if its page is shown.
    pub fn content_point(&self, p: DocPoint) -> Option<(f32, f32)> {
        let rect = self.page_rect(p.page)?;
        Some((rect.x + p.x * self.scale, rect.y + p.y * self.scale))
    }
}

/// The longest side a page may be rendered at, in pixels: [`MAX_RENDER_SIDE`],
/// or the rendering backend's texture limit when that is smaller.
pub fn render_side_limit(max_texture_side: usize) -> u32 {
    let backend = u32::try_from(max_texture_side).unwrap_or(u32::MAX);
    MAX_RENDER_SIDE.min(backend)
}

/// The bytes a page's render takes at `display_scale`: its size in pixels,
/// rounded the way the renderer rounds it, times four.
pub fn render_bytes(page: Size, display_scale: f32, max_side: u32) -> u64 {
    let scale = render_scale(page, display_scale, max_side);
    let px = |points: f32| ((points * scale).round() as u64).max(1);
    px(page.width) * px(page.height) * 4
}

/// The scale to render `page` at: `display_scale`, reduced if needed so the
/// longest side stays within `max_side` pixels.
pub fn render_scale(page: Size, display_scale: f32, max_side: u32) -> f32 {
    let longest = page.width.max(page.height) * display_scale;
    if longest > max_side as f32 {
        max_side as f32 / page.width.max(page.height)
    } else {
        display_scale
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(width: f32, height: f32) -> Size {
        Size { width, height }
    }

    fn two_pages() -> Layout {
        let mut layout = Layout::new(vec![size(612.0, 792.0), size(306.0, 396.0)]);
        layout.arrange(1.0, 636.0, 0.0);
        layout
    }

    #[test]
    fn arranges_at_scale() {
        let layout = two_pages();
        assert_eq!(layout.scale(), 1.0);
        assert_eq!(
            layout.page_rect(0),
            Some(PageRect {
                x: MARGIN,
                y: MARGIN,
                width: 612.0,
                height: 792.0
            })
        );
        assert_eq!(
            layout.page_rect(1),
            Some(PageRect {
                x: MARGIN + 153.0,
                y: MARGIN + 792.0 + PAGE_GAP,
                width: 306.0,
                height: 396.0
            })
        );
        assert_eq!(
            layout.content_height(),
            MARGIN + 792.0 + PAGE_GAP + 396.0 + MARGIN
        );
        assert_eq!(layout.content_width(), 636.0);
    }

    #[test]
    fn visible_pages_ranges() {
        let layout = two_pages();
        assert!(layout.visible_pages(0.0, 10.0).is_empty());
        assert_eq!(layout.visible_pages(0.0, 100.0), 0..1);
        assert_eq!(layout.visible_pages(800.0, 820.0), 0..2);
        assert!(layout.visible_pages(10_000.0, 10_100.0).is_empty());
    }

    #[test]
    fn no_pages_is_safe() {
        let mut layout = Layout::new(vec![]);
        layout.arrange(1.0, 500.0, 0.0);
        assert_eq!(layout.content_height(), 0.0);
        assert_eq!(layout.page_rect(0), None);
        assert!(layout.visible_pages(0.0, 1000.0).is_empty());
        assert_eq!(layout.doc_point(10.0, 10.0), None);
    }

    #[test]
    fn zero_width_page_is_safe() {
        let mut layout = Layout::new(vec![size(0.0, 100.0)]);
        layout.arrange(1.0, 500.0, 0.0);
        assert!(layout.page_rect(0).is_some());
        assert_eq!(layout.widest_spread(), 0.0);
    }

    #[test]
    fn wide_pages_extend_content() {
        let mut layout = Layout::new(vec![size(612.0, 792.0)]);
        layout.arrange(2.0, 500.0, 0.0);
        assert_eq!(layout.content_width(), 1248.0);
        assert_eq!(layout.page_rect(0).unwrap().x, 12.0);
    }

    #[test]
    fn narrow_pages_centre_in_window() {
        let mut layout = Layout::new(vec![size(612.0, 792.0)]);
        layout.arrange(0.5, 1000.0, 0.0);
        assert_eq!(layout.page_rect(0).unwrap().x, (1000.0 - 306.0) / 2.0);
    }

    #[test]
    fn doc_point_round_trip() {
        let layout = two_pages();
        let p = layout.doc_point(300.0, 900.0).unwrap();
        assert_eq!(p.page, 1);
        let (x, y) = layout.content_point(p).unwrap();
        assert!((x - 300.0).abs() < 1e-3 && (y - 900.0).abs() < 1e-3);
    }

    #[test]
    fn doc_point_in_gap_refers_to_page_above() {
        let layout = two_pages();
        let p = layout
            .doc_point(100.0, MARGIN + 792.0 + PAGE_GAP / 2.0)
            .unwrap();
        assert_eq!(p.page, 0);
        assert!((p.y - (792.0 + PAGE_GAP / 2.0)).abs() < 1e-3);
    }

    fn letters(count: usize) -> Vec<Size> {
        vec![size(612.0, 792.0); count]
    }

    fn arranged(pages: Vec<Size>, mode: LayoutMode, width: f32) -> Layout {
        let mut layout = Layout::new(pages);
        layout.set_mode(mode);
        layout.arrange(1.0, width, 0.0);
        layout
    }

    const DUAL: LayoutMode = LayoutMode {
        dual: true,
        odd_left: true,
        paged: None,
        gapless: false,
    };

    /// Dual with page 1 alone, as in a book.
    const BOOK: LayoutMode = LayoutMode {
        odd_left: false,
        ..DUAL
    };

    #[test]
    fn odd_left_is_the_default() {
        assert!(LayoutMode::default().odd_left);
    }

    #[test]
    fn book_spreads_start_with_page_one_alone() {
        let layout = arranged(letters(4), BOOK, 1260.0);
        assert_eq!(layout.spread_count(), 3);
        assert_eq!(layout.spread_pages(0), 0..1);
        assert_eq!(layout.spread_pages(1), 1..3);
        assert_eq!(layout.spread_pages(2), 3..4);
        assert_eq!(
            (0..4).map(|p| layout.spread_of(p)).collect::<Vec<_>>(),
            [0, 1, 1, 2]
        );
    }

    #[test]
    fn book_first_page_takes_right_slot() {
        let layout = arranged(letters(4), BOOK, 1260.0);
        // Left page of the next spread, and its right page.
        let left = layout.page_rect(1).unwrap().x;
        let right = layout.page_rect(2).unwrap().x;
        assert_eq!(layout.page_rect(0).unwrap().x, right);
        // An even count leaves the last page alone, on the left.
        assert_eq!(layout.page_rect(3).unwrap().x, left);
        let p = layout.doc_point(right + 100.0, 50.0).unwrap();
        assert_eq!((p.page, (p.x - 100.0).abs() < 1e-3), (0, true));
    }

    #[test]
    fn book_with_odd_count_ends_on_a_full_spread() {
        let layout = arranged(letters(5), BOOK, 1260.0);
        assert_eq!(layout.spread_count(), 3);
        assert_eq!(layout.spread_pages(2), 3..5);
    }

    #[test]
    fn book_with_one_page() {
        let layout = arranged(letters(1), BOOK, 1260.0);
        assert_eq!(layout.spread_count(), 1);
        assert_eq!(layout.spread_pages(0), 0..1);
        assert!(layout.page_rect(0).unwrap().x > 630.0);
    }

    #[test]
    fn a_wide_lone_first_page_leaves_its_neighbours_width_empty() {
        let landscape = size(792.0, 612.0);
        let mut pages = letters(3);
        pages.insert(0, landscape);
        // Room for the cover and an empty letter-wide half: no more.
        let width = 612.0 + PAGE_GAP + 792.0 + 2.0 * MARGIN;
        let layout = arranged(pages, BOOK, width);
        assert_eq!(layout.spread_size(0), Some(size(612.0 + 792.0, 612.0)));
        assert_eq!(layout.widest_spread(), 612.0 + 792.0);
        assert_eq!(layout.content_width(), width);
        assert_eq!(layout.page_rect(0).unwrap().x, MARGIN + 612.0 + PAGE_GAP);
    }

    #[test]
    fn a_wide_lone_last_page_leaves_its_neighbours_width_empty() {
        let mut pages = letters(2);
        pages.push(size(792.0, 612.0));
        let width = 792.0 + PAGE_GAP + 612.0 + 2.0 * MARGIN;
        let layout = arranged(pages, DUAL, width);
        assert_eq!(layout.widest_spread(), 792.0 + 612.0);
        assert_eq!(layout.content_width(), width);
        assert_eq!(layout.page_rect(2).unwrap().x, MARGIN);
    }

    #[test]
    fn book_setting_ignored_in_single_mode() {
        let single = LayoutMode {
            dual: false,
            ..BOOK
        };
        let layout = arranged(letters(4), single, 636.0);
        assert_eq!(layout.spread_count(), 4);
        assert_eq!(layout.spread_pages(0), 0..1);
        assert_eq!(layout.spread_of(3), 3);
    }

    /// Two Letter pages and the gutter between them, margins included: the
    /// width a dual row fills exactly.
    fn dual_row_width() -> f32 {
        2.0 * 612.0 + PAGE_GAP + 2.0 * MARGIN
    }

    #[test]
    fn dual_rows_side_by_side() {
        let layout = arranged(letters(4), DUAL, dual_row_width());
        assert_eq!(layout.page_rect(0).unwrap().x, MARGIN);
        assert_eq!(layout.page_rect(1).unwrap().x, MARGIN + 612.0 + PAGE_GAP);
        assert_eq!(layout.page_rect(1).unwrap().y, MARGIN);
        assert_eq!(layout.page_rect(2).unwrap().y, MARGIN + 792.0 + PAGE_GAP);
        assert_eq!(layout.content_width(), dual_row_width());
    }

    /// The gap is part of the document: it doubles with the pages, so they
    /// keep their share of the space between them.
    #[test]
    fn gaps_grow_with_the_scale() {
        let mut dual = Layout::new(letters(2));
        dual.set_mode(DUAL);
        dual.arrange(2.0, 0.0, 0.0);
        assert_eq!(
            dual.page_rect(1).unwrap().x,
            12.0 + 612.0 * 2.0 + 2.0 * PAGE_GAP
        );

        let mut single = Layout::new(letters(2));
        single.arrange(0.5, 0.0, 0.0);
        let (above, below) = (single.page_rect(0).unwrap(), single.page_rect(1).unwrap());
        assert_eq!(below.y - (above.y + above.height), PAGE_GAP / 2.0);
    }

    /// The fit solves for the gap with the scale it is solving for, so it
    /// needs the gap in document points rather than UI points. Zero in single
    /// mode, whose rows have no gutter, and when gapless.
    #[test]
    fn the_gap_in_points_is_what_a_fit_solves_with() {
        let single = arranged(letters(2), LayoutMode::default(), 636.0);
        assert_eq!(single.gap_points(0), 0.0);
        let dual = arranged(letters(2), DUAL, 1260.0);
        assert_eq!(dual.gap_points(0), PAGE_GAP);
        let gapless = arranged(
            letters(2),
            LayoutMode {
                gapless: true,
                ..DUAL
            },
            1224.0,
        );
        assert_eq!(gapless.gap_points(0), 0.0);
    }

    #[test]
    fn gaps_are_on_by_default() {
        assert!(!LayoutMode::default().gapless);
    }

    #[test]
    fn gapless_dual_pages_and_rows_touch() {
        let mode = LayoutMode {
            gapless: true,
            ..DUAL
        };
        let layout = arranged(letters(4), mode, 1224.0);
        assert_eq!(layout.page_rect(0).unwrap().x, 12.0);
        assert_eq!(layout.page_rect(1).unwrap().x, 12.0 + 612.0);
        assert_eq!(layout.page_rect(2).unwrap().y, 12.0 + 792.0);
        assert_eq!(layout.content_height(), 12.0 + 2.0 * 792.0 + 12.0);
    }

    #[test]
    fn gapless_single_pages_stack_touch() {
        let mode = LayoutMode {
            gapless: true,
            ..LayoutMode::default()
        };
        let layout = arranged(letters(3), mode, 636.0);
        assert_eq!(layout.page_rect(1).unwrap().y, 12.0 + 792.0);
        assert_eq!(layout.page_rect(2).unwrap().y, 12.0 + 2.0 * 792.0);
        assert_eq!(layout.content_height(), 12.0 + 3.0 * 792.0 + 12.0);
    }

    #[test]
    fn odd_last_page_takes_left_slot() {
        let layout = arranged(letters(3), DUAL, 1260.0);
        assert_eq!(
            layout.page_rect(2).unwrap().x,
            layout.page_rect(0).unwrap().x
        );
        assert_eq!(layout.spread_count(), 2);
        assert_eq!(layout.spread_pages(1), 2..3);
    }

    #[test]
    fn spread_of_mixed_sizes() {
        let layout = arranged(vec![size(612.0, 792.0), size(306.0, 396.0)], DUAL, 1260.0);
        assert_eq!(layout.spread_size(0), Some(size(918.0, 792.0)));
        assert_eq!(layout.page_rect(1).unwrap().y, 12.0 + (792.0 - 396.0) / 2.0);
    }

    #[test]
    fn paged_shows_one_spread() {
        let paged = LayoutMode {
            dual: false,
            paged: Some(2),
            ..LayoutMode::default()
        };
        let layout = arranged(letters(4), paged, 636.0);
        assert_eq!(layout.page_rect(1), None);
        assert_eq!(layout.page_rect(2).unwrap().y, 12.0);
        assert_eq!(layout.page_rect(3), None);
        assert_eq!(layout.content_height(), 12.0 + 792.0 + 12.0);
        assert_eq!(layout.visible_pages(0.0, 1e6), 2..3);
    }

    #[test]
    fn doc_point_picks_page_in_row() {
        let layout = arranged(letters(2), DUAL, dual_row_width());
        let p = layout
            .doc_point(MARGIN + 612.0 + PAGE_GAP + 100.0, 50.0)
            .unwrap();
        assert_eq!(p.page, 1);
        assert!((p.x - 100.0).abs() < 1e-3);
    }

    #[test]
    fn spread_mapping() {
        let dual = arranged(letters(4), DUAL, 1260.0);
        assert_eq!(dual.spread_of(3), 1);
        let single = arranged(letters(4), LayoutMode::default(), 636.0);
        assert_eq!(single.spread_of(3), 3);
        assert_eq!(Layout::new(vec![]).spread_count(), 0);
    }

    #[test]
    fn no_pages_make_no_spreads_with_page_one_alone() {
        let layout = arranged(vec![], BOOK, 1260.0);
        assert_eq!(layout.spread_count(), 0);
        assert_eq!(layout.content_height(), 0.0);
    }

    #[test]
    fn a_reload_to_no_pages_leaves_no_spreads_with_page_one_alone() {
        let paged = LayoutMode {
            paged: Some(2),
            ..BOOK
        };
        let mut layout = arranged(letters(6), paged, 1260.0);
        layout.replace_pages(vec![]);
        layout.arrange(1.0, 1260.0, 0.0);
        assert_eq!(layout.spread_count(), 0);
        assert_eq!(layout.content_height(), 0.0);
        assert_eq!(layout.mode().paged, Some(0));
    }

    #[test]
    fn short_content_is_centred_vertically() {
        let paged = LayoutMode {
            dual: true,
            paged: Some(0),
            ..LayoutMode::default()
        };
        let mut layout = Layout::new(letters(2));
        layout.set_mode(paged);
        layout.arrange(1.0, 1260.0, 1000.0);
        // One 792-high row plus margins is 816; the remaining 184 is split.
        assert_eq!(layout.page_rect(0).unwrap().y, 12.0 + 92.0);
        assert_eq!(layout.content_height(), 1000.0);
    }

    #[test]
    fn tall_content_is_not_shifted() {
        let mut layout = Layout::new(letters(3));
        layout.arrange(1.0, 636.0, 1000.0);
        assert_eq!(layout.page_rect(0).unwrap().y, MARGIN);
        assert_eq!(
            layout.content_height(),
            MARGIN + 3.0 * 792.0 + 2.0 * PAGE_GAP + MARGIN
        );
    }

    #[test]
    fn a_backend_limit_below_the_cap_lowers_the_render_side() {
        assert_eq!(render_side_limit(2048), 2048);
    }

    #[test]
    fn the_render_side_stays_at_the_cap_under_a_larger_backend_limit() {
        assert_eq!(render_side_limit(MAX_RENDER_SIDE as usize), MAX_RENDER_SIDE);
        assert_eq!(render_side_limit(16_384), MAX_RENDER_SIDE);
        assert_eq!(render_side_limit(usize::MAX), MAX_RENDER_SIDE);
    }

    #[test]
    fn render_scale_caps_longest_side() {
        let s = render_scale(size(100.0, 20_000.0), 2.0, 8192);
        assert!(20_000.0 * s <= 8192.0 && 20_000.0 * s > 8191.0, "scale {s}");
        assert_eq!(render_scale(size(612.0, 792.0), 2.0, 8192), 2.0);
    }

    #[test]
    fn render_bytes_counts_the_pixels_the_renderer_makes() {
        // 612 x 792 points at two pixels each, four bytes a pixel.
        assert_eq!(render_bytes(size(612.0, 792.0), 2.0, 8192), 1224 * 1584 * 4);
        // Capped by the longest side, and never nothing: a page of no size
        // still has one pixel.
        let capped = render_bytes(size(100.0, 20_000.0), 2.0, 8192);
        assert_eq!(capped, 41 * 8192 * 4);
        assert_eq!(render_bytes(size(0.0, 0.0), 1.0, 8192), 4);
    }
}
