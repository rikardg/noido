# State files are named after their documents

- Issue: #424, from the discussion of #230. Agreed with the user in chat.
- Builds on `2026-12-21-damaged-state-files-design.md` (#387) and
  `2026-12-23-newer-state-entries-design.md` (#380).
- Replaced in part by `2026-12-27-notes-by-path-design.md` (#462): the id is
  now that of the path. That replaces "Finding a file", "When a file is
  renamed", "The mark" and "A limit"; the form of the name stays.

## Why

`docs/` holds a file for each document, named by a 64-character hash: they
can't be told apart in a listing, and completing their names is a chore.

## The name

`<document>-<id>.toml`, e.g. `network-analysis-3f9ac1d2e4b7a605.toml`.

- `<document>`: the file name without its extension, composed (NFC, as
  macOS may hand it out decomposed). Letters, the marks on them and digits
  stay, each run of anything else becomes one `-`, none at the ends; at most
  40 characters.
  With nothing left, the name is `<id>.toml`.
- `<id>`: the first 16 characters of the hash's hex. 64 bits don't meet by
  accident, so the whole hash need not be stored.

## Finding a file

The id alone says which file is a document's; what comes before it is for
people. `docs/` is listed to find it, which reads no file. The file is
looked up when the writer gets to a job, not when the job is queued, as
another process may have renamed it since.

- The writer's bookkeeping (who knows what is in a file, what is pending,
  what failed) goes by the id.
- A name of 64 hex characters is an old one, with its first 16 as the id.
- If several files have the same id, one with a new name goes before one
  with an old name, then the newest: an older noido used alongside writes
  files with old names, which must not hide the notes in the new ones.
  The others are left alone, and pruned by the usual rule. The same goes
  for finding an edited document by its path.
- A file with the document's id is always the one used. Only without one that
  can be read is the document looked for by its path.
- A document that was found by its path moves the very file that was found,
  or none: with several files of one id, the first can be another document's.
- If `docs/` can't be listed there may be a file, so a save is held and
  tried again, as when a file can't be kept.

## When a file is renamed

- When its document is opened and the name isn't the one it would get now:
  the document was renamed, or the name is an old one. Not at a save: two
  open copies with the same contents share a file, and would rename it in
  turns. But an old name goes at a save too, right after it, or the file
  would go behind that of an earlier version with a new name, once the
  document has changed and is looked for by its path.
- When the contents change, as before: to the new id, and the document's
  name of now. A file already there with that id is replaced under the name
  it has, by the rules for what it holds; an old name goes here too. If there
  are several, the file that is moved is no older than the one it replaces,
  so that it goes first as that one did; if its time can't be set, it is
  moved all the same.

Best effort: a file that can't be renamed is used as it is. With several
files of one id, none is renamed: one may have the name. A document whose
file only gets another name has nothing to save again, and whoever knew all
that is in the file still does.

If the file that goes first can't be read, one behind it with the same id
is found by its path. It stays where it is: the document is saved anew over
the first, which is copied before.

## The mark

An entry says in `anchored_in` which contents its places are for. One from
before that key goes by its file's name, and only an old name has all of
the hash. So:

- An old name's file without the key gets it before it is renamed, also
  when the contents are the same: written again under the old name with the
  hash from there, and renamed after. A crash in between leaves a file that
  says the same, and on a full disk it keeps its old name, until it can be
  written. One that this build can't read keeps it too.
- A new name's file without the key isn't one that noido leaves. What its
  places are for isn't known (`""`): the highlights are looked for, and it
  says so when it moves.
- A mark is that of the contents an entry moves to if it begins with their
  id.

Only an old name costs a second read of the file, once. Any other file is
renamed without one.

## Approaches

- **An id at the end (chosen):** one listing for each lookup.
- **The document's name only:** two files called `paper.pdf` would clash.
- **An index of names beside the files:** one more file to keep in step.

## Not in this

Copies kept of damaged files have the name their file had. An older noido
doesn't find the new names, and starts such a document afresh.

A limit: if an older noido, used alongside, opens a document that was rebuilt
since, the file it starts has the hash of now, and is then the one that this
noido finds. The earlier notes stay on disk in their own file, but aren't
shown. This isn't guarded against, as it can't be told from two documents that
took turns at one path: the files are the same, and a guess would show one
document the other's notes, and move them to it.
