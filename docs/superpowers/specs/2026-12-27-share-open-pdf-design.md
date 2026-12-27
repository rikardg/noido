# Open a PDF once per window

Date: 2026-12-27 · Status: agreed · Issue: #272

## The problem

A window opens its PDF five times: for the pages, the thumbnails, the
sidebar, the text and the links. The document info page opens it once
more. Each copy keeps its own tables, and hayro keeps the decoded content
of every page that a copy has drawn or read text from. A search reads the
text of all pages, so it leaves the content of the whole book in memory.

Measured on macOS with a release build, counting allocations, after 60
pages, 100 thumbnails, 30 sidebar pages, and the text and links of every
page:

| | Five copies | Of that, the text copy |
|---|---|---|
| A software manual, 276 pages | 42 MB | 11.6 MB |
| A programming book, 737 pages | 35 MB | 16.8 MB |
| A large rulebook, 529 pages | 20 MB | 9.3 MB |
| An art-heavy rulebook, 240 pages | 17 MB | 7.7 MB |
| A management book, 356 pages | 16 MB | 9.4 MB |

The first column is a sum of copies measured one at a time. The render
caches are not in it.

## The change

1. **One open document.** `HayroEngine` remembers each PDF it opened for
   as long as a thread uses it. A thread that asks for the same read of
   the file gets that one. hayro's `Pdf` can be used from several
   threads at once. The page index for links is shared with it.
2. **Read text without keeping the content.** `text.rs` decodes the
   content of a page itself, reads the glyphs and drops it. It uses
   hayro's public functions. Annotations are read as before.

Both are inside `engine-hayro`. The engine of a window keeps one
`HayroEngine` for this. The engine trait and the threads stay as they are.

## Approaches

For the first part:

- **The engine remembers the document.** Chosen: `TypesetEngine` already
  shares its book in this way, and the threads stay as they are.
- Open once and hand the document to each thread. Every engine and thread
  would change, for the same result.

For the second part:

- **Decode in `text.rs`.** Chosen: only text is read for every page. hayro
  still keeps the content of the pages that are drawn, about 20 kB each.
- Change our hayro fork to never keep it. It would cover drawn pages too,
  but it needs a second patched crate, to redo for each hayro release.
- Open the PDF again now and then. It would add work and a rule for when.

## What stays the same

- Pages, text and links are the same. The one exception is a damaged page
  whose content opens a hidden layer and never closes it: the text of its
  annotations can now be found, though they are not drawn.
- Each thread keeps its own render cache, which can't be shared.
- A new version of the file is another read, and is opened afresh.
- The document is freed when the last thread that uses it ends.

## Risks

- The threads now wait for the first open instead of opening side by side.
  Opening took at most 8 ms on the test files. On a slow share it saves
  reading the page entries again for each thread.
- hayro repairs the table of a damaged file when a thread meets the first
  object that is not where the table says. All threads now wait for that
  and use the repaired table; before, only the copy that met it did. If
  the repair panics, all threads lose the document.

## Tried first

- Three threads drew up to 40 pages each from one `Pdf` and from one each,
  on nine PDFs: the same pixels, and no clear difference in time.
- The glyphs of every page were the same with and without the kept
  content, on the 40 test PDFs that open. After reading all text, the
  programming book kept 2.2 MB instead of 16.8 MB. The time was about the
  same.

## Tests

- Opening the same read twice parses once, also from several threads at
  the same time. Another read parses again.
- A thread that opens the old version after the new one shares the old one.
- The document is freed when the last user drops it.
- Several threads draw and read text from one document at once, and get
  what a document of their own gives; also from files with a wrong table.
- Reading text leaves hayro without the content of the page.
- The glyphs are the same as hayro's own walk over the page gives: content
  in one stream, in several streams, and text in an annotation.
- By hand: search a long PDF while scrolling and with the sidebar open.

## Not in this change

- Releasing the thumbnail and sidebar render caches when idle.
- The two copies of each glyph in EPUB and markdown books, which waits for
  #120.
