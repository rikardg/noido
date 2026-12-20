# Guarded mapping Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A file of 8 MiB or more that can't be cloned is mapped rather than read whole, with a SIGBUS guard so a file cut short or a share gone costs pages, not the process.

**Architecture:** A guard module in noido-engine owns a fixed table of guarded mappings and one SIGBUS handler that zero-fills faults inside them and marks them broken. `PdfBytes` gains a guarded variant and `readable()`. noido-render's `Transformed`, through which every thread opens and reads its document, turns any result produced while the bytes are unreadable into `EngineError::Unreadable`. egui labels such pages and the watcher polls and force-reloads while the shown bytes are unreadable.

**Tech Stack:** Rust 2024, `libc` (sigaction, mmap, munmap), `memmap2` (existing), eframe/egui 0.37.

**Spec:** `docs/superpowers/specs/2026-12-20-guarded-mapping-design.md`

## Global Constraints

- macOS and Linux only; Windows keeps reading whole files (`guarded` is `None` there).
- `MAPPED_FROM` stays 8 MiB; smaller files are read whole.
- Guard table: 64 slots; no free slot means no guarded mapping, and the file is read whole.
- noido-engine denies `unsafe_code`; each `unsafe` block gets `#[allow(unsafe_code)]` and a `// SAFETY:` comment.
- The handler does only async-signal-safe work: atomics, `mmap`, `sigaction`, and calling the previous handler.
- Page label copy: `"The file can't be read right now"`. `EngineError::Unreadable` displays as `"the file can't be read right now"`.
- Mapped bytes are never touched on a shown window's UI thread.
  Checked while planning: `doc_key`, format sniffing and the engine's parse run in `document::open`, on a loader thread for every open but the file a launch names (`Shell::open_now`, before its window exists: a hang there delays the launch, which is accepted); the info panel reads on its own thread; `source.bytes.len()` touches no page.
- No test asserts wall-clock speed; deadlines that only guard against a hang are 30 s; polling is counted with a test-only counter.
- Commits: `jj commit -m "<crate>: …"` (`engine`, `render`, `egui`); review fixes as `fixup: …`, squashed before reporting done.

## Review Focus

1. A guarded mapping dropped (a reload replaced it) while another thread faults in it: the handler must never `MAP_FIXED` over memory that is no longer ours. Task 2's unmapping protocol, argued in a comment, and its drop-after-fault test.
2. Rust's own stack-overflow report still works with our handler installed: Task 2's `stack_overflow_still_reported` test.
3. Slots are not leaked across many reloads: Task 2's `slots_come_back_after_drop` maps and drops 3 × 64 times.
4. A file truncated and then rewritten (the LaTeX loop on ext4) stays unreadable until a forced reload replaces the mapping: Task 5's `a_broken_shown_version_is_reloaded_even_when_unchanged`.
5. A first open of a file that breaks during the open fails with the unreadable message rather than opening garbage: Task 3's `open_after_break_is_unreadable`.

---

### Task 1: Probe macOS smbfs on a dropped connection (throwaway, gate)

Not committed. Lives in the scratchpad.

- [ ] **Step 1: Write a small binary** (a scratch cargo project with `libc` and `memmap2`) that maps a file given as its argument, installs a SIGBUS and a SIGSEGV handler that each write their signal number and `si_addr` to stderr with `write(2)` and then `_exit(3)`, and touches one byte per 64 KiB page, one page a second, printing the offset and the time each touch took.
- [ ] **Step 2: Ask the user to bring the VPN up, run the probe on the 131 MB PDF on the SMB share, and drop the VPN after about ten touches.** Record: which signal arrives, after how long, or whether the touch blocks, and for how long.
- [ ] **Step 3: Gate.** A signal in under a minute: go on, adding SIGSEGV handling in Task 2 only if SIGSEGV arrived. A block of many minutes: stop and take the result to the user before Task 2. Write the result into the ledger (`.superpowers/sdd/guarded-mapping/progress.md`).

### Task 2: The guard (engine)

**Files:**
- Create: `crates/noido-engine/src/guard.rs`
- Modify: `crates/noido-engine/src/lib.rs` (module), `crates/noido-engine/Cargo.toml` (`libc` for Linux as well as macOS)

**Interfaces:**
- Produces (crate-private):
  - `pub(crate) struct Guarded` — owns one guarded mapping; `Deref<Target = [u8]>`; `Send + Sync`; its `Drop` unmaps and frees its slot.
  - `pub(crate) fn map(file: &std::fs::File, len: usize) -> Option<Guarded>` — maps `file` read-only, shared, takes a slot, installs the handler on first use. `None` on any failure or a full table.
  - `impl Guarded { pub(crate) fn readable(&self) -> bool }` — false once a fault hit it.
  - `pub(crate) const SLOTS: usize = 64;`

- [ ] **Step 1: Write the failing tests** in `guard.rs`, each faulting test re-running the test binary on itself as a child (`std::env::current_exe()`, args `[<test name>, "--exact", "--nocapture"]`, env `NOIDO_GUARD_CHILD=1`; the child branch does the work, the parent asserts on the exit status):
  - `a_truncated_file_reads_zeros_and_turns_unreadable`: child writes a 1 MiB file of `b'a'`, maps it, `set_len(4096)`, reads byte 512 KiB → `0`, `readable()` → false, exits 0. Parent: `status.success()`.
  - `a_fault_outside_any_guarded_mapping_still_kills`: child installs the guard (maps a small file), then maps another file with plain `memmap2`, truncates it and touches past the end. Parent: not success, and on Unix `status.signal() == Some(libc::SIGBUS)`.
  - `stack_overflow_still_reported`: child installs the guard, then recurses without bound on the main thread. Parent: not success, stderr contains `"has overflowed its stack"`.
  - `slots_come_back_after_drop` (in process, no fault): `3 * SLOTS` times map and drop a small file; every `map` is `Some`.
  - `a_full_table_maps_nothing` (in process): hold `SLOTS` mappings, the next `map` is `None`; drop one, the next is `Some`.
  - `dropping_a_broken_mapping_is_safe` (child): truncate, touch (breaks it), drop it, map a new file in its place, read it whole and check its bytes.
- [ ] **Step 2: Run them, see them fail** (`cargo nextest run -p noido-engine guard::`): compile errors for the missing items.
- [ ] **Step 3: Implement.** Slots: `static SLOTS: [Slot; 64]`, each `start: AtomicUsize, len: AtomicUsize, broken: AtomicBool, busy: AtomicUsize` (handlers inside it). The handler: for `si_addr` in a slot with `len > 0`, raise `busy`, re-check the slot is still live, `mmap(page_start, rest_of_mapping, PROT_READ, MAP_FIXED | MAP_PRIVATE | MAP_ANON, -1, 0)`, set `broken`, lower `busy`, return. Otherwise call the previous action saved at install (`SA_SIGINFO` → its `sa_sigaction`; `SIG_DFL`/`SIG_IGN` → restore it with `sigaction` and return, so the fault repeats under it). Install with `SA_SIGINFO | SA_ONSTACK` once (`std::sync::Once`). Drop: set `len` to 0, spin until `busy` is 0, then `munmap` and free the slot; argue in a comment why the handler can't `MAP_FIXED` after that point. Zero the rest of the mapping, not one page (one fault per broken mapping).
- [ ] **Step 4: Run** `cargo nextest run -p noido-engine guard::` → all pass, and `just lint` is clean.
- [ ] **Step 5: Commit** `engine: a guarded mapping that turns a fault into zeros and a mark`.

### Task 3: PdfBytes and loading (engine, egui)

**Files:**
- Modify: `crates/noido-engine/src/bytes.rs`, `crates/noido-engine/src/engine.rs` (`EngineError::Unreadable`), `crates/noido-engine/Cargo.toml` (feature `test-util`), `crates/frontends/gui-egui/src/load.rs`, `crates/noido-render/src/transformed.rs`, `crates/noido-render/Cargo.toml` and `crates/frontends/gui-egui/Cargo.toml` (dev-dependency on `noido-engine` with `test-util`)

**Interfaces:**
- Consumes: `guard::map`, `Guarded::readable` (Task 2).
- Produces:
  - `PdfBytes::Guarded(Arc<Guarded>)` variant; `is_mapped()` stays true only for `Mapped`.
  - `PdfBytes::guarded(path: &Path) -> Option<PdfBytes>` — macOS and Linux; `None` elsewhere.
  - `PdfBytes::readable(&self) -> bool` — false only for a broken guarded mapping (or a broken test breaker).
  - `EngineError::Unreadable`, `#[error("the file can't be read right now")]`.
  - Feature `test-util`: `PdfBytes::breakable(bytes: Vec<u8>) -> (PdfBytes, Breaker)`, `Breaker::break_now(&self)`; the bytes stay readable as slices, `readable()` turns false.
  - `open_transformed` (render) returns `Err(EngineError::Unreadable)` when the bytes are unreadable after the engine's open; `Transformed` keeps its `PdfBytes` and its `page_size`, `render_tile`, `render_page`, `text` and `links` return `Err(EngineError::Unreadable)` when the bytes are unreadable after the inner call, whatever it returned.

- [ ] **Step 1: Write the failing tests.**
  - bytes.rs `a_guarded_file_reads_like_the_file`: `PdfBytes::guarded` of a 64 KiB file ending in `TAIL` (Linux and macOS only): `ends_with(b"TAIL")`, `readable()`, `!is_mapped()`.
  - load.rs `an_uncloneable_file_is_guarded_not_read`: `load_with(path, 0, || None)` where the clone can't be made (Linux: a tmpfs dir such as `/dev/shm` if present, else skip; macOS: call through a `load_with` seam that takes the clone attempt as a closure returning `None`, the builder's choice of seam) gives `PdfBytes::Guarded`.
  - transformed.rs `open_after_break_is_unreadable`: `breakable` bytes, break, `open_transformed` with a fake engine → `Err(EngineError::Unreadable)`.
  - transformed.rs `a_render_after_break_is_unreadable`: open, `render_page(0, 10, 10)` is `Ok`; break; `render_page`, `text(0)`, `links(0)` and `page_size(0)` are each `Err(EngineError::Unreadable)`.
- [ ] **Step 2: Run, see them fail** (`cargo nextest run -p noido-engine -p noido-render -p gui-egui guarded unreadable uncloneable`).
- [ ] **Step 3: Implement** as in Interfaces. `load_with`: at `mapped_from` or more, clone in the file's directory, clone in the scratch directory, then `PdfBytes::guarded(path)`, then the whole read.
- [ ] **Step 4: Run** the same command → pass; `just check` clean.
- [ ] **Step 5: Commit** `render: a page read after the file broke is unreadable, not drawn` (engine and egui loading go in the same commit: the point is the render guard; split into `engine: …` first if the diff reads better that way, the builder's call).

### Task 4: The page says the file can't be read (egui)

**Files:**
- Modify: `crates/frontends/gui-egui/src/image.rs` (`UNREADABLE_PAGE`, `paint_failure` takes the label), `crates/frontends/gui-egui/src/app.rs` (both `paint_failure` callers; harness)

**Interfaces:**
- Consumes: `PdfBytes::readable`, `PdfBytes::breakable`, `EngineError::Unreadable`.
- Produces: `pub(crate) const UNREADABLE_PAGE: &str = "The file can't be read right now";` `paint_failure(painter, rect, stand_in, label: &str, visuals)`. The app shows `UNREADABLE_PAGE` for a failed page while `source.bytes` is unreadable, `FAILED_PAGE` otherwise.

- [ ] **Step 1: Write the failing test** `an_unreadable_file_labels_new_pages_and_keeps_shown_ones` in app.rs: a harness whose app holds `breakable` bytes (the harness gains a way to pass them, builder's call) and an engine that renders; wait for page 0's texture; break; scroll to a page not rendered yet; `until` it is failed; `text_rect(&h, UNREADABLE_PAGE)` is `Some`; page 0 still has its texture.
- [ ] **Step 2: Run, see it fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo nextest run -p gui-egui failed_page unreadable` → pass (the existing failed-page tests too).
- [ ] **Step 5: Commit** `egui: a page the file can't give says so`.

### Task 5: Coming back (egui watcher)

**Files:**
- Modify: `crates/frontends/gui-egui/src/watch.rs`, `crates/frontends/gui-egui/src/document.rs` (passes the bytes to `Watcher::start`)

**Interfaces:**
- Consumes: `PdfBytes::readable`, `PdfBytes::breakable`.
- Produces:
  - `const POLL: Duration = Duration::from_secs(3);`
  - `Watcher::start(path, current: DocKey, shown: PdfBytes, before, engine, transforms, waker)`.
  - `open_new(engine, transforms, path, current, force: bool, waker) -> Option<Reload>`: with `force`, an equal key does not stop the reload.
  - `run(current, shown: PdfBytes, changed, poll: Duration, open: impl Fn(&DocKey, bool) -> Option<Reload>, …)`: while `shown` is unreadable, waits at most `poll` and then calls `open(&current, true)`; a reload replaces `shown` with `reload.bytes`.

- [ ] **Step 1: Write the failing tests.**
  - `a_forced_open_reloads_an_unchanged_file`: `open_new(.., current = DocKey of the same bytes, force: true, ..)` is `Some`; with `force: false` it is `None`.
  - `a_broken_shown_version_is_reloaded_even_when_unchanged`: `run` on its own thread with `breakable` shown bytes, broken, no events, `poll` of 1 ms, and an `open` that counts calls (test-only counter) and answers `None` for the first two forced calls and a reload with readable bytes on the third. Wait (30 s guard) for the reload to be put; then the counter stays at 3 while the test sends no events and drops the channel.
  - `a_readable_shown_version_is_not_polled`: same, shown bytes readable; after the channel is dropped, `open` was never called.
- [ ] **Step 2: Run, see them fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo nextest run -p gui-egui watch::` → pass; `just check` clean.
- [ ] **Step 5: Commit** `egui: a document whose file broke is reloaded when it can be read again`.

### Task 6: Check by hand

- [ ] **Step 1:** `just build`; tell the user the binary is `repo-1/target/release/noido`.
- [ ] **Step 2: Ask the user to bring the VPN up and run** `/private/tmp/claude-501/s/834447642632/scratchpad/smb-read.sh --cold --profile`, then read the profile as before: the first page in about 1–2 s, not 12.
- [ ] **Step 3: Ask the user to check:** drop the VPN while reading: no crash, shown pages stay, new pages say "The file can't be read right now"; back on the VPN, the document reloads at the same place.
- [ ] **Step 4:** File a `try-by-hand` issue for Linux on ext4: the LaTeX loop with a PDF of 8 MiB or more still reloads and never crashes.
