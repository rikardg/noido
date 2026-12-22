# The window comes up before the document is open

Date: 2026-12-21. A small change to when the window appears, with one
consequence: a failed open is told in that window. Approved 2026-12-22.

## Intent and why

Opening a document over a slow share shows nothing at all for seconds:
4-6 s measured for a 197 MB PDF over SMB and a VPN, 8-9 s as the user
saw it, against 0.3 s for a local copy. The reader can't tell a slow
open from a launch that did nothing. The window should come at once and
say that the document is opening. This makes the wait visible; it does
not make it shorter.

## What the reader sees

- The window comes up at once, with the file's name in its title, at the
  place and size it will keep. If the document isn't there after 200 ms,
  the window says "Opening…" in its middle. A local file is there sooner,
  so it shows no text that flashes by.
- The document takes over the same window: no second window, no jump, no
  new focus. If the reader has moved or resized it meanwhile, it stays so.
- While it opens, the window can be moved, resized and closed, and the
  shortcuts for closing the window and quitting work. Closing it gives the
  open up. On macOS a document still opening when noido quits counts as
  open, as today.
- Opening the same file again meanwhile brings that window forward, and
  the document opens at the target asked for last.
- If the open fails, the same window says "Cannot open" and the reason, as
  the error window does today, with Close; Escape closes it too. Opening
  the file again from elsewhere tries again, in that window.
- Restored documents on macOS stay as they are: a window once loaded,
  skipped quietly if they fail (decided in
  `2026-11-21-error-window-design.md`). If the reader asks for one that is
  still loading, its window comes up then.

## Approaches

1. **A window that holds one of three things: opening, a document, or a
   failure** (proposed). The macOS shell already loads documents on a
   worker and only makes the window afterwards; it would make it before.
   Linux gets the same holder around its single window, and a worker.
   `NoidoApp` still always has a document.
2. Let `NoidoApp` run without a document. Everything in it that reads the
   page count or the renderer would need a case for "not yet", for the
   same result on screen.
3. A small separate "Opening…" window, replaced by the document's. Less to
   change, but two windows: a jump, a focus change, and a failure window
   on top.

## Change, all in gui-egui

- A `Pane` (new file): `Opening`, `Document(NoidoApp)` or `Failed(message)`.
  It draws the first and last itself; `Failed` uses the view in
  `failure.rs`. On Linux and Windows, where noido draws the title bar, it
  must offer moving and closing in these two states as well.
- **macOS, `shell.rs`**: `start_load` inserts the window as `Opening`
  unless the document is a restored one; `loaded` puts the document or the
  failure in it. `open_now` goes away: the file a launch names loads on a
  worker as well, so its failure no longer fails the app's start. A result
  for a window closed meanwhile is dropped.
- **Linux and Windows, `run` in `main.rs`**: `document::open` moves to a
  worker, and the window starts as `Opening`.
- **The window's place** comes from the state saved for the path, looked up
  before the load (`noido-state` gets a lookup of the frame by path; it
  reads only local files), else the last window's size as today. A file
  moved since it was last open is only recognised once loaded, so its
  window keeps the last window's size.

- **A busy share** (added 2026-12-22, after a window that took 58 s while
  Finder read the share for its thumbnails): on macOS nothing on the main
  thread asks the file system about a document for longer than 100 ms. The
  recent files are offered as saved, and a worker finds the ones that have
  gone. A file's real path is looked up on a thread; if it takes longer
  than that, the window comes up under the path as given. If the file then
  turns out to be open under another name, that window comes forward and
  the new one closes. The load is given the real path: its key, its
  watcher and its links used to look it up again, once each. The system's
  file watching still looks up the folder.

## Launches from a terminal

- Answers, messages and exit status stay as they are: a handed-over launch
  is told once the document is open or has failed, and a failure is exit
  status 1 with the reason on stderr.
- Before that answer comes one saying that the file is opening, with the
  app's pid, once its window is up: the launch brings noido forward then
  (macOS lets no app do that itself), and not again when the document is
  there. A launch whose wait ends first says that the file is still
  opening, with no window of its own.
- A failure is shown once. When the running macOS app has shown it, the
  launching process no longer puts up its own error window as well.
- An open given up by closing the window is answered as a failure, "closed
  before it was open".

## Issues it touches

- #137: covered for files that fail to open, from a link or at the app's
  start. A link that names no local file has no document window, so that
  part stays.
- #260 (`launch_in_bundle` errors): unchanged.
- #259, finished on a branch of its own, also changes `start_load`'s
  waiting launches, `shut_down` and the launch code in `main.rs`. This
  change should be built on it.

## Non-goals

- A faster open, progress in percent, or cancelling the read itself: a
  closed window's worker runs until its read returns.
- A Try again button.
- Linux and Windows: finding the file's real path, which tells whether
  another noido has it open, still comes before the window.

## Tests

Through the headless harness and the shell's held worker, failing first:

- Opening a file inserts a window before the load runs; the finished load
  puts the document in the same window, without a new one.
- "Opening…" is not drawn before 200 ms and is drawn after (egui's clock,
  not the wall clock).
- A failed load leaves the window up with the reason; opening the file
  again starts a new load in it.
- Closing an opening window drops the result and answers whoever waits.
- A second open while loading brings the window forward and its target
  wins.
- A restored document gets no window until loaded, and none if it fails; one
  asked for while loading gets its window.
- The window opens with the frame saved for the path.
- A failure the app has shown is not shown again by the launch.

By hand: the SMB file above on macOS (window well under a second), and on
Linux the title bar, moving and closing while it opens.
