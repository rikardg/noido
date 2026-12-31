//! XHTML (an EPUB chapter) into the block tree, with roxmltree. Offsets
//! are characters of the part: the NFC text content of `<body>`.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::ops::Range;
use std::sync::Arc;

use roxmltree::{Document, Node, ParsingOptions};
use unicode_normalization::UnicodeNormalization;

use crate::css::{Declared, MOST_WORK, Rules, Script, Sheet};
use crate::entities::lookup;
use crate::{
    Align, Block, BlockKind, Cell, Item, Look, Measured, Side, Style, Styled, Text, Tree, settle,
};

/// A chapter read into the block tree.
pub struct Xhtml {
    pub tree: Tree,
    /// Element id → the part character where its text begins, first
    /// occurrence wins, in document order.
    pub ids: Vec<(String, usize)>,
    /// The part's length in characters.
    pub chars: usize,
    /// The body, or a section directly in it, has `epub:type="cover"`.
    pub cover: bool,
    /// Some text node that would be drawn has a character that is not
    /// whitespace (`chars` counts whitespace too, for locations). Text
    /// in `svg` and `math` is counted but not drawn, so it does not
    /// count here.
    pub has_text: bool,
    /// The first `<img src>`, or svg `<image>` `href` / `xlink:href`, in
    /// the body, as written.
    pub first_image: Option<String>,
}

/// A chapter file's bytes; `Err(())` when it isn't UTF-8 (a leading
/// BOM skipped) or isn't well-formed after entity replacement. Of its CSS
/// only what is in the file itself is read.
#[allow(clippy::result_unit_err)] // the only failure is "unreadable"
pub fn parse(bytes: &[u8]) -> Result<Xhtml, ()> {
    struct Own;
    impl Sheets for Own {
        fn linked(&mut self, _: &str) -> Option<Arc<Sheet>> {
            None
        }
        fn embedded(&mut self, css: &str) -> Option<Arc<Sheet>> {
            Some(Arc::new(Sheet::parse(css)))
        }
    }
    let mut read = parse_styled(bytes, &mut Own)?;
    settle(&mut [&mut read.tree]);
    Ok(read)
}

/// Where a chapter's stylesheets come from.
pub trait Sheets {
    /// The sheet a chapter links to, by its href as written; None when
    /// there is none to be had.
    fn linked(&mut self, href: &str) -> Option<Arc<Sheet>>;
    /// The sheet of a `<style>` with the text `css`; None when the book has
    /// too much CSS already.
    fn embedded(&mut self, css: &str) -> Option<Arc<Sheet>>;
    /// What is left of the work that finding the rules of the book may take
    /// (see [`MOST_WORK`]), for the chapter to take from; None for a chapter
    /// by itself.
    fn work_left(&mut self) -> Option<&mut usize> {
        None
    }
}

/// [`parse`], with the sheets the chapter names. The looks of its blocks are
/// still to be settled, with those of the other chapters of the book: see
/// [`settle`].
#[allow(clippy::result_unit_err)] // the only failure is "unreadable"
pub fn parse_styled(bytes: &[u8], sheets: &mut dyn Sheets) -> Result<Xhtml, ()> {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let source = std::str::from_utf8(bytes).map_err(|_| ())?;
    read_leniently(replace_entities(source), |doc| read(&doc, sheets)).ok_or(())
}

/// Parses `source`, as XML, and hands the document to `f`. A source that
/// isn't well-formed is tried again with what is commonly wrong with an
/// EPUB's XHTML put right: a bare `&` escaped, and undeclared prefixes
/// (`epub:type` without `xmlns:epub`) declared. `None` when it still
/// isn't. HTML's named entities must be replaced first.
pub fn read_leniently<R>(
    source: String,
    f: impl for<'input> FnOnce(Document<'input>) -> R,
) -> Option<R> {
    read_round(source, f, 0, false)
}

/// Rounds of putting right after the strict parse: one for each
/// undeclared prefix, and one for the escape, eight in all.
const ROUNDS: usize = 8;

/// [`read_leniently`]'s parse number `round` (0: the strict one) of
/// `source`; `escaped` once bare `&`s have been escaped.
fn read_round<R>(
    source: String,
    f: impl for<'input> FnOnce(Document<'input>) -> R,
    round: usize,
    escaped: bool,
) -> Option<R> {
    let error = match Document::parse_with_options(&source, options()) {
        Ok(doc) => return Some(f(doc)),
        Err(error) => error,
    };
    if round == ROUNDS {
        return None;
    }
    let (source, escaped) = match error {
        roxmltree::Error::UnknownNamespace(prefix, _) => (declare(&source, &prefix)?, escaped),
        _ if !escaped => (escape_bare_ampersands(&source), true),
        _ => return None,
    };
    read_round(source, f, round + 1, escaped)
}

fn options<'input>() -> ParsingOptions<'input> {
    ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    }
}

/// `source` with `prefix` declared on its root element; `None` when it
/// has none. `epub` is given its own namespace.
fn declare(source: &str, prefix: &str) -> Option<String> {
    let at = root_start(source)?;
    let name_end = source[at + 1..]
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .map_or(source.len(), |e| at + 1 + e);
    let namespace = match prefix {
        "epub" => "http://www.idpf.org/2007/ops".to_string(),
        _ => format!("urn:x-undeclared:{prefix}"),
    };
    Some(format!(
        "{} xmlns:{prefix}=\"{namespace}\"{}",
        &source[..name_end],
        &source[name_end..]
    ))
}

/// Where the root element's start tag begins: past the XML declaration,
/// processing instructions, comments and the doctype, whose internal
/// subset may hold tags of its own in its quoted values.
fn root_start(source: &str) -> Option<usize> {
    let mut at = 0;
    loop {
        at += source[at..].find('<')?;
        let rest = &source[at..];
        let skip = if rest.starts_with("<?") {
            rest.find("?>")? + 2
        } else if rest.starts_with("<!--") {
            rest.find("-->")? + 3
        } else if rest.starts_with("<!") {
            doctype_len(rest)?
        } else {
            return Some(at);
        };
        at += skip;
    }
}

/// How long the `<!…>` at the start of `rest` is: to its `>`, outside
/// its `[…]` internal subset and quotes.
fn doctype_len(rest: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote = None;
    for (i, c) in rest.char_indices().skip(2) {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '[') => depth += 1,
            (None, ']') => depth = depth.saturating_sub(1),
            (None, '>') if depth == 0 => return Some(i + 1),
            _ => {}
        }
    }
    None
}

/// `source` with each `&` that starts no reference XML knows written
/// `&amp;`, outside comments and CDATA sections, whose `&` is their own.
fn escape_bare_ampersands(source: &str) -> String {
    let mut out = String::with_capacity(source.len() + 16);
    let mut rest = source;
    loop {
        let Some(i) = rest.find(['&', '<']) else {
            out.push_str(rest);
            return out;
        };
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let verbatim = [("<!--", "-->"), ("<![CDATA[", "]]>")]
            .into_iter()
            .find(|(open, _)| rest.starts_with(open));
        if let Some((open, close)) = verbatim {
            let end = rest[open.len()..]
                .find(close)
                .map_or(rest.len(), |e| open.len() + e + close.len());
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        } else if rest.starts_with('<') {
            out.push('<');
            rest = &rest[1..];
        } else {
            if !starts_reference(&rest[1..]) {
                out.push_str("&amp;");
            } else {
                out.push('&');
            }
            rest = &rest[1..];
        }
    }
}

/// Whether `rest`, just past a `&`, is a reference XML knows:
/// `amp;`, `lt;`, `gt;`, `quot;`, `apos;`, `#123;` or `#x7B;`.
fn starts_reference(rest: &str) -> bool {
    // Only the run a reference can be made of: past it, nothing can make
    // this `&` one, so the look stays short and the escape linear.
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '#'))
        .unwrap_or(rest.len());
    #[cfg(test)]
    REFERENCE_STEPS.with(|c| c.set(c.get() + end + 1));
    if !rest[end..].starts_with(';') {
        return false;
    }
    let name = &rest[..end];
    match name.strip_prefix('#') {
        Some(n) => match n.strip_prefix('x') {
            Some(hex) => !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit()),
            None => !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()),
        },
        None => matches!(name, "amp" | "lt" | "gt" | "quot" | "apos"),
    }
}

/// The sheets a chapter names, in its order: those it links to, unless as
/// an alternate or for something else than a screen, and its own.
fn sheets_of(doc: &Document, sheets: &mut dyn Sheets) -> Vec<Arc<Sheet>> {
    let words = |node: Node, name: &str, between: fn(char) -> bool| -> Vec<String> {
        node.attribute(name)
            .unwrap_or_default()
            .split(between)
            .map(|w| w.trim().to_ascii_lowercase())
            .filter(|w| !w.is_empty())
            .collect()
    };
    let mut found = Vec::new();
    for node in doc.descendants().filter(Node::is_element) {
        let name = node.tag_name().name();
        if !matches!(name, "link" | "style") {
            continue;
        }
        let media = words(node, "media", |c| c == ',');
        if !(media.is_empty() || media.iter().any(|m| m == "all" || m == "screen")) {
            continue;
        }
        if name == "style" {
            let css: String = (node.children()).filter_map(|c| c.text()).collect();
            found.extend(sheets.embedded(&css));
            continue;
        }
        let rel = words(node, "rel", is_space);
        let has = |word: &str| rel.iter().any(|w| w == word);
        if has("stylesheet")
            && !has("alternate")
            && let Some(href) = node.attribute("href")
        {
            found.extend(sheets.linked(href));
        }
    }
    found
}

/// Whether `node` is a note, or a list of them: some books hide theirs, for
/// the app to show when asked, and noido has them in the text.
fn is_note(node: Node) -> bool {
    let names = |value: Option<&str>, notes: &[&str]| {
        value.is_some_and(|v| v.split_ascii_whitespace().any(|w| notes.contains(&w)))
    };
    names(
        node.attribute((EPUB_NS, "type")),
        &[
            "footnote",
            "footnotes",
            "endnote",
            "endnotes",
            "rearnote",
            "rearnotes",
        ],
    ) || names(
        node.attribute("role"),
        &["doc-footnote", "doc-endnote", "doc-endnotes"],
    )
}

/// A parsed chapter's blocks.
fn read(doc: &Document, sheets: &mut dyn Sheets) -> Xhtml {
    let work = sheets.work_left().map_or(MOST_WORK, |left| *left);
    let mut reader = Reader {
        rules: Rules::with_work(sheets_of(doc, sheets), work),
        marks: Marks::default(),
        above: 0.0,
        new_page: false,
        depth: 0,
        pos: 0,
        ids: Vec::new(),
        seen: HashSet::new(),
        has_text: false,
        caption: false,
    };
    let mut blocks = Vec::new();
    let mut cover = false;
    let mut first_image = None;
    if let Some(body) = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "body")
    {
        cover = is_cover(body)
            || body
                .children()
                .any(|c| c.is_element() && c.tag_name().name() == "section" && is_cover(c));
        first_image = body.descendants().find_map(image_src).map(str::to_string);
        reader.note_id(body);
        if let Some(html) = body.parent().filter(Node::is_element) {
            reader.enter(html);
        }
        reader.enter(body);
        reader.container(body, &mut blocks);
    }
    if let Some(left) = sheets.work_left() {
        *left = reader.rules.work_left();
    }
    drop_empty(&mut blocks);
    Xhtml {
        tree: Tree { blocks },
        ids: reader.ids,
        chars: reader.pos,
        cover,
        has_text: reader.has_text,
        first_image,
    }
}

/// Leaves out the quotes, lists and tables in `blocks` that draw
/// nothing, inner ones first: a `<blockquote>`, `<ul>`, `<ol>` or
/// `<table>` with nothing in it, or only whitespace or what is left out
/// itself. A table's cells count as empty when they hold only
/// whitespace, no-break spaces and line breaks included; an image's
/// object character is not whitespace. The ids in them keep their
/// places, which are in the text, not the blocks.
/// The `<caption>` of a table left out is a caption like any other, not
/// the next table's own.
/// Blocks nest no deeper than the reader descends.
fn drop_empty(blocks: &mut Vec<Block>) {
    let mut kept: Vec<Block> = Vec::with_capacity(blocks.len());
    for mut block in std::mem::take(blocks) {
        if draws(&mut block.kind) {
            kept.push(block);
        } else if matches!(block.kind, BlockKind::Table { .. }) {
            for before in kept.iter_mut().rev() {
                let BlockKind::CaptionOver(text) = &mut before.kind else {
                    break;
                };
                before.kind = BlockKind::Caption(std::mem::take(text));
            }
        }
    }
    *blocks = kept;
}

/// The captions that open a figure of these `blocks`, right before an image,
/// are that image's, whatever comes before the figure.
fn own_captions(blocks: &mut [Block]) {
    const IMAGE: char = '\u{fffc}';
    let opens_with_image = |b: &Block| match &b.kind {
        BlockKind::Paragraph(text) => text.string.trim_start().starts_with(IMAGE),
        // The image of a figure whose own class names a caption.
        BlockKind::Caption(text) => text.string.trim() == IMAGE.to_string(),
        _ => false,
    };
    let is_caption =
        |b: &Block| matches!(b.kind, BlockKind::Caption(_) | BlockKind::CaptionOver(_));
    let over = blocks
        .iter()
        .take_while(|b| is_caption(b) && !opens_with_image(b))
        .count();
    if !blocks.get(over).is_some_and(opens_with_image) {
        return;
    }
    for block in &mut blocks[..over] {
        if let BlockKind::Caption(text) = &mut block.kind {
            block.kind = BlockKind::CaptionOver(std::mem::take(text));
        }
    }
}

/// Whether a block draws anything, once what is in it and does not is
/// left out.
fn draws(kind: &mut BlockKind) -> bool {
    match kind {
        BlockKind::Quote(inner) => {
            drop_empty(inner);
            !inner.is_empty()
        }
        BlockKind::List { lead, items, .. } => {
            drop_empty(lead);
            for item in items.iter_mut() {
                drop_empty(&mut item.blocks);
            }
            // Without a block in any item none has a marker either.
            if items.iter().all(|i| i.blocks.is_empty()) {
                items.clear();
            }
            !(lead.is_empty() && items.is_empty())
        }
        BlockKind::Table { head, rows, .. } => head
            .iter()
            .chain(rows.iter().flatten())
            .any(|c| !c.text.string.trim().is_empty()),
        _ => true,
    }
}

const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

/// The source of an `img` with a `src`, or of an svg `image` with an
/// `href` (plain or `xlink:`).
fn image_src<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    if !node.is_element() {
        return None;
    }
    match node.tag_name().name() {
        "img" => node.attribute("src"),
        "image" if node.ancestors().any(|a| a.tag_name().name() == "svg") => node
            .attribute((XLINK_NS, "href"))
            .or_else(|| node.attribute("href")),
        _ => None,
    }
}

/// The source of the first `image` under the `svg` `node`.
fn svg_image<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    node.descendants().find_map(image_src)
}

/// A size attribute: ASCII digits only (around whitespace), above 0.
fn plain_number(value: Option<&str>) -> Option<u32> {
    let v = value?.trim();
    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse().ok().filter(|&n| n > 0)
}

const EPUB_NS: &str = "http://www.idpf.org/2007/ops";

/// Whether `node` has `epub:type` naming a cover.
fn is_cover(node: Node) -> bool {
    node.attribute((EPUB_NS, "type"))
        .is_some_and(|t| t.split_ascii_whitespace().any(|w| w == "cover"))
}

/// HTML's named entities, which XML doesn't know, as numeric references;
/// for chapters, nav documents and package files that need it.
pub fn replace_entities(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let end = rest
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(rest.len());
        match lookup(&rest[..end]) {
            Some(c) if rest[end..].starts_with(';') => {
                let _ = write!(out, "&#{};", c as u32);
                rest = &rest[end + 1..];
            }
            _ => out.push('&'),
        }
    }
    out.push_str(rest);
    out
}

/// Elements whose text is not drawn.
fn skipped(name: &str) -> bool {
    matches!(name, "head" | "script" | "style" | "svg" | "math")
}

/// Elements whose text is not counted either: what is drawn later
/// (svg, math) must not shift the offsets after it.
fn uncounted(name: &str) -> bool {
    matches!(name, "head" | "script" | "style")
}

/// Elements read as the text of the block around them.
fn is_inline(name: &str) -> bool {
    matches!(
        name,
        "a" | "abbr"
            | "b"
            | "bdi"
            | "bdo"
            | "big"
            | "br"
            | "cite"
            | "code"
            | "data"
            | "del"
            | "dfn"
            | "em"
            | "i"
            | "img"
            | "ins"
            | "kbd"
            | "label"
            | "mark"
            | "q"
            | "rp"
            | "rt"
            | "ruby"
            | "s"
            | "samp"
            | "small"
            | "span"
            | "strike"
            | "strong"
            | "sub"
            | "sup"
            | "time"
            | "tt"
            | "u"
            | "var"
    )
}

/// The element's class names a caption: one of its classes starts with
/// `caption`, in any case (`caption`, `Caption1`, `captiona`; not
/// `nocaption`).
fn names_caption(node: Node) -> bool {
    node.attribute("class").is_some_and(|c| {
        c.split_ascii_whitespace()
            .any(|class| class.to_ascii_lowercase().starts_with("caption"))
    })
}

/// Elements whose children are read as blocks, with a break around them.
fn flattens(name: &str) -> bool {
    matches!(
        name,
        "figure"
            | "figcaption"
            | "section"
            | "article"
            | "aside"
            | "header"
            | "footer"
            | "nav"
            | "main"
            | "div"
            | "body"
            | "li"
            | "dl"
            | "dt"
            | "dd"
            | "address"
            | "details"
            | "summary"
            | "fieldset"
            | "form"
            | "center"
    )
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// The inline content of one block, as it is read.
#[derive(Default)]
struct Run {
    text: Text,
    /// Whitespace seen since the last drawn character: its first
    /// character, which a space is drawn for.
    pending: Option<Range<usize>>,
    /// Whitespace kept as written.
    raw: bool,
    /// The part characters the run covers.
    span: Option<Range<usize>>,
    /// The stretches that take back a style around them, in order; the style
    /// leaves them out.
    upright: Vec<Stretch>,
    light: Vec<Stretch>,
    full_size: Vec<Stretch>,
}

/// A part of a run: the bytes drawn and the part characters.
struct Stretch {
    drawn: Range<usize>,
    span: Range<usize>,
}

/// How the text being read is set, by the elements it is in and the CSS.
#[derive(Clone, Copy, Debug, Default)]
struct Marks {
    italic: bool,
    bold: bool,
    small_caps: bool,
    /// Drawn in capitals.
    capitals: bool,
    /// Counted, not drawn.
    hidden: bool,
    align: Side,
    /// In ems: of a first line, and from the edge of the page, or of the
    /// quote or list it is in.
    indent: f32,
    left: f32,
    /// What of `left` is the element's own.
    own_left: f32,
    /// A list item has no marker.
    unmarked: bool,
}

impl Marks {
    /// Inside `node`, of which the CSS says `said`; `italic` and `bold`: its
    /// tag makes it so.
    fn inside(self, node: Node, said: &Declared, italic: bool, bold: bool) -> Marks {
        Marks {
            italic: said.italic.unwrap_or(self.italic || italic),
            bold: said.bold.unwrap_or(self.bold || bold),
            small_caps: said.small_caps.unwrap_or(self.small_caps),
            capitals: said.uppercase.unwrap_or(self.capitals),
            hidden: (self.hidden || said.hidden == Some(true)) && !is_note(node),
            ..self
        }
    }

    /// Inside the block element `node`, of which the CSS says `said`.
    fn inside_block(self, node: Node, said: &Declared) -> Marks {
        let name = node.tag_name().name();
        // Lists and quotes are indented by the house.
        let own_left = if matches!(name, "ul" | "ol" | "li" | "blockquote") {
            0.0
        } else {
            said.margin[2].unwrap_or(0.0) + said.padding_left.unwrap_or(0.0)
        };
        let hint = match name {
            "center" => Some(Side::Center),
            _ => node.attribute("align").and_then(side_named),
        };
        // Browsers give every list its markers again.
        let unmarked = self.unmarked && !matches!(name, "ul" | "ol");
        Marks {
            align: said.align.or(hint).unwrap_or(self.align),
            indent: said.indent.unwrap_or(self.indent),
            left: self.left + own_left,
            own_left,
            unmarked: said.markers.map_or(unmarked, |markers| !markers),
            ..self.inside(node, said, false, false)
        }
    }

    /// Of a block whose text is set as the house has it.
    fn house(self) -> Marks {
        Marks {
            italic: false,
            bold: false,
            small_caps: false,
            capitals: false,
            ..self
        }
    }
}

/// The side an `align` attribute names.
fn side_named(align: &str) -> Option<Side> {
    match align.trim().to_ascii_lowercase().as_str() {
        "left" | "justify" => Some(Side::Start),
        "center" | "middle" => Some(Side::Center),
        "right" => Some(Side::Right),
        _ => None,
    }
}

/// What to go back to after a block element, and what comes after it.
struct Entered {
    marks: Marks,
    below: f32,
    break_after: bool,
}

impl Run {
    /// Gives `style` to `at`, but for the stretches in it that take the
    /// style back.
    fn mark(&mut self, style: Style, at: Stretch) {
        let holes = match style {
            Style::Emphasis => &mut self.upright,
            Style::Strong => &mut self.light,
            Style::SmallCaps => &mut self.full_size,
            _ => &mut Vec::new(),
        };
        // They come in order, and those in `at` last.
        let from = holes.partition_point(|h| h.drawn.start < at.drawn.start);
        let holes = holes.split_off(from);
        let end = Stretch {
            drawn: at.drawn.end..at.drawn.end,
            span: at.span.end..at.span.end,
        };
        let (mut drawn, mut span) = (at.drawn.start, at.span.start);
        for hole in holes.into_iter().chain([end]) {
            if hole.drawn.start > drawn {
                self.text.styles.push(Styled {
                    style: style.clone(),
                    drawn: drawn..hole.drawn.start,
                    span: span..hole.span.start,
                });
            }
            (drawn, span) = (hole.drawn.end, hole.span.end);
        }
    }

    /// Adds `s`, drawn in capitals if the run is so, from part characters
    /// `source`.
    fn draw(&mut self, s: &str, source: Range<usize>, capitals: bool) {
        if !capitals {
            self.text.push(s, source);
            return;
        }
        // Each letter by itself: some become two.
        let mut capital = String::new();
        for (c, at) in s.chars().zip(source) {
            capital.clear();
            capital.extend(c.to_uppercase());
            self.text.push(&capital, at..at + 1);
        }
    }

    fn raw() -> Self {
        Self {
            raw: true,
            ..Self::default()
        }
    }

    /// The run covers at least the position `at`.
    fn touch(&mut self, at: usize) {
        match &mut self.span {
            Some(span) => span.end = span.end.max(at),
            None => self.span = Some(at..at),
        }
    }

    /// Adds a text node's NFC text, which starts at part character `at`.
    fn add(&mut self, s: &str, at: usize, capitals: bool) {
        let total = s.chars().count();
        match &mut self.span {
            Some(span) => span.end = at + total,
            None => self.span = Some(at..at + total),
        }
        if self.raw {
            self.text.push(s, at..at + total);
            return;
        }
        // The drawn piece being read: its byte and character start.
        let mut piece: Option<(usize, usize)> = None;
        for (i, (byte, c)) in s.char_indices().enumerate() {
            if is_space(c) {
                if let Some((b, from)) = piece.take() {
                    self.draw(&s[b..byte], at + from..at + i, capitals);
                }
                if !self.text.string.is_empty()
                    && !self.text.string.ends_with('\n')
                    && self.pending.is_none()
                {
                    self.pending = Some(at + i..at + i + 1);
                }
            } else if piece.is_none() {
                if let Some(space) = self.pending.take() {
                    self.text.push(" ", space);
                }
                piece = Some((byte, i));
            }
        }
        if let Some((b, from)) = piece {
            self.draw(&s[b..], at + from..at + total, capitals);
        }
    }
}

// Lookups `note_id` made among the ids so far, for the tests.
#[cfg(test)]
thread_local! {
    static ID_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Bytes looked at past a `&` to tell whether it starts a reference.
    static REFERENCE_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Nodes counting has looked at.
    static COUNT_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct Reader {
    /// The chapter's CSS.
    rules: Rules,
    /// Of the element being read.
    marks: Marks,
    /// The largest margin since the last block, in ems.
    above: f32,
    /// The next block starts a page.
    new_page: bool,
    /// How many elements deep `flow`, `inline` and `rows` are.
    depth: usize,
    /// The part characters read so far.
    pos: usize,
    /// Element ids and where their text begins, first occurrence wins.
    ids: Vec<(String, usize)>,
    /// The ids in `ids`, for the repeat check.
    seen: HashSet<String>,
    has_text: bool,
    /// Inside a `<figcaption>` or a flattened element with a caption
    /// class: its paragraphs and loose text are captions.
    caption: bool,
}

impl Reader {
    /// Goes into the block element `node`, as the CSS has it. To be paired
    /// with [`Self::leave`].
    fn enter(&mut self, node: Node) -> Entered {
        let said = self.rules.of(node);
        let inside = self.marks.inside_block(node, &said);
        let marks = std::mem::replace(&mut self.marks, inside);
        if inside.hidden {
            return Entered {
                marks,
                below: 0.0,
                break_after: false,
            };
        }
        // A paragraph has browsers' space around it.
        let own = if node.tag_name().name() == "p" {
            1.0
        } else {
            0.0
        };
        let [above, below, _] = said.margin;
        self.above = self.above.max(above.unwrap_or(own));
        self.new_page |= said.break_before == Some(true);
        Entered {
            marks,
            below: below.unwrap_or(own),
            break_after: said.break_after == Some(true),
        }
    }

    fn leave(&mut self, entered: Entered) {
        self.marks = entered.marks;
        self.above = self.above.max(entered.below);
        self.new_page |= entered.break_after;
    }

    /// Goes into a part of a table, whose look is the house's; the marks to
    /// go back to.
    fn enter_table_part(&mut self, node: Node) -> Marks {
        let said = self.rules.of(node);
        let inside = self.marks.inside(node, &said, false, false);
        std::mem::replace(&mut self.marks, inside)
    }

    /// Adds a block other than a quote or a list. What is owed from before
    /// it, a page break and space, goes to it if it draws anything.
    fn push(&mut self, mut kind: BlockKind, span: Range<usize>, out: &mut Vec<Block>) {
        let mut look = Look::default();
        if draws(&mut kind) {
            look.new_page = std::mem::take(&mut self.new_page);
            let above = std::mem::take(&mut self.above);
            let house = matches!(
                kind,
                BlockKind::Heading { .. } | BlockKind::Caption(_) | BlockKind::CaptionOver(_)
            );
            if !house {
                look.align = self.marks.align;
                look.measured = Some(Measured {
                    indent: self.marks.indent,
                    above,
                    left: self.marks.left,
                    own_left: self.marks.own_left,
                });
            }
        }
        out.push(Block { kind, span, look });
    }

    /// Adds a quote or a list, which stands `left` ems in; the rest of its
    /// look is that of the blocks in it.
    fn push_around(kind: BlockKind, span: Range<usize>, left: f32, out: &mut Vec<Block>) {
        let measured = Measured {
            left,
            ..Measured::default()
        };
        let look = Look {
            measured: Some(measured),
            ..Look::default()
        };
        out.push(Block { kind, span, look });
    }

    /// Gives a block's text the marks of the block.
    fn dress(&self, run: &mut Run) {
        let whole = || Stretch {
            drawn: 0..run.text.string.len(),
            span: run.span.clone().unwrap_or(self.pos..self.pos),
        };
        let (italic, bold, small_caps) = (whole(), whole(), whole());
        if self.marks.italic {
            run.mark(Style::Emphasis, italic);
        }
        if self.marks.bold {
            run.mark(Style::Strong, bold);
        }
        if self.marks.small_caps {
            run.mark(Style::SmallCaps, small_caps);
        }
    }

    /// The blocks of `node`'s children.
    fn container(&mut self, node: Node, out: &mut Vec<Block>) {
        let mut run = Run::default();
        self.flow(node, &mut run, out);
        self.flush(&mut run, out);
    }

    fn flow(&mut self, node: Node, run: &mut Run, out: &mut Vec<Block>) {
        if !self.descend(node) {
            return;
        }
        self.flow_children(node, run, out);
        self.depth -= 1;
    }

    fn flow_children(&mut self, node: Node, run: &mut Run, out: &mut Vec<Block>) {
        for child in node.children() {
            self.flow_node(child, run, out);
        }
    }

    /// One node of a flow: its text into `run`, its blocks into `out`.
    fn flow_node(&mut self, child: Node, run: &mut Run, out: &mut Vec<Block>) {
        {
            if child.is_text() {
                self.add_text(run, child.text().unwrap_or_default());
                return;
            }
            if !child.is_element() {
                return;
            }
            let name = child.tag_name().name();
            if name == "svg" && svg_image(child).is_some() {
                self.flush(run, out);
                self.draw_svg(child, run);
                self.flush(run, out);
                return;
            }
            if skipped(name) {
                self.count_child(child);
                return;
            }
            if is_inline(name) {
                self.inline_element(child, run);
                return;
            }
            self.note_id(child);
            if flattens(name) {
                self.flush(run, out);
                let entered = self.enter(child);
                let outer = self.caption;
                self.caption |= name == "figcaption" || names_caption(child);
                if self.caption {
                    self.marks = self.marks.house();
                }
                let from = out.len();
                self.flow(child, run, out);
                self.flush(run, out);
                if name == "figure" {
                    own_captions(&mut out[from..]);
                }
                self.caption = outer;
                self.leave(entered);
            } else if name == "table" {
                self.flush(run, out);
                let entered = self.enter(child);
                let skip = self.leading_captions(child, out);
                let start = self.pos;
                let mut late = Vec::new();
                let kind = self.table(child, skip, &mut late);
                self.push(kind, start..self.pos, out);
                // A caption out of place, after the rows: drawn after the
                // table, its text counted there.
                for caption in late {
                    self.caption_block(caption, BlockKind::Caption, out);
                }
                self.leave(entered);
            } else if name == "ul" || name == "ol" {
                self.flush(run, out);
                let entered = self.enter(child);
                self.list(child, name == "ol", out);
                self.leave(entered);
            } else if let Some(kind) = self.block_name(name) {
                self.flush(run, out);
                let entered = self.enter(child);
                let start = self.pos;
                if kind == "blockquote" {
                    let left = std::mem::take(&mut self.marks.left);
                    let mut blocks = Vec::new();
                    self.container(child, &mut blocks);
                    let quote = BlockKind::Quote(blocks);
                    Self::push_around(quote, start..self.pos, left, out);
                } else if let Some(kind) = self.block(child, kind) {
                    self.push(kind, start..self.pos, out);
                }
                self.leave(entered);
            } else {
                // An unknown element: its children, in the same flow.
                self.flow(child, run, out);
            }
        }
    }

    fn block_name<'a>(&self, name: &'a str) -> Option<&'a str> {
        matches!(
            name,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "blockquote" | "pre" | "hr"
        )
        .then_some(name)
    }

    /// The block of a block element but a quote, its text counted.
    fn block(&mut self, node: Node, name: &str) -> Option<BlockKind> {
        match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.marks = self.marks.house();
                let text = self.leaf(node, Run::default())?;
                let level = name.as_bytes()[1] - b'0';
                Some(BlockKind::Heading { level, text })
            }
            "p" => {
                let caption = self.caption || names_caption(node);
                if caption {
                    self.marks = self.marks.house();
                }
                self.leaf(node, Run::default()).map(if caption {
                    BlockKind::Caption
                } else {
                    BlockKind::Paragraph
                })
            }
            "pre" => {
                self.marks = self.marks.house();
                self.leaf(node, Run::raw())
                    .map(|text| BlockKind::Code { info: None, text })
            }
            // "hr": nothing in it, but its (empty) text, if any, counts.
            _ => {
                self.count(node);
                (!self.marks.hidden).then_some(BlockKind::Rule)
            }
        }
    }

    /// A block's text; `None` when nothing is drawn.
    fn leaf(&mut self, node: Node, mut run: Run) -> Option<Text> {
        self.inline(node, &mut run);
        self.dress(&mut run);
        (!run.text.string.is_empty()).then_some(run.text)
    }

    /// A list into `out`.
    fn list(&mut self, node: Node, ordered: bool, out: &mut Vec<Block>) {
        let start = ordered.then(|| {
            node.attribute("start")
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(1)
        });
        let left = std::mem::take(&mut self.marks.left);
        let (mut lead, mut items) = (Vec::new(), Vec::new());
        let mut markers = false;
        let mut from = self.pos;
        // Past the limit, its text is counted: an empty list.
        if self.descend(node) {
            from = self.items(node, &mut items, &mut lead, &mut markers);
            self.depth -= 1;
        }
        let kind = BlockKind::List {
            start,
            markers: markers || items.is_empty(),
            lead,
            items,
        };
        Self::push_around(kind, from..self.pos, left, out);
    }

    /// A list's items; what comes before the first goes into `lead`, as
    /// browsers show it: unmarked and unnumbered. Where either starts.
    /// `markers` becomes true if one of them has a marker.
    fn items(
        &mut self,
        node: Node,
        items: &mut Vec<Item>,
        lead: &mut Vec<Block>,
        markers: &mut bool,
    ) -> usize {
        let mut first = None;
        // What sits in the list between its items, read as one flow, once
        // it has started.
        let mut loose: Option<(Run, Vec<Block>)> = None;
        for child in node.children() {
            if child.is_element() && child.tag_name().name() == "li" {
                if let Some(loose) = loose.take() {
                    self.close_loose(loose, items, lead);
                }
                self.note_id(child);
                let from = self.pos;
                first.get_or_insert(from);
                let mut blocks = Vec::new();
                let entered = self.enter(child);
                let (hidden, unmarked) = (self.marks.hidden, self.marks.unmarked);
                self.container(child, &mut blocks);
                self.leave(entered);
                if !(hidden && blocks.is_empty()) {
                    *markers |= !unmarked;
                    items.push(Item {
                        span: from..self.pos,
                        task: None,
                        blocks,
                    });
                }
                continue;
            }
            let starts = child.is_element()
                || (child.is_text() && !child.text().unwrap_or_default().chars().all(is_space));
            if loose.is_none() && starts {
                loose = Some((Run::default(), Vec::new()));
            }
            match &mut loose {
                // Whitespace between loose content is part of it.
                Some((run, blocks)) if child.is_element() || child.is_text() => {
                    self.flow_node(child, run, blocks);
                }
                _ => self.count_child(child),
            }
        }
        if let Some(loose) = loose {
            self.close_loose(loose, items, lead);
        }
        let lead = lead.first().map(|block| block.span.start);
        lead.or(first).unwrap_or(self.pos)
    }

    /// Closes what sat between a list's items: its blocks join the item
    /// before them, as browsers show it, or, before any item, go into
    /// `lead`.
    fn close_loose(
        &mut self,
        (mut run, mut blocks): (Run, Vec<Block>),
        items: &mut [Item],
        lead: &mut Vec<Block>,
    ) {
        self.flush(&mut run, &mut blocks);
        match items.last_mut() {
            Some(item) => {
                item.blocks.extend(blocks);
                item.span.end = self.pos;
            }
            None => lead.extend(blocks),
        }
    }

    /// A table's `caption`s before anything else in it, as captions into
    /// `out`; how many of its children that took.
    fn leading_captions(&mut self, table: Node, out: &mut Vec<Block>) -> usize {
        for (i, child) in table.children().enumerate() {
            if child.is_element() && child.tag_name().name() == "caption" {
                self.caption_block(child, BlockKind::CaptionOver, out);
            } else if child.is_element() {
                return i;
            } else {
                self.count_child(child);
            }
        }
        table.children().count()
    }

    /// A `caption` as a block of `kind` into `out`, its id noted.
    fn caption_block(&mut self, caption: Node, kind: fn(Text) -> BlockKind, out: &mut Vec<Block>) {
        self.note_id(caption);
        let start = self.pos;
        let entered = self.enter(caption);
        self.marks = self.marks.house();
        if let Some(text) = self.leaf(caption, Run::default()) {
            self.push(kind(text), start..self.pos, out);
        }
        self.leave(entered);
    }

    /// A table, its first `skip` children already read; the `caption`s
    /// met among its rows go, unread, into `late`.
    fn table<'a, 'i>(
        &mut self,
        node: Node<'a, 'i>,
        skip: usize,
        late: &mut Vec<Node<'a, 'i>>,
    ) -> BlockKind {
        // Each row, and whether it has a `th`.
        let mut rows: Vec<(Vec<Cell>, bool)> = Vec::new();
        self.rows(node, &mut rows, skip, late);
        let mut rows = rows.into_iter();
        let mut head = Vec::new();
        let mut body = Vec::new();
        if let Some((first, has_th)) = rows.next() {
            if has_th {
                head = first;
            } else {
                body.push(first);
            }
        }
        body.extend(rows.map(|(cells, _)| cells));
        BlockKind::Table {
            align: vec![Align::None; head.len().max(body.iter().map(Vec::len).max().unwrap_or(0))],
            head,
            rows: body,
        }
    }

    fn rows<'a, 'i>(
        &mut self,
        node: Node<'a, 'i>,
        rows: &mut Vec<(Vec<Cell>, bool)>,
        skip: usize,
        late: &mut Vec<Node<'a, 'i>>,
    ) {
        if !self.descend(node) {
            return;
        }
        self.rows_of(node, rows, skip, late);
        self.depth -= 1;
    }

    fn rows_of<'a, 'i>(
        &mut self,
        node: Node<'a, 'i>,
        rows: &mut Vec<(Vec<Cell>, bool)>,
        skip: usize,
        late: &mut Vec<Node<'a, 'i>>,
    ) {
        for child in node.children().skip(skip) {
            if !child.is_element() {
                self.count_child(child);
                continue;
            }
            if child.tag_name().name() == "caption" {
                late.push(child);
                continue;
            }
            self.note_id(child);
            let marks = self.enter_table_part(child);
            match child.tag_name().name() {
                "tr" => {
                    let mut cells = Vec::new();
                    let mut has_th = false;
                    for cell in child.children() {
                        let name = cell.tag_name().name();
                        if cell.is_element() && matches!(name, "th" | "td") {
                            has_th |= name == "th";
                            self.note_id(cell);
                            let from = self.pos;
                            let mut run = Run::default();
                            let row = self.enter_table_part(cell);
                            self.marks = self.marks.house();
                            self.inline(cell, &mut run);
                            let hidden = std::mem::replace(&mut self.marks, row).hidden;
                            if !(hidden && run.text.string.is_empty()) {
                                cells.push(Cell {
                                    span: from..self.pos,
                                    text: run.text,
                                });
                            }
                        } else {
                            self.count_child(cell);
                        }
                    }
                    if !(self.marks.hidden && cells.is_empty()) {
                        rows.push((cells, has_th));
                    }
                }
                "thead" | "tbody" | "tfoot" => self.rows(child, rows, 0, late),
                _ => self.count_child(child),
            }
            self.marks = marks;
        }
    }

    /// Closes the run of loose inline content: a paragraph if it draws
    /// anything.
    fn flush(&mut self, run: &mut Run, out: &mut Vec<Block>) {
        let mut run = std::mem::take(run);
        if run.text.string.is_empty() {
            return;
        }
        self.dress(&mut run);
        let kind = if self.caption {
            BlockKind::Caption(run.text)
        } else {
            BlockKind::Paragraph(run.text)
        };
        let span = run.span.unwrap_or(self.pos..self.pos);
        self.push(kind, span, out);
    }

    fn add_text(&mut self, run: &mut Run, s: &str) {
        let s: String = s.nfc().collect();
        if !self.marks.hidden {
            self.has_text |= s.chars().any(|c| !c.is_whitespace());
            run.add(&s, self.pos, self.marks.capitals && !run.raw);
        }
        self.pos += s.chars().count();
    }

    /// `node`'s text, read into `run`.
    fn inline(&mut self, node: Node, run: &mut Run) {
        if !self.descend(node) {
            return;
        }
        self.inline_children(node, run);
        self.depth -= 1;
    }

    fn inline_children(&mut self, node: Node, run: &mut Run) {
        for child in node.children() {
            if child.is_text() {
                self.add_text(run, child.text().unwrap_or_default());
            } else if child.is_element() {
                let name = child.tag_name().name();
                if name == "svg" && svg_image(child).is_some() {
                    self.draw_svg(child, run);
                } else if skipped(name) {
                    self.count_child(child);
                } else {
                    self.inline_element(child, run);
                }
            }
        }
    }

    /// Records `node`'s id (or an `a`'s legacy name) at the current
    /// position.
    fn note_id(&mut self, node: Node) {
        let id = node.attribute("id").or_else(|| {
            (node.tag_name().name() == "a")
                .then(|| node.attribute("name"))
                .flatten()
        });
        if let Some(id) = id
            && {
                #[cfg(test)]
                ID_LOOKUPS.with(|c| c.set(c.get() + 1));
                self.seen.insert(id.to_string())
            }
        {
            self.ids.push((id.to_string(), self.pos));
        }
    }

    /// An inline element: its id, its style over its text, `br` and
    /// `img` drawn where they stand.
    fn inline_element(&mut self, node: Node, run: &mut Run) {
        self.note_id(node);
        let at = self.pos;
        let name = node.tag_name().name();
        let said = self.rules.of(node);
        let outer = self.marks;
        self.marks = outer.inside(
            node,
            &said,
            matches!(name, "i" | "em" | "cite" | "dfn" | "var"),
            matches!(name, "b" | "strong"),
        );
        let style = match name {
            "br" | "img" => {
                if !self.marks.hidden {
                    Self::draw_empty(run, at, node);
                }
                self.inline(node, run);
                self.marks = outer;
                return;
            }
            "s" | "strike" | "del" => Some(Style::Strikethrough),
            "code" | "kbd" | "samp" | "tt" => Some(Style::Code),
            "sup" => Some(Style::Superscript),
            "sub" => Some(Style::Subscript),
            "a" => node.attribute("href").map(|dest| Style::Link {
                dest: dest.to_string(),
            }),
            _ => None,
        };
        let had_pending = run.pending.is_some();
        let mut start = run.text.string.len();
        self.inline(node, run);
        let inside = std::mem::replace(&mut self.marks, outer);
        // A space owed from before the element is drawn inside it, but
        // is not part of it.
        if had_pending && run.text.string.len() > start && run.pending.is_none() {
            start += 1;
        }
        let end = run.text.string.len();
        if end <= start {
            return;
        }
        let whole = || Stretch {
            drawn: start..end,
            span: at..self.pos,
        };
        match (outer.italic, inside.italic) {
            (false, true) => run.mark(Style::Emphasis, whole()),
            (true, false) => run.upright.push(whole()),
            _ => {}
        }
        match (outer.bold, inside.bold) {
            (false, true) => run.mark(Style::Strong, whole()),
            (true, false) => run.light.push(whole()),
            _ => {}
        }
        match (outer.small_caps, inside.small_caps) {
            (false, true) => run.mark(Style::SmallCaps, whole()),
            (true, false) => run.full_size.push(whole()),
            _ => {}
        }
        let script = said.script.map(|script| match script {
            Script::Super => Style::Superscript,
            Script::Sub => Style::Subscript,
        });
        // A tag and its class often say the same.
        let script = script.filter(|s| style.as_ref() != Some(s));
        for style in script.into_iter().chain(style) {
            run.mark(style, whole());
        }
    }

    /// A `br` or an `img`, at part character `at`.
    fn draw_empty(run: &mut Run, at: usize, node: Node) {
        if node.tag_name().name() == "br" {
            run.pending = None;
            run.touch(at);
            run.text.push("\n", at..at);
            return;
        }
        Self::draw_image(
            run,
            at,
            Style::Image {
                src: node.attribute("src").unwrap_or_default().to_string(),
                alt: node.attribute("alt").unwrap_or_default().to_string(),
                width: plain_number(node.attribute("width")),
                height: plain_number(node.attribute("height")),
            },
        );
    }

    /// An image drawn as one object character at part character `at`,
    /// which has no source characters of its own.
    fn draw_image(run: &mut Run, at: usize, style: Style) {
        run.touch(at);
        if let Some(space) = run.pending.take() {
            run.text.push(" ", space);
        }
        let start = run.text.string.len();
        run.text.push("\u{fffc}", at..at);
        run.text.styles.push(Styled {
            style,
            drawn: start..run.text.string.len(),
            span: at..at,
        });
    }

    /// An `svg` holding an image: the image is drawn here, the svg's
    /// text counted and not drawn.
    fn draw_svg(&mut self, node: Node, run: &mut Run) {
        let at = self.pos;
        if let Some(src) = svg_image(node).filter(|_| !self.marks.hidden) {
            let style = Style::Image {
                src: src.to_string(),
                alt: String::new(),
                width: None,
                height: None,
            };
            Self::draw_image(run, at, style);
        }
        self.count_child(node);
    }

    /// One level deeper into `node`, if the reader may go there; if not,
    /// `node`'s text is counted, not drawn, and the caller reads no
    /// further. A `true` is paired with `self.depth -= 1` after the read.
    fn descend(&mut self, node: Node) -> bool {
        if self.depth >= crate::MAX_DEPTH {
            // Never drawn, so not text the chapter has either.
            for child in node.children() {
                self.count_under(child, true);
            }
            return false;
        }
        self.depth += 1;
        true
    }

    /// Counts the text under `node`'s children without drawing it.
    fn count(&mut self, node: Node) {
        for child in node.children() {
            self.count_child(child);
        }
    }

    /// Counts `node`'s text, if it is text, or the text under it, noting
    /// the ids on the way.
    fn count_child(&mut self, node: Node) {
        self.count_under(node, self.marks.hidden);
    }

    /// [`Self::count_child`], with the text `hidden` from the start. A
    /// loop, not a recursion, as it is how the reader gets past nesting too
    /// deep to descend into. Text in svg and math is hidden too: counted,
    /// never drawn. The reader never descends into either, so whether
    /// `node` is inside one is told by `node` and what is below it.
    fn count_under(&mut self, node: Node, hidden: bool) {
        // Still to count, the next on top: the order a recursion takes.
        let mut stack = vec![(node, hidden)];
        while let Some((node, hidden)) = stack.pop() {
            #[cfg(test)]
            COUNT_STEPS.with(|c| c.set(c.get() + 1));
            if node.is_text() {
                let text = node.text().unwrap_or_default();
                self.has_text |= !hidden && text.chars().any(|c| !c.is_whitespace());
                self.pos += text.nfc().count();
            } else if node.is_element() {
                let name = node.tag_name().name();
                if uncounted(name) {
                    continue;
                }
                self.note_id(node);
                let hidden = hidden || matches!(name, "svg" | "math");
                stack.extend(node.children().rev().map(|c| (c, hidden)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Align, Block, BlockKind, Style, Text};

    fn wrap(body: &str) -> Vec<u8> {
        format!(
            "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>t</title></head>\
             <body>{body}</body></html>"
        )
        .into_bytes()
    }

    fn read(body: &str) -> Xhtml {
        parse(&wrap(body)).expect("parses")
    }

    fn text(block: &Block) -> &Text {
        match &block.kind {
            BlockKind::Heading { text, .. }
            | BlockKind::Paragraph(text)
            | BlockKind::Caption(text)
            | BlockKind::CaptionOver(text)
            | BlockKind::Code { text, .. } => text,
            other => panic!("no text in {other:?}"),
        }
    }

    #[test]
    fn paragraphs_and_headings_become_blocks() {
        let x = read("<h2>Title</h2><p>One.</p><p>Two.</p>");
        let b = &x.tree.blocks;
        assert!(matches!(b[0].kind, BlockKind::Heading { level: 2, .. }));
        assert!(matches!(b[1].kind, BlockKind::Paragraph(_)));
        assert!(matches!(b[2].kind, BlockKind::Paragraph(_)));
        let strings: Vec<_> = b.iter().map(|b| text(b).string.as_str()).collect();
        assert_eq!(strings, ["Title", "One.", "Two."]);
        assert_eq!(b[0].span, 0..5);
        assert_eq!(b[1].span, 5..9);
        assert_eq!(x.chars, 13);
    }

    /// `body` with `css` in a `<style>`.
    fn styled(css: &str, body: &str) -> Xhtml {
        let page = format!(
            "<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"{EPUB_NS}\">\
             <head><title>t</title><style>{css}</style></head><body>{body}</body></html>"
        );
        let x = parse(page.as_bytes()).expect("parses");
        // Whatever the CSS says, places in the text stay.
        let plain = read(&body.replace("epub:", ""));
        assert_eq!(x.chars, plain.chars, "{css}");
        assert_eq!(x.ids, plain.ids, "{css}");
        x
    }

    /// The drawn text of each style in the block, with its source's length.
    fn dressed(block: &Block) -> Vec<(Style, &str)> {
        let text = text(block);
        (text.styles.iter())
            .map(|s| (s.style.clone(), &text.string[s.drawn.clone()]))
            .collect()
    }

    const LOOKS: &str = ".i {font-style:italic} .b {font-weight:bold} .n {font-style:normal; \
        font-weight:normal} .up {vertical-align:super} .down {vertical-align:sub} \
        .caps {text-transform:uppercase} .gone {display:none}";

    #[test]
    fn a_class_gives_a_span_its_emphasis() {
        let x = styled(
            LOOKS,
            "<p>a <span class='i'>b</span> <span class='b'>c</span> \
             <span class='i b'>d</span> <span class='up'>e</span><span class='down'>f</span></p>",
        );
        let b = &x.tree.blocks[0];
        assert_eq!(text(b).string, "a b c d ef");
        assert_eq!(
            dressed(b),
            [
                (Style::Emphasis, "b"),
                (Style::Strong, "c"),
                (Style::Emphasis, "d"),
                (Style::Strong, "d"),
                (Style::Superscript, "e"),
                (Style::Subscript, "f"),
            ]
        );
        assert_eq!(text(b).styles[0].span, 2..3);
    }

    #[test]
    fn emphasis_on_a_block_or_around_it_covers_its_text() {
        for body in [
            "<p class='i'>a <b>b</b></p>",
            "<div class='i'><p>a <b>b</b></p></div>",
            "<div class='i'>a <b>b</b></div>",
            "<ul class='i'><li>a <b>b</b></li></ul>",
            "<blockquote class='i'>a <b>b</b></blockquote>",
        ] {
            let x = styled(LOOKS, body);
            let mut block = &x.tree.blocks[0];
            while let BlockKind::List { items, .. } = &block.kind {
                block = &items[0].blocks[0];
            }
            if let BlockKind::Quote(blocks) = &block.kind {
                block = &blocks[0];
            }
            assert_eq!(
                dressed(block),
                [(Style::Strong, "b"), (Style::Emphasis, "a b")],
                "{body}"
            );
        }
        let x = styled("body {font-style:italic}", "<p>a</p>");
        assert_eq!(dressed(&x.tree.blocks[0]), [(Style::Emphasis, "a")]);
        // Loose text before a block in it isn't in the block's.
        let x = styled(LOOKS, "<div>a<p class='i'>b</p>c</div>");
        let all: Vec<_> = x.tree.blocks.iter().map(dressed).collect();
        assert_eq!(all, [vec![], vec![(Style::Emphasis, "b")], vec![]]);
    }

    #[test]
    fn normal_leaves_a_hole_in_the_emphasis_around_it() {
        let x = styled(
            LOOKS,
            "<p><i>a <span class='n'>b <em>c</em> d</span> e</i></p>",
        );
        let b = &x.tree.blocks[0];
        assert_eq!(
            dressed(b),
            [
                (Style::Emphasis, "c"),
                (Style::Emphasis, "a "),
                (Style::Emphasis, " e"),
            ]
        );
        assert_eq!(text(b).styles[1].span, 0..2);
        assert_eq!(text(b).styles[2].span, 7..9);
        let x = styled(LOOKS, "<p class='i'>a <span class='n'>b</span></p>");
        assert_eq!(dressed(&x.tree.blocks[0]), [(Style::Emphasis, "a ")]);
    }

    #[test]
    fn small_caps_come_from_the_css() {
        let css = ".sc {font-variant: small-caps} .n {font-variant: normal}";
        let x = styled(
            css,
            "<p>a <span class='sc'>b <span class='n'>c</span></span></p><p class='sc'>d</p>\
             <h1 class='sc'>e</h1>",
        );
        let all: Vec<_> = x.tree.blocks.iter().map(dressed).collect();
        assert_eq!(
            all,
            [
                vec![(Style::SmallCaps, "b ")],
                vec![(Style::SmallCaps, "d")],
                vec![]
            ]
        );
    }

    #[test]
    fn normal_takes_a_tags_own_emphasis_back() {
        let x = styled(
            LOOKS,
            "<p><i class='n'>a <em>b</em></i> <b class='n'>c</b></p>",
        );
        assert_eq!(dressed(&x.tree.blocks[0]), [(Style::Emphasis, "b")]);
    }

    #[test]
    fn headings_captions_and_cells_keep_the_house_style_but_for_what_is_in_them() {
        let css =
            format!("{LOOKS} h1, .caption, td {{font-style:italic; text-transform:uppercase}}");
        let x = styled(
            &css,
            "<h1>a <span class='b'>b</span></h1><p class='caption'>c <span class='b'>d</span></p>\
             <table><tr><td>e <span class='b'>f</span></td></tr></table>",
        );
        assert_eq!(dressed(&x.tree.blocks[0]), [(Style::Strong, "b")]);
        assert_eq!(dressed(&x.tree.blocks[1]), [(Style::Strong, "d")]);
        let BlockKind::Table { rows, .. } = &x.tree.blocks[2].kind else {
            panic!()
        };
        assert_eq!(rows[0][0].text.string, "e f");
        assert_eq!(rows[0][0].text.styles.len(), 1);
    }

    #[test]
    fn capitals_come_from_the_letters_they_were() {
        let x = styled(
            LOOKS,
            "<p>a <span class='caps'>stra\u{df}e \u{e5}</span> b</p>",
        );
        let t = text(&x.tree.blocks[0]);
        assert_eq!(t.string, "a STRASSE \u{c5} b");
        let sources: Vec<_> = (t.string.char_indices())
            .map(|(i, _)| t.source_of(i))
            .collect();
        assert_eq!(sources, [0, 1, 2, 3, 4, 5, 6, 6, 7, 8, 9, 10, 11]);
        // Code is as written.
        let x = styled(LOOKS, "<pre class='caps i'>let x</pre>");
        assert_eq!(text(&x.tree.blocks[0]).string, "let x");
        assert_eq!(dressed(&x.tree.blocks[0]), []);
    }

    #[test]
    fn hidden_text_is_counted_and_not_drawn() {
        let x = styled(
            LOOKS,
            "<p>a <span class='gone' id='s'>b<br/><img src='i.png'/></span> c</p>\
             <div class='gone' id='d'><h1>t</h1><p id='p'>x</p><hr/><pre>y</pre>\
             <table><tr><td>z</td></tr></table><ul><li>v</li></ul></div>\
             <ul><li class='gone'>1</li><li>2</li></ul><p>end</p>",
        );
        let b = &x.tree.blocks;
        assert_eq!(b.len(), 3, "{b:#?}");
        assert_eq!(text(&b[0]).string, "a c");
        assert_eq!(text(&b[0]).source_of(2), 4);
        let BlockKind::List { items, .. } = &b[1].kind else {
            panic!()
        };
        assert_eq!(items.len(), 1);
        // "a b c" + "txyzv" + "12".
        assert_eq!(text(&b[2]).source_of(0), 12);
        assert!(x.has_text);
    }

    #[test]
    fn a_chapter_that_is_all_hidden_has_no_text() {
        let x = styled("body {display:none}", "<p id='a'>a</p>");
        assert!(x.tree.blocks.is_empty() && !x.has_text);
        assert_eq!(x.chars, 1);
    }

    #[test]
    fn a_hidden_note_is_drawn() {
        for mark in [
            "epub:type='x footnote'",
            "epub:type='endnote'",
            "epub:type='rearnote'",
            "epub:type='footnotes'",
            "epub:type='endnotes'",
            "epub:type='rearnotes'",
            "role='doc-footnote'",
            "role='doc-endnote'",
            "role='doc-endnotes'",
        ] {
            for body in [
                format!("<div class='gone'>a<aside {mark}><p>note</p></aside></div>"),
                format!("<aside class='gone' {mark}>note</aside>"),
            ] {
                let x = styled(LOOKS, &body);
                assert_eq!(x.tree.blocks.len(), 1, "{body}");
                assert_eq!(text(&x.tree.blocks[0]).string, "note");
            }
        }
        // A mark that refers to one is not one.
        let x = styled(LOOKS, "<a class='gone' epub:type='noteref'>1</a>");
        assert!(x.tree.blocks.is_empty());
    }

    #[test]
    fn emphasis_in_an_italic_caption_is_kept() {
        let x = styled(
            "figcaption, .caption {font-style:italic}",
            "<figure><figcaption>a <i>b</i></figcaption></figure>\
             <div class='caption'>a <i>b</i></div>",
        );
        for block in &x.tree.blocks {
            assert_eq!(dressed(block), [(Style::Emphasis, "b")]);
        }
    }

    #[test]
    fn hidden_text_out_of_place_is_not_text_the_chapter_has() {
        let x = styled(
            "table {display:none}",
            "<table>a<tr>b<td>c</td></tr></table>",
        );
        assert!(!x.has_text);
    }

    #[test]
    fn a_sheet_for_something_else_than_a_screen_does_not_apply() {
        for (media, applies) in [
            ("print", false),
            ("amzn-mobi", false),
            ("all", true),
            ("print, screen", true),
            ("not screen", false),
            ("only screen and (max-width: 400px)", false),
            ("", true),
        ] {
            let page = format!(
                "<html><head><style media='{media}'>p {{font-weight: bold}}</style></head>\
                 <body><p>a</p></body></html>"
            );
            let x = parse(page.as_bytes()).unwrap();
            let styles = &text(&x.tree.blocks[0]).styles;
            assert_eq!(!styles.is_empty(), applies, "{media}");
        }
    }

    #[test]
    fn hidden_rows_and_cells_are_left_out_of_a_table() {
        let x = styled(
            LOOKS,
            "<table><tr class='gone'><td>a</td></tr><tr><td class='gone'>b</td><td>c</td>\
             <td></td></tr></table>",
        );
        let BlockKind::Table { rows, .. } = &x.tree.blocks[0].kind else {
            panic!()
        };
        let texts: Vec<Vec<&str>> = (rows.iter())
            .map(|r| r.iter().map(|c| c.text.string.as_str()).collect())
            .collect();
        assert_eq!(texts, [["c", ""]]);
    }

    /// The blocks of `body`, their looks as they are before they are settled.
    fn measured(css: &str, body: &str) -> Vec<Block> {
        struct Own;
        impl Sheets for Own {
            fn linked(&mut self, _: &str) -> Option<Arc<Sheet>> {
                None
            }
            fn embedded(&mut self, css: &str) -> Option<Arc<Sheet>> {
                Some(Arc::new(Sheet::parse(css)))
            }
        }
        let page = format!("<html><head><style>{css}</style></head><body>{body}</body></html>");
        parse_styled(page.as_bytes(), &mut Own).unwrap().tree.blocks
    }

    #[test]
    fn blocks_have_the_alignment_of_the_css_or_the_tag() {
        use crate::Side::{Center, Right, Start};
        let css = ".c {text-align:center} .l {text-align:left} .r {text-align:right}";
        for (body, side) in [
            ("<p class='c'>a</p>", Center),
            ("<div class='c'><p>a</p></div>", Center),
            ("<div class='c'>a</div>", Center),
            ("<div class='c'><p class='l'>a</p></div>", Start),
            ("<p class='r'>a</p>", Right),
            ("<center><p>a</p></center>", Center),
            ("<p align='right'>a</p>", Right),
            ("<div align='CENTER'><p>a</p></div>", Center),
            ("<center><p align='left'>a</p></center>", Start),
            ("<p align='right' class='c'>a</p>", Center),
            ("<h1 class='c'>a</h1>", Start),
            ("<p class='caption c'>a</p>", Start),
            ("<p>a</p>", Start),
        ] {
            assert_eq!(measured(css, body)[0].look.align, side, "{body}");
        }
    }

    #[test]
    fn blocks_are_measured_with_what_is_around_them() {
        let of = |css: &str, body: &str| {
            let blocks = measured(css, body);
            let last = blocks.last().unwrap();
            last.look.measured.map(|m| (m.indent, m.above, m.left))
        };
        assert_eq!(of("", "<p>a</p><p>b</p>"), Some((0.0, 1.0, 0.0)));
        assert_eq!(of("", "<div>a</div><div>b</div>"), Some((0.0, 0.0, 0.0)));
        assert_eq!(
            of(
                "div {margin-left:1em; padding-left:.5em} p {margin:0 0 0 2em; text-indent:1em}",
                "<div><div><p>a</p></div></div>"
            ),
            Some((1.0, 0.0, 5.0))
        );
        // Inherited, but for the margins.
        assert_eq!(
            of("body {text-indent:2em; margin:0} p {margin:0}", "<p>a</p>"),
            Some((2.0, 0.0, 0.0))
        );
        // The largest of the margins that touch, through what is empty.
        let css = "div {margin:2em 0 3em} p {margin:1em 0}";
        assert_eq!(
            of(css, "<p>a</p><div><p>b</p></div>"),
            Some((0.0, 2.0, 0.0))
        );
        assert_eq!(
            of(css, "<div><p>a</p></div><p>b</p>"),
            Some((0.0, 3.0, 0.0))
        );
        assert_eq!(
            of(css, "<p>a</p><div></div><p>b</p>"),
            Some((0.0, 3.0, 0.0))
        );
        // Those have the look of the house.
        for body in ["<h1>a</h1>", "<p class='caption'>a</p>"] {
            assert_eq!(of("", body), None, "{body}");
        }
    }

    /// The texts of the blocks that start a page.
    fn starting_pages(body: &str) -> Vec<String> {
        fn walk(blocks: &[Block], out: &mut Vec<String>) {
            for block in blocks {
                let starts = block.look.new_page;
                match &block.kind {
                    BlockKind::Quote(blocks) => {
                        assert!(!starts);
                        walk(blocks, out);
                    }
                    BlockKind::List { items, .. } => {
                        assert!(!starts);
                        items.iter().for_each(|i| walk(&i.blocks, out));
                    }
                    BlockKind::Table { rows, .. } if starts => {
                        out.push(rows[0][0].text.string.clone());
                    }
                    BlockKind::Rule if starts => out.push("rule".into()),
                    BlockKind::Table { .. } | BlockKind::Rule => {}
                    _ if starts => out.push(text(block).string.clone()),
                    _ => {}
                }
            }
        }
        let css = ".b {page-break-before:always} .a {break-after:page} .gone {display:none}";
        let mut out = Vec::new();
        walk(&measured(css, body), &mut out);
        out
    }

    #[test]
    fn a_page_break_goes_to_the_next_block_drawn() {
        for (body, starts) in [
            ("<p>x</p><p class='b'>a</p><p>b</p>", vec!["a"]),
            ("<p>x</p><p class='b'></p><div></div><p>a</p>", vec!["a"]),
            ("<p>x</p><div class='a'/><h1>a</h1><p>b</p>", vec!["a"]),
            ("<p>x</p><p class='a'>y</p>loose<p>b</p>", vec!["loose"]),
            ("<p>x</p><div class='b'>loose<p>b</p></div>", vec!["loose"]),
            (
                "<p>x</p><div class='b'><div><p>a</p><p>b</p></div></div>",
                vec!["a"],
            ),
            ("<div class='a'><p>x</p><p>y</p></div><p>a</p>", vec!["a"]),
            ("<p>x</p><ul class='b'><li>a</li><li>b</li></ul>", vec!["a"]),
            ("<ul><li>x</li><li class='b'>a</li></ul>", vec!["a"]),
            (
                "<p>x</p><blockquote class='b'><p>a</p></blockquote>",
                vec!["a"],
            ),
            (
                "<p>x</p><table class='b'><tr><td>a</td></tr></table>",
                vec!["a"],
            ),
            ("<p>x</p><table class='b'></table><p>a</p>", vec!["a"]),
            ("<p>x</p><hr class='b'/><p>b</p>", vec!["rule"]),
            (
                "<p>x</p><table><tr class='b'><td class='b'>a</td></tr></table><p>b</p>",
                vec![],
            ),
            (
                "<p>x</p><div class='gone'><p class='b a'>a</p></div><p>b</p>",
                vec![],
            ),
            ("<p>x</p><p class='a'>y</p>", vec![]),
        ] {
            assert_eq!(starting_pages(body), starts, "{body}");
        }
    }

    #[test]
    fn a_list_can_be_without_markers() {
        let markers = |css: &str, body: &str| {
            let blocks = measured(css, body);
            let BlockKind::List { markers, items, .. } = &blocks[0].kind else {
                panic!()
            };
            let inner = items[0].blocks.iter().find_map(|b| match b.kind {
                BlockKind::List { markers, .. } => Some(markers),
                _ => None,
            });
            (*markers, inner)
        };
        let list = "<ul class='n'><li>a<ul><li>b</li></ul></li></ul>";
        assert_eq!(markers("", list), (true, Some(true)));
        assert_eq!(
            markers(".n {list-style-type:none}", list),
            (false, Some(true))
        );
        assert_eq!(markers("li {list-style:none}", list), (false, Some(false)));
        // One of them has a marker.
        let some = "<ol><li class='n'>a</li><li>b</li></ol>";
        assert_eq!(markers(".n {list-style:none}", some), (true, None));
    }

    #[test]
    fn code_is_not_in_capitals_nor_hidden_images_drawn() {
        let x = styled(
            LOOKS,
            "<pre>a <span class='caps'>let</span></pre>\
             <div class='gone'><svg><image href='i.png'/></svg></div>",
        );
        assert_eq!(x.tree.blocks.len(), 1);
        assert_eq!(text(&x.tree.blocks[0]).string, "a let");
    }

    #[test]
    fn a_style_attribute_is_read_without_a_sheet() {
        let x = read("<p><span style='font-style: italic'>a</span></p>");
        assert_eq!(dressed(&x.tree.blocks[0]), [(Style::Emphasis, "a")]);
    }

    #[test]
    fn linked_and_embedded_sheets_apply_in_their_order() {
        struct Two;
        impl Sheets for Two {
            fn linked(&mut self, href: &str) -> Option<Arc<Sheet>> {
                (href == "a.css").then(|| Arc::new(Sheet::parse("p {font-style: italic}")))
            }
            fn embedded(&mut self, css: &str) -> Option<Arc<Sheet>> {
                Some(Arc::new(Sheet::parse(css)))
            }
        }
        let link = "<link rel='stylesheet' href='a.css'/>";
        let own = "<style>p {font-style: normal}</style>";
        for (head, italic) in [
            (format!("{own}{link}"), true),
            (format!("{link}{own}"), false),
            (link.replace("stylesheet", "alternate stylesheet"), false),
            (link.replace("stylesheet", "StyleSheet"), true),
            (link.replace("a.css", "b.css"), false),
        ] {
            let page = format!("<html><head>{head}</head><body><p>a</p></body></html>");
            let x = parse_styled(page.as_bytes(), &mut Two).unwrap();
            let styles = &text(&x.tree.blocks[0]).styles;
            assert_eq!(!styles.is_empty(), italic, "{head}");
        }
    }

    #[test]
    fn whitespace_collapses_and_trims_at_block_edges() {
        let x = read("<p>\n  a   b\n\tc  </p>");
        let t = text(&x.tree.blocks[0]);
        assert_eq!(t.string, "a b c");
        // Body text: "\n  a   b\n\tc  ".
        let sources: Vec<_> = t
            .string
            .char_indices()
            .map(|(i, _)| t.source_of(i))
            .collect();
        assert_eq!(sources, [3, 4, 7, 8, 10]);
        assert_eq!(x.chars, 13);
    }

    #[test]
    fn whitespace_between_blocks_makes_no_paragraph_but_counts() {
        let x = read("<p>a</p>\n   \n<p>b</p>");
        assert_eq!(x.tree.blocks.len(), 2);
        assert_eq!(x.chars, 7);
        assert_eq!(text(&x.tree.blocks[1]).source_of(0), 6);
    }

    #[test]
    fn containers_flatten_and_loose_text_is_its_own_paragraph() {
        let x = read("<div>loose <i>x</i><p>inner</p>tail</div>");
        let strings: Vec<_> = x
            .tree
            .blocks
            .iter()
            .map(|b| {
                assert!(matches!(b.kind, BlockKind::Paragraph(_)));
                text(b).string.as_str()
            })
            .collect();
        assert_eq!(strings, ["loose x", "inner", "tail"]);
        assert_eq!(x.tree.blocks[0].span, 0..7);
        assert_eq!(x.tree.blocks[2].span, 12..16);
    }

    #[test]
    fn figcaptions_and_caption_classes_become_captions() {
        let x = read(
            "<figure><figcaption>Before</figcaption><img src=\"a.png\"/></figure>\
             <figure><img src=\"b.png\"/><figcaption><p>In a p</p><p>Credit</p></figcaption></figure>\
             <p class=\"image\"><img src=\"c.png\"/></p>\
             <p class=\"wide Caption1\">By class</p>\
             <p class=\"captiona\">Suffixed</p>\
             <p class=\"nocaption\">Not one</p>\
             <p class=\"uncaptioned\">Nor this</p>\
             <p>Plain</p>",
        );
        let kinds: Vec<_> = x
            .tree
            .blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::Caption(t) => Some(("caption", t.string.as_str())),
                BlockKind::CaptionOver(t) => Some(("caption over", t.string.as_str())),
                BlockKind::Paragraph(t) if !t.string.starts_with('\u{FFFC}') => {
                    Some(("para", t.string.as_str()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            kinds,
            [
                ("caption over", "Before"),
                ("caption", "In a p"),
                ("caption", "Credit"),
                ("caption", "By class"),
                ("caption", "Suffixed"),
                ("para", "Not one"),
                ("para", "Nor this"),
                ("para", "Plain"),
            ]
        );
        // The caption keeps its source map: "Before" starts the part.
        let BlockKind::CaptionOver(t) = &x.tree.blocks[0].kind else {
            panic!("{:?}", x.tree.blocks[0])
        };
        assert_eq!(t.source_of(0), 0);
    }

    #[test]
    fn a_caption_class_on_a_container_marks_its_loose_text_and_ps() {
        let x = read(
            "<div class=\"caption\">Loose</div>\
             <div class=\"Caption1\"><p>Wrapped</p>Trailing</div>\
             <div class=\"nocaption\">Not one</div>\
             <p>After</p>",
        );
        let kinds: Vec<_> = x
            .tree
            .blocks
            .iter()
            .map(|b| match &b.kind {
                BlockKind::Caption(t) => ("caption", t.string.as_str()),
                BlockKind::Paragraph(t) => ("para", t.string.as_str()),
                k => panic!("{k:?}"),
            })
            .collect();
        assert_eq!(
            kinds,
            [
                ("caption", "Loose"),
                ("caption", "Wrapped"),
                ("caption", "Trailing"),
                ("para", "Not one"),
                ("para", "After"),
            ]
        );
    }

    #[test]
    fn blocks_by_element() {
        let x = read(
            "<blockquote><p>q</p></blockquote>\
             <ul><li>a</li><li>b</li></ul>\
             <ol start=\"3\"><li><p>c</p></li></ol>\
             <pre>  two  spaces\nnext</pre>\
             <table><thead><tr><th>H1</th><th>H2</th></tr></thead>\
             <tbody><tr><td>1</td><td>2</td></tr><tr><td>3</td><td>4</td></tr></tbody></table>\
             <hr/>\
             <dl><dt>term</dt><dd>def</dd></dl>",
        );
        let b = &x.tree.blocks;
        let BlockKind::Quote(inner) = &b[0].kind else {
            panic!("{:?}", b[0])
        };
        assert_eq!(text(&inner[0]).string, "q");
        let BlockKind::List { start, items, .. } = &b[1].kind else {
            panic!("{:?}", b[1])
        };
        assert_eq!(*start, None);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].task, None);
        assert_eq!(items[0].span, 1..2);
        assert_eq!(text(&items[1].blocks[0]).string, "b");
        let BlockKind::List { start, items, .. } = &b[2].kind else {
            panic!("{:?}", b[2])
        };
        assert_eq!(*start, Some(3));
        assert_eq!(text(&items[0].blocks[0]).string, "c");
        let BlockKind::Code { info, text: t } = &b[3].kind else {
            panic!("{:?}", b[3])
        };
        assert_eq!(*info, None);
        assert_eq!(t.string, "  two  spaces\nnext");
        let BlockKind::Table { align, head, rows } = &b[4].kind else {
            panic!("{:?}", b[4])
        };
        assert!(align.iter().all(|a| *a == Align::None));
        let heads: Vec<_> = head.iter().map(|c| c.text.string.as_str()).collect();
        assert_eq!(heads, ["H1", "H2"]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1][0].text.string, "3");
        assert!(matches!(b[5].kind, BlockKind::Rule));
        assert!(b[5].span.is_empty());
        assert_eq!(text(&b[6]).string, "term");
        assert_eq!(text(&b[7]).string, "def");
        assert_eq!(b.len(), 8);
    }

    #[test]
    fn head_script_style_svg_math_are_not_read() {
        let x = read(
            "<p>a</p><style>p { color: red }</style><script>var x;</script>\
             <svg><text>s</text></svg><math><mi>m</mi></math><p>b</p>",
        );
        // svg and math text counts (a, s, m, b) but is not drawn.
        assert_eq!(x.tree.blocks.len(), 2);
        assert_eq!(x.chars, 4);
        assert_eq!(text(&x.tree.blocks[1]).source_of(0), 3);
    }

    #[test]
    fn entities_and_nfc() {
        let x = read("<p>a&nbsp;b&mdash;c e&#x301;</p>");
        assert_eq!(text(&x.tree.blocks[0]).string, "a\u{a0}b\u{2014}c \u{e9}");
        assert_eq!(x.chars, 7);
    }

    #[test]
    fn a_doctype_is_allowed() {
        let doc = "<?xml version=\"1.0\"?><!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.1//EN\" \
                   \"http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd\">\
                   <html xmlns=\"http://www.w3.org/1999/xhtml\"><body><p>a&nbsp;b</p></body></html>";
        let x = parse(doc.as_bytes()).expect("parses");
        assert_eq!(text(&x.tree.blocks[0]).string, "a\u{a0}b");
    }

    #[test]
    fn a_decomposed_character_counts_once_before_what_follows() {
        let x = read("<p>e\u{301}x</p>");
        let t = text(&x.tree.blocks[0]);
        assert_eq!(t.string, "\u{e9}x");
        assert_eq!(t.source_of(t.string.find('x').unwrap()), 1);
        assert_eq!(x.chars, 2);
    }

    #[test]
    fn a_bom_is_skipped_and_other_encodings_fail() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend(wrap("<p>x</p>"));
        assert_eq!(parse(&bytes).expect("parses").chars, 1);
        let mut latin1 = wrap("<p>Caf?</p>");
        let at = latin1.iter().position(|&b| b == b'?').unwrap();
        latin1[at] = 0xE9;
        assert!(parse(&latin1).is_err());
        assert!(parse(b"<html><body><p>unclosed</body></html>").is_err());
    }

    fn styles_of(t: &Text) -> Vec<(Style, &str, Range<usize>)> {
        t.styles
            .iter()
            .map(|s| (s.style.clone(), &t.string[s.drawn.clone()], s.span.clone()))
            .collect()
    }

    #[test]
    fn inline_elements_become_styles() {
        let x = read(
            "<p><i>a</i><em>b</em><cite>c</cite><b>d</b><strong>e</strong><s>f</s><del>g</del>\
             <code>h</code><kbd>i</kbd><sup>j</sup><sub>k</sub><a href=\"x.html#y\">l</a>\
             <span>m</span><small>n</small><u>o</u><a>p</a></p>",
        );
        let t = text(&x.tree.blocks[0]);
        assert_eq!(t.string, "abcdefghijklmnop");
        let want = [
            (Style::Emphasis, "a"),
            (Style::Emphasis, "b"),
            (Style::Emphasis, "c"),
            (Style::Strong, "d"),
            (Style::Strong, "e"),
            (Style::Strikethrough, "f"),
            (Style::Strikethrough, "g"),
            (Style::Code, "h"),
            (Style::Code, "i"),
            (Style::Superscript, "j"),
            (Style::Subscript, "k"),
            (
                Style::Link {
                    dest: "x.html#y".into(),
                },
                "l",
            ),
        ];
        let got = styles_of(t);
        assert_eq!(got.len(), want.len());
        for (i, ((style, drawn, span), (w, wd))) in got.iter().zip(want).enumerate() {
            assert_eq!((style, *drawn), (&w, wd));
            assert_eq!(*span, i..i + 1);
        }
    }

    #[test]
    fn a_style_does_not_take_the_space_before_it() {
        let x = read("<p>a <i>b</i> c</p>");
        let t = text(&x.tree.blocks[0]);
        assert_eq!(t.string, "a b c");
        assert_eq!(styles_of(t), [(Style::Emphasis, "b", 2..3)]);
    }

    #[test]
    fn a_br_is_a_hard_break() {
        let x = read("<p>a<br/>b</p>");
        let t = text(&x.tree.blocks[0]);
        assert_eq!(t.string, "a\nb");
        assert_eq!(t.source_of(1), 1);
        assert_eq!(t.source_of(2), 1);
        assert_eq!(x.chars, 2);
    }

    #[test]
    fn an_image_is_an_object_character() {
        let x = read("<p>x<img src=\"i/f1.png\" alt=\"f1\"/></p>");
        let t = text(&x.tree.blocks[0]);
        assert_eq!(t.string, "x\u{fffc}");
        assert_eq!(
            styles_of(t),
            [(
                Style::Image {
                    src: "i/f1.png".into(),
                    alt: "f1".into(),
                    width: None,
                    height: None,
                },
                "\u{fffc}",
                1..1
            )]
        );
        assert_eq!(t.source_of(1), 1);
    }

    #[test]
    fn ids_record_where_their_text_begins() {
        let x = read("<h1 id=\"h\">Hi</h1>\n<p>Note<a id=\"r1\"/><sup>1</sup></p><a id=\"end\"/>");
        let want: Vec<(String, usize)> = vec![("h".into(), 0), ("r1".into(), 7), ("end".into(), 8)];
        assert_eq!(x.ids, want);
        assert_eq!(x.chars, 8);
    }

    #[test]
    fn ids_on_lists_and_tables_are_recorded() {
        let x = read(
            "<ul id=\"u\"><li id=\"l\">a</li></ul><table><tr id=\"r\"><td id=\"c\">b</td></tr></table>",
        );
        let ids: Vec<_> = x.ids.iter().map(|(i, p)| (i.as_str(), *p)).collect();
        assert_eq!(ids, [("u", 0), ("l", 0), ("r", 1), ("c", 1)]);
    }

    #[test]
    fn a_repeated_id_keeps_its_first_place() {
        let x = read("<p id=\"a\">x</p><p id=\"a\">y</p>");
        let want: Vec<(String, usize)> = vec![("a".into(), 0)];
        assert_eq!(x.ids, want);
    }

    #[test]
    fn a_legacy_a_name_is_an_id() {
        let x = read("<p>ab<a name=\"n\"/>c</p>");
        let want: Vec<(String, usize)> = vec![("n".into(), 2)];
        assert_eq!(x.ids, want);
    }

    #[test]
    fn whitespace_is_counted_but_is_not_text() {
        let x = read("\n  <div>\n  </div>\n");
        assert_eq!((x.chars, x.has_text), (7, false));
        assert!(read("\n<p>x</p>\n").has_text);
        // Text nobody draws counts for offsets but is not text.
        assert!(!read("<svg><text>t</text></svg>").has_text);
    }

    #[test]
    fn many_distinct_ids_take_a_linear_number_of_lookups() {
        const N: usize = 2000;
        let body: String = (0..N).map(|i| format!("<p id=\"i{i}\">a</p>")).collect();
        ID_LOOKUPS.with(|c| c.set(0));
        let x = read(&body);
        assert_eq!(x.ids.len(), N);
        assert_eq!(x.ids.last().map(|(i, _)| i.as_str()), Some("i1999"));
        assert!(ID_LOOKUPS.with(|c| c.get()) <= 2 * N);
    }

    #[test]
    fn img_size_attributes_are_plain_numbers() {
        let size = |attrs: &str| {
            let x = read(&format!("<p><img src=\"a.png\" {attrs}/></p>"));
            match &text(&x.tree.blocks[0]).styles[0].style {
                Style::Image { width, height, .. } => (*width, *height),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(size("width=\"100\" height=\"50%\""), (Some(100), None));
        assert_eq!(size("width=\"0\" height=\" 7 \""), (None, Some(7)));
        assert_eq!(size("width=\"100px\""), (None, None));
        assert_eq!(size(""), (None, None));
    }

    const SVG: &str = "xmlns=\"http://www.w3.org/2000/svg\" \
                       xmlns:xlink=\"http://www.w3.org/1999/xlink\"";

    #[test]
    fn an_svg_image_is_an_image() {
        let x = read(&format!(
            "<div><svg {SVG}><title>t</title><image xlink:href=\"../i/c.jpg\"/></svg></div>\
             <p>after</p>"
        ));
        assert_eq!(x.tree.blocks.len(), 2);
        let t = text(&x.tree.blocks[0]);
        assert_eq!(t.string, "\u{fffc}");
        assert!(matches!(
            &t.styles[0].style,
            Style::Image { src, alt, .. } if src == "../i/c.jpg" && alt.is_empty()
        ));
        assert_eq!(x.tree.blocks[1].span.start, 1);
        assert_eq!(x.chars, 6);
    }

    #[test]
    fn an_svg_image_inside_a_paragraph_stays_in_it() {
        let x = read(&format!(
            "<p>a<svg {SVG}><image href=\"c.jpg\"/></svg>b</p>"
        ));
        assert_eq!(x.tree.blocks.len(), 1);
        assert_eq!(text(&x.tree.blocks[0]).string, "a\u{fffc}b");
    }

    #[test]
    fn an_svg_without_an_image_draws_nothing() {
        let x = read(&format!("<div><svg {SVG}><rect/></svg></div>"));
        assert!(x.tree.blocks.is_empty());
    }

    #[test]
    fn the_first_image_is_noted() {
        assert_eq!(
            read("<p><img src=\"a.png\"/></p>").first_image.as_deref(),
            Some("a.png")
        );
        let svg = read(&format!("<svg {SVG}><image xlink:href=\"c.jpg\"/></svg>"));
        assert_eq!(svg.first_image.as_deref(), Some("c.jpg"));
        let rect = read(&format!("<svg {SVG}><rect/></svg>"));
        assert_eq!(rect.first_image, None);
        assert_eq!(read("<p>x</p>").first_image, None);
    }

    #[test]
    fn the_cover_mark() {
        let doc = |body: &str| {
            format!(
                "<html xmlns=\"http://www.w3.org/1999/xhtml\" \
                 xmlns:epub=\"http://www.idpf.org/2007/ops\"><body{body}</body></html>"
            )
        };
        let cover = |body: &str| parse(doc(body).as_bytes()).expect("parses").cover;
        assert!(cover(" epub:type=\"cover\"><p>x</p>"));
        assert!(cover(
            "><section epub:type=\"frontmatter cover\"><p>x</p></section>"
        ));
        assert!(!cover("><p>x</p>"));
        assert!(!cover(" epub:type=\"bodymatter\"><p>x</p>"));
    }

    /// Runs `f` on a thread with a 2 MiB stack, the default for threads
    /// Rust starts, so a test doesn't depend on the runner's stack.
    fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(f)
            .unwrap()
            .join()
            .unwrap()
    }

    /// `open` and `close` `n` times around `inner`.
    fn nested(open: &str, inner: &str, close: &str, n: usize) -> String {
        format!("{}{inner}{}", open.repeat(n), close.repeat(n))
    }

    #[test]
    fn deep_nesting_is_counted_without_running_out_of_stack() {
        let cases = [
            ("<div>", "</div>"),
            ("<blockquote>", "</blockquote>"),
            ("<ul><li>", "</li></ul>"),
            ("<span>", "</span>"),
            ("<em>", "</em>"),
            ("<p><em>", "</em></p>"),
            ("<svg><g>", "</g></svg>"),
            ("<ul>", "</ul>"),
            ("<ol><ul>", "</ul></ol>"),
            ("<table><caption>", "</caption></table>"),
        ];
        for (open, close) in cases {
            let body = nested(open, "deep", close, 10_000);
            let x = on_small_stack(move || read(&body).chars);
            assert_eq!(x, 4, "{open}");
        }
        let rows = nested("<thead>", "<tr><td>deep</td></tr>", "</thead>", 10_000);
        let body = format!("<table>{rows}</table>");
        assert_eq!(on_small_stack(move || read(&body).chars), 4, "thead");
    }

    #[test]
    fn text_at_every_level_past_the_limit_is_counted_in_linear_time() {
        const N: usize = 10_000;
        let body = nested("<div>x", "", "</div>", N);
        let steps = on_small_stack(move || {
            COUNT_STEPS.with(|c| c.set(0));
            let chars = read(&body).chars;
            (chars, COUNT_STEPS.with(|c| c.get()))
        });
        assert_eq!(steps.0, N);
        assert!(steps.1 <= 4 * N, "{} steps", steps.1);
    }

    #[test]
    fn what_lies_past_the_limit_keeps_its_ids_and_places() {
        let deep = nested("<div>", "ab<span id=\"in\">c</span>", "</div>", 10_000);
        let body = format!("<p>Before.</p>{deep}<p id=\"after\">After.</p>");
        let x = on_small_stack(move || read(&body));
        let ids: Vec<_> = x.ids.iter().map(|(i, p)| (i.as_str(), *p)).collect();
        assert_eq!(ids, [("in", 9), ("after", 10)]);
        let last = x.tree.blocks.last().unwrap();
        assert_eq!(text(last).string, "After.");
        assert_eq!(last.span, 10..16);
        assert_eq!(x.chars, 16);
    }

    #[test]
    fn text_past_the_limit_is_not_text_the_chapter_has() {
        let body = nested("<div>", "deep", "</div>", 10_000);
        assert!(!on_small_stack(move || read(&body).has_text));
        assert!(read(&nested("<div>", "deep", "</div>", 50)).has_text);
    }

    #[test]
    fn text_nested_as_deep_as_a_book_goes_is_drawn() {
        for (open, close) in [
            ("<div>", "</div>"),
            ("<blockquote>", "</blockquote>"),
            ("<em>", "</em>"),
        ] {
            let x = read(&nested(open, "deep", close, 50));
            assert_eq!(x.chars, 4);
            let mut blocks = &x.tree.blocks;
            while let [
                Block {
                    kind: BlockKind::Quote(inner),
                    ..
                },
            ] = blocks.as_slice()
            {
                blocks = inner;
            }
            assert_eq!(text(&blocks[0]).string, "deep", "{open}");
        }
    }

    #[test]
    fn a_bare_ampersand_is_read_as_one() {
        let x = read("<p id=\"a\">Tom & Jerry</p>");
        assert_eq!(text(&x.tree.blocks[0]).string, "Tom & Jerry");
        assert_eq!(x.chars, 11);
        let want: Vec<(String, usize)> = vec![("a".into(), 0)];
        assert_eq!(x.ids, want);
    }

    #[test]
    fn a_bare_ampersand_in_an_href_is_kept_in_the_link() {
        let x = read("<p><a href=\"x.xhtml?a=1&b=2\">link</a></p>");
        let t = text(&x.tree.blocks[0]);
        assert_eq!(t.string, "link");
        assert!(matches!(
            &t.styles[0].style,
            Style::Link { dest } if dest == "x.xhtml?a=1&b=2"
        ));
    }

    #[test]
    fn references_xml_knows_are_kept_beside_a_bare_ampersand() {
        let x = read("<p>&lt; &amp; &#65;&#x42; & <![CDATA[a&b]]></p>");
        assert_eq!(text(&x.tree.blocks[0]).string, "< & AB & a&b");
    }

    #[test]
    fn an_undeclared_prefix_is_declared() {
        let x = read("<section epub:type=\"chapter\"><p>One.</p></section><p x:y=\"z\">Two &</p>");
        let strings: Vec<_> = x
            .tree
            .blocks
            .iter()
            .map(|b| text(b).string.as_str())
            .collect();
        assert_eq!(strings, ["One.", "Two &"]);
    }

    #[test]
    fn many_bare_ampersands_are_escaped_in_linear_time() {
        const N: usize = 20_000;
        REFERENCE_STEPS.with(|c| c.set(0));
        let x = read(&format!("<p>{}</p>", "& ".repeat(N)));
        assert_eq!(x.chars, 2 * N);
        let steps = REFERENCE_STEPS.with(|c| c.get());
        assert!(steps <= 4 * N, "{steps} steps");
    }

    #[test]
    fn a_cover_marked_with_an_undeclared_epub_prefix_is_a_cover() {
        let x = parse(
            b"<html xmlns=\"http://www.w3.org/1999/xhtml\"><body epub:type=\"cover\">\
              <img src=\"c.jpg\"/></body></html>",
        )
        .expect("parses");
        assert!(x.cover);
        assert!(!x.has_text);
        assert_eq!(x.first_image.as_deref(), Some("c.jpg"));
    }

    #[test]
    fn a_prefix_is_declared_on_the_root_past_what_comes_before_it() {
        let x = parse(
            b"<?xml version=\"1.0\"?><?pi <a?>\
              <!DOCTYPE html [<!ENTITY e \"<b>x</b>\">]>\
              <!-- <b>old</b> --><html xmlns=\"http://www.w3.org/1999/xhtml\">\
              <body epub:type=\"bodymatter\"><p>One.</p></body></html>",
        )
        .expect("parses");
        assert_eq!(text(&x.tree.blocks[0]).string, "One.");
    }

    #[test]
    fn a_chapter_broken_otherwise_is_still_unreadable() {
        assert!(parse(&wrap("<p>x</div>")).is_err());
        assert!(parse(&wrap("<p>x & y</div>")).is_err());
    }

    /// The items of the list at `blocks[i]`: each item's blocks' texts.
    fn items(blocks: &[Block], i: usize) -> Vec<Vec<String>> {
        let BlockKind::List { items, .. } = &blocks[i].kind else {
            panic!("not a list: {:?}", blocks[i].kind);
        };
        items
            .iter()
            .map(|item| {
                item.blocks
                    .iter()
                    .map(|b| match &b.kind {
                        BlockKind::List { items, .. } => format!("list of {}", items.len()),
                        _ => text(b).string.clone(),
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_tables_caption_is_a_caption_before_it() {
        let x = read(
            "<table>\n<caption id=\"c\">Table 1: <a href=\"#n\">sizes</a></caption>\
             <tr><td>a</td></tr></table>",
        );
        let b = &x.tree.blocks;
        assert!(
            matches!(b[0].kind, BlockKind::CaptionOver(_)),
            "{:?}",
            b[0].kind
        );
        let caption = text(&b[0]);
        assert_eq!(caption.string, "Table 1: sizes");
        assert!(matches!(&caption.styles[0].style, Style::Link { dest } if dest == "#n"));
        assert_eq!(b[0].span, 1..15);
        assert!(matches!(b[1].kind, BlockKind::Table { .. }));
        assert_eq!(b[1].span, 15..16);
        let ids: Vec<_> = x.ids.iter().map(|(i, p)| (i.as_str(), *p)).collect();
        assert_eq!(ids, [("c", 1)]);
        assert_eq!(x.chars, 16);
    }

    #[test]
    fn a_caption_after_a_tables_rows_is_a_caption_after_it() {
        let x = read(
            "<table><tr><td>a</td></tr><caption id=\"c\">late</caption>\
             <tr><td>b</td></tr></table>",
        );
        let b = &x.tree.blocks;
        let BlockKind::Table { rows, .. } = &b[0].kind else {
            panic!("{:?}", b[0].kind)
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(b[0].span, 0..2);
        assert!(
            matches!(b[1].kind, BlockKind::Caption(_)),
            "{:?}",
            b.get(1).map(|b| &b.kind)
        );
        assert_eq!(text(&b[1]).string, "late");
        assert_eq!(b[1].span, 2..6);
        let ids: Vec<_> = x.ids.iter().map(|(i, p)| (i.as_str(), *p)).collect();
        assert_eq!(ids, [("c", 2)]);
        assert_eq!(x.chars, 6);
    }

    #[test]
    fn late_captions_in_a_row_group_and_after_it_follow_the_table_in_order() {
        let x = read(
            "<table><tbody><tr><td>a</td></tr><caption>x</caption></tbody>\
             <caption>y</caption></table>",
        );
        let b = &x.tree.blocks;
        assert!(
            matches!(b[0].kind, BlockKind::Table { .. }),
            "{:?}",
            b[0].kind
        );
        assert_eq!(b[0].span, 0..1);
        let captions: Vec<_> = b[1..]
            .iter()
            .map(|b| match &b.kind {
                BlockKind::Caption(t) => (t.string.as_str(), b.span.clone()),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(captions, [("x", 1..2), ("y", 2..3)]);
        assert_eq!(x.chars, 3);
    }

    #[test]
    fn a_list_directly_in_a_list_nests_under_the_item_before_it() {
        let x = read("<ul><li>a</li><ul><li>b</li></ul><li>c</li></ul>");
        assert_eq!(
            items(&x.tree.blocks, 0),
            [vec!["a", "list of 1"], vec!["c"]]
        );
        let BlockKind::List { items, .. } = &x.tree.blocks[0].kind else {
            unreachable!()
        };
        assert_eq!(items[0].span, 0..2);
        assert_eq!(x.chars, 3);
    }

    #[test]
    fn a_paragraph_directly_in_a_list_continues_the_item_before_it() {
        let x = read("<ol>\n<li>a</li>\n<p>more</p>\n<li>b</li>\n</ol>");
        assert_eq!(items(&x.tree.blocks, 0), [vec!["a", "more"], vec!["b"]]);
    }

    #[test]
    fn loose_inline_content_in_a_list_is_one_paragraph() {
        let x = read("<ul><li>i</li>a <em>b</em> c<li>j</li></ul>");
        assert_eq!(items(&x.tree.blocks, 0), [vec!["i", "a b c"], vec!["j"]]);
    }

    #[test]
    fn a_tables_caption_alone_is_a_caption_and_no_table() {
        let x = read("<table><caption>c</caption></table>");
        let b = &x.tree.blocks;
        assert!(matches!(b[0].kind, BlockKind::Caption(_)));
        assert_eq!(b[0].span, 0..1);
        assert_eq!(b.len(), 1);
    }

    #[test]
    fn the_captions_of_a_dropped_table_are_not_the_next_tables() {
        let x = read(
            "<table><caption>a</caption><caption>b</caption><tr><td> </td></tr></table>\
             <table><caption>c</caption><tr><td>1</td></tr></table>\
             <ul><li><table><caption>d</caption></table>\
             <table><tr><td>2</td></tr></table></li></ul>",
        );
        let captions = |blocks: &[Block]| -> Vec<(String, bool)> {
            blocks
                .iter()
                .filter_map(|b| match &b.kind {
                    BlockKind::Caption(t) => Some((t.string.clone(), false)),
                    BlockKind::CaptionOver(t) => Some((t.string.clone(), true)),
                    _ => None,
                })
                .collect()
        };
        let b = &x.tree.blocks;
        let of = |text: &str, own: bool| (text.to_string(), own);
        assert_eq!(captions(b), [of("a", false), of("b", false), of("c", true)]);
        let BlockKind::List { items, .. } = &b[4].kind else {
            panic!("{:?}", b[4].kind)
        };
        assert_eq!(captions(&items[0].blocks), [of("d", false)]);
    }

    /// Which of the captions in `body` are of what comes after them.
    fn captions_over(body: &str) -> Vec<(String, bool)> {
        let x = read(body);
        let blocks = x.tree.blocks.iter();
        blocks
            .filter_map(|b| match &b.kind {
                BlockKind::Caption(t) => Some((t.string.clone(), false)),
                BlockKind::CaptionOver(t) => Some((t.string.clone(), true)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_caption_that_opens_a_figure_is_of_the_image_right_after_it() {
        let img = "<img src=\"i.png\"/>";
        let cap = |t: &str| format!("<figcaption>{t}</figcaption>");
        let (a, b) = (cap("a"), cap("b"));
        for (figure, expected) in [
            (format!("{a}{img}"), vec![("a", true)]),
            (format!("{a}<div><p>{img}</p></div>"), vec![("a", true)]),
            (
                format!("{a}<svg><image href=\"i.png\"/></svg>"),
                vec![("a", true)],
            ),
            (
                format!("<p class=\"caption\">a</p>{img}"),
                vec![("a", true)],
            ),
            // All of it, and before the first of several images.
            (
                format!("<figcaption><p>a</p><p>b</p></figcaption>{img}<p>{img}</p>"),
                vec![("a", true), ("b", true)],
            ),
            // Under its image, or between two.
            (format!("{img}{a}"), vec![("a", false)]),
            (format!("{img}<p>{img}</p>{a}"), vec![("a", false)]),
            (
                format!("{img}{a}{img}{b}"),
                vec![("a", false), ("b", false)],
            ),
            // A figure in a figure has a caption of its own.
            (
                format!("{a}<figure>{img}{b}</figure>"),
                vec![("a", true), ("b", false)],
            ),
            // No image, one in the caption only, or a table.
            (a.clone(), vec![("a", false)]),
            (format!("{a}<p>text</p>"), vec![("a", false)]),
            (
                format!("<figcaption>a{img}</figcaption>"),
                vec![("a\u{fffc}", false)],
            ),
            (
                format!("{a}<table><tr><td>{img}</td></tr></table>"),
                vec![("a", false)],
            ),
        ] {
            let found = captions_over(&format!("<figure>{figure}</figure>{img}"));
            let found: Vec<_> = found.iter().map(|(t, own)| (t.as_str(), *own)).collect();
            assert_eq!(found, expected, "{figure}");
        }
        // A class that names a caption, on the figure itself.
        let found = captions_over(&format!("<figure class=\"captioned\">{a}{img}</figure>"));
        assert_eq!(
            found,
            [("a".to_string(), true), ("\u{fffc}".to_string(), false)]
        );
        // Outside a figure nothing says so.
        let found = captions_over(&format!("<div>{a}{img}</div>"));
        assert_eq!(found, [("a".to_string(), false)]);
    }

    /// The kinds of `blocks`, by name, nested ones in brackets.
    fn kinds(blocks: &[Block]) -> Vec<String> {
        blocks
            .iter()
            .map(|b| match &b.kind {
                BlockKind::Paragraph(t) => t.string.clone(),
                BlockKind::Quote(inner) => format!("quote{:?}", kinds(inner)),
                BlockKind::List { lead, items, .. } => {
                    let items: Vec<_> = items.iter().map(|i| kinds(&i.blocks)).collect();
                    match lead.is_empty() {
                        true => format!("list{items:?}"),
                        false => format!("list{:?} then {items:?}", kinds(lead)),
                    }
                }
                BlockKind::Table { .. } => "table".to_string(),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn quotes_lists_and_tables_with_nothing_drawn_are_left_out() {
        let x = read(
            "<p>a</p>\
             <blockquote> </blockquote>\
             <ul>\n</ul><ol><li></li><li> </li></ol>\
             <table></table><table><tr><td> </td><td></td></tr></table>\
             <blockquote><ul><li><blockquote></blockquote></li></ul></blockquote>\
             <ul><li>b</li><li></li><blockquote></blockquote></ul>\
             <blockquote><p>c</p><ul></ul></blockquote>\
             <table><tr><td></td><td>d</td></tr></table>",
        );
        assert_eq!(
            kinds(&x.tree.blocks),
            ["a", r#"list[["b"], []]"#, r#"quote["c"]"#, "table",]
        );
    }

    #[test]
    fn a_table_of_only_blank_cells_is_left_out() {
        // As Word-converted books fill their empty cells.
        let x = read(
            "<p>a</p>\
             <table><tr><td>&#160;</td><td><br/></td></tr>\
             <tr><td> <br/>&#160;\n</td><td><p>&#160;</p></td></tr></table>\
             <p>b</p>",
        );
        assert_eq!(kinds(&x.tree.blocks), ["a", "b"]);
    }

    #[test]
    fn a_table_or_list_holding_only_an_image_is_kept() {
        // The image is an object character, not nothing.
        let x = read(
            "<table><tr><td><img src=\"i.png\"/></td></tr></table>\
             <ul><li><img src=\"i.png\"/></li></ul>",
        );
        assert_eq!(kinds(&x.tree.blocks), ["table", "list[[\"\u{fffc}\"]]"]);
    }

    #[test]
    fn an_id_on_a_block_left_out_is_still_a_place() {
        let x = read(
            "<p>a</p><blockquote id=\"q\"></blockquote><ul id=\"u\"><li id=\"i\"></li></ul>\
             <table id=\"t\"><tr id=\"r\"><td id=\"c\"></td></tr></table><p>b</p>",
        );
        assert_eq!(x.tree.blocks.len(), 2);
        let ids: Vec<_> = x.ids.iter().map(|(i, p)| (i.as_str(), *p)).collect();
        assert_eq!(
            ids,
            [("q", 1), ("u", 1), ("i", 1), ("t", 1), ("r", 1), ("c", 1)]
        );
    }

    #[test]
    fn content_before_a_lists_first_item_is_its_lead() {
        let x = read("<ul>\n<p>first</p><li>a</li></ul>");
        let b = &x.tree.blocks;
        assert_eq!(kinds(b), [r#"list["first"] then [["a"]]"#]);
        // From the lead's start.
        assert_eq!(b[0].span, 1..7);
        let BlockKind::List { lead, items, .. } = &b[0].kind else {
            unreachable!()
        };
        assert_eq!(lead[0].span, 1..6);
        assert_eq!(items[0].span, 6..7);
    }

    #[test]
    fn a_list_before_a_lists_first_item_is_its_lead() {
        let x = read("<ul><ul><li>a</li></ul><li>b</li></ul>");
        assert_eq!(
            kinds(&x.tree.blocks),
            [r#"list["list[[\"a\"]]"] then [["b"]]"#]
        );
        let x = read("<ul><ul><li>a</li></ul></ul>");
        assert_eq!(kinds(&x.tree.blocks), [r#"list["list[[\"a\"]]"] then []"#]);
    }

    #[test]
    fn a_lists_lead_takes_no_number() {
        let x = read("<ol start=\"5\">\n<p>Note</p> and <i>more</i>\n<li>a</li>\n<p>b</p></ol>");
        let b = &x.tree.blocks;
        assert_eq!(kinds(b), [r#"list["Note", "and more"] then [["a", "b"]]"#]);
        let BlockKind::List { start, .. } = &b[0].kind else {
            unreachable!()
        };
        assert_eq!(*start, Some(5));
    }

    #[test]
    fn a_list_of_only_loose_content_has_no_items() {
        let x = read("<ol><p>x</p></ol>");
        assert_eq!(kinds(&x.tree.blocks), [r#"list["x"] then []"#]);
        // Items that draw nothing have no marker, as in a list of only those.
        let x = read("<ol><p>x</p><li></li></ol><ol><blockquote></blockquote></ol>");
        assert_eq!(kinds(&x.tree.blocks), [r#"list["x"] then []"#]);
    }

    #[test]
    fn whitespace_between_items_is_no_item() {
        let x = read("<ul>\n  <li>a</li>\n  <li>b</li>\n</ul>");
        let BlockKind::List { items, .. } = &x.tree.blocks[0].kind else {
            unreachable!()
        };
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].span, 3..4);
        assert_eq!(items[1].span, 7..8);
    }
}
