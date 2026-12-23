# A save that fails at quit is tried again, and said

Date: 2026-12-23. The first two items of issue #380.

## Why

A document's notes, highlights and reading place are saved a moment after
they change, on a thread of their own, and a save that fails is tried
again. Two holes:

- If the save made at quit fails, because the disk is full for example,
  noido quits anyway. The newest notes are lost and nothing is said, but
  for a line on stderr that nobody sees.
- noido finds out about a failed save at the window's next pass, up to two
  seconds later, and only then does the time to the next try begin.

## What changes

**A failed save wakes its window**, from the thread that writes. The next
try comes the usual two seconds after that. A window that isn't drawn
(minimized, or hidden) tries again when it is, or when it is closed.

**At quit** noido saves every document and waits for the writes, as
before. What failed is saved once more. If that fails too, and notes,
highlights, pins or page turns would be lost, noido doesn't quit but asks:

> **Quit anyway?**
>
> The latest changes to “report.pdf” couldn't be saved: the disk is full.
>
> They are lost if noido quits now.
>
> [Cancel] [Quit anyway]

Cancel has the keyboard's focus; Escape and a click beside the question
mean Cancel. After Cancel everything goes on, and the save is tried again
every two seconds as always. "Quit anyway" quits, after a last try that
is waited for two seconds at most. Without anything of that kind to lose,
noido quits, and says on stderr what isn't saved.

**Closing one window** asks the same way, with "Close anyway?", since the
loss is the same.

## Choices

- **What is worth a question**: the reader's own work on the document. Its
  notes with their text, colour, place and size, highlights, pins and the
  pages turned, one or all, are compared with what was last on disk for it:
  what the last write to land had, or what was read when it opened. A write
  that failed, or that the disk hasn't answered, doesn't count. A document
  never saved has nothing on disk; what was added and taken away again is no
  loss, and something on disk that was taken away is one. The reading place,
  the zoom, the sidebar and the window can be had again by looking. Scale to
  fit is among those: it is a way to show the document, saved apart from
  the turns. "The disk does not answer" goes by the same rule.
- **Several documents**: one question, which names each one that has such a
  loss and why, five at most and then how many more.
- **Which window asks**: the one with the focus if its document is one of
  those, else the first of them. It comes forward, out of the Dock too. A
  document that can fail to be saved has a window, so there always is one.
- **macOS doesn't let an app come in front by itself**, and a window that is
  hidden or minimized can't be given the focus. A quit from the Dock, with
  noido hidden or behind another app, would then seem to do nothing. So
  noido shows itself again if it is hidden, brings the window out of the
  Dock, asks for the focus, and has its Dock icon bounce until it is in
  front.
- **One question at a time.** Quitting again while it is open tries the
  saves again, and quits if they land. If not, the new question takes the
  old one's place. A save that fails in the background never asks.
- **While it asks**, the document behind doesn't take keys, as with the
  settings page. Quit and Close window still work.
- **Launches** that hand a file over are turned away from the moment a
  quit is asked for, as before, and are taken in again once noido asks.
- **A save that hangs** is not one that failed. Quitting waits for the
  first save as long as before. The second try is waited for two seconds
  at most, and then counts as failed ("the disk does not answer"). Closing
  a window among others waits one second at most for its first save, and
  then closes as before: a hung disk must not freeze the other windows.
  Once noido quits with something unsaved, no document's write is waited
  for any more, not even as the store is dropped. The list of open
  documents, written last, is: two seconds at most.
- **Settings, the recent files and the list of open documents** are small,
  and the reader can set them again: a message, as before, and no question.

## Where a quit comes from

- **noido's own Quit and Close window, the window's close button**: asks.
- **macOS: ⌘Q, the app menu, the Dock, another app's quit event** go to
  AppKit's `terminate:`, which asks winit's app delegate
  `applicationShouldTerminate:`. noido adds that method, as it adds two
  others. It saves, trying twice; if none of the reader's work would be lost
  the app terminates as before. If not, it answers "cancel" and the shell
  asks, after one more try; after two if macOS asked in the middle of a
  frame, when nothing could be saved yet.
- **macOS: logout, restart, shutdown** come the same way, with the reason
  in the quit event (`kAEQuitReason`): `kAEReallyLogOut`, `kAERestart` or
  `kAEShutDown`. Its fourth value, `kAEQuitAll`, isn't the end of the session
  and is treated as ⌘Q. At the end of one noido doesn't ask: "cancel"
  would stop the logout, and a question nobody answers would hold it up.
  It saves, tries once more, says on stderr what is lost, and quits.
- **Ctrl-C and SIGTERM** can't be told apart, and SIGTERM is how a Linux
  session ends. noido doesn't ask: the same as for a logout.
- **The root window closed or the app ended by the system** without any of
  these: `on_exit` saves, tries once more and says so on stderr. There is
  no window left to ask in.
- **Windows: logout** ends the process without telling noido (winit has no
  event for it). Unchanged: what was saved up to then is kept.

Not covered by tests, since AppKit decides it: that the delegate method is
called for each of the ways above, that the reason is in the event at a
logout, and that a minimized window or a hidden app comes forward. What
noido does with the answer and the reason, and what it asks of the window,
is tested.

## Tests

In noido-state: a failed write wakes, one that lands doesn't; the reason
is kept until a write lands. For each kind of change whether it is work
lost, against what landed, not what was handed over.

In the windows' harnesses, with a file where the store's folder belongs so
that every save fails:

- The question comes, for one window and for several; its text; Cancel,
  Escape and "Quit anyway"; Tab and Enter from the start press Cancel.
- With only the place unsaved: no question, for a quit, a close and a quit
  from macOS. Of several documents only those with a loss are named.
- The app is shown before the window is given the focus, and the Dock icon
  bounces.
- The list of open documents is written though a save before it hung.
- After Cancel a later save lands, and the next quit quits.
- The way cleared between the two tries: no question.
- A signal, `on_exit` and a logout never ask.
- The document behind takes no keys, and one question replaces another.
