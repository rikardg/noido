# Ragged lines, tall table headers and images in sideways tables

Issues #341, #287 (its first item) and #274. All in `noido-typeset`.
Builds on the typesetter (`2026-11-17-typesetter-design.md`) and tables
(`2026-12-09-tables-design.md`).

## Ragged lines break rather than overflow (#341)

A line of one word has no space to stretch, so the line breaker saw it as
infinitely bad and preferred a line up to a third too long: `flag (yes)`
in a 32 pt cell was one 43 pt line.

- Ragged text (cells, headings) gets stretch at the end of each line, as
  TeX's `\raggedright`: 2 em, and at least a twentieth of the measure, so
  that the widest finite tolerance (20) takes any short line. A line then
  overflows only when nothing in it can be broken.
- The stretch is used only after the three finite tolerances have failed
  without it. Text that sets within them breaks as before; what changes
  is text that today reaches the last pass: a cell or heading with a line
  too long, or with a line too short for its spaces.
- Justified text has no such stretch and does not change.
- The slack inside a word wider than the measure (#339) goes for ragged
  text, which no longer needs it. Without it such a word breaks at fewer
  arbitrary places and more often at its hyphenation points, and starts a
  line rather than leaving a letter or two on the one before. Justified
  text keeps it.
- Which text is hyphenated stays: cells are, headings are not.

## A tall header is not repeated (#287)

A header taller than half the frame it is in (the text block; the
measure, for a sideways table) is not repeated on the pages the table
goes on to. Taller than the whole frame, it is split between its lines as
a row is, each cell's lines after those of the cell before.

- At exactly half it is still repeated.
- The rows after a header that is not repeated may be as tall as the
  frame.
- The rule under the header closes it. When a page ends there, the light
  rule that marks a broken table is left out: there is one already.
- A header with no rows closes with the bottom rule, split or not.

`set_table` takes the frame's height and settles all of this at once; it
used to be called again when a row did not fit under the header.

## Images in a sideways table (#274)

An image on a turned page is drawn turned with it, through the same path
as an upright one: the same cache, resized to the pixels it covers, the
same cap on them, the same grey frame when it cannot be drawn. It is
resized upright and then turned by whole pixels, so it is as sharp as an
upright one, and its edges are rounded on the page, so a tile shows what
the page does.

This reaches the images in a sideways table's caption. An image in a
cell is not laid out as an image at all, upright or sideways: its alt
text is set in its place (a non-goal of the tables design). Drawing those
changes upright tables too and needs a choice of how large an image in a
cell may be, so it is left to a change of its own.

## Layout key

`LAYOUT_KEY` gains `ragged` with the first change and `headers` with the
second. The third moves nothing.

## Tests

- A cell and a heading of `flag (yes)` break in two at the width of the
  longest word; ragged text overflows at no width its words fit; a word
  wider than the measure breaks at its hyphenation points.
- Headers just under and just over half the frame, taller than the frame,
  and without rows, upright and sideways; every line once, in reading
  order, inside the text block.
- A turned image's pixels, corner by corner; transparency; tiles against
  the page; the broken image's frame; the cap.
