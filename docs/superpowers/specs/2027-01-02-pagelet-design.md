# The pagelet in a file of its own

Move the code for the pagelet, the small floating preview of a page, out of
`app.rs` in the desktop app, and give it only what it needs. Nothing changes
for the reader. Approved on 2 January 2027.

## Problem

More than 500 lines in `app.rs` are about the pagelet: where it goes, how big it
is, dragging, resizing, fading, drawing, and its links. Most are methods of
the app, so they can use all of it, and it is hard to see what a change there
might affect.

## Design

- A new file, `pagelet.rs`, has the open pagelet (`PinPreview`) with the code
  that opens, places and draws it, and what only that code uses.
- To draw, it is given the size of the page, the image to show, the links,
  where the page view is, and a few facts about the window, such as whether the
  sidebar is open. The app finds the image, so the pagelet has no access
  to the store of page images.
- It reports a click on its close button or on a link. The app closes it, or
  follows the link in the next frame, as today.
- The app still decides when the pagelet opens and closes: from the sidebar,
  with the document, and when the pages get a new layout. The fields stay in
  the app too, as the existing tests read them.

## Not included

- No bug fixes. What is found on the way is reported separately.
- No change to what existing tests check, or to the shared crates.

## Checking

- All tests, and a comparison of everything painted in the desktop tests
  before and after.
- A comparison of the moved code with the old code, line by line.
