//! Tables: the arithmetic of their columns, sizes and spacing.
//!
//! Widths are measured at 11 pt (the body size) and scale with the size a
//! table is set at.

// Used from Task 7 of the tables plan on; until then only by tests.
#![cfg_attr(not(test), allow(dead_code))]

/// The sizes a table may be set at, largest first; the last is the floor.
pub(crate) const SIZES: [f32; 4] = [11.0, 10.0, 9.0, 8.0];
/// The book's table size is not lowered below this by one table.
pub(crate) const BOOK_FLOOR: f32 = 9.0;
/// A wrapping text column is not made narrower than this many ems.
pub(crate) const READABLE_EM: f32 = 5.0;
/// The size widths are measured at.
pub(crate) const MEASURED: f32 = 11.0;

/// A table's spacing at one size, in points: the mockup's at 11 pt,
/// scaled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spacing {
    pub leading: f32,
    /// Above and below each row.
    pub pad: f32,
    /// Between columns.
    pub gap: f32,
    pub top_rule: f32,
    pub mid_rule: f32,
    pub bottom_rule: f32,
    /// From the top rule to the header's line box.
    pub after_top: f32,
    /// From the header's line box to the mid rule.
    pub before_mid: f32,
    /// From the mid rule to the first body row's line box.
    pub after_mid: f32,
    /// From the last body row's line box to the bottom rule.
    pub before_bottom: f32,
}

pub(crate) fn spacing(size: f32) -> Spacing {
    let k = size / MEASURED;
    Spacing {
        leading: 14.0 * k,
        pad: 2.5 * k,
        gap: 12.0 * k,
        top_rule: 0.08 * size,
        mid_rule: 0.05 * size,
        bottom_rule: 0.08 * size,
        after_top: 5.0 * k,
        before_mid: 4.3 * k,
        after_mid: 5.5 * k,
        before_bottom: 5.0 * k,
    }
}

/// A column's wish, at 11 pt: its narrowest width (its longest word, or
/// its widest number), its natural width (its cells unwrapped), and
/// whether it wraps (holds text that can break).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Want {
    pub min: f32,
    pub max: f32,
    pub wraps: bool,
}

impl Want {
    fn at(self, size: f32) -> Want {
        let k = size / MEASURED;
        Want {
            min: self.min * k,
            max: self.max * k,
            ..self
        }
    }

    /// The narrowest it is made: a wrapping column no narrower than
    /// `READABLE_EM` (unless its natural width is less).
    fn floor(self, size: f32) -> f32 {
        if self.wraps {
            self.min.max(self.max.min(READABLE_EM * size))
        } else {
            self.min
        }
    }
}

fn gaps(n: usize, size: f32) -> f32 {
    spacing(size).gap * n.saturating_sub(1) as f32
}

/// Column widths at `size` in `avail` points (gaps included): the
/// natural widths if they fit, else each its floor and a share of the
/// rest by how much more it wants; `None` when the floors don't fit.
pub(crate) fn columns(want: &[Want], size: f32, avail: f32) -> Option<Vec<f32>> {
    let want: Vec<Want> = want.iter().map(|w| w.at(size)).collect();
    let room = avail - gaps(want.len(), size);
    if want.iter().map(|w| w.max).sum::<f32>() <= room {
        return Some(want.iter().map(|w| w.max).collect());
    }
    let floors: Vec<f32> = want.iter().map(|w| w.floor(size)).collect();
    let spare = room - floors.iter().sum::<f32>();
    if spare < 0.0 {
        return None;
    }
    let wish: Vec<f32> = want
        .iter()
        .zip(&floors)
        .map(|(w, f)| (w.max - f).max(0.0))
        .collect();
    let total: f32 = wish.iter().sum();
    Some(
        floors
            .iter()
            .zip(&wish)
            .map(|(f, w)| {
                if total > 0.0 {
                    f + spare * w / total
                } else {
                    *f
                }
            })
            .collect(),
    )
}

/// The last resort: widths in proportion to the natural ones, filling
/// `avail`; words wider than their column break.
pub(crate) fn squeezed(want: &[Want], size: f32, avail: f32) -> Vec<f32> {
    let room = (avail - gaps(want.len(), size)).max(0.0);
    let total: f32 = want.iter().map(|w| w.max).sum();
    want.iter()
        .map(|w| {
            if total > 0.0 {
                room * w.max / total
            } else {
                room / want.len() as f32
            }
        })
        .collect()
}

/// The largest size a table fits at, upright and sideways.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Fit {
    pub upright: Option<f32>,
    pub sideways: Option<f32>,
}

pub(crate) fn fit(want: &[Want], upright: f32, sideways: f32) -> Fit {
    let largest = |avail: f32| {
        SIZES
            .into_iter()
            .find(|&size| columns(want, size, avail).is_some())
    };
    Fit {
        upright: largest(upright),
        sideways: largest(sideways),
    }
}

/// How a table is set: upright or sideways at a size, or sideways at the
/// floor with squeezed columns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Placement {
    Upright(f32),
    Sideways(f32),
    Squeezed(f32),
}

/// The size every table of a book is set at: the smallest that the
/// tables fitting upright at `BOOK_FLOOR` or larger need.
pub(crate) fn book_size(fits: &[Fit]) -> f32 {
    fits.iter()
        .filter_map(|f| f.upright)
        .filter(|&s| s >= BOOK_FLOOR)
        .fold(SIZES[0], f32::min)
}

/// How one table is set in a book whose tables are `book` points.
pub(crate) fn placement(fit: Fit, book: f32) -> Placement {
    match (fit.upright, fit.sideways) {
        (Some(s), _) if s >= book => Placement::Upright(book),
        (Some(s), _) => Placement::Upright(s),
        (None, Some(s)) => Placement::Sideways(s.min(book)),
        (None, None) => Placement::Squeezed(SIZES[SIZES.len() - 1]),
    }
}

/// What a cell holds: nothing (empty, a dash), a number with the decimal
/// mark it settles (if any), or something else.
enum Cell {
    Blank,
    Number(Option<char>),
    Other,
}

fn is_group_space(c: char) -> bool {
    matches!(c, ' ' | '\u{a0}' | '\u{2009}' | '\u{202f}')
}

fn read_cell(cell: &str) -> Cell {
    let cell = cell.trim();
    if matches!(cell, "" | "-" | "\u{2013}" | "\u{2014}" | "\u{2212}") {
        return Cell::Blank;
    }
    let body = cell.strip_prefix(['+', '-', '\u{2212}']).unwrap_or(cell);
    let body = body.strip_suffix('%').unwrap_or(body).trim_end();
    let digit_ends = body.starts_with(|c: char| c.is_ascii_digit())
        && body.ends_with(|c: char| c.is_ascii_digit());
    let allowed = body
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',') || is_group_space(c));
    if !digit_ends || !allowed {
        return Cell::Other;
    }
    let dots = body.matches('.').count();
    let commas = body.matches(',').count();
    let mark = match (dots, commas) {
        (0, 0) => None,
        // Both: the last one is the decimal.
        (_, _) if dots > 0 && commas > 0 => {
            body[body.rfind(['.', ',']).unwrap_or(0)..].chars().next()
        }
        // One kind, once: a decimal unless exactly three digits follow
        // (then it may group thousands). More than once: it groups.
        (1, 0) | (0, 1) => {
            let at = body.rfind(['.', ',']).unwrap_or(0);
            let after = body[at + 1..].chars().count();
            (after != 3).then(|| body[at..].chars().next()).flatten()
        }
        _ => None,
    };
    Cell::Number(mark)
}

/// The decimal mark of a column whose cells are all numbers (blank
/// cells and dashes allowed, one number at least): the one its cells
/// show, `.` when none settles it; `None` when it isn't a number column
/// or its cells disagree.
pub(crate) fn number_column(cells: &[&str]) -> Option<char> {
    let mut any = false;
    let mut mark: Option<char> = None;
    for cell in cells {
        match read_cell(cell) {
            Cell::Blank => {}
            Cell::Other => return None,
            Cell::Number(m) => {
                any = true;
                if let Some(m) = m {
                    if mark.is_some_and(|k| k != m) {
                        return None;
                    }
                    mark = Some(m);
                }
            }
        }
    }
    any.then_some(mark.unwrap_or('.'))
}

/// The byte offset of the decimal mark in a number cell, or its length
/// when it shows none.
pub(crate) fn mark_at(cell: &str, mark: char) -> usize {
    cell.rfind(mark).unwrap_or(cell.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-3, "{a} is not {b}");
    }

    fn want(min: f32, max: f32, wraps: bool) -> Want {
        Want { min, max, wraps }
    }

    #[test]
    fn spacing_at_eleven_points_matches_the_mockup() {
        let s = spacing(11.0);
        near(s.leading, 14.0);
        near(s.pad, 2.5);
        near(s.gap, 12.0);
        near(s.top_rule, 0.88);
        near(s.mid_rule, 0.55);
        near(s.bottom_rule, 0.88);
        near(s.after_top, 5.0);
        near(s.before_mid, 4.3);
        near(s.after_mid, 5.5);
        near(s.before_bottom, 5.0);
        near(spacing(9.0).gap, 12.0 * 9.0 / 11.0);
    }

    #[test]
    fn natural_widths_when_they_fit() {
        let w = columns(
            &[want(20.0, 50.0, true), want(30.0, 80.0, true)],
            11.0,
            270.0,
        );
        assert_eq!(w, Some(vec![50.0, 80.0]));
    }

    #[test]
    fn natural_widths_scale_with_the_size() {
        let w = columns(&[want(20.0, 110.0, true)], 9.0, 270.0).unwrap();
        near(w[0], 90.0);
    }

    #[test]
    fn wrapping_columns_share_the_spare_by_how_much_they_want() {
        let w = columns(
            &[want(20.0, 200.0, true), want(20.0, 100.0, true)],
            11.0,
            200.0,
        )
        .unwrap();
        near(w[0] + w[1], 200.0 - 12.0);
        assert!(w[0] >= 55.0 && w[1] >= 55.0, "{w:?}");
        assert!(w[0] > w[1], "{w:?}");
    }

    #[test]
    fn a_table_too_wide_for_its_floors_does_not_fit() {
        let wants = vec![want(10.0, 300.0, true); 5];
        assert_eq!(columns(&wants, 11.0, 270.0), None);
    }

    #[test]
    fn a_number_column_is_never_wrapped() {
        // Its floor is its minimum (its widest number), even below 5 em.
        let w = columns(
            &[want(30.0, 30.0, false), want(10.0, 400.0, true)],
            11.0,
            200.0,
        )
        .unwrap();
        near(w[0], 30.0);
        near(w[1], 200.0 - 12.0 - 30.0);
    }

    #[test]
    fn squeezed_widths_fill_the_width_by_what_they_want() {
        let w = squeezed(
            &[want(100.0, 300.0, true), want(100.0, 100.0, true)],
            8.0,
            400.0,
        );
        near(w[0] + w[1], 400.0 - spacing(8.0).gap);
        near(w[0], 3.0 * w[1]);
    }

    #[test]
    fn fit_finds_the_largest_size_each_way() {
        // Minimums of 200 are too wide upright even at 8 pt (2 · 145.5 +
        // 8.7 > 270); the natural 432 fits sideways at 11.
        let wants = [want(200.0, 210.0, true), want(200.0, 210.0, true)];
        let f = fit(&wants, 270.0, 434.0);
        assert_eq!(f.upright, None);
        assert_eq!(f.sideways, Some(11.0));
        // Minimums of 130 fit upright once scaled to 10 pt: 2 · 118.2 + 10.9 < 270.
        let wants = [want(130.0, 210.0, true), want(130.0, 210.0, true)];
        let f = fit(&wants, 270.0, 434.0);
        assert_eq!(f.upright, Some(10.0));
    }

    #[test]
    fn the_book_size_is_the_smallest_upright_size_at_or_above_the_floor() {
        let fit = |upright| Fit {
            upright,
            sideways: Some(11.0),
        };
        let fits = [fit(Some(11.0)), fit(Some(10.0)), fit(Some(8.0)), fit(None)];
        assert_eq!(book_size(&fits), 10.0);
        assert_eq!(book_size(&[]), 11.0);
        assert_eq!(book_size(&[fit(None)]), 11.0);
    }

    #[test]
    fn placements() {
        let fit = |upright, sideways| Fit { upright, sideways };
        assert_eq!(
            placement(fit(Some(10.0), None), 10.0),
            Placement::Upright(10.0)
        );
        assert_eq!(
            placement(fit(Some(11.0), None), 10.0),
            Placement::Upright(10.0)
        );
        assert_eq!(
            placement(fit(Some(8.0), None), 10.0),
            Placement::Upright(8.0)
        );
        assert_eq!(
            placement(fit(None, Some(11.0)), 10.0),
            Placement::Sideways(10.0)
        );
        assert_eq!(
            placement(fit(None, Some(9.0)), 10.0),
            Placement::Sideways(9.0)
        );
        assert_eq!(placement(fit(None, None), 10.0), Placement::Squeezed(8.0));
    }

    #[test]
    fn number_columns() {
        assert_eq!(number_column(&["6 650", "2 800", "", "—"]), Some('.'));
        assert_eq!(number_column(&["1,234.5", "12.25"]), Some('.'));
        assert_eq!(number_column(&["1 234,5", "3,75"]), Some(','));
        assert_eq!(number_column(&["12%", "-3.5"]), Some('.'));
        assert_eq!(number_column(&["Nile", "12"]), None);
        assert_eq!(number_column(&["", "—"]), None);
        assert_eq!(number_column(&["1.5", "2,5"]), None);
    }

    #[test]
    fn mark_at_finds_the_decimal_mark_or_the_end() {
        assert_eq!(mark_at("12.25", '.'), 2);
        assert_eq!(mark_at("6 650", '.'), 5);
        assert_eq!(mark_at("1,234.5", '.'), 5);
    }
}
