# A file that can't be cloned is mapped, guarded against faults

- Date: 2026-12-20.
- From: profiling a cold open over SMB (a 131 MB PDF over a VPN at
  100 Mbit/s): 11.07 s of the 12 s to the first page went to
  `load_document` reading the whole file. GB-sized files took about
  50 s. Follows `2026-12-20-sampled-pdf-key-design.md`, which stopped
  the state key from reading the whole of a PDF.

## Intent

Opening a large file shows its first page after reading only what that
page needs, also where the file system can't clone the file: SMB and
NFS shares, ext4 and tmpfs on Linux. A file that becomes unreadable
while open, because it was cut short or its share went away, costs the
pages that can't be read, never the process.

## Why

A large file is mapped through a copy-on-write clone where the file
system can make one (`PdfBytes::mapped_in`): pages are read when the
engine touches them, and nothing else can change the bytes under the
mapping. Where no clone can be made, `load_with` reads the whole file
into memory before anything is shown. Over a network that is the whole
transfer: 11 s for 131 MB at 12 MB/s.

Mapping the file itself would be lazy, but a mapped file that shrinks,
or whose server stops answering, raises SIGBUS on the next touch of a
page that is gone, and the process dies.

## Goals

- A file of `MAPPED_FROM` (8 MiB) or more that can't be cloned is
  mapped, on macOS and Linux, on every file system that can't clone,
  local ones (ext4, tmpfs) included (agreed). LaTeX output is almost
  always under 8 MiB and still read whole, so the rebuild loop is not
  touched; no list of file-system names to keep.
- All formats take the same path. The gain is where the engine reads
  lazily (PDFs, comics); EPUB and text are read whole on open by the
  typesetter's fingerprint anyway, unchanged and harmless.
- A fault in such a mapping fills the faulting range with zeros, marks
  the mapping broken, and returns: the process lives.
- What the user sees when the file can't be read any more (agreed):
  - Pages already shown stay up.
  - A page whose render, thumbnail or text needs bytes once the mapping
    is broken shows "The file can't be read right now" where a failed
    page shows "This page could not be drawn".
  - When the file can be read again, the document reloads as after an
    edit (same view, same place).

## Non-goals

- Windows. A mapped file there can't be truncated or replaced by other
  programs, so a LaTeX rebuild would fail while noido had the PDF open.
  Windows keeps reading the whole file.
- Files under `MAPPED_FROM`: still read whole. 8 MiB over the measured
  link is under a second.
- Thumbnails and search reading the rest of the file in the background,
  competing with the shown page for the network. Later, if it shows.
- Reading through a range reader instead of a slice. hayro (and the
  comic and image code) take one contiguous `&[u8]`; that needs
  upstream work.
- A consistent snapshot. A file rewritten in place at the same length
  changes under the mapping; the engine may read a mix of versions. Its
  errors and panics are already caught per page (`caught` in
  noido-render), and the watcher reloads.

## Anti-goals

- A fault outside our mappings handled as ours. Faults anywhere else go
  on to the handler that was there before, Rust's stack-overflow guard
  included, or to the default action.
- The handler ever writing over memory that is no longer our mapping
  (see "Unmapping" below).
- Half a page shown as if whole: a render that ran while or after the
  mapping broke is not shown as a page.

## Approaches

1. **Map without a clone, guarded by a fault handler** (picked). Small,
   self-contained, works with hayro as it is. Costs a little `unsafe`
   code that must be exactly right.
2. A range reader instead of a slice: no signals, but hayro takes a
   slice. Blocked upstream.
3. Copy to a local cache in the background and map the copy: the first
   page waits for the copy unless ranges are filled on demand, which
   needs the same fault handling as 1.

Mapping without a guard was ruled out: it is the crash.

## Design

### The guard (noido-engine)

A new module beside `bytes.rs`.

- **A fixed table of guarded ranges**, `[Slot; N]` in a `static`, each
  slot an address and a length in atomics, plus a "broken" flag the
  rest of the program reads. N is a builder's call: open documents plus
  reloads in flight, so 64 is plenty; a mapping that finds no free slot
  is not made, and the file is read whole as now.
- **The handler**, installed once with `sigaction(SIGBUS, SA_SIGINFO |
  SA_ONSTACK)`, the previous action kept. On a fault:
  - `si_addr` inside a live slot: `mmap(MAP_FIXED | MAP_PRIVATE |
    MAP_ANONYMOUS, PROT_READ)` over the faulting page, or the rest of
    the mapping from it (builder's call: the rest saves a fault per
    page, the one page keeps what is still readable), set the slot's
    broken flag, return. The faulting load is retried and reads zeros.
  - Otherwise: hand on to the previous action (call its
    `sa_sigaction`/`sa_handler`, or restore `SIG_DFL` and return so the
    fault repeats and kills as before).
  - Only async-signal-safe work: atomics and `mmap`.
- **Unmapping.** A guarded mapping's drop must not race the handler: if
  the handler read a slot, then the range was unmapped and reused, its
  `MAP_FIXED` would clobber unrelated memory. The drop marks the slot
  dying and waits until no handler is inside it (a count the handler
  raises while it works on a slot) before `munmap` and freeing the
  slot. The exact protocol is the builder's, but it has to be argued in
  a comment.
- `SIGBUS` is what both kernels raise for a page past the end of a
  mapped file. For a network file system's I/O error on page-in, Linux
  raises SIGBUS too. What macOS smbfs does when the server stops
  answering is **not known**: it may block the touching thread until
  the share reconnects or is given up, and then fail. Check by hand
  early (see "Checks"); if it raises SIGSEGV for this, the same handler
  takes SIGSEGV for addresses in our slots and hands all others on.

### PdfBytes

- `PdfBytes` gains a guarded mapping: a variant or a field, the
  builder's call. It derefs to the mapped slice like `Mapped`.
- `PdfBytes::readable()`: false once its mapping is broken; always true
  for a clone or bytes in memory.
- `load_with`: at `MAPPED_FROM` or more, a clone in the file's
  directory, then in the scratch directory, as now; then a guarded
  mapping of the file itself (macOS and Linux); then a whole read.

**Read-ahead** (added 2026-12-22): opening a PDF looks at a few hundred
bytes for each page, all over the file, and on a share the system fetched
about 100 KB for each: 21 MB for 180 pages. `PdfBytes::scattered` tells
it not to (`MADV_RANDOM`) until the last thread has the PDF open: 2–4 MB,
and a median of 1.8 s instead of 3.0 s over nine files. Showing pages
reads ahead as before. hayro reads a damaged PDF whole, so one keeps the
read-ahead if its cross-reference table, or the first object listed in it,
isn't where the file says, and so does one over 2 GB, which hayro can't
open by its table. On macOS only: nothing was measured on Linux, where
each fetch would be 4 KB and local files are mapped this way too.

### Render, thumbnails, text (noido-render)

- After each engine call on bytes that are not readable, the result is
  an error, whatever the engine returned: a new
  `EngineError::Unreadable`. Checked after the call, so a render that
  read zeros halfway never shows. Thumbnails, the sidebar renderer, the
  text searcher and the linker do the same with their own results.
- The tracker counts an unreadable page as failed (it is not
  re-requested on its own; the reload brings fresh renders).

### Opening

- `document::open` and the watcher's `open_new` check `readable()`
  after the engine has opened the bytes: if the mapping broke during
  the open, the open fails with `Unreadable` (our call). A first open
  that fails so shows the open error as any unopenable file does,
  saying the file can't be read right now; a reload that fails so is
  tried again by the polling.

### Off the UI thread

Whatever the early check shows (below), the mapped bytes are never
touched on the UI thread, so a fault that blocks costs a blank page,
not a frozen window (agreed). The format sniffing in `AnyEngine::open`,
`doc_key` and the document info panel's reads are the places known to
touch them; the builder checks for others and moves them to worker
threads. A render thread that blocks is accepted: its page fills in or
fails when the system answers.

### What the window shows (egui)

- A page failed as unreadable shows "The file can't be read right now"
  in place of `FAILED_PAGE`, by the same `paint_failure`.
- Pages already rendered keep their textures.

### Coming back (egui watcher)

- File events don't arrive for changes on a share, and a share coming
  back sends none. While the shown version's bytes are not readable,
  the watcher also polls: every few seconds (builder's call, a
  constant) it tries `open_new` as if an event had come. When that
  succeeds the reload is handed over as now, and the window keeps its
  view and place.
- `open_new` already refuses a file it can't read or that opens with no
  pages; a share still gone simply fails and is tried again.
- While the shown bytes are not readable, `open_new` reloads even when
  the key is the same as the shown one: the content may be unchanged,
  but the broken mapping has to be replaced (our call).
- Polling stops once the shown version is readable again.

## Tests

The guard, in noido-engine, failing first:

- A guarded mapping of a file that is then truncated: reading past the
  new end gives zeros, `readable()` turns false, the process lives.
  Run so that a handler that does not work fails that test rather than
  killing the whole run: in a child process (the test binary re-run on
  one test with an env var) is the builder's suggested way.
- A fault outside any guarded mapping is not swallowed: in a child
  process, touching a separate truncated mapping that is not guarded
  still dies of SIGBUS.
- Dropping a guarded mapping frees its slot; a full table makes no
  guarded mapping (and `load_with` reads instead).
- `load_with` on a file the scratch and its directory can't clone
  (tmpfs on Linux CI; on macOS a `mapped_from` below the size with the
  clone made to fail, or the guarded path called directly) returns a
  guarded mapping, not bytes in memory.

noido-render: on bytes made unreadable, a render, a thumbnail and the
text of a page answer `Unreadable`.

egui (harness): a document whose bytes turn unreadable shows the new
label on a page rendered after that, keeps pages rendered before, and
reloads when the watcher hands over a readable version. The watcher's
polling while unreadable counts tries with a test-only counter, no wall
clock (CLAUDE.md).

## Checks by hand

- **Early, before the rest is built:** on macOS, a file on the SMB share
  mapped by a small program, the VPN dropped, a page touched: does the
  thread get SIGBUS, block, or something else, and for how long? This
  decides whether SIGSEGV needs handling too, and how long a render
  thread can hang. If it hangs for many minutes, stop and take it back
  to the user before building the rest (agreed).
- Opening the 131 MB PDF over SMB: the first page in about 1–2 s, not
  12.
- Dropping the VPN while reading: no crash, shown pages stay, new ones
  say the file can't be read; back on the VPN, the document reloads.
- Linux on ext4: the LaTeX loop (rebuild while open) still reloads, and
  never crashes.
