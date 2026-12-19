# Notes: a card goes to the margin whether or not all are shown

Date: 2026-12-19. A small change, agreed with the user in conversation
after trying the cards. It revises `2026-12-09-notes-show-all-design.md`
and `2026-12-10-notes-cards-feedback-design.md`; everything there stands
except what this changes.

## Why

With Show notes off, a card opened by hand hung from its icon on the page
even with an empty margin beside it; only with Show notes on did cards go
to the margin. Where a card goes depended on a switch whose job is which
cards are shown, which wasn't what the user expected.

## Changes

1. **Show notes decides only which cards are shown**: on, every note's
   card (less the ones hidden by a click); off, only the cards opened by
   hand, and a peek.
2. **Where a shown card goes depends only on room.** Beside a page with
   margin room, every shown card is laid out in the margin, as with Show
   notes on: apart from the others, tied to its icon by a line, ignoring
   a stored position, not draggable, no `A`. Without room, a card opened
   with Show notes off hangs from its icon, or where it was moved, as in
   step 1; with Show notes on, the layout places it on the page, as now.
3. **A peek goes where the card would open**: in the margin when there is
   room, so a click to open it doesn't make it jump. This reverses the
   earlier call that a peek beside a margin hangs from its icon.
4. **A card shown later moves none already there.** A peek, and with
   Show notes off each card opened after another, is placed around the
   cards already shown. *(From the review.)*
5. **The way to a peek keeps it.** While the pointer is in the box
   spanning the icon and its peek, the peek stays, and other icons on the
   way don't take it over, so a peek across the page can be reached.
   *(From the review.)*

## Unchanged

- A note being made (its card being written for the first time) hangs
  from its icon, as now. As with Show notes on, it now joins the layout
  with Show notes off too: margin cards keep clear of it, and once
  writing starts it stays put on its page rather than held in view.
  *(From the review, the user agreeing.)*
- Shift+N, hiding a card by a click with Show notes on, resizing in the
  margin, and the placement on pages without room.

## Approaches

- **Placement by room only (chosen).** Show notes and placement are
  independent; the least surprising.
- Opening a card turns Show notes on: shows every note when one was
  asked for.
- Show the switch's state in the title bar: makes it visible but keeps
  placement tied to it.
