# Large PDFs on a share: two changes to hayro, from a fork

- Date: 2026-12-23.
- Follows `2026-12-21-window-at-once-design.md`. Tried as a throwaway build
  first; agreed with the user in chat.

## Why

hayro reads the entry of every page when it opens a PDF, one after another.
Mapped from a share, each can take a round trip: 10 ms over a VPN, which
comes to 1-4 s for many PDFs of a few hundred pages. And it reads the place
of the cross-reference table as a 32-bit number: a PDF over 2 GB is read
from end to end instead, which takes minutes.

hayro 0.10 is the same in both.

## Change

In `rikardg/hayro`, on hayro-syntax only:

1. **The entries are fetched in parallel**, a level of the page tree at a
   time, by up to 16 threads, before hayro's own walk. The walk is as it
   was and decides what is found. The fetch keeps nothing of what it reads
   and never sets off the repair of a damaged file: either could change the
   pages. Each object stream is unpacked once for it.
2. **Places in the file are 64-bit numbers**, in both kinds of table. One
   too large for the file is refused, as before.

In noido:

3. A `[patch.crates-io]` entry takes `hayro-syntax` from a tag of the fork.
   hayro's other crates still come from crates.io.
4. `finds_table`, which turns read-ahead off for a sound file, has no limit
   of 2 GB any more.

## The fork

- `main` follows upstream, and never has our changes.
- A branch for each release: `noido-0.10` starts at `hayro-v0.10.0`, with
  our commits on top. For the next, they are cherry-picked to a new branch.
- noido uses a tag, such as `noido-v0.10.0-1`. Tags and used branches are never rewritten or deleted:
  older versions of noido build from them.
- A patch that doesn't fit hayro's version is only a warning from cargo. A
  test in engine-hayro fails when hayro doesn't read from other threads.
- Nothing is offered upstream until this has been in use for some time.
