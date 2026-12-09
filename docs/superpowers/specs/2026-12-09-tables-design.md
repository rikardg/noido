# Tables, set as a book sets them (T1, T2)

Date: 2026-12-09

Status: design, agreed in conversation. Builds on the typesetter (Y3,
`2026-11-17-typesetter-design.md`), the block tree (Y2) and figure
captions (E5, `2026-11-29-figure-captions-design.md`).

## Intent

Tables in markdown and EPUB should look like the tables in a carefully
set book, not like a spreadsheet: light horizontal rules, columns sized
to their content, numbers lined up, a table that is too wide turned on
its side rather than cut or crammed. Even the simplest pipe table should
look typographically right.

Today a table is set as one unindented paragraph per cell, one after
another down the page (`paragraphs.rs`, `BlockKind::Table`). It reads,
but nothing about it is a table.

## What good tables do elsewhere

The look below follows the consensus of LaTeX's booktabs (Fear),
Bringhurst, Tufte and Butterick; the column sizing follows CSS's
automatic table layout and Typst's auto columns.

- **Rules:** horizontal only, few, of two weights: heavier above and
  below the table, lighter under the header; never vertical or double
  rules; space above and below each rule so no text touches one.
- **Columns:** sized from their content. CSS: each column has a minimum
  (its longest word) and a maximum (its content unwrapped); if the
  maxima fit, use them; else give each its minimum plus a share of the
  rest by how much it wants. Typst: columns that fit their fair share
  keep their width, the rest split what's left. LaTeX's plain `tabular`
  never wraps and runs off the page, which is what to avoid.
- **Cell text:** ragged right; justified narrow cells look bad
  (LaTeX's `p{}` columns are routinely made `\raggedright`).
- **Numbers:** tabular lining figures, right-aligned or on the decimal
  point (`siunitx`'s `S` column); the head of a number column aligned
  as its column.
- **Long tables:** break between rows, repeat the header (`longtable`,
  Typst's repeating `table.header`).
- **Too wide:** smaller type, then turned sideways on a page of its own
  (`sidewaystable`), floated to the next page.
- **Captions:** a table's caption above it.

The bundled fonts suit this: Libron's and Libertinus's default figures
are already tabular and lining, and both have `tnum`, `lnum`.

## Goals

Stage 1 (T1), the plain grid, set well:

- **The look** (chosen by the user from mockups):
  - Rules booktabs-style: top and bottom rule 0.08 em of the table's
    size, the rule under the header 0.05 em; no vertical rules.
  - The header row in *italic*, the same face and size as the cells;
    inline styles in it (bold, code, links) are kept.
  - At 11 pt, cell lines on 14 pt leading, 2.5 pt above and below each
    row (rows 19 pt apart), 12 pt between columns (6 pt each side); no
    space outside the first and last column. The mockup's spacing at
    the rules: 5 pt between the top rule and the header's first line
    box, 4.3 pt between the header's last line box and the mid rule,
    5.5 pt between the mid rule and the first body row's line box, 5 pt
    between the last body row's line box and the bottom rule. All of it
    scales with the table's size.
  - A table narrower than the measure is **centred** in it; a table
    whose columns want more than the measure fills it exactly.
- **Columns sized from their content**, automatic, as above: minimum
  and maximum width per column, the maxima if they fit, else minima
  plus a share of the rest in proportion to (max − min).
- **Cell text** set with the existing line breaker, ragged right,
  hyphenated in the document's language. Rows align their cells' first
  baselines (top-aligned).
- **Alignment:**
  - Markdown's per-column alignment wins where it is given.
  - Otherwise a column whose body cells are all numbers (empty cells
    and dashes allowed) is aligned on the decimal point, the group of
    points placed so the column's widest number is flush right; every
    other column is left-aligned.
  - A header cell is aligned as its column (right for a number
    column, centred for a centred one).
- **Wide tables, in this order:**
  1. Wrap: columns go narrower down to their minimum, but a wrapped
     text column is not made narrower than a readable width (see What's
     left to the builder).
  2. Smaller type, in steps: 11 pt (the body), 10, 9, 8 pt. Padding,
     gaps, rules and leading scale with it.
  3. Sideways on a page of its own (below).
- **One table size per book.** If any table in a book (a markdown file,
  or a whole EPUB) needs a smaller size to fit upright, every table in
  it is set at that size. A table that still doesn't fit drops further
  on its own, then goes sideways. The book's size never goes below 9 pt
  on account of one table: a table that needs 8 pt to fit is an
  outlier and is set at 8 pt alone (our call, see Calls made).
  Precisely: the book's size is the smallest size needed by the tables
  that fit upright at 9 pt or larger (11 pt if there are none). A table
  that goes sideways doesn't count; it is set at the book's size if it
  fits the turned frame, else at the largest step that does (our call).
  The first pass returns, per table, the largest upright size that
  fits (if any) and the largest sideways size that fits (if any).
- **Sideways tables:**
  - The table is laid out on the page turned a quarter turn: its width
    is the text block's height (31 × 14 pt = 434 pt), its height the
    measure (270 pt). It is drawn turned counter-clockwise, so the
    table's top is at the page's left edge (Chicago's convention, the
    same on left and right pages).
  - The page is an ordinary portrait page; only its content is turned.
    It carries only the table (and its caption), and its folio in the
    usual place, upright.
  - It does **not float** (yet): it starts a page of its own where it
    sits in the text, and the text before it ends its page there,
    leaving the rest of that page empty. The text after it starts on
    the page after the table's last page. (Decided by the user after
    the builder check: floating puts pages out of source order, which
    the locations map can't hold today; see Non-goals.)
  - A sideways table with more rows than fit continues on further
    sideways pages, its header repeated.
  - A reader who wants it upright can already turn that page by hand
    (page rotation); a zoomed, upright view is later work (Non-goals).
- **Across pages (upright tables):** break only between rows; repeat
  the header at the top of each continuation page; never leave a single
  body row alone at the foot or head of a page (as for paragraph
  lines). A row is not split, except one taller than a whole page,
  which is split between its lines.
- **Captions:**
  - Taken from EPUB's `<caption>` (which also fixes #267's table
    part) or from a caption-class paragraph directly before or after
    the table, as E5 recognises one for a figure. Markdown has none.
  - Drawn where it is in the source, so reading order and drawn order
    agree: `<caption>` and a caption before the table are above it
    (the usual case); a caption paragraph after the table stays below
    it, as E5 does for figures (our call, from the builder check).
  - Its text as written: books number their own tables, so noido adds
    no number.
  - As wide as the table, starting at its left edge, ragged right; a
    caption never shorter than half the measure (centred over a narrow
    table; our call). Kept with the table across page breaks (with at
    least the header and two rows). On a sideways page, it is turned
    with its table.
  - Its type style otherwise as E5's captions: the house style (E2)
    will style captions later.
- **After a table** the text returns to the 14 pt line grid: the space
  around a table is made up so its total is a whole number of leadings,
  half above and half below (at least half a leading each).
- **Reading:** search, selection, copying, highlights and the
  locations map work in every cell, sideways ones included, in reading
  order row by row, left to right, with the existing guarantee: every
  drawn glyph maps to its source, exactly. A repeated header is drawn
  with no source (as a folio is), so a search finds the header once and
  the locations map counts it once.
- `LAYOUT_KEY` changes (pages move).

Stage 2 (T2), the richer EPUB table:

- The block model gains merged cells (`colspan`, `rowspan`), several
  header rows (`thead`, and leading rows of `th`), and a footer
  (`tfoot`, set as body rows after a light rule); row-header `th` cells
  in the body are set in italic like the header.
- Column sizing with spanning cells: a spanning cell's minimum and
  maximum are spread over the columns it covers, in proportion to their
  own (CSS's way).
- A header cell spanning several columns gets a short light rule under
  it, trimmed at both ends by half a column gap (booktabs' `\cmidrule`).
- A cell's paragraphs and line breaks (`<p>`, `<br>`) kept as lines in
  the cell; lists in cells set as lines with their markers.

## Non-goals

- **A zoomed upright view of a sideways table**, on a floating page
  turned the right way. Later work; a backlog issue
  (`enhancement`).
- **Wider paper** (settings, E3). The design must work with any
  measure: nothing assumes 270 pt; centring only shows on wider paper.
- **Floats.** A sideways table will float, the text filling the page
  before it, together with figures in E6. Both need the locations map
  (`LocationMap::from_placed`, whose lookups binary-search on pages in
  source order) and search across pages to accept pages out of source
  order; that change is made once, there.
- Captions styled (E2), table numbering, lists of tables.
- Images inside cells beyond what inline images do today (a stand-in).
- Raw mode (M2) drawing of tables.
- Zebra stripes, coloured cells, CSS from the EPUB.

## Anti-goals

- A table that runs off the page or is cut.
- Glyphs that can't be found again: a search hit or highlight in a
  table landing on the wrong characters, or a repeated header making
  every search hit twice.
- Justified narrow cells, vertical rules, boxes.
- A book whose tables change size from one to the next for no reason.

## Constraints

- The typesetter sets the whole book at open (Y3, approach A); per-book
  table size means sizing every table before setting any (two passes
  over the tables, not over the book's text).
- Pagination (`pages.rs`) is pure and works on flows of line heights
  with `split`, `keep`, `new_page`. Rows, repeated headers and sideways pages
  extend it; its existing rules and tests stay.
- Rendering, glyphs and the locations map come from `SetLine`s placed on
  pages; a figure is already set as a line holding one image glyph.
- Turned glyphs: `Glyph.quad` can be any quadrilateral, and
  `noido-text` already reads turned lines as lines (its upright frame);
  this has to be confirmed for whole pages of turned text, with tests.
- No new dependency for layout.
- Tests: tiny generated fixtures only (`fixtures/`, `make_fixtures.py`);
  a markdown and an EPUB with tables are added. TDD throughout.

## Approaches

Considered, and the one picked (by the user, 2026-12-09):

- **A. Our own table layout in `noido-typeset`. Picked.** Cells set as
  small ragged paragraphs with the existing shaper; column widths by a
  CSS/Typst-like algorithm of our own; rows become units of the page
  flow; a sideways table laid out in a turned frame and placed on a
  portrait page as turned glyphs. Costs a few hundred lines of width
  logic, but it is fully ours to tune ("shrink before columns get too
  narrow", one size per book), and testable as the line and page
  breaking are.
- **B. A layout library (taffy, CSS grid) for column sizing.** Less
  code for spans, but grid sizing differs from table sizing and would
  have to be bent to match; a new dependency inside layout; our tuning
  rules are hard to express to it.
- **C. Typst as a library.** Ruled out for the typesetter in Y1.

Also decided in conversation (by the user): booktabs rules; italic
header; rows 19 pt apart at 11 pt; centred; wrap → smaller → sideways;
one size per book; sideways tables on their own page, not floated
until E6; captions above; both
markdown and EPUB; stage 1 then stage 2 in one design.

## Calls made (ours, for the user to check)

- Size steps 11, 10, 9, 8 pt; 8 pt the floor; the book size not lowered
  below 9 pt by one table.
- Decimal alignment chosen automatically for all-number columns when
  markdown gives no alignment.
- A row's cells top-aligned on their first baselines.
- Captions at least half the measure wide.
- Repeated headers carry no source.
- Sideways turned counter-clockwise, folio upright in its usual place.
- Space around a table rounded up to the 14 pt grid.
- A table that doesn't fit even sideways at 8 pt: its narrowest
  columns may break inside words (hyphenated or not); it must not run
  off the page.

## What's left to the builder

- **The readable minimum** for a wrapped text column (a starting point:
  about 5 em at the table's size, tuned on real tables), and exactly
  how "fits" is decided at each size.
- **Number recognition:** sign, digits, group separators (space, thin
  space, comma, period), one decimal mark, a trailing `%`; how a locale's
  comma decimal is told from a grouping comma (a column's cells should
  agree).
- How a row is represented for pagination and drawing (a row as one
  `SetLine` made of its cells' glyphs, or as several lines held
  together), as long as rows don't split and the source map holds.
- How rules are drawn (decorations on lines, or ink of their own).
- How the turned page is made: set the table in its own frame, then
  turn glyph origins, quads and ink into the page (`Rotation` in
  `noido-engine` has the arithmetic).
- Where `<caption>` lands in the block model (a `Caption` block before
  the table, reusing E5's kind, is the simplest).
- Stage 2's data model in `noido-blocks` (rows of cells with spans and
  a header flag is the likely shape) and its handling in the markdown
  reader (which never produces spans).
