# Right-to-left text in the order of the source

Date: 2026-12-25. Issue #444. How such text is drawn is #456.

## Why

`LocationMap` relies on the page's characters coming in the order of the
source. In EPUB and markdown, text with right-to-left letters broke that:
debug builds stop at an assertion, and in release builds 59 to 98% of the
characters in such documents are looked up in the wrong place. Highlights
there have no quote.

## The cause

Parley gives a line's runs (stretches in one font and direction) from left
to right, and the characters in each run in the order of the text. It lays
a paragraph out as one line, which `atoms_of` reads as it comes. A space is
often from another font than the Hebrew beside it, so nearly each word is a
run, and:

- the letters of a Hebrew word are drawn from left to right, backwards;
- the words of a right-to-left stretch are in the opposite order of the
  source, which is right within a line;
- but the lines are broken after that, so in a stretch longer than a line
  the first line has the last words. A Hebrew paragraph is read from its
  last line up;
- a stretch in one font, such as a heading, is one run: words and letters
  all go from left to right.

## Decided by the user

The page's text goes in the order of the source. Drawing right-to-left text
properly comes later.

## What changes

`atoms_of` takes a line's runs in the order of the text. All that follows
(line breaks, spaces, links, page text, places) then has the source's order
without knowing of directions. Text whose runs are in order already, which
is all text without right-to-left letters or direction marks, is laid out
as before.

A letter with vowel points is one cluster of several glyphs, and the points,
which have no width, come first and lie out over the letter. The text of a
cluster goes on its first glyph that has a width, and the others follow it:
on a point, the letter's place would be the point's, and `PageText` would
see a space before it, in one font and size but not in another. The first
glyph of all other text has a width, so nothing changes for it. No line
moves, so this isn't in the layout key.

What is drawn is what headings had: words and letters from left to right,
in the order of the source. So:

- better: a paragraph's first line has its first words, and a stretch over
  several lines goes on downwards;
- worse: two or more right-to-left words on one line were in the right
  order between themselves, and now aren't. A bracket among such words is
  drawn turned for right-to-left text, so it now faces outwards;
- as before: each word is drawn backwards.

Keeping parley's positions within each line would draw such lines right.
It isn't part of this: `PageText` takes a step back along the line for a
new line, so copying, searching and selecting would have to change first,
and a link's or a highlight's area would no longer be one stretch. That is
#456. It has what it needs: the order of a line's characters from left to
right is that of the whole paragraph, cut to the line.

## The layout key

Lines break elsewhere in a document whose runs were reordered, so its key
gains `source-order`, and the place saved in it is found by its text once.
Other documents keep their key and their places, as with images in
markdown.

## Highlights

Quotes need no change: they were left out where a page's runs weren't in
order, and none are now. The walk over the whole document's runs that kept
a highlight from being called gone goes; the check of the pages that are
read stays, as it costs a comparison per run.

## Tests

- Lines of mixed directions, with digits, brackets, direction marks, links,
  code, notes and vowel points, have their glyphs in the source's order,
  from left to right.
- Generated documents in mixed scripts, in three presets: every character on
  every page looks up to itself, and its quote is the same in each.
- A Hebrew word, and a phrase over a line's end, are found and copied.
- Pointed Hebrew in every pair of a text and a heading font, in several
  sizes: each word is found, the text is copied as written, and quotes are
  the same.
- The key changes for a document with reordered runs and for no other.
- By hand, before and after: fixtures, books and generated documents without
  right-to-left text give the same glyphs, places and pixels.
