# Tell highlights apart by id, and keep Undo when a PDF changes

Date: 2026-12-27 · Status: agreed

## The problem

The window knows a highlight or note by its place in the list. When one is
deleted, every place kept anywhere (open cards, the card being dragged, the
draft, the highlight being edited) has to be moved down by one. Forgetting
one of them has deleted the wrong highlight before. After Undo, the places
can't be trusted at all, so all cards are closed.

The list already has an id for each highlight, for the steps of Undo. Only
the list itself uses it.

Undo also differs between kinds of documents. When an EPUB or a markdown
file changes, its steps are kept. When a PDF changes and its highlights are
looked for again, they are dropped.

## The change

1. **Ids in the window.** `noido-core` gets a public type for the id,
   `AnnotationId`, with no way to make one from a number. The list is
   looked up and changed by id. `Cards` and `select::State` keep ids. A note
   that isn't in the list yet is a case of its own instead of a special
   number. What moves places down goes away: `Cards::removed`, `Cards::gone`,
   `State::removed`, the frames that stopped drawing cards after a removal,
   and the separate keys of the cards. The window forgets what is gone in one
   place.
2. **An id is never used again in a window.** Taking over another list, as
   after a reload that finds other notes, goes on counting where the old
   list was. A card can't come to show another document's note. Undo starts
   afresh then, as now.
3. **Undo for PDFs as for EPUBs.** The steps are kept when the highlights
   have been looked for. What the steps would bring back is looked for at
   the same time, by its quote. If its text is gone, Undo passes over the
   step and keeps it. An Undo pressed during the search waits for it. The
   two ways of undoing in `Annotations` become one.

Nothing changes in what is saved. Ids that are saved are for syncing notes,
later.

## What the reader sees

- After Undo or Redo, the cards of notes that are still there stay as they
  were, open or hidden. Now the open ones close and the hidden ones show.
- Undo works on after an open PDF has changed.

## Steps

1. The ids, with what they replace (1 and 2).
2. Undo for PDFs (3).

## Tests

- Deleting a note before others leaves the open cards, the draft, a drag and
  the edited highlight with their own notes: also when it is undone.
- A list taken over shares no id with the one before it.
- In a PDF that changes: a deletion, a new highlight, a colour and a resize
  are undone and redone where the text is now; a step whose text is gone is
  passed over, and taken once the text is back.
