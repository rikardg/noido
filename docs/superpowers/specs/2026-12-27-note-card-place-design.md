# Notes: one function for the place of a card

Date: 2026-12-27. Issue #482. The designs of 2026-12-07, 2026-12-09,
2026-12-10, 2026-12-19 and 2026-12-23 stand except for what this changes.

## Why

The place of a card is worked out in several functions, and none of them
knows about the icons of other notes. A card that opens on hover can have
its Delete button over the icon of the next note. A quick click on that
icon then deletes the first note.

## The function

`note_place::Card::place` in `noido-core` gives the final place of a card
that isn't simply where the layout has it. It takes places and sizes only:
the icon, the card, the icons of the other notes, the view, and how the
card was placed in the last frame. It knows nothing of the list of notes.
There are three cases:

- **By its icon:** a card that is hovered or opened on a page without a
  margin, and the card of a new note.
- **Written in:** a card that the layout has placed, and that has to move
  to be written in.
- **Held:** a card being written whose icon isn't on the screen.

`lay_out` still places the cards that belong to the page. They scroll with
it, also past the edge of the window.

## What it promises, the most important first

1. The header and two lines of a card being written show.
2. The buttons of a card don't lie over its own icon, unless the reader
   put them there.
3. A card stays where the reader put it, but for 1 and 2.
4. A card stays on its side of the icon while it is typed in, and while
   the pages are still.
5. All of the card is in view.
6. The buttons of a card don't lie over the icon of another note, and then
   the rest of the card doesn't either.

A card goes below its icon, or above it if that keeps 5 and 6 better. It
is not moved sideways. While the pages scroll it only changes sides when
it has too little room, or when all of it fits below again.

## When not everything fits

- With too little room on both sides, the card is lower and its text
  scrolls, as now.
- With other icons both above and below, one of them is covered. So a
  click on a button of a card that shows on hover goes to the icon under
  the button, if there is one, also that of a new note. The reader may
  have aimed at the icon before the card came up. In a card that was
  opened, or that shows because of Show notes, the button is what the
  reader saw, and it works as usual.
- With Show notes on, cards on a page can cover the icons of other notes,
  as decided on 2026-12-09.

## The other parts of #482

- **A gap above the icon:** the text of a card by its icon only had the
  height of the last frame, so the card stayed low and its text scrolled
  after about four lines. Above the icon, it moved up for each line all
  the same. Let the card grow with its text, up to 200 points, above and
  below the icon. The height is measured with some slack, so the gap is
  still up to about a line more than below the icon.
  A card that the reader has moved to above its icon stops growing there.
- **The title bar:** an icon only opens its card where it shows.
- **Long notes at the end of a document:** `lay_out` puts a card on the
  page before when nothing by its icon is free. Look for the nearest free
  place on its own page first, above and below the other cards and at the
  top and the bottom. With none there, the card still goes to the page
  before: cards never overlap, and nothing can be scrolled to below the
  last page.

## Tests

Generated placements with a fixed seed, in core: cards by their icons near
other icons, also as the pages scroll, and the page that cards at the end
of a document are on. In the window: the click on an icon under Delete,
the card of a new note beside another note, the gap, and the title bar.
