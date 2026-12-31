//! Tables: the arithmetic of their columns, sizes and spacing.
//!
//! Widths are measured at the text size and scale with the size a
//! table is set at.

use std::ops::Range;

use hypher::Lang;
use noido_blocks::{Align, Side};

use crate::house::Style;
use crate::lines::{SetLine, Shaper, shift};
use crate::paragraphs::{Notes, Para, Role, TableSpec, clip};

/// The sizes a table may be set at with 11 pt text, largest first; the last
/// is the floor.
const SIZES: [f32; 4] = [11.0, 10.0, 9.0, 8.0];
/// The book's table size is not lowered below this by one table, with 11 pt
/// text.
const BOOK_FLOOR: f32 = 9.0;
/// A wrapping text column is not made narrower than this many ems.
pub(crate) const READABLE_EM: f32 = 5.0;
/// A cell is set this much wider than its column: a word measured at
/// the text size and scaled can come out a hair wider set at its size, and a
/// column at its narrowest would break it. The gap takes it. With 11 pt text.
const SLACK: f32 = 0.5;

/// The sizes a table may be set at, largest first.
fn sizes(style: &Style) -> [f32; 4] {
    SIZES.map(|size| style.scaled(size))
}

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

pub(crate) fn spacing(style: &Style, size: f32) -> Spacing {
    let k = size / 11.0;
    Spacing {
        leading: style.leading * (size / style.body),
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

/// A column's wish, at the text size: its narrowest width (its longest word, or
/// its widest number), its natural width (its cells unwrapped), and
/// whether it wraps (holds text that can break).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Want {
    pub min: f32,
    pub max: f32,
    pub wraps: bool,
}

impl Want {
    fn at(self, style: &Style, size: f32) -> Want {
        let k = size / style.body;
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

fn gaps(style: &Style, n: usize, size: f32) -> f32 {
    spacing(style, size).gap * n.saturating_sub(1) as f32
}

/// Column widths at `size` in `avail` points (gaps included): the
/// natural widths if they fit, else each its floor and a share of the
/// rest by how much more it wants; `None` when the floors don't fit.
pub(crate) fn columns(style: &Style, want: &[Want], size: f32, avail: f32) -> Option<Vec<f32>> {
    let want: Vec<Want> = want.iter().map(|w| w.at(style, size)).collect();
    let room = avail - gaps(style, want.len(), size);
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

/// The space between `n` squeezed columns: less than the usual when that
/// alone would push them off the page.
fn squeezed_gap(style: &Style, n: usize, size: f32, avail: f32) -> f32 {
    if style.is_pocketbook() {
        return spacing(style, size).gap;
    }
    let most = 0.9 * avail.max(0.0) / n.saturating_sub(1).max(1) as f32;
    spacing(style, size).gap.min(most)
}

/// The last resort: widths in proportion to the natural ones, filling
/// `avail`; words wider than their column break.
pub(crate) fn squeezed(style: &Style, want: &[Want], size: f32, avail: f32) -> Vec<f32> {
    let gaps = squeezed_gap(style, want.len(), size, avail) * want.len().saturating_sub(1) as f32;
    let room = (avail - gaps).max(0.0);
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

pub(crate) fn fit(style: &Style, want: &[Want], upright: f32, sideways: f32) -> Fit {
    let largest = |avail: f32| {
        sizes(style)
            .into_iter()
            .find(|&size| columns(style, want, size, avail).is_some())
    };
    Fit {
        upright: largest(upright),
        sideways: largest(sideways),
    }
}

/// How a table is set: upright or sideways at a size, or at the floor
/// with squeezed columns, `turned` if the page has more room that way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Placement {
    Upright(f32),
    Sideways(f32),
    Squeezed { size: f32, turned: bool },
}

/// The size every table of a book is set at: the smallest that the
/// tables fitting upright at `BOOK_FLOOR` or larger need.
pub(crate) fn book_size(style: &Style, fits: &[Fit]) -> f32 {
    fits.iter()
        .filter_map(|f| f.upright)
        .filter(|&s| s >= style.scaled(BOOK_FLOOR))
        .fold(sizes(style)[0], f32::min)
}

/// How one table is set in a book whose tables are `book` points.
pub(crate) fn placement(style: &Style, fit: Fit, book: f32) -> Placement {
    match (fit.upright, fit.sideways) {
        (Some(s), _) if s >= book => Placement::Upright(book),
        (Some(s), _) => Placement::Upright(s),
        (None, Some(s)) => Placement::Sideways(s.min(book)),
        (None, None) => Placement::Squeezed {
            size: sizes(style)[SIZES.len() - 1],
            turned: style.measure < style.column(),
        },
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
/// one taller than a page.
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
    /// The header first, or the top rule alone when there is none.
    pub units: Vec<Unit>,
    /// `units[0]` is a header, repeated on a continuation page.
    pub head: bool,
    /// How many units the header (or the top rule) takes.
    pub head_units: usize,
    /// How many rows it has under the header.
    pub rows: usize,
    /// The table's left within the width it was set in, and its width.
    pub x: f32,
    pub width: f32,
    pub size: f32,
    /// Its first row was too tall for a page under the top rule, and is
    /// split to fit: the rule was once left alone on a page.
    pub first_row_anew: bool,
}

impl SetTable {
    /// What must fit under the headings that keep the table: its header
    /// (or its top rule) and its first row, or a few lines of it. An only
    /// row too short to split has the captions `under` it there too.
    pub(crate) fn opening(&self, style: &Style, under: f32) -> f32 {
        let rows = &self.units[self.head_units..];
        let lines: usize = rows.iter().map(|u| u.lines.len()).sum();
        let height: f32 = rows.iter().map(|u| u.height).sum();
        let row = if self.rows == 1 && lines < 2 * FEW {
            height + under
        } else {
            let first = rows.first().map_or(0.0, |u| u.height);
            first.min(few(&spacing(style, self.size)))
        };
        self.units[0].height + row
    }
}

/// The lines a row is split to at least.
const FEW: usize = 3;

/// Split to less than a few lines, a row reads worse than one apart from
/// its caption.
fn few(s: &Spacing) -> f32 {
    FEW as f32 * s.leading + 2.0 * s.pad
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
        inset_right: 0.0,
        new_page: false,
        quote_edge: false,
        gap: false,
        align: Side::Start,
        hang: 0.0,
        note: None,
        heading: None,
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
            let para = cell_para(table, range.clone(), header, shaper.style().body);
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
        .find(|g| g.drawn().is_some_and(|d| d.start == at))
        .map_or_else(|| right_of(line), |g| g.x)
}

/// Lays a table out at `placement`'s size in `avail` points, on pages
/// `frame` tall. A header taller than half the frame is not repeated. A
/// row that does not fit a page, under the header where that is
/// repeated, is split into several units, and so is a header. `captions`
/// is the room its captions over and under it take, with the headings
/// over it: the first and the last row fit a page with them, or are split.
#[allow(clippy::too_many_arguments)]
pub(crate) fn set_table(
    shaper: &mut Shaper,
    table: &Para,
    notes: &Notes,
    lang: Lang,
    placement: Placement,
    avail: f32,
    frame: f32,
    captions: (f32, f32),
) -> SetTable {
    let spec = spec_of(table);
    let (size, squeeze) = match placement {
        Placement::Upright(s) | Placement::Sideways(s) => (s, false),
        Placement::Squeezed { size, .. } => (size, true),
    };
    let style = *shaper.style();
    let mut s = spacing(&style, size);
    let want = wants(shaper, table, notes, lang);
    let widths = (!squeeze)
        .then(|| columns(&style, &want, size, avail))
        .flatten()
        .unwrap_or_else(|| {
            s.gap = squeezed_gap(&style, want.len(), size, avail);
            squeezed(&style, &want, size, avail)
        });
    let width = widths.iter().sum::<f32>() + s.gap * widths.len().saturating_sub(1) as f32;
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
                    let mut lines =
                        shaper.set_cell(&para, notes, lang, widths[c] + style.scaled(SLACK));
                    for line in &mut lines {
                        for g in &mut line.glyphs {
                            if let Some(d) = g.drawn() {
                                g.drawn = Some((d.start + range.start..d.end + range.start).into());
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

    let mut units = Vec::new();
    let rows_after_head = spec.rows.len() - body;
    let top = Edge {
        inner: s.after_top,
        rule: s.top_rule,
        outer: 0.0,
    };
    let pad = Edge::pad(&s);
    let bottom = Edge {
        inner: s.before_bottom,
        rule: s.bottom_rule,
        outer: 0.0,
    };
    if spec.head {
        let under = if rows_after_head == 0 {
            bottom
        } else {
            Edge {
                inner: s.before_mid,
                rule: s.mid_rule,
                outer: s.after_mid - s.pad,
            }
        };
        units.extend(units_of(&placed[0], &s, (top, under), Room::same(frame)));
    } else {
        units.push(Unit {
            height: s.top_rule + (s.after_top - s.pad),
            lines: Vec::new(),
            rules: vec![(0.0, s.top_rule)],
        });
    }
    let head_units = units.len();
    // Repeated, a tall header would leave its rows little of each page.
    let head = spec.head && head_units == 1 && units[0].height <= frame / 2.0;
    let room = if head { frame - units[0].height } else { frame };
    // Over the first row there is the header even if it isn't repeated, or
    // the top rule.
    let first_room = frame - units[0].height - captions.0;
    let last_room = room - captions.1;
    let few = few(&s);
    let mut first_row_anew = false;
    for (k, row) in placed[body..].iter().enumerate() {
        let under = if k + 1 == rows_after_head {
            bottom
        } else {
            pad
        };
        let mut room = Room::same(room);
        if k == 0 && head_units == 1 && captions.0 > 0.0 && first_room >= few {
            room.first = room.first.min(first_room);
        }
        if k + 1 == rows_after_head && captions.1 > 0.0 && last_room >= few {
            room.last = room.last.min(last_room);
        }
        room.whole = room.first.min(room.last);
        // The only row has both on its page, unless it is split; it is
        // not when it is too short to have a few lines on either side.
        let both = first_room - captions.1;
        let splits = both >= few || row.iter().map(Vec::len).sum::<usize>() >= 2 * FEW;
        if rows_after_head == 1 && head_units == 1 && captions.1 > 0.0 && splits {
            room.whole = room.whole.min(both);
        }
        let mut row_units = units_of(row, &s, (pad, under), room);
        // The top rule would be alone on a page.
        let under_rule = frame - units[0].height;
        if k == 0 && !spec.head && row_units[0].height > under_rule + 1e-3 {
            room.first = under_rule;
            room.whole = room.whole.min(under_rule);
            row_units = units_of(row, &s, (pad, under), room);
            first_row_anew = true;
        }
        units.extend(row_units);
    }
    SetTable {
        lines,
        units,
        head,
        head_units,
        rows: rows_after_head,
        x,
        width,
        size,
        first_row_anew,
    }
}

/// What is above or below a row's line boxes: the space next to them, a
/// rule (none when 0 thick), and the space beyond it.
#[derive(Clone, Copy)]
struct Edge {
    inner: f32,
    rule: f32,
    outer: f32,
}

impl Edge {
    /// A row's padding.
    fn pad(s: &Spacing) -> Self {
        Edge {
            inner: s.pad,
            rule: 0.0,
            outer: 0.0,
        }
    }

    fn height(self) -> f32 {
        self.outer + self.rule + self.inner
    }
}

/// How tall a row's units may be: the row as one, or split, its first
/// unit, its last, and those between them.
#[derive(Clone, Copy, PartialEq)]
struct Room {
    whole: f32,
    first: f32,
    middle: f32,
    last: f32,
}

impl Room {
    fn same(room: f32) -> Self {
        Room {
            whole: room,
            first: room,
            middle: room,
            last: room,
        }
    }
}

/// How many of a split row's `n` lines each of its units holds, `room`
/// counted in lines. Each is filled, but next to a caption the last one
/// has a few of them at least.
fn split_lines(n: usize, room: Room) -> Vec<usize> {
    let few = if room == Room::same(room.middle) {
        1
    } else {
        (room.last as usize).min(FEW)
    };
    let mut out = Vec::new();
    let mut left = n;
    while left > 0 {
        let (most, end) = if out.is_empty() {
            (room.first, room.whole)
        } else {
            (room.middle, room.last)
        };
        let (most, end) = (most as usize, end as usize);
        let count = if left <= end {
            left
        } else {
            most.min(left.saturating_sub(few))
        };
        // A line at least, however little room there is.
        let count = count.max(1);
        out.push(count);
        left -= count;
    }
    out
}

/// A row (or the header), its cells' lines side by side: one unit, or,
/// taller than its `room`, several no taller than that. Split, its cells'
/// lines follow one another (each cell starting below the one before it,
/// in its own column), so that the units read in the order of the text
/// when they fall on different pages; between the units it has a row's
/// padding.
fn units_of(
    row: &[Vec<usize>],
    s: &Spacing,
    (above, below): (Edge, Edge),
    room: Room,
) -> Vec<Unit> {
    let tallest = row.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let unit = |lines: Vec<(usize, usize)>, count: usize, above: Edge, below: Edge| {
        let first = above.height();
        let content = first + count as f32 * s.leading;
        let mut rules = Vec::new();
        if above.rule > 0.0 {
            rules.push((above.outer, above.rule));
        }
        if below.rule > 0.0 {
            rules.push((content + below.inner, below.rule));
        }
        Unit {
            height: content + below.height(),
            lines: lines
                .into_iter()
                .map(|(i, k)| (i, first + k as f32 * s.leading))
                .collect(),
            rules,
        }
    };
    if above.height() + tallest as f32 * s.leading + below.height() <= room.whole {
        let lines = row
            .iter()
            .flat_map(|ids| ids.iter().enumerate().map(|(k, &i)| (i, k)))
            .collect();
        return vec![unit(lines, tallest, above, below)];
    }
    let pad = Edge::pad(s);
    let edges = above.height().max(s.pad) + below.height().max(s.pad);
    let count = |room: f32| ((room - edges) / s.leading).floor().max(1.0);
    let all: Vec<usize> = row.iter().flatten().copied().collect();
    let counts = split_lines(
        all.len(),
        Room {
            whole: count(room.whole),
            first: count(room.first),
            middle: count(room.middle),
            last: count(room.last),
        },
    );
    let mut rest = &all[..];
    let chunks: Vec<&[usize]> = counts
        .into_iter()
        .map(|count| {
            let (chunk, after) = rest.split_at(count);
            rest = after;
            chunk
        })
        .collect();
    let n = chunks.len();
    chunks
        .into_iter()
        .enumerate()
        .map(|(k, chunk)| {
            unit(
                chunk.iter().enumerate().map(|(j, &i)| (i, j)).collect(),
                chunk.len(),
                if k == 0 { above } else { pad },
                if k + 1 == n { below } else { pad },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // The functions, in Pocketbook's style.
    fn spacing(size: f32) -> Spacing {
        super::spacing(&Style::pocketbook(), size)
    }
    fn gaps(n: usize, size: f32) -> f32 {
        super::gaps(&Style::pocketbook(), n, size)
    }
    fn columns(want: &[Want], size: f32, avail: f32) -> Option<Vec<f32>> {
        super::columns(&Style::pocketbook(), want, size, avail)
    }
    fn squeezed(want: &[Want], size: f32, avail: f32) -> Vec<f32> {
        super::squeezed(&Style::pocketbook(), want, size, avail)
    }
    fn fit(want: &[Want], upright: f32, sideways: f32) -> Fit {
        super::fit(&Style::pocketbook(), want, upright, sideways)
    }
    fn book_size(fits: &[Fit]) -> f32 {
        super::book_size(&Style::pocketbook(), fits)
    }
    fn placement(fit: Fit, book: f32) -> Placement {
        super::placement(&Style::pocketbook(), fit, book)
    }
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

    fn set(md: &str, placement: Placement, avail: f32, frame: f32) -> SetTable {
        let (para, notes) = table_of(md);
        set_table(
            &mut Shaper::new(),
            &para,
            &notes,
            Lang::English,
            placement,
            avail,
            frame,
            (0.0, 0.0),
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
                    if let Some(d) = g.drawn() {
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
            (0.0, 0.0),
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
                for d in t.lines[i].glyphs.iter().filter_map(|g| g.drawn()) {
                    assert!(d.start >= at);
                    at = d.end;
                }
            }
        }
        assert!(seen.iter().all(|&n| n == 1), "{seen:?}");
    }

    /// A one-column table with a header of `n` lines (one unbreakable
    /// word each, too wide for two on a line) and `rows` rows.
    fn tall_header(n: usize, rows: usize) -> String {
        let head = "1234567890123456789012345678 ".repeat(n);
        format!("| {head} |\n|---|\n{}", "| row |\n".repeat(rows))
    }

    /// Every line of `t` is in one unit, inside it and in reading order.
    fn assert_units_hold_every_line(t: &SetTable) {
        let lines: Vec<usize> = t
            .units
            .iter()
            .flat_map(|u| u.lines.iter().map(|&(i, _)| i))
            .collect();
        assert_eq!(lines, (0..t.lines.len()).collect::<Vec<_>>());
        for unit in &t.units {
            for &(i, dy) in &unit.lines {
                assert!(dy >= 0.0 && dy + t.lines[i].height <= unit.height + 1e-3);
            }
            for &(y, thick) in &unit.rules {
                assert!(y >= 0.0 && y + thick <= unit.height + 1e-3);
            }
        }
    }

    #[test]
    fn a_header_over_half_the_frame_is_not_repeated() {
        // At 11 pt a header of n lines is 13.73 + 14 n tall: 14 lines are
        // 209.73, 15 are 223.73. Half of 434 is 217.
        let set = |n| set(&tall_header(n, 3), Placement::Upright(11.0), 270.0, 434.0);
        let (under, over) = (set(14), set(15));
        near(under.units[0].height, 209.73);
        near(over.units[0].height, 223.73);
        assert!(under.head, "just under half: repeated");
        assert!(!over.head, "just over half: not repeated");
        for t in [under, over] {
            assert_eq!(t.units.len(), 4, "neither is split");
            assert_units_hold_every_line(&t);
        }
    }

    #[test]
    fn a_sideways_header_is_judged_by_the_turned_frame() {
        // At 8 pt: 9.99 + 10.18 n; half the turned frame of 270 is 135.
        let set = |n| set(&tall_header(n, 3), Placement::Sideways(8.0), 200.0, 270.0);
        assert!(set(12).head, "{}", set(12).units[0].height);
        assert!(!set(13).head, "{}", set(13).units[0].height);
    }

    #[test]
    fn a_header_taller_than_the_frame_is_split_as_a_row_is() {
        let t = upright(&tall_header(70, 3));
        assert!(!t.head);
        assert_units_hold_every_line(&t);
        for unit in &t.units {
            assert!(unit.height <= 434.0 + 1e-3, "{}", unit.height);
        }
        // The top rule on its first unit, the rule under it on its last.
        let ruled: Vec<(usize, usize)> = t
            .units
            .iter()
            .enumerate()
            .filter(|(_, u)| !u.rules.is_empty())
            .map(|(i, u)| (i, u.rules.len()))
            .collect();
        let rows = 3;
        let last = t.units.len() - rows - 1;
        assert!(last > 0, "split");
        assert_eq!(ruled, [(0, 1), (last, 1), (t.units.len() - 1, 1)]);
        near(t.units[0].rules[0].1, 0.88);
        near(t.units[last].rules[0].1, 0.55);
    }

    #[test]
    fn a_tall_header_without_rows_closes_with_the_bottom_rule() {
        for n in [20, 70] {
            let t = upright(&tall_header(n, 0));
            assert_units_hold_every_line(&t);
            for unit in &t.units {
                assert!(unit.height <= 434.0 + 1e-3, "{}", unit.height);
            }
            let last = t.units.last().unwrap();
            let &(y, thick) = last.rules.last().unwrap();
            near(thick, 0.88);
            near(last.height, y + thick);
        }
    }

    #[test]
    fn a_row_under_a_repeated_header_leaves_it_room() {
        let long = "word ".repeat(400);
        let t = upright(&format!("| A |\n|---|\n| {long} |\n"));
        assert!(t.head);
        for unit in &t.units[1..] {
            assert!(unit.height <= 434.0 - t.units[0].height + 1e-3);
        }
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
            // The mark that joins code to the next line.
            let last = last.trim_end_matches('\u{ad}');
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
        assert_eq!(
            placement(fit(None, None), 10.0),
            Placement::Squeezed {
                size: 8.0,
                turned: true
            }
        );
        // The way it has more room: upright on a page wider than tall.
        let mut wide = noido_core::Typography::a4();
        wide.set_paper(297.0, 210.0);
        let wide = Style::from(&wide);
        assert!(matches!(
            super::placement(&wide, fit(None, None), 10.0),
            Placement::Squeezed { turned: false, .. }
        ));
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
    fn a_date_is_no_number() {
        assert_eq!(number_column(&["2026-12-25"]), None);
        assert_eq!(number_column(&["12", "2026-12-25"]), None);
        // As text, dates start at the column's left.
        let t = upright("| Name | Day |\n|---|---|\n| a | 2026-12-25 |\n| b | 2026-1-5 |\n");
        let left = |row: usize| t.lines[t.units[row].lines[1].0].glyphs[0].x;
        near(left(1), left(2));
    }

    /// A number with only one kind of mark, before three digits or more than
    /// once, may have it between its thousands. The others in the column
    /// tell, and the point is the decimal mark where none does.
    #[test]
    fn a_number_that_can_be_whole_settles_no_decimal_mark() {
        for whole in ["300", "1,234", "1.234", "1,234,567", "1.234.567"] {
            assert_eq!(number_column(&[whole]), Some('.'), "{whole}");
            assert_eq!(number_column(&[whole, "3.75"]), Some('.'), "{whole}");
            assert_eq!(number_column(&[whole, "3,75"]), Some(','), "{whole}");
        }
    }

    #[test]
    fn the_last_of_a_comma_and_a_point_is_the_decimal_mark() {
        assert_eq!(number_column(&["1,234.567"]), Some('.'));
        assert_eq!(number_column(&["1.234,567"]), Some(','));
        assert_eq!(number_column(&["1,234,567.8"]), Some('.'));
        assert_eq!(number_column(&["1.234.567,8"]), Some(','));
        assert_eq!(number_column(&["1.234,5", "1,234.5"]), None);
    }

    #[test]
    fn mark_at_finds_the_decimal_mark_or_the_end() {
        assert_eq!(mark_at("12.25", '.'), 2);
        assert_eq!(mark_at("6 650", '.'), 5);
        assert_eq!(mark_at("1,234.5", '.'), 5);
    }

    /// The lines of each unit but the header's, of a table laid out with
    /// `captions` over and under it.
    fn rows_between(md: &str, captions: (f32, f32)) -> (Vec<usize>, Vec<f32>) {
        let (para, notes) = table_of(md);
        let place = Placement::Upright(11.0);
        let t = set_table(
            &mut Shaper::new(),
            &para,
            &notes,
            Lang::English,
            place,
            270.0,
            434.0,
            captions,
        );
        let head = t.units[0].height;
        let units = t.units[1..].iter();
        let room = units.clone().map(|u| 434.0 - head - u.height).collect();
        (units.map(|u| u.lines.len()).collect(), room)
    }

    #[test]
    fn only_the_ends_of_a_split_row_leave_room_for_the_captions() {
        // One row of some four pages: one column, so its lines are its
        // text's.
        let md = format!("| H |\n|---|\n| {} |\n", "word ".repeat(1000));
        let (plain, _) = rows_between(&md, (0.0, 0.0));
        let full = plain[0];
        let (lines, room) = rows_between(&md, (200.0, 150.0));
        assert_eq!(lines.iter().sum::<usize>(), plain.iter().sum::<usize>());
        let last = lines.len() - 1;
        assert!(room[0] >= 200.0 && room[0] < 200.0 + 14.0, "{room:?}");
        assert!(room[last] >= 150.0, "{room:?}");
        assert!(last >= 3, "{lines:?}");
        // Full, but where the last would be left a line or two.
        assert!(lines[1..last - 1].iter().all(|&n| n == full), "{lines:?}");
        assert!(lines[last - 1] >= full - 3 || lines[last] >= 3, "{lines:?}");
        // The first of several rows, and the last, likewise.
        let long = "word ".repeat(700);
        let md = format!("| H |\n|---|\n| {long} |\n| x |\n| {long} |\n");
        let (lines, _) = rows_between(&md, (200.0, 150.0));
        let x = lines.iter().position(|&n| n == 1).unwrap();
        assert!(lines[0] < full && lines[1] == full, "{lines:?}");
        assert!(lines[x + 1] == full, "{lines:?}");
    }

    #[test]
    fn the_last_piece_of_a_split_row_is_a_few_lines_at_least() {
        for words in (300..800).step_by(7) {
            let md = format!("| H |\n|---|\n| {} |\n", "word ".repeat(words));
            let (lines, room) = rows_between(&md, (0.0, 200.0));
            let last = lines.len() - 1;
            assert!(room[last] >= 200.0, "{words}: {room:?}");
            // Shortened for the caption, the piece before it gives it no
            // less than three lines.
            let (plain, _) = rows_between(&md, (0.0, 0.0));
            if lines != plain {
                assert!(lines[last] >= 3, "{words}: {lines:?}");
            }
        }
    }
}
