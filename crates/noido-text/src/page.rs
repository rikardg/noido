//! Assembling a page's glyphs into lines and words.

use std::collections::HashMap;
use std::ops::Range;

pub use noido_engine::Rect;
use noido_engine::{Glyph, Point, Rotation, Size};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// A move across the baseline further than this many ems starts a new line,
/// as does a move back along it.
const NEW_LINE: f32 = 0.5;
/// A gap wider than this many ems between glyphs, less their run's
/// letter-spacing, is a space.
const SPACE: f32 = 0.1;
/// How far past a glyph's start, in ems, a mark's centre must be to count
/// as over it at a line start: past rounding, short of any drawn accent.
const START_EDGE: f32 = 1e-3;
/// Letters further apart than this many ems are not letter-spaced but
/// set apart.
const MAX_TRACKING: f32 = 0.15;
/// How far above a target point, in points, the line it names may start:
/// hyperref puts its anchors a little above the text.
pub const LINE_TOLERANCE: f32 = 4.0;

/// A page's text in content-stream order, each character mapped back to the
/// glyph it came from.
#[derive(Debug, Default)]
pub struct PageText {
    /// Lines joined with newlines.
    text: String,
    /// Per character of `text`: the glyph it came from, [`NO_GLYPH`] for an
    /// inserted space or newline.
    sources: Vec<u32>,
    /// Per line, the index of its first character.
    line_starts: Vec<u32>,
    /// Per glyph, its horizontal span in the upright frame: the page turned
    /// so its text runs left to right.
    spans: Spans,
    /// Per line, the union of its glyphs' bounds in the upright frame. Every
    /// line begins with a glyph (the newline that ends the line before it is
    /// on that line), so this is `Some` for every line; the option is kept
    /// for a line that would hold inserted characters only.
    line_bounds: Vec<Option<Rect>>,
    /// The turn from the upright frame to the page's: the direction most
    /// of the page's text runs in.
    upright: Rotation,
    /// Whether the page is typeset: a line-end `-` is then the source's own,
    /// and only a soft hyphen (the typesetter's added one) breaks a word.
    marked_hyphens: bool,
}

/// The glyph an inserted space or newline has none of.
const NO_GLYPH: u32 = u32::MAX;
/// A compact span stores x and width in sixteenths of a point.
const SPAN_SCALE: f32 = 16.0;
/// The least compact coordinate: `i16::MIN` sixteenths of a point.
const SPAN_MIN: f32 = i16::MIN as f32 / SPAN_SCALE;
/// The greatest compact coordinate: `i16::MAX` sixteenths of a point.
const SPAN_LIMIT: f32 = i16::MAX as f32 / SPAN_SCALE;

/// One horizontal span per glyph, in the upright frame. The vertical band
/// belongs to the line.
#[derive(Debug)]
enum Spans {
    /// x and width at a sixteenth of a point.
    Compact(Vec<[i16; 2]>),
    /// x and width in points, for a page whose spans do not fit `i16`.
    Wide(Vec<[f32; 2]>),
}

impl Default for Spans {
    fn default() -> Spans {
        Spans::Compact(Vec::new())
    }
}

impl Spans {
    /// `rects` compactly when they fit, exactly otherwise.
    fn new(rects: &[Rect]) -> Spans {
        let fits = rects
            .iter()
            .all(|r| r.x >= SPAN_MIN && r.x + r.width <= SPAN_LIMIT && r.width <= SPAN_LIMIT);
        if fits {
            Spans::Compact(
                rects
                    .iter()
                    .map(|r| [sixteenths(r.x), sixteenths(r.width)])
                    .collect(),
            )
        } else {
            Spans::Wide(rects.iter().map(|r| [r.x, r.width]).collect())
        }
    }

    /// The glyph's x and width in the upright frame.
    fn xw(&self, glyph: usize) -> (f32, f32) {
        match self {
            Spans::Compact(spans) => {
                let [x, width] = spans[glyph];
                (x as f32 / SPAN_SCALE, width as f32 / SPAN_SCALE)
            }
            Spans::Wide(spans) => {
                let [x, width] = spans[glyph];
                (x, width)
            }
        }
    }

    fn memory_bytes(&self) -> usize {
        match self {
            Spans::Compact(spans) => spans.capacity() * std::mem::size_of::<[i16; 2]>(),
            Spans::Wide(spans) => spans.capacity() * std::mem::size_of::<[f32; 2]>(),
        }
    }
}

/// `value` points in sixteenths of a point, clamped to `i16`.
fn sixteenths(value: f32) -> i16 {
    (value * SPAN_SCALE)
        .round()
        .clamp(i16::MIN as f32, i16::MAX as f32) as i16
}

/// A piece of text from one glyph (with any marks joined to it), or
/// inserted between glyphs.
struct Cluster {
    text: String,
    glyph: Option<usize>,
    line: usize,
}

impl PageText {
    pub fn new(glyphs: Vec<Glyph>) -> PageText {
        PageText::build(glyphs, false)
    }

    /// The text of a page from layout, which draws every hyphen it adds at
    /// a line break as a soft hyphen (`\u{ad}`): a `-` or `‐` at a line end
    /// belongs to its word, and only a soft hyphen (or `¬`) breaks one.
    pub fn with_marked_hyphens(glyphs: Vec<Glyph>) -> PageText {
        PageText::build(glyphs, true)
    }

    /// Whether this page's line-end hyphens are marked; see
    /// [`PageText::with_marked_hyphens`].
    pub fn marked_hyphens(&self) -> bool {
        self.marked_hyphens
    }

    fn build(glyphs: Vec<Glyph>, marked_hyphens: bool) -> PageText {
        let upright = writing_direction(&glyphs);
        let rects: Vec<Rect> = glyphs
            .iter()
            .map(|g| upright.inverse().rect(bounds_of(g), ZERO))
            .collect();
        let clusters = assemble(&glyphs);
        let mut text = String::new();
        let mut sources = Vec::new();
        let mut line_starts = Vec::new();
        let mut line_bounds: Vec<Option<Rect>> = Vec::new();
        for cluster in clusters {
            while line_starts.len() <= cluster.line {
                line_starts
                    .push(u32::try_from(sources.len()).expect("a page's characters fit in u32"));
            }
            if line_bounds.len() <= cluster.line {
                line_bounds.resize(cluster.line + 1, None);
            }
            if let Some(glyph) = cluster.glyph {
                let b = rects[glyph];
                line_bounds[cluster.line] = Some(match line_bounds[cluster.line] {
                    None => b,
                    Some(line) => union(line, b),
                });
            }
            for c in cluster.text.nfc() {
                text.push(c);
                sources.push(match cluster.glyph {
                    Some(glyph) => u32::try_from(glyph).expect("a page's glyphs fit in u32"),
                    None => NO_GLYPH,
                });
            }
        }
        line_bounds.resize(line_starts.len(), None);
        // Pushed a character at a time; trim the growth the pushes left, so
        // a page costs its characters and not its next power of two.
        sources.shrink_to_fit();
        line_starts.shrink_to_fit();
        line_bounds.shrink_to_fit();
        PageText {
            text,
            sources,
            line_starts,
            spans: Spans::new(&rects),
            line_bounds,
            upright,
            marked_hyphens,
        }
    }

    /// The text, lines joined with newlines.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// How many `char`s the text has; character indices count these.
    pub fn char_count(&self) -> usize {
        self.sources.len()
    }

    /// What holding this page costs, in bytes: the struct and the buffers it
    /// owns. An estimate of the heap behind it, for a cache that keeps a
    /// budget.
    pub fn memory_bytes(&self) -> usize {
        std::mem::size_of::<PageText>()
            + self.text.capacity()
            + self.sources.capacity() * std::mem::size_of::<u32>()
            + self.line_starts.capacity() * std::mem::size_of::<u32>()
            + self.line_bounds.capacity() * std::mem::size_of::<Option<Rect>>()
            + self.spans.memory_bytes()
    }

    /// The line character `char` is on; a newline is on the line it ends.
    pub fn line_of(&self, char: usize) -> usize {
        self.line_starts
            .partition_point(|&start| start as usize <= char)
            .checked_sub(1)
            .expect("a character is on a line")
    }

    /// The bounds of the glyph character `char` was drawn with: its span,
    /// with its line's band for height; `None` for inserted spaces and
    /// newlines.
    pub fn glyph_bounds(&self, char: usize) -> Option<Rect> {
        let glyph = self.sources[char];
        (glyph != NO_GLYPH).then(|| {
            let (x, width) = self.spans.xw(glyph as usize);
            let band = self.line_bounds[self.line_of(char)].expect("a glyph's line has bounds");
            self.out(Rect {
                x,
                y: band.y,
                width,
                height: band.height,
            })
        })
    }

    /// The index of the glyph character `char` was drawn with; `None` for
    /// inserted spaces and newlines.
    pub fn glyph_of(&self, char: usize) -> Option<usize> {
        let glyph = self.sources[char];
        (glyph != NO_GLYPH).then_some(glyph as usize)
    }

    /// `r`, in the upright frame, in the page's.
    fn out(&self, r: Rect) -> Rect {
        self.upright.rect(r, ZERO)
    }

    /// The page's point (`x`, `y`) in the upright frame.
    fn upright_point(&self, x: f32, y: f32) -> (f32, f32) {
        let p = self.upright.inverse().point(Point { x, y }, ZERO);
        (p.x, p.y)
    }

    /// The line a link target at (`x`, `y`) names: of the lines starting
    /// no more than [`LINE_TOLERANCE`] above `y` and reaching past `x`, the
    /// one nearest below, by position on the page. Without `y`, the top
    /// line. Missing coordinates don't constrain.
    ///
    /// "Above", "below" and "past" go by the way the page's text runs:
    /// the target and the lines are compared in the upright frame.
    pub fn line_near(&self, x: Option<f32>, y: Option<f32>) -> Option<Rect> {
        let (x, y) = self.upright_target(x, y);
        self.lines()
            .iter()
            .flatten()
            .copied()
            .filter(|r| y.is_none_or(|y| r.y >= y - LINE_TOLERANCE))
            .filter(|r| x.is_none_or(|x| r.x + r.width > x))
            .min_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)))
            .map(|r| self.out(r))
    }

    /// A bar `thickness` across the page's text, along its lines, at the
    /// target's place across them (its height, for upright text). `None`
    /// without text or without that coordinate.
    pub fn bar_across(&self, x: Option<f32>, y: Option<f32>, thickness: f32) -> Option<Rect> {
        let (_, y) = self.upright_target(x, y);
        let y = y?;
        let rects: Vec<Rect> = self.lines().iter().flatten().copied().collect();
        let left = rects.iter().map(|r| r.x).reduce(f32::min)?;
        let right = rects.iter().map(|r| r.x + r.width).reduce(f32::max)?;
        Some(self.out(Rect {
            x: left,
            y: y - thickness / 2.0,
            width: right - left,
            height: thickness,
        }))
    }

    /// A target's coordinates in the upright frame. Each comes from one of
    /// the page's, so a missing one leaves the one it turns into missing.
    fn upright_target(&self, x: Option<f32>, y: Option<f32>) -> (Option<f32>, Option<f32>) {
        let p = self.upright.inverse().point(
            Point {
                x: x.unwrap_or(f32::NAN),
                y: y.unwrap_or(f32::NAN),
            },
            ZERO,
        );
        let known = |v: f32| (!v.is_nan()).then_some(v);
        (known(p.x), known(p.y))
    }

    /// Each line's bounds by line index, in the upright frame. `None` would
    /// be a line without glyphs, which the assembler does not make.
    pub(crate) fn lines(&self) -> &[Option<Rect>] {
        &self.line_bounds
    }

    /// The line nearest (`x`, `y`). `None` without glyphs.
    fn line_at(&self, x: f32, y: f32) -> Option<usize> {
        self.line_for(x, y).map(|(line, _)| line)
    }

    /// The line for a point at (`x`, `y`), and whether the point is past
    /// its column's first or last line. The column is the one holding the
    /// nearest line; within it, the line is the nearest by height, then by
    /// x. `None` without glyphs.
    fn line_for(&self, x: f32, y: f32) -> Option<(usize, Beyond)> {
        let lines = self.lines();
        let rect = |line: usize| lines[line].expect("a column holds lines with glyphs");
        let gap = |lo: f32, hi: f32, at: f32| (lo - at).max(at - hi).max(0.0);
        let dx = |r: Rect| gap(r.x, r.x + r.width, x);
        let dy = |r: Rect| gap(r.y, r.y + r.height, y);
        let nearest = (0..lines.len())
            .filter(|&l| lines[l].is_some())
            .min_by(|&a, &b| {
                let d = |l| dx(rect(l)).hypot(dy(rect(l)));
                d(a).total_cmp(&d(b))
            })?;
        let column = columns(self.lines())
            .into_iter()
            .find(|column| column.contains(&nearest))?;
        let extent = column
            .iter()
            .map(|&l| rect(l))
            .reduce(union)
            .expect("not empty");
        let line = column.into_iter().min_by(|&a, &b| {
            dy(rect(a))
                .total_cmp(&dy(rect(b)))
                .then(dx(rect(a)).total_cmp(&dx(rect(b))))
        })?;
        let beyond = if y < extent.y {
            Beyond::Above
        } else if y > extent.y + extent.height {
            Beyond::Below
        } else {
            Beyond::Within
        };
        Some((line, beyond))
    }

    /// The characters drawn with a glyph on `line`, with their bounds in
    /// the upright frame.
    fn glyph_chars(&self, line: usize) -> impl Iterator<Item = (usize, Rect)> + '_ {
        let start = self.line_starts[line] as usize;
        let end = self
            .line_starts
            .get(line + 1)
            .map_or(self.sources.len(), |&start| start as usize);
        let band = self.line_bounds[line];
        self.sources[start..end]
            .iter()
            .enumerate()
            .filter_map(move |(i, &glyph)| {
                if glyph == NO_GLYPH {
                    return None;
                }
                let (x, width) = self.spans.xw(glyph as usize);
                let band = band.expect("a glyph's line has bounds");
                Some((
                    start + i,
                    Rect {
                        x,
                        y: band.y,
                        width,
                        height: band.height,
                    },
                ))
            })
    }

    /// The caret (`0..=char_count`) a point at (`x`, `y`) places: on the
    /// nearest line, before the glyph whose horizontal middle is right of
    /// `x`, else after the line's last glyph. Above a column's first line,
    /// at that line's start; below its last line, at that line's end.
    /// `None` without glyphs.
    pub fn caret_at(&self, x: f32, y: f32) -> Option<usize> {
        let (x, y) = self.upright_point(x, y);
        let (line, beyond) = self.line_for(x, y)?;
        let mut after = None;
        for (i, b) in self.glyph_chars(line) {
            if beyond == Beyond::Above || (beyond == Beyond::Within && x < b.x + b.width / 2.0) {
                return Some(i);
            }
            after = Some(i + 1);
        }
        after
    }

    /// The character under or nearest (`x`, `y`) on the nearest line.
    fn char_at(&self, x: f32, y: f32) -> Option<usize> {
        let line = self.line_at(x, y)?;
        self.glyph_chars(line)
            .map(|(i, b)| (i, (b.x - x).max(x - (b.x + b.width)).max(0.0)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    /// The word at (`x`, `y`): the run of letters, digits, apostrophes and
    /// hyphens around the character there, or that character alone.
    pub fn word_at(&self, x: f32, y: f32) -> Option<Range<usize>> {
        let (x, y) = self.upright_point(x, y);
        Some(self.word_around(self.char_at(x, y)?))
    }

    /// The word at (`x`, `y`), or else the nearest one on any line, if it is
    /// within `reach`. A punctuation mark counts as a word, but unlike in
    /// [`word_at`](Self::word_at) a space or a soft hyphen doesn't.
    pub fn word_near(&self, x: f32, y: f32, reach: f32) -> Option<Range<usize>> {
        let (x, y) = self.upright_point(x, y);
        let chars: Vec<char> = self.text.chars().collect();
        let glyphs = (0..self.line_starts.len()).flat_map(|line| self.glyph_chars(line));
        let (hit, gap) = glyphs
            .filter(|(i, _)| !chars[*i].is_whitespace() && chars[*i] != '\u{ad}')
            .map(|(i, b)| (i, b.distance(x, y)))
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        (gap <= reach).then(|| self.word_around(hit))
    }

    /// The word that character `hit` is in, or it alone.
    fn word_around(&self, hit: usize) -> Range<usize> {
        let chars: Vec<char> = self.text.chars().collect();
        let in_word = |c: char| c.is_alphanumeric() || matches!(c, '\'' | '’' | '-');
        if !in_word(chars[hit]) {
            return hit..hit + 1;
        }
        let start = (0..hit)
            .rev()
            .take_while(|&i| in_word(chars[i]))
            .last()
            .unwrap_or(hit);
        let end = (hit..chars.len())
            .take_while(|&i| in_word(chars[i]))
            .last()
            .unwrap_or(hit)
            + 1;
        start..end
    }

    /// The characters of each line, without its newline.
    pub fn line_ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        (0..self.line_starts.len()).map(|line| self.line_range(line))
    }

    fn line_range(&self, line: usize) -> Range<usize> {
        let start = self.line_starts[line] as usize;
        // A line that is not the last ends with the newline the next one
        // starts after; the last has no newline of its own.
        let end =
            (self.line_starts.get(line + 1)).map_or(self.sources.len(), |&next| next as usize - 1);
        start..end
    }

    /// The characters of the line nearest (`x`, `y`), without its newline.
    pub fn line_range_at(&self, x: f32, y: f32) -> Option<Range<usize>> {
        let (x, y) = self.upright_point(x, y);
        let line = self.line_at(x, y)?;
        Some(self.line_range(line))
    }

    /// One rectangle per line `range` touches: the union of its glyphs
    /// there, as tall as the whole line.
    pub fn rects(&self, range: Range<usize>) -> Vec<Rect> {
        let start = range.start.min(self.sources.len());
        let end = range.end.min(self.sources.len());
        if start >= end {
            return Vec::new();
        }
        let mut line = self.line_of(start);
        let mut out: Vec<(usize, Rect)> = Vec::new();
        for i in start..end {
            while line + 1 < self.line_starts.len() && i >= self.line_starts[line + 1] as usize {
                line += 1;
            }
            let glyph = self.sources[i];
            if glyph == NO_GLYPH {
                continue;
            }
            let (x, width) = self.spans.xw(glyph as usize);
            let band = self.line_bounds[line].expect("a glyph's line has bounds");
            let b = Rect {
                x,
                y: band.y,
                width,
                height: band.height,
            };
            match out.last_mut() {
                Some((l, r)) if *l == line => *r = union(*r, b),
                _ => out.push((line, b)),
            }
        }
        out.into_iter().map(|(_, r)| self.out(r)).collect()
    }

    /// A zero-width rectangle at `caret`, as tall as its line: at the left
    /// edge of the glyph after it, or the right edge of the glyph before
    /// it (the end of a line). `None` without glyphs.
    pub fn caret_rect(&self, caret: usize) -> Option<Rect> {
        let at = |i: usize, right: bool| {
            let glyph = self.sources[i];
            if glyph == NO_GLYPH {
                return None;
            }
            let (x, width) = self.spans.xw(glyph as usize);
            let line = self.line_of(i);
            let band = self.line_bounds[line].expect("a glyph's line has bounds");
            Some(Rect {
                x: if right { x + width } else { x },
                y: band.y,
                width: 0.0,
                height: band.height,
            })
        };
        if caret < self.sources.len()
            && let Some(r) = at(caret, false)
        {
            return Some(self.out(r));
        }
        let before = (0..caret.min(self.sources.len()))
            .rev()
            .find_map(|i| at(i, true));
        before
            .or_else(|| (caret..self.sources.len()).find_map(|i| at(i, false)))
            .map(|r| self.out(r))
    }

    /// The bounds of the line `char` is on; the last line for the caret at
    /// the end.
    pub fn line_rect_of(&self, char: usize) -> Option<Rect> {
        self.upright_line_rect_of(char).map(|r| self.out(r))
    }

    /// [`PageText::line_rect_of`] in the upright frame.
    pub(crate) fn upright_line_rect_of(&self, char: usize) -> Option<Rect> {
        let line = if char < self.sources.len() {
            self.line_of(char)
        } else {
            self.line_starts.len().checked_sub(1)?
        };
        self.line_bounds.get(line).copied().flatten()
    }
}

pub(crate) fn union(a: Rect, b: Rect) -> Rect {
    let (left, top) = (a.x.min(b.x), a.y.min(b.y));
    let right = (a.x + a.width).max(b.x + b.width);
    let bottom = (a.y + a.height).max(b.y + b.height);
    Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    }
}

const ZERO: Size = Size {
    width: 0.0,
    height: 0.0,
};

/// The turn from upright to the way most of `glyphs` run: each visible
/// glyph votes with the quarter turn nearest its baseline's direction;
/// a tie, or no glyphs, is upright.
fn writing_direction(glyphs: &[Glyph]) -> Rotation {
    let mut votes = [0usize; 4];
    for g in glyphs.iter().filter(|g| !g.invisible) {
        let [start, end, ..] = g.quad.corners;
        let (dx, dy) = (end.x - start.x, end.y - start.y);
        let turn = if dx.abs() >= dy.abs() {
            if dx >= 0.0 { 0 } else { 2 }
        } else if dy > 0.0 {
            1
        } else {
            3
        };
        votes[turn] += 1;
    }
    let best = (0..4)
        .max_by_key(|&i| (votes[i], std::cmp::Reverse(i)))
        .unwrap_or(0);
    Rotation::ALL[best]
}

fn bounds_of(glyph: &Glyph) -> Rect {
    let (min, max) = glyph.quad.bounds();
    Rect {
        x: min.x,
        y: min.y,
        width: max.x - min.x,
        height: max.y - min.y,
    }
}

/// A glyph's baseline: where it starts, its unit direction and its length.
struct Baseline {
    origin: Point,
    dir: (f32, f32),
    advance: f32,
    size: f32,
}

impl Baseline {
    fn of(glyph: &Glyph) -> Baseline {
        let [start, end, ..] = glyph.quad.corners;
        let (dx, dy) = (end.x - start.x, end.y - start.y);
        let advance = dx.hypot(dy);
        let dir = if advance > 0.0 {
            (dx / advance, dy / advance)
        } else {
            (1.0, 0.0)
        };
        Baseline {
            origin: glyph.origin,
            dir,
            advance,
            size: glyph.size,
        }
    }

    /// How far `p` lies along this baseline from its start, and across it.
    fn project(&self, p: Point) -> (f32, f32) {
        let (dx, dy) = (p.x - self.origin.x, p.y - self.origin.y);
        (
            dx * self.dir.0 + dy * self.dir.1,
            dy * self.dir.0 - dx * self.dir.1,
        )
    }

    /// Whether `glyph`'s centre lies over this glyph's span, its ends
    /// included.
    fn covers(&self, glyph: &Glyph) -> bool {
        let (along, across) = self.project(centre(glyph));
        (0.0..=self.advance).contains(&along) && across.abs() <= self.size
    }

    /// Whether `glyph`'s centre lies over this glyph's span past its start.
    /// A mark with no advance on the start is drawn at the pen, as after a
    /// base: at a line start, it isn't this glyph's. Off the quarter turns
    /// rounding puts such a centre a hair either side, so the start has a
    /// margin.
    fn covers_past_start(&self, glyph: &Glyph) -> bool {
        let (along, _) = self.project(centre(glyph));
        along > START_EDGE * self.size.max(1.0) && self.covers(glyph)
    }
}

/// The middle of `glyph`'s quad.
fn centre(glyph: &Glyph) -> Point {
    let c = glyph.quad.corners;
    Point {
        x: c.iter().map(|p| p.x).sum::<f32>() / 4.0,
        y: c.iter().map(|p| p.y).sum::<f32>() / 4.0,
    }
}

/// Each run's letter-spacing in ems: the smallest gap between neighbouring
/// glyphs of the run on one baseline, gaps beside whitespace left out (word
/// spacing lands there). 0 for a run with fewer than two such gaps, one
/// whose letters overlap (plain kerned text), or one whose letters stand
/// further apart than `MAX_TRACKING` (meant as apart). As PDFium does,
/// this comes off a gap before it is judged a space.
fn tracking(glyphs: &[Glyph]) -> HashMap<u32, f32> {
    // Per run: the smallest gap, and how many gaps.
    let mut gaps: HashMap<u32, (f32, usize)> = HashMap::new();
    let letter = |g: &Glyph| !g.text.trim().is_empty() && mark_of(&g.text).is_none();
    for pair in glyphs.windows(2) {
        let [a, b] = pair else { continue };
        if a.run != b.run || !letter(a) || !letter(b) {
            continue;
        }
        let base = Baseline::of(a);
        let em = a.size.max(b.size).max(1.0);
        let (along, across) = base.project(b.origin);
        if across.abs() > NEW_LINE * em || along < -NEW_LINE * em {
            continue;
        }
        let gap = (along - base.advance) / em;
        let entry = gaps.entry(a.run).or_insert((f32::INFINITY, 0));
        *entry = (entry.0.min(gap), entry.1 + 1);
    }
    gaps.into_iter()
        .map(|(run, (min, count))| {
            let tracked = count >= 2 && min > 0.0 && min <= MAX_TRACKING;
            (run, if tracked { min } else { 0.0 })
        })
        .collect()
}

/// Joins glyphs in content-stream order into clusters of text.
fn assemble(glyphs: &[Glyph]) -> Vec<Cluster> {
    let tracking = tracking(glyphs);
    let tracking_of = |index: Option<usize>| {
        index.map_or(0.0, |i| {
            tracking.get(&glyphs[i].run).copied().unwrap_or(0.0)
        })
    };
    let mut clusters: Vec<Cluster> = Vec::new();
    let mut line = 0;
    // The last glyph placed as text, and its cluster.
    let mut prev: Option<(Baseline, usize)> = None;
    // A mark not over the previous glyph, waiting to see the next one: the
    // mark and its glyph's index.
    let mut pending: Option<(char, usize)> = None;
    for (index, glyph) in glyphs.iter().enumerate() {
        if glyph.text.is_empty() {
            continue;
        }
        if let Some(mark) = mark_of(&glyph.text) {
            match &prev {
                Some((base, cluster)) if base.covers(glyph) => {
                    join_mark(&mut clusters[*cluster], mark);
                }
                _ => {
                    unjoined(pending.take(), glyphs, &mut clusters, line);
                    pending = Some((mark, index));
                }
            }
            continue;
        }
        let baseline = Baseline::of(glyph);
        if let Some((p, prev_cluster)) = &prev {
            let em = p.size.max(glyph.size).max(1.0);
            let (along, across) = p.project(glyph.origin);
            let spacing = tracking_of(clusters[*prev_cluster].glyph).min(tracking_of(Some(index)));
            if across.abs() > NEW_LINE * em || along < -NEW_LINE * em {
                // A mark over this glyph starts the new line with it; any
                // other ends the line above.
                if let Some((_, mark_index)) = pending
                    && !baseline.covers_past_start(&glyphs[mark_index])
                {
                    unjoined(pending.take(), glyphs, &mut clusters, line);
                }
                clusters.push(Cluster {
                    text: "\n".into(),
                    glyph: None,
                    line,
                });
                line += 1;
            } else if along - p.advance - spacing * em > SPACE * em
                && !clusters
                    .last()
                    .is_some_and(|c| c.text.ends_with(char::is_whitespace))
                && !glyph.text.starts_with(char::is_whitespace)
            {
                // A mark that won't join this glyph reads with the word
                // before the gap, not after its space.
                if let Some((_, mark_index)) = pending
                    && !baseline.covers(&glyphs[mark_index])
                {
                    unjoined(pending.take(), glyphs, &mut clusters, line);
                }
                clusters.push(Cluster {
                    text: " ".into(),
                    glyph: None,
                    line,
                });
            }
        }
        if let Some((mark, mark_index)) = pending.take() {
            if !baseline.covers(&glyphs[mark_index]) {
                unjoined(Some((mark, mark_index)), glyphs, &mut clusters, line);
            } else {
                pending = Some((mark, mark_index));
            }
        }
        clusters.push(Cluster {
            text: glyph.text.clone(),
            glyph: Some(index),
            line,
        });
        let cluster = clusters.len() - 1;
        if let Some((mark, _)) = pending.take() {
            join_mark(&mut clusters[cluster], mark);
        }
        prev = Some((baseline, cluster));
    }
    unjoined(pending, glyphs, &mut clusters, line);
    clusters
}

/// Places a mark that joined no glyph as the character it was drawn as.
fn unjoined(
    pending: Option<(char, usize)>,
    glyphs: &[Glyph],
    clusters: &mut Vec<Cluster>,
    line: usize,
) {
    if let Some((_, index)) = pending {
        clusters.push(Cluster {
            text: glyphs[index].text.clone(),
            glyph: Some(index),
            line,
        });
    }
}

/// The combining mark `text` is, or is drawn as: spacing diacritics count.
fn mark_of(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let (c, None) = (chars.next()?, chars.next()) else {
        return None;
    };
    if is_combining_mark(c) {
        return Some(c);
    }
    let mark = match c {
        '\u{a8}' => '\u{308}', // ¨
        '\u{b4}' => '\u{301}', // ´
        '`' => '\u{300}',
        '\u{2c6}' | '^' => '\u{302}', // ˆ
        '\u{2dc}' => '\u{303}',       // ˜
        '\u{b8}' => '\u{327}',        // ¸
        '\u{2c7}' => '\u{30c}',       // ˇ
        '\u{2da}' => '\u{30a}',       // ˚
        '\u{af}' => '\u{304}',        // ¯
        '\u{2d8}' => '\u{306}',       // ˘
        '\u{2d9}' => '\u{307}',       // ˙
        '\u{2dd}' => '\u{30b}',       // ˝
        '\u{2db}' => '\u{328}',       // ˛
        _ => return None,
    };
    Some(mark)
}

/// Adds `mark` to `cluster`'s text; a dotless i or j under a mark above
/// becomes the dotted letter, which is what the mark replaces the dot of.
fn join_mark(cluster: &mut Cluster, mark: char) {
    let above = !matches!(mark, '\u{327}' | '\u{328}');
    if above {
        cluster.text = cluster.text.replace('ı', "i").replace('ȷ', "j");
    }
    cluster.text.push(mark);
}

/// The glyphs that are at least partly on a page `width` by `height`
/// points: text drawn wholly outside it, like a printer's slug above the
/// trim, is never shown.
pub fn on_page(mut glyphs: Vec<Glyph>, width: f32, height: f32) -> Vec<Glyph> {
    glyphs.retain(|g| is_on_page(g, width, height));
    glyphs
}

/// Whether `glyph` is at least partly on a page `width` by `height` points.
pub fn is_on_page(glyph: &Glyph, width: f32, height: f32) -> bool {
    let (min, max) = glyph.quad.bounds();
    max.x >= 0.0 && min.x <= width && max.y >= 0.0 && min.y <= height
}

/// Where a point is against its column's lines, top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Beyond {
    Above,
    Within,
    Below,
}

/// The lines with glyphs, in text order, split into columns: a line that
/// doesn't overlap the one before it horizontally starts a new column.
fn columns(lines: &[Option<Rect>]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut before: Option<Rect> = None;
    for (line, rect) in lines.iter().enumerate() {
        let Some(r) = *rect else {
            continue;
        };
        let overlaps = before.is_some_and(|b| r.x <= b.x + b.width && b.x <= r.x + r.width);
        match out.last_mut() {
            Some(column) if overlaps => column.push(line),
            _ => out.push(vec![line]),
        }
        before = Some(r);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{glyph, glyph_along, line, page, turned};
    use noido_engine::{Rotation, Size};

    const ZERO: Size = Size {
        width: 0.0,
        height: 0.0,
    };

    /// What `memory_bytes` should report, from the page's own buffers.
    fn parts(page: &PageText) -> usize {
        std::mem::size_of::<PageText>()
            + page.text.capacity()
            + page.sources.capacity() * std::mem::size_of::<u32>()
            + page.line_starts.capacity() * std::mem::size_of::<u32>()
            + page.line_bounds.capacity() * std::mem::size_of::<Option<Rect>>()
            + page.spans.memory_bytes()
    }

    #[test]
    fn a_character_knows_its_glyph_and_inserted_ones_have_none() {
        let p = PageText::new(page(&["ab", "cd"]));
        assert_eq!(p.text(), "ab\ncd");
        let glyphs: Vec<_> = (0..p.char_count()).map(|c| p.glyph_of(c)).collect();
        assert_eq!(glyphs, [Some(0), Some(1), None, Some(2), Some(3)]);
    }

    /// Points around and on the two lines of `page(&["the cat sat", "on the
    /// mat"])`: left, right, above, below, between, and on glyphs.
    const PROBES: [(f32, f32); 10] = [
        (73.0, 97.0),
        (76.0, 97.0),
        (94.0, 97.0),
        (10.0, 97.0),
        (500.0, 97.0),
        (80.0, 20.0),
        (80.0, 400.0),
        (90.0, 109.0),
        (101.0, 111.0),
        (60.0, 104.0),
    ];

    fn straight_and_turned(r: Rotation) -> (PageText, PageText) {
        let glyphs = page(&["the cat sat", "on the mat"]);
        (
            PageText::new(glyphs.clone()),
            PageText::new(turned(glyphs, r)),
        )
    }

    fn turn(r: Rotation, (x, y): (f32, f32)) -> noido_engine::Point {
        r.point(noido_engine::Point { x, y }, ZERO)
    }

    #[test]
    fn caret_at_follows_every_direction() {
        for r in Rotation::ALL {
            let (straight, turned) = straight_and_turned(r);
            for p in PROBES {
                let q = turn(r, p);
                assert_eq!(
                    turned.caret_at(q.x, q.y),
                    straight.caret_at(p.0, p.1),
                    "{r:?} {p:?}"
                );
            }
        }
    }

    #[test]
    fn word_and_line_at_follow_every_direction() {
        for r in Rotation::ALL {
            let (straight, turned) = straight_and_turned(r);
            for p in PROBES {
                let q = turn(r, p);
                assert_eq!(
                    turned.word_at(q.x, q.y),
                    straight.word_at(p.0, p.1),
                    "{r:?} {p:?}"
                );
                assert_eq!(
                    turned.line_range_at(q.x, q.y),
                    straight.line_range_at(p.0, p.1),
                    "{r:?} {p:?}"
                );
            }
        }
    }

    #[test]
    fn rects_follow_every_direction() {
        for r in Rotation::ALL {
            let (straight, turned) = straight_and_turned(r);
            for range in [4..7, 8..15, 0..22] {
                let want: Vec<Rect> = straight
                    .rects(range.clone())
                    .into_iter()
                    .map(|x| r.rect(x, ZERO))
                    .collect();
                assert_eq!(turned.rects(range.clone()), want, "{r:?} {range:?}");
            }
        }
    }

    #[test]
    fn caret_crosses_the_line_in_every_direction() {
        for r in Rotation::ALL {
            let (straight, turned) = straight_and_turned(r);
            for caret in [0, 4, 11, 12, 22] {
                assert_eq!(
                    turned.caret_rect(caret),
                    straight.caret_rect(caret).map(|x| r.rect(x, ZERO)),
                    "{r:?} {caret}"
                );
            }
        }
    }

    #[test]
    fn glyph_and_line_bounds_stay_in_the_page_frame() {
        for r in Rotation::ALL {
            let (straight, turned) = straight_and_turned(r);
            assert_eq!(
                turned.glyph_bounds(4),
                straight.glyph_bounds(4).map(|x| r.rect(x, ZERO))
            );
            assert_eq!(
                turned.line_rect_of(4),
                straight.line_rect_of(4).map(|x| r.rect(x, ZERO))
            );
        }
    }

    fn text(glyphs: Vec<noido_engine::Glyph>) -> String {
        PageText::new(glyphs).text().to_owned()
    }

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn line_near_takes_first_line_below_anchor() {
        // Line tops at 92, 106, 120; the anchor is 2 pt above the second.
        let page = PageText::new(page(&["one", "two", "three"]));
        assert_eq!(
            page.line_near(Some(72.0), Some(104.0)),
            Some(rect(72.0, 106.0, 15.0, 10.0))
        );
    }

    #[test]
    fn line_near_ignores_lines_left_of_x() {
        let mut glyphs = line("left", 72.0, 120.0, 10.0);
        glyphs.extend(line("right", 300.0, 130.0, 10.0));
        let page = PageText::new(glyphs);
        assert_eq!(
            page.line_near(Some(300.0), Some(110.0)),
            Some(rect(300.0, 122.0, 25.0, 10.0))
        );
    }

    #[test]
    fn line_near_without_y_is_top_line() {
        let mut glyphs = line("low", 72.0, 200.0, 10.0);
        glyphs.extend(line("high", 72.0, 100.0, 10.0));
        let page = PageText::new(glyphs);
        assert_eq!(
            page.line_near(None, None),
            Some(rect(72.0, 92.0, 20.0, 10.0))
        );
    }

    #[test]
    fn line_near_below_all_text_is_none() {
        let page = PageText::new(page(&["a"]));
        assert_eq!(page.line_near(None, Some(500.0)), None);
        assert_eq!(PageText::new(Vec::new()).line_near(None, None), None);
    }

    #[test]
    fn bar_across_covers_all_lines() {
        let page = PageText::new(page(&["ab", "abcd"]));
        assert_eq!(
            page.bar_across(None, Some(300.0), 2.0),
            Some(rect(72.0, 299.0, 20.0, 2.0))
        );
        assert_eq!(page.bar_across(Some(72.0), None, 2.0), None);
    }

    #[test]
    fn empty_page_has_no_bar() {
        assert_eq!(
            PageText::new(Vec::new()).bar_across(None, Some(1.0), 2.0),
            None
        );
    }

    #[test]
    fn one_line_text() {
        assert_eq!(text(line("Hello", 72.0, 100.0, 10.0)), "Hello");
    }

    #[test]
    fn gap_becomes_space() {
        // "ab" ends at 82; "cd" starts 2 pt (0.2 em) later.
        let mut glyphs = line("ab", 72.0, 100.0, 10.0);
        glyphs.extend(line("cd", 84.0, 100.0, 10.0));
        assert_eq!(text(glyphs), "ab cd");
    }

    #[test]
    fn tight_gap_is_no_space() {
        let mut glyphs = line("ab", 72.0, 100.0, 10.0);
        glyphs.extend(line("cd", 82.5, 100.0, 10.0));
        assert_eq!(text(glyphs), "abcd");
    }

    #[test]
    fn space_glyph_not_doubled() {
        // A space glyph, then a gap anyway.
        let mut glyphs = line("ab ", 72.0, 100.0, 10.0);
        glyphs.extend(line("cd", 90.0, 100.0, 10.0));
        assert_eq!(text(glyphs), "ab cd");
    }

    /// Glyphs of run `run` at 10.5 pt from `x` along y = 100, one per
    /// piece: its text, its advance in ems, and the gap before it in ems.
    /// Gives the glyphs and where the last one ends.
    fn spaced(run: u32, x: f32, pieces: &[(&str, f32, f32)]) -> (Vec<Glyph>, f32) {
        const SIZE: f32 = 10.5;
        let mut x = x;
        let glyphs = pieces
            .iter()
            .map(|&(text, advance, gap)| {
                x += gap * SIZE;
                let glyph = Glyph {
                    run,
                    ..glyph_along(text, x, 100.0, SIZE, advance, (1.0, 0.0))
                };
                x += advance * SIZE;
                glyph
            })
            .collect();
        (glyphs, x)
    }

    #[test]
    fn letter_spaced_heading_reads_as_words() {
        // 0.036 Tc 0.014 Tw, in a font whose space is 0.233 em:
        // [(E)-69.6 (AG)-17.6 (L)-48.1 (E)-14 ( E)-51 (Y)-73.4 (E)]TJ.
        // E→A is 0.106 em, Y→E 0.109: tracking and kerning together.
        let (glyphs, _) = spaced(
            0,
            72.0,
            &[
                ("E", 0.641, 0.0),
                ("A", 0.625, 0.1056),
                ("G", 0.735, 0.036),
                ("L", 0.633, 0.0536),
                ("E", 0.641, 0.0841),
                (" ", 0.233, 0.05),
                ("E", 0.641, 0.05),
                ("Y", 0.633, 0.087),
                ("E", 0.641, 0.1094),
            ],
        );
        assert_eq!(text(glyphs), "EAGLE EYE");
    }

    #[test]
    fn letter_spaced_word_without_a_space_glyph_stays_whole() {
        // 0.068 Tc: [(EL)-16.1 (EM)-8.3 (EN)-20.5 (T)16.6 (A)-44.3 (R)18 (Y)]TJ.
        let (glyphs, _) = spaced(
            0,
            72.0,
            &[
                ("E", 0.641, 0.0),
                ("L", 0.633, 0.068),
                ("E", 0.641, 0.0841),
                ("M", 0.9, 0.068),
                ("E", 0.641, 0.0763),
                ("N", 0.8, 0.068),
                ("T", 0.6, 0.0885),
                ("A", 0.625, 0.0514),
                ("R", 0.7, 0.1123),
                ("Y", 0.633, 0.05),
            ],
        );
        assert_eq!(text(glyphs), "ELEMENTARY");
    }

    #[test]
    fn gaps_beside_a_space_glyph_are_not_the_tracking() {
        // Word spacing pulls the word after the space glyph in to touch
        // it; the letters are 0.08 em apart, and c→d 0.17 em is no space.
        let (glyphs, _) = spaced(
            0,
            72.0,
            &[
                ("a", 0.5, 0.0),
                ("b", 0.5, 0.08),
                (" ", 0.25, 0.08),
                ("c", 0.5, 0.0),
                ("d", 0.5, 0.17),
            ],
        );
        assert_eq!(text(glyphs), "ab cd");
    }

    #[test]
    fn letters_set_far_apart_keep_their_spaces() {
        // 0.3 em between every letter is more than tracking.
        let (glyphs, _) = spaced(
            0,
            72.0,
            &[("a", 0.5, 0.0), ("b", 0.5, 0.3), ("c", 0.5, 0.3)],
        );
        assert_eq!(text(glyphs), "a b c");
    }

    #[test]
    fn a_kern_that_pulls_letters_in_means_no_tracking() {
        // a→b overlaps: plain kerned text. Its gaps are taken as they
        // are, so b→c 0.09 em stays no space.
        let (glyphs, _) = spaced(
            0,
            72.0,
            &[("a", 0.5, 0.0), ("b", 0.5, -0.02), ("c", 0.5, 0.09)],
        );
        assert_eq!(text(glyphs), "abc");
    }

    #[test]
    fn a_run_with_one_gap_has_no_tracking() {
        let (glyphs, _) = spaced(0, 72.0, &[("a", 0.5, 0.0), ("b", 0.5, 0.12)]);
        assert_eq!(text(glyphs), "a b");
    }

    #[test]
    fn between_runs_the_smaller_tracking_is_taken_off() {
        let tracked = |run, x| {
            spaced(
                run,
                x,
                &[("a", 0.5, 0.0), ("b", 0.5, 0.05), ("c", 0.5, 0.05)],
            )
        };
        // Tracked, then tracked: 0.12 em less 0.05 is no space.
        let (mut glyphs, end) = tracked(0, 72.0);
        glyphs.extend(tracked(1, end + 0.12 * 10.5).0);
        assert_eq!(text(glyphs), "abcabc");
        // Tracked, then not: the full 0.12 em is a space.
        let (mut glyphs, end) = tracked(0, 72.0);
        glyphs.extend(spaced(1, end + 0.12 * 10.5, &[("d", 0.5, 0.0), ("e", 0.5, 0.0)]).0);
        assert_eq!(text(glyphs), "abc de");
    }

    #[test]
    fn drop_starts_new_line() {
        assert_eq!(text(page(&["ab", "cd"])), "ab\ncd");
    }

    #[test]
    fn move_left_starts_new_line() {
        // Second column's first line: up and to the right of the first
        // column's last line.
        let mut glyphs = line("ab", 72.0, 300.0, 10.0);
        glyphs.extend(line("cd", 300.0, 100.0, 10.0));
        // Back left, one line down: the column's next line.
        glyphs.extend(line("ef", 300.0, 114.0, 10.0));
        assert_eq!(text(glyphs), "ab\ncd\nef");
        // Back left on the same baseline.
        let mut glyphs = line("ab", 200.0, 100.0, 10.0);
        glyphs.extend(line("cd", 72.0, 100.0, 10.0));
        assert_eq!(text(glyphs), "ab\ncd");
    }

    #[test]
    fn vertical_line_is_one_line() {
        let glyphs = "Hello"
            .chars()
            .enumerate()
            .map(|(i, c)| {
                glyph_along(
                    &c.to_string(),
                    300.0,
                    72.0 + i as f32 * 5.0,
                    10.0,
                    0.5,
                    (0.0, 1.0),
                )
            })
            .collect();
        assert_eq!(text(glyphs), "Hello");
    }

    #[test]
    fn empty_glyph_text_is_skipped() {
        let mut glyphs = line("ab", 72.0, 100.0, 10.0);
        glyphs.insert(1, glyph("", 77.0, 100.0, 10.0));
        let page = PageText::new(glyphs);
        assert_eq!(page.text(), "ab");
        assert_eq!(page.char_count(), 2);
    }

    #[test]
    fn multi_char_glyph_maps_each_char() {
        let fi = glyph("fi", 72.0, 100.0, 10.0);
        let (min, max) = fi.quad.bounds();
        let page = PageText::new(vec![fi]);
        assert_eq!(page.text(), "fi");
        let bounds = Rect {
            x: min.x,
            y: min.y,
            width: max.x - min.x,
            height: max.y - min.y,
        };
        assert_eq!(page.glyph_bounds(0), Some(bounds));
        assert_eq!(page.glyph_bounds(1), Some(bounds));
    }

    #[test]
    fn separate_diaeresis_joins_base() {
        let mut glyphs = line("na", 72.0, 100.0, 10.0);
        glyphs.push(glyph("ı", 82.0, 100.0, 10.0));
        // The mark is narrower and centred over the ı.
        glyphs.push(glyph_along("¨", 83.0, 100.0, 10.0, 0.3, (1.0, 0.0)));
        glyphs.extend(line("ve", 87.0, 100.0, 10.0));
        let page = PageText::new(glyphs);
        assert_eq!(page.text(), "naïve");
        assert_eq!(
            page.glyph_bounds(2),
            page.glyph_bounds(1).map(|r| Rect { x: r.x + 5.0, ..r })
        );
    }

    #[test]
    fn diaeresis_before_base_joins_base() {
        let mut glyphs = line("na", 72.0, 100.0, 10.0);
        glyphs.push(glyph_along("¨", 83.0, 100.0, 10.0, 0.3, (1.0, 0.0)));
        glyphs.push(glyph("ı", 82.0, 100.0, 10.0));
        glyphs.extend(line("ve", 87.0, 100.0, 10.0));
        assert_eq!(text(glyphs), "naïve");
    }

    #[test]
    fn lone_diaeresis_stays() {
        let mut glyphs = line("a ", 72.0, 100.0, 10.0);
        glyphs.push(glyph("¨", 90.0, 100.0, 10.0));
        assert_eq!(text(glyphs), "a ¨");
    }

    #[test]
    fn an_unjoined_mark_stays_before_an_inserted_space() {
        // The mark is past the a and well short of the b: it joins
        // neither, and reads with the a, before the gap's space.
        let mut glyphs = line("a", 72.0, 100.0, 10.0);
        glyphs.push(glyph("¨", 77.0, 100.0, 10.0));
        glyphs.push(glyph("b", 90.0, 100.0, 10.0));
        let page = PageText::new(glyphs);
        assert_eq!(page.text(), "a¨ b");
        let sources: Vec<_> = (0..4).map(|c| page.glyph_of(c)).collect();
        assert_eq!(sources, vec![Some(0), Some(1), None, Some(2)]);
    }

    #[test]
    fn a_mark_over_the_glyph_after_a_gap_joins_it() {
        // Drawn before its base, past the gap: the mark joins the b, after
        // the space.
        let mut glyphs = line("a", 72.0, 100.0, 10.0);
        glyphs.push(glyph_along("¨", 91.0, 100.0, 10.0, 0.3, (1.0, 0.0)));
        glyphs.push(glyph("b", 90.0, 100.0, 10.0));
        let page = PageText::new(glyphs);
        assert_eq!(page.text(), "a b\u{308}");
        let sources: Vec<_> = (0..4).map(|c| page.glyph_of(c)).collect();
        assert_eq!(sources, vec![Some(0), None, Some(2), Some(2)]);
    }

    #[test]
    fn a_mark_starting_a_line_joins_the_glyph_under_it() {
        // TeX's \"O draws the ¨ first: it sits over the O that starts the
        // next line, not over the y ending this one.
        let mut glyphs = line("xy", 72.0, 100.0, 10.0);
        glyphs.push(glyph_along("¨", 73.0, 114.0, 10.0, 0.3, (1.0, 0.0)));
        glyphs.push(glyph("O", 72.0, 114.0, 10.0));
        let page = PageText::new(glyphs);
        assert_eq!(page.text(), "xy\nÖ");
        let sources: Vec<_> = (0..4).map(|c| page.glyph_of(c)).collect();
        assert_eq!(sources, vec![Some(0), Some(1), None, Some(3)]);
        let lines: Vec<_> = (0..4).map(|c| page.line_of(c)).collect();
        assert_eq!(lines, vec![0, 0, 0, 1]);
    }

    #[test]
    fn a_mark_starting_a_line_over_nothing_ends_the_line_above() {
        // The ¨ is well short of the O after it: it joins nothing, and
        // stays with the line above, as before.
        let mut glyphs = line("xy", 72.0, 100.0, 10.0);
        glyphs.push(glyph("¨", 72.0, 114.0, 10.0));
        glyphs.push(glyph("O", 90.0, 114.0, 10.0));
        let page = PageText::new(glyphs);
        assert_eq!(page.text(), "xy¨\nO");
        let sources: Vec<_> = (0..5).map(|c| page.glyph_of(c)).collect();
        assert_eq!(sources, vec![Some(0), Some(1), Some(2), None, Some(3)]);
        let lines: Vec<_> = (0..5).map(|c| page.line_of(c)).collect();
        assert_eq!(lines, vec![0, 0, 0, 0, 1]);
    }

    #[test]
    fn a_mark_with_no_advance_at_a_line_start_ends_the_line_above() {
        // Drawn at the pen with no advance, the mark sits on the O's start
        // edge: that is where it would go after a base, so it doesn't
        // join the O.
        let mut glyphs = line("xy", 72.0, 100.0, 10.0);
        glyphs.push(glyph_along("¨", 72.0, 114.0, 10.0, 0.0, (1.0, 0.0)));
        glyphs.push(glyph("O", 72.0, 114.0, 10.0));
        let page = PageText::new(glyphs);
        assert_eq!(page.text(), "xy¨\nO");
        let sources: Vec<_> = (0..5).map(|c| page.glyph_of(c)).collect();
        assert_eq!(sources, vec![Some(0), Some(1), Some(2), None, Some(3)]);
    }

    #[test]
    fn a_mark_with_no_advance_at_its_base_start_joins_it() {
        // Drawn after the e at the e's own start: it joins the e.
        let mut glyphs = line("xe", 72.0, 100.0, 10.0);
        glyphs.push(glyph_along("´", 77.0, 100.0, 10.0, 0.0, (1.0, 0.0)));
        glyphs.push(glyph("t", 82.0, 100.0, 10.0));
        assert_eq!(text(glyphs), "xét");
    }

    #[test]
    fn a_mark_with_no_advance_before_its_base_after_a_gap_joins_it() {
        // Drawn before the e, at its start, past a word gap: it joins
        // the e, after the space.
        let mut glyphs = line("xy", 72.0, 100.0, 10.0);
        glyphs.push(glyph_along("´", 95.0, 100.0, 10.0, 0.0, (1.0, 0.0)));
        glyphs.push(glyph("e", 95.0, 100.0, 10.0));
        assert_eq!(text(glyphs), "xy é");
    }

    #[test]
    fn a_mark_with_no_advance_at_a_line_start_ends_the_line_above_at_any_angle() {
        // Turned off the quarter turns, rounding puts the mark a hair
        // either side of the O's start; it still doesn't join the O.
        for step in 0..360 {
            let angle = (step as f32).to_radians();
            let dir = (angle.cos(), angle.sin());
            let up = (dir.1, -dir.0);
            let at = |along: f32, down: f32| {
                (
                    200.0 + dir.0 * along - up.0 * down,
                    200.0 + dir.1 * along - up.1 * down,
                )
            };
            let mut glyphs = Vec::new();
            for (i, c) in ["x", "y"].into_iter().enumerate() {
                let (x, y) = at(i as f32 * 5.0, 0.0);
                glyphs.push(glyph_along(c, x, y, 10.0, 0.5, dir));
            }
            let (x, y) = at(0.0, 14.0);
            glyphs.push(glyph_along("¨", x, y, 10.0, 0.0, dir));
            glyphs.push(glyph_along("O", x, y, 10.0, 0.5, dir));
            assert_eq!(text(glyphs), "xy¨\nO", "at {step}°");
        }
    }

    #[test]
    fn inserted_space_has_no_glyph() {
        let mut glyphs = line("ab", 72.0, 100.0, 10.0);
        glyphs.extend(line("cd", 90.0, 100.0, 10.0));
        let page = PageText::new(glyphs);
        assert_eq!(page.text(), "ab cd");
        assert!(page.glyph_bounds(1).is_some());
        assert_eq!(page.glyph_bounds(2), None);
        assert_eq!(page.line_of(2), 0, "the inserted space is on line 0");
        assert_eq!(page.glyph_of(2), None);
        // The gap is skipped, not a break: one rect across the whole word.
        assert_eq!(page.rects(0..5), vec![rect(72.0, 92.0, 28.0, 10.0)]);
    }

    #[test]
    fn a_page_of_prose_costs_under_forty_kilobytes() {
        let lines: Vec<String> = (0..44)
            .map(|_| "the quick brown fox jumps over the lazy dog. ".to_owned())
            .collect();
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let page = PageText::new(page(&refs));
        let query = crate::Query::new("fox").unwrap();
        assert_eq!(page.find(&query).len(), 44);
        assert!(
            page.memory_bytes() < 40_000,
            "{} bytes for {} characters",
            page.memory_bytes(),
            page.char_count()
        );
    }

    #[test]
    fn a_glyphs_bounds_is_its_lines_band() {
        // A 10 pt glyph and a 20 pt one on one baseline: the line's band is
        // the taller glyph's extent, 84..104.
        let small = glyph_along("a", 72.0, 100.0, 10.0, 0.5, (1.0, 0.0));
        let large = glyph_along("b", 77.0, 100.0, 20.0, 0.5, (1.0, 0.0));
        let page = PageText::new(vec![small, large]);
        assert_eq!(page.glyph_bounds(0), Some(rect(72.0, 84.0, 5.0, 20.0)));
        assert_eq!(page.glyph_bounds(1), Some(rect(77.0, 84.0, 10.0, 20.0)));
    }

    #[test]
    fn a_page_costs_what_it_holds() {
        let page = PageText::new(page(&["the cat sat", "on the mat"]));
        assert_eq!(page.memory_bytes(), parts(&page));
        assert!(matches!(page.spans, Spans::Compact(_)));
        // 21 glyphs at four bytes each, whatever the bookkeeping costs.
        assert_eq!(
            page.spans.memory_bytes(),
            21 * std::mem::size_of::<[i16; 2]>()
        );

        // Searching folds the page and lets the fold go: the page costs the
        // same from then on. The guarantee is structural — there is no field
        // to keep a form — so this is not a leak detector.
        let before = page.memory_bytes();
        let query = crate::Query::new("cat").unwrap();
        assert_eq!(page.find(&query).len(), 1);
        assert_eq!(page.memory_bytes(), before);
    }

    #[test]
    fn finding_twice_keeps_nothing() {
        let page = PageText::new(page(&["the cat sat", "on the mat"]));
        let query = crate::Query::new("the").unwrap();
        let before = page.memory_bytes();
        let first = page.find(&query);
        let second = page.find(&query);
        assert_eq!(first, second);
        assert_eq!(first.len(), 2);
        assert_eq!(page.memory_bytes(), before);
    }

    #[test]
    fn a_page_whose_spans_do_not_fit_keeps_exact_points() {
        let page = PageText::new(vec![glyph("a", 5000.0, 100.0, 10.0)]);
        assert!(matches!(page.spans, Spans::Wide(_)));
        assert_eq!(page.glyph_bounds(0), Some(rect(5000.0, 92.0, 5.0, 10.0)));
        assert_eq!(page.memory_bytes(), parts(&page));
        assert_eq!(page.spans.memory_bytes(), std::mem::size_of::<[f32; 2]>());
    }

    #[test]
    fn a_span_wider_than_i16_is_not_clamped() {
        // 3000 pt wide, straddling the origin: its right edge fits, its
        // width does not.
        let wide = glyph_along("a", -1500.0, 100.0, 10.0, 300.0, (1.0, 0.0));
        let page = PageText::new(vec![wide]);
        assert!(matches!(page.spans, Spans::Wide(_)));
        assert_eq!(
            page.glyph_bounds(0),
            Some(rect(-1500.0, 92.0, 3000.0, 10.0))
        );
    }

    #[test]
    fn the_least_compact_span_is_still_compact() {
        let page = PageText::new(vec![glyph("a", -2048.0, 100.0, 10.0)]);
        assert!(matches!(page.spans, Spans::Compact(_)));
        assert_eq!(page.glyph_bounds(0), Some(rect(-2048.0, 92.0, 5.0, 10.0)));
    }

    #[test]
    fn compact_spans_round_to_a_sixteenth_of_a_point() {
        let page = PageText::new(vec![glyph("a", 72.03, 100.0, 10.0)]);
        let r = page.glyph_bounds(0).unwrap();
        assert!((r.x - 72.03).abs() <= 1.0 / 32.0, "{r:?}");
        // The right edge moves by x's and width's roundings together.
        assert!((r.x + r.width - 77.03).abs() <= 1.0 / 16.0, "{r:?}");
    }

    #[test]
    fn lines_are_numbered() {
        let page = PageText::new(page(&["ab", "cd"]));
        let lines: Vec<usize> = (0..page.char_count()).map(|c| page.line_of(c)).collect();
        // The newline belongs to the line it ends.
        assert_eq!(lines, [0, 0, 0, 1, 1]);
    }

    #[test]
    fn line_range_excludes_the_newline() {
        let page = PageText::new(page(&["ab", "cd"]));
        assert_eq!(page.line_range_at(75.0, 97.0), Some(0..2));
        assert_eq!(page.line_range_at(75.0, 111.0), Some(3..5));
    }

    #[test]
    fn empty_page() {
        let page = PageText::new(Vec::new());
        assert_eq!(page.text(), "");
        assert_eq!(page.char_count(), 0);
    }

    /// "the cat sat" / "on the mat": glyphs 5 pt wide from x 72, lines
    /// 92..102 and 106..116 high.
    fn cat_page() -> PageText {
        PageText::new(page(&["the cat sat", "on the mat"]))
    }

    #[test]
    fn caret_at_glyph_halves() {
        let page = cat_page();
        assert_eq!(page.caret_at(73.0, 97.0), Some(0));
        assert_eq!(page.caret_at(76.0, 97.0), Some(1));
    }

    #[test]
    fn caret_at_left_and_right_of_line() {
        let page = cat_page();
        assert_eq!(page.caret_at(10.0, 97.0), Some(0));
        assert_eq!(page.caret_at(500.0, 97.0), Some(11));
    }

    #[test]
    fn caret_at_above_and_below() {
        let page = cat_page();
        assert_eq!(page.caret_at(73.0, 0.0), Some(0));
        assert_eq!(page.caret_at(500.0, 700.0), Some(page.char_count()));
    }

    #[test]
    fn on_page_drops_glyphs_wholly_outside() {
        let mut glyphs = line("in", 72.0, 100.0, 10.0);
        glyphs.extend(line("above", 72.0, -30.0, 10.0));
        glyphs.extend(line("left", -100.0, 300.0, 10.0));
        glyphs.extend(line("edge", 72.0, 4.0, 10.0));
        let kept: String = on_page(glyphs, 612.0, 792.0)
            .into_iter()
            .map(|g| g.text)
            .collect();
        assert_eq!(kept, "inedge");
    }

    #[test]
    fn a_glyph_that_reaches_the_edge_is_on_the_page() {
        let on = |x, y| is_on_page(&line("a", x, y, 10.0)[0], 612.0, 792.0);
        assert!(on(72.0, 100.0));
        assert!(on(72.0, 4.0), "partly above it");
        assert!(!on(72.0, -30.0));
        assert!(!on(-100.0, 300.0));
        assert!(!on(700.0, 300.0));
        assert!(!on(72.0, 900.0));
        let boxed = |x0: f32, x1: f32, y0: f32, y1: f32| {
            let corners = [(x0, y1), (x1, y1), (x1, y0), (x0, y0)].map(|(x, y)| Point { x, y });
            let glyph = Glyph {
                quad: noido_engine::Quad { corners },
                ..line("a", 0.0, 0.0, 10.0).remove(0)
            };
            is_on_page(&glyph, 612.0, 792.0)
        };
        assert!(boxed(-5.0, 0.0, 10.0, 20.0), "ends at the left edge");
        assert!(boxed(612.0, 617.0, 10.0, 20.0), "starts at the right edge");
        assert!(boxed(10.0, 15.0, -10.0, 0.0), "ends at the top");
        assert!(boxed(10.0, 15.0, 792.0, 802.0), "starts at the foot");
    }

    /// A paragraph with a short last line.
    fn ragged_page() -> PageText {
        PageText::new(page(&["a long first line here", "short"]))
    }

    #[test]
    fn caret_below_last_line_goes_to_its_end() {
        let page = ragged_page();
        assert_eq!(page.caret_at(80.0, 125.0), Some(page.char_count()));
    }

    #[test]
    fn caret_below_short_last_line_does_not_go_up_a_line() {
        let page = ragged_page();
        assert_eq!(page.caret_at(150.0, 125.0), Some(page.char_count()));
    }

    #[test]
    fn caret_above_first_line_goes_to_its_start() {
        let page = ragged_page();
        assert_eq!(page.caret_at(150.0, 50.0), Some(0));
    }

    /// Two columns, the right one a line longer.
    fn columns_page() -> PageText {
        let mut glyphs = Vec::new();
        for (i, text) in ["left one", "left two"].iter().enumerate() {
            glyphs.extend(line(text, 72.0, 100.0 + i as f32 * 14.0, 10.0));
        }
        for (i, text) in ["right one", "right two", "right three"].iter().enumerate() {
            glyphs.extend(line(text, 300.0, 100.0 + i as f32 * 14.0, 10.0));
        }
        PageText::new(glyphs)
    }

    #[test]
    fn caret_below_a_column_goes_to_its_last_line_end() {
        let page = columns_page();
        let end = page.text().find("left two").unwrap() + "left two".len();
        assert_eq!(page.caret_at(80.0, 135.0), Some(end));
        assert_eq!(page.caret_at(310.0, 160.0), Some(page.char_count()));
    }

    #[test]
    fn caret_in_a_right_column_under_a_full_width_title_stays_there() {
        let mut glyphs = line(&"a title running right across".repeat(2), 72.0, 100.0, 10.0);
        for (i, text) in ["left one", "left two"].iter().enumerate() {
            glyphs.extend(line(text, 72.0, 114.0 + i as f32 * 14.0, 10.0));
        }
        for (i, text) in ["right one", "right two"].iter().enumerate() {
            glyphs.extend(line(text, 300.0, 114.0 + i as f32 * 14.0, 10.0));
        }
        let page = PageText::new(glyphs);
        let two = page.text().find("right two").unwrap();
        assert_eq!(page.caret_at(312.0, 125.0), Some(two + 2));
        assert_eq!(page.caret_at(312.0, 150.0), Some(page.char_count()));
    }

    #[test]
    fn caret_beside_a_column_stays_in_it() {
        let page = columns_page();
        let start = page.text().find("right two").unwrap();
        assert_eq!(page.caret_at(290.0, 111.0), Some(start));
    }

    #[test]
    fn caret_at_between_lines_takes_nearest() {
        let page = cat_page();
        assert_eq!(page.caret_at(73.0, 103.0), Some(0));
        assert_eq!(page.caret_at(73.0, 105.5), Some(12));
    }

    #[test]
    fn caret_at_two_columns() {
        let mut glyphs = line("left col", 72.0, 100.0, 10.0);
        glyphs.extend(line("right col", 300.0, 100.0, 10.0));
        let page = PageText::new(glyphs);
        let caret = page.caret_at(311.0, 97.0).unwrap();
        let right = page.text().find("right").unwrap();
        assert_eq!(caret, right + 2);
    }

    #[test]
    fn caret_at_without_text() {
        assert_eq!(PageText::new(Vec::new()).caret_at(0.0, 0.0), None);
    }

    #[test]
    fn word_and_line_at() {
        let page = cat_page();
        assert_eq!(page.word_at(93.0, 97.0), Some(4..7));
        assert_eq!(page.line_range_at(78.0, 111.0), Some(12..22));
        assert_eq!(PageText::new(Vec::new()).word_at(0.0, 0.0), None);
    }

    /// The line over it is nearer by height, but ends far to the left.
    #[test]
    fn the_nearest_word_can_be_under_a_short_line() {
        let lines = [
            "long words in line one",
            "end",
            "another long line of words",
        ];
        let page = PageText::new(crate::testing::page(&lines));
        let word = |y| {
            let range = page.word_near(190.0, y, 20.0)?;
            let chars = page.text().chars();
            Some(
                chars
                    .skip(range.start)
                    .take(range.len())
                    .collect::<String>(),
            )
        };
        for y in 110..125 {
            assert_eq!(word(y as f32).as_deref(), Some("words"), "{y}");
        }
    }

    #[test]
    fn the_nearest_word_is_never_a_soft_hyphen() {
        let page = PageText::new(crate::testing::page(&["exam\u{ad}", "ple"]));
        // The hyphen goes from 92 to 97.
        assert_eq!(page.word_near(95.0, 97.0, 10.0), Some(0..4));
        assert_eq!(page.word_near(95.0, 97.0, 1.0), None);
    }

    #[test]
    fn line_ranges_leave_out_the_newlines() {
        let ranges: Vec<_> = cat_page().line_ranges().collect();
        assert_eq!(ranges, [0..11, 12..22]);
        assert_eq!(PageText::new(Vec::new()).line_ranges().count(), 0);
    }

    #[test]
    fn rects_per_line() {
        let page = cat_page();
        let rects = page.rects(4..15);
        assert_eq!(
            rects,
            vec![rect(92.0, 92.0, 35.0, 10.0), rect(72.0, 106.0, 15.0, 10.0)]
        );
    }

    #[test]
    fn caret_rect_at_ends() {
        let page = cat_page();
        assert_eq!(page.caret_rect(0), Some(rect(72.0, 92.0, 0.0, 10.0)));
        assert_eq!(page.caret_rect(11), Some(rect(127.0, 92.0, 0.0, 10.0)));
        assert_eq!(
            page.caret_rect(page.char_count()),
            Some(rect(122.0, 106.0, 0.0, 10.0))
        );
        let empty = PageText::new(Vec::new());
        assert_eq!(empty.caret_rect(0), None);
        assert!(empty.rects(0..0).is_empty());
    }

    #[test]
    fn line_rect_of_char() {
        let page = cat_page();
        assert_eq!(page.line_rect_of(13), Some(rect(72.0, 106.0, 50.0, 10.0)));
        assert_eq!(page.line_rect_of(11), Some(rect(72.0, 92.0, 55.0, 10.0)));
    }
}
