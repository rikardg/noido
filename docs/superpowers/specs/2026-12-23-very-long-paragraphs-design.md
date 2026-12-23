# Very many line breaks or tall images, and very long headings

Date: 2026-12-23. Issue #419.

## Why

Three things left from #392, which made a paragraph with very many styles
safe and fast. They take a damaged or made-up book, except the last: a
level-1 heading of some eighty words is already taller than a page.

- Very many `<br>` in a paragraph take time in the square of their number.
- So do very many page-high images in one.
- A heading taller than a page is set on one page all the same: the rest
  of it is below the paper's edge and can't be read.

## Line breaks

Each piece between two breaks goes over the whole paragraph to find where
its words may be hyphenated. That is found once per paragraph, before its
pieces are set. Which places are found does not change.

## Tall images

A paragraph is cut into pieces around its page-high images, and each piece
goes over all the paragraph's styles, source segments and small images to
take its own. The pieces are in order and don't overlap, so they are cut
in one pass: a style is given to the pieces it reaches, found by halving,
and a piece's segments and small images are found the same way. A style
over many pieces is still copied to each.

No page changes for these two: same glyphs, same places, same sources. So
no change of the layout key for them.

## Long headings

A heading that fits a page stays whole, and keeps what follows it, as now.
One taller than a page is broken over pages as a paragraph is:

- It starts where it is, if two of its lines have room there; a level-1
  heading starts a page as always. Moving it on would not make it whole.
- No single line of it is left at the foot or the head of a page.
- Its end keeps what follows it: where its last lines leave no room for
  that, two of them go on to the next page with it. If there would be no
  room there either (a figure as tall as the page), they stay, as a
  whole heading does; so do three, as one would be left alone.
- A figure with a caption, or a table, under it leaves room for those
  lines, three at most, as it does for a whole heading.

It is one heading in the outline, at its first line. Its text is in the
text layer of the pages it is on, so search, selection and places in the
source need nothing new. No page overflows any longer, so each has its
number: the rule that leaves out a number something is printed over stays,
with fewer cases.

The layout key gains "headings-split", as pages move in a document with
such a heading.

## Tests

- The characters looked at for hyphenation, and the styles, segments and
  images looked at for the pieces, are counted, and grow with the
  paragraph's length.
- The pages of the fixtures, and of made-up paragraphs with breaks,
  images, nested styles and notes, are compared glyph for glyph before and
  after by hand, for the first two.
- A heading over several pages: every character on the paper and once, no
  lone line, two lines of what follows with its end, one outline entry, a
  number on every page. One line less than a page: whole.
