# Test page breaking with random documents

Date: 2026-12-27 · Status: agreed

## The problem

A random test covers page breaking for paragraphs, headings and figures,
but only as line heights, not as documents. Tables, sideways pages and
headings taller than a page are not in it. Tables, captions and lists are
tested with documents written by hand. When faults were put into the code
that turns a document into pages, many went unnoticed.

Pages are also built one at a time since #120, from lines that must come
in page order. A release build would leave out the rest of a chapter if
they didn't.

## The change

1. **More in the random test in `pages.rs`:** tables with and without a
   repeated header, sideways tables, and headings taller than a page.
2. **A random test with whole documents in `book.rs`:** headings,
   paragraphs, lists, code, footnotes, figures, captions and tables of
   many sizes, laid out on a small, a normal and an A4 page.

## What must hold

For every document:

- Every line is there exactly once, in page order. Only the headers of
  tables repeat.
- No page is empty. Nothing is outside the text area, except something
  too tall for any page.

Where the parts clearly fit together on one page:

- No paragraph leaves a single line at the top or bottom of a page.
- A heading is on the page of the text below it, and a caption on the
  page of its figure or table.
- A table never leaves its header or a single row alone, and has its
  header again on each page it goes on to.

The code gives these three up when there is no room. The test doesn't
repeat how it decides; it leaves out the cases near that limit.

## How it runs

- The documents come from fixed seeds, so each run tests the same ones. A
  failure prints the seed and the document.
- The normal suite takes a few seconds for it. `NOIDO_SEEDS=0..5000` runs
  those documents instead, by hand; a long run is done once before the
  merge.
- At the end, the faults that went unnoticed are put in again, one at a
  time, to see which ones the tests now find.

A fault the test finds in noido is not fixed here: a fix can move text on
the page, so it is decided on its own.
