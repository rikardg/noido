# Page numbers at the foot of typeset pages (F1)

Date: 2026-12-05

Status: design, agreed in conversation.

## Intent

EPUB and markdown are set as book pages whose 71 pt bottom margin is empty
today. The reader wants to see how far into the file they are, so every page
prints its number centered in that margin, as part of the page.

## Why

To see how far in they are while reading. Not to cite: the number is not
referred to from outside the book, so it does not need to be copied, searched
or linked, and it does not need to agree with a label the file declares
(typeset files declare none).

## Goals

- Every typeset page prints its number, centered, in the empty bottom margin.
- The page text, page count, page breaks, saved reading places, highlights,
  links and the outline are exactly as they are today.
- The number shows wherever the page does — the window at any zoom, spreads,
  fullscreen, thumbnails and the pagelet — because it is painted into the page
  itself.
- A page with other ink in that band (a cover image reaching down, a line
  overflowing the text block) prints no number; nothing else about it changes.
- No GUI work: the change is self-contained in `noido-typeset`.

## Non-goals

- Running heads, chapter titles in the margin, decorations around the number.
- Roman numerals, chapter-relative numbering, or numbering that restarts.
- A setting to turn the number on or off. Paper, text size and font settings
  are E3; the folio keeps one fixed place until then.
- Page labels in `PageNumbers`: typeset files still declare none.
- Numbering PDFs or comics; their pages are theirs.

## Anti-goals

- Moving text. The folio occupies the existing bottom margin; reserving a line
  inside the text block would reflow every page and invalidate saved places and
  highlights.
- Painting over ink. The number is drawn only where its box is clear.
- A number in the text layer. It would turn up in search, in copied text and in
  selections, and would need source characters it does not have.
- Per-frame GUI work: no overlay placed against the page every frame.

## Approaches

- **A. The typesetter paints the number into the page ink. Picked.** A page's
  ink (`PageInk`) is already separate from its text layer (`Book::glyphs`), so
  the number is painted by `render_tile` with everything else. Thumbnails,
  spreads, fullscreen, zooming and the pagelet all follow from that one path,
  and the page geometry is untouched. Cost: the look is fixed at layout time,
  so changing it needs a rebuild; the number is not selectable, which is what
  we want.
- **B. The GUI draws the number over the page.** Tuneable at runtime and could
  become a setting, but it is chrome, not paper: every path that draws a page
  must place it (single page, spread, fullscreen, pagelet, thumbnails), and at
  high zoom a UI-point overlay must track page points closely enough not to
  drift. More places to be wrong, for no gain.
- **C. Reserve a footer line inside the text block. Dropped.** Textbook
  correct, but it changes every page's break and therefore every saved place
  and highlight, for no gain when the margin is already empty.

## Design

**Place and look.** B-format paper is 365.67 × 561.26 pt; the text block runs
from `TOP` (56) to 490. The number is set in the body face (Libron) at 9 pt in
the text ink, centered in the 270 pt measure — the paper's centre, since the
side margins are equal — with its baseline 36 pt above the bottom trim. Its
ink then sits at about 518–527 pt: two leading lines under the text block,
inside the empty margin, with 34 pt of white below it.

```text
   …last line of text            (block ends at 490)

               7                  (9 pt, ink 518–527)

   └──────── page bottom, 561.26 ────────┘
```

**House constants.** `FOLIO: f32 = 9.0` (size in points) and
`FOLIO_BOTTOM: f32 = 36.0` (baseline above the trim) in `house.rs`.
`LAYOUT_KEY` is unchanged: no line moves.

**Shaping.** A new `folio.rs` sets the number's digits through the existing
`Shaper`, the way a title page's text is drawn (a paragraph with no source),
measures the line's advances, shifts the glyphs so the line is centered, and
answers with the `SetLine` and the top that puts its baseline at
`FOLIO_BOTTOM` above the trim.

**Where it is added.** `set_parts` builds every page's ink for markdown and
EPUB alike. When all pages exist, it walks that ink and, for page `i` counted
from the book's first, adds the folio numbered `i + 1` when the page is clear
of it. Numbering counts every page, so a page without a number still has its
place in the sequence, and the number agrees with the title bar, which for a
typeset file is the file's page number.

**The clear test.** `PageInk` answers whether anything already painted reaches
into a band: an image's rectangle, a glyph's box (0.8 em above and 0.2 em below
its baseline — the box `Book::glyphs` gives it), or a decoration hanging from a
baseline inside it. The band is the folio line's box with 1 pt of clearance,
about 517 to 528 pt. A cover image fitted to the whole paper, or a heading
taller than a page, therefore takes the number's place; a cover image that
stops above the band leaves room and gets its number. The test is vertical
only — ink carries no advance — which is the safe rule: a number crowded next
to other ink is no better than one on top of it.

**What stays put.** `Book::glyphs`, `Book::links`, the locations map, the
outline and `page_count` are untouched, so search, selection, copying,
highlights, saved places and link targets never see the number.

## Tests

- `folio`: a number shapes to its digits ("7" is one glyph whose text is "7";
  "42" is "4" then "2"); the line is centered in the measure to within half a
  point; the baseline sits `FOLIO_BOTTOM` above the trim.
- `draw`: a two-page markdown book has the number on each page, in the margin
  and clear of the text block; its ink is centered on the paper within a
  point; the second page's number differs from the first's; a cover page whose
  image reaches the band has no ink there; a cover image that stops above the
  band has one. The existing "ink inside the text block only" test grows into
  "text ink in the block; the folio in the margin below it".
- `epub`: the cover of `book.epub` has no number in the margin; its first text
  page has one.
- `sample` and the location-map tests are unchanged, since the text layer is.
- The clear test itself: a page with an image in the band gets no number; the
  same page with the image raised clear of it does.

## Left to the builder

- Whether 36 pt and 1 pt of clearance look right on screen; both are house
  style and easy to change.
- Whether a glyph's box is the right thing to test against images (an image's
  drawn rectangle is exact; a glyph's box is what the page text uses).
- Test plumbing: `PageInk`'s glyphs carry no text, so a test that names the
  number either shapes it through `Shaper` and compares glyph ids, or reads the
  ink from `draw.rs`, where its fields are visible.
