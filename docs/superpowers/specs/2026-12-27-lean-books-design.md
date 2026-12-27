# Less memory for long books

Date: 2026-12-27 · Status: agreed · Issue: #120 (memory and `page_runs`)

## The problem

noido lays out a whole EPUB or markdown file when it opens, and uses far
more memory for it than the pages need. Measured on macOS with the
release build, counting what the layout allocates:

| | Pages | Opening | At most | Kept while open |
|---|---|---|---|---|
| A 3 MB markdown book | 2267 | 2.0 s | 1179 MB | 395 MB |
| A long novel (EPUB) | 853 | 0.7 s | 273 MB | 146 MB |
| A novel (EPUB) | 533 | 0.45 s | 173 MB | 94 MB |

An EPUB needs less at most because its chapters are laid out one at a
time; a markdown file is one long chapter. On a phone, the first book
could be enough to have the app closed by the system.

## Where it goes

Each glyph is stored several times while a chapter is laid out: in its
line, as text for the page, as ink for the page, and with its place in
the source. That is about 300 bytes for a glyph. Two of these have a
`String` of their own, nearly always for a single character.

Afterwards the text and the ink are kept, about 100 bytes for a glyph.

`page_runs` finds which characters of the source are on a page. It copies
each glyph into a list of its own only to ask whether it is on the paper.

## The change

1. **`page_runs` without the copies.** `noido-text` gets a function that
   says whether one glyph is on the page; `on_page` uses it too, so that
   the two can't differ.
2. **One page at a time.** The places in the source are made for a page,
   turned into its runs and dropped, instead of being kept for the whole
   chapter.
3. **Smaller pages.** A book keeps what it can't work out again: for each
   glyph, its position, its width, its size and its character. Text of
   more than one character is in a list beside them. `Book::glyphs` makes
   the `Glyph`s when a page is asked for.
4. **Smaller lines.** A glyph in a line stores a single character without
   a `String`, and its range in the text in half the bytes.

Each is a commit of its own, measured before and after.

## What stays the same

Pages, text, links, places in the source and pictures are exactly the
same, and so is the layout key. Saved places stay right.

`Book::glyphs` does a little more for each page. Reading the text of all
2267 pages takes 50 ms today; it may take up to twice that.

## Goal

For the markdown book: at most 450 MB while opening and 170 MB kept, and
no slower to open. These are estimates from the sizes of the types.

## Not in this change

- Laying out in the background and showing the first pages early. It needs
  a design of its own for what the window shows meanwhile.
- The limit of 8 MB for the text. It stays until layout is off the thread
  that opens the window.

## Tests

- The layout snapshots pass unchanged.
- A glyph made from the smaller form is equal to the one it came from,
  for every kind of glyph: a ligature, an accent, an image, a footnote
  number, an added hyphen, and all of them on a sideways page.
- The size of the types is bounded in a test, so that a new field is
  noticed.
- `page_runs` looks at each glyph once, counted in a test.
- By hand, with a program outside the repo: a hash of the text, links,
  places and some pictures of three long books is the same before and
  after each commit.
