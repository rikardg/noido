# State writes leave the main thread

- Date: 2026-12-06.
- From: the macOS profiling round of 2026-12-06, item P4.

## Intent

The main thread no longer waits for state files to reach the disk.
Every write in `noido-state` goes through `write_atomically`: a temp
file, `sync_data` (`F_FULLFSYNC` on macOS), and a rename. On a rulebook
profile that costs the main thread about 7 ms before the first frame
(`note_recent`, at launch), about 6 ms on each settled view-state save
(`Persistence::save`), and about 8 ms at quit (`Shell::shut_down`).

## Design

- **One writer thread per `Store`.** `Store` holds an `Arc` to it, so
  the app's one store and all its clones share it. Writes (`save`,
  `save_open`, `note_recent`, `clear_recent`) and the renames that move
  the same files (`rekey`, and `load`'s re-filing of an entry edited in
  place) become jobs on one queue, taken in order. A file's writes stay
  in order, and so do renames against writes.
- **Each write stays whole.** The job runs the same temp-file, sync and
  rename as today. A crash still leaves the old file or the new one.
- **Reads see what was written.** A list file (`open.toml`,
  `recent.toml`) with a write still queued reads as the queued content,
  so `note_recent`'s read-modify-write and the `load_recent` after it
  stay correct without waiting. A queued write to a file that has one
  queued already replaces it. Reads of document entries (`load`,
  `last_frame`, `prune`) first wait for the queue to empty. They come
  at a document's open, when there is rarely anything queued.
- **Nothing is lost at quit.** `Store::flush` waits, with no time limit,
  until the queue is empty and the last job has finished. The shell's
  `on_exit` and the single-window `NoidoApp::on_exit` call it after
  queueing their last saves. Dropping the writer (the last `Store`
  clone) flushes too, as a backstop.
- **Failures are retried as before.** A failed document save is printed
  once, as today, and recorded against its file. `Persistence::update`
  takes the failure, forgets that the state was saved, and so saves it
  again once it has settled. A failed list write is printed by the
  writer thread.
- The calls keep their signatures. The `io::Result` they return now
  covers only the work done before queueing (serialising).

## Tests

No clock: the work is counted.

- A test-only gate holds the writer thread. With it shut, `save`
  returns, the count of finished writes is 0 and the file is not on
  disk. After the gate opens and `flush` returns, the count is 1 and
  the file holds the state.
- Two saves of one document land with the second's content; a rename
  queued between writes is applied in order.
- `load_recent` right after `note_recent` sees the new entry while the
  gate is shut.
- `flush` returns with the queue empty; dropping the store writes what
  was queued.
- A save into a directory that can't be written is retried by
  `Persistence` once the state has settled again (as the existing
  failure test asserts, now through the recorded failure).

## Out of scope

- Settings-file writes: they don't sync and don't show in the profile.
- Plain `fsync` instead of `F_FULLFSYNC` on macOS.
