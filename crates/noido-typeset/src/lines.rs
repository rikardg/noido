//! Shaping paragraphs with parley and setting their lines.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use noido_blocks::{Side, Style, Styled, Text};
use parley::{
    FontContext, FontFamily, FontFeatures, FontStyle, FontWeight, LayoutContext, StyleProperty,
};
use percent_encoding::percent_decode_str;
use skrifa::instance::{LocationRef, Size};
use skrifa::{FontRef, MetadataProvider};
use unicode_general_category::{GeneralCategory, get_general_category};

use crate::draw::THICKER;
use crate::fonts::{EMOJI, FaceId, Faces, Family, fonts, is_emoji, is_italic_for_bold};
use crate::hang;
use crate::house::{CODE_SCALE, INDENT_EM, Style as House};
use crate::images::{ImageId, fit};
use crate::kp::{self, INFINITY, Item};
use crate::paragraphs::{Notes, Para, Role};
use crate::short::Short;
use crate::signs;
use crate::tables::{Want, spacing};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SetGlyph {
    pub face: FaceId,
    /// Drawn thicker than it is in `face`: bold, in an italic without one.
    pub thick: bool,
    pub id: u16,
    pub size: f32,
    /// From the line's left edge.
    pub x: f32,
    pub advance: f32,
    /// Baseline shift (footnote numbers), 0 otherwise.
    pub rise: f32,
    /// What it stands for: " " for a space, "\u{ad}" for an added hyphen.
    pub text: Short,
    /// Bytes of the paragraph's drawn text; `None` for a prefix and an
    /// added hyphen.
    pub drawn: Option<Drawn>,
    /// An image's rectangle rather than a character: the image and its
    /// drawn height. `advance` is its width.
    pub image: Option<(ImageId, f32)>,
}

impl SetGlyph {
    /// `drawn`, as a range.
    pub(crate) fn drawn(&self) -> Option<Range<usize>> {
        self.drawn.map(Drawn::range)
    }
}

/// A range of a text, in half the bytes: no text of a paragraph reaches
/// 4 GB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Drawn {
    start: u32,
    end: u32,
}

impl Drawn {
    pub(crate) fn range(self) -> Range<usize> {
        self.start as usize..self.end as usize
    }
}

impl From<Range<usize>> for Drawn {
    fn from(range: Range<usize>) -> Self {
        let short = |at| u32::try_from(at).expect("a paragraph's text fits in u32");
        Self {
            start: short(range.start),
            end: short(range.end),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decoration {
    Underline,
    Strike,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SetLine {
    pub glyphs: Vec<SetGlyph>,
    /// Kind, x0, x1.
    pub decorations: Vec<(Decoration, f32, f32)>,
    /// Destination, x0, x1.
    pub links: Vec<(String, f32, f32)>,
    pub height: f32,
    pub ascent: f32,
}

/// Footnote numbers are set at this share of the size, raised by this
/// share of it.
const NOTE_SCALE: f32 = 0.7;
const NOTE_RISE: f32 = 0.33;
/// A subscript is lowered by this share of the size.
const SUB_DROP: f32 = 0.15;
/// The least room seen between two words in thicker letters, in ems. The
/// spaces of Alegreya Sans are narrow: a third off, as in other text, and
/// such words run together.
const LEAST_BETWEEN_THICK: f32 = 0.125;
/// The marker of an item in a list without numbers.
pub(crate) const BULLET: char = '\u{2022}';
/// The cost of a hyphenation point.
const HYPHEN_PENALTY: i32 = 50;
/// A word shorter than this many characters is not hyphenated.
const MIN_HYPHENATED: usize = 5;
/// The cost of breaking inside a word wider than the measure (R17):
/// more than any ordinary break, below a forbidden one.
const EMERGENCY_PENALTY: i32 = 5000;
/// The slack, per cluster, the breaker sees in such a word in justified
/// text, with 11 pt text.
const EMERGENCY_STRETCH: f32 = 1.0;
/// The stretch at the end of a ragged line, in ems: TeX's `\raggedright`.
const RAGGED_EM: f32 = 2.0;

/// The shaping contexts for one layout pass: keep one and set every
/// paragraph with it, so that parley's caches are shared.
pub(crate) struct Shaper {
    font_cx: FontContext,
    layout_cx: LayoutContext<()>,
    style: House,
    reordered: bool,
    broken_again: bool,
    code_in_block: bool,
}

impl Shaper {
    /// Pocketbook's.
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::with_style(House::pocketbook())
    }

    pub(crate) fn with_style(style: House) -> Self {
        Shaper {
            font_cx: fonts().context(),
            layout_cx: LayoutContext::new(),
            style,
            reordered: false,
            broken_again: false,
            code_in_block: false,
        }
    }

    /// Whether any text so far had parts that parley draws in another order
    /// than the text's, as right-to-left words are: it was once broken into
    /// lines in that order.
    pub(crate) fn reordered(&self) -> bool {
        self.reordered
    }

    /// Whether any text so far was broken at more places than usual, as its
    /// lines were too long or, for the code in them, poor.
    pub(crate) fn broken_again(&self) -> bool {
        self.broken_again
    }

    /// Whether any code block so far had text marked as code of its own, as
    /// `<pre><code>` has: that was once made smaller a second time.
    pub(crate) fn code_in_block(&self) -> bool {
        self.code_in_block
    }

    /// The style it sets by.
    pub(crate) fn style(&self) -> &House {
        &self.style
    }

    /// The lines of a paragraph at the house measure.
    pub(crate) fn set(&mut self, para: &Para, notes: &Notes, lang: hypher::Lang) -> Vec<SetLine> {
        self.set_inset(para, notes, lang, self.style.measure)
    }

    /// The lines of a paragraph in a measure `width` wide: within its
    /// insets, a list item's marker hung before the first.
    fn set_inset(
        &mut self,
        para: &Para,
        notes: &Notes,
        lang: hypher::Lang,
        width: f32,
    ) -> Vec<SetLine> {
        let mut lines = self.set_width(para, notes, lang, para.room(width));
        for line in &mut lines {
            shift(line, para.inset);
        }
        self.hang(para, &mut lines, lang);
        lines
    }

    /// Hangs a list item's markers before the first of its `lines`.
    fn hang(&mut self, para: &Para, lines: &mut [SetLine], lang: hypher::Lang) {
        if let Some(first) = lines.first_mut() {
            first.glyphs.splice(0..0, self.markers(para, lang));
        }
    }

    /// A list item's markers, x from the left of the measure: each its
    /// right edge a marker gap before its inset, but not left of the margin;
    /// at a figure, its baseline where a line of text at the figure's top
    /// has it.
    pub(crate) fn markers(&mut self, para: &Para, lang: hypher::Lang) -> Vec<SetGlyph> {
        let mut hung = Vec::new();
        for (marker, inset) in &para.markers {
            let Some(set) = self.marker_line(marker, lang) else {
                continue;
            };
            let right = set.glyphs.last().map_or(0.0, |g| g.x + g.advance);
            let left = set.glyphs.first().map_or(0.0, |g| g.x);
            let dx = (inset - self.style.marker_gap() - right).max(-left);
            let rise = match para.role {
                Role::Figure { height, .. } => height - set.ascent,
                _ => 0.0,
            };
            hung.extend(set.glyphs.into_iter().map(|g| SetGlyph {
                x: g.x + dx,
                rise: g.rise + rise,
                ..g
            }));
        }
        hung
    }

    /// The lines of a table cell `width` wide, from its left.
    pub(crate) fn set_cell(
        &mut self,
        para: &Para,
        notes: &Notes,
        lang: hypher::Lang,
        width: f32,
    ) -> Vec<SetLine> {
        self.set_width(para, notes, lang, width)
    }

    /// The lines of a paragraph `width` wide, moved `x` to the right: a
    /// table's caption. A list item's marker hangs where it does before
    /// any text.
    pub(crate) fn set_within(
        &mut self,
        para: &Para,
        notes: &Notes,
        lang: hypher::Lang,
        x: f32,
        width: f32,
    ) -> Vec<SetLine> {
        let mut lines = self.set_width(para, notes, lang, width);
        for line in &mut lines {
            shift(line, x);
        }
        self.hang(para, &mut lines, lang);
        lines
    }

    /// How wide a cell would be: its widest word (no hyphenation; a
    /// word ends at a space and after a hyphen or a dash, or the last of
    /// a run of them, that does not start a word after a space or
    /// opening punctuation nor come before closing punctuation: where the
    /// line breaker may break), its widest line unwrapped, and whether it
    /// has such a place to break at.
    pub(crate) fn want(&mut self, para: &Para, notes: &Notes, _lang: hypher::Lang) -> Want {
        let shape = Shape::new(para, notes);
        let layout = self.shape(&shape, para, Face::of(&para.role, &self.style));
        let atoms = atoms_of(&layout, &shape, &para.role, self.style.faces);
        let (mut min, mut max, mut wraps) = (0.0f32, 0.0f32, false);
        for segment in segments(&atoms) {
            let atoms = &atoms[segment];
            let end = atoms
                .iter()
                .rposition(|a| a.kind != Kind::Space)
                .map_or(0, |i| i + 1);
            let start = atoms[..end]
                .iter()
                .position(|a| a.kind != Kind::Space)
                .unwrap_or(end);
            let atoms = &atoms[start..end];
            max = max.max(atoms.iter().map(|a| a.advance).sum());
            // A word: from one place the line breaker may break to the
            // next (a space, or after a hyphen or a dash).
            let mut word = 0.0f32;
            for (n, atom) in atoms.iter().enumerate() {
                if atom.kind == Kind::Space {
                    word = 0.0;
                    wraps = true;
                    continue;
                }
                if breaks_after_dash(&shape.text, atoms, n) {
                    word = 0.0;
                    wraps = true;
                }
                word += atom.advance;
                min = min.max(word);
            }
        }
        Want { min, max, wraps }
    }

    /// The width of a list marker set as body text.
    pub(crate) fn marker_width(&mut self, marker: &str) -> f32 {
        self.marker_line(marker, hypher::Lang::English)
            .and_then(|l| l.glyphs.last().map(|g| g.x + g.advance))
            .unwrap_or(0.0)
    }

    /// A list marker set as body text, from the left of a line.
    fn marker_line(&mut self, marker: &str, lang: hypher::Lang) -> Option<SetLine> {
        let para = Para {
            role: Role::Body { indent: false },
            text: Text::default(),
            prefix: Some(marker.to_string()),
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
        };
        let notes = Notes(HashMap::new());
        self.set_width(&para, &notes, lang, self.style.measure)
            .into_iter()
            .next()
    }

    #[cfg(test)]
    pub(crate) fn set_at(
        &mut self,
        para: &Para,
        notes: &Notes,
        lang: hypher::Lang,
        width: f32,
    ) -> Vec<SetLine> {
        self.set_inset(para, notes, lang, width)
    }

    fn set_width(
        &mut self,
        para: &Para,
        notes: &Notes,
        lang: hypher::Lang,
        width: f32,
    ) -> Vec<SetLine> {
        if let Role::Figure {
            image,
            width: fig_width,
            height: fig_height,
            ..
        } = para.role
        {
            return vec![figure_line(para, image, fig_width, fig_height, width)];
        }
        let face = Face::of(&para.role, &self.style);
        let size = face.size;
        let mut shape = Shape::new(para, notes);
        let layout = self.shape(&shape, para, face);
        let extent = extent(&layout, face.family, self.style.faces, &shape);
        let metrics = match para.role {
            Role::Cell { size, .. } => Metrics::in_box(
                extent,
                size,
                spacing(&self.style, size).leading,
                &self.style,
            ),
            _ => Metrics::of(extent, size, &self.style),
        };
        let mut atoms = atoms_of(&layout, &shape, &para.role, self.style.faces);
        shape.place_stand_ins(&atoms);
        // An image in the line: one glyph at the text's height at most.
        for inline in &shape.inline {
            let at = atoms.binary_search_by_key(&inline.at, |a| a.range.start);
            let Some(atom) = at.ok().map(|n| &mut atoms[n]) else {
                debug_assert!(
                    false,
                    "no atom starts at the inline image's offset {}; it would draw as nothing",
                    inline.at
                );
                continue;
            };
            let (width, height) = fit(inline.natural, (width, metrics.ascent), false);
            atom.advance = width;
            atom.glyphs.clear();
            atom.image = Some((inline.image, height, inline.text.clone()));
        }

        let scripts = |wanted: Style| {
            para.text.styles[..shape.styled]
                .iter()
                .filter(move |s| s.style == wanted)
                .map(|s| shape.pos(s.drawn.start)..shape.pos(s.drawn.end))
        };
        let notes = shape
            .reps
            .iter()
            .filter(|r| r.raised)
            .map(|r| r.shape.clone());
        let ctx = Ctx {
            para,
            shape: &shape,
            size,
            width,
            slack: self.style.scaled(EMERGENCY_STRETCH),
            short_lines: !self.style.is_pocketbook(),
            raised: Spans::covering(notes.chain(scripts(Style::Superscript))),
            lowered: Spans::covering(scripts(Style::Subscript)),
            soft: match para.role {
                Role::Heading(_) | Role::Code => HashSet::new(),
                _ if para.align != Side::Start => HashSet::new(),
                _ => soft_points(&shape, lang),
            },
            broken_again: Cell::new(false),
        };
        let mut lines = Vec::new();
        for (n, segment) in segments(&atoms).into_iter().enumerate() {
            let atoms = &atoms[segment];
            match para.role {
                Role::Code => ctx.set_code(atoms, &mut lines),
                Role::Heading(_) => ctx.set_text(atoms, 0.0, true, &mut lines),
                Role::Body { indent } => {
                    let lead = match indent {
                        _ if n > 0 => 0.0,
                        true => INDENT_EM * size,
                        false => -para.hang,
                    };
                    ctx.set_text(atoms, lead, para.align != Side::Start, &mut lines);
                }
                Role::Caption { .. } | Role::Table(_) => {
                    ctx.set_text(atoms, 0.0, false, &mut lines)
                }
                Role::Cell { .. } => ctx.set_text(atoms, 0.0, true, &mut lines),
                Role::Folio => ctx.set_text(atoms, 0.0, false, &mut lines),
                Role::Figure { .. } => {} // set above
            }
        }
        for line in &mut lines {
            line.height = metrics.height;
            line.ascent = metrics.ascent;
            line.glyphs.shrink_to_fit();
        }
        ctx.decorate(&mut lines);
        self.broken_again |= ctx.broken_again.get();
        lines
    }

    fn shape(&mut self, shape: &Shape, para: &Para, face: Face) -> parley::Layout<()> {
        let Face {
            family,
            size,
            bold,
            italic,
        } = face;
        let faces = self.style.faces;
        let text = shape.text.as_str();
        let mut b = self
            .layout_cx
            .ranged_builder(&mut self.font_cx, text, 1.0, true);
        b.push_default(StyleProperty::FontFamily(FontFamily::from(
            family.stack(faces),
        )));
        b.push_default(StyleProperty::FontSize(size));
        if bold {
            b.push_default(StyleProperty::FontWeight(FontWeight::BOLD));
        }
        if italic {
            b.push_default(StyleProperty::FontStyle(FontStyle::Italic));
        }
        let styles = &para.text.styles[..shape.styled];
        let taken = styles.iter().filter(|s| changes_font(s)).count();
        let room = max_styled().saturating_sub(taken);
        let mut asked = asked(shape, family, faces).take(room).peekable();
        for styled in styles {
            let range = shape.pos(styled.drawn.start)..shape.pos(styled.drawn.end);
            if range.is_empty() {
                continue;
            }
            // In the order of the text, or parley moves the styles after
            // each one along; but after the code it is in, which has a
            // font of its own.
            while let Some(a) = asked.next_if(|a| a.after <= range.start) {
                b.push(StyleProperty::FontFamily(FontFamily::from(a.family)), a.at);
            }
            match styled.style {
                Style::Emphasis | Style::Image { .. } => {
                    b.push(StyleProperty::FontStyle(FontStyle::Italic), range)
                }
                Style::Strong => b.push(StyleProperty::FontWeight(FontWeight::BOLD), range),
                Style::Code => {
                    b.push(
                        StyleProperty::FontFamily(FontFamily::from(Family::Code.stack(faces))),
                        range.clone(),
                    );
                    // A code block has the size of code already.
                    if para.role == Role::Code {
                        self.code_in_block = true;
                    } else {
                        b.push(StyleProperty::FontSize(size * CODE_SCALE), range);
                    }
                }
                Style::FootnoteRef { .. } | Style::Superscript | Style::Subscript => {
                    b.push(StyleProperty::FontSize(size * NOTE_SCALE), range)
                }
                Style::SmallCaps => b.push(
                    StyleProperty::FontFeatures(FontFeatures::from("\"smcp\"")),
                    range,
                ),
                Style::Strikethrough | Style::Link { .. } | Style::TaskBox { .. } => {}
            }
        }
        for a in asked {
            b.push(StyleProperty::FontFamily(FontFamily::from(a.family)), a.at);
        }
        let mut layout = b.build(text);
        debug_assert!(
            layout.styles().len() <= 2 * max_styled() + 2,
            "{} styles of at most {} ranges",
            layout.styles().len(),
            max_styled()
        );
        layout.break_all_lines(None);
        let in_order =
            |l: parley::Line<'_, ()>| l.runs().is_sorted_by_key(|r| r.text_range().start);
        self.reordered |= !layout.lines().all(in_order);
        layout
    }
}

/// A stand-in for drawn text: the shaped string holds `shape` where the
/// drawn text has `drawn`.
struct Replacement {
    drawn: Range<usize>,
    shape: Range<usize>,
    /// Where the glyph that has the whole of `drawn` is: the first that
    /// starts in `shape`. The one before it may reach into `shape`, as `x`
    /// does with a description that starts with a loose accent.
    first: usize,
    /// A footnote's number, set small and raised.
    raised: bool,
}

#[cfg(test)]
thread_local! {
    /// How many times a position was tested against an inline code span.
    static SPAN_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many times anything else was tested against a span or a line of
    /// the paragraph, or a glyph against a style.
    static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many characters were read to find where words may be hyphenated.
    static HYPHEN_CHARS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// What stands in for [`MAX_STYLED`].
    static STYLE_LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_STYLED) };
}

/// How many of `spans`, from the first, `is_before` holds for. It holds
/// for none after one it does not hold for.
fn until<T>(spans: &[T], is_before: impl Fn(&T) -> bool) -> usize {
    spans.partition_point(|span| {
        #[cfg(test)]
        STEPS.set(STEPS.get() + 1);
        is_before(span)
    })
}

/// Stretches of a text: in order, none overlapping another.
#[derive(Default)]
struct Spans(Vec<Range<usize>>);

impl Spans {
    /// Those that `ranges` cover, in any order: a style within another (in
    /// a book) comes before it.
    fn covering(ranges: impl Iterator<Item = Range<usize>>) -> Self {
        let mut spans: Vec<Range<usize>> = ranges.collect();
        spans.sort_by_key(|s| s.start);
        spans.dedup_by(|next, last| {
            let within = next.start < last.end;
            if within {
                last.end = last.end.max(next.end);
            }
            within
        });
        Spans(spans)
    }

    /// The one the position `at` is in.
    fn at(&self, at: usize) -> Option<&Range<usize>> {
        let after = until(&self.0, |s| s.start <= at);
        self.0[..after].last().filter(|s| at < s.end)
    }

    /// Whether one overlaps `range`.
    fn overlap(&self, range: &Range<usize>) -> bool {
        self.0
            .get(until(&self.0, |s| s.end <= range.start))
            .is_some_and(|s| s.start < range.end)
    }
}

/// What is shaped: the prefix, then the drawn text with its stand-ins.
struct Shape {
    text: String,
    prefix: usize,
    reps: Vec<Replacement>,
    /// How many of the paragraph's styles are set, from the first: see
    /// [`set_styles`].
    styled: usize,
    /// The images drawn in the line, each shaped as one object character.
    inline: Vec<Inline>,
    /// The inline code spans, as ranges of `text`.
    code: Spans,
}

/// An image set in the line.
struct Inline {
    /// Its object character, in the shaped string.
    at: usize,
    image: ImageId,
    /// Natural size in points.
    natural: (f32, f32),
    /// What it stands for: its alt text.
    text: String,
}

impl Shape {
    fn new(para: &Para, notes: &Notes) -> Self {
        let drawn = &para.text.string;
        let styled = set_styles(&para.text.styles);
        let mut stand_ins: Vec<(Range<usize>, String, bool)> = Vec::new();
        let mut inline_images: Vec<(usize, ImageId, (f32, f32), String)> = Vec::new();
        let images: HashMap<&Range<usize>, _> = para
            .images
            .iter()
            .map(|(at, image, natural)| (at, (image, natural)))
            .collect();
        for (n, style) in para.text.styles.iter().enumerate() {
            let (text, raised) = match &style.style {
                Style::Image { src, alt, .. } => {
                    match images.get(&style.drawn) {
                        // Drawn: an object character, kept out of the stand-ins.
                        Some(&(image, natural)) => {
                            inline_images.push((
                                style.drawn.start,
                                *image,
                                *natural,
                                stand_in(src, alt),
                            ));
                            continue;
                        }
                        None => (stand_in(src, alt), false),
                    }
                }
                Style::TaskBox { checked } => (
                    (if *checked { "\u{2611}" } else { "\u{2610}" }).to_string(),
                    false,
                ),
                Style::FootnoteRef { label } => (
                    notes
                        .0
                        .get(label)
                        .map_or_else(|| label.clone(), usize::to_string),
                    n < styled,
                ),
                _ => continue,
            };
            stand_ins.push((style.drawn.clone(), text, raised));
        }
        stand_ins.sort_by_key(|s| s.0.start);

        let mut text = para.prefix.clone().unwrap_or_default();
        let prefix = text.len();
        let mut reps = Vec::new();
        let mut at = 0;
        for (range, stand_in, raised) in stand_ins {
            if range.start < at {
                continue; // overlapping: the first wins
            }
            text.push_str(&drawn[at..range.start]);
            let start = text.len();
            text.push_str(&stand_in);
            reps.push(Replacement {
                drawn: range.clone(),
                shape: start..text.len(),
                first: start,
                raised,
            });
            at = range.end;
        }
        text.push_str(&drawn[at..]);
        let mut shape = Shape {
            text,
            prefix,
            reps,
            styled,
            inline: Vec::new(),
            code: Spans::default(),
        };
        shape.code = Spans::covering(
            para.text.styles[..styled]
                .iter()
                .filter(|s| s.style == Style::Code)
                .map(|s| shape.pos(s.drawn.start)..shape.pos(s.drawn.end)),
        );
        // The images drawn in the line are the object characters the
        // text already has.
        shape.inline = inline_images
            .into_iter()
            .map(|(start, image, natural, text)| Inline {
                at: shape.pos(start),
                image,
                natural,
                text,
            })
            .collect();
        shape
    }

    /// The inline code span that `at`, a position in `text`, is in.
    fn code_at(&self, at: usize) -> Option<&Range<usize>> {
        let after = self.code.0.partition_point(|c| {
            #[cfg(test)]
            SPAN_TESTS.set(SPAN_TESTS.get() + 1);
            c.start <= at
        });
        self.code.0[..after].last().filter(|c| at < c.end)
    }

    /// The position in the shaped string of a position in the drawn text.
    fn pos(&self, drawn: usize) -> usize {
        let after = until(&self.reps, |r| r.drawn.end <= drawn);
        match self.reps[..after].last() {
            Some(r) => r.shape.end + (drawn - r.drawn.end),
            None => self.prefix + drawn,
        }
    }

    /// Finds the first of the `atoms` in each stand-in: shaping may have
    /// made its start one with what is before it.
    fn place_stand_ins(&mut self, atoms: &[Atom]) {
        for r in &mut self.reps {
            let n = until(atoms, |a| a.range.start < r.shape.start);
            r.first = atoms.get(n).map_or(r.shape.end, |a| a.range.start);
        }
    }

    /// The drawn text an atom stands for: up to where the next one's
    /// starts, whichever stand-ins it starts, ends or goes over.
    fn drawn(&self, atom: &Range<usize>) -> Option<Range<usize>> {
        if atom.start < self.prefix {
            return None;
        }
        let drawn = |p: usize| {
            let after = until(&self.reps, |r| r.shape.end <= p);
            match self.reps.get(after).filter(|r| r.shape.start <= p) {
                Some(r) if p <= r.first => r.drawn.start,
                Some(r) => r.drawn.end,
                None => match self.reps[..after].last() {
                    Some(r) => r.drawn.end + (p - r.shape.end),
                    None => p - self.prefix,
                },
            }
        };
        let range = drawn(atom.start)..drawn(atom.end);
        // The rest of a stand-in, after the first.
        (!range.is_empty()).then_some(range)
    }
}

/// How many ranges of a paragraph may be styled. Parley panics past 65,536
/// styles, and what it counts is the pieces the ranges cut the text into,
/// each of which can be a new one: with two ends to a range, `n` of them
/// make at most `2n + 1`, however they nest or overlap. The paragraph's
/// own style is one more.
const MAX_STYLED: usize = u16::MAX as usize / 2 - 1;

/// [`MAX_STYLED`], unless a test has set another limit.
fn max_styled() -> usize {
    #[cfg(test)]
    return STYLE_LIMIT.get();
    #[cfg(not(test))]
    MAX_STYLED
}

/// Whether `styled` is a range to parley, which counts towards
/// [`MAX_STYLED`]: see `Shaper::shape`.
fn changes_font(styled: &Styled) -> bool {
    !styled.drawn.is_empty()
        && !matches!(
            styled.style,
            Style::Strikethrough | Style::Link { .. } | Style::TaskBox { .. }
        )
}

/// How many of `styles`, from the first, a paragraph can have set. The
/// text of the others is set as the paragraph's own; their links and
/// lines through the text take nothing of parley, and stay.
fn set_styles(styles: &[Styled]) -> usize {
    let mut ranges = (styles.iter().enumerate()).filter(|(_, s)| changes_font(s));
    ranges.nth(max_styled()).map_or(styles.len(), |(n, _)| n)
}

/// A character that is asked for from one font, whatever the order of the
/// stack.
struct Asked {
    /// The character. Parley takes a cluster's font from its first one.
    at: Range<usize>,
    family: &'static str,
    /// Where it ends, or the inline code it is in.
    after: usize,
}

/// The characters in the text, set in `family`, that the order of the
/// stack would give the wrong font.
fn asked(shape: &Shape, family: Family, faces: Faces) -> impl Iterator<Item = Asked> {
    let text = shape.text.as_str();
    text.char_indices().filter_map(move |(start, c)| {
        let at = start..start + c.len_utf8();
        let keycap = || matches!(c, '0'..='9' | '#' | '*') && makes_a_keycap(&text[at.end..]);
        let emoji = fonts().emoji_first(c).or_else(|| keycap().then_some(EMOJI));
        let selected =
            || matches!(c, ' ' | '0'..='9' | '#' | '*') && only_selected(&text[at.end..]);
        let bullet = (c == BULLET && start < shape.prefix)
            .then(|| faces.bullets())
            .flatten();
        if emoji.is_none() && bullet.is_none() && !selected() {
            return None;
        }
        let code = shape.code_at(start);
        let family = emoji
            .or(bullet)
            .unwrap_or(code.map_or(family, |_| Family::Code).first(faces));
        let after = code.map_or(at.end, |c| c.end);
        Some(Asked { at, family, after })
    })
}

/// Whether variation selectors and joiners, and nothing else, join the
/// character before `rest`. Few text fonts have them, and the emoji font,
/// which has a space and digits too, would be the one with it all.
fn only_selected(rest: &str) -> bool {
    let after = rest.trim_start_matches(|c| matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{200d}'));
    after.len() < rest.len()
        && !after.starts_with(|c| {
            matches!(
                get_general_category(c),
                GeneralCategory::NonspacingMark
                    | GeneralCategory::SpacingMark
                    | GeneralCategory::EnclosingMark
            )
        })
}

/// Whether `rest` makes a keycap of the digit, `#` or `*` before it: perhaps
/// the emoji selector, then the enclosing key. The text fonts have the
/// parts, but their key is wider than the digit and is drawn over the text
/// beside it.
fn makes_a_keycap(rest: &str) -> bool {
    let rest = rest.strip_prefix('\u{fe0f}').unwrap_or(rest);
    rest.starts_with('\u{20e3}')
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Space,
    Newline,
    Other,
}

/// A grapheme cluster as shaped, ligatures merged into one.
struct Atom {
    range: Range<usize>,
    advance: f32,
    kind: Kind,
    face: FaceId,
    thick: bool,
    /// The face that has the box for a character that no font has, if `face`
    /// shows nothing for one.
    boxes: Option<FaceId>,
    font_index: u32,
    size: f32,
    /// Glyph id, offset from the atom's left, advance.
    glyphs: Vec<(u16, f32, f32)>,
    /// An image set in the line: the image, its drawn height and what it
    /// stands for. Its `advance` is its width.
    image: Option<(ImageId, f32, String)>,
}

impl Atom {
    /// How far a space can stretch and shrink. What the thicker letters
    /// beside one reach into does neither, and some is left between them.
    fn give(&self) -> (f32, f32) {
        if !self.thick {
            return (self.advance * 0.5, self.advance / 3.0);
        }
        let seen = self.advance - THICKER * self.size;
        let least = LEAST_BETWEEN_THICK * self.size;
        (seen * 0.5, (seen / 3.0).min((seen - least).max(0.0)))
    }

    /// Sets it at the share `by` of its size.
    fn scale(&mut self, by: f32) {
        self.size *= by;
        self.advance *= by;
        for (_, x, advance) in &mut self.glyphs {
            *x *= by;
            *advance *= by;
        }
    }
}

/// The text of an image with nothing better to read.
pub(crate) const IMAGE_TEXT: &str = "[image]";

/// What an image that is not drawn stands for: its alt text, or
/// [`IMAGE_TEXT`] when it has none worth reading.
fn stand_in(src: &str, alt: &str) -> String {
    readable_alt(src, alt).unwrap_or(IMAGE_TEXT).to_string()
}

/// The alt text of an image, if it has one worth reading: not only the
/// file's name.
pub(crate) fn readable_alt<'a>(src: &str, alt: &'a str) -> Option<&'a str> {
    (!alt.is_empty() && !is_file_stem(alt, src)).then_some(alt)
}

/// The line of a figure: one glyph, the image's rectangle, centred on
/// a measure `measure` wide. Its text is the image's stand-in; a link around it
/// covers the rectangle.
fn figure_line(para: &Para, image: ImageId, width: f32, height: f32, measure: f32) -> SetLine {
    let found = para.text.styles.iter().find_map(|s| match &s.style {
        Style::Image { src, alt, .. } => Some((stand_in(src, alt), s.drawn.clone())),
        _ => None,
    });
    let (text, drawn) = found.map_or((IMAGE_TEXT.to_string(), None), |(t, d)| (t, Some(d)));
    let x = (measure - width) / 2.0;
    let links = para
        .text
        .styles
        .iter()
        .filter_map(|s| match &s.style {
            Style::Link { dest } => Some((dest.clone(), x, x + width)),
            _ => None,
        })
        .collect();
    SetLine {
        links,
        ..image_line(image, x, (width, height), text, drawn)
    }
}

/// A line of one glyph that is an image's rectangle, `x` from the
/// line's left edge, standing for `text` (from `drawn`, if anything).
pub(crate) fn image_line(
    image: ImageId,
    x: f32,
    (width, height): (f32, f32),
    text: String,
    drawn: Option<Range<usize>>,
) -> SetLine {
    SetLine {
        glyphs: vec![image_glyph(image, x, (width, height), text, drawn)],
        decorations: Vec::new(),
        links: Vec::new(),
        height,
        ascent: height,
    }
}

/// A glyph that is an image's rectangle, `x` from the line's left edge,
/// standing for `text` (from `drawn`, if anything).
fn image_glyph(
    image: ImageId,
    x: f32,
    (advance, height): (f32, f32),
    text: String,
    drawn: Option<Range<usize>>,
) -> SetGlyph {
    SetGlyph {
        // No face: an image's glyph draws no outline.
        face: FaceId(0),
        thick: false,
        id: 0,
        size: height,
        x,
        advance,
        rise: 0.0,
        text: text.as_str().into(),
        drawn: drawn.map(Drawn::from),
        image: Some((image, height)),
    }
}

/// Moves a line's content `dx` to the right.
pub(crate) fn shift(line: &mut SetLine, dx: f32) {
    for g in &mut line.glyphs {
        g.x += dx;
    }
    for (_, x0, x1) in &mut line.decorations {
        *x0 += dx;
        *x1 += dx;
    }
    for (_, x0, x1) in &mut line.links {
        *x0 += dx;
        *x1 += dx;
    }
}

/// Whether `alt` is only the name of the image file `src`, without its
/// extension, ignoring case: no description at all. `src` is a URL:
/// its name is compared percent-decoded, cut from its fragment first so
/// that an escaped `#` (`%23`) stays part of the name.
fn is_file_stem(alt: &str, src: &str) -> bool {
    let path = src.split('#').next().unwrap_or_default();
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = percent_decode_str(name).decode_utf8_lossy();
    let name = name.as_ref();
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    alt.to_lowercase() == stem.to_lowercase()
}

fn glyph_id(id: u32) -> u16 {
    u16::try_from(id).unwrap_or(0)
}

/// The atoms of the text, in its order whatever their direction: right-to-left
/// text is broken into lines, read and looked up like any other. It is also
/// drawn from left to right (#456).
fn atoms_of(layout: &parley::Layout<()>, shape: &Shape, role: &Role, faces: Faces) -> Vec<Atom> {
    let text = &shape.text;
    let mut atoms: Vec<Atom> = Vec::new();
    for line in layout.lines() {
        // Parley has them from left to right, but the clusters in each in
        // the text's order.
        let mut runs: Vec<_> = line.runs().collect();
        runs.sort_by_key(|run| run.text_range().start);
        for run in runs {
            let font = run.font();
            let face = fonts().face_of(font.data.data());
            debug_assert!(face.is_some(), "a shaped run uses a bundled face");
            let face = face.unwrap_or(FaceId(0));
            // Headings keep the look they had before text could be set in
            // such a font: Pocketbook has one for them.
            let thick = !matches!(role, Role::Heading(_))
                && run.synthesis().embolden()
                && is_italic_for_bold(face);
            let boxes = fonts().box_for(face, faces, run.font_size());
            // A box is wider than what is there without one; a mark has no
            // width of its own, box or not.
            let box_width = |id: u32, width: f32| match boxes {
                Some((_, wider)) if id == 0 && width > 0.0 => wider,
                _ => width,
            };
            for c in run.clusters() {
                if c.is_ligature_continuation()
                    && let Some(last) = atoms.last_mut()
                {
                    last.range.end = c.text_range().end;
                    last.advance += c.advance();
                    continue;
                }
                let mut pen = 0.0;
                let mut advance = c.advance();
                let mut glyphs: Vec<(u16, f32, f32)> = c
                    .glyphs()
                    .map(|g| {
                        let width = box_width(g.id, g.advance);
                        let at = (glyph_id(g.id), pen + g.x, width);
                        pen += width;
                        advance += width - g.advance;
                        at
                    })
                    .collect();
                // The thicker letters on its sides reach into a space.
                if thick && c.is_space_or_nbsp() {
                    let added = THICKER * run.font_size();
                    advance += added;
                    if let Some(last) = glyphs.last_mut() {
                        last.2 += added;
                    }
                }
                let kind = if c.is_hard_line_break() {
                    Kind::Newline
                } else if c.is_space_or_nbsp() && &text[c.text_range()] != "\u{a0}" {
                    Kind::Space
                } else {
                    Kind::Other
                };
                atoms.push(Atom {
                    range: c.text_range(),
                    advance,
                    kind,
                    face,
                    thick,
                    boxes: boxes.map(|(face, _)| face),
                    font_index: font.index,
                    size: run.font_size(),
                    glyphs,
                    image: None,
                });
            }
        }
    }
    let emoji = atoms.iter_mut().filter(|a| is_emoji(a.face));
    for atom in emoji {
        if *role == Role::Code || shape.code_at(atom.range.start).is_some() {
            atom.scale(fonts().code_emoji);
        }
    }
    atoms
}

/// Whether a line may break before `atoms[n]` because it follows a hard
/// hyphen or an en or em dash, or a run of them, that does not start a
/// word: not after one that follows a space, opening punctuation or the
/// start of the text, as in `--uninstall`, `-5` or `(--yes)` (UAX #14,
/// LB20a), nor after a quote that does, as in `"--yes"` or `»—aside»`.
/// A run breaks only after its last dash, and not before closing
/// punctuation, as in `to—”` or `-)`. The line breaker and
/// `Shaper::want` both ask this, so a cell's narrowest width is what its
/// lines can be.
fn breaks_after_dash(text: &str, atoms: &[Atom], n: usize) -> bool {
    let is_dash = |c: char| matches!(c, '-' | '\u{2013}' | '\u{2014}');
    if n == 0 || atoms[n].kind == Kind::Space || atoms[n - 1].kind == Kind::Space {
        return false;
    }
    // Not inside a run, nor before closing punctuation (LB13, LB19).
    if text[atoms[n].range.start..].starts_with(|c: char| is_dash(c) || closes(c)) {
        return false;
    }
    let mut before = text[..atoms[n].range.start].chars().rev();
    if !before.next().is_some_and(is_dash) {
        return false;
    }
    // What the run follows starts a word: a space, opening punctuation,
    // the start of the text, or a quote that follows one of these (UAX
    // #14, LB15a). Any quote may open or close: Swedish opens with `”`
    // and `»`, German closes with `“` and `«`.
    let opens = |c: char| {
        matches!(
            get_general_category(c),
            GeneralCategory::OpenPunctuation | GeneralCategory::InitialPunctuation
        )
    };
    let quote = |c: char| {
        matches!(c, '"' | '\'')
            || matches!(
                get_general_category(c),
                GeneralCategory::InitialPunctuation | GeneralCategory::FinalPunctuation
            )
    };
    before
        .skip_while(|&c| is_dash(c))
        .find(|&c| !quote(c))
        .is_some_and(|c| !c.is_whitespace() && !opens(c))
}

/// Whether `c` is punctuation that ends what comes before it, so that
/// no line starts with it: closing brackets and quotes (any quote, as
/// UAX #14's LB19 has it), `. , ; : ! ?`, and the marks below, by
/// their UAX #14 class.
fn closes(c: char) -> bool {
    matches!(c, '"' | '\'' | '.' | ',' | ';' | ':' | '!' | '?')
        || matches!(
            c,
            // IN (LB22): leaders and ellipses.
            '\u{2024}'..='\u{2026}' | '\u{22ef}' | '\u{fe19}'
            // EX (LB13): fullwidth, vertical and small `! ?`; Arabic
            // `; ? .` and end-of-text and triple-dot marks.
                | '\u{ff01}' | '\u{ff1f}' | '\u{fe15}' | '\u{fe16}'
                | '\u{fe56}' | '\u{fe57}' | '\u{61b}' | '\u{61d}'..='\u{61f}'
                | '\u{6d4}'
            // NS (LB21): `‼ ‽ ⁇ ⁈ ⁉`; fullwidth, vertical and small `: ;`.
                | '\u{203c}' | '\u{203d}' | '\u{2047}'..='\u{2049}'
                | '\u{ff1a}' | '\u{ff1b}' | '\u{fe13}' | '\u{fe14}'
                | '\u{fe54}' | '\u{fe55}'
            // CL (LB13) with general category Po: ideographic, fullwidth,
            // vertical and small commas and full stops.
                | '\u{3001}' | '\u{3002}' | '\u{ff0c}' | '\u{ff0e}'
                | '\u{fe10}'..='\u{fe12}' | '\u{fe50}'..='\u{fe52}'
        )
        || matches!(
            get_general_category(c),
            GeneralCategory::ClosePunctuation
                | GeneralCategory::FinalPunctuation
                | GeneralCategory::InitialPunctuation
        )
}

/// The runs of atoms between hard line breaks. A final break ends the
/// last line, it does not start another.
fn segments(atoms: &[Atom]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut from = 0;
    for (i, atom) in atoms.iter().enumerate() {
        if atom.kind == Kind::Newline {
            out.push(from..i);
            from = i + 1;
        }
    }
    if from < atoms.len() || out.is_empty() {
        out.push(from..atoms.len());
    }
    out
}

/// The face and size a paragraph is set in.
#[derive(Clone, Copy)]
struct Face {
    family: Family,
    size: f32,
    bold: bool,
    italic: bool,
}

impl Face {
    fn of(role: &Role, style: &House) -> Face {
        let face = |family, size, bold, italic| Face {
            family,
            size,
            bold,
            italic,
        };
        match *role {
            Role::Body { .. } | Role::Caption { .. } | Role::Figure { .. } | Role::Table(_) => {
                face(Family::Body, style.body, false, false)
            }
            Role::Heading(level) => {
                let level = usize::from(level.clamp(1, 6)) - 1;
                face(Family::Heading, style.heading[level], true, false)
            }
            Role::Code => face(Family::Code, style.body * CODE_SCALE, false, false),
            Role::Folio => face(Family::Body, style.folio, false, false),
            Role::Cell { header, size } => face(Family::Body, size, false, header),
        }
    }
}

/// How far a paragraph's fonts reach above and below the baseline, by
/// their own measure: the tallest of its runs. A run of signs from a font
/// its stack has only for those counts as the letters it stands among, so
/// that it moves no baseline. Inline code has a stack of its own.
fn extent(layout: &parley::Layout<()>, family: Family, faces: Faces, shape: &Shape) -> (f32, f32) {
    let (mut ascent, mut descent) = (0.0f32, 0.0f32);
    for run in layout.lines().flat_map(|l| l.runs().collect::<Vec<_>>()) {
        let metrics = run.font_metrics();
        let (above, below) = fonts()
            .face_of(run.font().data.data())
            .filter(|&face| family.only_signs_from(face, faces))
            .and_then(|face| {
                let family = if shape.code_at(run.text_range().start).is_some() {
                    Family::Code
                } else {
                    family
                };
                family
                    .only_signs_from(face, faces)
                    .then(|| fonts().extent(family, faces, run.font_size()))?
            })
            .unwrap_or((metrics.ascent, metrics.descent));
        ascent = ascent.max(above);
        descent = descent.max(below);
    }
    (ascent, descent)
}

struct Metrics {
    height: f32,
    ascent: f32,
}

impl Metrics {
    /// The line box: a multiple of the leading, the text centred in it.
    fn of((mut ascent, mut descent): (f32, f32), size: f32, style: &House) -> Self {
        if ascent + descent == 0.0 {
            (ascent, descent) = (size * 0.8, size * 0.2);
        }
        let height = style.leading * (size / style.leading).ceil().max(1.0);
        Metrics::centred(height, ascent, descent)
    }

    /// The text centred in a line box `height` tall.
    fn in_box(extent: (f32, f32), size: f32, height: f32, style: &House) -> Self {
        let Metrics { ascent, .. } = Metrics::of(extent, size, style);
        let box_of = style.leading * (size / style.leading).ceil().max(1.0);
        Metrics {
            height,
            ascent: ascent - (box_of - height) / 2.0,
        }
    }

    fn centred(height: f32, ascent: f32, descent: f32) -> Self {
        Metrics {
            height,
            ascent: (height - (ascent + descent)) / 2.0 + ascent,
        }
    }
}

/// The adjustment ratios, for prose spaces and for `fixed` ones (in
/// inline code), at which a line's spaces fill `extra` more than at
/// `ratio`: the width its hung edges gained. The prose spaces stretch or
/// shrink first, up to their full stretch or shrink; the code spaces take
/// what is left, and beyond that all spaces alike, so that a prose space
/// never gets more than when code spaces were as any other; or, if they are
/// to stretch `evenly`, by as much as a prose space, not in proportion to
/// their greater width. A line with only code spaces to stretch is `None`,
/// as is one with no space that could. Only spaces that are set count, not
/// the slack an overlong word is judged by.
fn refill(
    line: &[Item],
    fixed: &[bool],
    ratio: f32,
    extra: f32,
    evenly: bool,
) -> Option<(f32, f32)> {
    let (mut width, mut stretch, mut shrink) = (0.0, [0.0; 2], [0.0; 2]);
    let mut widest = [0.0f32; 2];
    for (item, &fixed) in line.iter().zip(fixed) {
        if let Item::Glue {
            width: w,
            stretch: st,
            shrink: sh,
            cluster: Some(_),
        } = *item
        {
            width += w;
            stretch[usize::from(fixed)] += st;
            widest[usize::from(fixed)] = widest[usize::from(fixed)].max(st);
            shrink[usize::from(fixed)] += sh;
        }
    }
    let [prose_stretch, code_stretch] = stretch;
    let [prose_shrink, code_shrink] = shrink;
    let filled = width
        + ratio
            * if ratio >= 0.0 {
                prose_stretch + code_stretch
            } else {
                prose_shrink + code_shrink
            };
    let gap = filled + extra - width;
    if gap >= 0.0 {
        // How much of its stretch a code space takes where a prose one takes
        // all of its own.
        let part = if evenly && code_stretch > 0.0 {
            widest[0] / widest[1]
        } else {
            1.0
        };
        (prose_stretch > 0.0)
            .then(|| share(gap, prose_stretch, code_stretch * part))
            .map(|(p, c)| (p, c * part))
    } else {
        (prose_shrink + code_shrink > 0.0)
            .then(|| share(-gap, prose_shrink, code_shrink))
            .map(|(p, c)| (-p, -c))
    }
}

/// How a gap is shared by prose spaces that can take `prose` of it at
/// ratio 1 and code spaces that can take `code`: the prose ones first,
/// up to ratio 1, the code ones next, then all alike.
fn share(gap: f32, prose: f32, code: f32) -> (f32, f32) {
    if gap <= prose {
        (gap / prose, 0.0)
    } else if gap <= prose + code {
        (1.0, (gap - prose) / code)
    } else {
        let r = gap / (prose + code);
        (r, r)
    }
}

/// The widest space of a line whose prose spaces and `fixed` ones are
/// stretched at these ratios.
fn widest_gap(line: &[Item], fixed: &[bool], (prose, code): (f32, f32)) -> f32 {
    let gaps = line.iter().zip(fixed).filter_map(|(item, &fixed)| {
        let Item::Glue {
            width,
            stretch,
            cluster: Some(_),
            ..
        } = *item
        else {
            return None;
        };
        Some(width + stretch * if fixed { code } else { prose })
    });
    gaps.fold(0.0, f32::max)
}

/// What a line broken at a penalty ends with.
#[derive(Clone, Copy)]
enum LineEnd {
    /// An added hyphen (glyph id, advance) after atom `n`.
    Hyphen(u16, f32, usize),
    /// A break mark after atom `n`, at just any place in a word.
    Mark(usize),
    /// A break mark after atom `n`, at a sign in inline code where the
    /// line may end: it hangs as at any line's end.
    Sign(usize),
}

/// Where a line may also end in text that is broken again: before the atoms
/// here, at a sign in code, each at its cost.
type Signs = HashMap<usize, i32>;

/// A paragraph's text broken into lines.
struct Broken {
    items: Vec<Item>,
    /// What a line broken at each item ends with.
    ends: Vec<Option<LineEnd>>,
    /// Which items are spaces in inline code: the breaker counts them as any
    /// space, but they are set at their own width while the others can fill
    /// the line.
    fixed: Vec<bool>,
    /// As [`kp::breaks`] gives them.
    breaks: Vec<(usize, f32)>,
    /// Which of its lines are left short if it is set as one broken `again`:
    /// a gap in them would be wider than [`WIDEST_GAP`].
    short: Vec<bool>,
    /// How far its lines go past the measure, in all.
    over: f32,
    /// How far its lines are stretched past what is good, in all, and how
    /// many end inside code at just any character.
    poor: f32,
    /// Whether it was broken at more places than usual, or has a line that is
    /// left short.
    again: bool,
}

/// What a line that ends inside code at just any character counts for,
/// beside stretched ones: more than one that is short by most of its width.
const CODE_CUT: f32 = 10.0;
/// How much better other lines must be to be taken, in what [`Broken::poor`]
/// counts.
const BETTER: f32 = 0.5;
/// How far lines are stretched in a paragraph broken again before they may be
/// short: the breaker's tolerance below its widest.
const AGAIN_STRETCH: f32 = 4.0;

/// The widest gap a line is stretched to in a paragraph broken again, in ems
/// of its text; a line that would need a wider one is left short. A matter of
/// taste: the reader who compared pages preferred a line with gaps of 1.34 to
/// a short one, but not one with gaps of 3.
const WIDEST_GAP: f32 = 1.4;

impl Broken {
    /// The items of the line that ends at the break `k`.
    fn line(&self, k: usize) -> Range<usize> {
        let to = self.breaks[k].0;
        let from = k.checked_sub(1).map_or(0, |k| self.breaks[k].0);
        kp::line_start(&self.items, from).min(to)..to
    }

    fn is_better_than(&self, other: &Broken) -> bool {
        self.over + kp::PAST < other.over
            || (self.over <= other.over && self.poor < other.poor - BETTER)
    }
}

/// A break inside a word that has no hyphen to show (R17, and a wrapped
/// code line): a soft hyphen with no width, so that copy and search join
/// the word again. It is drawn as the font's space, which shows nothing.
fn break_mark(atom: &Atom, x: f32) -> Option<SetGlyph> {
    let font = FontRef::from_index(fonts().data(atom.face), atom.font_index).ok()?;
    let id = font.charmap().map(' ')?;
    Some(SetGlyph {
        face: atom.face,
        thick: atom.thick,
        id: glyph_id(id.to_u32()),
        size: atom.size,
        x,
        advance: 0.0,
        rise: 0.0,
        text: "\u{ad}".into(),
        drawn: None,
        image: None,
    })
}

/// Where a line may end at a sign in inline code: before these atoms, and
/// the cost.
fn sign_breaks(shape: &Shape, atoms: &[Atom]) -> Signs {
    let mut out = Signs::new();
    if shape.code.0.is_empty() {
        return out;
    }
    let mut from = 0;
    for end in 0..=atoms.len() {
        if atoms.get(end).is_some_and(|a| a.kind != Kind::Space) {
            continue;
        }
        let word = &atoms[from..end];
        if let (Some(first), Some(last)) = (word.first(), word.last()) {
            let start = first.range.start;
            for (at, cost) in signs::breaks(&shape.text[start..last.range.end]) {
                let at = start + at;
                // The sign and what follows it are both of one code span,
                // and no glyph has parts of both.
                let within = shape.code_at(at).is_some_and(|c| c.start < at);
                if let Ok(n) = word.binary_search_by_key(&at, |a| a.range.start)
                    && within
                {
                    out.insert(from + n, cost);
                }
            }
        }
        from = end + 1;
    }
    out
}

/// The hyphen of a font at a size: its glyph and advance.
fn hyphen_of(atom: &Atom) -> Option<(u16, f32)> {
    let font = FontRef::from_index(fonts().data(atom.face), atom.font_index).ok()?;
    let id = font.charmap().map('-')?;
    let advance = font
        .glyph_metrics(Size::new(atom.size), LocationRef::default())
        .advance_width(id)?;
    Some((glyph_id(id.to_u32()), advance))
}

/// Where a hyphen may go: inside words by hypher's patterns, except
/// in code.
fn soft_points(shape: &Shape, lang: hypher::Lang) -> HashSet<usize> {
    let mut points = HashSet::new();
    let text = &shape.text;
    let code = &shape.code;
    let mut word_start = None;
    for (i, ch) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        #[cfg(test)]
        HYPHEN_CHARS.set(HYPHEN_CHARS.get() + 1);
        if ch.is_alphabetic() {
            word_start.get_or_insert(i);
            continue;
        }
        let Some(start) = word_start.take() else {
            continue;
        };
        let word = &text[start..i];
        let in_code = code.overlap(&(start..i));
        if start < shape.prefix || in_code || word.chars().count() < MIN_HYPHENATED {
            continue;
        }
        let mut at = start;
        let mut syllables = hypher::hyphenate(word, lang).peekable();
        while let Some(syllable) = syllables.next() {
            at += syllable.len();
            if syllables.peek().is_some() {
                points.insert(at);
            }
        }
    }
    points
}

struct Ctx<'a> {
    para: &'a Para,
    shape: &'a Shape,
    /// The paragraph's size, the em of a footnote's rise.
    size: f32,
    width: f32,
    /// `EMERGENCY_STRETCH` at the text size.
    slack: f32,
    /// [`kp::Params::short_lines`].
    short_lines: bool,
    /// Shaped ranges raised as footnote numbers or superscripts.
    raised: Spans,
    /// Shaped ranges lowered as subscripts.
    lowered: Spans,
    /// Where a hyphen may go, in all of the paragraph.
    soft: HashSet<usize>,
    /// Whether any of it was broken at more places than usual.
    broken_again: Cell<bool>,
}

impl Ctx<'_> {
    /// One atom's glyphs at `x`. A space takes the `advance` it was given.
    fn emit(&self, atom: &Atom, x: f32, advance: Option<f32>, out: &mut Vec<SetGlyph>) {
        let text = &self.shape.text[atom.range.clone()];
        let drawn = self.shape.drawn(&atom.range);
        let rise = if self.raised.at(atom.range.start).is_some() {
            NOTE_RISE * self.size
        } else if self.lowered.at(atom.range.start).is_some() {
            -SUB_DROP * self.size
        } else {
            0.0
        };
        if let Some((image, height, stand_in)) = &atom.image {
            out.push(image_glyph(
                *image,
                x,
                (atom.advance, *height),
                stand_in.clone(),
                drawn,
            ));
            return;
        }
        let glyph = |i: usize, id: u16, dx: f32, adv: f32| SetGlyph {
            face: atom.boxes.filter(|_| id == 0).unwrap_or(atom.face),
            thick: atom.thick,
            id,
            size: atom.size,
            x: x + dx,
            advance: adv,
            rise,
            text: if i == 0 {
                text.into()
            } else {
                Short::default()
            },
            drawn: drawn.clone().filter(|_| i == 0).map(Drawn::from),
            image: None,
        };
        if let Some(advance) = advance {
            let id = atom.glyphs.first().map_or(0, |g| g.0);
            out.push(glyph(0, id, 0.0, advance));
        } else if atom.glyphs.is_empty() {
            // Whatever shaping did, the text is kept: as .notdef.
            out.push(glyph(0, 0, 0.0, atom.advance));
        } else {
            // The first with a width has the text: Hebrew has a letter's
            // vowel points before it, with no width and out over the letter,
            // and a place taken from one would leave a gap after the letter
            // before. The others follow it, as its box is to reach over them.
            let glyphs = &atom.glyphs;
            let main = glyphs.iter().position(|g| g.2 > 0.0).unwrap_or(0);
            let others = (0..glyphs.len()).filter(|&i| i != main);
            for (n, i) in std::iter::once(main).chain(others).enumerate() {
                let (id, dx, adv) = glyphs[i];
                out.push(glyph(n, id, dx, adv));
            }
        }
    }

    /// Whether an atom is a space of any kind, a no-break one too.
    fn starts_with_space(&self, atom: &Atom) -> bool {
        self.shape.text[atom.range.start..].starts_with(char::is_whitespace)
    }

    /// The atoms (by index) that continue a word wider than the measure:
    /// the places an emergency break may go. A word also ends before the
    /// atoms that `parts` names, where it may break after a dash or a sign
    /// in code, so such a word breaks anywhere only within a piece wider
    /// than the measure. The first word or piece starts `lead` in (the
    /// paragraph's indent).
    fn overlong_boundaries(
        &self,
        atoms: &[Atom],
        lead: f32,
        parts: impl Fn(usize) -> bool,
    ) -> HashSet<usize> {
        let mut out = HashSet::new();
        let mut from = 0;
        for end in 0..=atoms.len() {
            let space = end < atoms.len() && atoms[end].kind == Kind::Space;
            if end < atoms.len() && !space && !parts(end) {
                continue;
            }
            let width: f32 = atoms[from..end].iter().map(|a| a.advance).sum();
            let lead = if from == 0 { lead } else { 0.0 };
            if lead + width > self.width {
                out.extend(from + 1..end);
            }
            from = if space { end + 1 } else { end };
        }
        out
    }

    /// How far an atom hangs past a line's start and its end: by its first
    /// and its last character. A prefix
    /// (a note's number), an image, an emoji (a keycap starts with a digit,
    /// but isn't shaped as one), a raised or lowered mark (a note
    /// reference, superscript or subscript, which LaTeX sets in a box), a
    /// page number (centred, with no margin to hang into) and a table cell
    /// (its column's edge is no margin) don't hang; nor does anything in
    /// lines that are centred or to the right.
    fn hang_of(&self, atom: &Atom) -> (f32, f32) {
        if atom.image.is_some()
            || is_emoji(atom.face)
            || atom.range.start < self.shape.prefix
            || self.raised.at(atom.range.start).is_some()
            || self.lowered.at(atom.range.start).is_some()
            || matches!(self.para.role, Role::Folio | Role::Cell { .. })
            || self.para.align != Side::Start
        {
            return (0.0, 0.0);
        }
        let text = &self.shape.text[atom.range.clone()];
        let start = text.chars().next().map_or(0.0, |c| hang::shares(c).0);
        let end = text.chars().next_back().map_or(0.0, |c| hang::shares(c).1);
        // Signs shaped as one, as `...` is in the code font, share its width;
        // marks on a letter have none.
        let mark = |c: &char| {
            matches!(
                get_general_category(*c),
                GeneralCategory::NonspacingMark | GeneralCategory::EnclosingMark
            )
        };
        let shared = text.chars().filter(|c| !mark(c)).count().max(1);
        let advance = atom.advance / shared as f32;
        (start * advance, end * advance)
    }

    /// How far a line's first glyph hangs past its start: not after the
    /// paragraph's indent or a list item's marker.
    fn start_hang(&self, atoms: &[Atom], line: &[Item], first_line: bool) -> f32 {
        if first_line && !self.para.markers.is_empty() {
            return 0.0;
        }
        match line.first() {
            Some(Item::Box {
                cluster: Some(n), ..
            }) => self.hang_of(&atoms[*n]).0,
            _ => 0.0,
        }
    }

    /// How far a line's last glyph hangs past its end: the added hyphen if
    /// it has one, nothing at a break at just any place.
    fn end_hang(&self, atoms: &[Atom], line: &[Item], end: Option<LineEnd>) -> f32 {
        match end {
            Some(LineEnd::Hyphen(_, advance, _)) => hang::shares('-').1 * advance,
            Some(LineEnd::Mark(_)) => 0.0,
            Some(LineEnd::Sign(_)) | None => {
                match line.iter().rev().find(|i| matches!(i, Item::Box { .. })) {
                    Some(Item::Box {
                        cluster: Some(n), ..
                    }) => self.hang_of(&atoms[*n]).1,
                    _ => 0.0,
                }
            }
        }
    }

    /// The lines of one run of atoms, broken as usual; or, where a line is
    /// too long or, for the code in it, poor, broken again at more places.
    /// `first` if no line of the paragraph is before them.
    fn broken(&self, atoms: &[Atom], lead: f32, ragged: bool, first: bool) -> Broken {
        let mut usual = self.broken_at(None, atoms, lead, ragged, first);
        if usual.over == 0.0 && (usual.poor == 0.0 || self.shape.code.0.is_empty()) {
            return usual;
        }
        let signs = sign_breaks(self.shape, atoms);
        let again = self.broken_at(Some(&signs), atoms, lead, ragged, first);
        let mut broken = if again.is_better_than(&usual) {
            again
        } else {
            // A line with too wide a gap is short in these too, or its gaps
            // are made even.
            let mut lines = 0..usual.breaks.len() - 1;
            let too_wide = |k| self.is_too_wide(atoms, &usual, k, first, false);
            usual.again = !ragged && lines.any(too_wide);
            usual
        };
        if broken.again && !ragged && !self.shape.code.0.is_empty() {
            self.leave_out_slack(atoms, &mut broken, first);
        }
        broken
    }

    /// Makes the spaces of each line fill all of it. The breaker counts on
    /// the slack in a word wider than the measure too, which isn't set: its
    /// share would be left at the margin, with the spaces widened all the
    /// same. Only once the lines are chosen, as it judges them by the slack.
    fn leave_out_slack(&self, atoms: &[Atom], broken: &mut Broken, first: bool) {
        for k in 0..broken.breaks.len() - 1 {
            let (to, ratio) = broken.breaks[k];
            if ratio <= 0.0 {
                continue;
            }
            let line = &broken.items[broken.line(k)];
            if let Some(own) = kp::ratio_of_set(line, broken.items[to], self.width) {
                broken.breaks[k].1 = own;
                broken.short[k] = self.is_too_wide(atoms, broken, k, first, true);
            }
        }
    }

    /// How the line that ends at the break `k` is stretched to the measure:
    /// how far its start hangs, and the ratios for its prose spaces and for
    /// its code ones, which are stretched as much as the others if `evenly`.
    fn stretched(
        &self,
        atoms: &[Atom],
        broken: &Broken,
        k: usize,
        first: bool,
        evenly: bool,
    ) -> (f32, (f32, f32)) {
        let (to, ratio) = broken.breaks[k];
        let line = &broken.items[broken.line(k)];
        let fixed = &broken.fixed[broken.line(k)];
        // The edge glyphs hang into the margins; the line gains what they
        // hang by, and its spaces fill it again.
        let start_hang = self.start_hang(atoms, line, first && k == 0);
        let end_hang = self.end_hang(atoms, line, broken.ends[to]);
        let hung = refill(line, fixed, ratio, start_hang + end_hang, evenly);
        if let Some(ratios) = hung {
            return (start_hang, ratios);
        }
        // Nothing to stretch: the line stays where it is, or short of the
        // measure when only code could have stretched, its start still hung.
        let in_code = fixed.contains(&true);
        let ratios = refill(line, fixed, ratio, 0.0, evenly).unwrap_or((0.0, 0.0));
        (if in_code { start_hang } else { 0.0 }, ratios)
    }

    /// Whether the line that ends at the break `k` would have a gap wider than
    /// [`WIDEST_GAP`].
    fn is_too_wide(
        &self,
        atoms: &[Atom],
        broken: &Broken,
        k: usize,
        first: bool,
        evenly: bool,
    ) -> bool {
        let (_, ratios) = self.stretched(atoms, broken, k, first, evenly);
        let line = broken.line(k);
        let gap = widest_gap(&broken.items[line.clone()], &broken.fixed[line], ratios);
        gap > WIDEST_GAP * self.size
    }

    /// The best lines of one run of atoms, the first starting `lead` in: with
    /// `signs`, broken again, also after those, and wherever a word wider
    /// than the measure needs it, and a line may be short.
    fn broken_at(
        &self,
        signs: Option<&Signs>,
        atoms: &[Atom],
        lead: f32,
        ragged: bool,
        first: bool,
    ) -> Broken {
        let text = &self.shape.text;
        let again = signs.is_some();
        let sign = |n: usize| signs.and_then(|signs| signs.get(&n).copied());
        let mut items: Vec<Item> = Vec::new();
        let mut ends: Vec<Option<LineEnd>> = Vec::new();
        let mut push = |item: Item, end: Option<LineEnd>| {
            items.push(item);
            ends.push(end);
        };
        if lead != 0.0 {
            push(
                Item::Box {
                    width: lead,
                    cluster: None,
                },
                None,
            );
        }
        // In justified text, a word wider than the measure gets slack
        // throughout, so that a line ending after one of its dashes can be
        // short (a ragged line can be anyway); it breaks anywhere only
        // within a piece between dashes that is too wide.
        let overlong = if ragged {
            HashSet::new()
        } else {
            self.overlong_boundaries(atoms, lead, |_| false)
        };
        // Not after the dash of an arrow, where there are better places.
        let after_dash = |n: usize| {
            breaks_after_dash(text, atoms, n)
                && !(again && text[atoms[n].range.start..].starts_with('>'))
        };
        let parts = |n: usize| after_dash(n) || sign(n).is_some();
        let emergency = self.overlong_boundaries(atoms, lead, parts);
        let anywhere = Item::Penalty {
            width: 0.0,
            penalty: EMERGENCY_PENALTY,
            flagged: false,
        };
        let mut hyphen_cache: HashMap<(u16, u32, u32), Option<(u16, f32)>> = HashMap::new();
        for (n, atom) in atoms.iter().enumerate() {
            if n > 0 && atoms[n - 1].kind != Kind::Space && atom.kind != Kind::Space {
                let previous = &atoms[n - 1];
                let start = atom.range.start;
                // A mark before a no-break space would be kept as text.
                let before_space = self.starts_with_space(atom);
                let mark = (!before_space).then_some(LineEnd::Mark(n - 1));
                if self.soft.contains(&start) {
                    let key = (
                        previous.face.0,
                        previous.font_index,
                        previous.size.to_bits(),
                    );
                    let hyphen = *hyphen_cache
                        .entry(key)
                        .or_insert_with(|| hyphen_of(previous));
                    if let Some((id, advance)) = hyphen {
                        push(
                            Item::Penalty {
                                width: advance,
                                penalty: HYPHEN_PENALTY,
                                flagged: true,
                            },
                            Some(LineEnd::Hyphen(id, advance, n - 1)),
                        );
                    }
                    if again && emergency.contains(&n) {
                        // There may be no room for the hyphen.
                        push(anywhere, mark);
                    }
                } else if after_dash(n) {
                    // In code, a line that ends after its own dash is joined
                    // to the next as it is, whatever is before the dash.
                    let in_code = self.shape.code_at(start).is_some_and(|c| c.start < start);
                    push(
                        Item::Penalty {
                            width: 0.0,
                            penalty: 0,
                            flagged: false,
                        },
                        (in_code && !before_space).then_some(LineEnd::Sign(n - 1)),
                    );
                } else if let Some(penalty) = sign(n) {
                    push(
                        Item::Penalty {
                            width: 0.0,
                            penalty,
                            flagged: false,
                        },
                        Some(LineEnd::Sign(n - 1)),
                    );
                } else if emergency.contains(&n) {
                    // Inside a word wider than the measure: break at any
                    // cluster, at a price no ordinary break comes near.
                    push(anywhere, mark);
                }
                if overlong.contains(&n) {
                    // Slack for the breaker to judge such a line by; it is
                    // not set (a glue with no cluster adds no space). Not
                    // a break of its own, as a glue right after a box is.
                    push(
                        Item::Penalty {
                            width: 0.0,
                            penalty: INFINITY,
                            flagged: false,
                        },
                        None,
                    );
                    push(
                        Item::Glue {
                            width: 0.0,
                            stretch: self.slack,
                            shrink: 0.0,
                            cluster: None,
                        },
                        None,
                    );
                }
            }
            let item = if atom.kind == Kind::Space {
                let (stretch, shrink) = atom.give();
                Item::Glue {
                    width: atom.advance,
                    stretch,
                    shrink,
                    cluster: Some(n),
                }
            } else {
                Item::Box {
                    width: atom.advance,
                    cluster: Some(n),
                }
            };
            push(item, None);
        }
        push(
            Item::Penalty {
                width: 0.0,
                penalty: INFINITY,
                flagged: false,
            },
            None,
        );
        push(
            Item::Glue {
                width: 0.0,
                stretch: 10_000.0,
                shrink: 0.0,
                cluster: None,
            },
            None,
        );
        push(
            Item::Penalty {
                width: 0.0,
                penalty: -INFINITY,
                flagged: true,
            },
            None,
        );

        let params = kp::Params {
            // At least a twentieth of the measure, so that the breaker's
            // widest tolerance takes a line however short, and a line
            // overflows only when it cannot be broken.
            right_stretch: if ragged {
                (RAGGED_EM * self.size).max(self.width / kp::LOOSEST)
            } else if again {
                self.width / kp::LOOSEST
            } else {
                0.0
            },
            short_lines: self.short_lines,
            own_stretch: if again && !ragged {
                AGAIN_STRETCH
            } else {
                kp::LOOSEST
            },
            ..kp::Params::default()
        };
        let breaks = kp::breaks(&items, self.width, &params);
        let code = &self.shape.code;
        let is_fixed = |item: &Item| match *item {
            Item::Glue {
                cluster: Some(n), ..
            } => {
                let r = &atoms[n].range;
                code.at(r.start).is_some_and(|c| r.end <= c.end)
            }
            _ => false,
        };
        let mut broken = Broken {
            fixed: items.iter().map(is_fixed).collect(),
            short: vec![false; breaks.len()],
            items,
            ends,
            breaks,
            over: 0.0,
            poor: 0.0,
            again,
        };
        // Ragged lines are not stretched, nor is the last.
        if !ragged {
            for k in 0..broken.breaks.len() - 1 {
                broken.short[k] = self.is_too_wide(atoms, &broken, k, first, true);
            }
        }
        let Broken {
            items,
            ends,
            breaks,
            short,
            ..
        } = &broken;
        let flaws = kp::flaws(items, breaks, self.width, &params, short);
        let in_code = |n: usize| self.shape.code_at(atoms[n].range.start).is_some();
        let cut =
            |&&(to, _): &&(usize, f32)| matches!(ends[to], Some(LineEnd::Mark(n)) if in_code(n));
        let cuts = breaks.iter().filter(cut).count();
        let loose = if ragged { 0.0 } else { flaws.loose };
        broken.over = flaws.over;
        broken.poor = loose + CODE_CUT * cuts as f32;
        broken
    }

    /// Justified (or ragged) Knuth–Plass lines of one run of atoms, the
    /// first `lead` further in than the others.
    fn set_text(&self, atoms: &[Atom], lead: f32, ragged: bool, lines: &mut Vec<SetLine>) {
        // Trailing spaces hang: they are set, with no width, after the
        // last word.
        let end = atoms
            .iter()
            .rposition(|a| a.kind != Kind::Space)
            .map_or(0, |i| i + 1);
        let first = lines.is_empty();
        let broken = self.broken(&atoms[..end], lead, ragged, first);
        let Broken {
            items,
            ends,
            breaks,
            again,
            ..
        } = &broken;
        if *again {
            self.broken_again.set(true);
        }
        for (k, &(to, ratio)) in breaks.iter().enumerate() {
            let last = k + 1 == breaks.len();
            // A last or ragged line is not stretched, nor one much too
            // short in a paragraph broken again; shrinking is allowed
            // so that it still fits.
            let unstretched = last || ragged || *again && broken.short[k];
            let line = &items[broken.line(k)];
            let line_fixed = &broken.fixed[broken.line(k)];
            // The ratio for the line's prose spaces and for its code ones.
            let (start_hang, (ratio, code_ratio)) = if unstretched {
                let ratio = ratio.min(0.0);
                let hang = self.start_hang(atoms, line, first && k == 0);
                (hang, (ratio, ratio))
            } else {
                self.stretched(atoms, &broken, k, first, *again)
            };
            let mut glyphs = Vec::new();
            let mut x = -start_hang;
            for (item, &fixed) in line.iter().zip(line_fixed) {
                let ratio = if fixed { code_ratio } else { ratio };
                match *item {
                    Item::Box { width, cluster } => {
                        if let Some(n) = cluster {
                            self.emit(&atoms[n], x, None, &mut glyphs);
                        }
                        x += width;
                    }
                    Item::Glue {
                        width,
                        stretch,
                        shrink,
                        cluster,
                    } => {
                        let width = width + ratio * if ratio >= 0.0 { stretch } else { shrink };
                        if let Some(n) = cluster {
                            self.emit(&atoms[n], x, Some(width), &mut glyphs);
                            x += width;
                        }
                    }
                    Item::Penalty { .. } => {}
                }
            }
            match ends.get(to).copied().flatten() {
                Some(LineEnd::Hyphen(id, advance, n)) => {
                    let at = &atoms[n];
                    glyphs.push(SetGlyph {
                        face: at.face,
                        thick: at.thick,
                        id,
                        size: at.size,
                        x,
                        advance,
                        rise: 0.0,
                        text: "\u{ad}".into(),
                        drawn: None,
                        image: None,
                    });
                }
                Some(LineEnd::Mark(n) | LineEnd::Sign(n)) => {
                    glyphs.extend(break_mark(&atoms[n], x));
                }
                None => {}
            }
            // The spaces the break swallowed hang at the end of the line.
            let next = kp::line_start(items, to).max(to);
            for item in &items[to..next.min(items.len())] {
                if let Item::Glue {
                    cluster: Some(n), ..
                } = item
                {
                    self.emit(&atoms[*n], x, Some(0.0), &mut glyphs);
                }
            }
            if last {
                for atom in &atoms[end..] {
                    self.emit(atom, x, Some(0.0), &mut glyphs);
                }
            }
            let mut line = SetLine {
                glyphs,
                ..SetLine::default()
            };
            let over = (self.width - x).max(0.0);
            match self.para.align {
                Side::Start => {}
                Side::Center => shift(&mut line, over / 2.0),
                Side::Right => shift(&mut line, over),
            }
            lines.push(line);
        }
    }

    /// Code: the line as it is, wrapped at any character when too long.
    fn set_code(&self, atoms: &[Atom], lines: &mut Vec<SetLine>) {
        let mut glyphs = Vec::new();
        let mut x = 0.0;
        for (n, atom) in atoms.iter().enumerate() {
            if x > 0.0 && x + atom.advance > self.width + 0.01 {
                // Copy joins the line to the next, unless the next starts
                // with a space (a mark there would be kept as text).
                if !self.starts_with_space(atom) {
                    glyphs.extend(break_mark(&atoms[n - 1], x));
                }
                lines.push(SetLine {
                    glyphs: std::mem::take(&mut glyphs),
                    ..SetLine::default()
                });
                x = 0.0;
            }
            self.emit(atom, x, None, &mut glyphs);
            x += atom.advance;
        }
        lines.push(SetLine {
            glyphs,
            ..SetLine::default()
        });
    }

    /// Underlines, strike-throughs and link areas over the lines' glyphs.
    fn decorate(&self, lines: &mut [SetLine]) {
        // Where the glyphs with a source start in it, and their lines, in
        // the text's order.
        let at: Vec<(usize, usize)> = lines
            .iter()
            .enumerate()
            .flat_map(|(n, line)| {
                let drawn = line.glyphs.iter().filter_map(SetGlyph::drawn);
                drawn.map(move |d| (d.start, n))
            })
            .collect();
        debug_assert!(at.is_sorted(), "glyphs are in the text's order");
        for styled in &self.para.text.styles {
            let kinds: &[Decoration] = match styled.style {
                Style::Strikethrough => &[Decoration::Strike],
                Style::Link { .. } => &[Decoration::Underline],
                Style::FootnoteRef { .. } => &[],
                // Superscript and subscript carry no link or decoration.
                _ => continue,
            };
            let from = until(&at, |g| g.0 < styled.drawn.start);
            let to = until(&at, |g| g.0 <= styled.drawn.end);
            let mut on: Vec<usize> = (at.get(from..to).into_iter().flatten())
                .map(|g| g.1)
                .collect();
            on.dedup();
            for n in on {
                self.decorate_line(&mut lines[n], styled, kinds);
            }
        }
    }

    /// Adds what `styled` draws on `line`, `kinds` and its link, if it has
    /// glyphs there.
    fn decorate_line(&self, line: &mut SetLine, styled: &Styled, kinds: &[Decoration]) {
        let mut extent: Option<(f32, f32)> = None;
        // The source end of the last glyph with a source.
        let mut before: Option<usize> = None;
        for g in &line.glyphs {
            #[cfg(test)]
            STEPS.set(STEPS.get() + 1);
            // An added hyphen (no source) belongs to the style when an
            // earlier glyph on the line is in it (sources run forward,
            // so the glyph before the hyphen is too) and the style goes
            // on past the break.
            let inside = match g.drawn() {
                Some(d) => {
                    before = Some(d.end);
                    d.start >= styled.drawn.start && d.end <= styled.drawn.end
                }
                None => {
                    g.text == "\u{ad}"
                        && extent.is_some()
                        && before.is_some_and(|b| b < styled.drawn.end)
                }
            };
            if inside {
                let (x0, x1) = extent.unwrap_or((g.x, g.x + g.advance));
                extent = Some((x0.min(g.x), x1.max(g.x + g.advance)));
            }
        }
        let Some((x0, x1)) = extent else { return };
        for &kind in kinds {
            line.decorations.push((kind, x0, x1));
        }
        match &styled.style {
            Style::Link { dest } => line.links.push((dest.clone(), x0, x1)),
            // A footnote's name starts with '^', which no heading
            // slug has.
            Style::FootnoteRef { label } => line.links.push((format!("#^{label}"), x0, x1)),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::house::{BODY, CODE_SCALE, MARKER_GAP, MEASURE};
    use crate::images::ImageId;
    use crate::paragraphs::{no_images, paragraphs};
    use hypher::Lang;
    use noido_blocks::markdown::parse;

    #[test]
    fn a_glyph_in_a_line_takes_at_most_64_bytes() {
        let size = size_of::<SetGlyph>();
        assert!(size <= 64, "{size}");
    }

    #[test]
    fn an_image_line_is_one_glyph_the_image_s_rectangle() {
        let line = image_line(
            ImageId::test(3),
            5.0,
            (40.0, 60.0),
            "Bild ä".to_string(),
            Some(2..9),
        );
        assert_eq!(line.glyphs.len(), 1);
        let g = &line.glyphs[0];
        assert_eq!((g.x, g.advance, g.size), (5.0, 40.0, 60.0));
        assert_eq!(g.text, "Bild ä");
        assert_eq!(g.drawn(), Some(2..9));
        assert_eq!(g.image, Some((ImageId::test(3), 60.0)));
        assert_eq!((line.height, line.ascent), (60.0, 60.0));
        assert!(line.links.is_empty() && line.decorations.is_empty());
    }

    const LONG: &str = "The quick brown fox jumps over the lazy dog while the information \
        age continues to produce documentation about internationalization and \
        representation, which nobody reads completely; nevertheless, typographers \
        insist that wonderfully even paragraphs matter, because readers notice \
        rivers of white space even when they cannot name them. A second sentence \
        follows, with enough words to fill several lines of a narrow page, and a \
        third one finishes the thought about extraordinarily careful line breaking.";

    fn set_md(md: &str) -> Vec<SetLine> {
        let (paras, notes) = paragraphs(&parse(md), &mut no_images, &mut Shaper::new());
        Shaper::new().set(&paras[0], &notes, Lang::English)
    }

    fn set_md_at(md: &str, width: f32) -> Vec<SetLine> {
        let (paras, notes) = paragraphs(&parse(md), &mut no_images, &mut Shaper::new());
        Shaper::new().set_at(&paras[0], &notes, Lang::English, width)
    }

    fn text_of(line: &SetLine) -> String {
        line.glyphs.iter().map(|g| g.text.as_str()).collect()
    }

    fn end_of(line: &SetLine) -> f32 {
        let g = line.glyphs.last().expect("a glyph");
        g.x + g.advance
    }

    /// A line's glyphs without the spaces a break swallowed (set with no
    /// width after the last word).
    fn ink(line: &SetLine) -> Vec<&SetGlyph> {
        let end = line
            .glyphs
            .iter()
            .rposition(|g| !(g.text == " " && g.advance == 0.0))
            .map_or(0, |i| i + 1);
        line.glyphs[..end].iter().collect()
    }

    /// Where a line's ink ends, less what its last glyph hangs by: even
    /// where it was not hung, so the bound is looser by up to one hang.
    fn edge_of(line: &SetLine) -> f32 {
        let ink = ink(line);
        let last = ink[ink.len() - 1];
        last.x + last.advance - end_hang(last)
    }

    /// How far a glyph at a line's start hangs into the margin: a raised
    /// or lowered mark doesn't hang.
    fn start_hang(g: &SetGlyph) -> f32 {
        if g.rise != 0.0 {
            return 0.0;
        }
        g.text
            .chars()
            .next()
            .map_or(0.0, |c| crate::hang::shares(c).0 * g.advance)
    }

    /// How far a glyph at a line's end hangs into the margin; an added
    /// hyphen is the hyphen it shows; a raised or lowered mark doesn't
    /// hang.
    fn end_hang(g: &SetGlyph) -> f32 {
        if g.rise != 0.0 {
            return 0.0;
        }
        let c = if g.text == "\u{ad}" {
            Some('-')
        } else {
            g.text.chars().next_back()
        };
        c.map_or(0.0, |c| crate::hang::shares(c).1 * g.advance)
    }

    #[test]
    fn a_long_paragraph_is_justified_to_the_measure_its_edges_hung() {
        let lines = set_md(LONG);
        assert!(lines.len() > 3);
        for line in &lines[..lines.len() - 1] {
            let ink = ink(line);
            let last = ink[ink.len() - 1];
            assert!(
                (last.x + last.advance - end_hang(last) - MEASURE).abs() < 0.05,
                "{}: {}",
                text_of(line),
                end_of(line)
            );
        }
        assert!(end_of(lines.last().unwrap()) < MEASURE);
    }

    #[test]
    fn justified_lines_hang_their_edge_glyphs_by_microtypes_shares() {
        let mut ends = HashSet::new();
        for width in (150..=330).step_by(15) {
            let width = width as f32;
            let lines = set_md_at(LONG, width);
            for line in &lines[..lines.len() - 1] {
                let ink = ink(line);
                let (first, last) = (ink[0], ink[ink.len() - 1]);
                assert!(
                    (first.x + start_hang(first)).abs() < 0.05,
                    "at {width}, {}: starts at {}",
                    text_of(line),
                    first.x
                );
                let right = last.x + last.advance - end_hang(last);
                assert!(
                    (right - width).abs() < 0.05,
                    "at {width}, {}: ends at {right}",
                    text_of(line)
                );
                ends.insert(last.text.to_string());
            }
        }
        // The cases that matter were seen: a comma, a semicolon, an added
        // hyphen and a plain letter at a line's end (a full stop, in
        // `edge_glyphs_hang_by_microtypes_amounts`).
        for want in [",", ";", "\u{ad}"] {
            assert!(
                ends.iter().any(|t| t.ends_with(want)),
                "{want:?} in {ends:?}"
            );
        }
        assert!(ends.iter().any(|t| t.ends_with('e') || t.ends_with('s')));
    }

    #[test]
    fn edge_glyphs_hang_by_microtypes_amounts() {
        // Every line starts and ends with the same characters (the words
        // are too short to hyphenate): the amounts are checked as numbers,
        // not only against the table.
        for (words, first_text, start, last_text, end) in [
            ("(one. (two. (six. (ten. ", "(", 0.1, ".", 0.7),
            ("(one, (two, (six, (ten, ", "(", 0.1, ",", 0.5),
            (
                "\u{201c}one\u{201d} \u{201c}two\u{201d} \u{201c}six\u{201d} ",
                "\u{201c}",
                0.3,
                "\u{201d}",
                0.3,
            ),
        ] {
            let lines = set_md_at(&words.repeat(8), 150.0);
            assert!(lines.len() > 3);
            for line in &lines[..lines.len() - 1] {
                let ink = ink(line);
                let (first, last) = (ink[0], ink[ink.len() - 1]);
                assert_eq!(first.text, first_text, "{}", text_of(line));
                assert!(near(first.x, -start * first.advance), "{}", first.x);
                assert_eq!(last.text, last_text, "{}", text_of(line));
                assert!(near(last.x + last.advance, 150.0 + end * last.advance));
            }
        }
    }

    #[test]
    fn an_added_hyphen_hangs_by_half_its_width() {
        let lines = set_md_at(LONG, 150.0);
        let mut seen = 0;
        for line in &lines[..lines.len() - 1] {
            let last = *ink(line).last().unwrap();
            if last.text == "\u{ad}" {
                seen += 1;
                assert!(near(last.x + last.advance, 150.0 + 0.5 * last.advance));
            }
        }
        assert!(seen > 0, "{lines:#?}");
    }

    #[test]
    fn an_image_at_a_lines_edge_does_not_hang() {
        // Lines of images alone; their stand-in starts and ends with
        // characters that would hang.
        let md = "![(a.](i.png) ".repeat(30);
        let mut resolve =
            |_: &str, _: Option<u32>, _: Option<u32>| Some((ImageId::test(0), (8.0, 8.0)));
        let (paras, notes) = paragraphs(&parse(&md), &mut resolve, &mut Shaper::new());
        let lines = Shaper::new().set_at(&paras[0], &notes, Lang::English, 100.0);
        assert!(lines.len() > 2, "{lines:#?}");
        for line in &lines[..lines.len() - 1] {
            let ink = ink(line);
            let (first, last) = (ink[0], ink[ink.len() - 1]);
            assert!(first.image.is_some() && last.image.is_some());
            assert!(near(first.x, 0.0), "{}", first.x);
            assert!(near(last.x + last.advance, 100.0));
        }
    }

    #[test]
    fn hanging_moves_no_line_break() {
        let url = "See https://example.org/a/very/long/path/that/never/ends/and/keeps/going/\
                   on/and/on/until/it/is/far/wider/than/any/measure (a) \u{201c}b\u{201d}.";
        let drawn = |lines: &[SetLine]| -> Vec<Vec<Option<Range<usize>>>> {
            lines
                .iter()
                .map(|l| l.glyphs.iter().map(|g| g.drawn()).collect())
                .collect()
        };
        let mut moved = 0;
        for text in [LONG, url] {
            for width in (100..=400).step_by(25) {
                let width = width as f32;
                let hung = set_md_at(text, width);
                crate::hang::OFF.set(true);
                let plain = set_md_at(text, width);
                crate::hang::OFF.set(false);
                assert_eq!(drawn(&hung), drawn(&plain), "at {width}");
                moved += usize::from(hung != plain);
            }
        }
        // The comparison is between two settings, not one twice.
        assert!(moved > 10, "{moved}");
    }

    #[test]
    fn a_last_line_hangs_only_at_its_start_and_keeps_its_spaces() {
        let lines = set_md("(alpha) beta.");
        assert_eq!(lines.len(), 1);
        let g = &lines[0].glyphs;
        assert!(near(g[0].x, -0.1 * g[0].advance), "{}", g[0].x);
        let space = |lines: &[SetLine]| {
            lines[0]
                .glyphs
                .iter()
                .find(|g| g.text == " ")
                .expect("a space")
                .advance
        };
        assert!(near(space(&lines), space(&set_md("alpha beta"))));
    }

    #[test]
    fn an_indented_first_line_does_not_hang() {
        let (paras, notes) = paragraphs(
            &parse("One.\n\n(Two) words here.\n"),
            &mut no_images,
            &mut Shaper::new(),
        );
        let lines = Shaper::new().set(&paras[1], &notes, Lang::English);
        assert!(
            near(lines[0].glyphs[0].x, INDENT_EM * BODY),
            "{}",
            lines[0].glyphs[0].x
        );
    }

    #[test]
    fn a_note_number_and_the_text_after_a_marker_do_not_hang() {
        let (paras, notes) = paragraphs(
            &parse("A[^x].\n\n[^x]: (Note).\n"),
            &mut no_images,
            &mut Shaper::new(),
        );
        let lines = Shaper::new().set(&paras[1], &notes, Lang::English);
        assert!(near(lines[0].glyphs[0].x, 0.0), "{}", lines[0].glyphs[0].x);

        let (paras, notes) = paragraphs(
            &parse("- (Item) here.\n"),
            &mut no_images,
            &mut Shaper::new(),
        );
        let inset = paras[0].inset;
        let lines = Shaper::new().set(&paras[0], &notes, Lang::English);
        let text = lines[0].glyphs.iter().find(|g| g.drawn.is_some()).unwrap();
        assert_eq!(text.text, "(");
        assert!(near(text.x, inset), "{} against {inset}", text.x);
        // Nor does the marker itself.
        let marker = marker_of(&lines[0]);
        assert!(near(marker[0].x, 0.0));
    }

    /// Thirty words set to a measure of 100, each with one-character
    /// marks in the given style at the given offsets.
    fn set_scripted(word: &str, at: &[usize], style: Style) -> Vec<SetLine> {
        use noido_blocks::{Styled, Text};
        let mut text = Text::default();
        let mut styles = Vec::new();
        for n in 0..30 {
            let start = n * word.len();
            text.push(word, start..start + word.len());
            for i in at.iter().map(|i| start + i) {
                styles.push(Styled {
                    style: style.clone(),
                    drawn: i..i + 1,
                    span: i..i + 1,
                });
            }
        }
        text.styles = styles;
        let para = Para {
            role: Role::Body { indent: false },
            text,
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
        };
        let notes = Notes(std::collections::HashMap::new());
        let lines = Shaper::new().set_at(&para, &notes, Lang::English, 100.0);
        assert!(lines.len() > 2, "{lines:#?}");
        lines
    }

    const SENTENCE: &str = "\u{201c}Internationalization, representation; extraordinarily good \
        documentation, typographers wonderfully making many lines of this.\u{201d}";

    /// The lines of a body paragraph, `inset` in from both sides.
    fn aligned(text: &str, align: Side, hang: f32, inset: f32) -> Vec<SetLine> {
        let mut t = noido_blocks::Text::default();
        for (n, line) in text.split_inclusive('\n').enumerate() {
            // A line break has no character in the source.
            let from = n * 1000;
            t.push(
                line.trim_end(),
                from..from + line.trim_end().chars().count(),
            );
            if line.ends_with('\n') {
                let end = from + line.trim_end().chars().count();
                t.push("\n", end..end);
            }
        }
        let (paras, notes) = paragraphs(&parse("x\n"), &mut no_images, &mut Shaper::new());
        let para = Para {
            text: t,
            align,
            hang,
            inset,
            inset_right: inset,
            ..paras[0].clone()
        };
        Shaper::new().set_at(&para, &notes, Lang::English, 200.0)
    }

    /// Where a line's drawn glyphs start and end.
    fn extent(line: &SetLine) -> (f32, f32) {
        let ink = ink(line);
        let last = ink[ink.len() - 1];
        (ink[0].x, last.x + last.advance)
    }

    #[test]
    fn centred_lines_have_the_same_space_on_both_sides() {
        for text in [SENTENCE, "One\ntwo, longer\nthree"] {
            for inset in [0.0, 16.5] {
                let lines = aligned(text, Side::Center, 0.0, inset);
                assert!(lines.len() > 2, "{lines:#?}");
                for line in &lines {
                    let (left, right) = extent(line);
                    assert!((left - (200.0 - right)).abs() < 0.1, "{left} {right}");
                    assert!(left >= inset - 0.1);
                }
            }
        }
    }

    #[test]
    fn right_aligned_lines_end_at_the_measure() {
        let lines = aligned(SENTENCE, Side::Right, 0.0, 10.0);
        assert!(lines.len() > 2);
        for line in &lines {
            assert!((extent(line).1 - 190.0).abs() < 0.1, "{}", text_of(line));
        }
    }

    #[test]
    fn aligned_lines_are_not_hyphenated_or_stretched() {
        let space = |lines: &[SetLine]| -> Vec<f32> {
            let spaces = lines.iter().flat_map(|l| &l.glyphs);
            spaces
                .filter(|g| g.text == " " && g.advance > 0.0)
                .map(|g| g.advance)
                .collect()
        };
        let natural = space(&aligned("a b", Side::Start, 0.0, 0.0))[0];
        for align in [Side::Center, Side::Right] {
            let lines = aligned(SENTENCE, align, 0.0, 0.0);
            assert!(space(&lines).iter().all(|s| *s <= natural + 1e-3));
            assert!(
                !lines
                    .iter()
                    .any(|l| l.glyphs.iter().any(|g| g.text == "\u{ad}"))
            );
        }
    }

    #[test]
    fn a_hanging_first_line_starts_left_of_the_others() {
        let text = SENTENCE.trim_start_matches('\u{201c}');
        let lines = aligned(text, Side::Start, 16.5, 16.5);
        assert!(lines.len() > 2);
        assert!(near(extent(&lines[0]).0, 0.0), "{}", extent(&lines[0]).0);
        for line in &lines[1..] {
            // But for what a sign hangs.
            assert!((extent(line).0 - 16.5).abs() < 1.0, "{}", text_of(line));
        }
        for line in &lines[..lines.len() - 1] {
            let right = extent(line).1;
            assert!((right - 183.5).abs() < 4.0, "{}: {right}", text_of(line));
        }
    }

    #[test]
    fn small_caps_change_the_small_letters_alone() {
        let glyphs = |styles: &[Style]| {
            let mut text = noido_blocks::Text::default();
            text.push("Abc", 0..3);
            text.styles = (styles.iter())
                .map(|style| Styled {
                    style: style.clone(),
                    drawn: 0..3,
                    span: 0..3,
                })
                .collect();
            let (paras, notes) = paragraphs(&parse("x\n"), &mut no_images, &mut Shaper::new());
            let para = Para {
                text,
                ..paras[0].clone()
            };
            let lines = Shaper::new().set(&para, &notes, Lang::English);
            lines[0].glyphs.iter().map(|g| g.id).collect::<Vec<_>>()
        };
        let (plain, caps) = (glyphs(&[]), glyphs(&[Style::SmallCaps]));
        assert_eq!(plain.len(), 3);
        assert_eq!(plain[0], caps[0]);
        assert!(plain[1] != caps[1] && plain[2] != caps[2], "{caps:?}");
        // The code font has none.
        assert_eq!(
            glyphs(&[Style::Code]),
            glyphs(&[Style::Code, Style::SmallCaps])
        );
    }

    #[test]
    fn a_raised_mark_at_a_lines_edge_does_not_hang() {
        let set = |word: &str, raised: &[usize]| set_scripted(word, raised, Style::Superscript);

        // Words that start and end with a superscript 7, a character that
        // hangs on both sides when it is not raised.
        let lines = set("7ab7 ", &[0, 3]);
        for line in &lines[..lines.len() - 1] {
            let ink = ink(line);
            let (first, last) = (ink[0], ink[ink.len() - 1]);
            assert!(first.text == "7" && first.rise > 0.0, "{}", text_of(line));
            assert!(last.text == "7" && last.rise > 0.0, "{}", text_of(line));
            assert!(
                near(first.x, 0.0),
                "{}: starts at {}",
                text_of(line),
                first.x
            );
            let right = last.x + last.advance;
            assert!(near(right, 100.0), "{}: ends at {right}", text_of(line));
        }

        // A full stop before a raised mark at a line's end doesn't hang
        // either (as with microtype, where the mark is a box): the mark
        // ends at the measure and the stop stays before it.
        let lines = set("ab.7 ", &[3]);
        for line in &lines[..lines.len() - 1] {
            let ink = ink(line);
            let (stop, last) = (ink[ink.len() - 2], ink[ink.len() - 1]);
            assert!(last.text == "7" && last.rise > 0.0, "{}", text_of(line));
            assert_eq!(stop.text, ".", "{}", text_of(line));
            let right = last.x + last.advance;
            assert!(near(right, 100.0), "{}: ends at {right}", text_of(line));
            assert!(
                stop.x + stop.advance <= last.x + 1e-3,
                "{}: the stop ends at {}, the mark starts at {}",
                text_of(line),
                stop.x + stop.advance,
                last.x
            );
        }
    }

    #[test]
    fn a_subscript_at_a_lines_edge_does_not_hang() {
        // Words that start and end with a subscript 7, a character that
        // hangs on both sides when it is not lowered: LaTeX boxes a
        // subscript as it does a superscript.
        let lines = set_scripted("7ab7 ", &[0, 3], Style::Subscript);
        for line in &lines[..lines.len() - 1] {
            let ink = ink(line);
            let (first, last) = (ink[0], ink[ink.len() - 1]);
            assert!(first.text == "7" && first.rise < 0.0, "{}", text_of(line));
            assert!(last.text == "7" && last.rise < 0.0, "{}", text_of(line));
            assert!(
                near(first.x, 0.0),
                "{}: starts at {}",
                text_of(line),
                first.x
            );
            let right = last.x + last.advance;
            assert!(near(right, 100.0), "{}: ends at {right}", text_of(line));
        }
    }

    #[test]
    fn spaces_are_glyphs_and_other_gaps_stay_under_a_tenth_em() {
        for line in set_md(LONG) {
            for pair in line.glyphs.windows(2) {
                let space = pair[0].text == " " || pair[1].text == " ";
                let gap = pair[1].x - (pair[0].x + pair[0].advance);
                assert!(space || gap < 0.1 * pair[0].size, "{pair:?}");
            }
        }
        let all: String = set_md(LONG).iter().map(text_of).collect();
        assert_eq!(all.matches(' ').count(), LONG.matches(' ').count());
    }

    #[test]
    fn an_added_hyphen_is_a_soft_hyphen_without_source() {
        let lines = set_md_at(
            "Internationalization representation extraordinarily documentation \
             typographers wonderfully",
            60.0,
        );
        let hyphenated: Vec<_> = lines
            .iter()
            .filter_map(|l| l.glyphs.last())
            .filter(|g| g.text == "\u{ad}")
            .collect();
        assert!(!hyphenated.is_empty(), "{lines:#?}");
        assert!(hyphenated.iter().all(|g| g.drawn.is_none()));
    }

    #[test]
    fn inline_code_is_not_hyphenated() {
        let lines = set_md_at(
            "`Internationalization` `representation` `documentation`",
            60.0,
        );
        // No hyphen shows; a word wider than the line may still break,
        // with a mark that has no width.
        assert!(
            lines
                .iter()
                .flat_map(|l| &l.glyphs)
                .all(|g| g.text != "\u{ad}" || g.advance == 0.0)
        );
        // Whereas the same words in the body are.
        let body = set_md_at("Internationalization representation documentation", 60.0);
        assert!(
            body.iter()
                .flat_map(|l| &l.glyphs)
                .any(|g| g.text == "\u{ad}")
        );
    }

    #[test]
    fn spaces_in_inline_code_keep_their_width_when_justified() {
        let code_size = 11.0 * CODE_SCALE;
        let is_code_space = |g: &&SetGlyph| g.text == " " && (g.size - code_size).abs() < 1e-3;
        let natural = set_md("`a b`")[0]
            .glyphs
            .iter()
            .find(is_code_space)
            .unwrap()
            .advance;
        let md = "Every line of this paragraph is justified, so `let x = a + b;` \
                  and `if a { b } else { c }` sit among words whose spaces \
                  stretch, while `for x in y { z }` keeps the spaces it has \
                  in code, and the prose around it goes on for a while more.";
        let lines = set_md(md);
        let justified = &lines[..lines.len() - 1];
        let code: Vec<_> = justified
            .iter()
            .flat_map(|l| &l.glyphs)
            .filter(is_code_space)
            .filter(|g| g.advance > 0.0)
            .collect();
        assert!(code.len() > 4, "{lines:#?}");
        for g in code {
            assert!(
                (g.advance - natural).abs() < 1e-3,
                "{} vs {natural}",
                g.advance
            );
        }
        // A code span may still break at its spaces.
        let narrow = set_md_at("`aaaa bbbb cccc dddd eeee ffff`", 60.0);
        assert!(narrow.len() > 1, "{narrow:#?}");
        assert!(
            narrow.iter().all(|l| edge_of(l) <= 60.0 + 0.01),
            "{narrow:#?}"
        );
        assert!(
            narrow
                .iter()
                .flat_map(|l| &l.glyphs)
                .all(|g| g.text != "\u{ad}")
        );
    }

    #[test]
    fn a_paragraph_of_inline_code_stays_within_the_measure() {
        let lines = set_md_at(
            "`aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj kkkk`",
            60.0,
        );
        assert!(lines.len() > 2, "{lines:#?}");
        for line in &lines {
            assert!(
                edge_of(line) <= 60.0 + 0.01,
                "{}: {}",
                text_of(line),
                edge_of(line)
            );
        }
    }

    #[test]
    fn prose_with_inline_code_longer_than_a_line_stays_within_the_measure() {
        let md = "Install it with `cargo install --path frontends/gui-egui --locked \
                  --force --root some/where/else --features all of them` and then \
                  run it on a document of your choice to see what it does.";
        let lines = set_md_at(md, 150.0);
        assert!(lines.len() > 2, "{lines:#?}");
        for line in &lines {
            assert!(
                edge_of(line) <= 150.0 + 0.01,
                "{}: {}",
                text_of(line),
                edge_of(line)
            );
        }
    }

    /// The presets a paragraph is set by, as far as its breaks go: lines
    /// may be short in all but Pocketbook's.
    fn shapers() -> [Shaper; 2] {
        let a4 = House::from(&noido_core::Typography::a4());
        [Shaper::new(), Shaper::with_style(a4)]
    }

    /// How far past the measure a line's ink goes, its last glyph's hang
    /// left out: it is the last with a width, before a mark of none.
    fn past(line: &SetLine, width: f32) -> f32 {
        let last = line.glyphs.iter().rev().find(|g| g.advance > 0.0);
        last.map_or(0.0, |g| g.x + g.advance - end_hang(g) - width)
    }

    /// The lines of a paragraph in each of `widths` and both presets, with
    /// their shaper's style.
    fn at_widths(
        para: &Para,
        notes: &Notes,
        widths: Range<usize>,
        check: impl Fn(&[SetLine], f32),
    ) {
        for mut shaper in shapers() {
            for width in widths.clone().step_by(3) {
                let lines = shaper.set_at(para, notes, Lang::English, width as f32);
                check(&lines, width as f32);
            }
        }
    }

    const PATHS: &str = "Here `docs/superpowers/specs/settings-design.md` and \
        `crates/noido-core/src/settings.rs`: the values. `Info.plist`: \
        `CFBundleExecutable=noido`, `CFBundleIdentifier=org.example.noido`, \
        `std::collections::HashMap::<String, usize>` and a word.";

    #[test]
    fn a_line_with_long_inline_code_is_never_too_long() {
        let (paras, notes) = paragraphs(&parse(PATHS), &mut no_images, &mut Shaper::new());
        at_widths(&paras[0], &notes, 30..500, |lines, width| {
            for line in lines {
                assert!(past(line, width) < 0.11, "at {width}: {}", text_of(line));
            }
            // Code breaks only where that reads well, where there is room.
            for line in lines.iter().filter(|_| width >= 150.0) {
                let [.., last, mark] = &line.glyphs[..] else {
                    continue;
                };
                if mark.text == "\u{ad}" && mark.advance == 0.0 {
                    let sign = "/.=:_,-".contains(last.text.as_str());
                    assert!(sign, "at {width}: {}", text_of(line));
                }
            }
            let text: String = lines.iter().map(text_of).collect();
            assert_eq!(text.replace('\u{ad}', ""), paras[0].text.string);
        });
    }

    #[test]
    fn code_breaks_at_a_sign_only_with_code_on_both_sides() {
        let (para, notes) = only(
            "`left`/`right` `left/`right left/`right` left/right **`left/`**`right` `left/right`",
        );
        let shape = Shape::new(&para, &notes);
        let layout = Shaper::new().shape(&shape, &para, Face::of(&para.role, &House::pocketbook()));
        let atoms = atoms_of(&layout, &shape, &para.role, Faces::POCKETBOOK);
        let breaks: Vec<_> = (sign_breaks(&shape, &atoms).into_keys())
            .map(|n| &shape.text[atoms[n].range.start..])
            .collect();
        assert_eq!(breaks, ["right"]);
    }

    #[test]
    fn a_paragraph_broken_again_keeps_its_arrows_whole() {
        let md = "Then `Shaper::broken_again(atoms)->Option<Broken>` and \
            `Shaper::overlong(atoms)->HashSet<usize>` and `kp::flaws(items)->Flaws` too.";
        let (para, notes) = only(md);
        let mut again = 0;
        for width in 180..400 {
            let mut shaper = Shaper::new();
            let lines = shaper.set_at(&para, &notes, Lang::English, width as f32);
            if shaper.broken_again() {
                again += 1;
                let cut = lines.iter().map(text_of).find(|l| l.starts_with('>'));
                assert_eq!(cut, None, "at {width}");
            }
        }
        assert!(again > 0);
    }

    #[test]
    fn spaces_beside_long_inline_code_are_not_stretched_wide() {
        let widest = |lines: &[SetLine]| {
            let glyphs = lines.iter().flat_map(|l| &l.glyphs);
            let spaces = glyphs.filter(|g| g.text == " " && g.size > 10.5);
            spaces.map(|g| g.advance / g.size).fold(0.0, f32::max)
        };
        let (paras, notes) = paragraphs(&parse(PATHS), &mut no_images, &mut Shaper::new());
        at_widths(&paras[0], &notes, 240..400, |lines, width| {
            let text: Vec<_> = lines.iter().map(text_of).collect();
            assert!(
                widest(lines) < 1.5,
                "at {width}: {} {text:#?}",
                widest(lines)
            );
        });
    }

    #[test]
    fn text_that_cannot_be_broken_well_is_broken_at_the_margin() {
        let long = "x".repeat(70);
        for md in [
            "See the https://example.org/a/long/path/that/ends?at=the&margin=yes page.".to_string(),
            format!("a {long} b"),
            format!("a `{long}` b `{long}`"),
            "i internationalization\u{a0}representation\u{a0}documentation i".to_string(),
            "a \u{5e9}\u{5dc}\u{5d5}\u{5dd}/\u{5e2}\u{5d5}\u{5dc}\u{5dd}/\u{5e1}\u{5e4}\u{5e8} b"
                .to_string(),
            format!("i {} i", "e\u{301}\u{323}".repeat(40)),
            format!(
                "i {} i",
                "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}".repeat(20)
            ),
            format!("i `{}` i", "\u{915}\u{94d}\u{937}\u{93f}".repeat(20)),
            format!("i {} i", "\u{1112}\u{1161}\u{11ab}".repeat(20)),
            format!("i {} i", "\u{1f1f8}\u{1f1ea}".repeat(20)),
        ] {
            for source in [md.clone(), format!("# {md}")] {
                let (paras, notes) =
                    paragraphs(&parse(&source), &mut no_images, &mut Shaper::new());
                let para = &paras[0];
                at_widths(para, &notes, 45..320, |lines, width| {
                    for line in lines {
                        assert!(past(line, width) < 0.11, "at {width}: {}", text_of(line));
                        // No line starts inside a cluster.
                        let first = line.glyphs[0].text.chars().next();
                        assert!(
                            !first.is_some_and(continues),
                            "at {width}: {}",
                            text_of(line)
                        );
                    }
                    let text: String = lines.iter().map(text_of).collect();
                    assert_eq!(text.replace('\u{ad}', ""), para.text.string, "at {width}");
                });
            }
        }
    }

    /// Whether `c` goes on with the character before it, in the tests' text.
    fn continues(c: char) -> bool {
        use icu_properties::CodePointMapData;
        use icu_properties::props::GraphemeClusterBreak as Break;
        let class = CodePointMapData::<Break>::new().get(c);
        let goes_on = [
            Break::Extend,
            Break::ZWJ,
            Break::SpacingMark,
            Break::V,
            Break::T,
        ];
        goes_on.contains(&class)
    }

    #[test]
    fn a_narrow_cell_breaks_its_code_where_it_reads_best() {
        let (paras, notes) = paragraphs(
            &parse("`crates/noido-core/src/settings.rs`"),
            &mut no_images,
            &mut Shaper::new(),
        );
        let para = Para {
            role: Role::Cell {
                header: false,
                size: 9.0,
            },
            ..paras[0].clone()
        };
        for mut shaper in shapers() {
            let lines = shaper.set_cell(&para, &notes, Lang::English, 62.0);
            let lines: Vec<_> = lines.iter().map(text_of).collect();
            let expected = ["crates/noido-\u{ad}", "core/src/\u{ad}", "settings.rs"];
            assert_eq!(lines, expected);
        }
    }

    #[test]
    fn a_column_as_narrow_as_a_letter_keeps_its_text() {
        let word = "internationalization";
        for md in [word.to_string(), format!("a {word}/{word} `{word}`")] {
            let (paras, notes) = paragraphs(&parse(&md), &mut no_images, &mut Shaper::new());
            let para = Para {
                role: Role::Cell {
                    header: false,
                    size: 9.0,
                },
                ..paras[0].clone()
            };
            for mut shaper in shapers() {
                let whole = shaper.set_cell(&para, &notes, Lang::English, 10_000.0);
                let widest = (whole[0].glyphs.iter()).fold(0.0, |w, g| g.advance.max(w));
                for n in 0..60 {
                    let width = widest + 0.01 + 0.25 * n as f32;
                    for line in shaper.set_cell(&para, &notes, Lang::English, width) {
                        assert!(end_of(&line) < width + 0.11, "at {width}: {line:#?}");
                    }
                }
            }
        }
    }

    #[test]
    fn code_whose_lines_are_good_keeps_its_breaks() {
        // The code has signs to break after, and none is used.
        let md = "To be or not to be, in a text of `ab/cd/ef` too, and so on. ".repeat(9);
        for line in &set_md(&md) {
            assert!(!text_of(line).contains('\u{ad}'), "{}", text_of(line));
        }
    }

    #[test]
    fn breaking_again_takes_steps_by_the_paragraph_s_length() {
        // Not Pocketbook's: its last pass, as before, weighs all the lines
        // that could end at each place.
        for mut shaper in shapers().into_iter().skip(1) {
            let mut steps = |n: usize| {
                let md = "Short `docs/superpowers/specs/settings-design.md` words ".repeat(n);
                let (paras, notes) = paragraphs(&parse(&md), &mut no_images, &mut shaper);
                kp::STEPS.set(0);
                shaper.set_at(&paras[0], &notes, Lang::English, 150.0);
                kp::STEPS.get()
            };
            let (once, twice) = (steps(40), steps(80));
            assert!(once > 0 && twice < once * 5 / 2, "{once}, {twice}");
        }
    }

    #[test]
    fn a_paragraph_set_well_is_broken_once() {
        let runs = |md: &str| {
            let (paras, notes) = paragraphs(&parse(md), &mut no_images, &mut Shaper::new());
            kp::RUNS.set(0);
            Shaper::new().set(&paras[0], &notes, Lang::English);
            kp::RUNS.get()
        };
        assert_eq!(runs(LONG), 1);
        let short = "To be or not to be, in a text of `a/bc` too. ".repeat(9);
        assert_eq!(runs(&short), 1);
    }

    #[test]
    fn refill_takes_prose_spaces_to_their_limit_before_code_ones() {
        // A prose space, then two code spaces, each of 4: stretch 2,
        // shrink 4/3 apiece.
        let space = Item::Glue {
            width: 4.0,
            stretch: 2.0,
            shrink: 4.0 / 3.0,
            cluster: Some(0),
        };
        let line = [space, space, space];
        let fixed = [false, true, true];
        let near =
            |(a, b): (f32, f32), (c, d): (f32, f32)| (a - c).abs() < 1e-4 && (b - d).abs() < 1e-4;
        let r = |ratio| refill(&line, &fixed, ratio, 0.0, false).unwrap();
        // The prose space alone fills a gap of 1.2.
        assert!(near(r(0.2), (0.6, 0.0)), "{:?}", r(0.2));
        // A gap of 3: the prose space stretches fully, the code ones
        // take the rest.
        assert!(near(r(0.5), (1.0, 0.25)), "{:?}", r(0.5));
        // Beyond every space's full stretch, all stretch alike.
        assert!(near(r(1.5), (1.5, 1.5)), "{:?}", r(1.5));
        // Shrinking mirrors it: the prose space alone, then the code
        // ones for the rest.
        assert!(near(r(-0.2), (-0.6, 0.0)), "{:?}", r(-0.2));
        assert!(near(r(-0.8), (-1.0, -0.7)), "{:?}", r(-0.8));
    }

    #[test]
    fn a_prose_space_among_code_spaces_is_not_left_alone_to_fill_a_line() {
        let code_size = 11.0 * CODE_SCALE;
        let natural = |size: f32| {
            let md = if size == 11.0 { "a b" } else { "`a b`" };
            set_md(md)[0]
                .glyphs
                .iter()
                .find(|g| g.text == " ")
                .unwrap()
                .advance
        };
        let prose = natural(11.0);
        let md = "Run `cargo install --path frontends/gui-egui --locked --force \
                  --root some/where/else` then `noido --install --yes` and \
                  `noido book.md` to read a book in the new window.";
        for width in (250..=420).step_by(2) {
            let lines = set_md_at(md, width as f32);
            for line in &lines[..lines.len() - 1] {
                let spaces = line
                    .glyphs
                    .iter()
                    .filter(|g| g.text == " " && g.advance > 0.0);
                let code = spaces
                    .clone()
                    .filter(|g| (g.size - code_size).abs() < 1e-3)
                    .map(|g| g.advance)
                    .fold(0.0, f32::max);
                // A prose space goes past its full stretch, half its width,
                // only by as much as the code spaces beside it do.
                let most = (code - natural(code_size)).max(prose * 0.5);
                for g in spaces.filter(|g| g.size == 11.0) {
                    assert!(
                        g.advance - prose <= most + 0.02,
                        "at {width}: {} ({code}) in {}",
                        g.advance,
                        text_of(line)
                    );
                }
            }
        }
    }

    #[test]
    fn signs_shaped_as_one_hang_by_one_of_them() {
        // The code font makes one cluster of `...` and of `//`.
        for (md, end, share) in [
            (
                "a word and then `git log origin/main...feature/branch-name` shows it, \
                 with the others that were there before.",
                "origin/main...",
                0.7,
            ),
            (
                "a word and then `see the https://example.org/feature/branch` page, \
                 with the others that were there before.",
                "https://",
                0.2,
            ),
        ] {
            let mut seen = 0;
            for width in 100..300 {
                for line in &set_md_at(md, width as f32) {
                    if !text_of(line).trim_end_matches('\u{ad}').ends_with(end) {
                        continue;
                    }
                    seen += 1;
                    let last = line.glyphs.iter().rev().find(|g| g.advance > 0.0).unwrap();
                    let past = last.x + last.advance - width as f32;
                    let most = share * last.advance;
                    assert!(past < most + 0.05, "at {width}: {past} of {most}");
                }
            }
            assert!(seen > 0, "{end}");
        }
    }

    /// A justified line's widest gap and how many it has, and how far it ends
    /// from the measure.
    fn gaps(line: &SetLine, width: f32) -> (f32, usize, f32) {
        let set = |g: &&SetGlyph| g.text == " " && g.advance > 0.0;
        let gaps = line.glyphs.iter().filter(set).map(|g| g.advance);
        let widest = gaps.clone().fold(0.0, f32::max);
        (widest, gaps.count(), -past(line, width))
    }

    #[test]
    fn a_line_with_the_widest_gaps_that_read_well_is_stretched() {
        // The reader who compared pages liked this line stretched.
        let md = "The single-instance hand-over: the running noido's answer to \
            \"activate\" carries its pid, and the process that found the file open \
            calls `activateWithOptions:` on that pid's `NSRunningApplication` before \
            it exits. On macOS this replaces relying on the receiver's `Focus`, which \
            stays for the other platforms.";
        let lines = set_md_at(md, 259.9);
        let line = (lines.iter().find(|l| text_of(l).contains("answer"))).unwrap();
        assert!(text_of(line).ends_with("its "), "{}", text_of(line));
        let (widest, _, left) = gaps(line, 259.9);
        assert!(left.abs() < 0.1, "{left}");
        assert!(widest > 1.3 * BODY, "{widest}");
    }

    #[test]
    fn a_line_is_stretched_until_a_gap_would_be_too_wide() {
        let name = "x".repeat(30);
        // A line of text, and one with spaces in code, which are wider.
        for (start, in_code) in [
            ("Then we read all of the", false),
            ("Therefore we use `let a = b` as", true),
            ("Now `if a { b } else c` is", true),
        ] {
            let md = format!("{start} `{name}` and more.");
            let mut outcomes = Vec::new();
            for size in [11.0, 16.0] {
                let mut t = noido_core::Typography::pocketbook();
                t.size = size;
                let size = size as f32;
                let (paras, notes) = paragraphs(&parse(&md), &mut no_images, &mut Shaper::new());
                let mut outcome = Vec::new();
                let mut most = 0.0f32;
                let mut within_the_ratio = 0;
                for tenths in 156..240 {
                    let width = tenths as f32 * 0.1 * size;
                    let mut shaper = Shaper::with_style(House::from(&t));
                    let lines = shaper.set_at(&paras[0], &notes, Lang::English, width);
                    if text_of(&lines[0]).trim_end() != start.replace('`', "") {
                        outcome.push(None);
                        continue;
                    }
                    let (widest, count, left) = gaps(&lines[0], width);
                    let short = left > 0.1;
                    outcome.push(Some(short));
                    assert!(widest < 1.401 * size, "at {width}: {widest} in {start}");
                    if !short {
                        most = most.max(widest);
                        continue;
                    }
                    // Its widest gap would have been too wide, were the rest
                    // of the line shared by all of them.
                    let filled = widest + left / count as f32;
                    assert!(filled > 1.39 * size, "at {width}: {filled} in {start}");
                    // What each space stretches by at ratio 1.
                    let stretch: f32 = (lines[0].glyphs.iter())
                        .filter(|g| g.text == " ")
                        .map(|g| g.advance * 0.5)
                        .sum();
                    within_the_ratio += usize::from(left / stretch < 9.0);
                }
                assert!(most > 1.3 * size, "{most} in {start}");
                assert!(outcome.contains(&Some(true)), "{start}");
                // A limit to how far spaces stretch, in their own widths,
                // would let code spaces get wider.
                assert_eq!(within_the_ratio > 0, in_code, "{start}");
                outcomes.push(outcome);
            }
            assert_eq!(outcomes[0], outcomes[1], "{start}");
        }
    }

    #[test]
    fn gaps_in_code_stretch_as_much_as_those_in_the_text() {
        let name = "x".repeat(30);
        let natural = |md: &str| gaps(&set_md(md)[0], 0.0).0;
        let wider = natural("`a b`") - natural("a b");
        let md = format!("Therefore we use `let a = b` as `{name}` and more.");
        let (para, notes) = only(&md);
        let mut wide = 0;
        for width in 172..260 {
            let width = width as f32;
            let mut shaper = Shaper::new();
            let lines = shaper.set_at(&para, &notes, Lang::English, width);
            let (widest, _, left) = gaps(&lines[0], width);
            if !shaper.broken_again() || left > 0.1 || widest < BODY {
                continue;
            }
            wide += 1;
            let spaces = (lines[0].glyphs.iter()).filter(|g| g.text == " " && g.size == BODY);
            let prose = spaces.map(|g| g.advance).fold(0.0, f32::max);
            assert!((widest - prose - wider).abs() < 0.05, "at {width}");
        }
        assert!(wide > 0);
    }

    #[test]
    fn a_line_left_short_does_not_have_its_spaces_widened() {
        // Also where a word is wider than the line.
        let window = "Closed with a placeless one. Tests: \
            `a_window_without_a_place_opens_where_the_last_one_was_closed`, \
            `a_place_past_the_end` (rotations on pages 1 and 5 of a file), and \
            `extract()` is called the first time.";
        for md in [
            PATHS,
            window,
            "Of `internationalization` and - `internationalization` and - \
             `internationalization` and - `internationalization` here.",
        ] {
            let (para, notes) = only(md);
            let (plain, _) = only("a b");
            for shaper in 0..2 {
                let shaper = || shapers().into_iter().nth(shaper).unwrap();
                let space = &shaper().set(&plain, &notes, Lang::English)[0].glyphs[1];
                let (natural, size) = (space.advance, space.size);
                let (mut short, mut full) = (0, 0);
                for width in (60..400).step_by(3) {
                    let width = width as f32;
                    let mut shaper = shaper();
                    let lines = shaper.set_at(&para, &notes, Lang::English, width);
                    if !shaper.broken_again() {
                        continue;
                    }
                    for line in &lines[..lines.len() - 1] {
                        let spaces = (line.glyphs.iter())
                            .filter(|g| g.text == " " && g.size == size && g.advance > 0.0);
                        let widest = spaces.map(|g| g.advance).fold(0.0, f32::max);
                        if widest < natural + 0.01 {
                            short += usize::from(widest > 0.0);
                            continue;
                        }
                        full += 1;
                        // No last glyph hangs where a word is cut.
                        let last = line.glyphs.iter().rev().find(|g| g.advance > 0.0).unwrap();
                        let left = width - last.x - last.advance;
                        assert!(
                            left.abs() < 0.11 || past(line, width).abs() < 0.11,
                            "at {width}: {left} left, with gaps of {widest} in {}",
                            text_of(line)
                        );
                    }
                }
                assert!(short > 0 && full > 0, "{short}, {full} in {md}");
            }
        }
    }

    #[test]
    fn a_line_of_inline_code_still_hangs_its_start() {
        let lines = set_md_at("`aaaa (bbbb (cccc (dddd (eeee (ffff (gggg (hhhh`", 70.0);
        let opening: Vec<_> = lines[1..]
            .iter()
            .map(|l| &l.glyphs[0])
            .filter(|g| g.text.starts_with('('))
            .collect();
        assert!(!opening.is_empty(), "{lines:#?}");
        for g in opening {
            assert!(start_hang(g) > 0.0);
            assert!((g.x + start_hang(g)).abs() < 0.05, "{g:?}");
        }
    }

    #[test]
    fn a_word_wider_than_the_measure_is_broken_at_the_measure_without_loss() {
        let url = "https://example.org/a/very/long/path/that/never/ends/and/keeps/going/on/and/on/\
                   until/it/is/far/wider/than/the/measure/of/any/book/page/ever";
        let md = format!("See {url} now.");
        let lines = set_md(&md);
        assert!(lines.len() > 2);
        assert!(
            lines.iter().all(|l| end_of(l) <= MEASURE + 0.01),
            "{lines:#?}"
        );
        let (paras, _) = paragraphs(&parse(&md), &mut no_images, &mut Shaper::new());
        let drawn = &paras[0].text.string;
        let mut covered = vec![false; drawn.len()];
        for g in lines.iter().flat_map(|l| &l.glyphs) {
            if let Some(r) = g.drawn() {
                covered[r.clone()].fill(true);
            }
        }
        assert!(covered.iter().all(|&c| c), "{covered:?}");
    }

    #[test]
    fn a_character_no_font_has_is_kept() {
        let lines = set_md("a \u{1F642} b");
        assert!(
            lines
                .iter()
                .flat_map(|l| &l.glyphs)
                .any(|g| g.text == "\u{1F642}")
        );
    }

    #[test]
    fn code_keeps_its_lines() {
        let (paras, notes) = paragraphs(
            &parse("```\na\nbb\n```\n"),
            &mut no_images,
            &mut Shaper::new(),
        );
        let lines = Shaper::new().set(&paras[0], &notes, Lang::English);
        assert_eq!(lines.len(), 2, "{lines:#?}");
        assert_eq!(text_of(&lines[0]), "a");
        assert_eq!(text_of(&lines[1]), "bb");
        assert!((lines[0].glyphs[0].size - 11.0 * CODE_SCALE).abs() < 1e-3);
    }

    #[test]
    fn a_long_code_line_wraps_at_the_measure_at_any_character() {
        let long = "x".repeat(100);
        let (paras, notes) = paragraphs(
            &parse(&format!("```\n{long}\n```\n")),
            &mut no_images,
            &mut Shaper::new(),
        );
        let lines = Shaper::new().set(&paras[0], &notes, Lang::English);
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|l| end_of(l) <= MEASURE + 0.01));
        let total: usize = lines.iter().map(|l| l.glyphs.len()).sum();
        // Each wrap ends its line with a break mark.
        assert_eq!(total, 100 + lines.len() - 1);
        for line in &lines[..lines.len() - 1] {
            let mark = line.glyphs.last().unwrap();
            assert_eq!((mark.text.as_str(), mark.advance), ("\u{ad}", 0.0));
        }
    }

    #[test]
    fn a_footnote_reference_is_raised_and_smaller() {
        let lines = set_md("Word[^n] more.\n\n[^n]: Note.\n");
        let glyphs: Vec<_> = lines.iter().flat_map(|l| &l.glyphs).collect();
        let note = glyphs.iter().find(|g| g.text == "1").expect("the number");
        let body = glyphs.iter().find(|g| g.text == "W").unwrap();
        assert!((note.size - 0.7 * body.size).abs() < 1e-3);
        assert!((note.rise - 0.33 * body.size).abs() < 1e-3);
        assert_eq!(body.rise, 0.0);
    }

    fn scripted() -> Vec<SetLine> {
        use noido_blocks::{Styled, Text};
        let mut text = Text::default();
        text.push("H2O1", 0..4);
        text.styles = vec![
            Styled {
                style: Style::Subscript,
                drawn: 1..2,
                span: 1..2,
            },
            Styled {
                style: Style::Superscript,
                drawn: 3..4,
                span: 3..4,
            },
        ];
        let para = Para {
            role: Role::Body { indent: false },
            text,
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
        };
        let notes = Notes(std::collections::HashMap::new());
        Shaper::new().set(&para, &notes, Lang::English)
    }

    /// The text a paragraph of one image draws.
    fn image_drawn(src: &str, alt: &str) -> String {
        use noido_blocks::{Styled, Text};
        let mut text = Text::default();
        text.push("x", 0..1);
        text.styles = vec![Styled {
            style: Style::Image {
                src: src.to_string(),
                alt: alt.to_string(),
                width: None,
                height: None,
            },
            drawn: 0..1,
            span: 0..1,
        }];
        let para = Para {
            role: Role::Body { indent: false },
            text,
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
        };
        let notes = Notes(std::collections::HashMap::new());
        let lines = Shaper::new().set(&para, &notes, Lang::English);
        lines
            .iter()
            .flat_map(|l| &l.glyphs)
            .map(|g| g.text.as_str())
            .collect()
    }

    #[test]
    fn an_alt_that_is_the_file_name_is_an_image_marker() {
        assert_eq!(image_drawn("a/b.png", ""), "[image]");
        assert_eq!(image_drawn("../images/F0001-01.png", "f0001-01"), "[image]");
        assert_eq!(image_drawn("fig.jpg", "Fig"), "[image]");
        assert_eq!(image_drawn("fig.jpg", "A figure"), "A figure");
        assert_eq!(image_drawn("fig.jpg", "fig two"), "fig two");
    }

    #[test]
    fn an_alt_that_is_the_percent_encoded_file_name_is_an_image_marker() {
        assert_eq!(image_drawn("img/F%C3%A5gel.png", "fågel"), "[image]");
        assert_eq!(image_drawn("my%20fig.png", "my fig"), "[image]");
    }

    #[test]
    fn an_encoded_hash_in_the_file_name_is_part_of_the_name() {
        assert_eq!(image_drawn("a%23b.png", "a"), "a");
        assert_eq!(image_drawn("a%23b.png", "a#b"), "[image]");
    }

    #[test]
    fn a_superscript_is_set_small_and_raised() {
        let lines = scripted();
        let glyphs: Vec<_> = lines.iter().flat_map(|l| &l.glyphs).collect();
        let body = glyphs.iter().find(|g| g.text == "H").unwrap();
        let sup = glyphs.iter().find(|g| g.text == "1").unwrap();
        assert!((sup.size - NOTE_SCALE * body.size).abs() < 1e-3);
        assert!((sup.rise - NOTE_RISE * body.size).abs() < 1e-3);
        assert_eq!(body.rise, 0.0);
    }

    #[test]
    fn a_subscript_is_set_small_and_lowered() {
        let lines = scripted();
        let glyphs: Vec<_> = lines.iter().flat_map(|l| &l.glyphs).collect();
        let body = glyphs.iter().find(|g| g.text == "H").unwrap();
        let sub = glyphs.iter().find(|g| g.text == "2").unwrap();
        assert!((sub.size - NOTE_SCALE * body.size).abs() < 1e-3);
        assert!((sub.rise + SUB_DROP * body.size).abs() < 1e-3);
        let o = glyphs.iter().find(|g| g.text == "O").unwrap();
        assert_eq!(o.rise, 0.0);
    }

    #[test]
    fn the_first_line_is_indented_one_em_when_asked() {
        let (paras, notes) = paragraphs(
            &parse("One.\n\nTwo words here.\n"),
            &mut no_images,
            &mut Shaper::new(),
        );
        let mut shaper = Shaper::new();
        let first = shaper.set(&paras[0], &notes, Lang::English);
        let second = shaper.set(&paras[1], &notes, Lang::English);
        assert!(first[0].glyphs[0].x.abs() < 1e-3);
        assert!((second[0].glyphs[0].x - 11.0).abs() < 1e-3);
    }

    #[test]
    fn a_prefix_is_drawn_without_source() {
        let (paras, notes) = paragraphs(
            &parse("A[^x].\n\n[^x]: Note.\n"),
            &mut no_images,
            &mut Shaper::new(),
        );
        let lines = Shaper::new().set(&paras[1], &notes, Lang::English);
        assert_eq!(text_of(&lines[0]), "1 Note.");
        let g = &lines[0].glyphs;
        assert!(g[0].drawn.is_none() && g[1].drawn.is_none());
        assert_eq!(g[2].drawn(), Some(0..1));
    }

    /// The glyphs of a line that have no source: a list's marker.
    fn marker_of(line: &SetLine) -> Vec<&SetGlyph> {
        line.glyphs
            .iter()
            .filter(|g| g.drawn.is_none() && g.image.is_none() && g.text != "\u{ad}")
            .collect()
    }

    fn right_of(glyphs: &[&SetGlyph]) -> f32 {
        let g = glyphs.last().expect("a glyph");
        g.x + g.advance
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn a_list_item_is_set_inset_with_its_marker_flush_left() {
        let md = format!("- {LONG} [a link](u)\n");
        let (paras, notes) = paragraphs(&parse(&md), &mut no_images, &mut Shaper::new());
        let inset = paras[0].inset;
        let lines = Shaper::new().set(&paras[0], &notes, Lang::English);
        assert!(lines.len() > 3);
        let marker = marker_of(&lines[0]);
        let text: String = marker.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(text, "\u{2022}");
        assert!(near(marker[0].x, 0.0), "{}", marker[0].x);
        assert!(near(right_of(&marker), inset - MARKER_GAP));
        for (n, line) in lines.iter().enumerate() {
            let text: Vec<_> = line.glyphs.iter().filter(|g| g.drawn.is_some()).collect();
            // At the inset, but for what its edge glyphs hang (none after
            // the marker).
            let hang = if n == 0 { 0.0 } else { start_hang(text[0]) };
            assert!(near(text[0].x + hang, inset), "line {n}");
            let last = *ink(line).last().unwrap();
            assert!(
                last.x + last.advance - end_hang(last) <= MEASURE + 1e-3,
                "line {n}"
            );
            for (_, x0, _) in &line.links {
                assert!(*x0 >= inset);
            }
            for (_, x0, _) in &line.decorations {
                assert!(*x0 >= inset);
            }
            if n > 0 {
                assert!(marker_of(line).is_empty(), "line {n}");
            }
        }
        assert!(lines.iter().any(|l| !l.links.is_empty()));
    }

    #[test]
    fn a_quote_is_set_between_its_insets() {
        let md = format!("> {LONG}\n");
        let (paras, notes) = paragraphs(&parse(&md), &mut no_images, &mut Shaper::new());
        let step = 1.5 * BODY;
        let lines = Shaper::new().set(&paras[0], &notes, Lang::English);
        assert!(lines.len() > 3);
        for (n, line) in lines.iter().enumerate() {
            let ink = ink(line);
            let (first, last) = (ink[0], *ink.last().unwrap());
            assert!(near(first.x + start_hang(first), step), "line {n}");
            let end = last.x + last.advance - end_hang(last);
            assert!(end <= MEASURE - step + 1e-3, "line {n}: {end}");
            if n + 1 < lines.len() {
                assert!((end - (MEASURE - step)).abs() < 0.05, "line {n}: {end}");
            }
        }
    }

    #[test]
    fn the_widest_number_is_flush_left_and_the_others_right_aligned() {
        let (paras, notes) =
            paragraphs(&parse("9. a\n10. b\n"), &mut no_images, &mut Shaper::new());
        let mut shaper = Shaper::new();
        let nine = shaper.set(&paras[0], &notes, Lang::English);
        let ten = shaper.set(&paras[1], &notes, Lang::English);
        let (nine, ten) = (marker_of(&nine[0]), marker_of(&ten[0]));
        assert!(near(ten[0].x, 0.0));
        assert!(nine[0].x > 0.0);
        assert!(near(right_of(&nine), right_of(&ten)));
    }

    #[test]
    fn a_nested_lists_marker_is_flush_with_its_parent_items_text() {
        let (paras, notes) = paragraphs(
            &parse("- a\n  - nested\n"),
            &mut no_images,
            &mut Shaper::new(),
        );
        let lines = Shaper::new().set(&paras[1], &notes, Lang::English);
        let marker = marker_of(&lines[0]);
        assert!(near(marker[0].x, paras[0].inset));
        let text: Vec<_> = lines[0]
            .glyphs
            .iter()
            .filter(|g| g.drawn.is_some())
            .collect();
        assert!(near(text[0].x, paras[1].inset));
    }

    #[test]
    fn both_markers_of_an_item_opening_with_a_list_hang_at_their_levels() {
        let (paras, notes) = paragraphs(&parse("1. - inner\n"), &mut no_images, &mut Shaper::new());
        let lines = Shaper::new().set(&paras[0], &notes, Lang::English);
        let marker = marker_of(&lines[0]);
        let text: String = marker.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(text, "1.\u{2022}");
        let (number, bullet) = marker.split_at(2);
        assert!(near(number[0].x, 0.0));
        assert!(near(bullet[0].x, paras[0].markers[0].1));
    }

    #[test]
    fn a_deeply_nested_item_stays_in_the_measure_and_keeps_its_text() {
        let md = crate::paragraphs::tests::nested(40);
        let (paras, notes) = paragraphs(&parse(&md), &mut no_images, &mut Shaper::new());
        let mut shaper = Shaper::new();
        for (n, para) in paras.iter().enumerate() {
            let lines = shaper.set(para, &notes, Lang::English);
            for line in &lines {
                assert!(end_of(line) <= MEASURE + 1e-3, "item {n}");
                assert!(line.glyphs.iter().all(|g| g.x >= 0.0), "item {n}");
            }
            let text: String = lines.iter().map(text_of).collect();
            assert!(text.contains(&format!("level{n}")), "item {n}: {text}");
        }
    }

    #[test]
    fn a_marker_wider_than_its_inset_stays_on_the_page() {
        let (paras, notes) = paragraphs(&parse("- item\n"), &mut no_images, &mut Shaper::new());
        let para = Para {
            markers: vec![("10000000000000000000.".to_string(), 22.0)],
            inset: 22.0,
            ..paras[0].clone()
        };
        let lines = Shaper::new().set(&para, &notes, Lang::English);
        let marker = marker_of(&lines[0]);
        assert!(marker[0].x >= -1e-3, "{}", marker[0].x);
    }

    #[test]
    fn a_figure_items_marker_hangs_at_the_figures_top() {
        let (paras, notes) = paragraphs(&parse("- item\n"), &mut no_images, &mut Shaper::new());
        let inset = Shaper::new().marker_width("1234567.") + MARKER_GAP;
        let para = Para {
            role: Role::Figure {
                image: ImageId::test(0),
                width: 5.0,
                height: 40.0,
                heading: None,
            },
            markers: vec![("1234567.".to_string(), inset)],
            inset,
            ..paras[0].clone()
        };
        let lines = Shaper::new().set(&para, &notes, Lang::English);
        assert_eq!(lines.len(), 1);
        let marker = marker_of(&lines[0]);
        let text: String = marker.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(text, "1234567.");
        assert!(marker.iter().all(|g| g.rise == marker[0].rise));
        // Its top at the figure's: raised from the baseline.
        assert!(marker[0].rise > 0.0);
        assert!(near(right_of(&marker), inset - MARKER_GAP));
        let figure = lines[0].glyphs.iter().find(|g| g.image.is_some()).unwrap();
        assert!(near(
            figure.x + figure.advance / 2.0,
            inset + (MEASURE - inset) / 2.0
        ));
    }

    fn cell(text: &str, header: bool, size: f32) -> Para {
        let mut t = Text::default();
        t.push(text, 0..text.chars().count());
        Para {
            role: Role::Cell { header, size },
            text: t,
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

    fn set_cell(para: &Para, width: f32) -> Vec<SetLine> {
        Shaper::new().set_cell(para, &Notes(HashMap::new()), Lang::English, width)
    }

    const WORDS: &str = "Internationalization representation extraordinarily \
        documentation typographers wonderfully";

    #[test]
    fn a_cell_is_ragged_and_hyphenated() {
        let para = cell(WORDS, false, 11.0);
        let natural = set_cell(&para, 10_000.0);
        let space = natural[0]
            .glyphs
            .iter()
            .find(|g| g.text == " ")
            .unwrap()
            .advance;
        let lines = set_cell(&para, 60.0);
        assert!(lines.len() > 2, "{lines:#?}");
        for line in &lines {
            assert!(end_of(line) <= 60.0 + 1e-3, "{}", text_of(line));
            for g in line.glyphs.iter().filter(|g| g.text == " ") {
                assert!(g.advance <= space + 1e-3, "stretched: {}", text_of(line));
            }
        }
        assert!(
            lines
                .iter()
                .any(|l| l.glyphs.last().is_some_and(|g| g.text == "\u{ad}")),
            "{lines:#?}"
        );
    }

    #[test]
    fn a_ragged_line_of_one_word_breaks_rather_than_overflows() {
        // At the width of its longest word, a cell's narrowest.
        let text = "flag (yes)";
        let heading = Para {
            role: Role::Heading(2),
            ..cell(text, false, 11.0)
        };
        for (para, width) in [(cell(text, false, 11.0), 32.0), (heading, 45.0)] {
            assert!(natural(&para) > width + 5.0, "it doesn't fit on one line");
            assert_eq!(line_texts(&para, width), ["flag", "(yes)"]);
        }
    }

    #[test]
    fn ragged_text_stays_in_any_measure_its_words_fit() {
        let notes = Notes(HashMap::new());
        for text in [
            "flag (yes)",
            "a (yes) an extraordinary o",
            "I representation a b c wonderfully",
            "one-two three-four--five (six) seven",
        ] {
            let whole = cell(text, false, 11.0);
            let heading = Para {
                role: Role::Heading(3),
                ..whole.clone()
            };
            for para in [whole, heading] {
                let want = Shaper::new().want(&para, &notes, Lang::English);
                let mut width = want.min + 0.5;
                while width < want.max + 1.0 {
                    let lines = Shaper::new().set_at(&para, &notes, Lang::English, width);
                    for line in &lines {
                        assert!(
                            ink_end(line) <= width + 0.01,
                            "{text} at {width}: {}",
                            text_of(line)
                        );
                    }
                    width += 1.0;
                }
            }
        }
    }

    #[test]
    fn a_ragged_word_wider_than_the_measure_breaks_where_it_reads_best() {
        // After its dashes and at its hyphenation points, rather than
        // anywhere; the short word before it is not left with a piece.
        let texts = line_texts(&cell("Internationalization", false, 11.0), 34.0);
        assert_eq!(
            texts,
            [
                "Inter\u{ad}",
                "na\u{ad}",
                "tion\u{ad}",
                "aliza\u{ad}",
                "tion"
            ]
        );
        let para = cell("x aaaaaaaaaaaaaaaaaaaaaaaa y", false, 11.0);
        let texts = line_texts(&para, 41.0);
        assert_eq!(texts[0], "x", "{texts:?}");
        assert_eq!(texts.last().unwrap(), "y", "{texts:?}");
        assert_eq!(texts.concat().matches('a').count(), 24, "{texts:?}");
    }

    #[test]
    fn a_header_cell_is_italic() {
        let italic = |header| {
            let g = &set_cell(&cell("Length", header, 11.0), 100.0)[0].glyphs[0];
            noido_fonts::faces()[usize::from(g.face.0)].italic
        };
        assert!(italic(true));
        assert!(!italic(false));
    }

    #[test]
    fn a_cell_is_set_at_its_size() {
        let lines = set_cell(&cell("Nile", false, 9.0), 100.0);
        assert!((lines[0].glyphs[0].size - 9.0).abs() < 1e-3);
        assert!((lines[0].height - 14.0 * 9.0 / 11.0).abs() < 1e-3);
        assert!(lines[0].ascent < lines[0].height);
    }

    #[test]
    fn a_cell_does_not_hang_into_its_column_gap() {
        // Hanging is for a page's margins: in a column it would stand out
        // of the column's edge.
        for text in ["(3) wet", "\u{201c}Quoted\u{201d} words wrap here"] {
            for line in set_cell(&cell(text, false, 11.0), 60.0) {
                assert!(line.glyphs[0].x >= 0.0, "{text}: {}", line.glyphs[0].x);
            }
        }
    }

    #[test]
    fn want_is_the_longest_word_and_the_whole_line() {
        let notes = Notes(HashMap::new());
        let width = |text: &str| end_of(&set_cell(&cell(text, false, 11.0), 10_000.0)[0]);
        let w = Shaper::new().want(&cell("a bb ccc", false, 11.0), &notes, Lang::English);
        assert!((w.min - width("ccc")).abs() < 1e-3, "{w:?}");
        assert!((w.max - width("a bb ccc")).abs() < 1e-3, "{w:?}");
        assert!(w.wraps);
        let w = Shaper::new().want(&cell("6650", false, 11.0), &notes, Lang::English);
        assert!((w.min - w.max).abs() < 1e-3 && !w.wraps, "{w:?}");
    }

    #[test]
    fn want_breaks_words_after_a_hyphen_or_a_dash() {
        let notes = Notes(HashMap::new());
        let width = |text: &str| end_of(&set_cell(&cell(text, false, 11.0), 10_000.0)[0]);
        // The widest piece keeps the dash it breaks after (set alone, it
        // may kern a little differently from in the word).
        for (text, piece) in [
            ("aa-bbbb-c", "bbbb-"),
            ("aa\u{2013}bbbb\u{2014}c", "bbbb\u{2014}"),
            ("x--yyyyyy", "yyyyyy"),
            // After punctuation, a dash still ends a word.
            ("word.)\u{2014}next", "word.)\u{2014}"),
            (
                "\u{201c}quoted\u{201d}\u{2014}next",
                "\u{201c}quoted\u{201d}\u{2014}",
            ),
        ] {
            let w = Shaper::new().want(&cell(text, false, 11.0), &notes, Lang::English);
            let piece = width(piece);
            assert!((w.min - piece).abs() < 0.5, "{text}: {w:?}, {piece}");
            assert!((w.max - width(text)).abs() < 1e-3, "{text}: {w:?}");
            assert!(w.wraps, "{text}");
        }
    }

    #[test]
    fn want_keeps_a_word_whole_after_its_leading_dashes() {
        let notes = Notes(HashMap::new());
        for text in ["--uninstall", "-123456789", "\u{2014}aside"] {
            let w = Shaper::new().want(&cell(text, false, 11.0), &notes, Lang::English);
            assert!((w.min - w.max).abs() < 1e-3, "{text}: {w:?}");
            assert!(!w.wraps, "{text}: {w:?}");
        }
    }

    #[test]
    fn no_break_after_the_dashes_that_start_a_word() {
        let width = |text: &str| end_of(&set_cell(&cell(text, false, 11.0), 10_000.0)[0]);
        for (text, word) in [
            ("a --uninstall", "--uninstall"),
            ("a -123456789", "-123456789"),
        ] {
            // Room for the word alone, not for "a" before it.
            let lines = set_cell(&cell(text, false, 11.0), width(word) + 1.0);
            let texts: Vec<String> = lines
                .iter()
                .map(|l| text_of(l).trim().to_string())
                .collect();
            assert!(texts.iter().all(|l| !l.ends_with('-')), "{text}: {texts:?}");
        }
        // After punctuation, the break stays.
        for (text, first) in [
            ("word.)\u{2014}next", "word.)\u{2014}"),
            (
                "\u{201c}quoted\u{201d}\u{2014}next",
                "\u{201c}quoted\u{201d}\u{2014}",
            ),
        ] {
            let lines = set_cell(&cell(text, false, 11.0), width(first) + 1.0);
            assert_eq!(text_of(&lines[0]).trim(), first, "{text}");
        }
        // Inside a word, the break stays.
        let lines = set_cell(&cell("aaaa x--yyyy", false, 11.0), width("aaaa x--") + 1.0);
        let texts: Vec<String> = lines
            .iter()
            .map(|l| text_of(l).trim().to_string())
            .collect();
        assert_eq!(texts, ["aaaa x--", "yyyy"]);
    }

    #[test]
    fn want_keeps_a_word_whole_after_opening_punctuation_and_dashes() {
        let notes = Notes(HashMap::new());
        for text in [
            "(--yes)",
            "[--flag]",
            "\u{201c}-5\u{201d}",
            "\u{ab}\u{2014}aside\u{bb}",
        ] {
            let w = Shaper::new().want(&cell(text, false, 11.0), &notes, Lang::English);
            assert!((w.min - w.max).abs() < 1e-3, "{text}: {w:?}");
            assert!(!w.wraps, "{text}: {w:?}");
        }
    }

    #[test]
    fn want_breaks_only_after_a_whole_run_of_dashes() {
        let notes = Notes(HashMap::new());
        let width = |text: &str| end_of(&set_cell(&cell(text, false, 11.0), 10_000.0)[0]);
        for (text, piece) in [("xxxxx--y", "xxxxx--"), ("word---w", "word---")] {
            let w = Shaper::new().want(&cell(text, false, 11.0), &notes, Lang::English);
            assert!((w.min - width(piece)).abs() < 0.5, "{text}: {w:?}");
        }
    }

    #[test]
    fn no_break_after_opening_punctuation_and_dashes() {
        let width = |text: &str| end_of(&set_cell(&cell(text, false, 11.0), 10_000.0)[0]);
        for word in [
            "(--yes)",
            "[--flag]",
            "\u{201c}-5\u{201d}",
            "\u{ab}\u{2014}aside\u{bb}",
        ] {
            // Room for the first line up to the word's dashes, not for
            // the whole word.
            let lead = "aaaa bbbb cccc dddd";
            let text = format!("{lead} {word}");
            let (at, dash) = word
                .char_indices()
                .rev()
                .find(|&(_, c)| c == '-' || c == '\u{2014}')
                .unwrap();
            let broken = format!("{lead} {}", &word[..at + dash.len_utf8()]);
            let lines = set_cell(&cell(&text, false, 11.0), width(&broken) + 1.0);
            let texts: Vec<String> = lines
                .iter()
                .map(|l| text_of(l).trim().to_string())
                .collect();
            assert_eq!(texts, [lead, word], "{text}");
        }
    }

    #[test]
    fn no_break_inside_a_run_of_dashes() {
        let notes = Notes(HashMap::new());
        for text in ["aaaa x--yyyy", "word---word"] {
            let para = cell(text, false, 11.0);
            let w = Shaper::new().want(&para, &notes, Lang::English);
            // Every measure from the widest piece (so no emergency break)
            // to the whole text.
            let mut width = w.min + 1.0;
            while width < w.max + 2.0 {
                let lines = set_cell(&para, width);
                let texts: Vec<String> = lines
                    .iter()
                    .map(|l| text_of(l).trim().to_string())
                    .collect();
                assert!(
                    texts.iter().all(|l| !l.starts_with('-')),
                    "{text} at {width}: {texts:?}"
                );
                width += 0.5;
            }
        }
        // Breaks after the whole run.
        let width = |text: &str| end_of(&set_cell(&cell(text, false, 11.0), 10_000.0)[0]);
        let lines = set_cell(&cell("word---word", false, 11.0), width("word---") + 1.0);
        let texts: Vec<String> = lines
            .iter()
            .map(|l| text_of(l).trim().to_string())
            .collect();
        assert_eq!(texts, ["word---", "word"]);
    }

    /// A body paragraph of `text`, not indented.
    fn body(text: &str) -> Para {
        Para {
            role: Role::Body { indent: false },
            ..cell(text, false, 11.0)
        }
    }

    /// The trimmed texts of `para`'s lines, `width` wide.
    fn line_texts(para: &Para, width: f32) -> Vec<String> {
        let lines = Shaper::new().set_at(para, &Notes(HashMap::new()), Lang::English, width);
        lines
            .iter()
            .map(|l| text_of(l).trim().to_string())
            .collect()
    }

    /// How wide `para` sets on one line.
    fn natural(para: &Para) -> f32 {
        let notes = Notes(HashMap::new());
        end_of(&Shaper::new().set_at(para, &notes, Lang::English, 10_000.0)[0])
    }

    /// Words where closing punctuation follows a dash.
    const DASH_THEN_CLOSING: [&str; 11] = [
        "to\u{2014}\u{201d}",
        "(x-)",
        "[x\u{2013}]",
        "word-\u{2019}",
        "word\u{2014}\u{bb}",
        // German closes with a left-pointing guillemet.
        "ging\u{2014}\u{ab}",
        "word-\"",
        "word--.",
        "word-,",
        "word\u{2014}\u{2026}",
        "word\u{2014}\u{203c}",
    ];

    /// The rest of the marks no line starts with, after a dash: the
    /// leaders and ellipses (UAX #14's IN); the fullwidth, vertical and
    /// small `! ?` and Arabic `; ? .` and end-of-text and triple-dot marks
    /// (EX); `‽ ⁇ ⁈ ⁉` and the fullwidth, vertical and small `: ;` (NS);
    /// and the ideographic, fullwidth, vertical and small commas and full
    /// stops (CL, but Po).
    const DASH_THEN_MARK: [&str; 36] = [
        "word\u{2014}\u{2024}",
        "word\u{2014}\u{2025}",
        "word\u{2014}\u{22ef}",
        "word\u{2014}\u{fe19}",
        "word\u{2014}\u{203d}",
        "word\u{2014}\u{2047}",
        "word\u{2014}\u{2048}",
        "word\u{2014}\u{2049}",
        "word\u{2014}\u{ff01}",
        "word\u{2014}\u{ff1f}",
        "word\u{2014}\u{fe15}",
        "word\u{2014}\u{fe16}",
        "word\u{2014}\u{fe56}",
        "word\u{2014}\u{fe57}",
        "word\u{2014}\u{61b}",
        "word\u{2014}\u{61f}",
        "word\u{2014}\u{6d4}",
        "word-\u{2026}",
        "word\u{2014}\u{61d}",
        "word\u{2014}\u{61e}",
        "word\u{2014}\u{ff1a}",
        "word\u{2014}\u{ff1b}",
        "word\u{2014}\u{fe13}",
        "word\u{2014}\u{fe14}",
        "word\u{2014}\u{fe54}",
        "word\u{2014}\u{fe55}",
        "word\u{2014}\u{3001}",
        "word\u{2014}\u{2014}\u{3002}",
        "word\u{2014}\u{ff0c}",
        "word\u{2014}\u{ff0e}",
        "word\u{2014}\u{fe10}",
        "word\u{2014}\u{fe11}",
        "word\u{2014}\u{fe12}",
        "word\u{2014}\u{fe50}",
        "word\u{2014}\u{fe51}",
        "word\u{2014}\u{fe52}",
    ];

    #[test]
    fn want_keeps_a_dash_with_the_closing_punctuation_after_it() {
        let notes = Notes(HashMap::new());
        for text in DASH_THEN_CLOSING.iter().chain(&DASH_THEN_MARK) {
            let w = Shaper::new().want(&cell(text, false, 11.0), &notes, Lang::English);
            assert!((w.min - w.max).abs() < 1e-3, "{text}: {w:?}");
            assert!(!w.wraps, "{text}: {w:?}");
        }
    }

    #[test]
    fn no_break_between_a_dash_and_closing_punctuation() {
        let lead = "aaaa bbbb going";
        for word in DASH_THEN_CLOSING {
            let text = format!("{lead} {word}");
            let last = word.chars().last().unwrap();
            let upto = format!("{lead} {}", &word[..word.len() - last.len_utf8()]);
            for (para, upto) in [
                (cell(&text, false, 11.0), cell(&upto, false, 11.0)),
                (body(&text), body(&upto)),
            ] {
                // Every measure from a little less than the line up to
                // the dash to the whole text (one where the punctuation
                // hangs into the margin, too): the punctuation never
                // starts a line.
                let mut width = natural(&upto) - 2.0;
                let whole = natural(&para);
                while width < whole + 2.0 {
                    let texts = line_texts(&para, width);
                    assert!(
                        texts.iter().all(|l| !l.starts_with(last)),
                        "{text} at {width}: {texts:?}"
                    );
                    width += 0.25;
                }
            }
        }
    }

    /// Words that open with a quote used as an opening one, then dashes.
    const QUOTE_THEN_DASHES: [&str; 7] = [
        "\"--yes\"",
        "\u{201c}--yes",
        "(\u{201c}--yes\u{201d})",
        "'-5'",
        // Swedish opens with a right double quotation mark.
        "\u{201d}-5\u{201d}",
        "\u{bb}\u{2014}aside\u{bb}",
        "(\"--yes\")",
    ];

    #[test]
    fn want_keeps_a_word_whole_after_an_opening_quote_and_dashes() {
        let notes = Notes(HashMap::new());
        for text in QUOTE_THEN_DASHES {
            let w = Shaper::new().want(&cell(text, false, 11.0), &notes, Lang::English);
            assert!((w.min - w.max).abs() < 1e-3, "{text}: {w:?}");
            assert!(!w.wraps, "{text}: {w:?}");
        }
        // After a letter, a quote closes, and the dash after it still
        // breaks: German closes with “ and «.
        let width = |text: &str| end_of(&set_cell(&cell(text, false, 11.0), 10_000.0)[0]);
        for (text, piece) in [
            ("word\"-next", "word\"-"),
            (
                "\u{201e}Hallo\u{201c}\u{2014}sagte",
                "\u{201e}Hallo\u{201c}\u{2014}",
            ),
            (
                "\u{bb}Hallo\u{ab}\u{2014}sagte",
                "\u{bb}Hallo\u{ab}\u{2014}",
            ),
        ] {
            let w = Shaper::new().want(&cell(text, false, 11.0), &notes, Lang::English);
            assert!(w.wraps, "{text}: {w:?}");
            assert!((w.min - width(piece)).abs() < 0.5, "{text}: {w:?}");
        }
    }

    #[test]
    fn no_break_after_an_opening_quote_and_dashes() {
        let lead = "aaaa bbbb cccc dddd";
        for word in QUOTE_THEN_DASHES {
            let text = format!("{lead} {word}");
            let (at, dash) = word
                .char_indices()
                .rev()
                .find(|&(_, c)| c == '-' || c == '\u{2014}')
                .unwrap();
            let upto = format!("{lead} {}", &word[..at + dash.len_utf8()]);
            for (para, upto) in [
                (cell(&text, false, 11.0), cell(&upto, false, 11.0)),
                (body(&text), body(&upto)),
            ] {
                // Room for the first line up to the word's dashes, not
                // for the whole word.
                let texts = line_texts(&para, natural(&upto) + 1.0);
                assert_eq!(texts, [lead, word], "{text}");
            }
        }
    }

    /// The lines of a markdown document's `n`th paragraph, `width` wide.
    fn set_nth_at(md: &str, n: usize, width: f32) -> Vec<SetLine> {
        let (paras, notes) = paragraphs(&parse(md), &mut no_images, &mut Shaper::new());
        Shaper::new().set_at(&paras[n], &notes, Lang::English, width)
    }

    /// Where a line's ink ends, but for what its last glyph hangs by.
    fn ink_end(line: &SetLine) -> f32 {
        let last = line.glyphs.iter().rfind(|g| g.text != " ").unwrap();
        last.x + last.advance - end_hang(last)
    }

    #[test]
    fn an_indented_first_line_with_a_long_word_stays_within_the_measure() {
        // The first piece fits the measure, not the measure less the
        // indent: it breaks within itself, not past the measure.
        let piece = end_of(&set_md_at("1234567890123-", 10_000.0)[0]);
        let width = piece + 2.0;
        let lines = set_nth_at(
            "First.\n\n1234567890123-4567890123456-7890123456789 more text here",
            1,
            width,
        );
        assert!(lines[0].glyphs[0].x > 1.0, "the first line is indented");
        for line in &lines {
            assert!(
                ink_end(line) <= width + 0.01,
                "{}: {}",
                text_of(line),
                ink_end(line)
            );
        }
    }

    #[test]
    fn a_long_hyphenated_word_in_body_text_breaks_at_its_dashes() {
        let word = "glide-stop-keeps-the-selection-across-pages-and-chapters";
        // In code, so that it is not hyphenated: every break in it is at
        // a dash or an emergency one.
        let md = format!("The test called `{word}` passes on every page we tried today.");
        let lines = set_md_at(&md, 120.0);
        assert!(lines.len() > 2);
        for line in &lines {
            assert!(
                ink_end(line) <= 120.0 + 0.01,
                "{}: {}",
                text_of(line),
                ink_end(line)
            );
            let text = text_of(line);
            let last = text.split_whitespace().last().unwrap_or("");
            // The mark that joins code to the next line.
            let last = last.trim_end_matches('\u{ad}');
            assert!(
                last.ends_with('-')
                    || md
                        .split(|c: char| c.is_whitespace() || c == '`')
                        .any(|w| w.ends_with(last)),
                "{text:?}"
            );
        }
    }

    #[test]
    fn set_within_shifts_and_narrows() {
        let (paras, notes) = paragraphs(&parse(LONG), &mut no_images, &mut Shaper::new());
        let lines = Shaper::new().set_within(&paras[0], &notes, Lang::English, 20.0, 100.0);
        assert!(lines.len() > 5);
        for line in &lines {
            // Within, but for what its edge glyphs hang by.
            let first = &line.glyphs[0];
            assert!(first.x + start_hang(first) >= 20.0 - 1e-3);
            assert!(line.glyphs.iter().skip(1).all(|g| g.x >= 20.0 - 1e-3));
            let last = line.glyphs.iter().rfind(|g| g.text != " ").unwrap();
            assert!(
                last.x + last.advance - end_hang(last) <= 120.0 + 0.5,
                "{}",
                text_of(line)
            );
        }
    }

    #[test]
    fn styles_choose_faces() {
        let lines = set_md("plain *em* **st**");
        let face = |text: &str| {
            lines[0]
                .glyphs
                .iter()
                .find(|g| g.text == text)
                .unwrap()
                .face
        };
        for text in ["p", "e", "s"] {
            let family = noido_fonts::faces()[usize::from(face(text).0)].family;
            assert_eq!(family, "Libron");
        }
        assert_ne!(face("p"), face("e"));
        assert_ne!(face("p"), face("s"));
        assert_ne!(face("e"), face("s"));
    }

    #[test]
    fn strikethrough_and_links_decorate_their_glyphs() {
        let lines = set_md("a ~~gone~~ b [link](http://x.org) c");
        let line = &lines[0];
        assert_eq!(line.decorations.len(), 2, "{line:#?}");
        let strike = line
            .decorations
            .iter()
            .find(|d| d.0 == Decoration::Strike)
            .unwrap();
        let g = line.glyphs.iter().find(|g| g.text == "g").unwrap();
        assert!((strike.1 - g.x).abs() < 1e-3 && strike.2 > strike.1);
        assert_eq!(line.links.len(), 1);
        assert_eq!(line.links[0].0, "http://x.org");
        let l = line.glyphs.iter().find(|g| g.text == "l").unwrap();
        assert!((line.links[0].1 - l.x).abs() < 1e-3);
    }

    /// What a line draws for its styles: decorations and links.
    type Drawn = (Vec<(Decoration, f32, f32)>, Vec<(String, f32, f32)>);

    /// What `styles` draw on `line`, by looking at each of its glyphs for
    /// each of them.
    fn looked_for(line: &SetLine, styles: &[Styled]) -> Drawn {
        let mut found = Drawn::default();
        for styled in styles {
            let (kind, link) = match &styled.style {
                Style::Strikethrough => (Some(Decoration::Strike), None),
                Style::Link { dest } => (Some(Decoration::Underline), Some(dest.clone())),
                Style::FootnoteRef { label } => (None, Some(format!("#^{label}"))),
                _ => continue,
            };
            let mut extent: Option<(f32, f32)> = None;
            let mut before = None;
            for g in &line.glyphs {
                let inside = match g.drawn() {
                    Some(d) => {
                        before = Some(d.end);
                        styled.drawn.start <= d.start && d.end <= styled.drawn.end
                    }
                    None => {
                        g.text == "\u{ad}"
                            && extent.is_some()
                            && before.is_some_and(|b| b < styled.drawn.end)
                    }
                };
                if inside {
                    let (x0, x1) = extent.unwrap_or((g.x, g.x + g.advance));
                    extent = Some((x0.min(g.x), x1.max(g.x + g.advance)));
                }
            }
            let Some((x0, x1)) = extent else { continue };
            found.0.extend(kind.map(|k| (k, x0, x1)));
            found.1.extend(link.map(|l| (l, x0, x1)));
        }
        found
    }

    /// Sets `md` in a narrow measure, with links over `overlapping` added,
    /// and checks that every line has what its styles draw there.
    fn assert_every_style_is_drawn(name: &str, md: &str, overlapping: &[Range<usize>]) {
        let (mut paras, notes) = paragraphs(&parse(md), &mut no_images, &mut Shaper::new());
        let para = &mut paras[0];
        for (n, drawn) in overlapping.iter().enumerate() {
            para.text.styles.push(Styled {
                style: Style::Link {
                    dest: format!("#{n}"),
                },
                span: drawn.clone(),
                drawn: drawn.clone(),
            });
        }
        let lines = Shaper::new().set_at(para, &notes, Lang::English, 90.0);
        let mut drawn = 0;
        for (n, line) in lines.iter().enumerate() {
            let found = looked_for(line, &para.text.styles);
            drawn += found.0.len() + found.1.len();
            assert_eq!(
                (&line.decorations, &line.links),
                (&found.0, &found.1),
                "{name}, line {n}"
            );
        }
        assert!(drawn > 0, "{name}: nothing to draw");
    }

    /// Whatever the directions, a line's glyphs come from left to right in
    /// the order of the text, and the lines after each other.
    #[test]
    fn glyphs_are_in_the_text_s_order_whatever_the_direction() {
        let hebrew = "\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd}";
        let points = "\u{5d1}\u{5bc}\u{5b0}\u{5e8}\u{5b5}\u{5d0} \u{5d1}\u{5bc}\u{5b8}";
        let arabic = "\u{633}\u{644}\u{627}\u{645} \u{644}\u{627}";
        for text in [
            format!("{hebrew} {hebrew}"),
            format!("{hebrew} 1948 ({hebrew}), 3.5 \u{2013} [{hebrew}]"),
            format!("English {hebrew} English {arabic} 12 English"),
            format!("{hebrew} English words {hebrew} fine 12 {arabic}"),
            format!("{points} **{points}** *{hebrew}* {points}"),
            format!("a `{hebrew} code {hebrew}` b [{hebrew} link {hebrew}](#x) c"),
            format!("a {hebrew}[^1] {hebrew}[^1] b\n\n[^1]: n\n"),
            format!("\u{202e}abc 12\u{202c} x \u{2067}a {hebrew} 1\u{2069} \u{200f}!\u{200f} b"),
            format!("# {hebrew} 12 a {hebrew}"),
            format!("```\n{hebrew} = {hebrew}; // {hebrew}\n{hebrew} 1 {hebrew}\n```"),
        ] {
            for width in [60.0, 150.0, 1000.0] {
                let lines = set_md_at(&text, width);
                let glyphs = || lines.iter().flat_map(|l| &l.glyphs);
                let at: Vec<usize> = (glyphs()).filter_map(|g| Some(g.drawn()?.start)).collect();
                assert!(at.len() > 8 && at.is_sorted(), "{text:?} {at:?}");
                for line in &lines {
                    let with_text = line.glyphs.iter().filter(|g| !g.text.is_empty());
                    let x: Vec<f32> = with_text.map(|g| g.x).collect();
                    assert!(x.is_sorted(), "{text:?} {x:?}");
                }
            }
        }
    }

    #[test]
    fn styles_are_drawn_in_right_to_left_text() {
        // "shalom olam", several times over.
        let words = |n| "\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd} ".repeat(n);
        let (few, many) = (words(2), words(8));
        let few = few.trim_end();
        assert_every_style_is_drawn(
            "a link, then a bold word",
            &format!("{many}[{few}](#x) {many}**{few}** {many}"),
            &[],
        );
        assert_every_style_is_drawn(
            "struck text, then a number",
            &format!("{many}~~{few}~~ {many}1234 {many}"),
            &[],
        );
        assert_every_style_is_drawn(
            "a phrase in left-to-right text, partly linked",
            &format!(
                "Some words before {many}[{few} **{few}** {few}](#x) {many}and some after it."
            ),
            &[],
        );
        assert_every_style_is_drawn(
            "notes",
            &format!(
                "{many}{few}[^a] {many}**{few}** {many}{few}[^b] {many}\n\n[^a]: A.\n\n[^b]: B.\n"
            ),
            &[],
        );
        // From a book: one link within another, one over the end of both.
        assert_every_style_is_drawn(
            "overlapping links",
            &format!("{many}**{few}** {many}"),
            &[18..54, 0..90, 72..180],
        );
    }

    /// The lines of `md` at `width` that end in an added hyphen.
    fn hyphenated_lines(md: &str, width: f32) -> Vec<SetLine> {
        let lines = set_md_at(md, width);
        let hyphenated: Vec<_> = lines
            .into_iter()
            .filter(|l| {
                l.glyphs
                    .last()
                    .is_some_and(|g| g.text == "\u{ad}" && g.advance > 0.0)
            })
            .collect();
        assert!(!hyphenated.is_empty(), "no hyphen in {md:?}");
        hyphenated
    }

    #[test]
    fn a_link_underline_covers_the_hyphen_added_inside_it() {
        let md = "[Internationalization representation extraordinarily documentation \
                  typographers wonderfully](http://x.org)";
        for line in hyphenated_lines(md, 60.0) {
            let h = line.glyphs.last().unwrap();
            let end = h.x + h.advance;
            assert_eq!(line.decorations.len(), 1, "{line:#?}");
            let (kind, _, x1) = line.decorations[0];
            assert_eq!(kind, Decoration::Underline);
            assert!((x1 - end).abs() < 1e-3, "{x1} short of {end}");
            assert_eq!(line.links.len(), 1);
            assert!((line.links[0].2 - end).abs() < 1e-3, "{line:#?}");
        }
    }

    #[test]
    fn a_hyphen_outside_a_link_or_after_its_end_is_not_underlined() {
        // No link: no decoration at all.
        for line in hyphenated_lines(
            "Internationalization representation extraordinarily documentation",
            60.0,
        ) {
            assert!(line.decorations.is_empty() && line.links.is_empty());
        }
        // The link ends where the word breaks: "Representa-tion".
        let md = "[Representa](http://x.org)tion extra";
        let lines = hyphenated_lines(md, 70.0);
        let first = &lines[0];
        assert_eq!(text_of(first), "Representa\u{ad}", "{first:#?}");
        let h = first.glyphs.last().unwrap();
        assert_eq!(first.decorations.len(), 1, "{first:#?}");
        assert!(first.decorations[0].2 <= h.x + 1e-3, "{first:#?}");
        assert!(first.links[0].2 <= h.x + 1e-3, "{first:#?}");
        // The link starts right after the break: "Represen-tation".
        let md = "Represen[tation](http://x.org) extra";
        let lines = hyphenated_lines(md, 60.0);
        let first = &lines[0];
        assert_eq!(text_of(first), "Represen\u{ad}", "{first:#?}");
        assert!(first.decorations.is_empty(), "{first:#?}");
        assert!(first.links.is_empty(), "{first:#?}");
    }

    #[test]
    fn an_image_is_its_alt_text_and_a_task_box_a_box() {
        let lines = set_md("![a cat](c.png) end");
        assert!(text_of(&lines[0]).starts_with("a cat end"));
        let drawn: Vec<_> = lines[0].glyphs[..5].iter().map(|g| g.drawn()).collect();
        assert_eq!(drawn, [Some(0..3), None, None, None, None]);
        let lines = set_md("- [x] done\n");
        assert!(text_of(&lines[0]).contains('\u{2611}'));
    }

    #[test]
    fn drawn_ranges_never_overlap_and_cover_the_text() {
        let md = "An office *em* [l](http://u.org) ![a cat](c.png) text[^n][^m] `code` \
                  word  \nnext internationalization representation.\n\n\
                  - [x] task with ![](x.png) a documentation\n\n\
                  1. extraordinarily wonderfully\n\n[^n]: Note one.\n\n[^m]: Note two.\n";
        let (paras, notes) = paragraphs(&parse(md), &mut no_images, &mut Shaper::new());
        let mut shaper = Shaper::new();
        for width in [60.0, 120.0, MEASURE] {
            for para in &paras {
                let lines = shaper.set_at(para, &notes, Lang::English, width);
                let mut covered = vec![false; para.text.string.len()];
                let mut end = 0;
                for g in lines.iter().flat_map(|l| &l.glyphs) {
                    let Some(r) = g.drawn() else { continue };
                    assert!(r.start >= end, "{r:?} after {end}: {lines:#?}");
                    end = r.end;
                    covered[r.clone()].fill(true);
                }
                for (i, &c) in covered.iter().enumerate() {
                    assert!(
                        c || para.text.string.as_bytes()[i] == b'\n',
                        "byte {i} of {:?} at {width}",
                        para.text.string
                    );
                }
            }
        }
    }

    /// An image that isn't shown stands there as its description, which may
    /// be shaped as one with the text before it or after it: a loose accent,
    /// a ligature.
    #[test]
    fn a_stand_in_shaped_with_the_text_beside_it_keeps_the_text_s_places() {
        let before = [
            "",
            "x",
            "x f",
            "*f",
            "\u{5d0}",
            "\u{1f469}",
            "\u{600}",
            "1",
            "`x`",
        ];
        let alts = [
            "\u{301}a",
            "\u{301}",
            "fi b",
            "i",
            "\u{5b0}\u{5d1} c",
            "\u{200d}\u{1f467} d",
            "\u{fe0f}\u{20e3} e",
            "\u{fe0f}",
            "\u{1f3fd} f",
            "\u{93f}\u{915}",
            "\u{600}",
            "ab\u{200d}",
        ];
        let after = [
            "",
            " y",
            "\u{301}z",
            "i w",
            "\u{200d}\u{1f467}",
            "\u{fe0f} v",
        ];
        let mut shaper = Shaper::new();
        for (before, alt, after) in before.iter().flat_map(|b| {
            let of = move |a| after.map(move |after| (*b, a, after));
            alts.into_iter().flat_map(of)
        }) {
            let close = if before.starts_with('*') { "*" } else { "" };
            let md = format!("{before}[![{alt}](none.png)](http://u.org){close}{after}");
            let (paras, notes) = paragraphs(&parse(&md), &mut no_images, &mut shaper);
            let string = &paras[0].text.string;
            for width in [20.0, MEASURE] {
                let lines = shaper.set_at(&paras[0], &notes, Lang::English, width);
                let mut end = 0;
                for g in lines.iter().flat_map(|l| &l.glyphs) {
                    let Some(r) = g.drawn() else { continue };
                    assert_eq!(r.start, end, "{md:?}: {lines:#?}");
                    assert!(string.get(r.clone()).is_some(), "{r:?} of {md:?}");
                    end = r.end;
                }
                assert_eq!(end, string.len(), "{md:?}: {lines:#?}");
                // The image's link is there, if the image has a glyph that
                // is of nothing else.
                let part = |c| "\u{301}\u{fe0f}\u{200d}\u{600}i".contains(c);
                if !alt.chars().all(part) && !after.starts_with(part) {
                    let linked = lines.iter().any(|l| !l.links.is_empty());
                    assert!(linked, "{md:?}: {lines:#?}");
                }
            }
        }
    }

    /// An image in the line is one glyph, whatever the text before it would
    /// be shaped as one with.
    #[test]
    fn an_image_beside_loose_marks_is_drawn() {
        let mut shaper = Shaper::new();
        for before in [
            "",
            "x",
            "\u{600}",
            "x\u{200d}",
            "\u{1f469}\u{200d}",
            "\u{5d0}",
        ] {
            for after in ["", "\u{301}", "\u{200d}\u{1f467}", "\u{fe0f}", "\u{20e3}"] {
                let md = format!("{before}![a](a.png){after} y");
                let mut found = |_: &str, _, _| Some((ImageId::test(1), (8.0, 8.0)));
                let (paras, notes) = paragraphs(&parse(&md), &mut found, &mut shaper);
                let lines = shaper.set(&paras[0], &notes, Lang::English);
                let glyphs = lines.iter().flat_map(|l| &l.glyphs);
                let images = glyphs.filter(|g| g.image.is_some()).count();
                assert_eq!(images, 1, "{md:?}: {lines:#?}");
            }
        }
    }

    #[test]
    fn a_no_break_space_neither_breaks_nor_stretches() {
        let md = "aaaa bbbb\u{a0}cccc";
        let lines = set_md_at(md, 60.0);
        let text: Vec<String> = lines.iter().map(text_of).collect();
        assert!(
            text.iter().any(|t| t.contains("bbbb\u{a0}cccc")),
            "{text:?}"
        );
        let nbsp: Vec<_> = lines
            .iter()
            .flat_map(|l| &l.glyphs)
            .filter(|g| g.text == "\u{a0}")
            .collect();
        assert_eq!(nbsp.len(), 1);
        // Not stretched: as wide as when set alone on a loose last line.
        let alone = set_md("bbbb\u{a0}cccc");
        let natural = alone[0].glyphs.iter().find(|g| g.text == "\u{a0}").unwrap();
        assert!((nbsp[0].advance - natural.advance).abs() < 1e-3);
    }

    #[test]
    fn headings_are_bold_sans_and_ragged() {
        let (paras, notes) =
            paragraphs(&parse("## A heading\n"), &mut no_images, &mut Shaper::new());
        let lines = Shaper::new().set(&paras[0], &notes, Lang::English);
        let g = &lines[0].glyphs[0];
        let face = &noido_fonts::faces()[usize::from(g.face.0)];
        assert_eq!(face.family, "Libertinus Sans");
        assert_eq!(face.weight, 700);
        assert!((g.size - 14.0).abs() < 1e-3);

        let long = "## The very long heading of a chapter which surely needs several lines to \
                    be set in a narrow measure\n";
        let (paras, notes) = paragraphs(&parse(long), &mut no_images, &mut Shaper::new());
        let lines = Shaper::new().set(&paras[0], &notes, Lang::English);
        assert!(lines.len() > 1);
        assert!(
            lines[..lines.len() - 1]
                .iter()
                .any(|l| end_of(l) < MEASURE - 1.0)
        );
    }

    #[test]
    fn a_hard_break_ends_a_line() {
        let lines = set_md("one  \ntwo\n");
        assert_eq!(lines.len(), 2, "{lines:#?}");
    }

    #[test]
    fn a_ligature_is_one_glyph_with_all_its_characters() {
        let lines = set_md("office");
        let ligature = lines[0].glyphs.iter().find(|g| g.text.chars().count() > 1);
        assert!(ligature.is_some(), "{lines:#?}");
    }

    #[test]
    fn a_line_has_a_height_and_an_ascent_within_it() {
        let lines = set_md("Text.");
        assert_eq!(lines[0].height, 14.0);
        assert!(lines[0].ascent > 0.0 && lines[0].ascent < 14.0);
    }

    fn family(g: &SetGlyph) -> &'static str {
        noido_fonts::faces()[usize::from(g.face.0)].family
    }

    /// The family and glyph id `sign` is drawn with in the first
    /// paragraph of `md`.
    fn drawn_by(md: &str, sign: &str) -> (&'static str, u16) {
        let lines = set_md(md);
        let g = lines
            .iter()
            .flat_map(|l| &l.glyphs)
            .find(|g| g.text == sign)
            .unwrap_or_else(|| panic!("no {sign:?} in {lines:#?}"));
        (family(g), g.id)
    }

    #[test]
    fn pocketbook_has_no_thicker_letters() {
        for md in ["# a *b*", "# a ***b***", "***b***"] {
            let lines = set_md(md);
            assert!(lines[0].glyphs.iter().all(|g| !g.thick), "{md}");
        }
    }

    /// Sets paragraphs on an A4 page, with `text` as the text font.
    fn a4_in(text: &str) -> Shaper {
        Shaper::with_style(House::from(&noido_core::Typography {
            text: text.to_owned(),
            ..noido_core::Typography::a4()
        }))
    }

    /// The lines of the first paragraph of `md`, `width` wide.
    fn set_in(text: &str, md: &str, width: f32) -> Vec<SetLine> {
        let mut shaper = a4_in(text);
        let (paras, notes) = paragraphs(&parse(md), &mut no_images, &mut shaper);
        shaper.set_at(&paras[0], &notes, Lang::English, width)
    }

    #[test]
    fn a_character_no_font_has_takes_the_same_room_in_alegreya_sans() {
        // The text of each, and its width in hundredths of a point.
        let missing = |font: &str, md: &str| -> Vec<(String, i32)> {
            let lines = set_in(font, md, 300.0);
            let glyphs = lines.iter().flat_map(|l| &l.glyphs);
            let missing = glyphs.filter(|g| g.id == 0);
            missing
                .map(|g| (g.text.to_string(), (g.advance * 100.0).round() as i32))
                .collect()
        };
        for word in ["\u{706f}\u{53f0}", "\u{645}\u{64e}\u{646}", "e\u{1e8d0}"] {
            for md in [
                format!("a {word} b"),
                format!("a **{word}** b"),
                format!("a *{word}* b"),
                format!("a ***{word}*** b"),
                format!("# a {word} b"),
                format!("- {word}"),
            ] {
                let serif = missing("Libertinus Serif", &md);
                assert!(!serif.is_empty(), "{md}");
                assert_eq!(missing("Alegreya Sans", &md), serif, "{md}");
            }
        }
        // These show nothing, in any font.
        for md in ["a\u{200d}b", "a\u{ad}b", "a\u{200b}b", "a\u{2060}b"] {
            assert_eq!(missing("Alegreya Sans", md), [], "{md:?}");
        }
    }

    #[test]
    fn thicker_letters_take_no_room_from_the_spaces_between_words() {
        for font in ["Libertinus Sans", "Alegreya Sans"] {
            let spaces = |md: &str, width: f32| -> Vec<f32> {
                let lines = set_in(font, md, width);
                let glyphs = lines.iter().flat_map(|l| &l.glyphs);
                let spaces = glyphs.filter(|g| g.text == " " && g.advance > 0.0);
                spaces.map(|g| g.advance).collect()
            };
            let least = |all: Vec<f32>| all.into_iter().fold(f32::INFINITY, f32::min);
            let taken = 12.0 * crate::draw::THICKER;
            let italic = spaces("*a a*", 300.0)[0];
            let both = spaces("***a a***", 300.0)[0];
            assert!((both - italic - taken).abs() < 0.01, "{font}: {both}");

            // The tightest there are.
            let mut tightest = f32::INFINITY;
            for width in 200..260 {
                tightest = tightest.min(least(spaces(&format!("***{LONG}***"), width as f32)));
            }
            assert!(tightest < both - 0.1, "{font}: no tight line in the test");
            // An eighth of an em at least: less runs together.
            let shrunk = (italic * 2.0 / 3.0).max(12.0 / 8.0);
            assert!(tightest - taken > shrunk - 0.01, "{font}: {tightest}");
        }
    }

    #[test]
    fn a_no_break_space_between_thicker_letters_is_as_wide_as_a_space() {
        for md in ["***a a***", "***a\u{a0}a***"] {
            let line = &set_in("Alegreya Sans", md, 300.0)[0];
            let [_, space, after] = &line.glyphs[..] else {
                panic!("{line:?}");
            };
            let italic = set_in("Alegreya Sans", "*a a*", 300.0)[0].glyphs[1].advance;
            assert!(space.advance > italic + 0.1, "{md:?}: {}", space.advance);
            assert!((space.x + space.advance - after.x).abs() < 0.01, "{md:?}");
        }
    }

    #[test]
    fn a_list_in_alegreya_sans_has_the_bullets_of_libertinus_sans() {
        let first = |md: &str| {
            let g = set_in("Alegreya Sans", md, 300.0)[0].glyphs[0].clone();
            assert_ne!(g.id, 0, "{md}");
            (g.text.clone(), family(&g))
        };
        assert_eq!(first("- a"), ("\u{2022}".into(), "Libertinus Sans"));
        assert_eq!(first("1. a"), ("1".into(), "Alegreya Sans"));
        // One in the text is a character as any other.
        assert_eq!(first("\u{2022} a"), ("\u{2022}".into(), "Alegreya Sans"));
        // It is no taller than text, or it would hang lower at a figure.
        let mut shaper = a4_in("Alegreya Sans");
        let mut ascent = |m| shaper.marker_line(m, Lang::English).unwrap().ascent;
        assert_eq!(ascent("\u{2022}"), ascent("1."));
    }

    #[test]
    fn plain_signs_the_text_fonts_lack_are_drawn_with_the_code_font() {
        for sign in ["\u{2713}", "\u{2717}", "\u{2611}", "\u{2610}", "\u{26a0}"] {
            for md in [
                format!("a {sign} b"),
                format!("**a {sign} b**"),
                format!("*a {sign} b*"),
                format!("# a {sign} b"),
                format!("`a {sign} b`"),
            ] {
                let (family, id) = drawn_by(&md, sign);
                assert_eq!(family, "Monaspace Neon", "{md}");
                assert_ne!(id, 0, "{md}");
            }
        }
    }

    /// How many times a position is tested against a code span when `md`
    /// is set.
    fn span_tests(md: &str) -> usize {
        SPAN_TESTS.set(0);
        set_md(md);
        SPAN_TESTS.get()
    }

    #[test]
    fn code_within_code_is_one_span() {
        let mut text = noido_blocks::Text::default();
        text.push("a bc\u{2713}d e", 0..9);
        // As a book's elements close: the inner one first.
        for drawn in [2..3, 3..4, 2..8] {
            text.styles.push(noido_blocks::Styled {
                style: Style::Code,
                span: drawn.clone(),
                drawn,
            });
        }
        let para = Para {
            text,
            ..paragraphs(&parse("a"), &mut no_images, &mut Shaper::new())
                .0
                .remove(0)
        };
        let shape = Shape::new(&para, &Notes(HashMap::new()));
        assert_eq!(shape.code.0.len(), 1);
        assert_eq!(shape.code.0[0], 2..8);
        let inside = |at| shape.code_at(at).is_some();
        assert_eq!(
            [0, 1, 2, 4, 7, 8].map(inside),
            [false, false, true, true, true, false]
        );
    }

    #[test]
    fn a_run_is_not_tested_against_every_code_span() {
        // Every span is a run of its own; halving finds the span.
        for n in [100, 800] {
            let tests = span_tests(&"`a` b ".repeat(n));
            let halvings = n.ilog2() as usize + 1;
            assert!(tests <= 2 * n * halvings, "{n}: {tests}");
        }
    }

    #[test]
    fn a_paragraph_is_not_searched_once_for_every_span_in_it() {
        let notes = |n| format!("{}\n\n[^a]: Note.\n", "a[^a] b ".repeat(n));
        let all: [(&str, &dyn Fn(usize) -> String); 6] = [
            ("code", &|n| "`a` b ".repeat(n)),
            ("links", &|n| "[a](#x) b ".repeat(n)),
            ("struck", &|n| "~~a~~ b ".repeat(n)),
            ("notes", &notes),
            ("images", &|n| "![a](b.png) b\n".repeat(n)),
            ("nested", &|n| "[*a **b `c`***](#x) ".repeat(n)),
        ];
        for (name, md) in all {
            for n in [100, 800] {
                // Halving finds a span; a few searches for each span and
                // each word.
                STEPS.set(0);
                set_md(&md(n));
                let steps = STEPS.get();
                let halvings = n.ilog2() as usize + 1;
                assert!(steps <= 60 * n * halvings, "{name}, {n}: {steps}");
            }
        }
    }

    #[test]
    fn a_paragraph_is_read_once_for_hyphens_however_many_breaks_it_has() {
        let piece = "internationalization of documentation\\\n";
        for n in [100, 800] {
            let md = piece.repeat(n);
            HYPHEN_CHARS.set(0);
            let lines = set_md(&md);
            assert!(lines.len() >= n, "{} lines", lines.len());
            let read = HYPHEN_CHARS.get();
            assert!(read <= md.len(), "{n} breaks: {read} of {}", md.len());
        }
        // A heading is not hyphenated, nor is code.
        HYPHEN_CHARS.set(0);
        set_md("# internationalization");
        set_md("```\ninternationalization\n```");
        assert_eq!(HYPHEN_CHARS.get(), 0);
    }

    #[test]
    fn a_run_of_letters_is_not_looked_for_among_the_code_spans() {
        assert_eq!(span_tests("a `b` *c* **d** e"), span_tests("`b`"));
    }

    #[test]
    fn signs_a_text_font_has_stay_in_it() {
        assert_eq!(drawn_by("a \u{2605} b", "\u{2605}").0, "Libertinus Serif");
        assert_eq!(drawn_by("a \u{2714} b", "\u{2714}").0, "Libertinus Serif");
        assert_eq!(drawn_by("a \u{2192} b", "\u{2192}").0, "Libertinus Serif");
        assert_eq!(drawn_by("# a \u{2605} b", "\u{2605}").0, "Libertinus Sans");
        assert_eq!(drawn_by("a \u{a9} b", "\u{a9}").0, "Libron");
    }

    #[test]
    fn a_done_and_an_open_task_have_boxes_that_differ() {
        let (family, done) = drawn_by("- [x] a task\n", "\u{2611}");
        let (other, open) = drawn_by("- [ ] a task\n", "\u{2610}");
        assert_eq!((family, other), ("Monaspace Neon", "Monaspace Neon"));
        assert_ne!(done, open);
    }

    /// A line of `sign`, alone or beside a letter, has the height and the
    /// baseline of a line of letters.
    fn sits_as_a_letter(sign: &str) {
        for wrap in ["%", "**%**", "*%*", "# %", "## %", "- %", "```\n%\n```"] {
            let box_of = |text: &str| {
                let lines = set_md(&wrap.replace('%', text));
                (lines[0].height, lines[0].ascent)
            };
            let letter = box_of("x");
            assert_eq!(box_of(sign), letter, "{wrap}");
            assert_eq!(box_of(&format!("x {sign}")), letter, "{wrap}");
        }
        // In inline code, the code font's.
        let code = set_md("`x`")[0].ascent;
        assert_eq!(set_md(&format!("`{sign}`"))[0].ascent, code);
        assert_eq!(
            set_md(&format!("`x` {sign}"))[0].ascent,
            set_md("`x` x")[0].ascent
        );
    }

    #[test]
    fn a_plain_sign_does_not_move_the_baseline() {
        sits_as_a_letter("\u{2713}");
    }

    /// Where an emoji may be, `%` standing for it.
    const PLACES: [&str; 8] = [
        "a % b",
        "**a % b**",
        "*a % b*",
        "***a % b***",
        "# a % b",
        "- a % b",
        "`a % b`",
        "```\na % b\n```",
    ];

    #[test]
    fn emoji_are_drawn_wherever_they_are() {
        for sign in ["\u{2705}", "\u{274c}", "\u{27a1}", "\u{1f680}", "\u{1f600}"] {
            for place in PLACES {
                let md = place.replace('%', sign);
                let (family, id) = drawn_by(&md, sign);
                assert_eq!(family, "Noto Emoji", "{md}");
                assert_ne!(id, 0, "{md}");
            }
        }
    }

    #[test]
    fn a_sign_keeps_its_font_whatever_variation_is_asked_for() {
        for place in PLACES {
            for sign in [
                "\u{26a0}", "\u{2611}", "\u{2610}", "\u{2713}", "\u{2717}", "\u{2714}", "\u{2716}",
                "\u{2605}", "\u{a9}", "1", "#",
            ] {
                let plain = drawn_by(&place.replace('%', sign), sign);
                assert_ne!(plain.0, "Noto Emoji", "{sign} in {place}");
                for selector in ["\u{fe0f}", "\u{fe0e}"] {
                    let asked = format!("{sign}{selector}");
                    let md = place.replace('%', &asked);
                    assert_eq!(drawn_by(&md, &asked), plain, "{asked:?} in {place}");
                }
            }
        }
    }

    #[test]
    fn an_emoji_the_code_font_has_too_is_drawn_as_its_neighbours() {
        for sign in [
            "\u{1f512}",
            "\u{1f41b}",
            "\u{26a1}",
            "\u{2b50}",
            "\u{1f550}",
            "\u{2b05}",
            "\u{2b06}\u{fe0f}",
            "\u{2b07}",
            "\u{1f170}",
            "\u{1f171}\u{fe0f}",
            "\u{1f17e}",
            "\u{1f17f}",
        ] {
            for place in PLACES {
                let md = place.replace('%', sign);
                let (family, id) = drawn_by(&md, sign);
                assert_eq!(family, "Noto Emoji", "{md}");
                assert_ne!(id, 0, "{md}");
            }
        }
        sits_as_a_letter("\u{1f512}");
    }

    #[test]
    fn whatever_unicode_shows_as_an_emoji_is_from_the_emoji_font() {
        use icu_properties::props::{EmojiModifier, EmojiPresentation, RegionalIndicator};
        use icu_properties::{CodePointSetData, CodePointSetDataBorrowed};
        let has = |set: CodePointSetDataBorrowed<'_>, c| set.contains(c);
        let emoji: Vec<char> = ('\u{80}'..=char::MAX)
            .filter(|&c| has(CodePointSetData::new::<EmojiPresentation>(), c))
            // These join what they follow.
            .filter(|&c| !has(CodePointSetData::new::<EmojiModifier>(), c))
            .filter(|&c| !has(CodePointSetData::new::<RegionalIndicator>(), c))
            .collect();
        assert!(emoji.len() > 1000);
        let row: String = emoji.iter().map(|c| format!("{c} ")).collect();
        for md in [row.clone(), format!("# {row}"), format!("```\n{row}\n```")] {
            let lines = set_md(&md);
            let glyphs = lines.iter().flat_map(|l| &l.glyphs);
            let other: Vec<_> = glyphs
                .filter(|g| g.text.starts_with(|c| emoji.contains(&c)))
                // Newer than the font: a box.
                .filter(|g| g.id != 0 && family(g) != "Noto Emoji")
                .map(|g| (&g.text, family(g)))
                .collect();
            assert!(other.is_empty(), "{other:?}");
        }
    }

    #[test]
    fn a_selector_or_a_joiner_alone_changes_no_font() {
        for place in PLACES {
            for sign in [" ", "1", "#", "*"] {
                // Between letters: a space at an end would be dropped. An
                // asterisk is markup, except in code.
                let set = |after: &str| {
                    let escape = if sign == "*" && !place.contains('`') {
                        "\\"
                    } else {
                        ""
                    };
                    let lines = set_md(&place.replace('%', &format!("x{escape}{sign}{after}x")));
                    let glyphs = lines[0].glyphs.iter();
                    glyphs
                        .filter(|g| g.advance > 0.0)
                        .map(|g| (family(g), g.id, g.x))
                        .collect::<Vec<_>>()
                };
                let plain = set("");
                assert!(plain.iter().all(|g| g.0 != "Noto Emoji"));
                for after in [
                    "\u{fe0f}",
                    "\u{fe0e}",
                    "\u{200d}",
                    "\u{fe0f}\u{200d}\u{fe0f}",
                ] {
                    assert_eq!(set(after), plain, "{sign:?} and {after:?} in {place}");
                }
            }
        }
    }

    /// The one paragraph `md` makes, and its notes.
    fn only(md: &str) -> (Para, Notes) {
        let (mut paras, notes) = paragraphs(&parse(md), &mut no_images, &mut Shaper::new());
        assert!(!paras.is_empty(), "{md:.40}");
        (paras.remove(0), notes)
    }

    /// The text of `lines`, without the added hyphens.
    fn all_text(lines: &[SetLine]) -> String {
        let glyphs = lines.iter().flat_map(|l| &l.glyphs);
        glyphs
            .filter(|g| g.text != "\u{ad}")
            .map(|g| g.text.as_str())
            .collect()
    }

    /// While it lives, this thread's paragraphs can have [`FEW`] styles.
    /// Shaping one checks that parley gets no more than those take.
    struct FewStyles;

    const FEW: usize = 20;

    /// So many that some lines are past those with styles, whatever is in
    /// them.
    const TOO_MANY: usize = 4 * FEW;

    impl FewStyles {
        fn allowed() -> Self {
            STYLE_LIMIT.set(FEW);
            FewStyles
        }
    }

    impl Drop for FewStyles {
        fn drop(&mut self) {
            STYLE_LIMIT.set(MAX_STYLED);
        }
    }

    /// Sets a paragraph of [`TOO_MANY`] times `md`, whose text is `text`:
    /// all of it has to be there.
    fn set_too_many(md: &str, text: &str) -> Vec<SetLine> {
        let (para, notes) = only(&format!("{}\n\n[^n]: Note.\n", md.repeat(TOO_MANY)));
        let lines = Shaper::new().set(&para, &notes, hypher::Lang::English);
        let all = all_text(&lines);
        assert!(
            all.trim_end() == text.repeat(TOO_MANY).trim_end(),
            "{md:?}: {all:.80}"
        );
        lines
    }

    #[test]
    fn more_bold_than_a_paragraph_can_have_styles_is_still_text() {
        let _few = FewStyles::allowed();
        let lines = set_too_many("**a** b ", "a b ");
        let bold = |line: &SetLine| {
            let a = line.glyphs.iter().find(|g| g.text == "a").unwrap();
            let b = line.glyphs.iter().find(|g| g.text == "b").unwrap();
            a.face != b.face
        };
        assert!(bold(&lines[0]), "the first are bold");
        assert!(!bold(&lines[lines.len() - 2]), "the last are plain");
    }

    #[test]
    fn more_code_than_a_paragraph_can_have_styles_is_still_text() {
        let _few = FewStyles::allowed();
        set_too_many("`a` b ", "a b ");
    }

    #[test]
    fn nested_styles_past_what_a_paragraph_can_have_are_still_text() {
        let _few = FewStyles::allowed();
        let lines = set_too_many("[*a **b** `c`*](#x) d ", "a b c d ");
        let links: usize = lines.iter().map(|l| l.links.len()).sum();
        // One on two lines is there twice.
        assert!(links >= TOO_MANY, "{links}");
        let last = lines[lines.len() - 2].links.last().unwrap();
        assert!(last.0 == "#x" && last.2 > last.1, "{last:?}");
    }

    #[test]
    fn more_links_than_a_paragraph_can_have_styles_leave_it_its_styles() {
        let _few = FewStyles::allowed();
        // Links take none.
        let lines = set_too_many("[a](#x) b ", "a b ");
        let links: usize = lines.iter().map(|l| l.links.len()).sum();
        assert_eq!(links, TOO_MANY);
        let md = format!("{}**a** b", "[a](#x) b ".repeat(TOO_MANY));
        let line = set_md(&md).pop().unwrap();
        let [.., a, _, b] = &line.glyphs[..] else {
            panic!("{line:?}");
        };
        assert_ne!(a.face, b.face, "the bold word is plain");
    }

    #[test]
    fn more_notes_than_a_paragraph_can_have_styles_are_still_links() {
        let _few = FewStyles::allowed();
        let lines = set_too_many("a[^n] b ", "a1 b ");
        let links: usize = lines.iter().map(|l| l.links.len()).sum();
        assert_eq!(links, TOO_MANY);
        let number = |line: &SetLine| line.glyphs.iter().find(|g| g.text == "1").cloned();
        let first = number(&lines[0]).unwrap();
        assert!(first.rise > 0.0 && first.size < BODY);
        // At full size it would run into the line above.
        let last = number(&lines[lines.len() - 2]).unwrap();
        assert_eq!((last.rise, last.size), (0.0, BODY));
    }

    #[test]
    fn more_images_than_a_paragraph_can_have_styles_are_all_there() {
        let _few = FewStyles::allowed();
        let md = "![one](b.png)\n";
        set_too_many(md, "one ");
        let (paras, notes) = paragraphs(
            &parse(&md.repeat(TOO_MANY)),
            &mut |_, _, _| Some((ImageId::test(0), (6.0, 6.0))),
            &mut Shaper::new(),
        );
        assert_eq!(paras.len(), 1);
        let lines = Shaper::new().set(&paras[0], &notes, hypher::Lang::English);
        let glyphs = || lines.iter().flat_map(|l| &l.glyphs);
        let drawn = glyphs().filter(|g| g.image.is_some() && g.text == "one");
        assert_eq!(drawn.count(), TOO_MANY);
    }

    /// Shapes `para` as it is before its lines are set: all of its text
    /// has to be there.
    fn shapes(para: &Para, notes: &Notes) {
        let shape = Shape::new(para, notes);
        let layout = Shaper::new().shape(&shape, para, Face::of(&para.role, &House::pocketbook()));
        let atoms = atoms_of(&layout, &shape, &para.role, Faces::POCKETBOOK);
        let mut at = 0;
        for atom in atoms {
            assert_eq!(atom.range.start, at, "{:?}", para.role);
            at = atom.range.end;
        }
        assert_eq!(at, shape.text.len(), "{:?}", para.role);
    }

    #[test]
    fn a_paragraph_of_any_kind_can_have_too_many_styles() {
        let _few = FewStyles::allowed();
        let many = "*a* b ".repeat(TOO_MANY);
        for md in [format!("# {many}"), format!("- {many}")] {
            let (para, notes) = only(&md);
            shapes(&para, &notes);
        }
        let (mut para, notes) = only(&many);
        para.role = cell("", false, 9.0).role;
        // Measured, as well as set.
        let want = Shaper::new().want(&para, &notes, hypher::Lang::English);
        assert!(want.max > 5.0 * TOO_MANY as f32, "{}", want.max);
        shapes(&para, &notes);
    }

    #[test]
    fn each_style_may_take_two_of_parleys_numbers() {
        // At the real limit: parley itself shows that it is low enough.
        // Bold words within an emphasis: they are one style each, and so
        // is the text after each. Half as many as parley has numbers.
        let (mut para, notes) = only(&"**a** b ".repeat(u16::MAX as usize / 2 + 10));
        let all = 0..para.text.string.len();
        let whole = Styled {
            style: Style::Emphasis,
            drawn: all.clone(),
            span: all,
        };
        para.text.styles.insert(0, whole);
        shapes(&para, &notes);
    }

    /// The family that `sign`, `n` times in a block of code, is shaped with
    /// the first time.
    fn first_of(n: usize, sign: &str) -> &'static str {
        let md = format!("```\n{}\n```", format!("{sign}a").repeat(n));
        let (paras, notes) = paragraphs(&parse(&md), &mut no_images, &mut Shaper::new());
        let shape = Shape::new(&paras[0], &notes);
        let layout = Shaper::new().shape(
            &shape,
            &paras[0],
            Face::of(&paras[0].role, &House::pocketbook()),
        );
        let run = layout.lines().next().and_then(|l| l.runs().next());
        let face = fonts().face_of(run.expect("a run").font().data.data());
        noido_fonts::faces()[usize::from(face.expect("a bundled face").0)].family
    }

    #[test]
    fn more_emoji_than_a_paragraph_can_have_styles_are_still_set() {
        // Parley numbers a paragraph's styles with 16 bits, and panics when
        // they run out.
        assert_eq!(first_of(70_000, "\u{1f512}"), "Noto Emoji");
    }

    /// Of the first line of `md`: the glyphs that show or take room.
    fn seen(md: &str) -> Vec<(&'static str, u16, String)> {
        set_md(md)[0]
            .glyphs
            .iter()
            .filter(|g| g.advance > 0.0)
            .map(|g| (family(g), g.id, g.text.to_string()))
            .collect()
    }

    #[test]
    fn an_emoji_sequence_is_one_glyph_with_all_its_characters() {
        for sequence in [
            "\u{2705}\u{fe0f}",
            "\u{2764}\u{fe0f}",
            "\u{260e}\u{fe0e}",
            // An astronaut, a family, a heart on fire, a pirate flag.
            "\u{1f469}\u{200d}\u{1f680}",
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}",
            "\u{2764}\u{fe0f}\u{200d}\u{1f525}",
            "\u{1f3f4}\u{200d}\u{2620}\u{fe0f}",
            // Skin tones.
            "\u{1f44d}\u{1f3fd}",
            "\u{261d}\u{1f3fd}",
            "\u{1f469}\u{1f3fd}\u{200d}\u{1f4bb}",
            // Flags: Sweden, the UN, Scotland.
            "\u{1f1f8}\u{1f1ea}",
            "\u{1f1fa}\u{1f1f3}",
            "\u{1f3f4}\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
        ] {
            for md in [
                sequence.to_string(),
                format!("**{sequence}**"),
                format!("`{sequence}`"),
            ] {
                let glyphs = seen(&md);
                assert_eq!(glyphs.len(), 1, "{md}: {glyphs:?}");
                let (family, id, text) = &glyphs[0];
                assert_eq!((*family, text.as_str()), ("Noto Emoji", sequence), "{md}");
                assert_ne!(*id, 0, "{md}");
            }
        }
    }

    #[test]
    fn an_emoji_does_not_move_the_baseline() {
        sits_as_a_letter("\u{2705}");
        sits_as_a_letter("\u{1f469}\u{200d}\u{1f680}");
    }

    #[test]
    fn a_line_does_not_break_beside_an_emoji_without_a_space() {
        // "word✅." is one word, at whatever width.
        for width in 70..120 {
            let lines = set_md_at(
                "some words\u{2705}. and \u{274c}(more) of them",
                width as f32,
            );
            let text: Vec<String> = lines
                .iter()
                .map(|l| text_of(l).trim().to_string())
                .collect();
            assert!(
                text.iter().any(|l| l.contains("words\u{2705}.")),
                "{text:?}"
            );
            assert!(
                text.iter().any(|l| l.contains("\u{274c}(more)")),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_row_of_emoji_wider_than_the_measure_breaks_between_them() {
        let row = "\u{1f469}\u{200d}\u{1f680}".repeat(40);
        let lines = set_md(&row);
        assert!(lines.len() > 1);
        assert!(
            lines.iter().all(|l| end_of(l) <= MEASURE + 0.01),
            "{lines:#?}"
        );
        let text: String = lines.iter().map(text_of).collect();
        assert_eq!(text.replace('\u{ad}', ""), row);
    }

    #[test]
    fn a_keycap_is_one_glyph_of_the_emoji_font() {
        for keycap in [
            "1\u{fe0f}\u{20e3}",
            "0\u{20e3}",
            "#\u{fe0f}\u{20e3}",
            "*\u{20e3}",
        ] {
            for md in [
                keycap.to_string(),
                format!("**{keycap}**"),
                format!("`{keycap}`"),
            ] {
                let glyphs = seen(&md);
                assert_eq!(glyphs.len(), 1, "{md}: {glyphs:?}");
                let (family, id, text) = &glyphs[0];
                assert_eq!((*family, text.as_str()), ("Noto Emoji", keycap), "{md}");
                assert_ne!(*id, 0, "{md}");
            }
        }
        sits_as_a_letter("1\u{fe0f}\u{20e3}");
    }

    #[test]
    fn more_keycaps_than_a_paragraph_can_have_styles_are_still_set() {
        let _few = FewStyles::allowed();
        assert_eq!(first_of(TOO_MANY, "1\u{fe0f}\u{20e3}"), "Noto Emoji");
    }

    #[test]
    fn a_keycap_does_not_hang_as_its_digit_does() {
        assert!(set_md("*1 a*")[0].glyphs[0].x < 0.0);
        for keycap in ["1\u{fe0f}\u{20e3}", "*\u{fe0f}\u{20e3}"] {
            assert_eq!(set_md(&format!("{keycap} a"))[0].glyphs[0].x, 0.0);
        }
    }

    #[test]
    fn only_a_keycap_takes_a_digit_from_the_emoji_font() {
        // The digits beside a keycap, one with the emoji selector alone,
        // and other marks on a digit.
        let md = "0123456789 # * 1\u{fe0f} 12\u{fe0f}\u{20e3}3 4\u{20dd} 5\u{301}";
        for md in [md.to_string(), format!("# {md}"), format!("`{md}`")] {
            let emoji: Vec<String> = set_md(&md)
                .iter()
                .flat_map(|l| &l.glyphs)
                .filter(|g| family(g) == "Noto Emoji" && !g.text.is_empty())
                .map(|g| g.text.to_string())
                .collect();
            assert_eq!(emoji, ["2\u{fe0f}\u{20e3}"], "{md}");
        }
    }

    #[test]
    fn an_emoji_in_code_takes_two_columns() {
        for (open, close) in [("`", "`"), ("```\n", "\n```")] {
            // Where the bar is, in columns.
            let column = |text: &str| {
                let lines = set_md(&format!("{open}{text}|{close}"));
                let bar = lines[0].glyphs.iter().find(|g| g.text == "|").unwrap();
                bar.x / bar.advance
            };
            assert!((column("ab") - 2.0).abs() < 1e-3);
            for (sign, columns) in [
                ("\u{2705}", 2.0),
                ("\u{26a0}\u{fe0f}", 1.0),
                ("\u{2764}\u{fe0f}", 2.0),
                ("\u{27a1}", 2.0),
                // Those the code font has as well, one column wide.
                ("\u{1f512}", 2.0),
                ("\u{2b50}", 2.0),
                ("\u{2b05}", 2.0),
                ("\u{23f8}", 2.0),
                ("\u{23fa}\u{fe0f}", 2.0),
                ("\u{1f170}\u{fe0f}", 2.0),
                // Neither a sign nor an emoji for a selector alone.
                ("\u{2713}", 1.0),
                ("a \u{fe0f}b", 3.0),
                ("a1\u{fe0f}", 2.0),
                ("1\u{fe0f}\u{20e3}", 2.0),
                ("\u{1f1f8}\u{1f1ea}", 2.0),
                ("\u{1f469}\u{200d}\u{1f680}", 2.0),
                ("\u{2705}\u{274c}", 4.0),
                // No ligature: a rocket and a cat are two glyphs.
                ("\u{1f680}\u{200d}\u{1f408}", 4.0),
            ] {
                let at = column(sign);
                assert!((at - columns).abs() < 1e-3, "{sign} in {open:?}: {at}");
            }
        }
    }

    #[test]
    fn an_atom_of_letters_is_not_looked_for_among_the_code_spans() {
        // The run of code is, once, by its font.
        assert_eq!(span_tests("`b`"), span_tests("`bcdefgh`"));
        // An emoji is by its run and by its atom.
        assert_eq!(span_tests("`b` \u{2705}"), 3 * span_tests("`b`"));
    }

    #[test]
    fn a_cell_with_an_emoji_in_code_is_as_wide_as_it_is_set() {
        let md = "`a\u{2705}\u{2705}b`";
        let (paras, notes) = paragraphs(&parse(md), &mut no_images, &mut Shaper::new());
        let mut shaper = Shaper::new();
        let want = shaper.want(&paras[0], &notes, Lang::English);
        assert!((want.max - end_of(&set_md(md)[0])).abs() < 1e-3);
    }
}
