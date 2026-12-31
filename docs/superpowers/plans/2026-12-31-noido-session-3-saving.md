# The crate noido-session, step 3: saving

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task by task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** `Session` saves the state of its document, can wait until that is on
disk, and says what would be lost if it isn't. A document that was removed can
be forgotten.

**Architecture:** `Session` holds the `Store` and the `Slot` of its document.
The app gives it everything in `DocState` but the highlights and notes, which
the session fills in. What is to be saved is found by comparing that with what
was saved last, so no call has to report that it changed something. Writing
stays on the thread of the `Store`.

**Tech stack:** Rust 2024, the crates of the workspace. No new dependency from
outside; `noido-session` now depends on `noido-state`.

**Spec:** `docs/superpowers/specs/2026-12-30-noido-session-design.md`, step 3
of 5. It builds on step 2 (`wsultkwm`).

## Global constraints

- No change for desktop readers, but for one: see the first decision. Desktop
  tests keep their expectations. Only how they reach the saving changes.
- The format of the files stays as it is.
- Only `save_and_wait`, `wait_saved` and `Store::forget` wait for the disk.
  They go on the list in `crates/frontends/gui-egui/clippy.toml`.
- No egui type in the interface of `noido-session`. It has no thread and no
  timer.
- Moved code is in a commit of its own.
- Tests don't assert speed; a wait that guards against a hang is 30 s.
- Builds use `nice`, `-j 4` and `CARGO_INCREMENTAL=0`, one at a time.

## Decisions that the spec leaves open

- **Quotes before the last save.** `save` and `save_and_wait` first give each
  highlight its quote, if the text of its page is at hand. The desktop didn't
  do that when quitting: a highlight made just before could be saved without
  one, and then not be found again after an edit. The timed save doesn't do
  it, as the text thread is about to answer, and a new quote would make a long
  search for moved highlights start again.
- **An edit comes with its key.** `Change::Edited` has the new `DocKey`.
  Otherwise an app could forget to give it, and the places in the new text
  would be saved as those in the old.
- **After `Change::Other` nothing is saved** until `restore_moved` or
  `keep_in`. Otherwise the empty list would be saved for the old document.
- **An app that gives no state** still has its highlights saved: with what was
  read at the opening, or `DocState::default()` for a new document.
- **`Store::forget` also removes copies** of the entry that were kept because
  they were damaged (`….toml.damaged`), as they hold the notes too. An entry
  at another path, which the document was moved from, stays. On Android the
  path never changes, so there is none.
- **A session without a store** answers `Ok` when asked to save, as the desktop
  does now if there is no folder for state.

## Review focus

- Changes that no return value tells of are saved: a note finished by
  `begin_note`, `undo` or `redo`; `drop_note` after a save that had the note; a
  finished search for highlights that moved none. (Task 5)
- The app is closed while a write hangs: the wait ends at its limit, says that
  work would be lost, and the write goes on. (Task 5)
- The file is edited and noido is closed before the highlights are found: they
  are looked for at the next start. (Task 5)
- A document is forgotten while a save of it is queued, and the same file is
  added again: it has no notes. (Task 3)
- The state folder can't be listed when a document is to be forgotten: that is
  a failure, not "nothing to remove". (Task 3)

## Files

| File | What it has |
|---|---|
| `crates/noido-state/src/lib.rs` | `DocKey::of`, `DocState::default`, `Unwritten`, `Store::forget`, `Store::wait_written` |
| `crates/noido-state/src/writer.rs` | the job that forgets a document |
| `crates/noido-state/src/names.rs` | listing that reports an error; the names of damaged copies |
| `crates/noido-session/src/saving.rs` | `Saving` (was `Persistence`) and the calls of `Session` for saving, with their tests |
| `crates/noido-session/src/session.rs` | `Change::Edited(DocKey)`, `Received::save_failed` |
| `crates/noido-session/src/highlights.rs` | `update(now)`; `Saved`, `Searched`, `restore`, `take_searched`, `quote_at_hand` and `to_save` become internal |
| `gui-egui/src/app.rs` | no `Persistence`, no `Slot` |

`gui-egui` is in `crates/frontends/`.

---

### Task 1: choose the key of a document in noido-state

**Files:** `gui-egui/src/load.rs` → `noido-state/src/lib.rs`; callers in
`document.rs` and `watch.rs`.

**Produces:**

```rust
impl DocKey {
    /// The key for a file with these bytes: `sampled` for a ZIP or a PDF,
    /// `new` for anything else.
    pub fn of(bytes: &[u8], path: &Path) -> Self;
}
```

- [ ] **Step 1:** Move `doc_key`, its comment and its tests. The body stays.
- [ ] **Step 2:** Run `cargo nextest run -p noido-state -p gui-egui` and
  `just lint`: the same tests pass, no warnings.
- [ ] **Step 3:** Commit: `state: choose how a document is recognised in one
  place`.

### Task 2: wait for the writes of one document

`flush_within` waits for all documents. A window or a book that has nothing to
save would then wait for another one whose disk hangs.

**Files:** `noido-state/src/lib.rs`, `writer.rs`, `Cargo.toml`.

**Produces:**

```rust
/// Why something isn't on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unwritten {
    /// `why` is in words for the reader, without a full stop. `kind` is for an
    /// app that has its own words.
    Failed { why: String, kind: io::ErrorKind },
    /// It took longer than the limit. It goes on.
    NoAnswer,
}
impl Display for Unwritten; // `NoAnswer` is "the disk does not answer"

impl Store {
    /// Waits until the last save of `slot` is on disk, or `limit` is over.
    pub fn wait_written(&self, slot: &Slot, limit: Duration) -> Result<(), Unwritten>;
}
/// Highlights, notes, pins and turned pages: none. The view fits the width.
impl Default for DocState;
```

With a new feature `test-util`: `Store::hold`, `release` and `fail_after` are
public. They are only for tests today. `Writer::drop` lets go of a held queue
under that feature too.

- [ ] **Step 1:** Write the tests, and see them fail:

```rust
fn a_document_does_not_wait_for_the_writes_of_another()
// Hold the writer, save a: a gives NoAnswer with a limit of zero, b gives Ok.
fn a_wait_says_why_the_write_failed() // Failed, and Ok once one lands
fn a_document_that_was_never_saved_has_nothing_to_wait_for()
```

- [ ] **Step 2:** Wait on `Shared::changed` until no job touches the document,
  then answer from `errors`.
- [ ] **Step 3:** Run `cargo nextest run -p noido-state`: all pass. Commit:
  `state: wait for the saves of one document`.

### Task 3: forget a document

**Files:** `noido-state/src/lib.rs`, `writer.rs`, `names.rs`.

**Produces:**

```rust
impl Store {
    /// Removes what is saved for the document at `path`, taken as it is, after
    /// the saves that are queued. Waits for that, but no longer than `limit`;
    /// it goes on after that. The document must not be open. Temporary files
    /// of a noido that ended during a write may have its notes too: `prune`
    /// removes those.
    pub fn forget(&self, path: &Path, limit: Duration) -> Result<(), Unwritten>;
}
```

**Rules:**

- It is a job in the queue, `Job::Forget`, which carries a channel for its
  answer. It takes the place of no other job, and none takes its place.
- It removes, in this order: entries put aside for `path` (`is_replaced`, and
  the path in them is `path`); entries for `path` under an older name
  (`is_for`); damaged copies of its own entry; its own entry, whether or not it
  can be read. Then it syncs the folder on Unix.
- An entry that can't be parsed and isn't its own is passed over. An error in
  listing the folder, or in reading or removing a file, is `Failed`; a file or
  folder that isn't there is not an error.
- As for any entry, a path that was no Unicode is not told apart by the path in
  it, so only its own entry is removed.
- What the writer knows of the file (`owners`, `followed`) goes too.

- [ ] **Step 1:** Write the tests, and see them fail:

```rust
fn a_forgotten_document_has_no_notes_when_it_is_added_again()
// Also at another path with the same contents.
fn a_document_is_forgotten_after_the_saves_that_are_queued()
fn a_document_is_forgotten_though_its_file_is_gone()
fn what_was_put_aside_for_its_path_is_forgotten_too()
fn damaged_copies_of_its_entry_are_forgotten_too()
fn an_entry_under_an_older_name_is_forgotten_too()
fn other_documents_are_not_forgotten() // same name, other folder; same contents
fn forgetting_what_was_never_saved_succeeds() // also without a state folder
fn a_folder_that_cannot_be_listed_is_a_failure() // a file is in its place
fn forgetting_does_not_wait_past_its_limit() // NoAnswer, then it is done
fn a_removal_that_was_cut_short_is_finished_by_the_next() // fail_after each step
```

- [ ] **Step 2:** Write `Job::Forget`, with `Shared::step` before each removal.
- [ ] **Step 3:** Run `cargo nextest run -p noido-state`: all pass. Put
  `Store::forget` and `Store::wait_written` on the list in `clippy.toml`.
  Commit: `state: forget a document that was removed`.

### Task 4: move saving out of the desktop app

**Files:** `gui-egui/src/app.rs` → `noido-session/src/saving.rs`; imports.

**Produces:** `noido_session::Persistence` and `SAVE_DELAY`, as they are now,
but public where the desktop needs it.

- [ ] **Step 1:** Move the type, its `impl` and the constant.
- [ ] **Step 2:** Run `cargo nextest run -p noido-session -p gui-egui` and
  `just lint`: the same tests pass, no warnings.
- [ ] **Step 3:** Commit: `session: move saving out of the desktop app`. The
  body says that only paths and visibility change.

### Task 5: the session saves its document

The session part and the desktop part are one commit, as in step 2.

**Files:** all in the table but those of `noido-state`; `CLAUDE.md`,
`clippy.toml`.

**Produces:**

```rust
pub enum Change { LaidOut, Edited(DocKey), Other } // no longer `Copy`
pub struct Received { /* as now, and */ pub save_failed: bool }
pub struct Updated {
    /* as now, and */
    /// The seconds until `update` is to be called again for a save.
    pub save_in: Option<f64>,
}

/// The state isn't on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotSaved {
    pub why: Unwritten,
    /// Whether highlights, notes, pins or turned pages would be lost by
    /// closing now, and not just the reading place.
    pub loses_work: bool,
}

impl Session {
    /// Takes the highlights and notes in `saved`, and saves the document in
    /// `store` from now on. `slot` and `saved` are what `Store::load` gave.
    /// Comes after `replace` with `Change::Other`.
    pub fn keep_in(&mut self, store: Store, slot: Slot, saved: Option<DocState>);
    /// The document at the path is another now, which was moved there: takes
    /// what is kept for that, and gives it to the app. Comes after `replace`
    /// with `Change::Other`. `None` without a store.
    pub fn restore_moved(&mut self, moved: Moved, key: DocKey) -> Option<DocState>;

    /// What is to be saved beside the highlights and notes. Those in `state`
    /// are ignored. An app gives back what it has no use for as it got it.
    pub fn set_state(&mut self, state: DocState);
    /// What was read, or set last. `None` for a new document without any.
    pub fn state(&self) -> Option<&DocState>;

    /// Saves once nothing has changed for `SAVE_DELAY`. Gives the seconds
    /// until it is to be called again, if it is. Call it after each change
    /// too: the delay counts from the call that first sees the change.
    pub fn save_settled(&mut self, now: f64) -> Option<f64>;
    /// Queues what isn't saved, the note being written included.
    pub fn save(&mut self);
    /// Waits for the last save.
    pub fn wait_saved(&self, limit: Duration) -> Result<(), NotSaved>;
    /// `save`, then `wait_saved`.
    pub fn save_and_wait(&mut self, limit: Duration) -> Result<(), NotSaved>;
    /// Whether closing now would lose the reader's work.
    pub fn loses_work(&self) -> bool;

    /// For what isn't of one document: the recent files, or a wait for all.
    pub fn store(&self) -> Option<&Store>;
    pub fn key(&self) -> Option<&DocKey>;
    /// Whether anything was saved for the document, before or since.
    pub fn was_saved(&self) -> bool;

    /// `receive`, `apply_found`, `step_waiting` until none is left, and
    /// `save_settled`, which says when to call this.
    pub fn update(&mut self, now: f64) -> Updated;
}
```

With `test-util`: `slot()` and `slot_mut()`.

`Saving` is `Persistence` with these changes: `state: Option<DocState>` is what
the app gave; `on_hold: bool` is set by `Change::Other`; `failed: bool` is a
failure that `receive` hasn't told yet.

**Rules:**

- What is saved is the state of the app with `annotations` from `to_save`. It
  is composed anew for each `save_settled` and `save`, and compared with what
  was saved last.
- `keep_in` and `restore_moved` do what `with_persistence`, `restore_highlights`
  and `show_moved` do now, in the same order: `distrust_name` before `edited`
  and `unread_pages`. A state found under an old name counts as not saved.
  `keep_in` has the wake callback called when a save fails.
- `replace` with `Edited(key)`: `rekey` and `set_unanchored` come before the
  highlights are looked for, and nothing counts as saved.
- How far the text was searched goes to the slot right after `apply_found`,
  after a step of Undo, and after the highlights are restored. If the slot says
  that this is new, nothing counts as saved. While on hold, it isn't passed on.
- `save` and `save_and_wait` call `quote_at_hand` first. `save_settled` doesn't.
- A failure, taken in by `receive`, `save_settled` or `save`, whichever comes
  first, makes the state count as not saved. `receive` tells the first one, and
  no more until a save has landed: a disk that stays full is one message, not
  one for every try.
- `wait_saved` gives, in this order: `NoAnswer` if the write isn't done; why the
  state couldn't be written out for the store; why the write failed.
- On hold, or without a store, nothing is saved and `wait_saved` gives `Ok`.
- The comment of `Session` says that dropping it saves nothing, so that `save`
  or `save_and_wait` has to come first.

- [ ] **Step 1:** Add the calls with `todo!()` bodies. In `testing.rs`, `Open`
  gets a store in a temporary folder, `reopen()`, which opens the document anew
  from the disk, and a key made from the lines. Write these tests in
  `saving.rs`, and see them fail:

```rust
// What is saved.
fn a_change_is_saved_once_nothing_has_changed_for_a_moment()
fn nothing_is_saved_again_without_a_change() // save_settled gives None
fn a_note_being_written_is_there_at_the_next_start()
fn a_note_finished_by_another_call_is_saved() // begin_note, begin_note_at, undo
fn a_redo_with_nothing_to_redo_saves_the_note_it_finished()
fn a_note_that_was_saved_and_then_dropped_is_not_there_at_the_next_start()
fn a_finished_search_is_saved_though_no_highlight_moved()
// Reopened, the highlights aren't looked for again.
fn a_highlight_gets_its_quote_before_the_last_save()
fn a_timed_save_does_not_start_the_search_for_highlights_again()
fn state_that_the_app_has_no_use_for_is_saved_unchanged()
fn highlights_are_saved_for_an_app_that_gives_no_state()

// Waiting.
fn save_and_wait_with_nothing_to_save_returns_while_another_document_hangs()
fn save_and_wait_waits_for_a_save_that_is_queued()
fn a_save_that_fails_says_why_and_whether_work_is_lost()
fn a_save_that_takes_too_long_goes_on() // hold, NoAnswer, release, reopen
fn a_failed_save_is_tried_again_and_told_once_until_one_lands()
fn a_session_can_be_dropped_while_its_save_is_queued() // it still lands
fn a_wake_for_a_failed_save_comes_from_another_thread()

// Another version, another document.
fn an_edit_before_the_highlights_are_found_has_them_looked_for_at_the_next_start()
fn an_edit_is_saved_under_the_new_key()
fn a_new_layout_does_not_count_as_an_edit()
fn nothing_is_saved_between_two_documents() // replace(Other), save, load the old
fn a_document_that_was_moved_here_comes_with_its_own_notes()
fn a_session_without_a_store_saves_nothing_and_says_so_to_no_one()
```

- [ ] **Step 2:** Write the bodies: all pass.
- [ ] **Step 3:** Move the desktop over:
  - `with_persistence` restores the view and the rest, takes the frame, and
    calls `keep_in`. `restore` no longer has the slot or the highlights.
  - `doc_state` gives an empty list of highlights. `persist` calls `set_state`
    and `save_settled`. Without pages it calls neither, as now.
  - `save_now` calls `set_state` and `save`. `unsaved_after` maps `NotSaved` to
    `Unsaved` with the name of the document. `save_or_why` and `save_again` keep
    their two tries and their limits.
  - `reload` passes `Edited(key)`. `show_moved` calls `restore_moved` right
    after `replace_version`, and then `restore`.
  - `has_unsaved_work` calls `set_state` and `loses_work`.
  - The recent files, `finder`, `flush` and `give_up` go through `store()`.
  - `note_searched`, `restore_highlights` and `load_state` go.
- [ ] **Step 4:** Make `Saved`, `Searched`, `restore`, `take_searched`,
  `quote_at_hand` and `to_save` internal. Desktop tests that use them go
  through the new calls. `receive_reload` calls `save_now`, which now sees to
  the quotes.
- [ ] **Step 5:** Run `cargo nextest run -p gui-egui -p noido-session` and
  `just lint`: all pass. Compare the desktop tests with those before the
  commit: no expectation differs.
- [ ] **Step 6:** Break each rule in the list above in turn, and see a session
  test fail. Add a test where none does.
- [ ] **Step 7:** Put `Session::save_and_wait` and `Session::wait_saved` on the
  list in `clippy.toml`. Add saving to the line about `noido-session` in
  `CLAUDE.md`. Commit: `session: save the open document`.

### Task 6: saving in the random test

**Files:** `noido-session/src/highlights.rs`.

- [ ] **Step 1:** Add these steps to
  `highlights_stay_on_their_words_at_random`: let time pass and call `update`;
  `save`; `save_and_wait` and open the document anew, sometimes with an edit
  while it is closed; a disk that fails for a while. After each
  `save_and_wait` that gives `Ok`, the document opened from the disk by another
  store has the same highlights and notes as `to_save` gives, but for what an
  opening finds out. Undo starts afresh after a reopening, so
  `there_and_back` goes no further back than that.
- [ ] **Step 2:** See it fail with `set_unanchored` left out of the edit, and
  with a failed save counted as saved. Put both back, and run 4000 seeds: all
  pass.
- [ ] **Step 3:** Commit: `session: test saving in random order`.

### Task 7: check the whole

- [ ] **Step 1:** Run `just check`, `just android-check` and
  `just android-build`: all succeed. Note the size of the Android library.
- [ ] **Step 2:** `cargo tree -p noido-session` has no egui, eframe or winit.
- [ ] **Step 3:** One review of the whole by a fresh Opus agent, commit
  messages and PR text included. The Android agent reads Tasks 3 and 5.
- [ ] **Step 4:** `just build`. By hand: highlight something and quit at once,
  then open the document again; quit while writing a note; edit a markdown file
  with highlights, quit at once and open it again; make the state folder
  read-only, add a note and close the window: noido asks, and Cancel keeps the
  window.
- [ ] **Step 5:** Hand over to the orchestrator as one pull request.
