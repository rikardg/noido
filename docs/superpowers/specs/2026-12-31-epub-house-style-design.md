# EPUB: the house style, and what it reads of a book's CSS (E2)

Date: 2026-12-31

Status: approved 2026-12-31. "My call" marks details that Claude settled
and the user saw in the spec. Issues: #215, and #489 (indent block
quotes).

## Intent

noido reads no CSS from an EPUB. What a book says only through its CSS is
lost: often its italics, its centred lines and its hanging indents. Read
the CSS for what it means, and keep the house style for how it looks.

A survey of 282 text books, picked at random from the user's library, up
to 12 chapters from each:

| Set only through CSS | Books |
|---|---|
| Italics inside text, 5 or more | 33% |
| Nearly all of the inline italics | 16% |
| Bold inside text, 5 or more | 36% |
| Centred paragraphs, any | 56% |
| Hanging indents, 5 or more | 39% |
| Forced page breaks; hidden text | 6% each |
| Small caps | 1% |

About half of the books use descendant selectors. The library has many
technical bundles, so the numbers lean that way.

## Goals

- Emphasis and layout that carry meaning survive, whether the book uses
  tags or classes.
- Every book still looks like noido: the reader's preset decides font,
  text size, line height, margins and justification.
- Block quotes are indented, in EPUB and markdown (#489).
- Saved highlights, notes and places stay on their text.

## Non-goals

- Font families, embedded fonts, body text size, line height,
  justification, colours, backgrounds, borders, page margins, floats and
  drop caps.
- Relative text size, so that a short, large paragraph looks like a
  heading. This is the second step, with a design of its own.
- A setting that turns the book's CSS off. Add one if a real book looks
  wrong.
- CSS in `@media` and `@import`, and content made by `::before` and
  `::after`.
- Block layout from CSS on headings, captions and table cells: they keep
  the house style. That includes a weight or slant set on the whole
  heading or cell. Inline elements in them are read, and page breaks count
  on headings. (My call.)

## Anti-goals

- A book with bad CSS must never open worse than it does today: what
  can't be read is skipped.
- A book that sets every paragraph its own way must not take over the
  page. See "Compared with the book's usual paragraph".

## Approaches

1. **Tags only, as now.** Simple, but the emphasis above stays lost.
2. **House style plus meaning (picked).** Pages stay consistent, and the
   reader's settings always win. Some designed books look plainer than
   intended.
3. **All of the book's CSS, with settings that override it.** This is what
   the other readers do. It needs a much larger layout engine, and brings
   their usual complaints: settings that do nothing, forced justification
   that breaks centred text, unreadable colours on dark papers.

The desktop viewer in calibre is what to compare with by hand. It uses a
browser engine and changes little of a book's CSS by default, so it shows
what the publisher meant. The question to ask is whether it shows any
meaning that noido loses, not whether the pages look alike.

## The design

### What is read

| CSS | In noido |
|---|---|
| `font-style`, `font-weight` | italic and bold; `normal` cancels a tag |
| `font-variant: small-caps` | small caps, if the font has them; otherwise as written |
| `text-transform: uppercase` | capitals |
| `vertical-align: super`, `sub` on inline text | superscript, subscript |
| `text-align: center`, `right` (and `end`) | centred or right-aligned lines, not hyphenated, no first-line indent |
| `text-indent` of zero | no first-line indent |
| negative `text-indent` | a hanging indent |
| `margin-left`, `padding-left` | an indent, in house steps |
| `margin-top`, `margin-bottom` | one blank line, when clearly more than usual |
| `list-style-type: none` (and `list-style`) | a list without markers |
| `display: none` | not drawn |
| `page-break-before`, `page-break-after`, `break-before`, `break-after` | a new page |

The shorthands `font`, `margin` and `padding` are read for the same
values. Weights of 600 and up are bold. `text-align`, `text-indent`, and
the font and list properties are inherited, as in CSS. `<center>` and the
`align` attribute count as `text-align`. Where the CSS says nothing, a
`<p>` has browsers' 1 em above and below and no indent; everything else
has no margins.

**A house step** is 1.5 em. The left margins of nested elements are added
up first, and the sum becomes the nearest whole number of steps: none
under half a step, at most four, and never past half the measure. A
percentage is taken of 25 em, a pixel as 1/16 em, a point as 1/12 em and
an inch as 6 em; `cm`, `mm`, `pc`, `ex` and `ch` are read too.
(My call.)

**Block quotes** are indented one step on both sides, in EPUB and
markdown, whatever they hold: text, figures, tables, code, lists. The two
sides together take at most half the measure. A quote's own CSS side
margins are ignored, so that every quote looks the same.

A top-level heading in a quote doesn't start a page, as it does elsewhere,
unless the CSS asks for a page break there.

**Lists** keep the house inset; side margins on `ul`, `ol` and `li` are
ignored. A list without markers has no inset, or one step inside another
list. A hanging indent is ignored in an item with a marker, as its lines
are beside the marker already. Margins on an element around a list, a table or code do move it.

**Page breaks** go to the next thing drawn, since books often put them on
an empty element. A break before a container goes to the first thing drawn
in it. Breaks in table cells and hidden text are ignored.

### Compared with the book's usual paragraph

Many technical books set every paragraph without an indent and with space
between. Read literally, that would replace the house style in the whole
book. So indents and space are compared with what the book usually does
(my call, and the part most worth checking):

- The usual paragraph is the first-line indent and the space above, taken
  as a pair, that cover the most characters in the book. All text that
  noido reads as a paragraph counts, whether in a `<p>` or a `<div>`,
  outside lists and quotes.
- "No first-line indent" counts only if the usual paragraph has one.
- Space above counts only if it is at least 0.8 em more than usual. The
  space between two paragraphs is the larger of the first's bottom margin
  and the second's top margin. Headings already have their own space, so
  no blank line is added next to one.
- Left indents are measured from the left edge that covers the most
  paragraph characters in the chapter; text left of it is not moved. The
  left edge of a hanging paragraph is that of its first line. In a list or
  a quote, the margin that most paragraphs of the book have is taken off
  instead.
- Centred and right-aligned paragraphs are not moved by their margins,
  which are there to make them narrow.
- Hanging indents (but beside a marker), alignment, emphasis and page
  breaks always count.

### Hidden text

Hidden text is counted but not drawn, as text in an `svg` is today, so
saved places don't move. Ids in it keep their places. Search doesn't find
it.

Footnotes are the exception: some books hide them and expect the reader
app to show them in a popup. A note is always drawn, even inside something
hidden. Notes are known by `epub:type` (footnote, endnote, rearnote and
their plurals) or `role` (`doc-footnote`, `doc-endnote`, `doc-endnotes`).
(My call.)

### Which rules apply

- Sheets linked with `rel="stylesheet"` (not `alternate`), `<style>`, and
  `style` attributes, in CSS's order: specificity, then place, with
  `!important` above the rest.
- Selectors by tag, class, id and attribute, joined by descendant, `>` and
  `+`. A rule with any other selector is skipped.
- Remote sheets are never fetched. A missing or encrypted sheet is
  skipped.

### Where it goes

- `noido-epub` finds and reads the sheets, each once per book, and works
  out the usual paragraph once all chapters are read.
- `noido-blocks::xhtml` matches the rules while it walks a chapter. Inline
  results become the `Style`s there are, plus `SmallCaps`. Block results
  go in a new `look` on `Block`: alignment, first line, indent steps, gap
  and new page. Markdown leaves it at the default.
- `noido-typeset` sets a block by its `look`, and knows nothing about CSS.
  The inset that lists use is on the left only; quotes need one on the
  right as well.
- **Parser:** `cssparser`, Servo's tokenizer (MPL-2.0), with a small
  matcher of our own for the selectors above. (My call.) `simplecss` was
  the first choice, since it is already in `Cargo.lock`, but it drops the
  rest of a declaration block at a `/`, as in `font: italic 1em/1.2
  serif`, and gets slow on large sheets. Servo's `selectors` crate does
  far more than is needed here.

### Limits

- At most 1 MB of CSS is read for a book, `<style>` included; past that,
  further sheets are skipped.
- Selectors in a group share their declarations instead of copying them.
- Rules without a property from the table are dropped after parsing. The
  rest are looked up by the last tag or class in the selector, so that an
  element is only tried against rules that may match it.
- The work of matching is counted and limited for each book, so that one
  made to be slow opens in about half a second. Past the limit, the rest
  of the book is read without its sheets.

### Layout key

Pages break differently, so the layout key in `house.rs` changes, for
Pocketbook too. Highlights, notes and places are kept by location in the
text, and find their new pages.

## Testing

- `noido-blocks`: each row of the table, by tag, class and `style`;
  inheritance; order of rules; each kind of selector; `normal` cancelling
  a tag. The character count and ids are the same with and without CSS,
  hidden text included.
- `noido-epub`: a sheet shared by chapters is read once; missing,
  encrypted, remote and oversized sheets; broken CSS; the usual paragraph
  for an indented book and for a spaced one.
- Also there: a margin on every paragraph gives no indent, though one
  paragraph has none; a break on an empty element; a hidden note is drawn.
- `noido-typeset`: centred and right-aligned lines; hanging and stepped
  indents; the cap at half the measure; one blank line for a gap, none at
  the top of a page; no blank page when a break falls at the start of a
  chapter; quotes in EPUB and markdown.
- A new fixture, `styled.epub`, from `make_fixtures.py`.
- By hand, beside calibre's viewer: a novel whose italics are all classes, a book
  with a long index, a technical book with spaced paragraphs, and a book
  with epigraphs and letters.

## Left to the builder

- The names and types of `look` and of the matcher.
- How small caps are asked for in the shaper, and which bundled fonts have
  them.
- The order of the commits. Emphasis alone is useful and could come first.
