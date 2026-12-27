# Opening files from a slow share: three small waits

Date: 2026-12-25. Three points of #395, left from
`2026-12-21-window-at-once-design.md`. Asked for as a task; the other two
points of the issue (every window reads all states, the sidebar's
thumbnails) stay there.

## Intent and why

The window comes before the document, so that a slow share holds nothing
up. Three things still do, or miss what they are for. None shows on a
local disk.

## Changes, all in gui-egui

1. **Many files opened at once (macOS).** The shell waits up to 100 ms
   for each file's real path, one after another on the main thread. It
   now starts all the lookups of what arrived together (Finder's opens
   and handed-over launches), and then waits for them until one deadline,
   100 ms after the last was started. A file whose path isn't there by
   then opens under the path as given and is settled later, as today. The
   order of the windows stays that of the files.

2. **A saved window place, when the real path comes late (macOS).** The
   place is looked up by the path as given, which may hold `..`; the saved
   states know real paths only. It is now looked up by that path with `.`
   and `..` folded, which asks no file system. After a folder that is a
   symbolic link, `..` leads elsewhere than the text says, so the folded
   path can name another file. It is therefore used for nothing but the
   window's place: which file is opened, its window's name in the shell,
   its notes and its watcher keep the path as given, then the real one.
   At worst a window opens where another document's was.

   A path that goes through a symbolic link is still missed. By the time
   the real path comes, the window is up: moving it in `Shell::resolved`
   would be a jump the reader sees, and undo a move the reader made. The
   window-at-once design rules that out ("no jump"), so it isn't done.

3. **The file watcher (all systems; the wait is macOS').** `Watcher::start`
   runs in the load, before the document shows, and `notify` asks for the
   watched folder's existence and real path. The watch is now set up on
   the `noido-watch` thread, which then owns it.
   - Nothing is missed: the file is stamped before it is read, as before,
     and stamped again once the watch is there, now on that thread. A
     change in between shows in the stamp, a later one gives an event.
     Until the watch is there, the poll doesn't run either: a share that
     doesn't answer the one doesn't answer the other.
   - Closing the window drops the only strong handle to the event
     channel, and waits for nothing. The thread finds the channel closed
     when it next gets to it, if need be after a set-up that hung, and
     takes the watch down itself.
   - A watch that can't be set up is told on stderr, as before, and the
     document is shown without one. The file is then only looked at every
     3 s, on that thread, until the window closes; the watch isn't tried
     again.

## Non-goals

An index of the states by path, the sidebar's thumbnails, and Linux' and
Windows' lookup of the real path before the window.

## Tests

- Three files arrive together and each lookup answers only once all three
  have begun: all windows have their real paths at once.
- Past the deadline, answers that are there are taken, and the others are
  left for later without a wait.
- A file opened by a path with `..` whose real path is late has its saved
  place; the load is still given the path as it was.
- With `..` after a linked folder, the file opened and its state are the
  real one's.
- `Watcher::start` returns while the set-up hangs; a write made meanwhile
  is reloaded. A watcher dropped while the set-up hangs returns, and its
  thread ends once the set-up does.
