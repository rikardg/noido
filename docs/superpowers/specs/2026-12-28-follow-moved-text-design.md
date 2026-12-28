# Highlights follow their text in EPUB and markdown files

Date: 2026-12-28 · Issue: #224 · Status: agreed · Goes on from
`2026-12-25-moved-highlights-design.md`

## The problem

When a PDF changes, noido looks for the text of each highlight and moves the
highlight there. In EPUB and markdown files it only checks whether the text
is still in its place, and hides the highlight if not. One line added at the
top of a markdown file hides every highlight below it in the same file.

There are also two different pieces of code for this, one for each kind of
document.

## What the reader sees

- After an edit, highlights and notes in EPUB and markdown files are where
  their text is now, also if it moved to another chapter.
- Highlights that an earlier noido has hidden come back if their text is
  somewhere in the document.
- One whose own words were edited is hidden, as now, and as in a PDF. It is
  kept, and comes back with its text.
- Undo and Redo work on the text where it is now, as in a PDF.

The rules for what counts as the same text are those of PDFs
(`2026-12-25-unique-quote-design.md`): the words are the same, and the
neighbours agree in full on one side; or the quote is long, found once, and
some neighbours agree. A repeated short word with changed neighbours stays
hidden rather than move to the wrong place.

Near the start or the end of a text, a side has only a few letters. With fewer
than 8, it agrees in full only where the new text also starts or ends there,
in PDFs too: else "The" at the start of the old text would do for any "The". It
is still enough for a long quote that is found once.

## The change

1. **Check, then look.** The check in place stays as it is, with its looser
   rule for a highlight that hasn't moved. Those it finds gone are looked for
   in the whole document, in one pass with those of the Undo steps.
2. **One search for both.** `Walk` in `noido-core` gets the text of the pages
   and a way to tell where a character is kept: by page in a PDF, by its place
   in the source in text that reflows. There it is given the text without what
   the layout adds, as quotes already are: no hyphens at line ends, list
   markers or repeated table headers. What `Walk` compares, holds and
   returns are the places that highlights are saved with, so the result
   doesn't depend on the text size or the page breaks. How far apart two
   places are is counted in the characters of the source.
3. **A note between characters** is found by the text before it. With fewer
   than 8 letters before it, as under a short title at the start of the
   document, it is looked for by the text after it too. Where that text ends
   in a break that has no character of its own, as between paragraphs, the
   note goes to the next character that has a place. So one at the start of a
   paragraph stays there. The check in place sees to that too: with two
   characters added above, the old place is right after the paragraph before,
   where the text around it is the same.
4. **As much text as is needed around a page.** Now the search has the page
   before and as many after as the widest highlight ran over, and the checks
   have one page each way. All of them are to have as much text as the longest
   quote and its neighbours need, counted in folded characters, however many
   pages that is. In PDFs too, this finds a sentence that runs over a
   full-page figure, and neighbours beyond a short page (the two cases in
   #224). What is found for one highlight no longer depends on the others.
   - One rule for the search, the checks and the reading of new quotes. Else
     a quote read with more text would fail the next check, and the document
     would be searched for a highlight that never moved.
   - Pages without text are passed over. No search starts from them.
   - The text ends at a page that can't be read. What is on either side of
     that page is not joined.
5. **When the document counts as settled:** when each highlight and note with
   a quote was either found in place, or looked for in all of the text, also
   if some stay hidden. Now a document with a hidden one is checked at each
   opening. It stays unsettled, and is checked again at the next opening, if
   one couldn't be checked, or wasn't in place while some of the text couldn't
   be read, or isn't in the order of the source, which no layout does today
   (#444).
   - One in place whose neighbours are cut off by an unread page stays
     unsettled, as now.
   - While some of the text is missing in that way, a highlight only moves
     where the neighbours on both sides agree in full, as in a PDF with an
     unread page: there may be another match in the missing text.
   - The numbers of the unread pages are saved for PDFs only: at another text
     size they are other pages.
6. **A highlight that was found** gets a new quote, read as now for text that
   reflows, and ends one past its last character. The spaces that a PDF
   highlight takes in at its edges are not added.

A saved file has nothing new in it.

## Cost

An unchanged document that is settled reads nothing. After a change, only the
pages around the highlights are read if all are in place. If one is gone, the search
reads each page once, and then the pages around those it found, for their new
quotes. The text thread remembers what is nowhere in the text, for text
that reflows too, so another request in the same text doesn't search again.

The characters that are joined grow with the length of the document, also in a
scanned book without text, where a window could otherwise reach the end from
every page.

## Not in this change

- Finding a passage whose own words were edited.
- Showing which highlights are hidden (#463).
- Pins and the reading place, which have no text to go by.
- A highlight right after "(" that can gain a space in a PDF: a comment in
  #224 to be kept as an issue of its own.

## Steps

1. The search, the checks and the quotes have the text they need around a
   page, whatever the pages hold (4). PDFs only.
2. `Walk` works with the places that highlights are saved with (2, 3).
   Nothing changes for the reader.
3. Highlights in EPUB and markdown files are looked for (1, 5, 6).

## Tests

- The tests of `Walk` run on both kinds of places.
- Markdown and EPUB: text added before, within the same paragraph, and in
  another chapter; a chapter moved; two copies of a sentence of which one
  goes; a short word with neighbours changed; a list, a table over two pages,
  a word broken at a line end, before and after; a note at the start of a
  paragraph with text added above it.
- At random: the same places at two text sizes; and with a page in the middle
  that can't be read.
- Hidden by an earlier noido, and found at the first opening; a second opening
  reads nothing.
- All highlights in place, with an unread page and text out of order
  elsewhere: settled, and the second opening reads nothing. With one of them
  gone: unsettled, and searched again.
- A page that can't be read, and is read later; text out of the order of the
  source beside text that is in order.
- Undo and Redo after a move, at random, against a model.
- A sentence over a page with only a figure, in a PDF; neighbours beyond a
  short page, and no search at the next change if it didn't move.
- The characters joined are counted, in a long PDF and in one without text.
- Overlapping matches ("ha ha" in "ha ha ha") count the same wherever the
  pages break.
- Then look again at a short highlight at the very start of a document that
  is hidden when text is added after it.
