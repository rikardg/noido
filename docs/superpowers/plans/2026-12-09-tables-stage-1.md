# Tables, stage 1 (T1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Markdown and EPUB tables set as a book sets them: booktabs rules, italic header, columns sized from content, numbers on the decimal point, one table size per book, sideways pages for tables too wide, captions, repeated headers across pages.

**Architecture:** A table becomes one `Para` (role `Table`) whose text is its cells' texts joined, so the source map stays one `Text` per paragraph. A new `tables.rs` holds the pure arithmetic (column widths, sizes, numbers, spacing); `set_table` lays the cells out as ordinary `SetLine`s grouped into *units* (the header, each row). Pagination places units; `book.rs` expands each placed unit back into placed lines, so glyphs, runs, links and ink go through the code that exists. A sideways table is set in a turned frame and its glyphs, ink and link areas are mapped onto a portrait page.

**Tech Stack:** Rust 2024, parley (shaping), our Knuth–Plass (`kp.rs`), tiny-skia (drawing), noido-text `PageText` (reading order = glyph order; a new line wherever the baseline jumps).

**Spec:** `docs/superpowers/specs/2026-12-09-tables-design.md` (stage 1 only; stage 2 and floats are out).

## Global Constraints

- Sizes: `[11.0, 10.0, 9.0, 8.0]` pt; floor 8 pt; the book's size never below 9 pt on account of one table.
- At size `s` (k = s / 11): leading 14k; row padding 2.5k above and below; column gap 12k; top and bottom rules 0.08 s thick, mid rule 0.05 s; 5k between top rule and header line box, 4.3k between header and mid rule, 5.5k between mid rule and first body row, 5k between last body row and bottom rule.
- Header cells italic, body face and size; inline styles kept.
- Table narrower than its available width: centred. Otherwise exactly the available width.
- Available width: upright `MEASURE - inset`; sideways `LINES as f32 * LEADING` (434 pt), frame height `MEASURE` (270 pt).
- Sideways: turned counter-clockwise (table top at the page's left); folio upright; no float: a sideways table (with its tied captions) starts a page and the next flow starts the page after it.
- Readable minimum of a wrapping text column: `READABLE_EM = 5.0` ems of the table's size (tunable).
- Every drawn glyph maps to its source exactly; repeated header glyphs have no source; reading order is header cells, then each row's cells left to right, each cell top to bottom.
- After a table, `y` snaps to the 14 pt grid (counted from `TOP`), at least `LEADING / 2` below the table; `LEADING / 2` before it.
- `LAYOUT_KEY` becomes `"b-format 11/14 images lists tables"`.
- jj: `jj commit <paths> -m "<prefix>: …"`; prefixes `blocks`, `typeset`; `Plan:` for this file. Do not move `main`.
- TDD: each test written first and watched failing. `just check` clean before each commit.

## Review Focus

- Ragged rows and empty cells (a row shorter than the header, a cell with no text): padded to the column count, no panic, map agreement holds. Test in Task 4.
- A table with no header row (EPUB without `th`) and a header with no body rows: no mid rule / no repeat for the first; the second sets one unit with top, mid and bottom rules. Tests in Task 5.
- A table inside a list item or block quote: available width is `MEASURE - inset`, and it is centred within that. Test in Task 7.
- Links, footnote references and inline code in cells: the page text and the locations map agree, a link's area covers its cell text (also on a sideways page). Tests in Tasks 7 and 8.
- A row taller than a page (a cell of 40 lines): split into units at line boundaries, pagination terminates, every line placed once. Tests in Tasks 5 and 6.

---

### Task 1: blocks: joinable text and `<caption>` kept

**Files:**
- Modify: `crates/noido-blocks/src/text.rs` (add `Text::append`)
- Modify: `crates/noido-blocks/src/tree.rs:43-47` (`Table` gains `caption`)
- Modify: `crates/noido-blocks/src/xhtml.rs:458-510` (`table`, `rows`)
- Modify: `crates/noido-blocks/src/markdown.rs:303-309` (caption `None`)
- Modify: every `BlockKind::Table { .. }` pattern that names fields (`crates/noido-blocks/tests/sample.rs`, `crates/noido-typeset/tests/sample.rs`, `paragraphs.rs` — `..` patterns need no change)

**Interfaces:**
- Produces: `impl Text { pub fn append(&mut self, other: &Text) }` — `other`'s string appended; its styles' and segments' `drawn` offset by `self.string.len()` before the call; sources unchanged.
- Produces: `BlockKind::Table { caption: Option<Cell>, align, head, rows }`.

- [ ] **Step 1: Failing tests.**
  - `text.rs`: `appended_text_keeps_both_source_maps`: `a` = text "ab" from source 0..2, `b` = "cd" from source 10..12 with `Strong` on "d"; after `a.append(&b)`: `a.string == "abcd"`, `a.source_of(2) == 10`, `a.source_of(3) == 11`, the `Strong` style's `drawn == 3..4`.
  - `xhtml.rs`: `a_table_caption_is_kept_and_counted`: `<table><caption>Table 1. Rivers</caption><tr><th>A</th></tr><tr><td>1</td></tr></table>` → `caption.unwrap().text.string == "Table 1. Rivers"`, its `span` is the caption's characters, and the cells' spans come after it.
  - `markdown.rs`: extend `a_table_has_alignment_head_and_rows` with `assert!(caption.is_none())`.
- [ ] **Step 2: Run** `cargo nextest run -p noido-blocks` — FAIL (no `append`, no `caption` field).
- [ ] **Step 3: Implement.** In `rows`, a `caption` child is read with `self.inline` into a `Cell` (the first one wins; later ones counted as now) and returned alongside the rows.
- [ ] **Step 4: Run** `cargo nextest run -p noido-blocks -p noido-typeset` — PASS.
- [ ] **Step 5: Commit** `jj commit crates/noido-blocks crates/noido-typeset/tests -m "blocks: keep a table's caption, and join texts with their source maps"`. The body notes it closes the table part of #267 once Task 7 draws it (no `Fixes` yet).

### Task 2: typeset: the table arithmetic, pure

**Files:**
- Create: `crates/noido-typeset/src/tables.rs` (and `mod tables;` in `lib.rs`)

**Interfaces:**
- Produces:
  ```rust
  pub(crate) const SIZES: [f32; 4] = [11.0, 10.0, 9.0, 8.0];
  pub(crate) const BOOK_FLOOR: f32 = 9.0;
  pub(crate) const READABLE_EM: f32 = 5.0;
  /// The spacing at a size, per Global Constraints.
  pub(crate) struct Spacing { pub leading: f32, pub pad: f32, pub gap: f32,
      pub top_rule: f32, pub mid_rule: f32, pub bottom_rule: f32,
      pub after_top: f32, pub before_mid: f32, pub after_mid: f32, pub before_bottom: f32 }
  pub(crate) fn spacing(size: f32) -> Spacing;
  /// A column's wish at 11 pt: its narrowest and natural widths, and
  /// whether it wraps (has a breakable text cell).
  #[derive(Clone, Copy, Debug, PartialEq)]
  pub(crate) struct Want { pub min: f32, pub max: f32, pub wraps: bool }
  /// Column widths at `size` in `avail` (gaps included), or None.
  pub(crate) fn columns(want: &[Want], size: f32, avail: f32) -> Option<Vec<f32>>;
  /// Last resort: widths in proportion to `max`, filling `avail`.
  pub(crate) fn squeezed(want: &[Want], size: f32, avail: f32) -> Vec<f32>;
  #[derive(Clone, Copy, Debug, Default, PartialEq)]
  pub(crate) struct Fit { pub upright: Option<f32>, pub sideways: Option<f32> }
  pub(crate) fn fit(want: &[Want], upright: f32, sideways: f32) -> Fit;
  #[derive(Clone, Copy, Debug, PartialEq)]
  pub(crate) enum Placement { Upright(f32), Sideways(f32), Squeezed(f32) }
  pub(crate) fn book_size(fits: &[Fit]) -> f32;
  pub(crate) fn placement(fit: Fit, book: f32) -> Placement;
  /// The decimal mark of a column whose cells are all numbers (empty
  /// cells and dashes allowed, at least one number), else None.
  pub(crate) fn number_column(cells: &[&str]) -> Option<char>;
  /// Byte offset of the decimal mark in a number cell, or its length.
  pub(crate) fn mark_at(cell: &str, mark: char) -> usize;
  ```
- `columns`: `want` scaled by `size / 11`; total natural = Σmax + gap·(n−1); if ≤ avail → the maxima. Else floor_i = `max(min_i, min(max_i, READABLE_EM·size))` for wrapping columns, `min_i` otherwise; Σfloor + gaps > avail → None; else floor_i + spare·(max_i − floor_i)/Σ(max − floor).
- `book_size`: smallest `upright` among fits with `upright >= BOOK_FLOOR`; 11 if none.
- `placement`: `upright >= book` → `Upright(book)`; `upright == Some(8.0)` → `Upright(8.0)`; else sideways: `Sideways(book)` if `sideways >= book`, else `Sideways(largest sideways)`; none → `Squeezed(8.0)` (set sideways, `squeezed` widths).

- [ ] **Step 1: Failing tests** in `tables.rs`:
  - `spacing_at_eleven_points_matches_the_mockup`: `spacing(11.0)` = leading 14, pad 2.5, gap 12, rules 0.88 / 0.55 / 0.88, 5 / 4.3 / 5.5 / 5; `spacing(9.0).gap == 12.0 * 9.0 / 11.0`.
  - `natural_widths_when_they_fit`: two columns max 50 and 80 at 11 pt in 270 → `[50, 80]`.
  - `wrapping_columns_share_the_spare_by_how_much_they_want`: mins 20/20, maxes 200/100, both wrap, avail 200, 11 pt → widths sum to 200 − 12, each ≥ 55 (5 em), the first gets more.
  - `a_table_too_wide_for_its_floors_does_not_fit`: five wrapping columns min 10 max 300, avail 270, 11 pt → None (5·55 + 48 > 270).
  - `a_number_column_is_never_wrapped`: a non-wrapping column keeps `min` as its floor even below 5 em.
  - `the_book_size_is_the_smallest_upright_size_at_or_above_the_floor`: fits upright 11, 10, 8, None → 10.
  - `placements`: with book 10: `upright 10` → Upright(10); `upright 11` → Upright(10); `upright 8` → Upright(8); `upright None, sideways 11` → Sideways(10); `sideways 9` → Sideways(9); neither → Squeezed(8).
  - `number_columns`: `["6 650", "2 800", "", "—"]` → Some('.') ; `["1,234.5", "12.25"]` → Some('.'); `["1 234,5", "3,75"]` → Some(','); `["12%", "-3.5"]` → Some('.'); `["Nile", "12"]` → None; `["", "—"]` → None.
  - `mark_at`: `mark_at("12.25", '.') == 2`; `mark_at("6 650", '.') == 5`.
- [ ] **Step 2: Run** `cargo nextest run -p noido-typeset tables` — FAIL (module missing).
- [ ] **Step 3: Implement** the signatures above.
- [ ] **Step 4: Run** — PASS. `just lint` clean (dead-code allowances only as `#[cfg_attr(not(test), allow(dead_code))]` until Task 7 uses them, removed there).
- [ ] **Step 5: Commit** `jj commit crates/noido-typeset/src/tables.rs crates/noido-typeset/src/lib.rs -m "typeset: size a table's columns and pick its type size"`.

### Task 3: typeset: setting and measuring a cell

**Files:**
- Modify: `crates/noido-typeset/src/paragraphs.rs:17-38` (`Role::Cell`)
- Modify: `crates/noido-typeset/src/lines.rs` (`set_width`, `shape`, `set_text`, new methods)
- Modify: `crates/noido-typeset/src/book.rs:582-616` and `links.rs` (match arms for the new role, `unreachable!` where cells never reach)

**Interfaces:**
- Produces: `Role::Cell { header: bool, size: f32 }`.
- Produces: `Shaper::set_cell(&mut self, para: &Para, notes: &Notes, lang: Lang, width: f32) -> Vec<SetLine>` — ragged right, hyphenated, italic when `header`, at `size`; each line's `height` and `ascent` from the font metrics as now.
- Produces: `Shaper::want(&mut self, para: &Para, notes: &Notes, lang: Lang) -> Want` — `min`: widest run between spaces (no hyphenation); `max`: widest hard line unwrapped; `wraps`: the text has a breakable space. Measured at the para's `size`.
- Produces: `Shaper::set_within(&mut self, para: &Para, notes: &Notes, lang: Lang, x: f32, width: f32) -> Vec<SetLine>` — any role, set `width` wide and shifted right by `x` (captions over a table).
- `set_text` gets a separate `hyphenate: bool` (today `!ragged`); headings pass `ragged: true, hyphenate: false`, cells `true, true`.

- [ ] **Step 1: Failing tests** in `lines.rs` tests:
  - `a_cell_is_ragged_and_hyphenated`: a body-text cell of a long sentence with a long hyphenatable word, at 60 pt: no line wider than 60, lines not stretched (each line's inter-word glyph spaces equal the font's space advance), at least one line ends with a `"\u{ad}"` glyph.
  - `a_header_cell_is_italic`: the glyph faces of a header cell are the italic face (the same face as an `*emphasis*` run of body text).
  - `a_cell_is_set_at_its_size`: glyph `size` is 9 for `Role::Cell { size: 9.0 }`.
  - `want_is_the_longest_word_and_the_whole_line`: `"a bb ccc"` → `min` = width of "ccc", `max` = width of the line, `wraps`; `"6650"` → `min == max`, `!wraps`.
  - `set_within_shifts_and_narrows`: every glyph `x >= 20` and right edge ≤ 20 + 100 for `set_within(.., 20.0, 100.0)`.
- [ ] **Step 2: Run** `cargo nextest run -p noido-typeset lines` — FAIL.
- [ ] **Step 3: Implement.** Italic via `push_default(StyleProperty::FontStyle(FontStyle::Italic))` in `shape`.
- [ ] **Step 4: Run** `cargo nextest run -p noido-typeset` — PASS.
- [ ] **Step 5: Commit** `-m "typeset: set a table cell ragged, hyphenated, its header italic"`.

### Task 4: typeset: a table as one paragraph

**Files:**
- Modify: `crates/noido-typeset/src/paragraphs.rs:377-392` (the `Table` arm), `Role`, tests at `:757`

**Interfaces:**
- Produces: `Role::Table(Box<TableSpec>)` with
  ```rust
  pub(crate) struct TableSpec {
      pub align: Vec<Align>,           // per column, padded with Align::None
      pub columns: usize,
      pub head: bool,                  // rows[0] is the header
      pub rows: Vec<Vec<Range<usize>>>,// drawn ranges of each cell in the para's text; padded with empty ranges
  }
  ```
  The para's `text` is the cells' texts joined with `Text::append`, header first, row-major. `inset` as for any block.
- A table's `caption` becomes a `Role::Caption` para directly before the table para.

- [ ] **Step 1: Failing tests** (replace `a_table_cell_is_its_own_paragraph`):
  - `a_table_is_one_paragraph_of_its_cells`: markdown `| A | B |\n|---|--:|\n| 1 | 2 |\n` → one para, `Role::Table`, `text.string == "AB12"`, `rows == [[0..1, 1..2], [2..3, 3..4]]`, `align == [None, Right]`, `head`, and `text.source_of(3)` is the source offset of "2".
  - `a_ragged_row_is_padded`: a body row with one cell in a two-column table → its second range is empty and at the end of the first's.
  - `an_epub_caption_comes_before_its_table`: a tree with `caption: Some(..)` → paras `[Caption, Table]`.
  - Keep `notes_referenced_in_a_table_are_numbered_by_reference` passing.
- [ ] **Step 2: Run** — FAIL.
- [ ] **Step 3: Implement.** Until Task 7, `book.rs` sets a `Role::Table` para as its cells' text in one body paragraph (any stand-in that keeps the sample tests green is fine; Task 7 replaces it).
- [ ] **Step 4: Run** `cargo nextest run -p noido-typeset` — PASS (including `tests/sample.rs` agreement).
- [ ] **Step 5: Commit** `-m "typeset: read a table as one paragraph of its cells"`.

### Task 5: typeset: laying out a table

**Files:**
- Modify: `crates/noido-typeset/src/tables.rs` (add `set_table`)

**Interfaces:**
- Consumes: Task 2 arithmetic, Task 3 `set_cell` / `want`, Task 4 `TableSpec`.
- Produces:
  ```rust
  pub(crate) struct Unit {
      pub height: f32,
      /// Lines of `SetTable::lines` and each one's top, from the unit's top.
      pub lines: Vec<(usize, f32)>,
      /// Rules: top from the unit's top, thickness.
      pub rules: Vec<(f32, f32)>,
  }
  pub(crate) struct SetTable {
      pub lines: Vec<SetLine>,   // reading order; glyph x from the available width's left; drawn ranges into the table para's text
      pub units: Vec<Unit>,      // units[0] the header (or the top rule alone when there is none)
      pub head: bool,            // units[0] repeats on a continuation page
      pub x: f32, pub width: f32,// the table's left within the available width, and its width
      pub size: f32,
  }
  /// A cell's para for setting and measuring (its range of the table text).
  pub(crate) fn cell_para(table: &Para, range: Range<usize>, header: bool, size: f32) -> Para;
  /// The columns' wishes at 11 pt; number columns get min = max.
  pub(crate) fn wants(shaper: &mut Shaper, table: &Para, notes: &Notes, lang: Lang) -> Vec<Want>;
  pub(crate) fn set_table(shaper: &mut Shaper, table: &Para, notes: &Notes, lang: Lang,
      placement: Placement, avail: f32, max_unit: f32) -> SetTable;
  ```
- Each cell is set with `set_cell` at its column width; its glyphs' `drawn` offset by the cell's range start; shifted by its column's x and alignment: left; right (line flush right); centre; auto number column on `mark_at` (marks in a column share an x; the widest number flush right); a header cell over a number column right-aligned.
- Unit heights per Global Constraints: header unit `top_rule + after_top + header + before_mid + mid_rule + (after_mid − pad)`; no header: `top_rule + (after_top − pad)`; a row `pad + tallest cell + pad`, the last row `+ (before_bottom − pad) + bottom_rule`. A cell of n lines is n·leading tall. Line tops: row top + pad + k·leading.
- A row taller than `max_unit` is split into several units at line boundaries.

- [ ] **Step 1: Failing tests** in `tables.rs` (markdown parsed with `paragraphs`, real `Shaper`):
  - `the_rivers_table_at_eleven_points`: 4 columns, 6 rows (the mockup's content) → body units 19 tall except the last; units[0] height = 0.88 + 5 + 14 + 4.3 + 0.55 + 3; rules `[(0, 0.88), (0.88+5+14+4.3, 0.55)]`; centred: `x == (270 − width) / 2`.
  - `numbers_line_up_on_the_decimal_point`: column `1.5 / 12.25 / 300` → the "." glyphs share an x; "300"'s right edge is the column's right edge.
  - `markdown_alignment_wins`: a right-aligned text column → each line flush right.
  - `reading_order_is_row_by_row_cell_by_cell`: `lines` drawn ranges never go backwards.
  - `a_table_without_a_header_has_no_mid_rule`: `head == false`, units[0] has one rule.
  - `a_header_without_rows_closes_with_the_bottom_rule`: one unit, three rules.
  - `a_row_taller_than_a_page_is_split`: a 40-line cell with `max_unit = 434` → ≥ 2 units for that row, every line in exactly one unit.
  - `a_wide_table_fills_the_width`: wants exceeding 270 → `width == 270`, `x == 0`.
- [ ] **Step 2: Run** — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `-m "typeset: lay out a table's cells, rows and rules"`.

### Task 6: typeset: paginating units, repeated headers, turned pages

**Files:**
- Modify: `crates/noido-typeset/src/pages.rs`

**Interfaces:**
- Produces: `Flow` gains `head: Option<f32>` (units[0]'s height, repeated on continuation pages), `min_start: usize` (2 for paragraphs; for a table 3 with a header, else 2), `grid_after: bool`, `turned: bool`. Existing flows: `None, 2, false, false`.
- Produces: `Placed` gains `repeat: bool`. A repeat is `Placed { flow, line: 0, page, y: top, repeat: true }`; the flow's own units continue below it.
- `take` takes `min_start` in place of the literal 2; a keeping flow's `need` uses the next flow's `min_start`.
- Turned flows: a run of consecutive turned flows starts a page (unless fresh) and is placed in a frame of height `turned_height` from y = 0; the first flow after the run starts a new page. `paginate(flows, top, height, turned_height)`.
- `grid_after`: after the flow, `y = top + ceil((y + LEADING/2 − top) / LEADING) · LEADING`.

- [ ] **Step 1: Failing tests** (pure, existing `para`/`heading` helpers, plus a `table(units, head)` helper):
  - `a_table_breaks_between_rows_and_repeats_its_header`: a table of header 26 + 40 rows of 19 → a page 2 entry with `repeat`, at `top`, and page 2's first row at `top + 26`.
  - `a_table_leaves_no_single_row_at_a_page_foot_or_head`.
  - `a_table_needs_its_header_and_two_rows_to_start_a_page`.
  - `a_caption_keeping_a_table_moves_with_its_header_and_two_rows`.
  - `text_after_a_table_returns_to_the_grid`: a table of 3 rows of 19 → the next paragraph's first line `y` is `top + k·14` for an integer k, and ≥ table end + 7.
  - `a_turned_table_has_pages_of_its_own`: para, turned table, para → three pages at least; the turned flow's lines start at y 0 on their page; the next para on a fresh page.
  - `a_unit_taller_than_the_page_still_advances`: a fresh page holds it, and pagination ends.
  - All existing tests pass unchanged except for the new arguments.
- [ ] **Step 2: Run** `cargo nextest run -p noido-typeset pages` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo nextest run -p noido-typeset` — PASS.
- [ ] **Step 5: Commit** `-m "typeset: break tables between rows and repeat their header"`.

### Task 7: typeset: tables on the page (upright)

**Files:**
- Modify: `crates/noido-typeset/src/book.rs` (`set_parts` in two passes, `flow`, `ties`, unit expansion, repeats)
- Modify: `crates/noido-typeset/src/draw.rs` (`PageInk` rules)
- Modify: `crates/noido-typeset/src/house.rs` (`LAYOUT_KEY`)
- Test: `crates/noido-typeset/tests/sample.rs`, `crates/noido-typeset/src/draw.rs` tests, `book.rs` tests

**Interfaces:**
- Consumes: Tasks 2–6.
- `set_parts`: pass 1 builds every part's paras and notes and the `Fit` of every table (`fit(&wants(..), avail, LINES as f32 * LEADING)`); `book_size`; pass 2 sets each table with `placement(fit, book)` and `max_unit = LINES as f32 * LEADING − head` (sideways: `MEASURE − head`).
- A table para's `set[i]` is its `SetTable::lines`; its `Flow` has `lines` = unit heights, `before: LEADING / 2.0`, `head`, `min_start`, `grid_after: true`, `turned` for `Sideways`/`Squeezed`.
- `ties`: a caption run before or after a table ties to it as to a figure; tied captions are reset with `set_within` at the table's `x` and `max(width, avail / 2)` (centred on the table when wider), and take the table's `turned`.
- Expansion: each placed unit → one `Placed` per `(line, dy)` at `y + dy`; rules → `PageInk::add_rule(x0, x1, y, thickness)` across the table's width; a table broken at a page foot gets a mid-weight rule under its last unit there; repeats draw `units[0]` with sources `None` and no links.
- `PageInk::add_rule` draws a filled rectangle, at least a pixel thick.

- [ ] **Step 1: Failing tests:**
  - `tests/sample.rs`: `page_text_and_runs_agree_in_tables`: run `page_text_and_runs_agree_on` on a source with a 4-column table with a link, a footnote reference and inline code in cells, a 60-row table (breaks, repeats), a ragged row, and a table inside a list item; ≥ 20 runs checked.
  - `tests/sample.rs`: `a_repeated_header_is_found_once`: in the 60-row table, the header word appears in the page text of two pages, and `map.location`-based search (the runs) covers it on the first only.
  - `tests/sample.rs`: `a_table_in_a_list_is_centred_in_the_inset_measure`.
  - `book.rs`: `one_size_for_all_tables_in_a_book`: two tables, one needing 10 pt → both tables' glyph sizes are 10.
  - `book.rs`: `a_tied_caption_sits_over_its_table`: caption glyphs above the table's top rule, its left at the table's left.
  - `draw.rs`: `a_table_has_three_rules`: the rendered page has ink rows at the three rule ys across the table's width and none at x outside it.
  - `engine.rs`: `the_layout_key_names_tables`.
- [ ] **Step 2: Run** `cargo nextest run -p noido-typeset` — FAIL.
- [ ] **Step 3: Implement.** Remove Task 2's dead-code allowances.
- [ ] **Step 4: Run** `just check` — PASS.
- [ ] **Step 5: Commit** `-m "typeset: set tables with rules, sized columns and repeated headers"`; the body says table captions are now drawn (#267's other half, lists directly in lists, stays open, so no `Fixes`).

### Task 8: typeset: sideways tables

**Files:**
- Modify: `crates/noido-typeset/src/book.rs` (turned pages: glyphs, spans), `draw.rs` (turned glyph ink, bars, rules), `links.rs` (turned link areas)

**Interfaces:**
- A turned page's content is set in a frame (u along the table, v down it, frame top 0); it maps to the page as `x = LEFT + v`, `y = TOP + LINES as f32 * LEADING − u`. Glyph origins and quad corners map point by point; glyph ink is drawn with the outline transform `Transform::from_row(0.0, -k, k, 0.0, x, y)` (k = size × scale); rules and decoration bars become rectangles mapped the same way; link areas map as rectangles.
- Runs on a turned page have `top = TOP`, `bottom = TOP + LINES as f32 * LEADING`.
- An image inline in a turned table draws as its frame (as a broken image does); noted for the backlog.
- The folio stays upright.

- [ ] **Step 1: Failing tests:**
  - `tests/sample.rs`: `page_text_and_runs_agree_on` with a 12-column table of words (sideways), short and 80 rows long (two turned pages, header repeated).
  - `tests/sample.rs`: `a_sideways_table_reads_in_order`: `PageText` of the turned page reads header then rows, cells separated by spaces or line breaks, in source order.
  - `tests/sample.rs`: `the_page_before_a_sideways_table_ends_early`: the paragraph before is on page p, the table on p+1, the paragraph after on the page after the table's last.
  - `draw.rs`: `a_sideways_table_is_drawn_turned`: on the turned page, ink spans more height than the measure's width would allow upright, the top rule is a vertical stripe near `LEFT`, and the folio's ink is where an upright folio's is.
  - `links.rs` or `tests/epub.rs`: `a_link_in_a_sideways_table_covers_its_text`: the link area contains the link text's glyph quads.
- [ ] **Step 2: Run** — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `just check` — PASS.
- [ ] **Step 5: Commit** `-m "typeset: turn a table too wide for the page onto a page of its own"`.

### Task 9: wrap-up

- [ ] **Step 1:** Add a table section to `fixtures/sample.md` (a numbers table and a wordy one) if it doesn't hold one worth seeing; `cargo nextest run -p noido-typeset -p noido-blocks` passes.
- [ ] **Step 2:** `gh issue create -R rikardg/noido --label enhancement` "Tables: zoomed upright view of a sideways table" (the spec's non-goal), and one for images in sideways tables drawn as frames.
- [ ] **Step 3:** Review by a fresh Opus subagent over the stage's commits; Critical/Important fixed test-first as fixup commits, squashed; minors to the user.
- [ ] **Step 4:** `just build`; tell the user what to check by hand with `target/release/noido` on a markdown file with tables and an EPUB with a wide table (scratch `XDG_STATE_HOME`).
