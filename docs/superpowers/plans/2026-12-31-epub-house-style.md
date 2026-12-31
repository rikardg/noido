# The house style for EPUB, with the CSS that carries meaning: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:executing-plans to implement this plan task by task.

**Goal:** keep the emphasis and layout that an EPUB only has in its CSS,
in noido's own look.

**Architecture:** `noido-blocks` gets a small CSS reader (`css.rs`), which
the XHTML reader asks about each element. Inline answers become `Style`s.
Block answers become a `Look` on each `Block`, settled against the book's
usual paragraph once `noido-epub` has read all chapters. `noido-typeset`
sets blocks by their `Look` and knows no CSS.

**Tech stack:** Rust; `cssparser` 0.38 (new, in `noido-blocks` only);
roxmltree; parley.

**Spec:** `docs/superpowers/specs/2026-12-31-epub-house-style-design.md`

## Global constraints

- The part's character count, ids and segments' sources are the same with
  and without CSS. Every task that touches the XHTML reader tests this.
- The reader's preset decides font, size, line height, margins and
  justification.
- A house step is 1.5 em: none under half a step, at most 4, never past
  half the measure (both sides of quotes together).
- Lengths in em: `%` of 25 em, px/16, pt/12, rem as em; other units are
  ignored.
- At most 1 MB (1 048 576 bytes) of CSS per book, `<style>` included.
- No network. No panic on any CSS. Nesting stays within `MAX_DEPTH`.
- No tests by wall clock: count steps in a `#[cfg(test)]` thread-local.
- Each task that moves text adds a word to the end of `LAYOUT_KEY`.
- Before each commit: `just check`.

## Review focus

- A stylesheet that is not UTF-8, or starts with a BOM or `@charset`: its
  rules still apply (lossy decoding). Task 3.
- `<i class="x">` where `.x` is `normal`, with an `<em>` inside: only the
  `<em>` is italic. Task 3.
- A whole chapter is hidden: it opens as an empty page, and links into it
  still work. Task 3.
- A centred paragraph with `<br/>`s, or with an image between lines: each
  line is centred, and the image stays where it is today. Task 6.
- A book whose paragraphs all hang (a dictionary): they hang, without
  steps on every one. Task 5.

### Task 1: indent block quotes (#489)

**Files:** modify `crates/noido-typeset/src/{paragraphs,lines,book,house}.rs`.

**Produces:** `Para.inset_right: f32`, points from the right of the
measure; `House::step() -> f32` (1.5 × `body`).

- [ ] Failing tests in `paragraphs.rs`: a markdown quote's paragraphs have
  `inset` and `inset_right` of one step; a quote in a quote has two; a
  list in a quote adds its marker inset to the left only; what follows the
  quote has neither. Twenty nested quotes: `inset + inset_right` is at most
  half the measure.
- [ ] Failing tests in `lines.rs` and `book.rs`: no glyph of a quote is
  outside its insets (but for hanging punctuation); a figure, a table and
  code in a quote fit between them.
- [ ] Implement. `Out` keeps `inset_right` beside `inset`; wherever a width
  is `measure - inset`, take off `inset_right` too (`figures`, `numbered`,
  `set_inset`, table layout and captions in `book.rs`).
- [ ] Add `quotes` to `LAYOUT_KEY`. Run `just check`. Commit:
  `typeset: indent block quotes`, with `Fixes #489`.

### Task 2: read stylesheets and match rules

**Files:** create `crates/noido-blocks/src/css.rs`; modify its
`Cargo.toml`, the workspace `Cargo.toml`, `lib.rs`.

**Produces:**

```rust
pub struct Sheet;                       // parsed; only rules we can use
impl Sheet { pub fn parse(css: &str) -> Sheet }

/// What a chapter's rules say of an element; None: nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Declared {
    pub italic: Option<bool>,
    pub bold: Option<bool>,
    pub small_caps: Option<bool>,
    pub uppercase: Option<bool>,
    pub script: Option<Script>,         // Super, Sub, Baseline
    pub align: Option<Side>,            // Start, Center, Right
    pub indent: Option<f32>,            // em
    pub margin: [Option<f32>; 3],       // em: above, below, left
    pub padding_left: Option<f32>,      // em
    pub markers: Option<bool>,
    pub hidden: Option<bool>,
    pub break_before: Option<bool>,
    pub break_after: Option<bool>,
}
pub struct Rules;
impl Rules {
    pub fn new(sheets: Vec<Arc<Sheet>>) -> Rules;
    pub fn of(&self, node: Node) -> Declared;   // `style` attribute included
}
pub enum Script { Super, Sub, Baseline }
#[derive(Default)] pub enum Side { #[default] Start, Center, Right }
```

`css` is a public module, so that nothing in it is unused before Task 3.

- [ ] Failing tests for values, one per row of the spec's table, and:
  `font: italic bold 1em/1.2 serif` gives italic and bold; `font: 1em
  serif` gives both as `false`; `margin: 1em 2em` and the forms with 1, 3
  and 4 values; `10%` is 2.5, `16px` is 1, `12pt` is 1, `5vw` nothing;
  weights 500 and 600; `inherit` says nothing; names and values in
  capitals.
- [ ] Failing tests for the cascade: class beats tag, id beats class, later
  beats earlier, `!important` beats `style`, `style` beats an id.
- [ ] Failing tests for selectors: `p.a.b`, `*`, `[class~="x"]`,
  `[type="y"]`, `div p`, `div > p`, `h1 + p`; `a, p::before, b {}` still
  applies to `a` and `b`; `:hover`, `~` and `::first-letter` match
  nothing; `@media` and `@import` are skipped and the rule after them
  applies.
- [ ] Failing tests for bad input: an unclosed block, a stray `}`, a bad
  declaration between two good ones (both apply), 100 000 `{`, an empty
  sheet.
- [ ] A failing test that counts selector tries: 2 000 class rules and
  2 000 elements of one class take at most 10 tries per element.
- [ ] Implement with `cssparser`'s rule and declaration parsers. A group's
  selectors share an `Arc` of declarations. Index rules by the last
  compound's id, else class, else tag, else a list tried for all.
- [ ] Run `just check`. Commit: `blocks: read the CSS rules that carry
  meaning`.

### Task 3: emphasis and hidden text from CSS

**Files:** modify `crates/noido-blocks/src/{xhtml,text}.rs`,
`crates/noido-epub/src/lib.rs`, `crates/noido-typeset/src/house.rs`; tests
beside them and in `crates/noido-epub/tests/open.rs`.

**Consumes:** `Sheet`, `Rules`, `Declared`.

**Produces:**

```rust
pub trait Sheets {
    /// The sheet a chapter links to, by its href as written.
    fn linked(&mut self, href: &str) -> Option<Arc<Sheet>>;
    /// The text of a `<style>`; None when the book's CSS is used up.
    fn embedded(&mut self, css: &str) -> Option<Arc<Sheet>>;
}
pub fn parse_styled(bytes: &[u8], sheets: &mut dyn Sheets) -> Result<Xhtml, ()>;
```

`parse(bytes)` stays, and reads `<style>` and `style` but no links.

- [ ] Failing tests in `xhtml.rs`: a `<span>` made italic, bold,
  superscript or subscript by class; a `<p>` made italic by class has
  `Emphasis` over its whole text; `normal` on a `<span>` in an `<i>` leaves
  a hole in the `Emphasis`; the second line of the review focus; a
  heading's own weight and slant and a cell's change nothing, a `<span>`'s
  in them do.
- [ ] Failing tests for capitals: `straße` draws `STRASSE`, and every drawn
  character's source is inside the word.
- [ ] Failing tests for hidden text: not in any block; `chars` and `ids` as
  without CSS; `has_text` is false when all is hidden; an `epub:type` or
  `role` note (all names in the spec) in a hidden `<div>` is drawn.
- [ ] Failing tests in `open.rs`: a linked sheet applies, by a relative and
  a percent-encoded href; `rel="alternate stylesheet"` doesn't; a remote,
  missing or encrypted sheet is skipped; two chapters with one sheet read
  it once (test counter); a sheet past the 1 MB is skipped and the book
  opens; the first line of the review focus.
- [ ] Implement. The reader keeps the inherited italic, bold, small caps
  and capitals as it descends. Where a style ends inside an outer one of
  the same kind, split the outer `Styled` around it.
- [ ] Add `css-emphasis` to `LAYOUT_KEY`. Run `just check`. Commit:
  `epub: show italics and bold that are set in the book's CSS`.

### Task 4: small caps

**Files:** modify `crates/noido-blocks/src/{text,xhtml}.rs`,
`crates/noido-typeset/src/lines.rs`.

**Produces:** `Style::SmallCaps`.

- [ ] Failing test in `xhtml.rs`: a class with `font-variant: small-caps`
  gives `SmallCaps`; `normal` inside it cancels it.
- [ ] Failing test in `lines.rs`: in a bundled font with `smcp`, "Abc" set
  in small caps has other glyphs for "bc" and the same for "A"; in one
  without, all glyphs are the same as without the style.
- [ ] Implement with parley's font features (`"smcp"`). `changes_font`
  counts it.
- [ ] Run `just check`. Commit: `epub: set small caps where the font has
  them`.

### Task 5: what blocks look like, against the usual paragraph

**Files:** create `crates/noido-blocks/src/look.rs`; modify `tree.rs`,
`xhtml.rs`, `markdown.rs`, `lib.rs`, `crates/noido-epub/src/lib.rs`.

**Produces:**

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub align: Side,        // Start (default), Center, Right
    pub first: First,       // House (default), Flush, Hanging
    pub steps: u8,          // 0..=4
    pub gap: bool,          // a blank line above
    pub new_page: bool,
    pub measured: Option<Measured>, // until `settle`
}
pub struct Measured { pub indent: f32, pub above: f32, pub below: f32, pub left: f32 } // em
pub fn settle(parts: &mut [&mut Tree]);
```

`Block.look: Look`; `BlockKind::List` gets `markers: bool`. `parse` settles
its one part itself; `parse_styled` leaves that to `noido-epub`.

- [ ] Failing tests for the reader: alignment from a class, inherited from
  a `<div>`, `<center>` and `align="right"`; left margins of nested
  `<div>`s add up; those of `ul`, `ol`, `li` and `blockquote` don't; an
  unstyled `<p>` measures 1 em above and below, a `<div>` 0; headings,
  captions and cells keep the default `Look` but for `new_page`.
- [ ] Failing tests for page breaks: on an empty `<p>` or `<div>` it goes to
  the next drawn block, also one inside a list or a quote; before a
  container, to its first drawn block; after, to what follows it; in a
  cell or hidden text, nowhere.
- [ ] Failing tests for `settle`:
  - usual indent 1.5 em: a paragraph with 0 is `Flush`, the others `House`;
  - all with 0 and 1 em above: all `House`, no `gap`;
  - one with 2 em above where 0 is usual has `gap`; one with 0.7 doesn't;
    none beside a heading; the larger of two touching margins counts;
  - all at `margin-left: 5%` but one at 0: no steps;
  - one 2 em further in than usual: 1 step; 0.7 em: none; 20 em: 4;
  - −1.5 em is `Hanging`; the fifth line of the review focus;
  - usual is decided by characters, over all parts, `<div>` text included,
    lists and quotes not; an empty book.
- [ ] Implement. Round indents and margins to 0.1 em before counting the
  usual pair, and the usual left edge per part.
- [ ] Run `just check`. Commit: `blocks: read alignment, indents and page
  breaks from CSS`.

### Task 6: set blocks by their look

**Files:** modify `crates/noido-typeset/src/{paragraphs,lines,book,house}.rs`.

**Consumes:** `Look`, `Side`, `First`, `inset_right`, `House::step()`.

**Produces:** `Para.look: Look`, taken from its block.

- [ ] Failing tests in `lines.rs`: a centred line's space left and right are
  equal within 0.1 pt, also inside insets; a right-aligned line ends at the
  measure; neither is hyphenated, stretched or indented; the fourth line of
  the review focus; the first line of `Hanging` starts one step left of the
  others, and all stay in the measure.
- [ ] Failing tests in `paragraphs.rs`: `Flush` has no indent; `steps` add
  to the inset, also for a list, a table and code, up to half the measure;
  a list without markers has none and no inset, inside another list one
  step.
- [ ] Failing tests in `book.rs`: `gap` puts one leading before a
  paragraph, and nothing at the top of a page; `new_page` starts a page,
  also for a figure or a table; at a chapter's start it leaves no blank
  page.
- [ ] Implement. `Hanging` is an inset of one more step with the first line
  a step back. Centre and right set ragged lines, then shift each by what
  is left over. `gap` is `Flow::before`.
- [ ] Add `css-blocks` to `LAYOUT_KEY`. Run `just check`. Commit:
  `typeset: centre, indent and break pages as the book's CSS says`, with
  `Fixes #215`.

### Task 7: a styled book, and real ones

**Files:** modify `fixtures/make_fixtures.py`, `README.md` if it lists what
EPUB support covers; create `fixtures/styled.epub`; test in
`crates/noido-typeset/tests/epub.rs`.

- [ ] Add `epub_styled()`: a linked sheet; a chapter with an indented norm,
  class italics, a centred line, a hanging entry, a gap, a hidden
  paragraph, a hidden footnote, a quote and a page break. Regenerating
  leaves the other fixtures unchanged.
- [ ] Test it as a whole: what is drawn, on which page, and that a location
  in it is the same as in the same book without its sheet.
- [ ] By scratch program, not committed: open the EPUBs in `../testfiles/`
  and a sample of the user's library with `main` and with this branch.
  Every book that opened still opens; every part has the same `chars` and
  `ids`. Note time and memory for the largest.
- [ ] Commit: `epub: test a book styled by its CSS`.
- [ ] Review by a fresh subagent, as CLAUDE.md has it. Then `just build`,
  and tell the user what to compare with calibre's viewer: a novel whose italics
  are all classes, a long index, a technical book with spaced paragraphs,
  a book with epigraphs and letters.
