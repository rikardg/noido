# Settings and presets are read and written off the window's thread

Date: 2026-12-25. Issues #451 and #445.

## Why

A change of a setting or a preset is read, merged and written on the thread
that draws the windows, and on Linux so is the system theme read when it
changes. Normally that takes milliseconds, but nothing limits it, and on
macOS one slow disk then holds up every window. Besides, a save of
`settings.toml` drops what noido doesn't know in it.

## One owner for each file (#451)

`PresetsFeed` is already the presets as every window of the process has
them. It becomes `Feed`, made for either file, and the settings get one too.
A feed has what the windows show, the changes that aren't in the file, why
the last save failed, and a thread that alone reads and writes the file, one
thing at a time in the order asked. The window's thread only takes a lock
that is never held over a file access.

- **A change** is made in the feed at once, so every window of the process
  has it at once, and is queued. The feed's thread does the
  read-merge-write, a change at a time: two in quick succession, or in two
  windows, both land in order, and each writes only what the reader changed,
  so another noido's change stays.
- **A read** never undoes a change: what is read is shown with the changes
  not in the file made in it. So rereads need no "is something unsaved".
- **A failed save** is kept for this run and goes along with the next
  change. The open page says why, in every window. If the page was closed
  before the answer came, the window says it in a notice.
  A page that is open again by then says it instead.
- **Opening the settings page** drops changes from the page that had failed
  by then, as before, once the file is read; Show notes stays, and so does
  a change still on its way, whether it fails or not. The page opens at once
  and shows what is in the file a moment later.
- **A newer noido's file** blocks the page as before, and so does a damaged
  one now: one that isn't TOML or UTF-8, or that can't be read. It is left
  alone until the reader presses Replace. Its values are not used: the
  defaults are, or what was read before it was damaged. A change made then
  is kept for this run, and saved into the file once that can be read again.
  A missing file is made, and an empty one is written to: neither is damaged.
- **Show notes** is switched outside the page, so a notice says why it isn't
  saved: once for each reason, until a switch is saved.
- **Quitting**: wait for the writes and try once more what failed, for two
  seconds at most in all, then say on stderr what isn't saved. A document's
  first write is waited for as long as it takes; these are not, or a disk
  that hangs would keep noido open for a choice that is quickly made again.
  What is only read is never waited for. There is no question: it is no work
  of the reader's. The shell holds the feeds, as the last window may be
  closed by then.

This replaces the request that told the other windows of a save, and the
window's own base, unsaved mark and file. A change that fails to save is now
shown in the other windows of the process too, as with presets. The state
writer's approach is shared, not its code: that is about whole files handed
over as text, and about which document owns which.

**Reads.** Each is one small file, but can hang as a write can. They all
move with the feed: at start, on focus, as the page opens. A document that
opens, on its own thread, asks for a read of both and waits a second at most
for the two. Left
where they are, as no window is up yet: making the presets' folder and
starting its watch, and the first read of the theme.

**The theme on Linux** is read on a thread of its own when it changes, and
installed on the window's. macOS keeps reading it on the main thread, which
alone may ask for the scroller style. So does Windows, where nobody has
tried another. The same code runs in tests on every platform.

## What noido doesn't know stays (#445)

A change is made in the file's text with `toml_edit`: other keys, comments,
order and blank lines stay. It is in `Cargo.lock` already, for a build
script, and shares the parser of the `toml` crate, so it adds one crate to
what is compiled in. Doing this by hand would mean writing that crate.
`THIRD-PARTY.md` doesn't list crates.

- A setting that the reader changes is written; the comment on its line
  stays. Those missing are added, as now.
- The others are not touched, also where the value can't be used (wrong
  type, unknown name, out of range): it may be a newer noido's.
- A file that the reader has Replaced is written afresh. One that isn't TOML
  is left alone until then.

`presets.toml` keeps unknown keys, but loses comments and order. The same
step solves it: the change is worked out as now, and what differs is carried
into the text. A list written in one line (`presets = [{…}]`) is written
anew where it changes.
