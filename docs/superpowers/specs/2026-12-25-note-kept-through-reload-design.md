# A note being written is kept through a reload

Date: 2026-12-25. Issue #460.

## Why

A card is drawn at its note's icon, and the icon where the page's text says.
A new version of the file starts without any text, so for some frames there is
no icon and no card. egui takes the focus from a field that isn't drawn, and
the next keys are shortcuts. A new note's card closes for good: its text was
written into the document to follow the text through the reload.

## What the reader sees

- The card being written **stays on the screen where it is**, in the same
  size, with the cursor, the selection and half-composed input as they were,
  until the highlights and notes have been looked for in the new text. Then
  it moves to its icon's new place. It moves before that only to stay where
  it can be written in: with its whole width in view, and with room for its
  buttons and two lines of text.
- **It has no place in view then** (its text is gone, its page is gone or
  can't be read, or the text is now further off): the card stays where it is
  until the reader is done with it, or its icon comes into view. The pages
  don't scroll to the text: the reader didn't ask to go anywhere.
- **Once the note is done** it is like any other. If its text is gone, it is
  kept and hidden, and is back when the text is. In EPUB and markdown that
  includes text that has only moved, as for all highlights and notes there
  (#447).
- Esc, ×, Delete, a click beside the card and emptying the text do what they
  always do, whether or not the new text has been read.

The same holds when the document is laid out anew by another preset while a
note is written: a preset can be changed in another window.

And it holds without a reload, when the window is resized, the sidebar opens
or closes, or the zoom, the arrangement of the pages or Show notes changes: a
card that has no place in view then stays on the screen until it has one, or
the reader is done with it. One that was in a margin goes to its page with the
others. The reader's own scrolling still takes a card out of view, and so does
going to another page, whatever that does to the scale and the scroll bars.
Starting to write changes no layout: the card stays under the pointer.

## How

**The draft stays a draft.** Nothing is written at the reload. A draft on an
annotation follows that one by its index, which neither a reload nor the
search changes. A new note has no annotation; its draft gets the quote, and
the marks for a place that is old or gone, and is sent to the text thread
after the annotations and taken off the answer again. When it is written, the
annotation has them. So it is one step to undo, and an empty note is never in
the list. The state file gets the draft written in, as now: a window closed
before the answer loses nothing, and the next opening looks for the text.

A new note's quote is asked for once, when the note is begun: the window
may lack the text of the pages beside it, and text that can't be read would
be asked for forever.

**The card is held** (`Cards::held`): the icon and the place it was last drawn
with, on the screen. Set before the pages' text goes (a reload, a new
layout) and before an answer from the text thread is taken in, if the card was
drawn in the last frame. Let go when no answer is waited for, the icon is
drawn, and the card would be in view there. A second reload before that
changes nothing. An answer that finds the note where it was holds nothing: a
card cut off by then was scrolled there by the reader.

- A field that has just got the focus has no draft until the next frame. A
  reload in between starts the draft. A card that was to be opened with the
  focus and wasn't drawn yet is held at its icon's place.
- The held card is drawn by the same code with the same ids; that is what
  keeps the cursor. The line to its icon is left out once the answer is
  there: it would point at nothing.
- A card out of view (scrolled away, or behind the settings) has no focus and
  isn't held, nor is one that was scrolled away and back: with nobody writing
  in it, Esc and a click beside it wouldn't close it. A held card is let go
  of when a page such as the settings opens over the document. If the text of
  one that isn't held turns out to be gone, no card would show it again: it is
  written then, and hidden as above.

**Undo** writes the draft, steps, and closes the cards, as now. If it has to
wait for the answer (EPUB and markdown), the field lets go of the focus at
once. A note begun after the press drops it, as any later change does, also
with nothing typed yet.

One case is left as it is: Undo brought a highlight back, a note is begun
before that is looked for, and its text turns out to be gone. The step is put
back, and the cards close, with what was typed kept.

**Nothing to do**: a file that is missing or can't be read for a moment gives
no new version, so the old text and the card stay.
