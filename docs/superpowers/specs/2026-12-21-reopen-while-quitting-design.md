# A file handed to a quitting noido opens in a new one

Issue #259. macOS only.

## Problem

`noido file.pdf` hands the file to the app already running. If that app is
quitting, the file does not open: the launch says "the running noido did
not answer" and exits 1.

## What was found

Paths are under `crates/frontends/gui-egui/src/`.

The accept thread (`instance.rs`, `accept_loop` and `AppListener::serve`)
runs until the process ends, and nothing tells it that the app is
quitting. `Shell::shut_down` (`shell.rs:663`) saves and waits for the
writes, and never looks at the requests. By when the request comes:

| When | What happens to it |
| --- | --- |
| Taken in, still loading when quit starts | Goes in the open list, so a later start may restore it. The launch gets no answer. |
| Arrived, not yet taken in by `receive` (`shell.rs:728`) | Lost. |
| Arrives during or after `shut_down` | Accepted and queued for nobody. Lost. |
| Connected, not accepted when the process ends | Lost. |
| Connects after the process has ended | Works: the connect is refused, and `claim_app` takes over the socket file left behind. |

The launch waits until the process ends, which closes the connection, or
for 30 s (`ANSWER_TIMEOUT`). `ask` (`instance.rs`) returns the same `None`
for a closed connection and for silence, and `run` (`main.rs:271`) does
not try again.

A refused connect means the old process is gone, or at least past its
last write: the listener is closed only by the process ending, after
`shut_down` has waited for the writes.

## Design

The quitting app says so, and the launch waits for it to be gone before it
starts a new one.

**App.**

- A new answer, `Answer::Quitting`, `quitting` on the wire.
- `AppRequests` gets `quit()`. Under the queue's own lock it marks the app
  as quitting and answers `Quitting` to all that wait. A request arriving
  later is answered `Quitting` by the thread that read it. One lock for
  both, so none falls between.
- `Requests::send` calls `quit()` when the request is `Quit` (Ctrl-C, a
  termination signal, the quit key), before it is queued. The shell carries
  it out in the root's next pass, which takes in launches first: one for a
  file already open would be told that its window came forward, and the
  window would go with the app.
- `Shell::shut_down` calls `quit()` too, for a quit that comes straight from
  AppKit (the menu, the Dock, logging out), then answers `Quitting` to the
  launches waiting for a document still loading. The document stays in the
  open list, as now. `shut_down` runs twice on some quits; the second time
  there is nobody left to answer.

**Launch.**

- `ask` tells a closed connection from silence.
- `claim_app` with a request returns a new `AppClaim::Quitting` for the
  answer `quitting` and for a connection closed with no answer. The second
  covers a request the app had no time to answer, and one that crashed.
- `run` repeats `claim_app` every `START_POLL` (50 ms) while it gets that,
  for up to `QUIT_WAIT` (10 s). The wait counts from the first such claim,
  not from the launch: the file may have been loading for longer than that
  when the app quit. Once the old app is gone the claim is
  `First`, and the launch goes on as if none had been running. The loop is
  a function that takes the claim as a closure, as `await_app` does.
- `send`, used by `await_app` on a newly started app, treats `quitting` as
  no answer: `await_app` keeps asking, as it does now.
- A request too long to send is not retried.

So the new app starts only after the old process let go of its socket: the
two do not run side by side, and the new one reads finished state. Several
launches waiting at once are already handled: a started app that finds
another one running exits, and its launch hands over to that one.

An old launch reads `quitting` as no answer and fails as today. A new
launch on an old app sees the connection close, and tries again.

## What the user sees

- The file opens in a new noido, after a short wait, and the launch prints
  its usual line. The new app restores the windows open at the quit, if
  macOS is set to do that, as at any start.
- If the old app has not ended after 10 s: "noido is still quitting; try
  again", exit 1. Like every failed launch, it says so in a window too.
- If the app crashes on a file handed to it, the launch now starts a new
  app and tries that file once more before it fails.

## Tests

Each written first and seen to fail. None asserts how long anything takes.

- `instance`: a request waiting at `quit()` is answered `Quitting`, and so
  is one that arrives after.
- `instance`: `quitting` parses; `claim_app_at` returns `Quitting` for it
  and for a closed connection, but `Running(None)` for a silent app.
  `a_dropped_reply_leaves_the_sender_without_an_answer` changes to match.
- `instance`: an overlong request is not reported as `Quitting`.
- `shell`: `shut_down` answers a queued request and one whose document is
  loading, and keeps the loading one in the open list.
- `shell`: a launch for an open file, still waiting when a quit is asked
  for, is answered `Quitting` and not sent to the window.
- `main`: the loop asks again until the claim is `First`, stops at its
  limit, and counts from the first claim that says quitting. The loop is
  given its clock, so the tests wait for nothing.

By hand: `noido a.pdf`, Cmd+Q, and at once `noido b.pdf`. The same with
`noido a.pdf` again, and with `kill -INT` in place of Cmd+Q: each time the
file ends up open.

## Left out

- Documents opened from Finder while noido quits. They come as Apple
  events, with no launch to try again.
- noido.app started while the old one still holds the socket:
  `run_from_finder` (`main.rs:299`) finds an app running and exits quietly.
- Linux and Windows, which hand over per document (`claim`, `Serving`).

## Overlap

#137 edits `run_app` and the failed-open path in `shell.rs`. This changes
neither. It touches `Shell::shut_down`, `run` and the `match` in
`answered`, which #137 may be near.
