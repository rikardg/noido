# A paragraph with too many styles

Date: 2026-12-23. Issue #392.

## Why

Parley numbers the styles of a paragraph with 16 bits and panics ("too
many styles") when they run out: at about 65,000 bold words, or pieces of
inline code, or images, in one paragraph. Nobody writes that, but a
damaged or hostile file can hold it, and must open like any other.

## Decided by the user

The styling past the limit is left out. The text is all kept.

## What parley counts

Not the ranges it is given but the pieces they cut the text into: a
number for each stretch in one style, other than the paragraph's own,
which has one number, 0. Two stretches alike are not shared unless they
touch.

A range has two ends, so `n` ranges cut a text into at most `2n + 1`
pieces, however they overlap or nest. All of them can need a number: bold
words within one long emphasis are a new style, and so is each gap. With
the paragraph's own that is `2n + 2`, and there are 65,536 numbers:
32,767 ranges always fit. The limit is one less, as it was for emoji.

Only what changes the font is a range to parley: emphasis, strong, code,
superscript, subscript, a footnote's number and an image (its alt text is
italic). Two changes over one range, as code's font and size, cut the
text in the same places and count once. Links, strike-throughs and task
boxes are not given to parley and do not count.

## What changes

- The first 32,766 styles of a paragraph that change the font are set, in
  the order they end in the text. Those after are left out: their text is
  set as the paragraph's own. A code span left out is text in every
  respect, hyphens and spaces included, and a superscript or a note's
  number left out is not raised either: at full size it would run into
  the line above.
- The characters asked for from one font (emoji) get what the styles
  leave, as before. Without it the fonts are tried in their usual order.
- Everything else is as for any paragraph: the text, search, selection
  and the places of highlights and notes, which go by the characters; all
  links and note references, which can still be clicked and are
  underlined; strike-throughs.
- Images past the limit are drawn all the same. They are placed by their
  character in the text, not by their style, which only makes the alt
  text of one that is not drawn italic. That text is kept, upright.

This is the one way to parley: headings, list items and their markers,
table cells, captions, notes and code blocks all go through it.

No shorter paragraph changes, so the layout key stays. One of between
32,766 and some 65,000 styles, which could be set before, may now have
its last pages set plainer; a real book has no such paragraph.

Splitting the paragraph for parley instead would keep all the styling,
but no line may break differently at the seams, for a look nobody sees.

## The time it takes

Such a paragraph took long before it crashed: each character was looked
for among all footnote numbers and images, each word among all code
spans, and each line among all links. 60,000 notes took 25 s, and 100,000
links 20 s (release build). Those are kept in order and found by halving,
and a link looks only at the lines it is on.

## Tests

- More bold words, code spans, links, notes, images and nested styles
  than parley can number, in a paragraph, a heading, a list item and a
  cell: all the text is there, and every link.
- The bound itself: strong words within one emphasis, where each range
  makes two pieces.
- The first are styled and the last are not; images past the limit are
  drawn.
- The searches are counted: they grow with the paragraph's length, not
  its square.
