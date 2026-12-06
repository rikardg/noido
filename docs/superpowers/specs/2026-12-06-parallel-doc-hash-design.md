# A document's key is hashed in parallel

- Date: 2026-12-06.
- From: the profiling round of 2026-12-06 (samply on macOS).

## Intent

Opening a large document no longer waits on one core hashing all of
it: `DocKey::new` hashes a large file on every core, to the same hash.

## Why

`document::open` hashes the whole file on the main thread, before the
app is built: the key finds the document's saved state and turns, so it
cannot move off that path without building the app twice. For a 140 MB
scanned PDF it is 97 ms of CPU (22 ms for a 29 MB rulebook), all of it
before the first frame of the document. The wait is longer than that:
the file is mapped, and the hash is what reads it in, a page fault at a
time on one thread.

## Change

- **state**: blake3's `rayon` feature is on. `DocKey::new` hashes input
  of 1 MiB or more with `Hasher::update_rayon`, smaller input with
  `blake3::hash` as before. The mebibyte is a safe line rather than a
  measured one: blake3 gains from threads from about 128 KiB. The hash is the same either way, so saved state keeps its
  keys. ZIP archives keep `DocKey::sampled`.
- New dependencies: rayon-core, crossbeam-deque, crossbeam-epoch
  (blake3 needs rayon-core only).

Not done: building the hash by hand from subtrees (blake3's `hazmat`
and `std::thread::scope`). It would avoid rayon, but it is subtle code
whose mistake changes every key without a sound.

## Tests

- state: for input above the threshold, the key equals the one from
  `blake3::hash`. The same hash before and after, so the test guards
  the change rather than failing before it; the gain shows in the
  profile only.
- state: a key is pinned to its hex, for the empty input (blake3's
  published test vector) and for the large one, so a later change of
  hash or of blake3 that would lose saved state fails a test.

## Check

A second samply run opening the 140 MB PDF: `DocKey::new` on the main
thread waits less.

Measured, two runs each with the file in the page cache, wall time in
`DocKey::new` on the main thread: 318 and 386 ms before, 114 and 102 ms
after. The workers spend most of that waiting on page faults, not
hashing (about 16 ms of CPU each), so reading the mapped file, not the
hash, now sets the time.
