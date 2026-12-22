# A PDF's key is sampled, as a ZIP's is

- Date: 2026-12-20.
- From: profiling a cold open over SMB (a 131 MB PDF, 100 Mbit/s):
  11.07 s of the 12 s to the first page went to reading the whole file.

## Intent

Finding a PDF's saved state no longer needs all of its bytes. This is
the first step towards reading large files lazily (a mapping without a
clone, guarded against faults), where a whole-file hash would be what
reads all of the file.

## Why

`doc_key` hashes a PDF whole. Locally that is what pulls a mapped file
in: 102–114 ms for 140 MB after the parallel hash (see
`2026-12-06-parallel-doc-hash-design.md`). Once pages are read lazily,
over SMB it would cost the whole read again. A ZIP is already keyed by
`DocKey::sampled`: its length, first 4 KiB and last 4 MiB.

A PDF's end changes with nearly every edit: an incremental update
appends, a rewrite rebuilds the cross-reference table and trailer,
which record every object's offset.

## Approaches

1. **Sample PDFs as ZIPs are** (picked). One line in `doc_key`. A
   same-length edit in the middle of a PDF, outside the sampled ends,
   goes unseen: the watcher does not reload and the state is not marked
   edited. Rare.
2. Sample, and also count a changed `FileStamp` as edited. Catches that
   case, but a sync tool or `touch` changing only the time would make
   every next open re-anchor highlights.
3. Path and stamp first, the whole hash in the background. Needs a path
   index (the SQLite store, #230), and the background hash reads the
   whole file, against the lazy reading this prepares.

## Change

- **egui**: `doc_key` uses `DocKey::sampled` for bytes that start with
  `%PDF-` as well as for a ZIP. Everything else is hashed whole as now:
  text, whose engine reads all of it anyway and where fixing a typo
  keeps the length, and a PDF with junk before its header (rare).
- Comic and EPUB keys do not change.

No migration. A PDF's state saved under its whole-file hash is found
by path on the next open and re-filed under the new key, marked as
edited once (highlights are re-anchored by their quotes). The state of
a PDF moved since it was saved is lost: early development, accepted.

**Changed 2026-12-22**: the end is the last 256 KiB, for ZIPs as well. On
a share that other programs were reading, going through 4 MiB of a
mapped file page by page took 96 s, and reading them at once 4–11 s;
256 KiB at once took 0.4–6 s. A guarded file's end is therefore fetched
in one read before it is hashed. 256 KiB hold about 2000 entries of a
ZIP's central directory; in a larger archive a changed page is seen if a
size changes. All keys of larger files change; no migration, as above.

An open document no longer depends on the key to be reloaded (also
2026-12-22). The watcher compares the file's length and modification
time with those of the shown version, at every file event and every 3 s,
and reloads if they differ, whatever the key says. That catches a change
the key misses, and one made from another computer on a share, for which
no event comes. Without an event it waits until two looks in a row agree,
since a file still being copied can open with pages missing; a file that
can't be read is tried again. A `touch` reloads the document too, and it keeps its
place. The time is no part of the key: a copy would lose its state.

## Non-goals

- Looking up by path before hashing, or a path index: the SQLite
  store (#230).
- Reading lazily over SMB, mapping without a clone: the next change.
- The `canonicalize` in `DocKey` (about 50 ms over SMB).

## Tests

- egui `load`: a change in the middle of a large PDF keeps its key, one
  in the sampled tail changes it (the existing test asserts the
  opposite for the middle, and fails first).
- egui `load`: a change in the middle of a large text file changes its
  key.
