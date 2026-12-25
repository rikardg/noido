# Tests that say when a layout changes

Date: 2026-12-25 · Status: agreed

## The problem

A place saved in a typeset document is a point on a page. It is right for
as long as the document's layout key is the same. So a change that moves
text must change the key (`LAYOUT_KEY` in `house.rs`, or one of the words
that `layout_key` adds for some documents). The tests we have look at one
thing each; a change that moves other text by accident passes them all.

## The samples

`fixtures/layout.md` and `fixtures/layout.xhtml`; the test packs the
second into an EPUB. Each kind of content has a chapter, which starts a
page: paragraphs, headings, lists, quotes, code, tables, a table wider
than the page, images, footnotes, links and right-to-left text.

A comment, `<!-- fill 20 -->`, stands for so many paragraphs of one line.
They push what follows to the foot of the page, so that it breaks there.
A page with more lines than Pocketbook's gets as many paragraphs more.

## The snapshots

Each sample is set in Pocketbook and in A4, and written out as text in
`crates/noido-typeset/tests/layouts/`: page by page, a row for each line,
with its baseline, where it starts and ends, its size and its text.
Positions are in tenths of a point. Where the words inside a line are
isn't there: a line of the same words, start and end is taken for the
same.

A snapshot starts with the document's layout key and a hash of its
sample. The mark of the image files is left out of the key.

When a layout isn't its snapshot's, the test fails, shows the first lines
that differ, and says what to do:

- `NOIDO_RENEW_LAYOUTS=1` writes the snapshots anew.
- If the sample and the key are the ones in the snapshot, the layout
  changed under readers' saved places. The failure says that the key has
  to change too, and `1` doesn't write the snapshot. For a change that
  the key needn't tell, `NOIDO_RENEW_LAYOUTS=same-key` does.

## The same everywhere

The fonts are noido's own, and system fonts are off. Setting a page only
adds, multiplies and divides, which gives the same on every platform. The
test reads its files with either kind of line ending, so nothing depends
on how git checks them out. None of them is in git-lfs.

What is drawn isn't compared: pixels are for other tests.

## Where pages break

`pages.rs` tests the rules on flows, and `book.rs` tests tables, figures,
captions and headings. Missing is that every kind of text follows the
rule for paragraphs. One test in `book.rs` sets each kind after more and
more lines, up to a full page, and checks each time that no single line is
left at the foot or the head of a page, and no heading at the foot.
