# Note cards in a file of their own

Move the code for the note cards out of `app.rs` in the desktop app, and give
it only what it needs. Nothing changes for the reader. Approved on 2 January
2027.

## Problem

About 1,400 lines in `app.rs` are about note cards: where they go, peeking,
dragging, resizing, and writing in them. They are methods of the app, so they
can use all of it, and it is hard to see what a change there might affect.

## Approaches

- Move the methods to another file, still as methods of the app. Less work,
  but they could still use everything.
- **Chosen:** move them to a struct that borrows only what the cards need.
- Also rewrite how the cards are placed. It could become simpler, but it might
  change how they behave.

## Design

- A new file, `note_cards.rs`, has the struct `NoteCards`. The app makes one
  for a call and drops it after. It borrows the cards, the document's session,
  the note icons and pages drawn in this frame, the page view and where it is
  scrolled to. It also knows whether notes are shown, and whether an open page
  (the settings, for example) covers the document.
- The methods move as they are, apart from how they reach these things.
- The fields stay in the app, as the existing tests read them.
- Also staying in the app: the Show notes setting, drawing the icons on the
  pages, and clearing the selection when its highlight is gone.

## Not included

- No bug fixes. What is found on the way is reported separately.
- No change to existing tests, or to the shared crates: unsaved note text is
  already handled in `noido-session`.

## Checking

- All tests, and a comparison of everything painted in the desktop tests
  before and after.
- A comparison of the moved methods with the old ones, line by line.
