# Notes: cards after trying them — scrolling, placing, icons

Date: 2026-12-10. A small change, agreed with the user in conversation
after trying show-all (`2026-12-09-notes-show-all-design.md`). Everything
there stands except what this changes.

## Why

Trying the cards by hand: the wheel stopped scrolling the document over a
card; undoing a move was undiscoverable; there was no visible way back to
automatic placement; and note icons were too small and vanished on a
highlight's colour.

## Changes

1. **The wheel over a card** scrolls the document, unless the card's text
   is long enough to scroll, when it scrolls the text. *(Our call, agreed.)*
2. **Moving and resizing are not undo steps.** An undo or redo of anything
   else keeps every note's card where it is and its size (matched by the
   note's place and kind), so a later undo doesn't move cards back.
3. **An `A` button** in every card's header (with Show notes on or off),
   except a card in the margin: highlighted while the card is placed
   automatically (no stored position and no stored size); moving or
   resizing it turns the highlight off; clicking it clears both, putting
   the card back in its automatic place and size.
4. **Margin cards are always placed automatically**: while a page has
   margin room, its cards ignore a stored position, can't be dragged
   (their header doesn't move them), and show no `A`. They can be resized.
   On a page without room, a card keeps the position it was moved to.
5. **Icons**: about 22 points (from 16), with a thin black outline, so
   they show on a highlight. Tuned by eye.

## From the show-all review, as the user chose

- Fix now: M6 (no longer reachable: margin cards can't be dragged; a test
  pins that), M7 (Shift+N in another window resets that window's hidden
  and hand-opened cards too), M10 (a test for Esc on a laid-out card).
- Backlog: M8 (a card near the document's edge can cover its own icon).
- Dropped: M9.

## Approaches

Only one sensible way for each: the wheel is routed in the window; the
undo keeps card fields in core's `Annotations`, where the history lives;
the `A` button and margin rules are the window's; the layout core is
unchanged except for exposing its margin-room rule.

## Tests

Core: a card change records no undo step; undo and redo keep card fields.
Harness: wheel over a short card scrolls the document; over a long one
scrolls its text; `A` highlighted, cleared by a move, and clicking it puts
the card back; a margin card has no `A` and doesn't move when dragged; a
moved on-page card keeps its place and goes to the margin when there is
room, back to its place when there isn't; icon size; Esc hides a
laid-out card; a settings change from another window resets the cards.
