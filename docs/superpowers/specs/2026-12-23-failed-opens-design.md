# A document that can't be opened says so in a window

Date: 2026-12-23. Issues #137 and #260. What is left of them after the
window that comes up before its document (`2026-12-21-window-at-once-design.md`,
#399).

## What each way in does today

"Its window" is the one that says "Opening…" and then "Cannot open" with
the reason. The reason goes to stderr as well.

| Way in | A file that can't be opened | Something else wrong |
| --- | --- | --- |
| Finder, `open -a` (macOS) | its window | a link that names no local file (`https://…`): **stderr only** |
| A `noido:` link clicked (macOS) | its window | a malformed link: **stderr only** |
| A launch into the running app (macOS) | its window; the launch prints it and exits 1 | the app doesn't answer, or is still quitting: the launch's own error window |
| A launch that starts the app (macOS) | the same | noido can't be started: the launch's own window; if it was macOS that wouldn't start noido.app, **5 s later and without the reason** |
| The same with `--foreground` | its window; exit 1 when the app ends | no event loop can be made: stderr, with **a second, confusing line** (winit makes one per process); the first window or its graphics can't: **nothing at all, and exit 0**, as eframe keeps that to itself |
| A launch on Linux and Windows | its window; exit 1 when it closes | no event loop, window or graphics: stderr, with the same second line |
| An argument that is a malformed link | – | the launch's own window, before any event loop; exit 1 |
| Restored at the start (macOS) | skipped, stderr only: decided in `2026-11-21-error-window-design.md` | – |
| The Open panel, a recent file (macOS) | its window | – |
| The Open dialog, a recent file, elsewhere | the window of the process started for it | that process can't be started (noido was replaced or removed while it ran): **nothing at all** |

A failed file is not in the recent files: it is noted once it is open. Nor
is it in the list reopened at the next start.

What is still silent, or as good as, is in bold.

## What changes

1. **A link the macOS app can't read gets a window** in the app: "Cannot
   open" and the reason, as for a file, with Close. It has no document to
   wait for, so it is small, and titled "noido". The same link again brings
   that window forward; another link gets one of its own. A document
   restored at the start stays behind it, and the Open panel doesn't come up
   as well. It closes as any window does, and leaves nothing behind: no
   recent file, no window place, nothing to reopen.
2. **noido.app that macOS won't start**: the launch says so at once, with
   the reason macOS gives, in the window it has today for an app that
   didn't answer.
3. **No window at all**: the launch doesn't try another one to say it in.
   Stderr has one line, and the exit status is 1. On macOS noido sees that
   the event loop has ended without the app ever having come up; the reason
   isn't to be had there.
4. **Elsewhere, a noido that can't be started for a picked or recent file**
   is said over the window that asked: "Cannot open", the reason, Close.

Messages and exit statuses of launches stay as they are, but for the reason
in 2.

## Code

- `shell.rs`: `receive` hands a rejected argument to a function that prints
  it and puts up the window. The window is kept under the link's text where
  others have a path. A link has a scheme and a real path starts with `/`,
  so they can't be mistaken for each other.
- `pane.rs`: a pane can start out failed.
- `main.rs`: `LaunchError` gets a case for "no window can be made", which
  only stderr is told; `await_app` hears why the app didn't start.
- `failure.rs` keeps two jobs: the view that every "Cannot open" draws, and
  the window of a launch with no app behind it (a malformed argument, an app
  that doesn't answer or start). It is no longer called once an event loop
  has been made. For 4 it gets a notice over a document's window, as the
  question about unsaved changes is. None of what it had is dead.

## Not in this change

- Restored documents that fail stay quiet.
- Documents opened from Finder while noido quits are lost, as decided in
  `2026-12-21-reopen-while-quitting-design.md`.
- The recent list itself: choosing a file there moves it to the front
  before it is opened, so one that fails stays, at the front.
- macOS saying that it can't start noido.app when Finder is what starts it
  is Finder's to do.

## Tests

- A malformed link puts up one window that has failed, with the reason; the
  same link again comes forward; another gets its own.
- It isn't in the open documents or the recent files, and it closes.
- A malformed link that starts the app keeps the Open panel away and stays
  in front of restored documents.
- A launch whose app macOS wouldn't start fails at once, with the reason.
- With no window to be had, the error window isn't tried. An app that never
  came up is such a launch.
- A noido that can't be started is said over the window, which takes no
  keys meanwhile; Escape and Close take it away.

By hand, on macOS: `open 'noido://example.com/x.pdf'`, with noido running
and not.
