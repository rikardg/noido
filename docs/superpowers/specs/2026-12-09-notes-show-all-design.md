# Notes: show all cards, in the margin or on the page

Date: 2026-12-09. Worked out with the user in conversation. Revises step 3
of `2026-12-07-notes-design.md` ("Margin cards and the toggle") and is
built before that design's step 2 (point notes). Everything else in that
design stands: icons, peek, open, move, resize, delete, undo.

## Intent and why

Step 1 shows a note's card one at a time: peeked on hover, opened by a
click. Reading a document with many notes means opening them one by one.
The user wants one key that shows every note's card at once, so notes
are read beside the text they are about, and hides them all again. The
wallpaper beside a page is the natural place for them; where there is no
room, they go on the page. Cards must never overlap each other.

## Goals

- **Show notes**, a mode (user's choice): `Shift+N`, and a checked entry
  *Show notes* in `view_entries()` (so in the title-bar menu and the page
  menu alike). It replaces the earlier design's *Notes in margin* toggle.
  - On: every note gets its card, wherever it goes (margin or page).
  - Off: cards behave as in step 1 (peek, click to open). Turning it off
    hides every card, also ones opened by hand.
  - Remembered across sessions, in the settings, like the paper colour:
    one value for every document. *(Our call: the user asked for it to
    be remembered; it is a way of reading, not a property of one file.)*
  - Default **on** for a new settings file. *(Our call: notes are
    written to be read; with it off a reader who doesn't know `Shift+N`
    never sees them except by hovering.)*
- **While on, one card at a time**: clicking a note's icon hides that
  card (the icon stays); clicking again shows it. Hidden cards are a
  per-session set, emptied when the mode is turned on again. A hidden
  card gives up its place, so the others close up. A hidden card's icon
  peeks on hover as in step 1: hanging from its icon, over the laid-out
  cards, for as long as the peek lasts. *(Our calls.)*
- **Where cards go**, per page:
  - **Margin**: if the wallpaper beside the page, inside the view, is at
    least about 160 points wide (tuned by hand), that page's cards go
    there. A single page and the right page of a spread use the right
    margin; the left page of a spread uses the left margin. A margin card
    is as wide as its own width allows, narrowed to the margin less a gap
    (never below the 160-point minimum).
  - **Page**: otherwise the cards go on the page, by their icons.
  - Each card, in the margin or on the page, is joined to its icon by a
    thin line, as a moved card is in step 1. Hovering a card brightens
    its icon (step 1).
- **No overlaps** (user's requirement): no two cards overlap, in a
  margin or on a page, nor a margin card with a page card.
  - **Margin**: each page has its own stack, in reading order (by icon,
    top to bottom), each card at its icon's height if it can be, else
    just below the card above it. A stack that would run past its page's
    bottom slides up as a whole until it fits within the page's height,
    so a page's cards never reach the next page's. Only a stack taller
    than its page runs past the bottom; then, and only then, the next
    page's stack starts below it, and that case may re-stack as pages
    come into view. *(Our call: it keeps each page's layout its own, so
    scrolling never changes it in the usual case, and needs no notes
    from pages that aren't drawn.)*
  - **Page**: each card, in reading order, tries places around its icon
    in turn: below (step 1's place), above, to the right, to the left.
    It takes the first that overlaps no card already placed and stays
    within the document's width (the widest spread), not the view, so
    scrolling sideways doesn't change it; if none does, it goes below the
    lowest card it would overlap. Cards may run past the top or bottom of
    the view: they scroll with the page. *(Our call: the user asked for no overlaps, not for a
    method; a few fixed candidates keep cards near their icons.)*
  - Cards may cover the page's text and other icons: on a page without
    margin room that is unavoidable, and the user accepted it ("put on
    the pages themselves").
- **Moved cards stay where they were put**: a card with a stored offset
  (moved by hand in step 1 or here) is drawn at its offset, not clamped
  into the view in this mode, and the layout places the others around
  it. Moving a laid-out card stores its offset, as in step 1 (one undo
  step). Undo is the way back to the layout. Fixed cards may overlap
  each other: they were put there by hand, and the layout moves neither.
  *(Our call.)*
- **A card being written stays put**: when its text gains focus, the
  window remembers the card's place relative to its icon, and while it
  has focus the layout treats it as fixed there (growing downward as
  text is added), so it never jumps under the cursor; the cards around
  it move instead. A new note (step 1's `NEW` card) is likewise fixed at
  its icon. When writing ends it rejoins the layout with no stored
  offset and no undo step; usually it lands where it was, and moves only
  if its new size no longer fits there. *(Our call.)*
- **Steady while scrolling**: the layout is worked out per page over all
  of that page's notes, not only those whose icons are in view, so
  scrolling moves cards with the page and never re-stacks them. It
  changes only when the notes, their sizes, the hidden set, the card
  being written, the zoom, the window size or the spread change (and in
  the rare case of a stack taller than its page, above).
- **Drawn when in view**: in show-all mode a card is drawn when the card
  itself intersects the view, even if its icon is out of view (step 1's
  rule hides a card with its icon; that stays for cards opened by hand
  with the mode off). Its line is clipped to the view, as now.
- **Sizes known up front**: the layout needs each card's height before
  the frame that draws it, so a card doesn't land, then move once its
  text is measured. A card with a stored size uses it; otherwise its
  height is its text's height at the card's width, up to the 200-point
  default, measured the same way the card measures it.

## Non-goals

- Point notes (the earlier design's step 2), the right-sidebar list
  (#173), hiding icons, keeping cards off the text.
- A way to put a moved card back into the layout other than undo.
- Animation when cards move to new places.

## Anti-goals

- Cards that jitter, drift or re-stack while scrolling.
- Cards overlapping each other in any arrangement of notes.
- A layout that depends on the order cards happen to be drawn in.

## Constraints

- The layout is a pure function in `noido-core`, tested there like the
  spread layout. Its input, per frame: each visible page's rectangle on
  screen and the margin rectangles beside it; each of those pages'
  notes with its icon position, card size and stored offset (if any);
  which cards are fixed (moved, being written, new); the view. Its
  output: a rectangle for each card. Same input, same output.
- The window (`gui-egui`) gathers the input, draws cards where the
  layout says, and keeps step 1's behaviour for peek, open, move,
  resize, delete, undo, focus and the per-card keys.
- The setting goes in `noido-settings` with the existing ones; an older
  settings file without it reads as on.
- Keymap and menu: `Shift+N` and the checked entry, tested in core like
  the other view toggles.

## Approaches

1. **A pure layout function in core** (chosen). The window gives core
   the icons, sizes, pages and margins; core returns every card's place.
   Margins stack top to bottom; on a page each card tries a few places
   around its icon and takes the first free one. Deterministic, so cards
   don't jitter, and tested without the window, as spreads and zoom are.
2. **Placement in the window as cards are drawn.** Less code at first,
   but only testable through the window, and the result depends on
   drawing order, which changes as notes scroll in and out of view.
3. **Cards pushing each other apart over several frames.** Organic, but
   cards drift and wobble while scrolling and never land the same way
   twice: the wrong feel for something read beside the text.

The user chose 1.

## Left to the builder

- The margin width threshold, gaps between stacked cards and between a
  card and the page, and the line's look: tuned by hand.
- How the layout is cached between frames, as long as it is redone when
  its input changes.
- Whether margin and page layout share code.

## Tests

- **Core**: margin stack at icon heights; pushed down when they would
  overlap; one stack across two pages in continuous mode; left margin for
  the left page of a spread; the 160-point threshold choosing margin or
  page; narrowing to the margin; on-page candidates in order (below,
  above, right, left) and the fallback below; fixed cards (moved, being
  written) avoided and never moved; no two output rectangles overlap for
  a set of crowded inputs; the same input gives the same output; the
  keymap's `Shift+N` and the checked menu entry.
- **Settings**: the value round-trips; a file without it reads as on.
- **Harness**: `Shift+N` shows every card and hides them all, also one
  opened by hand; with room, cards are beside the page and not on it;
  without room, on the page, none overlapping; clicking an icon hides and
  shows one card while on; scrolling moves cards with the page without
  re-stacking; a card being written doesn't move when another note is
  added; moving a laid-out card keeps it where it was put, and undo puts
  it back.
