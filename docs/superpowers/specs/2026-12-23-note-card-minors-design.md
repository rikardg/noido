# Notes: what the card reviews left

Date: 2026-12-23. Settles the open items of the review lists #288, #366,
#367 and #369. The designs of 2026-12-07, 2026-12-09, 2026-12-10 and
2026-12-19 stand except for what this changes.

## Changes

1. **Undo keeps each card with its own note** (#288). An undo or redo is
   one change to one annotation, and the others keep their order. The
   two lists are paired by that order: index by index when they are as
   long, else from both ends around the one that came or went. Today
   they are matched by the text they are on, so two notes on the same
   text both get the first one's place and size.
2. **A card's hidden part is not there for the wheel** (#288, #366). A
   card is cut off at the pages' edge, but egui still counts all of it
   as lying over the sidebar or a scroll bar, which then doesn't scroll.
   While the pointer is outside the pages, a card lets it through,
   unless that card is being dragged.
3. **Margin cards keep clear of cards that hang on a page** (#367). With
   Show notes off, a card opened on a page without margin room hangs
   from its icon, or where it was moved. The layout now has it as a
   card that stays where it is, so the cards in the margin of a narrower
   page beside it go around it, as they do around a note being made.
   - This also holds for a margin card opened before it: that one moves.
     "A card shown later moves none already there" (2026-12-19) gives
     way here to "cards never overlap", since a hanging card has no
     other place to go.
   - It counts where it hangs, not where the window's top or bottom edge
     holds it: margin cards don't move while the reader scrolls. Known
     limit: once the page it hangs on is scrolled out of view, the card
     is gone with it, and the margin cards that went around it move to
     where they would be without it.
   - A peek on a page moves nothing.
4. **Several notes at one spot** (#369). Their icons lie on one another,
   so the one icon seen stands for all of them:
   - Show notes off: a click opens the newest; the next click closes it
     and opens the one before it; the click after the oldest closes that
     and leaves none open. One note works as today.
   - While one of them is open, the icon under the pointer peeks at no
     other.
   - Show notes on: a click hides every card of the spot that is shown,
     and shows them all once none is.
   - Icons count as one when they are drawn in the same place. One that
     sticks out from under another can be clicked by itself, as today.
   - Icons are painted, not widgets, and have no name for a screen
     reader. That doesn't change here.
5. **A click on a peeked card opens it** (#369), as the first design
   says: anywhere on the card but on its text and its controls, which do
   what they did. It does what a click on the card's own icon would,
   also for the older of two at one spot.
6. **A card isn't laid out over its own icon** (#369). On a page, the
   places right and left of the icon are moved to stay within the
   document's width, which can bring the card back over the icon. Such a
   place counts as taken; the last resort, below the cards in the way,
   never covers the icon.
7. **A margin takes cards only if their header fits** (#369). The least
   margin is 160 points, or as much as a margin card's buttons (× and
   Delete, on a row of their own) need at the interface's text size. It
   is 160 at the text sizes of the bundled themes, and more from about
   14.5 points. A margin narrower than that counts as no room: the cards
   go on the page.

## Left as it is

- **The resize grip and the scroll bar** (#369). Worked out from the
  code: the grip is 12 points square in the card's corner, and the text
  ends the menu's padding and the frame's line in from it. In the theme
  for GNOME that is 13 to 14 points sideways, so the two don't meet. On
  macOS it is 7 to 8: the grip takes the lowest 4 to 5 points of the
  bar, on the outer half of its width. Its two lines are drawn within 8
  points of the corner, beside the bar. The bar's thumb can still be
  taken at its lowest place, just above. Not clearly wrong, so not
  changed.
- A hanging card held in view at the window's bottom edge can cover its
  own icon: it is held there on purpose.

## Tests

- **Core:** undo and redo with two highlights on the same text, each
  with a note: of a colour, of a removal and of an added one; a card
  near the document's edge is clear of its icon; the least margin.
- **Harness:** the wheel over the sidebar where a card's hidden part
  lies under it; an opened hanging card and a margin card on pages of
  different widths; clicks through two notes at one spot, with Show
  notes off and on, with no peek in between; a click on a peeked card's
  body, on its text and on a colour; the header of a card in the
  narrowest margin at larger text sizes.
