# Damaged state files: no annotation is lost to one bad row

Date: 2026-12-21. Agreed with the user in conversation; the details under
"Worked out here" were left to this spec. Part of #167 (the item "A
damaged highlight or pin still loses the whole state entry").

## Problem

A document's highlights, notes and pins live in one file,
`docs/<hash>.toml` in the state directory. One row in it that noido can't
read, from a hand edit, a sync gone wrong or a newer noido, costs all of
them: the document opens as new, and the first save replaces the file.

## What was found

In `crates/noido-state/src`, at 0ad58bcd:

- `lib.rs:592` `parse_entry` drops unreadable rows of `pages`, `back` and
  `forward` only. A bad row of `highlights`, `notes` or `pins` makes
  `read_entry` (`lib.rs:581`) give nothing.
- `writer.rs:41` a write replaces the file whatever it held. Nothing
  looks at it first.
- `lib.rs:282` an entry found by path is moved to the document's new
  hash, over whatever file is there: possibly the one that couldn't be
  read, which is why the search went by path.
- `lib.rs:473` `prune` deletes an old entry it can't read.
- `lib.rs:1051` a highlight whose end is not after its start, and a spot
  note without its text, are read and then left out without a word. The
  next save drops them.
- `lib.rs:584` what a newer noido wrote is worked out from the file as it
  stood, by pairing its rows with the rows that were read, in order
  (`unknown.rs:59`). With a row dropped the pairs would shift, and fields
  would land on the wrong highlight. A list whose rows were all dropped
  would count as a key this build doesn't know, and be written back,
  damage included. `pages` does that today.
- `lib.rs:581` a file that can't be read just now (no permission, a disk
  or network error, too many open files) counts as no entry. If it can be
  read again by the save, that replaces a healthy file.
- `gui-egui/src/app.rs:1512` an open document whose file changes takes its
  entry along to the new hash, over whatever is there. After
  `cp final.pdf draft.pdf` with the draft open that is the entry of
  final.pdf, with its annotations.

## Design

1. **Rows are dropped one by one.** Unreadable rows of `highlights`,
   `notes` and `pins` go the way of those of `pages`, `back` and
   `forward`; the rest of the entry loads.
2. **What a save or a move replaces is kept first if it may hold
   annotations that the new entry was made without.** A file is replaced
   without a copy only by its owner, the open document that last read it
   in full or wrote it, while it still holds what that read or wrote; or
   by an entry that has all the annotations in it, and every key at the
   top that this build doesn't know, with the same value: a newer noido
   may keep annotations there.
   A damaged file is always copied, as annotations in it may not have been
   read:
   - it is not UTF-8, or not TOML;
   - it is an entry of another `version`, or one refused for any other
     reason;
   - a row of `highlights`, `notes` or `pins` was dropped, including the
     two kinds above that are left out after reading;
   - it holds a number too big for a TOML table (over 64 bits), so what a
     newer noido wrote, its kinds of notes too, can't be carried over.

   So a healthy file is copied when it couldn't be read as its document
   opened, or was damaged then and has been mended since; and when it is
   from another document, or an older entry of the same one that it wasn't
   given. The `path` in an entry doesn't say which: after
   `cp final.pdf draft.pdf` the draft opens with final's entry, and may
   move back onto its own, which it has not seen.

   The copy is `<hash>.toml.damaged`, beside the file, byte for byte. If
   that name is taken by the same contents, or by an entry with all of the
   file's annotations, there is nothing to do; if by others, the copy is
   `<hash>.toml.damaged.2`, then `.3`. A copy is never overwritten or
   deleted by noido. A line on stderr says where a new copy is, and which
   case it was: the file "could not be read in full", or "holds
   annotations that the new entry lacks", whoever wrote them. The name is
   the same for a healthy file: one name to look for, beside the entry,
   and the line says why it is there.

   A file that can't be read at that moment can't be copied. It is itself
   moved to the first free of these names.
3. **`prune` keeps what it can't read**, whole or in part: also an entry
   whose highlights were all dropped, which looks like one without any.
   As it only removes entries read in full, it never needs a copy.

### Worked out here

- **The writer thread makes the copy, as part of the job that replaces
  the file.** It looks at what is on disk at that moment, so queued
  jobs can't get ahead of it: the first to touch the file sees the
  original text, and the later ones see what noido wrote. This is also
  why reading never copies or prints: `load`, `last_frame`,
  `find_by_path` and `prune` only read, and a document that is opened and
  never saved leaves its file as it was. The price is that each save of
  an entry reads and parses the file it replaces, on the writer's thread.
- **A page's turn or a history step needs no copy**, as today. They are
  cheap to make again, and a copy would tell the user to look at
  something that doesn't matter. The one exception is a page
  row with a number over 64 bits, by the rule above.
- **The writer remembers each file's owner**, for the clones of a store
  together. An open document is known by a number it gets when it is
  opened, not by its path or its hash. It owns the file it was given in
  full, and each file it writes; the owner goes along when the file moves.
  A file that an opening had to read and couldn't, or not all of, has no
  owner from then on: the one under the document's hash, and those looked
  through for its path. Only a missing file is no entry. Nothing is
  remembered over a restart: what a document hasn't read since is not its
  own. A save or a move that fails changes no owner, so the next is held
  by the same rule.
- **An owner is remembered with a hash of the bytes it read or wrote**, and
  owns the file only while those are what is on disk. The writer's memory
  is one process's, and on Linux each window is a process: what another
  noido, a sync or an editor put there is not the owner's. At the opening
  the hash is of the very text the document was given, so a save by another
  document that lands right after the read isn't taken for it. The writer
  hashes what it writes, and the old file as it is read for the copy, on
  its own thread. A move goes by the same check, for the file it moves and
  the one it replaces.
- **Accepted: between the check and the rename** another process can still
  put a file there, and it is then replaced without a copy. The new text
  is on disk by then, and the writing of a copy is not in the gap: after
  one, the file is read and judged again, until it holds what was just
  kept. What is left is the time from the last look, or from a move
  aside, to the rename: well under a millisecond, but two processes that
  save without pause do meet in it.
  Closing the gap takes a lock that every noido on the directory honours,
  and a sync or an editor would not.
- **A file that goes on changing is moved aside in the end.** Another
  process that saves without pause can land a save during each copy. After
  three copies the fourth round moves the file to the next free name, as
  one that can't be read: that takes along what is there by then, and the
  save goes ahead. One more copy would lose what lands during it, and a
  save that failed instead would go on failing. The move isn't made at
  once, as until the save is done there is no entry to find.
- **Two open documents on one entry** each copy what the other put there,
  as long as it has annotations that are neither in the new entry nor in
  an earlier copy. Saves in turn that change no annotation so make one
  copy of each side at most, and none if both were given the same; new
  annotations on both sides go on making copies. What a newer noido wrote
  is kept with the open document, not with the file.
- **A move** (`Job::Rename`) keeps the file it replaces, by the rule, and
  not the one it moves: a rename loses nothing, and the next save copies
  the file where it then is. Opening an edited document so leaves no copy
  of its own entry. A file that another open document owns is not moved,
  so that the other finds it again; nor is one that has changed since its
  owner knew it. One without an owner is moved, as a file that couldn't be
  read has none; so is one that another process put there after this
  document found nothing, and the save after it copies that. When nothing
  was moved the document is told to save, as after a failed save: it may
  have nothing new to save, and has no file under the new hash. That save
  goes by the rule. A reload with the same hash moves nothing.
- **If the file can't be kept, it is left alone.** That takes a copy that
  can't be written, or a file that can be neither read nor moved. The save
  fails like any failed save: it is printed once, the app keeps the state
  in memory and tries again. The failure is kept by open document, not by
  file: another one on the same entry neither takes it nor clears it with
  a save of its own. A move is skipped; the entry stays under the
  old hash, and the document is told to save, by the rule. Opening never
  waits for a copy and can't fail for one.
- **A file that can't be read doesn't hold the save up.** It may stay so,
  and every new annotation would go unsaved with only stderr to say so.
  The name it moves to is first taken with an empty file, made only if the
  name is free, as a rename would replace what is there.
- **The old file is kept once the new text is on disk**, in the temp file:
  a full disk then never leaves the entry without a file.
- **What a newer noido wrote** is worked out from the entry with its bad
  rows taken out, so fields stay on their own rows; a list left empty is
  taken out too, so it isn't written back. A dropped row therefore is in
  the copy only, never in the new file.
- **The copies are not entries.** `files_with` wants names that end in
  `.toml` after 64 hex digits, `is_temp` a `.tmp-<pid>`, and
  `is_legacy_window` two old endings. `.toml.damaged` and
  `.toml.damaged.2` match none of them.

## What the user sees

The document opens with everything that could be read. After the first
save, or a move onto a file with annotations of its own, there is a
`.toml.damaged` file beside its state file, and a line on stderr naming
it. Nothing in the window.

## Tests

Each in a temp directory, through `Store`:

- one bad row in each of the three lists drops only itself, and a list
  whose rows are all bad still loads the rest;
- the save after it copies the original text once; a second save makes no
  more; the new file has no trace of the bad row and reads in full;
- broken TOML, bytes that aren't UTF-8, another version and an entry
  refused for a bad field are copied before a save;
- a copy with other contents is kept and the new one is numbered; one
  with the same contents is reused;
- opening, `last_frame` and `prune` leave no copy; nor does a save over a
  bad page or history row;
- a damaged entry moved by path or by `rekey`, with saves queued behind,
  gives one copy of the original text, and none before the save; a
  damaged file that a move would replace is copied;
- a healthy file that can't be read when its document opens and can at
  the save, the move by path or by `rekey`, or the save after a move, is
  copied once; so is a damaged one mended in between;
- an entry with annotations that the document wasn't given is copied
  before a move replaces it, once, whatever its path, also when there is
  nothing to move; one without annotations isn't, nor one found by hash
  under an old path; a document that moves back and forth between the same
  contents makes no copy;
- with two documents open on one entry, neither moves or replaces the
  other's annotations without a copy, also with both saves queued; saves
  in turn with the same annotations make no more copies;
- with two stores on one directory, as two processes have, neither saves
  over the other's annotations without a copy, or moves the other's file;
  a file edited by hand while its document is open is copied, whether the
  document has written it or only read it;
- another document's save that lands while an entry is read, by hash or
  by path, is not lost;
- a save by another process that lands while a file is copied, or moved
  aside, before a save or a move is kept too; with one that lands during
  every copy, the save still goes ahead, and all are kept up to the move
  that ends it (these two run the writer's jobs directly);
- a failed save is told to the document that made it and to no other, also
  after the other has saved;
- a key at the top from a newer noido is copied before an entry without it,
  or with another value, replaces it; not when the new entry has it, and
  not for a list of this build's own that is there but empty;
- a file that stays unreadable is moved to a free name, past an earlier
  copy, and the save lands; it stays put if the new text can't be written;
- a copy that can't be made, or a file that can be neither read nor
  moved, leaves the file as it was, and the save is told as failed, each
  time;
- fields from a newer noido stay on their rows when a row before them is
  dropped;
- `prune` keeps an old entry it can't read, and one whose only highlight
  was dropped, and leaves the copies alone.

## Left out

- A message in the window: #4.
- Reading a copy back, or offering to: it is TOML, to be mended by hand.
- A list that isn't a list (`pins = 3`) still refuses the entry. It is
  copied like any other refused one.
- The lists of open and recent files: they hold no annotations.
- Merging the two sets when a document's entry moves onto another's:
  #379. The other's annotations are in the copy only.
- Two open documents with the same contents share one entry, and the last
  save wins, as today: also #379. The other's annotations are in a copy.
