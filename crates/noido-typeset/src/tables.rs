//! Tables: the arithmetic of their columns, sizes and spacing.
//!
//! Widths are measured at 11 pt (the body size) and scale with the size a
//! table is set at.

use std::ops::Range;

use hypher::Lang;
use noido_blocks::Align;

use crate::lines::{SetLine, Shaper, shift};
use crate::paragraphs::{Notes, Para, Role, TableSpec, clip};

/// The sizes a table may be set at, largest first; the last is the floor.
pub(crate) const SIZES: [f32; 4] = [11.0, 10.0, 9.0, 8.0];
/// The book's table size is not lowered below this by one table.
pub(crate) const BOOK_FLOOR: f32 = 9.0;
/// A wrapping text column is not made narrower than this many ems.
pub(crate) const READABLE_EM: f32 = 5.0;
/// A cell is set this much wider than its column: a word measured at
/// 11 pt and scaled can come out a hair wider set at its size, and a
/// column at its narrowest would break it. The gap takes it.
const SLACK: f32 = 0.5;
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

/// One unit of a table as pages place it: its header, a row, or part of
/// a row taller than a page.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Unit {
    pub height: f32,
    /// Lines of `SetTable::lines`, each with its top from the unit's top.
    pub lines: Vec<(usize, f32)>,
    /// Rules: top from the unit's top, and thickness.
    pub rules: Vec<(f32, f32)>,
}

/// A table laid out: its lines in reading order (glyph x from the left
/// of the width it was set in, drawn ranges into the table's text) and
/// its units.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SetTable {
    pub lines: Vec<SetLine>,
    /// `units[0]` is the header, or the top rule alone when there is none.
    pub units: Vec<Unit>,
    /// `units[0]` is a header, repeated on a continuation page.
    pub head: bool,
    /// The table's left within the width it was set in, and its width.
    pub x: f32,
    pub width: f32,
    pub size: f32,
}

fn spec_of(table: &Para) -> &TableSpec {
    match &table.role {
        Role::Table(spec) => spec,
        other => panic!("not a table: {other:?}"),
    }
}

/// A cell's paragraph: its range of the table's text, set at `size`.
pub(crate) fn cell_para(table: &Para, range: Range<usize>, header: bool, size: f32) -> Para {
    Para {
        role: Role::Cell { header, size },
        text: clip(&table.text, range),
        prefix: None,
        markers: Vec::new(),
        inset: 0.0,
        new_page: false,
        note: None,
        images: Vec::new(),
    }
}

/// Per column, the decimal mark of a column of numbers.
fn number_columns(table: &Para) -> Vec<Option<char>> {
    let spec = spec_of(table);
    let body = &spec.rows[usize::from(spec.head)..];
    (0..spec.columns)
        .map(|c| {
            let cells: Vec<&str> = body
                .iter()
                .map(|r| &table.text.string[r[c].clone()])
                .collect();
            number_column(&cells)
        })
        .collect()
}

/// The columns' wishes at 11 pt. A number never wraps.
pub(crate) fn wants(shaper: &mut Shaper, table: &Para, notes: &Notes, lang: Lang) -> Vec<Want> {
    let spec = spec_of(table);
    let numbers = number_columns(table);
    let mut out = vec![
        Want {
            min: 0.0,
            max: 0.0,
            wraps: false,
        };
        spec.columns
    ];
    for (r, row) in spec.rows.iter().enumerate() {
        let header = spec.head && r == 0;
        for (c, range) in row.iter().enumerate() {
            let para = cell_para(table, range.clone(), header, MEASURED);
            let mut w = shaper.want(&para, notes, lang);
            if numbers[c].is_some() && !header {
                w = Want {
                    min: w.max,
                    max: w.max,
                    wraps: false,
                };
            }
            let col = &mut out[c];
            col.min = col.min.max(w.min);
            col.max = col.max.max(w.max);
            col.wraps |= w.wraps;
        }
    }
    out
}

/// Where a line's ink ends.
fn right_of(line: &SetLine) -> f32 {
    line.glyphs
        .iter()
        .filter(|g| !g.text.trim().is_empty())
        .map(|g| g.x + g.advance)
        .fold(0.0, f32::max)
}

/// How a cell's lines sit in their column.
#[derive(Clone, Copy)]
enum Sit {
    Left,
    Right,
    Centre,
    /// On the decimal mark, the column's marks this far from its right.
    Mark(char, f32),
}

/// Where the decimal mark of a number's line is, from the line's left.
fn mark_x(line: &SetLine, cell: &str, mark: char, start: usize) -> f32 {
    let at = start + mark_at(cell, mark);
    line.glyphs
        .iter()
        .find(|g| g.drawn.as_ref().is_some_and(|d| d.start == at))
        .map_or_else(|| right_of(line), |g| g.x)
}

/// Lays a table out at `placement`'s size in `avail` points; a row
/// taller than `max_unit` is split into several units.
pub(crate) fn set_table(
    shaper: &mut Shaper,
    table: &Para,
    notes: &Notes,
    lang: Lang,
    placement: Placement,
    avail: f32,
    max_unit: f32,
) -> SetTable {
    let spec = spec_of(table);
    let (size, squeeze) = match placement {
        Placement::Upright(s) | Placement::Sideways(s) => (s, false),
        Placement::Squeezed(s) => (s, true),
    };
    let s = spacing(size);
    let want = wants(shaper, table, notes, lang);
    let widths = if squeeze {
        squeezed(&want, size, avail)
    } else {
        columns(&want, size, avail).unwrap_or_else(|| squeezed(&want, size, avail))
    };
    let width = widths.iter().sum::<f32>() + gaps(widths.len(), size);
    let x = ((avail - width) / 2.0).max(0.0);
    let mut lefts = Vec::with_capacity(widths.len());
    let mut at = x;
    for w in &widths {
        lefts.push(at);
        at += w + s.gap;
    }

    // Every cell's lines, its drawn ranges moved into the table's text.
    let cells: Vec<Vec<Vec<SetLine>>> = spec
        .rows
        .iter()
        .enumerate()
        .map(|(r, row)| {
            row.iter()
                .enumerate()
                .map(|(c, range)| {
                    let para = cell_para(table, range.clone(), spec.head && r == 0, size);
                    let mut lines = shaper.set_cell(&para, notes, lang, widths[c] + SLACK);
                    for line in &mut lines {
                        for g in &mut line.glyphs {
                            if let Some(d) = &mut g.drawn {
                                *d = d.start + range.start..d.end + range.start;
                            }
                        }
                    }
                    lines
                })
                .collect()
        })
        .collect();

    // How each column's cells sit.
    let numbers = number_columns(table);
    let body = usize::from(spec.head);
    let sits: Vec<Sit> = (0..spec.columns)
        .map(|c| match (spec.align[c], numbers[c]) {
            (Align::Left, _) => Sit::Left,
            (Align::Right, _) => Sit::Right,
            (Align::Center, _) => Sit::Centre,
            (Align::None, None) => Sit::Left,
            (Align::None, Some(mark)) => {
                let after = (body..spec.rows.len())
                    .filter_map(|r| {
                        let line = cells[r][c].first()?;
                        let range = &spec.rows[r][c];
                        let cell = &table.text.string[range.clone()];
                        Some(right_of(line) - mark_x(line, cell, mark, range.start))
                    })
                    .fold(0.0, f32::max);
                Sit::Mark(mark, after)
            }
        })
        .collect();

    let mut lines: Vec<SetLine> = Vec::new();
    // Each cell's lines, placed in its column: their indices.
    let mut placed: Vec<Vec<Vec<usize>>> = Vec::with_capacity(cells.len());
    for (r, row) in cells.into_iter().enumerate() {
        let mut out_row = Vec::with_capacity(row.len());
        for (c, cell) in row.into_iter().enumerate() {
            let header = spec.head && r == 0;
            let sit = match sits[c] {
                Sit::Mark(..) if header => Sit::Right,
                sit => sit,
            };
            let range = &spec.rows[r][c];
            let text = &table.text.string[range.clone()];
            let mut ids = Vec::with_capacity(cell.len());
            for mut line in cell {
                let w = right_of(&line);
                let dx = match sit {
                    Sit::Left => lefts[c],
                    Sit::Right => lefts[c] + widths[c] - w,
                    Sit::Centre => lefts[c] + (widths[c] - w) / 2.0,
                    Sit::Mark(mark, after) => {
                        lefts[c] + widths[c] - after - mark_x(&line, text, mark, range.start)
                    }
                };
                shift(&mut line, dx);
                ids.push(lines.len());
                lines.push(line);
            }
            out_row.push(ids);
        }
        placed.push(out_row);
    }

    let tallest = |row: &[Vec<usize>]| row.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let line_tops = |row: &[Vec<usize>], top: f32| -> Vec<(usize, f32)> {
        row.iter()
            .flat_map(|ids| {
                ids.iter()
                    .enumerate()
                    .map(move |(k, &i)| (i, top + k as f32 * s.leading))
            })
            .collect()
    };
    let mut units = Vec::new();
    let rows_after_head = spec.rows.len() - body;
    if spec.head {
        let hh = tallest(&placed[0]) as f32 * s.leading;
        let top = s.top_rule + s.after_top;
        let mut unit = Unit {
            height: 0.0,
            lines: line_tops(&placed[0], top),
            rules: vec![(0.0, s.top_rule)],
        };
        if rows_after_head == 0 {
            unit.rules.push((top + hh + s.before_bottom, s.bottom_rule));
            unit.height = top + hh + s.before_bottom + s.bottom_rule;
        } else {
            unit.rules.push((top + hh + s.before_mid, s.mid_rule));
            unit.height = top + hh + s.before_mid + s.mid_rule + (s.after_mid - s.pad);
        }
        units.push(unit);
    } else {
        units.push(Unit {
            height: s.top_rule + (s.after_top - s.pad),
            lines: Vec::new(),
            rules: vec![(0.0, s.top_rule)],
        });
    }
    for (k, row) in placed[body..].iter().enumerate() {
        let last = k + 1 == rows_after_head;
        let content = tallest(row) as f32 * s.leading;
        let close = if last {
            s.before_bottom - s.pad + s.bottom_rule
        } else {
            0.0
        };
        if 2.0 * s.pad + content + close <= max_unit {
            let mut unit = Unit {
                height: s.pad + content + s.pad + close,
                lines: line_tops(row, s.pad),
                rules: Vec::new(),
            };
            if last {
                unit.rules
                    .push((s.pad + content + s.before_bottom, s.bottom_rule));
            }
            units.push(unit);
        } else {
            units.extend(split_row(row, &s, max_unit, last));
        }
    }
    SetTable {
        lines,
        units,
        head: spec.head,
        x,
        width,
        size,
    }
}

/// A row taller than a page, as units no taller than `max_unit`. Its
/// cells' lines follow one another (each cell starting below the one
/// before it, in its own column), so that the units read in the order
/// of the text when they fall on different pages.
fn split_row(row: &[Vec<usize>], s: &Spacing, max_unit: f32, last: bool) -> Vec<Unit> {
    let close = if last {
        s.before_bottom - s.pad + s.bottom_rule
    } else {
        0.0
    };
    let per_unit = (((max_unit - 2.0 * s.pad - close) / s.leading).floor() as usize).max(1);
    let all: Vec<usize> = row.iter().flatten().copied().collect();
    let chunks: Vec<&[usize]> = all.chunks(per_unit).collect();
    let n = chunks.len();
    chunks
        .into_iter()
        .enumerate()
        .map(|(k, chunk)| {
            let content = chunk.len() as f32 * s.leading;
            let mut unit = Unit {
                height: s.pad + content + s.pad,
                lines: chunk
                    .iter()
                    .enumerate()
                    .map(|(j, &i)| (i, s.pad + j as f32 * s.leading))
                    .collect(),
                rules: Vec::new(),
            };
            if last && k + 1 == n {
                unit.rules
                    .push((s.pad + content + s.before_bottom, s.bottom_rule));
                unit.height += close;
            }
            unit
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lines::SetLine;

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-3, "{a} is not {b}");
    }

    fn want(min: f32, max: f32, wraps: bool) -> Want {
        Want { min, max, wraps }
    }

    use crate::lines::Shaper;
    use crate::paragraphs::{Notes, Para, Role, no_images, paragraphs};
    use hypher::Lang;
    use noido_blocks::markdown::parse;

    /// Narrow enough for 270 pt at 11 pt, unwrapped.
    const RIVERS: &str = "| River | Continent | Length (km) |\n\
        |---|---|---|\n\
        | Nile | Africa | 6 650 |\n\
        | Amazon | South America | 6 400 |\n\
        | Yangtze | Asia | 6 300 |\n\
        | Mississippi | North America | 6 275 |\n\
        | Yenisei | Asia | 5 539 |\n\
        | Danube | Europe | 2 850 |\n";

    fn table_of(md: &str) -> (Para, Notes) {
        let (paras, notes) = paragraphs(&parse(md), &mut no_images, &mut Shaper::new());
        let para = paras
            .into_iter()
            .find(|p| matches!(p.role, Role::Table(_)))
            .expect("a table");
        (para, notes)
    }

    fn set(md: &str, placement: Placement, avail: f32, max_unit: f32) -> SetTable {
        let (para, notes) = table_of(md);
        set_table(
            &mut Shaper::new(),
            &para,
            &notes,
            Lang::English,
            placement,
            avail,
            max_unit,
        )
    }

    fn upright(md: &str) -> SetTable {
        set(md, Placement::Upright(11.0), 270.0, 434.0)
    }

    fn right_of(line: &SetLine) -> f32 {
        line.glyphs
            .iter()
            .filter(|g| !g.text.trim().is_empty())
            .map(|g| g.x + g.advance)
            .fold(f32::MIN, f32::max)
    }

    fn text_of(line: &SetLine) -> String {
        line.glyphs.iter().map(|g| g.text.as_str()).collect()
    }

    #[test]
    fn the_rivers_table_at_eleven_points() {
        let t = upright(RIVERS);
        assert!(t.head);
        assert_eq!(t.units.len(), 7);
        let head = 0.88 + 5.0 + 14.0 + 4.3 + 0.55 + 3.0;
        near(t.units[0].height, head);
        assert_eq!(t.units[0].rules.len(), 2);
        near(t.units[0].rules[0].0, 0.0);
        near(t.units[0].rules[0].1, 0.88);
        near(t.units[0].rules[1].0, 0.88 + 5.0 + 14.0 + 4.3);
        near(t.units[0].rules[1].1, 0.55);
        for unit in &t.units[1..6] {
            near(unit.height, 19.0);
            assert!(unit.rules.is_empty());
        }
        let last = &t.units[6];
        near(last.height, 2.5 + 14.0 + 5.0 + 0.88);
        assert_eq!(last.rules.len(), 1);
        near(last.rules[0].0, 2.5 + 14.0 + 5.0);
        assert!(t.width < 270.0, "{}", t.width);
        near(t.x, (270.0 - t.width) / 2.0);
        // A row's lines sit below its top padding.
        near(t.units[1].lines[0].1, 2.5);
    }

    #[test]
    fn numbers_line_up_on_the_decimal_point() {
        let t = upright("| Name | Value |\n|---|---|\n| a | 1.5 |\n| b | 12.25 |\n| c | 300 |\n");
        let dot = |row: usize| {
            let (i, _) = t.units[row].lines[1];
            let g = t.lines[i].glyphs.iter().find(|g| g.text == ".").unwrap();
            g.x
        };
        near(dot(1), dot(2));
        let (i, _) = t.units[3].lines[1];
        let three_hundred = &t.lines[i];
        // "300" has no point: its end is where the others' points are,
        // and the widest number ("12.25") ends at the column's right.
        let (j, _) = t.units[2].lines[1];
        assert!(right_of(three_hundred) <= right_of(&t.lines[j]) + 1e-3);
        near(right_of(&t.lines[j]), t.x + t.width);
        near(right_of(three_hundred), dot(1));
    }

    #[test]
    fn markdown_alignment_wins() {
        let t = upright("| Name | Note |\n|---|--:|\n| a | short |\n| b | a longer note |\n");
        let (i, _) = t.units[1].lines[1];
        let (j, _) = t.units[2].lines[1];
        near(right_of(&t.lines[i]), right_of(&t.lines[j]));
        near(right_of(&t.lines[j]), t.x + t.width);
    }

    #[test]
    fn reading_order_is_row_by_row_cell_by_cell() {
        let t = upright(RIVERS);
        let mut at = 0;
        for unit in &t.units {
            for &(i, _) in &unit.lines {
                for g in &t.lines[i].glyphs {
                    if let Some(d) = &g.drawn {
                        assert!(d.start >= at, "{}", text_of(&t.lines[i]));
                        at = d.end;
                    }
                }
            }
        }
        let (para, _) = table_of(RIVERS);
        assert_eq!(at, para.text.string.len());
    }

    #[test]
    fn a_table_without_a_header_has_no_mid_rule() {
        let (mut para, notes) = table_of("| a | b |\n|---|---|\n| c | d |\n");
        let Role::Table(spec) = &mut para.role else {
            unreachable!()
        };
        spec.head = false;
        let t = set_table(
            &mut Shaper::new(),
            &para,
            &notes,
            Lang::English,
            Placement::Upright(11.0),
            270.0,
            434.0,
        );
        assert!(!t.head);
        assert_eq!(t.units[0].rules.len(), 1);
        assert!(t.units[0].lines.is_empty());
        assert_eq!(t.units.len(), 3);
    }

    #[test]
    fn a_header_without_rows_closes_with_the_bottom_rule() {
        let t = upright("| a | b |\n|---|---|\n");
        assert_eq!(t.units.len(), 1);
        let rules = &t.units[0].rules;
        assert_eq!(rules.len(), 2, "{rules:?}");
        near(rules[1].1, 0.88);
        near(t.units[0].height, rules[1].0 + rules[1].1);
    }

    #[test]
    fn a_row_taller_than_a_page_is_split_in_reading_order() {
        let long = "word ".repeat(400);
        let md = format!("| A | B |\n|---|---|\n| {long} | {long} |\n");
        let t = upright(&md);
        assert!(t.units.len() >= 3, "{}", t.units.len());
        let mut seen = vec![0; t.lines.len()];
        let mut at = 0;
        for unit in &t.units {
            assert!(unit.height <= 434.0 + 1e-3, "{}", unit.height);
            for &(i, dy) in &unit.lines {
                seen[i] += 1;
                assert!(dy + t.lines[i].height <= unit.height + 1e-3);
                for d in t.lines[i].glyphs.iter().filter_map(|g| g.drawn.clone()) {
                    assert!(d.start >= at);
                    at = d.end;
                }
            }
        }
        assert!(seen.iter().all(|&n| n == 1), "{seen:?}");
    }

    #[test]
    fn a_column_at_its_narrowest_keeps_its_longest_word_whole() {
        let md = "| Country | Capital | Population | Area (km²) | Density | GDP (bn $) | Language | Currency | Calling code |\n\
                  |---|---|---|---|---|---|---|---|---|\n\
                  | Denmark | Copenhagen | 5 950 000 | 42 933 | 138.6 | 404.2 | Norwegian | Krone | +45 |\n";
        let t = set(md, Placement::Sideways(8.0), 434.0, 270.0);
        for line in &t.lines {
            assert!(
                !line.glyphs.iter().any(|g| g.text == "\u{ad}"),
                "broken: {}",
                text_of(line)
            );
        }
    }

    #[test]
    fn a_wide_table_fills_the_width() {
        let words = "many words in this cell that want a lot of room ".repeat(2);
        let md = format!("| A | B |\n|---|---|\n| {words} | {words} |\n");
        let t = upright(&md);
        near(t.width, 270.0);
        near(t.x, 0.0);
        for line in &t.lines {
            assert!(right_of(line) <= 270.0 + 1e-3, "{}", text_of(line));
        }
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

    /// A todo list of long hyphenated words, code and plain, with `sep`
    /// after each hyphen.
    fn todo(sep: &str) -> String {
        let w = |s: &str| s.replace('-', sep);
        format!(
            "| # | Test | Notes |\n|---|---|---|\n\
             | 1 | `{}` | {} |\n\
             | 2 | `{}` | {} |\n",
            w("glide-stop-keeps-the-selection-across-pages"),
            w("a-scroll-with-ctrl\u{2013}held-zooms\u{2014}in-and-out"),
            w("arrow-keys-move-the-caret-by-one-glyph"),
            w("page-down-past-the-last-page-stays-on-it"),
        )
    }

    #[test]
    fn hyphenated_words_fit_as_if_they_were_short() {
        // The line breaker breaks after a hyphen or a dash, in code too;
        // the columns' floors must count the pieces, not the whole word.
        let fit_of = |md: &str| {
            let (para, notes) = table_of(md);
            fit(
                &wants(&mut Shaper::new(), &para, &notes, Lang::English),
                270.0,
                434.0,
            )
        };
        let hyphenated = fit_of(&todo("-"));
        assert_eq!(hyphenated.upright, Some(11.0), "{hyphenated:?}");
        assert_eq!(hyphenated, fit_of(&todo("- ")));
    }

    #[test]
    fn hyphenated_words_break_only_after_their_dashes() {
        // Set at its floors, the pieces fit: every line ends after a
        // dash or at a word's end, never inside a piece.
        let md = todo("-");
        let (para, notes) = table_of(&md);
        let want = wants(&mut Shaper::new(), &para, &notes, Lang::English);
        let tight = want.iter().map(|w| w.floor(11.0)).sum::<f32>() + gaps(want.len(), 11.0);
        assert!(tight <= 270.0, "{tight}");
        let t = set(&md, Placement::Upright(11.0), tight + 0.01, 434.0);
        let dashes = ['-', '\u{2013}', '\u{2014}'];
        let words: Vec<&str> = md
            .split(|c: char| c.is_whitespace() || matches!(c, '|' | '`'))
            .filter(|w| !w.is_empty())
            .collect();
        assert!(t.lines.len() > 6, "it wraps");
        for line in &t.lines {
            let text = text_of(line);
            let last = text.split_whitespace().last().unwrap_or("");
            assert!(
                last.ends_with(dashes) || words.iter().any(|w| w.ends_with(last)),
                "{text:?}"
            );
        }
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
