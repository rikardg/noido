# A table keeps its caption, and lists open with what is in them

The last two items of #282. In `noido-blocks` and `noido-typeset`.
Builds on figure captions (`2026-11-29-figure-captions-design.md`),
tables (`2026-12-09-tables-design.md`) and list indents
(`2026-11-26-list-hanging-indent-design.md`).

## A table's caption

Since the tables design a caption is tied to its table as to a figure,
and mostly stays with it. It still ends up alone:

- over a table whose header and first two rows don't fit below it on a
  page of its own: the table moves on, the caption stays behind;
- under a table that fills the page to its last row;
- between two tables that follow each other: the second one's `<caption>`
  goes to the first;
- when it is short enough at the full measure but not at its table's
  width, where it may run off the page.

What holds from now on:

- **Over a table:** the caption is on the page of the header and first
  row. As before it moves on when the header and two rows don't fit below
  it; but on a page that holds nothing but the caption (and the headings
  that keep it), what fits of the table goes there. A first row that
  would not fit there with the caption and the header is split between
  its lines, as one that doesn't fit under a repeated header is.
  A known limit: a header so tall that it leaves under three lines beside
  the caption can leave the caption on a page without the table's rows.
- **Headings right over a table, with or without a caption:** the first
  row is split to fit under them too. Where they leave no room for the
  header (or the top rule) and a few lines of it, none of the table is
  put there: it goes to the next page.
- **Under a table:** the caption is on the page of the last row. When
  there is no room for it, the table's last two rows go on with it (one,
  if only one can). The rest of the table stays: a page is not left empty
  for the sake of a caption. A short table that would leave fewer than
  its header and two rows moves on whole. A last row that would not fit a
  page with the header and the caption is split.
- **A table longer than a page:** nothing more. The caption is with the
  first rows, or the last; it is not repeated with the header.
- **A sideways table:** the same, on its own pages and by their height.
- **Between two tables:** a `<caption>` that comes first in its table
  belongs to that table. A caption paragraph belongs to the table before
  it, as with figures, unless that one has a caption over it already:
  then the book puts its captions above, and it belongs to the next.
  Between a figure and anything, nothing changes.
- **A long caption:** at most half the page's height, both sides
  together, as with figures (15 lines; 9 sideways), counted at the width
  it is set in. One too long at its table's width gets all the width the
  table had. Still too long, or longer than a page, it is a paragraph
  that breaks over pages, but its last two lines stay with a table after
  it, and a table's last rows with its first two lines. (Not a sideways
  table's: a long caption is upright, on the pages before or after.)

There is no rule that a page must not be nearly empty; a figure is shrunk
to fit, which a table can't be. The rules above only ever move the
caption's own lines, a header and two rows.

## What opens a list

`<ul><ul><li>a</li></ul><li>b</li></ul>` is shown by browsers with `a`
nested, its own marker only, and `b` in the outer list. Content before a
list's first `li` is inside the list: indented as its items are, without
marker or number.

- `BlockKind::List` gains `lead`, the blocks before its first item. It is
  the item without a marker the issue asks for, kept apart from the items
  so that numbering and markers don't have to skip it.
- It is set at the items' indent. No paragraph of it has a first-line
  indent, as in an item.
- A list with a lead and no items (`<ul><p>x</p></ul>`, or lists directly
  in lists) is indented as if it had one item.
- Content between items still belongs to the item before it.
- Markdown never makes one.

The reader counts the same characters in the same order; only where the
blocks go changes. Saved places, notes and links are kept in those
characters, so they stay.

## Layout key

`LAYOUT_KEY` gains `captions` with the first change, `leads` with the
second.

## Tests

- Over 0 to 31 lines of text before it: a caption over, and under, short,
  long, tall-rowed and sideways tables is on the page of the first, and
  last, row; nothing is off the text block.
- Two tables with `<caption>`s; two with caption paragraphs above; the
  long captions.
- `lead`: the block tree, the insets and markers; every character's
  source is what it was.
