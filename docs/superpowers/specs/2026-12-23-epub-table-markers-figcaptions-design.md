# A list item's marker beside its table, and a figure's own caption

Issues #420 and #421. In `noido-blocks` and `noido-typeset`. Builds on
`2026-12-23-epub-captions-lists-design.md`.

## A list item that opens with a table (#420)

`<li><table>…` showed no bullet or number: only paragraphs at the full
measure and figures hung theirs. From now on:

- The marker hangs beside the table's first line: the header, or the
  first row when there is none. With a caption over the table it hangs
  beside the caption's first line; a caption below changes nothing.
- It is where the list's other markers are, at the body's size, on the
  baseline of the line it is beside. A table or caption that is narrower
  than the text stays centred; the marker does not move in to it.
- An item that opens with a list whose first item opens with a table has
  both markers there, each at its level.
- It is on the table's first page only, not beside the repeated header.
- A table turned sideways has no list margin on its page. When it, or
  the caption over it, carries a marker, it is set as far in as the
  item's text is, and the marker hangs in that room. It has that much
  less width, which counts when its size is chosen. Other sideways tables
  in lists keep the whole page.
- A caption that opens an item but belongs to the table before the list
  is set no further left than the item's text, clear of its marker.
- The marker is a line of its own in the table's first unit, before the
  cells in reading order. It has no source, as other markers have none,
  and takes no height: no row moves.

## The caption over a figure's image (#421)

In `<h1><img></h1><figure><figcaption>…</figcaption><img></figure>` the
caption went to the heading's image, since a caption belongs to the image
before it when there is one. But the figure says which image it is.

- When a `<figure>` opens with captions and an image comes right after
  them, they belong to that image, whatever is before the figure. The
  reader marks them as it marks a table's own `<caption>`
  (`BlockKind::TableCaption`, now `CaptionOver`), and the typesetter
  treats the two alike.
- Any other caption is as before: after an image it belongs to that one,
  so with several images in a figure a caption over them goes with the
  first, one under them with the last, and one between two with the
  image over it.
- A figure without an image, or with a table under its caption, is as
  before too.

## Layout key

`LAYOUT_KEY` gains `table-markers` with the first change, `figcaptions`
with the second.

## Tests

- The marker's place, baseline and page: with and without a header and a
  caption, a caption below, a numbered list, two levels, over several
  pages, sideways; the page's characters and their sources.
- The blocks of figures with the caption over, under and between images,
  without an image, and around a table; and that a caption over a figure
  that doesn't fit under a heading's image goes on with it.
