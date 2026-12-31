//! How a block is set beyond what kind it is, as an EPUB's CSS says, and
//! what of that is only how the book sets all its text.

use std::cmp::Reverse;
use std::collections::BTreeMap;

pub use crate::css::Side;
use crate::{Block, BlockKind, Tree};

/// How a block is set. Markdown has the default everywhere.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub align: Side,
    pub first: First,
    /// How many house steps it is further in; at most [`MOST_STEPS`]. The
    /// blocks in a quote or a list are counted from its edge.
    pub steps: u8,
    /// A blank line above it.
    pub gap: bool,
    /// It starts a page.
    pub new_page: bool,
    /// What the CSS says, until [`settle`] has compared it.
    pub measured: Option<Measured>,
}

/// The first line of a paragraph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum First {
    /// Indented or not, as the house style has it.
    #[default]
    House,
    /// Not indented.
    Flush,
    /// Further out than the others.
    Hanging,
}

/// The lengths the CSS gives a block, in ems.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Measured {
    /// Of the first line.
    pub indent: f32,
    /// The space to the block before.
    pub above: f32,
    /// From the edge of the page, or of the quote or list it is in.
    pub left: f32,
    /// What of `left` is its own, not that of what is around it.
    pub own_left: f32,
}

pub const MOST_STEPS: u8 = 4;

/// Works out the looks of a book from what its CSS says of all its
/// chapters.
pub fn settle(parts: &mut [&mut Tree]) {
    // The indent and the space above, and how many characters have them.
    let mut pairs = BTreeMap::new();
    let mut own_edges = BTreeMap::new();
    let mut edges = Vec::with_capacity(parts.len());
    for part in parts.iter() {
        let mut lefts = BTreeMap::new();
        let mut after_heading = false;
        for block in &part.blocks {
            if let (BlockKind::Paragraph(text), Some(m)) = (&block.kind, block.look.measured) {
                let chars = text.string.chars().count();
                *lefts.entry(tenths(m.edge())).or_default() += chars;
                *own_edges.entry(tenths(m.own_edge())).or_default() += chars;
                // The space there is the heading's.
                if !after_heading {
                    *pairs
                        .entry((tenths(m.indent), tenths(m.above)))
                        .or_default() += chars;
                }
            }
            after_heading = matches!(block.kind, BlockKind::Heading { .. });
        }
        edges.push(most(lefts).unwrap_or(0));
    }
    let usual = Usual {
        pair: most(pairs),
        inner_edge: most(own_edges).unwrap_or(0).max(0),
    };
    for (part, edge) in parts.iter_mut().zip(edges) {
        settle_blocks(&mut part.blocks, usual, edge, &mut false);
    }
}

/// What the most text of a book has, in tenths of an em.
#[derive(Clone, Copy)]
struct Usual {
    /// The first-line indent and the space above.
    pair: Option<(i32, i32)>,
    /// How far in a paragraph is by itself: a margin that all of them have
    /// moves those in quotes and lists no further than the others.
    inner_edge: i32,
}

/// Settles blocks that stand at `edge`. `after_heading`: whether what is
/// before them is one, and then what is before the block after them.
fn settle_blocks(blocks: &mut [Block], usual: Usual, edge: i32, after_heading: &mut bool) {
    for block in blocks {
        let look = &mut block.look;
        if let Some(m) = look.measured.take() {
            let steps = (tenths(m.edge()) - edge) as f32 / STEP_TENTHS;
            look.steps = steps.round().clamp(0.0, f32::from(MOST_STEPS)) as u8;
            if matches!(block.kind, BlockKind::Paragraph(_)) {
                // Its margins are there to make it narrow, on both sides.
                if look.align != Side::Start {
                    look.steps = 0;
                }
                look.first = match tenths(m.indent) {
                    ..0 => First::Hanging,
                    0 if usual.pair.is_some_and(|(indent, _)| indent > 0) => First::Flush,
                    _ => First::House,
                };
                look.gap = !*after_heading
                    && usual
                        .pair
                        .is_some_and(|(_, above)| tenths(m.above) >= above + GAP_TENTHS);
            }
        }
        match &mut block.kind {
            BlockKind::Quote(inner) => settle_blocks(inner, usual, usual.inner_edge, after_heading),
            BlockKind::List { lead, items, .. } => {
                settle_blocks(lead, usual, usual.inner_edge, after_heading);
                for item in items {
                    settle_blocks(&mut item.blocks, usual, usual.inner_edge, after_heading);
                }
            }
            kind => *after_heading = matches!(kind, BlockKind::Heading { .. }),
        }
    }
}

/// A house step, 1.5 em.
const STEP_TENTHS: f32 = 15.0;

/// How much more space than usual is a gap, 0.8 em.
const GAP_TENTHS: i32 = 8;

/// Lengths that differ by less are the same.
fn tenths(em: f32) -> i32 {
    (em * 10.0).round() as i32
}

/// What the most characters have; of two, the smaller.
fn most<K: Ord + Copy>(counts: BTreeMap<K, usize>) -> Option<K> {
    let best = (counts.into_iter()).max_by_key(|&(key, chars)| (chars, Reverse(key)));
    best.map(|(key, _)| key)
}

impl Measured {
    /// Where the block starts: a hanging one, its first line.
    fn edge(self) -> f32 {
        self.left + self.indent.min(0.0)
    }

    /// [`Self::edge`], but for what is around it.
    fn own_edge(self) -> f32 {
        self.own_left + self.indent.min(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xhtml::{Sheets, parse_styled};
    use std::sync::Arc;

    struct Own;
    impl Sheets for Own {
        fn linked(&mut self, _: &str) -> Option<Arc<crate::css::Sheet>> {
            None
        }
        fn embedded(&mut self, css: &str) -> Option<Arc<crate::css::Sheet>> {
            Some(Arc::new(crate::css::Sheet::parse(css)))
        }
    }

    /// The looks in a book of chapters with these bodies: of its paragraphs
    /// and headings, in quotes and lists too, by their text.
    fn looks(css: &str, bodies: &[&str]) -> Vec<(String, Look)> {
        let mut parts: Vec<Tree> = (bodies.iter())
            .map(|body| {
                let page =
                    format!("<html><head><style>{css}</style></head><body>{body}</body></html>");
                parse_styled(page.as_bytes(), &mut Own).unwrap().tree
            })
            .collect();
        settle(&mut parts.iter_mut().collect::<Vec<_>>());
        fn walk(blocks: &[Block], out: &mut Vec<(String, Look)>) {
            for block in blocks {
                assert_eq!(block.look.measured, None);
                match &block.kind {
                    BlockKind::Paragraph(text) | BlockKind::Heading { text, .. } => {
                        out.push((text.string.clone(), block.look));
                    }
                    BlockKind::Quote(blocks) => {
                        out.push(("quote".into(), block.look));
                        walk(blocks, out);
                    }
                    BlockKind::List { items, .. } => {
                        out.push(("list".into(), block.look));
                        for item in items {
                            walk(&item.blocks, out);
                        }
                    }
                    BlockKind::Table { .. } => out.push(("table".into(), block.look)),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        for part in &parts {
            walk(&part.blocks, &mut out);
        }
        out
    }

    fn look(looks: &[(String, Look)], text: &str) -> Look {
        looks.iter().find(|(t, _)| t == text).unwrap().1
    }

    const LONG: &str = "<p>The usual paragraph, longer than all the others together.</p>";

    #[test]
    fn no_indent_counts_where_the_usual_paragraph_has_one() {
        let body = format!("{LONG}<p class='f'>flush</p><p class='s'>small</p>{LONG}");
        let css = "p {margin:0; text-indent:1.5em} .f {text-indent:0} .s {text-indent:.5em}";
        let all = looks(css, &[&body]);
        let firsts: Vec<First> = all.iter().map(|l| l.1.first).collect();
        assert_eq!(
            firsts,
            [First::House, First::Flush, First::House, First::House]
        );
    }

    #[test]
    fn a_book_of_spaced_paragraphs_keeps_the_house_look() {
        for css in ["", "p {text-indent:0; margin:1em 0}", "p {margin:0 0 2em}"] {
            let body = format!("{LONG}{LONG}<p>c</p>");
            for (text, look) in looks(css, &[&body]) {
                assert_eq!(look, Look::default(), "{css}: {text}");
            }
        }
    }

    #[test]
    fn more_space_than_usual_is_a_gap() {
        let css = "p {margin:0; text-indent:1em} .big {margin-top:2em} .some {margin-top:.7em} \
            .below {margin-bottom:1em} h1 {margin:3em 0}";
        let body = format!(
            "{LONG}<p class='big'>big</p><p class='some'>some</p><p class='below'>x</p>\
             <p class='some'>after</p><h1>head</h1><p>first</p><p class='big'>y</p>\
             <h1>head 2</h1><p class='big'>second</p>\
             <div class='big'><p>in div</p><p>next</p></div>"
        );
        let all = looks(css, &[&body]);
        for (text, gap) in [
            ("big", true),
            ("some", false),
            ("x", false),
            ("after", true),
            ("head", false),
            ("first", false),
            ("head 2", false),
            ("second", false),
            ("in div", true),
            ("next", false),
        ] {
            assert_eq!(look(&all, text).gap, gap, "{text}");
        }
    }

    #[test]
    fn margins_that_every_paragraph_has_are_no_indent() {
        let css = "p {margin-left:5%} .out {margin-left:0} .in {margin-left:3.25em} \
            .bit {margin-left:1.9em} .far {margin-left:20em}";
        let body = format!(
            "{LONG}<p class='out'>out</p><p class='in'>in</p><p class='bit'>bit</p>\
             <p class='far'>far</p>"
        );
        // Each chapter has an edge of its own.
        let all = looks(css, &[&body, "<p class='in'>all of it</p>"]);
        let steps: Vec<u8> = all.iter().map(|l| l.1.steps).collect();
        assert_eq!(steps, [0, 0, 1, 0, 4, 0]);
    }

    #[test]
    fn what_is_around_a_list_a_quote_or_a_table_moves_it() {
        let body = format!(
            "{LONG}<div style='margin-left:3em'><ul style='margin-left:9em'><li>item</li></ul>\
             <blockquote style='margin-left:9em'><p>quoted</p>\
             <p style='margin-left:3em'>more</p></blockquote>\
             <table><tr><td>c</td></tr></table></div>"
        );
        let all = looks("", &[&body]);
        for (text, steps) in [
            ("list", 2),
            ("item", 0),
            ("quote", 2),
            ("quoted", 0),
            ("more", 2),
            ("table", 2),
        ] {
            assert_eq!(look(&all, text).steps, steps, "{text}");
        }
    }

    #[test]
    fn a_margin_that_every_paragraph_has_is_no_indent_in_a_list_or_a_quote() {
        for margin in ["0 5%", "0 0 0 1em", "0 0 0 4em"] {
            // What is around all the text is not in the list or the quote.
            let css =
                format!("p {{margin:{margin}}} body {{margin:0 3em}} .in {{margin-left:7em}}");
            let body = format!(
                "{LONG}<ul><li><p>item</p></li><li>bare</li></ul>\
                 <blockquote><p>quoted</p><p class='in'>further</p></blockquote>"
            );
            // Also in a chapter that has nothing else.
            let all = looks(&css, &[&body, "<ul><li><p>alone</p></li></ul>"]);
            for text in ["item", "bare", "quoted", "alone"] {
                assert_eq!(look(&all, text).steps, 0, "{margin}: {text}");
            }
            assert!(look(&all, "further").steps >= 2, "{margin}");
        }
    }

    #[test]
    fn aligned_text_is_not_moved_by_its_margins() {
        let css = ".c {margin:1em 20%; text-align:center} .r {margin-left:6em; text-align:right} \
            div {margin-left:3em}";
        let body = format!(
            "{LONG}<p class='c'>c</p><p class='r'>r</p><div><p>d</p>\
             <table><tr><td>t</td></tr></table></div>"
        );
        let all = looks(css, &[&body]);
        for (text, steps) in [("c", 0), ("r", 0), ("d", 2), ("table", 2)] {
            assert_eq!(look(&all, text).steps, steps, "{text}");
        }
    }

    #[test]
    fn text_after_a_heading_does_not_make_the_usual_paragraph() {
        let css = "p {margin:0; text-indent:1.5em} .f, h1 + p {text-indent:0}";
        let body = format!("<h1>h</h1>{LONG}<h1>h</h1>{LONG}<p>indented</p><p class='f'>f</p>");
        let all = looks(css, &[&body]);
        assert_eq!(look(&all, "f").first, First::Flush);
    }

    #[test]
    fn a_hanging_paragraph_has_its_edge_at_its_first_line() {
        let css = "p {margin:0; text-indent:1em} .h {margin-left:1.5em; text-indent:-1.5em} \
            .far {margin-left:3em; text-indent:-1.5em}";
        let body = format!("{LONG}<p class='h'>h</p><p class='far'>far</p>");
        let all = looks(css, &[&body]);
        assert_eq!(look(&all, "h").first, First::Hanging);
        assert_eq!(look(&all, "h").steps, 0);
        assert_eq!(look(&all, "far").first, First::Hanging);
        assert_eq!(look(&all, "far").steps, 1);
        // A dictionary.
        let css = "p {margin:0 0 0 2em; text-indent:-2em}";
        for (text, look) in looks(css, &[&format!("{LONG}{LONG}")]) {
            assert_eq!((look.first, look.steps), (First::Hanging, 0), "{text}");
        }
    }

    #[test]
    fn what_is_usual_goes_by_the_letters_in_the_whole_book() {
        // More paragraphs are flush, but most of the text is not, nor in
        // the first chapter; lists and quotes don't count.
        let css = "div, .i {text-indent:1.5em} p, blockquote, ul {margin:0; text-indent:0}";
        let quoted = format!("<blockquote>{LONG}{LONG}{LONG}</blockquote>");
        let listed = format!("<ul><li>{LONG}{LONG}{LONG}</li></ul>");
        let all = looks(
            css,
            &[
                &format!("<p>a</p><p>b</p><p>c</p>{quoted}{listed}"),
                "<div>Text without a paragraph around it, longer than what is flush.</div>",
            ],
        );
        for text in ["a", "b", "c"] {
            assert_eq!(look(&all, text).first, First::Flush, "{text}");
        }
        assert!(looks(css, &["", "<h1>only</h1>"]).len() == 1);
        settle(&mut []);
    }
}
