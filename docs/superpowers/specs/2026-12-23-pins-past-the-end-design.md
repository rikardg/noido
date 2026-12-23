# Pins and turned pages past the end of a shorter version

Date: 2026-12-23. Issue #396.

## Why

A document is reloaded as a version with fewer pages: a build that came
out short, or a file read while it was being written. The pins and turned
pages past the new end were dropped, and the state saved without them.
When the pages came back, they didn't. Opening a file while it was short
did the same.

The pins design (2026-11-09) asked for it: no pin may refer to a page that
is gone. That holds for what is shown, and no longer for what is kept.

Highlights, notes and Back entries past the end are kept already, and the
reading position is remembered until the pages are back.
The reader goes back to that position unless they moved meanwhile: a
scroll to another page, a jump, a zoom or another view mode of their own.
A window of another size, the sidebar, full screen and a turned page are
not moves, though they change the scale of a fit.
A move counts for good, also when the reader comes back to the page the
short version left them on. Only a version with more pages than the one
shown takes them back; if it is still too short, they see its last page,
and the position stays remembered. A version with as many pages or fewer
leaves them where they are.

## What changes

Pins and turned pages past the end are kept while the document is open,
and saved with it. They are not shown, and come back with the pages: at
the next reload, or the next time the file is opened, also after it was
opened and saved while it was short.

"Shown" is one rule, in one place for each:

- Pins: `Pins::pages` takes the page count and gives the pinned pages
  below it. It is the only list of pinned pages there is; everything else
  asks about a page the document has. The sidebar's own filter goes.
- Turned pages are looked up by page and never listed, so one past the end
  isn't asked for. Scale to fit leaves them out of its sizes already.

`retain_below`, which dropped them, goes from both.

## Choices

- **Pinning, unpinning and turning while short** touch only the page they
  are done on. Nothing removes all pins or turns all pages at once; if
  something does one day, it has to say what it means for those not shown.
- **Only pins past the end** look like no pins: the Pins tab says "No pins
  yet". Nothing says that some are waiting.
- **A pagelet** on a page that goes away closes, and stays closed when the
  page is back. Its place and width are kept, as when it is closed by hand.
- **Undo** covers highlights and notes, not pins or turns: unchanged.
- **Back and Forward** keep entries past the end and go to the last page
  for them: unchanged.
- **The state file** keeps its format. noido-state doesn't know how many
  pages a document has, so a pin past the end is a pin like any other: not
  damaged, not lost, and enough for `prune` to keep the file.
- **A document that is short for good** keeps the leftovers in its file, a
  few bytes each. An old file with only such pins is no longer pruned,
  since the pins may be wanted. They can only be unpinned once the pages
  are back.
- **Another document at the same path** can't be told from an edited one:
  its state is found by the path when no file has its hash. It took over
  the pins on the pages it has before, and does now. Those past its end
  are now kept too, unseen, and show if it grows that long. Where no state
  was taken over before, none is now.
- **Text that reflows** (EPUB, markdown) has pins on characters. A layout
  with fewer pages hides none of them; only text that is gone does, and
  the pin is back when there is a character at its place again. In a text
  that was rewritten that may be other words, as for a pin before the end.
  A pin on a page without text, and a turned page, go by the page's number
  in every layout. One with fewer pages used to drop them for good; now it
  hides them.

## Tests

- `Pins::pages` leaves out pages at or past the count, on fixed pages and
  in text, and the pins are still there for a higher count.
- In the window's harness: a reload to fewer pages shows no lost pin in
  the Pins tab and closes the pagelet; pins and turns are back after a
  reload to all pages, also with other pins changed in between.
- Through the state file: short, saved, opened short again, changed and
  saved, then opened whole.
- A page turned, and scale to fit switched, while short leave the turns
  past the end alone.
