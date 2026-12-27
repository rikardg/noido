# A document's notes go by its path, then by its contents

- Issue: #462; fixes #461. Agreed with the user, but for "Not settled" at the end.
- Changes `2026-12-23-state-file-names-design.md` (#424) and the base rule of
  `2026-10-25-view-state-design.md` (contents first, then path).

## Rules

1. The path is known: the file keeps the notes of that path, whatever is in it.
2. The path is new, the contents are known: the document starts with a copy of
   the notes, and the two are separate from then on. That holds for a file
   that was moved as for one that was copied.
3. Neither is known: a new document.

Exception to 1: the contents changed, and they are exactly those of another
document with notes whose own path is gone. That file was moved here. It brings its notes;
those of the replaced document are kept aside (shown by #463, later). A path
that had the same contents before is a case of its own: see "An edit taken
back".

"Notes" is all that is kept for a document, reading place and window included.

## The state file

`<document>-<id>.toml` as now, but the id is 16 hex of the hash of the
canonical path, not of the contents. So:

- Looking up a known path lists `docs/` and reads one file. No index.
- A rebuild no longer moves the state file: `rekey` only changes what the
  entry says of the contents.
- Copies have a file each.

The entry says what the contents are (`contents`, the whole hash) and what
they were before (`before`, the last 200, newest first, 16 hex of each).
`anchored_in` stays: it is what the places are for.

## Finding by contents

Only when the path is unknown, or its contents changed since: every entry is
read (about 5 ms for 200). In order:

1. entries with these contents now, whose path is gone and that weren't
   followed before (see below);
2. other entries with these contents now;
3. entries that had them before (`paper.pdf` renamed to `paper-old.pdf`, and a
   new `paper.pdf` built and opened first).

The latest saved goes first in each. If the one found by 1 may as well be
another document, which has the same contents, is still there and has all its
notes, the new one starts with the notes of that. For the exception to rule 1
only the first kind counts. Empty files aren't looked for by contents.

An open window looks for a moved document at every new version of its file. It
waits for the saves under way only if one of them, or an entry on disk, is for
these contents: a save that hangs doesn't hold up an ordinary rebuild.

**Gone** is "not found" from the system. It is asked only for paths of entries
whose contents match, off the window's thread and with a time limit; no answer
in time counts as not gone, as a share may be slow.

**The old entry stays** when a file was moved, marked as followed. So nothing
is lost when the file was only on a disk that isn't mounted, and a new
`paper.pdf` built where the old one was has its notes. If a document has only
a place and no notes, the usual pruning removes it in time.

The mark comes before the first save under the new path. It names the path, and
says which of the moves to that path it was (`followed_move`). The entry of the
path counts them (`moves`). If it counts fewer, noido crashed in between or that
save failed, and the notes are looked for again. If not, they were brought, and
never come from the old entry again. What a failed save leaves undone (the mark,
and keeping the replaced notes aside) is done with the next one.

## An edit taken back

`a.md` has notes, and so had a copy of it that is gone now. `a.md` is edited,
gets another note, and the edit is taken back (undo, `git checkout`). Its
contents are then those of the copy again, but nothing was moved. noido can't
see that; it knows only that `a.md` had these contents before. The path then:

- keeps its notes if they include all those of the copy;
- takes the notes of the copy if they include all its own and more: `a.pdf` was
  renamed to `b.pdf` and got more notes there, a new `a.pdf` was built, and
  `b.pdf` was moved back over it;
- otherwise keeps those of the two that were saved last. The others stay on
  disk, but no document shows them until #463.

A highlight or note with a quote is the same one wherever it is in the text.

## While the document is open

A reload goes by the same rules: the path keeps its notes, unless another known
document was moved there. Then the window takes that one's notes and place,
after its own were saved and kept aside. It looks once more after that save, as
a note that wasn't saved yet can make it an edit taken back. Undo starts afresh.
They also come with a later version if the window never showed the one that was
moved there, unless the file is back to what the window shows.

A renamed document that is opened is saved under its new path at once, also
if nothing is changed.

## Entries from before

A file whose name has an id of contents, old or new form, is found by the
`path` in it, or by its contents, and gets the new name. Nothing more is done
for them.

An older noido that is used in between gives the file a name by contents again,
and leaves the keys that it doesn't know as they were. Such a file is found in
the same way, and its name says what the contents are. Of two files for one
path, the one for the contents at hand is used; the path counts as gone for the
other, so its notes come back with its contents.

## Not in this

- Merging two sets of notes (#379): a copy over an open file no longer
  overwrites the other's notes, so nothing is lost without it.
- Finding a file that was renamed and edited at once. One that is renamed,
  edited unopened and renamed back has the notes of its first name.
- Other devices (#446).

## Not settled

Found while building. In each case the choice is the one that loses nothing.

- **An edit taken back** can look like a document moved back; see above. Notes
  can be hidden in two cases: each of the two has notes that the other lacks, or
  the document was saved with more than 200 other versions in between. A note
  that was removed can come back in one case: a deleted copy still had it, and
  all the others.
- **Moved, but the old name isn't free.** noido takes a file for moved only if
  nothing has its old name when noido looks. Otherwise the path keeps its own
  notes. That can happen after a move from one disk to another, which is a copy
  and then a delete; when two files swap names; and when `final.pdf` is built
  again before the one moved to `draft.pdf` is opened. The other way round, a
  file copied from a disk that is no longer connected counts as moved: it brings
  its notes, and those of the path are put aside.
- **Moved or copied.** `a.pdf` had a copy, `b.pdf`, that is gone. A new `c.pdf`
  with the same contents may be either. It starts with the notes of `a.pdf` if
  they include all those of `b.pdf`, and else with those of `b.pdf`.
- **Renamed and renamed back.** `a.pdf` becomes `b.pdf`, gets more notes there,
  and becomes `a.pdf` again. By rule 1 the old notes of `a.pdf` would come back
  without the new ones. The entry of `a.pdf` says that `b.pdf` followed it, so
  the notes come from `b.pdf` if that is gone. Not if `b.pdf` was never edited,
  and `a.pdf` was saved after it and has notes that it lacks.
  If the entry of `a.pdf` can never be updated to say so, the old notes do come
  back; the newer ones stay on disk.
- **Notes kept aside can be found by contents.** `draft.pdf` becomes
  `draft-old.pdf`, and `final.pdf` becomes `draft.pdf`, which is opened first.
  The notes of the old draft are then kept aside, and `draft-old.pdf` could not
  find them. So what is kept aside is an entry like any other in `docs/`, marked
  as replaced: only its contents lead to it, and its path counts as gone. It
  also comes back if the old draft is moved to its old name again, and is then
  kept in one place only.
- **"With notes"** in the exception means highlights, notes, pins or turned
  pages, or something that a newer noido wrote. A document with only a reading
  place doesn't push notes aside.
- **"Gone"** also covers an old path that now leads to the document being
  opened: a file renamed by case only on a disk that ignores case, or one that
  left a link behind. The time limit is one second. Any other error than "not
  found" counts as not gone.
- **An open window that can't save.** Before it takes over the notes of another
  document its own have to be on disk. If they can't be saved within a few
  seconds, the path keeps its notes.
- **An older noido open at the same time.** When both save the same document,
  each writes a file of its own. The next start shows the notes in the newer
  noido's; the older one's stay on disk.
- **A state file that can't be read.** The notes are looked for as for a new
  path, but nothing is written until the reader changes something. The file is
  then copied first, as before.
