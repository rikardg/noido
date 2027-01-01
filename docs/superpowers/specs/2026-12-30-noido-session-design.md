# A shared crate for what every noido app does with an open document

Date: 2026-12-30 · Status: agreed

## The problem

The Android app can read documents, but it has no highlights, notes, text
selection or search. The parts for them are in shared crates. What ties the
parts together is not: when to look for highlights again after a file has
changed, what Undo does meanwhile, what is saved and when. That is in
`app.rs` in the desktop app, mixed with drawing.

A second version of those rules for Android would have to get the same hard
cases right again, and the two would drift apart.

## Goals

- Highlights, notes, Undo, search, saving and the reading place work the
  same in both apps, from one implementation.
- The desktop uses each part as soon as it has moved, so there is never a
  second copy.
- Nothing changes for desktop readers.

It has failed if Android still needs rules of its own for Undo, moved text or
saving, or if the desktop has to go through copies of its own state to draw a
frame.

## Not included

- Zoom, turning and scrolling, which pages are on the screen, drawing pages,
  gestures, and how note cards look and where they go. Each app has its own.
- Watching the file for changes. The desktop does it; on Android the reader
  asks for a new version.
- Another format for saved state. The files stay as they are.
- Syncing notes (#446). But every change to a highlight or note goes through
  one place, where a change counter can be added.

## Approaches

1. **An object that the app calls** (chosen 2026-12-30). It has no thread of
   its own. Slow work is on the text thread and the saving thread that there
   are already. The desktop works like this today, so code can move in steps.
   Android has to put a lock around it.
2. **A session on a thread of its own**, with messages both ways. It suits
   Android, but the desktop reads highlights and page text in every frame.
   It would need copies of them, and much of `app.rs` would be rewritten.
3. **No shared session.** Android gets highlights soonest, but with the
   second version of the rules described above.

## The design

A new crate, `noido-session`, has a type `Session`: one open document,
without its pages on the screen. It depends on `noido-core`, `noido-render`
(for the text thread), `noido-state` and the engines. No egui type is in its
interface. `noido-render` brings in `epaint`, without fonts; that is accepted.

### What it holds

| Part | Today | In the session |
|---|---|---|
| The text thread and its answers | `search.rs` | all of it |
| Text of the pages in use | `texts.rs` | all, with a memory limit from the app |
| Search: query, hits, current hit | `search.rs` | all but the colours |
| Highlights, notes, Undo | `Annotations` in `noido-core`, used by `app.rs` | holds the `Annotations` |
| Finding them again | `anchor*`, `update_anchoring` in `app.rs` | all but what is done to cards and the selection |
| The note being written | `Draft` in `notes.rs` | target, text, colour and place; not its card |
| Saving | `Persistence` in `app.rs` | all |
| Which engine opens a file | twice, in `document.rs` and Android's `engine.rs` | one `AnyEngine` |

The app opens the document and gives the session the engine, the bytes, the
page transforms, the location map and the layout key. So where the bytes come
from is up to the app: a guarded mapping on the desktop, a plain mapping of
its own copy on Android.

The text thread opens the document once more. That is cheap if it has the same
engine and the same read of the file as the threads that draw: a PDF and a
layout are then shared. For a comic, the list of files in it is read again. So
the app gives the session the engine and the bytes that it draws with.

### Calls and threads

- `Session` is `Send` but not `Sync`: any thread may call it, one at a time.
  Android puts it in a `Mutex`.
- Two calls wait for the disk: opening, which reads the saved state, and
  `save_and_wait`. So does `Store::forget`, below. They go on the list of calls
  in `clippy.toml` that the window thread must not make unmarked. The other
  calls to a session never wait for the disk or for the text of a page. What
  isn't there yet is asked for, and the answer says so.
- **The wake callback** says that there may be something to take in. It comes
  from the text thread or the saving thread, never from a thread that is
  inside a call to the session. It may come when nothing has changed. It may
  also come while the app holds its lock, so it must only post a message: it
  must not call the session or wait for a lock.
- After a wake, the app calls `receive`, which takes in the answers and says
  what is new: page text, hits, places found for highlights, a failed save.
  Places found are put in by a second call, `apply_found`, because the desktop
  first notes where the open card is, so that it can keep it in view. An app
  without that need calls `update`, which does both.
- `update` also takes the time, and says how long until the next save is due,
  if one is. The app calls it again then. The session has no timer.

### Closing

Dropping a session closes it. It waits for nothing and saves nothing, so the
app calls `save_and_wait` first. Saves that are queued still reach the disk.
The text thread ends after the page it is reading, and a late wake may still
come: the app has to put up with one.

There is at most one session for a path. With two, each would save its own
highlights and notes, and the last to save would win. The desktop already
brings the open window forward instead of opening a second one. Android closes
the session before it replaces the copy, and opens one anew afterwards, also
if the new copy can't be opened and the old one is kept.

### Highlights, notes and Undo

- Adding, recolouring, resizing, removing and setting a note are calls with an
  `AnnotationId`. Each is one step of Undo, as now.
- The session looks for highlights again when a call makes it necessary. The
  app doesn't have to ask.
- One call gives all highlights and notes, in the order of the text: id,
  colour, note, quote, place in the text, page, and whether the text was found.
  Those that weren't have no page and come where they were before. So the app
  can show a note whose text is gone, and it doesn't seem deleted. Another call
  gives a single one by its id.
- `undo` and `redo` say whether something changed, there was nothing to do, or
  the step waits for a search under way. In the last case it is done in a
  later `apply_found`, which reports it.
- The app gives the text of the note being written on every change. It is
  looked for and saved with the others, but it is no step of Undo until it is
  finished. An app that is closed meanwhile has the note at the next start.

### A new version, or a new layout

One call replaces what the session reads, for one of three reasons:

- **Laid out anew**, for another text size or screen. Highlights keep their
  places, which are in the text and not on pages. A search is run again.
- **Edited.** The highlights are looked for in the new text.
- **Another document** was moved to the path. Its own state takes over. Only
  the desktop needs this, and it keeps the waiting that comes before it.

On Android the session is closed while a new copy replaces the old one.
Opening one anew is then enough: the saved state says which contents the
highlights were last looked for in, and they are looked for again if those
differ.

Page numbers in hits hold for one layout. For a list of results that outlives
it, each hit also has its place in the text.

### Saving

- The session saves everything in `DocState`. It fills in the highlights and
  notes itself. The app gives the rest, such as the view and the pins, and
  gets it back at the next opening. An app gives back unchanged what it has no
  use for, so that it isn't lost.
- A change is saved once nothing has changed for a moment, as now.
- `save_and_wait` saves what isn't saved, the note being written included, and
  waits until it is on disk. A save that is queued already is waited for too.
  If everything is on disk it returns at once. It is for `onStop` and for
  closing a window.
- It takes a time limit, and says how it went: saved, failed and why, or not
  done within the limit. In the last two cases it also says whether the reader
  would lose highlights, notes or other work of their own by closing now. A
  save that took too long goes on.
- An app that must not hold its lock that long calls `save`, lets go of the
  lock, and waits with `Store::flush_within`. `Store` can be used from any
  thread.
- The app says which folder the state is kept in (`Store::at`), and makes one
  `Store` for it.

### Which document it is

- State is found by the path first, then by the contents (#462). On Android
  the path is that of the copy in the app, which never changes.
- Opening a PDF, an EPUB or a comic hashes only the start and the end of the
  file. Only text files are hashed whole, and they are small. So there is no
  way to pass in a known hash. The function that chooses, `doc_key`, moves
  from the desktop to `noido-state`.
- `Store::forget(path)` removes what is saved for a document: its entry, and
  any that were kept aside for the same path.
  - It takes the path as it is and never looks at the file, which may be gone.
  - It comes after the saves that are queued, and waits until the removal is on
    disk. It takes a time limit and says whether it was done, so that Android
    knows when it can delete its own folder.
  - The session of the document has to be closed first. One that is still open
    would save the entry again.
  - Android also calls it at the start, for a removal that was cut short.
    Otherwise the notes would come back if the same file were added again, as
    noido would take it for a document that was moved.

### Selecting text and drawing highlights

These calls are for an app that has no page layout from `noido-core`. They
take a page and points on it, and give plain data for a whole page at a time.
Points and rectangles are in points of the page as it is shown, turned and
scaled, from its top left corner with y downwards, as page sizes and links are.

- the range between two points, on one page or several, and the word at a
  point, or near it, as a finger is less exact than a mouse;
- the text of a range, and its rectangles on a page;
- the highlights and notes on a page: id, colour, rectangles, and where the
  note icon goes;
- the rectangles of the hits on a page;
- the text of a whole page in reading order, with a rectangle for each line,
  for screen readers.

A point between lines or in a margin counts as the nearest text on the page.
Above the text of a column it is the start of that, and below it the end. A
point outside the page is the start or the end of the page. On a page without
text there is nothing to select. Once the text of a page is there, the calls
are quick enough to make at every move of a finger: they read nothing.

The height of a highlight on its page is known only when the text of that page
is there, so it is given by the calls for one page and not in the list of all
highlights.

A call that needs text that isn't there yet says which page is missing. The app
asks for that page, and is woken when its text has come. The calls don't ask by
themselves: they are also made while drawing, when nothing should change, and
only the app knows which pages are still on the screen. The desktop uses the
calls for highlights and hits for its own drawing.

### Memory

`release_memory` lets go of page text that the app doesn't need. The text thread
closes its own document once its work is done, and opens it again when there is
more to read. Counts, hits, highlights and Undo stay. The document that the app
draws from stays open. The caches of the engine are released by the app, as now.

### The reading place

The place is a point on a page and, in text that reflows, the first character
in view. The app gives both when the reader has moved, and chooses the point.
The desktop uses the middle of the view, as now. Android uses the top of the
screen, or the nearest point on a page if that falls between pages.

The app can ask for the place at any time: when it has opened the document,
and after it has laid the text out anew. The session gives one of two things:

- in the same layout, the very point it was given, so that the place doesn't
  creep a little each time;
- in another layout, the top of the line that has the character.

It says which, as the app may put them at different heights on the screen.

Zoom and the choice between turning and scrolling stay in the Android app. A
place saved by the reading-only app isn't moved along. Android hands over its
own once, right after the saved state is read, whatever the session says. If a
highlight was saved first, the session gives the top of page 1.

## Steps

Each is a pull request, with the desktop using what has moved.

1. The crate, with the text thread, page text, search and the engine choice.
   Mostly moved code. It comes first because highlights need the text thread,
   and `search.rs` has it.
2. Highlights, notes, Undo, finding them again, and the note being written.
3. Saving, with `save_and_wait` and `Store::forget`.
4. Selecting text and drawing highlights by plain data, and
   `release_memory`. From here on Android can have highlights and notes, and
   search as well.
5. The reading place.

Each step also checks that `just android-build` still works.

Moved code is in a commit of its own, without other changes, so that it can
be reviewed as moved.

The code is based on the branch `moved-text-edges`, which has #224.

## Other planned work

- **C7** (one plan for what to draw) and **C13** (splitting `show()`) come
  after this. Neither becomes unnecessary, but `app.rs` is smaller by then.
- **C4** (note cards): the logic of the note being written moves in step 2.
  The cards themselves are left.
- **C8** is done by #224.

## Tests

- The desktop tests of what moves stay as they are, and pass after each step.
  Tests of `search.rs` and `texts.rs` move with the code.
- In the new crate, with an engine made for tests:
  - a file that is edited while a note is being written, and while an Undo
    waits;
  - a new layout during a search for highlights;
  - `save_and_wait` with a note being written, with a disk that fails, with
    one that doesn't answer, and with nothing to save;
  - a document that is forgotten and added again has no notes, also when a save
    was queued and when its file is gone;
  - a highlight whose text is gone is in the list of all, and has its place
    back when the text is;
  - a place given in one layout comes back exactly, however many times;
  - state the app has no use for is saved unchanged;
  - `release_memory` during a search, then more of the same search.
- A random test makes changes, Undo, new versions, new layouts and saves in any
  order. After each, no highlight is on other words than its own, and a session
  opened from the disk has the same highlights and notes as the open one.
- The callback is tested from the lock's side: a call never wakes on its own
  thread.
