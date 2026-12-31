//! The block tree as a flat run of paragraphs, in source order. Blocks
//! Y3b will set properly (lists, tables, quotes, notes) get simple
//! stand-ins here.

use std::collections::HashMap;

use std::ops::Range;

use noido_blocks::{
    Align, Block, BlockKind, Cell, First, Look, Segment, Side, Style, Styled, Text, Tree,
};

use crate::images::{ImageId, fit};
use crate::lines::{BULLET, Shaper, readable_alt};

/// How a paragraph is set.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Role {
    Body {
        indent: bool,
    },
    Heading(u8),
    Code,
    /// Marked as a caption by the reader; set as a body paragraph, never
    /// indented. Kept with the figure or table next to it, if there is
    /// one. `next`: it is that of the table or figure after it, by the
    /// `<table>` or `<figure>` they are in.
    Caption {
        next: bool,
    },
    /// A table cell, set ragged and hyphenated at the table's `size`;
    /// a header cell in italic.
    Cell {
        header: bool,
        size: f32,
    },
    /// A table: its cells' texts joined in the paragraph's text.
    Table(Box<TableSpec>),
    /// The page's number at the foot of the page; set in the bottom
    /// margin, never paginated.
    Folio,
    /// An image on a line of its own, `width` by `height` points; the
    /// text is its object character. `heading`: it is a heading's only
    /// content, and keeps the heading's rules.
    Figure {
        image: ImageId,
        width: f32,
        height: f32,
        heading: Option<u8>,
    },
}

/// A table's shape: its cells as ranges of its paragraph's text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TableSpec {
    /// Per column, padded with `Align::None`.
    pub align: Vec<Align>,
    pub columns: usize,
    /// `rows[0]` is the header.
    pub head: bool,
    /// Each cell's drawn range in the paragraph's text, header first,
    /// row by row; a short row padded with empty ranges.
    pub rows: Vec<Vec<Range<usize>>>,
}

/// One paragraph to set.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Para {
    pub role: Role,
    /// The block's own text, source map intact.
    pub text: Text,
    /// Drawn before the text, with no source: a note's "1 ".
    pub prefix: Option<String>,
    /// A list item's "•" or "3.", hung before its first line, each with
    /// the inset its right edge is set against: more than one when an
    /// item opens with a list of its own. The number of a note that opens
    /// with a figure or a table too.
    pub markers: Vec<(String, f32)>,
    /// Points from the left of the measure: a quote's, a list item's, or a
    /// figure's or table's beside its note's number.
    pub inset: f32,
    /// Points from the right of the measure: a quote's.
    pub inset_right: f32,
    /// A level-1 heading starts a page, and what the CSS of an EPUB says
    /// does.
    pub new_page: bool,
    /// A quote starts or ends between it and the paragraph before.
    pub quote_edge: bool,
    /// A blank line goes before it.
    pub gap: bool,
    /// A body paragraph's lines: justified, or each by itself in the middle
    /// or to the right.
    pub align: Side,
    /// How far left of the others a body paragraph's first line starts, in
    /// points.
    pub hang: f32,
    /// The label of the footnote this paragraph begins.
    pub note: Option<String>,
    /// The heading this paragraph begins.
    pub heading: Option<Title>,
    /// The images drawn in its lines: the range of the drawn text, the
    /// image and its natural size in points.
    pub images: Vec<(Range<usize>, ImageId, (f32, f32))>,
}

impl Para {
    /// What its insets leave of a measure `width` wide.
    pub(crate) fn room(&self, width: f32) -> f32 {
        width - self.inset - self.inset_right
    }
}

/// A heading as the outline and the links have it. One with images may be
/// set as several paragraphs, so it is made from the block.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Title {
    pub level: u8,
    /// Its text without the images in it; that of one with nothing else,
    /// their alt texts. Empty when there is nothing to call it by.
    pub shown: String,
    /// What its anchor is made from: its text, an image nothing in it, but
    /// the spaces beside one kept, as GitHub has it. None for one that is
    /// only images.
    pub anchor: Option<String>,
}

impl Title {
    fn of(level: u8, text: &Text) -> Self {
        let mut images: Vec<_> = text
            .styles
            .iter()
            .filter_map(|s| match &s.style {
                Style::Image { src, alt, .. } => Some((s.drawn.clone(), src, alt)),
                _ => None,
            })
            .filter(|(at, ..)| text.string.get(at.clone()) == Some("\u{fffc}"))
            .collect();
        if images.is_empty() {
            let text = text.string.trim().to_string();
            return Title {
                level,
                shown: text.clone(),
                anchor: Some(text),
            };
        }
        images.sort_by_key(|(at, ..)| at.start);
        let mut rest = String::new();
        let mut from = 0;
        for (at, ..) in &images {
            rest.push_str(&text.string[from..at.start]);
            from = at.end;
        }
        rest.push_str(&text.string[from..]);
        let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        if !rest.trim().is_empty() {
            return Title {
                level,
                shown: words(&rest),
                anchor: Some(rest),
            };
        }
        let alts: Vec<_> = images
            .iter()
            .filter_map(|(_, src, alt)| readable_alt(src, alt))
            .collect();
        Title {
            level,
            shown: words(&alts.join(" ")),
            anchor: None,
        }
    }
}

/// An image drawn as a block of its own.
struct Figure {
    /// Its object character, in bytes of the text.
    at: Range<usize>,
    image: ImageId,
    /// Drawn size in points.
    size: (f32, f32),
    /// The paragraph holds nothing else.
    alone: bool,
}

#[cfg(test)]
thread_local! {
    /// How many times a style, a segment or an image was looked at to cut a
    /// paragraph into pieces, to bound the work in tests.
    static LOOKED_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many of `sorted`, from the first, `is_before` holds for. It holds
/// for none after one it does not hold for.
fn until<T>(sorted: &[T], is_before: impl Fn(&T) -> bool) -> usize {
    sorted.partition_point(|item| {
        looked_at();
        is_before(item)
    })
}

/// Counts a style, a segment or an image looked at.
fn looked_at() {
    #[cfg(test)]
    LOOKED_AT.set(LOOKED_AT.get() + 1);
}

/// The part of `text` in `range` (bytes of its string, on the edge of
/// a segment): its styles clipped to it, its segments kept, so that the
/// source map is the original's.
pub(crate) fn clip(text: &Text, range: Range<usize>) -> Text {
    clip_all(text, &[range]).remove(0)
}

/// [`clip`] for each of `ranges`, which are in order and don't overlap:
/// the text is gone over once.
fn clip_all(text: &Text, ranges: &[Range<usize>]) -> Vec<Text> {
    let end_of = |i: usize| {
        let next = text.segments.get(i + 1);
        next.map_or(text.string.len(), |n| n.drawn)
    };
    let ends: Vec<usize> = (0..text.segments.len()).map(end_of).collect();
    let mut out: Vec<Text> = ranges
        .iter()
        .map(|range| {
            let from = until(&ends, |&end| end <= range.start);
            let segments = text.segments[from..]
                .iter()
                .inspect(|_| looked_at())
                .take_while(|s| s.drawn < range.end)
                .map(|s| Segment {
                    drawn: s.drawn.saturating_sub(range.start),
                    source: s.source.clone(),
                });
            Text {
                string: text.string[range.clone()].to_string(),
                styles: Vec::new(),
                segments: segments.collect(),
            }
        })
        .collect();
    for s in &text.styles {
        let from = until(ranges, |r| r.end <= s.drawn.start);
        for (range, piece) in ranges.iter().zip(&mut out).skip(from) {
            looked_at();
            if range.start >= s.drawn.end {
                break;
            }
            let start = s.drawn.start.max(range.start);
            let end = s.drawn.end.min(range.end);
            if start < end {
                piece.styles.push(Styled {
                    style: s.style.clone(),
                    drawn: start - range.start..end - range.start,
                    span: s.span.clone(),
                });
            }
        }
    }
    out
}

/// Footnote label to its number: the order of its first reference.
/// Notes never referenced follow, in definition order.
pub(crate) struct Notes(pub HashMap<String, usize>);

/// Maps an image's `src` as written and its `width` and `height`
/// attributes to its id and natural size in points; `None` when it
/// cannot be drawn.
pub(crate) type Resolve<'a> =
    dyn FnMut(&str, Option<u32>, Option<u32>) -> Option<(ImageId, (f32, f32))> + 'a;

/// A resolver for a source without images.
#[cfg(test)]
pub(crate) fn no_images(
    _src: &str,
    _width: Option<u32>,
    _height: Option<u32>,
) -> Option<(ImageId, (f32, f32))> {
    None
}

/// `shaper` measures list markers.
pub(crate) fn paragraphs(
    tree: &Tree,
    resolve: &mut Resolve,
    shaper: &mut Shaper,
) -> (Vec<Para>, Notes) {
    let notes = number_notes(&tree.blocks);
    let mut out = Out {
        paras: Vec::new(),
        notes: &notes,
        resolve,
        shaper,
        indent: false,
        inset: 0.0,
        inset_right: 0.0,
        edges: Vec::new(),
        in_list: false,
        marked: false,
        in_quote: false,
    };
    out.blocks(&tree.blocks);
    for at in out.edges {
        // None after a quote at the end.
        if let Some(para) = out.paras.get_mut(at) {
            para.quote_edge = true;
        }
    }
    (out.paras, notes)
}

struct Out<'a> {
    paras: Vec<Para>,
    notes: &'a Notes,
    resolve: &'a mut Resolve<'a>,
    shaper: &'a mut Shaper,
    /// Whether the next body paragraph is indented: not the first, nor
    /// the first after a heading.
    indent: bool,
    /// Of the paragraphs being added: a quote's, and a list item's, its
    /// markers' width from where its list starts. With `inset_right` up to
    /// half the measure.
    inset: f32,
    /// Of the paragraphs being added, from the right: a quote's.
    inset_right: f32,
    /// The edges of the quotes: the number of the paragraph after each.
    edges: Vec<usize>,
    /// Whether they are in a list.
    in_list: bool,
    /// Whether the innermost of their lists has markers.
    marked: bool,
    /// Whether they are in a quote.
    in_quote: bool,
}

impl Out<'_> {
    fn blocks(&mut self, blocks: &[Block]) {
        for block in blocks {
            self.block(block);
        }
    }

    fn body(&mut self, text: &Text) {
        self.text_blocks(Role::Body { indent: false }, text, false);
    }

    /// A paragraph or a heading: as it is, or split around the images
    /// that are figures.
    fn text_blocks(&mut self, role: Role, text: &Text, new_page: bool) {
        let heading = match role {
            Role::Heading(level) => Some(level),
            _ => None,
        };
        let (figures, inline) = self.figures(text);
        if figures.is_empty() {
            self.paras.push(Para {
                role: match role {
                    Role::Body { .. } => Role::Body {
                        indent: self.indent,
                    },
                    other => other,
                },
                text: text.clone(),
                prefix: None,
                markers: Vec::new(),
                inset: self.inset,
                inset_right: self.inset_right,
                new_page,
                quote_edge: false,
                gap: false,
                align: Side::Start,
                hang: 0.0,
                note: None,
                heading: None,
                images: inline,
            });
            self.indent = heading.is_none();
            return;
        }
        let mut pieces = Vec::new();
        let mut at = 0;
        for figure in &figures {
            pieces.push((at..figure.at.start, None));
            pieces.push((figure.at.clone(), Some(figure)));
            at = figure.at.end;
        }
        pieces.push((at..text.string.len(), None));

        let ranges: Vec<_> = pieces.iter().map(|(range, _)| range.clone()).collect();
        let texts = clip_all(text, &ranges);
        let first = self.paras.len();
        let mut ends_in_text = false;
        for ((range, figure), clipped) in pieces.into_iter().zip(texts) {
            let alone = figures.len() == 1 && figure.is_some_and(|f| f.alone);
            let role = match figure {
                Some(f) => Role::Figure {
                    image: f.image,
                    width: f.size.0,
                    height: f.size.1,
                    heading: heading.filter(|_| alone),
                },
                None if text.string[range.clone()].trim().is_empty() => continue,
                None if self.paras.len() > first => match role.clone() {
                    Role::Body { .. } => Role::Body { indent: false },
                    other => other,
                },
                None => match role.clone() {
                    Role::Body { .. } => Role::Body {
                        indent: self.indent,
                    },
                    other => other,
                },
            };
            ends_in_text = figure.is_none();
            let images = inline[until(&inline, |(at, ..)| at.start < range.start)..]
                .iter()
                .inspect(|_| looked_at())
                .take_while(|(at, ..)| at.end <= range.end)
                .map(|(at, id, size)| (at.start - range.start..at.end - range.start, *id, *size))
                .collect();
            self.paras.push(Para {
                role,
                text: clipped,
                prefix: None,
                markers: Vec::new(),
                inset: self.inset,
                inset_right: self.inset_right,
                new_page: new_page && self.paras.len() == first,
                quote_edge: false,
                gap: false,
                align: Side::Start,
                hang: 0.0,
                note: None,
                heading: None,
                images,
            });
        }
        self.indent = ends_in_text && heading.is_none();
    }

    /// The images of `text` that are figures, in order: the only drawn
    /// content of the paragraph, or taller than two lines; and the other
    /// images that can be drawn, which stay in the line.
    #[allow(clippy::type_complexity)]
    fn figures(&mut self, text: &Text) -> (Vec<Figure>, Vec<(Range<usize>, ImageId, (f32, f32))>) {
        let mut found: Vec<(Range<usize>, ImageId, (f32, f32))> = Vec::new();
        for styled in &text.styles {
            let Style::Image {
                src, width, height, ..
            } = &styled.style
            else {
                continue;
            };
            if text.string.get(styled.drawn.clone()) != Some("\u{fffc}") {
                continue;
            }
            if let Some((image, size)) = (self.resolve)(src, *width, *height) {
                found.push((styled.drawn.clone(), image, size));
            }
        }
        found.sort_by_key(|f| f.0.start);
        let alone = found.len() == 1 && {
            let (range, ..) = &found[0];
            text.string[..range.start].trim().is_empty()
                && text.string[range.end..].trim().is_empty()
        };
        let style = *self.shaper.style();
        let (large, small): (Vec<_>, Vec<_>) = found
            .into_iter()
            .partition(|(_, _, natural)| alone || natural.1 > 2.0 * style.leading);
        let figures = large
            .into_iter()
            .map(|(at, image, natural)| Figure {
                at,
                image,
                size: fit(
                    natural,
                    (
                        style.measure - self.inset - self.inset_right,
                        style.column(),
                    ),
                    false,
                ),
                alone,
            })
            .collect();
        (figures, small)
    }

    /// The width of a list's widest marker. Only the first and last of
    /// the longest are measured: a long numbered list would otherwise
    /// shape every number.
    fn widest(&mut self, markers: &[String]) -> f32 {
        let longest = markers.iter().map(|m| m.chars().count()).max();
        let mut longest = markers
            .iter()
            .filter(|m| Some(m.chars().count()) == longest);
        let ends = [longest.next(), longest.next_back()];
        ends.into_iter()
            .flatten()
            .map(|m| self.shaper.marker_width(m))
            .fold(0.0, f32::max)
    }

    /// The blocks of a note, its number before the text of the first
    /// paragraph; beside a figure or a table, hung as a list item's marker.
    fn numbered(&mut self, blocks: &[Block], number: usize) {
        let from = self.paras.len();
        self.blocks(blocks);
        let Some(first) = self.paras.get_mut(from) else {
            return;
        };
        if !matches!(first.role, Role::Figure { .. } | Role::Table(_)) {
            first.prefix = Some(format!("{number} "));
            return;
        }
        // After the markers of a list the note opens with.
        let number = number.to_string();
        let gap = self.shaper.style().marker_gap();
        first.inset += self.shaper.marker_width(&number) + gap;
        first.markers.push((number, first.inset));
        let style = self.shaper.style();
        let room = (first.room(style.measure), style.column());
        if let Role::Figure { width, height, .. } = &mut first.role {
            (*width, *height) = fit((*width, *height), room, false);
        }
    }

    /// No first-line indent in the paragraphs from `from` on: a list's.
    fn unindent(&mut self, from: usize) {
        for para in &mut self.paras[from..] {
            if let Role::Body { indent } = &mut para.role {
                *indent = false;
            }
        }
    }

    /// Insets what comes next by as many house steps, as far as they leave
    /// half the measure for the text; how far that is.
    fn step_in(&mut self, steps: f32) -> f32 {
        let style = self.shaper.style();
        let room = style.measure / 2.0 - self.inset - self.inset_right;
        let more = (steps * style.step()).min(room).max(0.0);
        self.inset += more;
        more
    }

    /// A block, as its look has it.
    fn block(&mut self, block: &Block) {
        let Look {
            align,
            first,
            steps,
            gap,
            new_page,
            ..
        } = block.look;
        let (outer, from) = (self.inset, self.paras.len());
        self.step_in(f32::from(steps));
        let mut hang = 0.0;
        if matches!(block.kind, BlockKind::Paragraph(_)) {
            // Beside a marker, all lines are to the right of it already.
            if first == First::Hanging && align == Side::Start && !self.marked {
                hang = self.step_in(1.0);
            }
            if first != First::House || align != Side::Start {
                self.indent = false;
            }
        }
        self.block_kind(&block.kind);
        self.inset = outer;
        // A figure or a table has space of its own after it.
        let spaced = (self.paras[..from].last())
            .is_some_and(|p| matches!(p.role, Role::Figure { .. } | Role::Table(_)));
        for (n, para) in self.paras[from..].iter_mut().enumerate() {
            if n == 0 {
                para.new_page |= new_page;
                para.gap |= gap && !spaced;
            }
            if let (Role::Body { .. }, BlockKind::Paragraph(_)) = (&para.role, &block.kind) {
                para.align = align;
                para.hang = if n == 0 { hang } else { 0.0 };
            }
        }
    }

    fn block_kind(&mut self, kind: &BlockKind) {
        match kind {
            BlockKind::Heading { level, text } => {
                let from = self.paras.len();
                // One in a quote is a part of the text around the quote.
                let new_page = *level == 1 && !self.in_quote;
                self.text_blocks(Role::Heading(*level), text, new_page);
                if let Some(first) = self.paras.get_mut(from) {
                    first.heading = Some(Title::of(*level, text));
                }
            }
            BlockKind::Paragraph(text) => self.body(text),
            BlockKind::Caption(text) => {
                self.text_blocks(Role::Caption { next: false }, text, false);
            }
            BlockKind::CaptionOver(text) => {
                self.text_blocks(Role::Caption { next: true }, text, false);
            }
            BlockKind::Code { text, .. } => {
                self.paras.push(Para {
                    role: Role::Code,
                    text: text.clone(),
                    prefix: None,
                    markers: Vec::new(),
                    inset: self.inset,
                    inset_right: self.inset_right,
                    new_page: false,
                    quote_edge: false,
                    gap: false,
                    align: Side::Start,
                    hang: 0.0,
                    note: None,
                    heading: None,
                    images: Vec::new(),
                });
                self.indent = false;
            }
            BlockKind::Quote(blocks) => {
                self.indent = false;
                let style = self.shaper.style();
                let outer = (self.inset, self.inset_right);
                // Half the measure is left for the text, however deep.
                let left = style.measure / 2.0 - outer.0 - outer.1;
                let step = style.step().min(left / 2.0).max(0.0);
                self.inset += step;
                self.inset_right += step;
                let from = self.paras.len();
                let in_quote = std::mem::replace(&mut self.in_quote, true);
                self.blocks(blocks);
                self.in_quote = in_quote;
                (self.inset, self.inset_right) = outer;
                let to = self.paras.len();
                if to > from {
                    self.edges.extend([from, to]);
                }
                self.indent = false;
            }
            BlockKind::List {
                markers: false,
                lead,
                items,
                ..
            } => {
                let outer = (self.inset, self.in_list, self.marked);
                if self.in_list {
                    self.step_in(1.0);
                }
                self.in_list = true;
                self.marked = false;
                let from = self.paras.len();
                self.blocks(lead);
                for item in items {
                    let from = self.paras.len();
                    self.blocks(&item.blocks);
                    if self.paras.len() == from {
                        self.body(&place(item.span.end));
                    }
                }
                self.unindent(from);
                (self.inset, self.in_list, self.marked) = outer;
                self.indent = false;
            }
            BlockKind::List {
                start, lead, items, ..
            } => {
                let in_list = std::mem::replace(&mut self.in_list, true);
                let marked = std::mem::replace(&mut self.marked, true);
                // One with a lead alone is inset as if it had an item.
                let markers: Vec<String> = (0..items.len().max(1) as u64)
                    .map(|i| match start {
                        Some(start) => format!("{}.", start.saturating_add(i)),
                        None => BULLET.to_string(),
                    })
                    .collect();
                // The widest marker sits flush where the list starts, the
                // text a marker gap after it.
                let outer = self.inset;
                let widest = self.widest(&markers);
                let style = self.shaper.style();
                let want = outer + widest + style.marker_gap();
                // Room for the markers goes before a quote's right side.
                let right = self.inset_right;
                let half = style.measure / 2.0;
                self.inset_right = right.min(half - want).max(0.0);
                self.inset = want.min(half - self.inset_right).max(outer);
                let from = self.paras.len();
                self.blocks(lead);
                self.unindent(from);
                for (item, marker) in items.iter().zip(markers) {
                    let from = self.paras.len();
                    self.blocks(&item.blocks);
                    // An empty item gets an empty line, for its marker to
                    // hang on, placed where the item ends, so that an id
                    // on it or in it lands there.
                    if self.paras.len() == from {
                        self.body(&place(item.span.end));
                    }
                    // An item that opens with a list of its own hangs
                    // both markers, this one first.
                    if let Some(first) = self.paras.get_mut(from) {
                        first.markers.insert(0, (marker, self.inset));
                    }
                    // The marker marks an item: none of it is indented.
                    self.unindent(from);
                }
                (self.inset, self.inset_right) = (outer, right);
                self.in_list = in_list;
                self.marked = marked;
                self.indent = false;
            }
            BlockKind::Table { align, head, rows } => {
                self.paras.push(Para {
                    inset_right: self.inset_right,
                    ..table(align, head, rows, self.inset)
                });
                self.indent = false;
            }
            BlockKind::Rule => {
                // A section break: what follows starts afresh.
                self.indent = false;
                self.body(&Text::default());
                self.indent = false;
            }
            BlockKind::Footnote { label, blocks } => {
                self.indent = false;
                let from = self.paras.len();
                match self.notes.0.get(label) {
                    Some(&number) => self.numbered(blocks, number),
                    None => self.blocks(blocks),
                }
                if let Some(first) = self.paras.get_mut(from) {
                    first.note = Some(label.clone());
                }
                self.indent = false;
            }
            BlockKind::Html | BlockKind::FrontMatter => {}
        }
    }
}

/// A text that draws nothing but has a place in the source, `at`: an
/// empty list item's, the only text of this shape. Its line is a run of
/// no characters there.
fn place(at: usize) -> Text {
    Text {
        segments: vec![Segment {
            drawn: 0,
            source: at..at,
        }],
        ..Text::default()
    }
}

/// The place of a text made by [`place`]; None for any other text.
pub(crate) fn place_only(text: &Text) -> Option<usize> {
    (text.string.is_empty() && !text.segments.is_empty()).then(|| text.source_of(0))
}

/// A table as one paragraph: its cells' texts joined, header first.
fn table(align: &[Align], head: &[Cell], rows: &[Vec<Cell>], inset: f32) -> Para {
    let columns = rows
        .iter()
        .map(Vec::len)
        .chain([head.len(), align.len()])
        .max()
        .unwrap_or(0);
    let mut text = Text::default();
    let mut ranges = Vec::new();
    let all = (!head.is_empty()).then_some(head).into_iter();
    for row in all.chain(rows.iter().map(Vec::as_slice)) {
        let mut cells = Vec::with_capacity(columns);
        for cell in row {
            let from = text.string.len();
            text.append(&cell.text);
            cells.push(from..text.string.len());
        }
        let end = text.string.len();
        cells.resize(columns, end..end);
        ranges.push(cells);
    }
    let mut align = align.to_vec();
    align.resize(columns, Align::None);
    Para {
        role: Role::Table(Box::new(TableSpec {
            align,
            columns,
            head: !head.is_empty(),
            rows: ranges,
        })),
        text,
        prefix: None,
        markers: Vec::new(),
        inset,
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

/// Numbers footnotes by first reference, then the unreferenced by
/// definition.
fn number_notes(blocks: &[Block]) -> Notes {
    let mut refs = Vec::new();
    let mut defined = Vec::new();
    collect(blocks, &mut refs, &mut defined);
    let mut map = HashMap::new();
    for label in refs.into_iter().chain(defined) {
        let next = map.len() + 1;
        map.entry(label).or_insert(next);
    }
    Notes(map)
}

fn refs_in(text: &Text, refs: &mut Vec<String>) {
    for styled in &text.styles {
        if let Style::FootnoteRef { label } = &styled.style {
            refs.push(label.clone());
        }
    }
}

fn collect(blocks: &[Block], refs: &mut Vec<String>, defined: &mut Vec<String>) {
    for block in blocks {
        match &block.kind {
            BlockKind::Heading { text, .. }
            | BlockKind::Paragraph(text)
            | BlockKind::Caption(text)
            | BlockKind::CaptionOver(text) => refs_in(text, refs),
            BlockKind::Table { head, rows, .. } => {
                for cell in head.iter().chain(rows.iter().flatten()) {
                    refs_in(&cell.text, refs);
                }
            }
            BlockKind::Quote(inner) => collect(inner, refs, defined),
            BlockKind::List { lead, items, .. } => {
                collect(lead, refs, defined);
                for item in items {
                    collect(&item.blocks, refs, defined);
                }
            }
            BlockKind::Footnote {
                label,
                blocks: inner,
            } => {
                defined.push(label.clone());
                collect(inner, refs, defined);
            }
            BlockKind::Code { .. } | BlockKind::Rule | BlockKind::Html | BlockKind::FrontMatter => {
            }
        }
    }
}

/// What the front matter says about the book.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Front {
    pub title: Option<String>,
    pub author: Option<String>,
    pub lang: Option<String>,
}

/// Reads `title`, `author` and `lang` (or `language`; `lang` wins) from
/// the top-level `key: value` lines of the front matter block.
pub(crate) fn front_matter(tree: &Tree, source: &str) -> Front {
    let mut front = Front {
        title: None,
        author: None,
        lang: None,
    };
    let Some(block) = tree
        .blocks
        .iter()
        .find(|b| matches!(b.kind, BlockKind::FrontMatter))
    else {
        return front;
    };
    // Spans are in characters, not bytes.
    let yaml: String = source
        .chars()
        .skip(block.span.start)
        .take(block.span.len())
        .collect();
    let mut language = None;
    for line in yaml.lines() {
        if line.starts_with([' ', '\t', '-', '#']) {
            continue; // nested, a list item, or a comment
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = unquote(value.trim());
        if value.is_empty() {
            continue;
        }
        match key.trim() {
            "title" => front.title = Some(value),
            "author" => front.author = Some(value),
            "lang" => front.lang = Some(value),
            "language" => language = Some(value),
            _ => {}
        }
    }
    front.lang = front.lang.or(language);
    front
}

fn unquote(value: &str) -> String {
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|v| v.strip_suffix(quote))
        {
            return inner.to_string();
        }
    }
    value.to_string()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::house::{BODY, MARKER_GAP, MEASURE};
    use noido_blocks::Align;
    use noido_blocks::markdown::parse;

    fn paras(md: &str) -> Vec<Para> {
        paragraphs(&parse(md), &mut no_images, &mut Shaper::new()).0
    }

    #[test]
    fn paragraphs_come_in_source_order_with_book_indents() {
        let p = paras("# T\n\nOne.\n\nTwo.\n");
        let roles: Vec<_> = p.iter().map(|p| p.role.clone()).collect();
        assert_eq!(
            roles,
            [
                Role::Heading(1),
                Role::Body { indent: false },
                Role::Body { indent: true }
            ]
        );
        assert!(p[0].new_page);
        assert!(!p[1].new_page);
    }

    fn indents(md: &str) -> Vec<bool> {
        paras(md)
            .iter()
            .filter_map(|p| match p.role {
                Role::Body { indent } => Some(indent),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_paragraph_after_a_heading_is_unindented_and_levels_are_kept() {
        let p = paras("One.\n\n## H\n\nTwo.\n");
        assert_eq!(p[1].role, Role::Heading(2));
        assert!(!p[1].new_page);
        assert_eq!(indents("One.\n\n## H\n\nTwo.\n"), [false, false]);
    }

    #[test]
    fn notes_referenced_in_a_table_are_numbered_by_reference() {
        let md = "A.\n\n| a[^x] |\n|---|\n| b |\n\n[^y]: Y.\n\n[^x]: X.\n";
        let (_, notes) = paragraphs(&parse(md), &mut no_images, &mut Shaper::new());
        assert_eq!((notes.0["x"], notes.0["y"]), (1, 2));
    }

    #[test]
    fn a_paragraph_after_a_rule_is_unindented() {
        // One, (rule), Two, Three
        assert_eq!(
            indents("One.\n\n***\n\nTwo.\n\nThree.\n"),
            [false, false, false, true]
        );
    }

    #[test]
    fn a_paragraph_after_a_list_is_unindented() {
        // One, a, b, Two, Three: list items are unindented.
        assert_eq!(
            indents("One.\n\n- a\n- b\n\nTwo.\n\nThree.\n"),
            [false, false, false, false, true]
        );
    }

    #[test]
    fn a_paragraph_after_code_a_table_a_quote_or_a_note_is_unindented() {
        assert_eq!(indents("One.\n\n```\nx\n```\n\nTwo.\n"), [false, false]);
        assert_eq!(
            indents("One.\n\n| a |\n|---|\n| b |\n\nTwo.\n"),
            [false, false]
        );
        assert_eq!(indents("One.\n\n> Q.\n\nTwo.\n"), [false, false, false]);
        assert_eq!(
            indents("One[^x].\n\n[^x]: N.\n\nTwo.\n"),
            [false, false, false]
        );
    }

    #[test]
    fn a_paragraph_after_an_empty_quote_is_indented_as_after_a_paragraph() {
        // The empty quote is left out, so it does not unindent "b".
        let indents: Vec<_> = xhtml_paras("<p>a</p><blockquote></blockquote><p>b</p>", 10.0)
            .iter()
            .filter_map(|p| match p.role {
                Role::Body { indent } => Some(indent),
                _ => None,
            })
            .collect();
        assert_eq!(indents, [false, true]);
    }

    #[test]
    fn paragraphs_inside_a_quote_follow_the_rule_among_themselves() {
        assert_eq!(indents("> A.\n>\n> B.\n"), [false, true]);
    }

    /// Each paragraph's markers' texts.
    fn marker_texts(md: &str) -> Vec<Vec<String>> {
        paras(md)
            .into_iter()
            .map(|p| p.markers.into_iter().map(|(m, _)| m).collect())
            .collect()
    }

    #[test]
    fn list_items_carry_their_markers() {
        assert_eq!(marker_texts("- a\n- b\n"), [["•"], ["•"]]);
        assert_eq!(marker_texts("3. a\n4. b\n"), [["3."], ["4."]]);
        // The marker hangs apart: nothing is drawn before the text.
        assert!(paras("- a\n3. b\n").iter().all(|p| p.prefix.is_none()));
    }

    #[test]
    fn a_place_only_text_is_told_from_other_texts() {
        assert_eq!(place_only(&place(5)), Some(5));
        assert_eq!(place_only(&Text::default()), None);
        let mut a = Text::default();
        a.push("a", 0..1);
        assert_eq!(place_only(&a), None);
    }

    #[test]
    fn an_empty_list_item_has_an_empty_paragraph_for_its_marker() {
        assert_eq!(marker_texts("- \n- b\n"), [["•"], ["•"]]);
        assert_eq!(marker_texts("1.\n2. b\n"), [["1."], ["2."]]);
        let p = paras("- \n- b\n");
        assert_eq!(p[0].text.string, "");
        assert_eq!(p[0].role, Role::Body { indent: false });
        // Its place is where the item ends, after every id on or in it,
        // before the next item's text.
        let md = "- a\n- \n- b\n";
        let p = paras(md);
        assert_eq!(p[1].text.source_of(0), md.find("- b").unwrap());
        assert!(p[1].text.source_of(0) < p[2].text.source_of(0));
        // An item that opens with a nested list hangs its marker there,
        // with no empty line of its own.
        assert_eq!(marker_texts("- \n  - b\n"), [["•", "•"]]);
    }

    /// How far a list whose widest marker is `widest` insets its items.
    fn step(widest: &str) -> f32 {
        Shaper::new().marker_width(widest) + MARKER_GAP
    }

    #[test]
    fn list_paragraphs_are_inset_by_their_markers_from_where_the_list_starts() {
        let p = paras("- a\n\n  b\n\n  - c\n- d\n\nAfter.\n");
        let got: Vec<_> = p
            .iter()
            .map(|p| (p.text.string.as_str(), p.inset, p.markers.clone()))
            .collect();
        let b = step("•");
        let bullet = |inset: f32| vec![("•".to_string(), inset)];
        assert_eq!(
            got,
            [
                ("a", b, bullet(b)),
                ("b", b, vec![]),
                ("c", 2.0 * b, bullet(2.0 * b)),
                ("d", b, bullet(b)),
                ("After.", 0.0, vec![]),
            ]
        );
        // Far less than a browser's 2 em.
        assert!(b < BODY);
    }

    #[test]
    fn a_list_is_inset_by_its_widest_marker() {
        let p = paras("9. a\n10. b\n");
        let ten = step("10.");
        assert!(ten > step("9."));
        assert_eq!(p[0].inset, ten);
        assert_eq!(p[1].inset, ten);
        assert_eq!(p[0].markers, [("9.".to_string(), ten)]);
    }

    #[test]
    fn an_item_opening_with_a_list_hangs_both_markers_at_their_levels() {
        let p = paras("1. - inner\n2. b\n");
        let n = step("2.");
        assert_eq!(
            p[0].markers,
            [("1.".to_string(), n), ("•".to_string(), n + step("•"))]
        );
        assert_eq!(p[1].markers, [("2.".to_string(), n)]);
    }

    type Inset = (String, f32, Vec<(String, f32)>);

    /// Each paragraph's text, inset and markers.
    fn insets(body: &str) -> Vec<Inset> {
        xhtml_paras(body, 10.0)
            .iter()
            .map(|p| (p.text.string.clone(), p.inset, p.markers.clone()))
            .collect()
    }

    #[test]
    fn a_list_opening_a_list_is_nested_without_a_marker_for_it() {
        let b = step("•");
        let bullet = |inset: f32| vec![("•".to_string(), inset)];
        assert_eq!(
            insets("<ul><ul><li>a</li></ul><li>b</li></ul>"),
            [
                ("a".to_string(), 2.0 * b, bullet(2.0 * b)),
                ("b".to_string(), b, bullet(b)),
            ]
        );
        // With no item of its own the outer list nests it all the same.
        assert_eq!(
            insets("<ul><ul><li>a</li></ul></ul>"),
            [("a".to_string(), 2.0 * b, bullet(2.0 * b))]
        );
    }

    #[test]
    fn what_opens_a_list_is_inset_as_its_items_without_a_marker() {
        let n = step("1.");
        let number = |s: &str| vec![(s.to_string(), n)];
        assert_eq!(
            insets("<p>Text.</p><ol><p>Note</p>more<li>a</li><li>b</li></ol><p>After.</p>"),
            [
                ("Text.".to_string(), 0.0, vec![]),
                ("Note".to_string(), n, vec![]),
                ("more".to_string(), n, vec![]),
                ("a".to_string(), n, number("1.")),
                ("b".to_string(), n, number("2.")),
                ("After.".to_string(), 0.0, vec![]),
            ]
        );
        assert_eq!(
            insets("<ol><p>Note</p></ol>"),
            [("Note".to_string(), n, vec![])]
        );
        // None of it is indented as running text is.
        let p = xhtml_paras("<ul><p>a</p><p>b</p><li>c</li></ul>", 10.0);
        assert!(p.iter().all(|p| p.role == Role::Body { indent: false }));
        // An item opening with such a list keeps its own marker, on the
        // first line in it.
        let b = step("•");
        let p = insets("<ul><li><ul><p>x</p><li>y</li></ul></li></ul>");
        assert_eq!(p[0], ("x".to_string(), 2.0 * b, vec![("•".to_string(), b)]));
    }

    #[test]
    fn what_opens_a_list_keeps_its_places() {
        for body in [
            "<ul><ul><li>ab</li></ul><li>cd</li></ul><p>ef</p>",
            "<ul>\n <p>ab</p> cd <i>ef</i>\n<li>gh</li> <p>ij</p>\n<li>kl</li></ul>\n<p>mn</p>",
            "<ol>ab<ol><li>cd</li>ef</ol><li>gh</li></ol>",
        ] {
            // What the reader counts: every character between the tags.
            let mut source = Vec::new();
            let mut tag = false;
            for c in body.chars() {
                match c {
                    '<' => tag = true,
                    '>' => tag = false,
                    c if !tag => source.push(c),
                    _ => {}
                }
            }
            let mut read = Vec::new();
            for p in xhtml_paras(body, 10.0) {
                for (at, c) in p.text.string.char_indices() {
                    let place = p.text.source_of(at);
                    assert!(c == ' ' || source[place] == c, "{body}: {c} at {place}");
                    read.push(place);
                }
            }
            assert!(read.is_sorted(), "{body}: {read:?}");
            let letters = source.iter().filter(|c| c.is_alphabetic()).count();
            assert!(read.len() >= letters, "{body}: all of it is read");
        }
    }

    /// A list nested `levels` deep, an item of words at each level.
    pub(crate) fn nested(levels: usize) -> String {
        (0..levels)
            .map(|i| format!("{}- level{i} word word\n", "  ".repeat(i)))
            .collect()
    }

    #[test]
    fn deep_nesting_stops_insetting_at_half_the_measure() {
        let p = paras(&nested(40));
        assert_eq!(p.len(), 40);
        assert!(p.iter().all(|p| p.inset <= MEASURE / 2.0), "{p:#?}");
        assert!(
            p[39]
                .markers
                .iter()
                .all(|(_, inset)| *inset <= MEASURE / 2.0)
        );
        // The steps it does take are kept.
        assert!((p[2].inset - 3.0 * step("•")).abs() < 1e-3);
    }

    /// Each paragraph's text and insets, left and right.
    fn sides(p: &[Para]) -> Vec<(&str, f32, f32)> {
        p.iter()
            .map(|p| (p.text.string.as_str(), p.inset, p.inset_right))
            .collect()
    }

    #[test]
    fn a_quote_is_inset_one_step_on_both_sides() {
        let s = 1.5 * BODY;
        let p = paras("Before.\n\n> a\n>\n> > b\n>\n> c\n\nAfter.\n");
        assert_eq!(
            sides(&p),
            [
                ("Before.", 0.0, 0.0),
                ("a", s, s),
                ("b", 2.0 * s, 2.0 * s),
                ("c", s, s),
                ("After.", 0.0, 0.0),
            ]
        );
        let p = xhtml_paras("<blockquote><p>a</p></blockquote><p>b</p>", 10.0);
        assert_eq!(sides(&p), [("a", s, s), ("b", 0.0, 0.0)]);
    }

    #[test]
    fn a_list_in_a_quote_adds_its_marker_on_the_left() {
        let s = 1.5 * BODY;
        let p = paras("> - a\n>\n> b\n");
        let list = s + step("•");
        assert_eq!(sides(&p), [("a", list, s), ("b", s, s)]);
        assert_eq!(p[0].markers, [("•".to_string(), list)]);
    }

    #[test]
    fn code_and_tables_in_a_quote_are_inset_too() {
        let s = 1.5 * BODY;
        let p = paras("> ```\n> x\n> ```\n>\n> | a |\n> |---|\n> | b |\n");
        assert_eq!(p.len(), 2, "{p:#?}");
        assert!(p.iter().all(|p| (p.inset, p.inset_right) == (s, s)));
    }

    #[test]
    fn nested_quotes_and_lists_leave_half_the_measure() {
        let quotes = format!("{}a\n", "> ".repeat(20));
        let quoted_list: String = nested(40).lines().map(|l| format!("> > {l}\n")).collect();
        for md in [quotes, quoted_list] {
            for p in paras(&md) {
                let taken = p.inset + p.inset_right;
                assert!(taken <= MEASURE / 2.0 + 1e-3, "{taken}: {}", p.text.string);
            }
        }
    }

    /// The paragraphs of an EPUB's chapter.
    fn html(css: &str, body: &str) -> Vec<Para> {
        let page = format!("<html><head><style>{css}</style></head><body>{body}</body></html>");
        let x = noido_blocks::xhtml::parse(page.as_bytes()).unwrap();
        paragraphs(&x.tree, &mut no_images, &mut Shaper::new()).0
    }

    const USUAL: &str = "<p>The usual paragraph, the longest.</p>";

    #[test]
    fn a_heading_in_a_quote_starts_a_page_only_if_the_css_says_so() {
        let quoted = "<blockquote><p>a</p><h1>b</h1><p>c</p></blockquote><h1>d</h1>";
        let starts = |p: &[Para]| p.iter().map(|p| p.new_page).collect::<Vec<_>>();
        assert_eq!(starts(&html("", quoted)), [false, false, false, true]);
        assert_eq!(
            starts(&html("h1 {page-break-before:always}", quoted)),
            [false, true, false, true]
        );
        let nested = "> a\n>\n> - > # b\n>\n> # c\n\n# d\n";
        assert_eq!(starts(&paras(nested)), [false, false, false, true]);
    }

    #[test]
    fn a_flush_or_aligned_paragraph_is_not_indented() {
        let p = html(
            "p {margin:0; text-indent:1em} .f {text-indent:0} .c {text-align:center}",
            &format!("{USUAL}{USUAL}<p class='f'>f</p><p class='c'>c</p><p>d</p>"),
        );
        let got: Vec<_> = p.iter().map(|p| (p.role.clone(), p.align)).collect();
        let body = |indent| Role::Body { indent };
        assert_eq!(
            got,
            [
                (body(false), Side::Start),
                (body(true), Side::Start),
                (body(false), Side::Start),
                (body(false), Side::Center),
                (body(true), Side::Start),
            ]
        );
    }

    #[test]
    fn steps_move_whatever_a_block_is() {
        let css = ".in {margin-left:3em}";
        let p = html(
            css,
            &format!(
                "{USUAL}<div class='in'><p>a</p><pre>b</pre><ul><li>c</li></ul>\
                 <table><tr><td>d</td></tr></table></div><p>e</p>"
            ),
        );
        let step = crate::house::Style::pocketbook().step();
        let insets: Vec<f32> = p.iter().map(|p| p.inset).collect();
        let list = 2.0 * step + self::step("•");
        assert_eq!(insets, [0.0, 2.0 * step, 2.0 * step, list, 2.0 * step, 0.0]);
    }

    #[test]
    fn steps_and_a_hanging_line_leave_half_the_measure() {
        let css = ".in {margin-left:20em} .h {text-indent:-2em; margin-left:22em}";
        let quote = "<blockquote><p class='in'>a</p><p class='h'>b</p></blockquote>";
        let body = format!("{USUAL}<blockquote>{quote}</blockquote>");
        let page = format!("<html><head><style>{css}</style></head><body>{body}</body></html>");
        let x = noido_blocks::xhtml::parse(page.as_bytes()).unwrap();
        for size in [11.0, 24.0] {
            let mut shaper = Shaper::with_style(narrow(size));
            let half = shaper.style().measure / 2.0;
            let (p, _) = paragraphs(&x.tree, &mut no_images, &mut shaper);
            for p in &p {
                assert!(p.inset + p.inset_right <= half + 1e-3, "{size}: {p:?}");
                assert!(p.hang <= p.inset + 1e-3, "{size}: {p:?}");
            }
        }
    }

    #[test]
    fn a_hanging_paragraph_is_a_step_in_with_its_first_line_a_step_back() {
        let css = ".h {margin-left:2em; text-indent:-2em}";
        let p = html(css, &format!("{USUAL}<p class='h'>h</p>"));
        let step = crate::house::Style::pocketbook().step();
        assert_eq!((p[1].inset, p[1].hang), (step, step));
        assert_eq!(p[1].role, Role::Body { indent: false });
    }

    #[test]
    fn an_item_with_a_marker_has_no_hanging_line_of_its_own() {
        let css = "li {margin-left:1em; text-indent:-1em} .n {list-style:none}";
        let p = html(
            css,
            "<ul><li><p>a</p><p>b</p><ul class='n'><li>c</li></ul></li><li>d</li></ul>\
             <ul class='n'><li>e</li></ul>",
        );
        let step = crate::house::Style::pocketbook().step();
        let bullet = self::step("•");
        let got: Vec<_> = (p.iter())
            .map(|p| (p.text.string.as_str(), p.inset, p.hang))
            .collect();
        assert_eq!(
            got,
            [
                ("a", bullet, 0.0),
                ("b", bullet, 0.0),
                ("c", bullet + 2.0 * step, step),
                ("d", bullet, 0.0),
                ("e", step, step),
            ]
        );
    }

    #[test]
    fn a_list_without_markers_is_inset_only_in_another() {
        let css = ".n {list-style:none}";
        let p = html(
            css,
            "<ul class='n'><li>a<ul class='n'><li>b</li></ul></li><li></li></ul>\
             <ul><li>c<ul class='n'><li>d</li></ul></li></ul>",
        );
        let step = crate::house::Style::pocketbook().step();
        let got: Vec<_> = (p.iter())
            .map(|p| (p.text.string.as_str(), p.inset, p.markers.len()))
            .collect();
        let bullet = self::step("•");
        assert_eq!(
            got,
            [
                ("a", 0.0, 0),
                ("b", step, 0),
                ("", 0.0, 0),
                ("c", bullet, 1),
                ("d", bullet + step, 0)
            ]
        );
    }

    #[test]
    fn a_gap_is_not_added_to_the_space_after_a_figure() {
        let css = "p {margin:0} .g {margin-top:2em}";
        let body = format!(
            "{USUAL}<p class='g'>a</p><p><img src='i.png'/></p><p class='g'>b</p>\
             <p class='g'><img src='i.png'/></p>"
        );
        let page = format!("<html><head><style>{css}</style></head><body>{body}</body></html>");
        let x = noido_blocks::xhtml::parse(page.as_bytes()).unwrap();
        let mut image =
            |_: &str, _: Option<u32>, _: Option<u32>| Some((ImageId::test(1), (50.0, 50.0)));
        let (p, _) = paragraphs(&x.tree, &mut image, &mut Shaper::new());
        let gaps: Vec<bool> = p.iter().map(|p| p.gap).collect();
        assert_eq!(gaps, [false, true, false, false, true]);
    }

    /// Paper 113 points wide between its margins, text of `size`.
    fn narrow(size: f64) -> crate::house::Style {
        crate::house::Style::from(&noido_core::Typography {
            width: 70.0,
            left: 15.0,
            right: 15.0,
            size,
            leading: size * 1.25,
            ..noido_core::Typography::pocketbook()
        })
    }

    #[test]
    fn a_list_in_a_quote_keeps_its_markers_apart_on_narrow_paper() {
        for (md, size) in [
            ("> 10. a\n", 26.0),
            ("> 1. - a\n", 14.0),
            ("> > 1. - a\n", 11.0),
            ("> > > > 1. - a\n", 11.0),
        ] {
            let mut shaper = Shaper::with_style(narrow(size));
            let (p, _) = paragraphs(&parse(md), &mut no_images, &mut shaper);
            let gap = shaper.style().marker_gap();
            let half = shaper.style().measure / 2.0;
            let mut from = 0.0;
            for (marker, inset) in &p[0].markers {
                let left = inset - gap - shaper.marker_width(marker);
                assert!(
                    left >= from - 1e-3,
                    "{md:?}: {marker} at {left}, not {from}"
                );
                from = *inset;
            }
            assert!(p[0].inset + p[0].inset_right <= half + 1e-3, "{md:?}");
        }
    }

    #[test]
    fn what_a_list_takes_of_a_quotes_right_side_is_given_back() {
        let mut shaper = Shaper::with_style(narrow(24.0));
        let md = "> a\n>\n> 1. - b\n>\n> c\n";
        let (p, _) = paragraphs(&parse(md), &mut no_images, &mut shaper);
        let sides = sides(&p);
        assert!(sides[1].2 < sides[0].2, "{sides:?}");
        assert_eq!((sides[0].1, sides[0].2), (sides[2].1, sides[2].2));
    }

    #[test]
    fn a_note_in_a_quote_that_opens_with_a_figure_fits_between_the_insets() {
        let mut resolve =
            |_: &str, _: Option<u32>, _: Option<u32>| Some((ImageId::test(1), (1000.0, 100.0)));
        let tree = parse("a[^n]\n\n> [^n]: ![x](a.png)\n");
        let (p, _) = paragraphs(&tree, &mut resolve, &mut Shaper::new());
        let figure = p.iter().find(|p| matches!(p.role, Role::Figure { .. }));
        let figure = figure.unwrap_or_else(|| panic!("{p:#?}"));
        let Role::Figure { width, .. } = figure.role else {
            unreachable!()
        };
        assert!(figure.inset_right > 0.0, "{p:#?}");
        assert!(width <= MEASURE - figure.inset - figure.inset_right + 1e-3);
    }

    #[test]
    fn a_figure_in_a_quote_fits_between_its_insets() {
        let p = xhtml_paras(
            "<blockquote><img src=\"a.png\" alt=\"a\"/></blockquote>",
            1000.0,
        );
        let Role::Figure { width, .. } = p[0].role else {
            panic!("{p:#?}")
        };
        assert!(width <= MEASURE - 3.0 * BODY + 1e-3, "{width}");
    }

    #[test]
    fn a_huge_start_does_not_overflow() {
        let p = xhtml_paras(
            "<ol start=\"18446744073709551615\"><li><p>a</p></li><li><p>b</p></li></ol>",
            10.0,
        );
        let numbers: Vec<_> = p.iter().map(|p| p.markers[0].0.as_str()).collect();
        assert_eq!(numbers, ["18446744073709551615.", "18446744073709551615."]);
    }

    #[test]
    fn a_figure_in_a_list_fits_the_inset_measure() {
        let p = xhtml_paras("<ul><li><img src=\"a.png\" alt=\"a\"/></li></ul>", 1000.0);
        let Role::Figure { width, .. } = p[0].role else {
            panic!("{p:#?}")
        };
        assert_eq!(p[0].inset, step("•"));
        assert!(width <= MEASURE - p[0].inset + 1e-3, "{width}");
    }

    #[test]
    fn a_footnote_stays_where_it_is_defined() {
        let (p, notes) = paragraphs(
            &parse("A[^x].\n\n[^x]: Note.\n\nB.\n"),
            &mut no_images,
            &mut Shaper::new(),
        );
        assert_eq!(p.len(), 3);
        assert_eq!(p[1].text.string, "Note.");
        assert_eq!(p[1].prefix.as_deref(), Some("1 "));
        assert_eq!(notes.0["x"], 1);
    }

    #[test]
    fn notes_are_numbered_by_first_reference_then_unreferenced() {
        let md = "A[^b] and [^a].\n\n[^a]: One.\n\n[^b]: Two.\n\n[^c]: Three.\n";
        let (_, notes) = paragraphs(&parse(md), &mut no_images, &mut Shaper::new());
        assert_eq!((notes.0["b"], notes.0["a"], notes.0["c"]), (1, 2, 3));
    }

    #[test]
    fn html_and_front_matter_are_not_set() {
        let p = paras("---\ntitle: x\n---\n\n<div>hi</div>\n\nText.\n");
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].text.string, "Text.");
    }

    fn spec(para: &Para) -> &TableSpec {
        match &para.role {
            Role::Table(spec) => spec,
            other => panic!("not a table: {other:?}"),
        }
    }

    #[test]
    fn a_table_is_one_paragraph_of_its_cells() {
        let md = "| A | B |\n|---|--:|\n| 1 | 2 |\n";
        let p = paras(md);
        assert_eq!(p.len(), 1, "{p:#?}");
        let t = spec(&p[0]);
        assert_eq!(p[0].text.string, "AB12");
        assert_eq!(t.rows, vec![vec![0..1, 1..2], vec![2..3, 3..4]]);
        assert_eq!(t.align, vec![Align::None, Align::Right]);
        assert_eq!(t.columns, 2);
        assert!(t.head);
        assert_eq!(p[0].text.source_of(3), md.find('2').unwrap());
    }

    #[test]
    fn a_ragged_row_is_padded() {
        let p = paras("| A | B |\n|---|---|\n| 1 |\n| 2 | 3 |\n");
        let t = spec(&p[0]);
        assert_eq!(t.rows[1], vec![2..3, 3..3]);
        assert_eq!(t.rows[2], vec![3..4, 4..5]);
    }

    #[test]
    fn code_and_rules_are_simple_paragraphs() {
        let p = paras("```\nx = 1\n```\n\n---\n");
        assert_eq!(p[0].role, Role::Code);
        assert_eq!(p[1].text, Text::default());
    }

    #[test]
    fn front_matter_gives_title_author_and_lang() {
        let md = "---\ntitle: \"On Liberty\"\nauthor: J. S. Mill\nlang: sv\n---\n\nText.\n";
        assert_eq!(
            front_matter(&parse(md), md),
            Front {
                title: Some("On Liberty".into()),
                author: Some("J. S. Mill".into()),
                lang: Some("sv".into())
            }
        );
    }

    #[test]
    fn front_matter_spans_are_characters() {
        let md = "---\ntitle: Åäö\nlanguage: sv\n---\n\nText.\n";
        let f = front_matter(&parse(md), md);
        assert_eq!(f.title.as_deref(), Some("Åäö"));
        assert_eq!(f.lang.as_deref(), Some("sv"));
    }

    #[test]
    fn lang_wins_over_language() {
        let md = "---\nlanguage: en\nlang: sv\n---\n\nText.\n";
        assert_eq!(front_matter(&parse(md), md).lang.as_deref(), Some("sv"));
    }

    #[test]
    fn front_matter_does_not_run_into_the_text_after_it() {
        // Many non-ASCII characters: a byte count would overshoot.
        let md = "---\ntitle: ÅÅÅÅÅÅÅÅÅÅÅÅ\n---\ntitle: Body\n";
        let f = front_matter(&parse(md), md);
        assert_eq!(f.title.as_deref(), Some("ÅÅÅÅÅÅÅÅÅÅÅÅ"));
    }

    #[test]
    fn indented_keys_are_not_read() {
        let md = "---\ntitle: T\nmeta:\n  title: Nested\n  lang: xx\n- author: A\n---\n\nText.\n";
        let f = front_matter(&parse(md), md);
        assert_eq!(f.title.as_deref(), Some("T"));
        assert_eq!(f.lang, None);
        assert_eq!(f.author, None);
    }

    #[test]
    fn nested_front_matter_is_ignored() {
        let md = "---\ntags:\n  - a\ntitle: T\n---\n\nText.\n";
        assert_eq!(front_matter(&parse(md), md).title.as_deref(), Some("T"));
    }

    /// Paragraphs of an XHTML body whose images all resolve, `side`
    /// points each way (the id is the image's number in the body).
    fn xhtml_paras(body: &str, side: f32) -> Vec<Para> {
        let xhtml = noido_blocks::xhtml::parse(
            format!(
                "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>t</title></head>\
                 <body>{body}</body></html>"
            )
            .as_bytes(),
        )
        .unwrap();
        let mut next = 0;
        let mut resolve = |_: &str, _: Option<u32>, _: Option<u32>| {
            next += 1;
            Some((ImageId::test(next), (side, side)))
        };
        paragraphs(&xhtml.tree, &mut resolve, &mut Shaper::new()).0
    }

    #[test]
    fn a_large_image_splits_its_paragraph_and_keeps_the_text_map() {
        let p = xhtml_paras("<p>Before <img src=\"a.png\" alt=\"a\"/> after.</p>", 100.0);
        assert_eq!(p.len(), 3, "{p:#?}");
        assert_eq!(p[0].text.string, "Before ");
        assert!(matches!(p[1].role, Role::Figure { heading: None, .. }));
        assert_eq!(p[1].text.string, "\u{fffc}");
        assert_eq!(p[2].text.string, " after.");
        assert_eq!(p[2].role, Role::Body { indent: false });
        // Source characters are the original's: "Before " is 0..7, and
        // " after." follows the image, which has no characters.
        assert_eq!(p[0].text.segments[0].source, 0..7);
        assert_eq!(p[2].text.segments[0].source, 7..14);
    }

    /// Paragraphs of an XHTML body whose images are 10 points each way, but
    /// for `tall.png`, which is 100.
    fn with_tall(body: &str) -> Vec<Para> {
        let html = format!(
            "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>t</title></head>\
             <body>{body}</body></html>"
        );
        let tree = noido_blocks::xhtml::parse(html.as_bytes()).unwrap().tree;
        let mut resolve = |src: &str, _: Option<u32>, _: Option<u32>| {
            let (id, side) = if src == "tall.png" {
                (1, 100.0)
            } else {
                (0, 10.0)
            };
            Some((ImageId::test(id), (side, side)))
        };
        paragraphs(&tree, &mut resolve, &mut Shaper::new()).0
    }

    #[test]
    fn pieces_between_tall_images_have_their_own_styles_and_images() {
        let p = with_tall(
            "<p>a <i>b <b>c <img src=\"s.png\"/><img src=\"tall.png\"/>d</b> \
             <img src=\"tall.png\"/><s>e</s> f</i> <img src=\"s.png\"/></p>",
        );
        let texts: Vec<_> = p.iter().map(|p| p.text.string.as_str()).collect();
        let image = "\u{fffc}";
        assert_eq!(
            texts,
            ["a b c \u{fffc}", image, "d ", image, "e f \u{fffc}"]
        );
        // The inner style first, as in the paragraph; each cut to its piece.
        let styles = |n: usize| -> Vec<(Style, Range<usize>)> {
            (p[n].text.styles.iter())
                .filter(|s| !matches!(s.style, Style::Image { .. }))
                .map(|s| (s.style.clone(), s.drawn.clone()))
                .collect()
        };
        assert_eq!(styles(0), [(Style::Strong, 4..9), (Style::Emphasis, 2..9)]);
        assert_eq!(styles(1), [(Style::Strong, 0..3), (Style::Emphasis, 0..3)]);
        assert_eq!(styles(2), [(Style::Strong, 0..1), (Style::Emphasis, 0..2)]);
        assert_eq!(styles(3), [(Style::Emphasis, 0..3)]);
        assert_eq!(
            styles(4),
            [(Style::Strikethrough, 0..1), (Style::Emphasis, 0..3)]
        );
        let images: Vec<_> = p.iter().map(|p| p.images.clone()).collect();
        let small = |at| vec![(at, ImageId::test(0), (10.0, 10.0))];
        assert_eq!(images, [small(6..9), vec![], vec![], vec![], small(4..7)]);
        let sources: Vec<_> = p.iter().map(|p| p.text.source_of(0)).collect();
        assert_eq!(sources, [0, 6, 6, 8, 8]);
    }

    #[test]
    fn a_paragraph_is_not_gone_over_for_each_tall_image_in_it() {
        for n in [100, 800] {
            let piece = "<b>a</b> <img src=\"s.png\"/> <img src=\"tall.png\"/>";
            LOOKED_AT.set(0);
            let p = with_tall(&format!("<p>{}</p>", piece.repeat(n)));
            assert_eq!(p.len(), 2 * n);
            // Three styles, a few segments and an image for each; halving
            // finds a style's first piece and a piece's first segment.
            let halvings = n.ilog2() as usize + 1;
            let looked = LOOKED_AT.get();
            assert!(looked <= 20 * n * halvings, "{n}: {looked}");
        }
    }

    #[test]
    fn a_small_image_in_text_stays_in_its_paragraph() {
        let p = xhtml_paras("<p>Before <img src=\"a.png\" alt=\"a\"/> after.</p>", 10.0);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].text.styles.len(), 1);
        assert_eq!(p[0].images, vec![(7..10, ImageId::test(1), (10.0, 10.0))]);
    }

    #[test]
    fn an_image_alone_is_a_figure_even_when_small() {
        let p = xhtml_paras(
            "<p><a href=\"#x\"><img src=\"a.png\" alt=\"a\"/></a></p>",
            10.0,
        );
        assert_eq!(p.len(), 1);
        assert!(matches!(p[0].role, Role::Figure { .. }));
        // The link that wraps it goes with it.
        let link = |s: &Styled| matches!(s.style, Style::Link { .. });
        assert!(p[0].text.styles.iter().any(link));
    }

    #[test]
    fn a_heading_holding_an_image_is_a_figure_that_keeps_its_rules() {
        let p = xhtml_paras("<h1><img src=\"a.png\" alt=\"Title\"/></h1>", 10.0);
        assert_eq!(p.len(), 1);
        assert!(matches!(
            p[0].role,
            Role::Figure {
                heading: Some(1),
                ..
            }
        ));
        assert!(p[0].new_page);
    }
}
