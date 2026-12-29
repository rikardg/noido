# Two pages side by side on Android

On a screen on its side, a page that fills the width has to be scrolled, and
one that is shown whole leaves most of the screen empty. Two pages side by
side fill it. This matters most for PDFs and comics on the tablet form
factor. It adds to `2026-12-28-android-reader-design.md`, which left it for
later.

## Choosing it

- On a screen on its side, phones included, the menu has three choices:
  "Turn pages", "Two pages" and "Scroll". "Two pages" turns pages too, a
  pair at a time. Upright there are only the other two.
- The choice is remembered for each document, separately for an upright
  screen and one on its side, as the zoom is.
- Until the reader chooses, a tablet on its side shows two pages, whatever
  the format. A tablet is a screen that is at least 600 dp across its
  shorter side. On a phone, where the text of a pair is small, a document
  is shown on its side as it is upright.
- Upright, EPUBs and comics turn pages at first and the others scroll, as
  before.
- While pairs are shown, the menu has a switch, "First page alone". It is on
  at first, and remembered for each document.

## Which pages go together

- With "First page alone", page 1 is on the right half by itself, as the
  cover of a book, and the pairs are 2 and 3, 4 and 5, and so on. Without
  it, they are 1 and 2, 3 and 4.
- A page that is wider than it is tall gets the screen to itself, and the
  pairs start afresh after it. Comics often have a drawing over two pages
  saved as one.
- Another page without a partner is on the left half: the last one, or one
  before a wide page.
- The desktop pairs from page 1 at first, and has no rule for wide pages. So
  the two can differ. The desktop could get the same rule later.

## How a pair looks and moves

- At first the whole pair is on the screen, clear of the camera. The pages
  are equally tall, also when their sizes differ a little, and touch, so
  that a drawing over both isn't broken up.
- A swipe or a tap turns to the next or the previous pair. The slider shows
  the pair that has the chosen page. The menu says "Pages 4–5 of 120".
- Pinches and double taps zoom the pair as if it were one page. It can't be
  zoomed out, as all of it is there already. When it is zoomed in, taps move
  down the pair before they turn it, as for a single page.
- The zoom of pairs is remembered by itself. The one for a single page on
  its side would show something else.
- Turning the device keeps the place. A pair becomes its left page. It
  becomes the right one if the reader has just gone there, or has zoomed in
  on it.
- When a pair is zoomed in, going to a page shows that page. A page without
  a partner is never left off the screen.
- Links, the outline and Back go to the pair with the page. A link to a page
  that is already on the screen doesn't move anything.

## Approaches

- **Pairs also when scrolling**, with a separate switch. A PDF could then
  scroll upright and have pairs on its side. It is more to build, and a pair
  rarely stops neatly on the screen. Not chosen.
- **Pairs only when turning pages.** Chosen. As the choice is
  separate for a screen on its side, a PDF can still scroll upright.

For the code:

- **Ask `noido-core` for the pairs.** It has no rule for wide pages, and the
  app would need a call to Rust for something this small.
- **A layout of its own for pairs.** It would repeat how `PageTurner` moves,
  zooms and turns.
- **Let `PageTurner` turn groups of one or two pages.** Chosen. A small class
  of its own decides the groups, and a single page is a group of one.

## Saved

`turning` is the choice for an upright screen. A document also gets
`on-its-side` (`turn`, `two-pages` or `scroll`), `first-page-alone` and
`zoom-two-pages`. On a phone, a choice from before this counts for both
ways of holding it.

## Tests

- The groups: with and without the first page alone, wide pages first, last
  and next to each other, one page, and an even and an odd number of pages.
- `PageTurner` with groups: size and place of both pages, turning, zoom, and
  turning the device. The present tests for single pages stay as they are.
- The menu, what is saved, and links to both pages of a pair.
- By hand, on a tablet and a phone: whether both pages are sharp quickly
  enough after a turn, and how a comic with wide pages feels.

## Left out

- Comics that are read from right to left.
- Pairs when scrolling, or on an upright screen.
- Cropped margins.
