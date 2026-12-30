# The crate noido-session, step 2: highlights, notes and Undo

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task by task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** `Session` owns the highlights and notes of the open document, their
Undo, the note being written, and looking for highlights again when the text
has changed. The desktop uses it for all of that.

**Architecture:** the list stays the `Annotations` of `noido-core`. `Session`
holds one, with the `Draft` of the note being written and the request under
way. The app reads the list through `&`. Every change is a call to `Session`,
which asks the text thread itself when the change makes it necessary.

**Tech stack:** Rust 2024, the crates of the workspace. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-30-noido-session-design.md`, step 2
of 5. It builds on step 1 (`wpmnsrzv`).

## Global constraints

- No change for desktop readers. Desktop tests keep their expectations. Only
  how they reach the highlights and the draft changes.
- No egui type in the interface of `noido-session`. It has no thread and no
  timer, and no call waits for the disk or for the text of a page.
- Saving stays in the desktop until step 3, and so do the slot and its record
  of where the highlights were last looked for.
- Cards stay in the desktop: which are open, where they are, which is held.
- Moved code is in a commit of its own.
- Tests don't assert speed; a wait that guards against a hang is 30 s.
- Builds use `nice`, `-j 4` and `CARGO_INCREMENTAL=0`, one at a time.
- #522 (keep the selected search hit after an edit) is not part of this.

## Decisions that the spec leaves open

- **Undo that waits is a call of its own**, `step_waiting`, and not a part of
  `apply_found`. Between the two, the desktop finishes a note whose text is
  gone and whose card isn't held. Whether a waiting Undo is dropped depends on
  that. `update` makes both calls, for an app without cards. It leaves a note
  whose text is gone to the app, as the reader may still be typing in it. Its
  comment says so.
- **A session starts with `new`, `replace` with `Change::Other`, `restore`.**
  `restore` needs the text thread, and `Other` clears what was restored. The
  comments of `replace` and `restore` say so.
- **What the slot has to know** is handed out by `take_searched`. The app
  passes it on after its slot has the new key. Step 3 removes this call.
- **For the plan of step 4:** `begin_note_at` takes a `Location`, and
  `add_highlight` takes carets. The call that turns a point on a page into a
  caret has to give the `Location` too.
- **The location map is shared** as `Arc<LocationMap>`, as the session needs
  the old one for the quotes and the app has it for the view.

## Review focus

- The file is edited while a note is being written at a new place: the note
  follows its text, or is kept as a note whose text is gone. (Task 4)
- Undo is pressed while highlights are being looked for, and then a note is
  begun: the Undo is dropped, and the new note is not undone. (Task 4)
- A highlight is changed between `receive` and `apply_found`: the old answer
  isn't put in, and the highlights are still looked for as widely as was asked
  first. (Task 4)
- The pages are laid out anew while moved highlights are being looked for: the
  search for them goes on in the new layout. (Task 4)
- The text thread is gone: Undo doesn't wait for an answer that never comes.
  (Task 4)

## Files

| File | What it has |
|---|---|
| `crates/noido-session/src/draft.rs` | `Draft`, `DraftTarget` |
| `crates/noido-session/src/highlights.rs` | the calls of `Session` for highlights, notes, Undo and looking again, with their tests |
| `crates/noido-session/src/session.rs` | `Source::locations`, `Change`, `receive`, `update` |
| `crates/noido-session/src/testing.rs` | the test engine `Lines` and `Open`, now used by two test modules (`cfg(test)`) |
| `noido-core/src/annotations.rs` | the next step of Undo or Redo; ids as numbers |
| `gui-egui/src/select.rs` | reports a resized highlight |
| `gui-egui/src/notes.rs` | `Cards` without the draft |
| `gui-egui/src/app.rs` | no `annotations`, `anchoring` or `anchor*` |

`gui-egui` is in `crates/frontends/`.

---

### Task 1: have the selection report a resized highlight

`select::State::update` changes the list through `&mut Annotations` while it
reads the page text. A session can't lend both at once.

**Files:** `gui-egui/src/select.rs`, `gui-egui/src/app.rs`.

**Produces:** `State::update` and `settle` take `&Annotations`, and

```rust
/// The highlight that was resized since last asked, and its new ends.
pub fn take_resized(&mut self) -> Option<(AnnotationId, Caret, Caret)>;
```

- [ ] **Step 1:** Change the tests of `select.rs` that resize a highlight:
  they put the ends from `take_resized` into the list with `set_range`, and
  expect the same range as before. Run them: they don't compile.
- [ ] **Step 2:** `settle` notes the ends instead of calling `set_range`. The
  selection becomes the same as now. `app.rs` calls `set_range` right after
  `update`, in the same frame, and `self.anchor(false)` if that returned
  `true`. `update_anchoring` no longer asks.
- [ ] **Step 3:** Run `cargo nextest run -p gui-egui`: all pass. Leave out the
  `set_range` in `app.rs` for one run: tests in `highlights.rs` fail. If none
  does, add `dragging_a_handle_resizes_the_highlight` there first.
- [ ] **Step 4:** Commit: `egui: have the selection report a resized
  highlight`.

### Task 2: move the draft

**Files:** `gui-egui/src/notes.rs` → `noido-session/src/draft.rs`; imports.

**Produces:** `noido_session::{Draft, DraftTarget}`, as they are now, but
public where the desktop needs it.

- [ ] **Step 1:** Move the two types and `impl Draft`. `Cards` stays.
- [ ] **Step 2:** Run `cargo nextest run -p noido-session -p gui-egui` and
  `just lint`: the same tests pass, no warnings.
- [ ] **Step 3:** Commit: `session: move the note being written out of the
  desktop app`. The body says that only paths and visibility change.

### Task 3: say which step is next, and give ids as numbers

Android has buttons for Undo and Redo, which are off when there is nothing to
do. `has_steps` can't say that: it doesn't tell Undo from Redo, and it counts
steps that are passed over because their text is hidden. Android also has to
keep an `AnnotationId` in Kotlin and give it back.

**Files:** `noido-core/src/annotations.rs`.

**Produces:**

```rust
impl Annotations {
    /// Which highlight `undo` would change, or `redo` if not `back`.
    pub fn next_step(&self, back: bool) -> Option<AnnotationId>;
}
impl AnnotationId {
    /// For an app that can only keep numbers.
    pub fn to_u64(self) -> u64;
    /// The id that `to_u64` gave. One that isn't in the list does nothing.
    pub fn from_u64(id: u64) -> Self;
}
```

- [ ] **Step 1:** Write the tests, and see them fail:
  `the_next_step_is_the_one_that_undo_takes` (with a hidden highlight whose
  step is passed over, and `None` when only hidden ones are left, for Undo and
  Redo) and `an_id_that_is_not_in_the_list_changes_nothing`.
- [ ] **Step 2:** Move the search for the next step out of
  `Annotations::step`, so that both use the same code.
- [ ] **Step 3:** Run `cargo nextest run -p noido-core`: all pass. Commit:
  `core: say which highlight the next undo step changes`.

### Task 4: highlights, notes and Undo in the session

The session part and the desktop part are one commit, so that there is never a
second copy of the rules.

**Files:** all in the table but `select.rs` and `draft.rs`; `CLAUDE.md`.

**Produces:**

```rust
pub struct Source { /* as now, and */ pub locations: Arc<LocationMap> }

/// Why a session reads something else.
pub enum Change {
    /// The same text on other pages. Highlights keep their places.
    LaidOut,
    /// Other text. The highlights are looked for in it.
    Edited,
    /// Another document. Highlights, Undo and the draft go;
    /// `restore` gives those of the new one.
    Other,
}

/// The highlights and notes that were saved, and what is known of them.
#[derive(Default)]
pub struct Saved {
    pub annotations: Vec<Annotation>,
    /// The file was edited since they were last looked for.
    pub edited: bool,
    /// The pages that could not be read then.
    pub unread: Vec<usize>,
    /// Their places may be those in other text.
    pub old_places: bool,
}

pub struct Finished { pub changed: bool, pub added: Option<AnnotationId> }
/// `Changed` has the highlight or note that is another now, or gone.
pub enum Stepped { Changed(AnnotationId), Nothing, Waits }
pub struct Found {
    /// Some are not as they were: a place, a quote, or whether the text is
    /// there. A list of them is to be shown anew.
    pub changed: bool,
    /// Some have another place now, or none.
    pub relocated: bool,
}
pub enum Searched { NothingToFind, Read { unread: Vec<usize> } }

impl Session {
    pub fn new(page_count: usize, locations: Arc<LocationMap>, wake: Wake) -> Self;
    pub fn replace(&mut self, source: Source, change: Change);
    pub fn restore(&mut self, saved: Saved);

    pub fn annotations(&self) -> &Annotations;
    pub fn add_highlight(&mut self, a: Caret, b: Caret, colour: HighlightColour)
        -> Option<AnnotationId>;
    pub fn resize(&mut self, id: AnnotationId, a: Caret, b: Caret) -> bool;
    pub fn set_colour(&mut self, id: AnnotationId, colour: HighlightColour) -> bool;
    pub fn remove(&mut self, id: AnnotationId) -> bool;
    pub fn remove_note(&mut self, id: AnnotationId) -> bool;
    pub fn set_card(&mut self, id: AnnotationId, size: Option<[f32; 2]>,
        offset: Option<[f32; 2]>) -> bool;

    pub fn draft(&self) -> Option<&Draft>;
    pub fn begin_note(&mut self, id: AnnotationId) -> bool;
    pub fn begin_note_at(&mut self, at: Location);
    pub fn write_text(&mut self, text: &str);
    pub fn set_draft_colour(&mut self, colour: HighlightColour);
    pub fn finish_note(&mut self) -> Finished;
    pub fn drop_note(&mut self);
    pub fn draft_is_hidden(&self) -> bool;

    pub fn undo(&mut self) -> Stepped;
    pub fn redo(&mut self) -> Stepped;
    /// Whether there is something to undo, as far as is known now.
    pub fn can_undo(&self) -> bool;
    pub fn can_redo(&self) -> bool;
    /// Carries out the first Undo or Redo that waits, if it can be now.
    /// `None` when none is left; call it until then.
    pub fn step_waiting(&mut self) -> Option<Stepped>;

    pub fn is_looking(&self) -> bool;
    pub fn has_found(&self) -> bool;
    pub fn apply_found(&mut self) -> Found;
    pub fn take_searched(&mut self) -> Option<Searched>;
    pub fn quote_at_hand(&mut self);
    /// The list with the draft written in.
    pub fn to_save(&self) -> Vec<Annotation>;
    /// `receive`, `apply_found` and `step_waiting` until none is left.
    pub fn update(&mut self) -> Updated;
}

/// What `update` did. `stepped` has what each waiting Undo or Redo changed.
pub struct Updated {
    pub received: Received,
    pub found: Found,
    pub stepped: Vec<AnnotationId>,
}
```

With `test-util`: `annotations_mut()`, which asks nothing, and
`look_again(relocate: bool)`. The desktop tests use them where they now use
`app.annotations` and `app.anchor`. `quote`, `find_again` and `take_anchored`
are removed.

**Rules**, all as in `app.rs` today:

| Call | What it asks the text thread |
|---|---|
| `add_highlight`, `resize`, `begin_note_at`, a `finish_note` that adds a note, an Undo or Redo that changed something | quotes for those without |
| `replace` with `Edited`, `restore` with `edited` | to look for all, also in the steps of Undo |
| `replace` with `LaidOut` | what was still being asked, again |
| the other changes | nothing |

- A new request takes the place of the one under way, and looks as widely as
  that did. It also drops an answer that was received and not put in.
- `receive` drops an answer to any request but the latest.
- `apply_found` asks again if the list is another than was asked about, as
  after a new colour or a removal. Then both parts of `Found` are `false`.
- A call that begins a note finishes the one there was, and asks once.
- `undo` and `redo` finish the note being written first. They return `Waits`
  while moved highlights are looked for, unless the text thread is gone.
- `can_undo` and `can_redo` go by `next_step`. If finishing the note being
  written would change something, `can_undo` is `true` and `can_redo` is
  `false`, as `undo` and `redo` finish it first.
- `step_waiting` drops what waits if there is a draft.
- `replace` with `Edited`: first `quote_at_hand` with the old text and
  locations, then `contents_changed`, also for the draft, then the request.
- `take_searched` gives something once the text was read for all highlights and
  none is unsettled, or if there was nothing to look for.
- A draft on an annotation that is removed is dropped.

- [ ] **Step 1:** Move `Lines`, `Open` and their helpers to `testing.rs`. The
  session tests pass as before.
- [ ] **Step 2:** Add the calls with `todo!()` bodies, and these tests in
  `highlights.rs`:

```rust
fn a_new_highlight_gets_its_quote_without_being_asked_for()
fn a_highlight_follows_its_text_into_an_edited_file()
fn a_highlight_whose_text_is_gone_is_kept_and_found_when_the_text_is_back()
fn a_new_layout_goes_on_looking_for_moved_highlights()
fn another_document_has_none_of_the_highlights_or_steps_of_the_old_one()
fn a_change_after_an_answer_came_keeps_the_answer_out() // then found by the next
fn a_note_being_written_follows_its_text_when_the_file_is_edited()
fn a_note_being_written_is_saved_but_is_no_step_of_undo() // to_save, then undo
fn beginning_a_note_finishes_the_one_before()
fn an_emptied_note_is_removed_and_an_empty_new_one_leaves_nothing()
fn undo_waits_while_moved_highlights_are_looked_for() // Waits, then Changed
fn a_note_begun_after_a_waiting_undo_drops_it()
fn undo_does_not_wait_for_a_text_thread_that_is_gone()
fn pages_that_can_not_be_read_are_reported_once() // Read { unread: [1] }
fn a_document_without_highlights_has_nothing_to_find()
fn a_restored_document_that_was_edited_is_looked_through() // new, replace, restore
fn a_quote_that_comes_later_is_a_change_but_not_a_move()
fn undo_and_redo_are_offered_only_when_they_would_do_something() // also a draft
fn update_puts_in_what_was_found_and_steps_back()
```

- [ ] **Step 3:** Run `cargo nextest run -p noido-session`: the new ones fail
  at `todo!()`.
- [ ] **Step 4:** Write the bodies, from `anchor_with`, `quote_at_hand`,
  `to_anchor`, `with_new_spot`, `update_anchoring`, `draft_is_hidden`,
  `may_hide` and `step_changes` in `app.rs`, and `write`, `write_new`,
  `commit` and `written` in `notes.rs`. Run again: all pass.
- [ ] **Step 5:** Move the desktop over:
  - `Cards::{write, write_new, toggle, step, close, commit}` take
    `&mut Session` instead of `&mut Annotations`; `draft_is`, `draft_card`,
    `shown`, `held` and `forget_gone` take `&Session`. `draft`, `added` and
    `written` go. `commit` is `finish_note` and then `forget_gone`.
  - `replace_version` takes a `Change` and passes it on: `relaid` has
    `LaidOut`, `reload` has `Edited`, `show_moved` has `Other`.
  - `app.locations` is an `Arc<LocationMap>`.
  - `restore` computes `old_places` first, as `distrust_name` changes the slot,
    and `edited` and `unread` after that. Without a saved state,
    `with_persistence` still calls `Session::restore`, with an empty list.
  - `with_session` comes before `with_persistence`. Tests with the other order
    change it. A `debug_assert!` says that the session it replaces has no
    highlights.
  - A new `note_searched` passes `take_searched` on to the slot:
    `NothingToFind` calls `set_anchored`; `Read` calls `set_searched`, and
    clears `persistence.saved` if that returned `true`. It is called after
    `restore`, after `rekey` in `reload`, in `stepped` and in
    `update_anchoring`.
  - `update_anchoring` keeps this order: hold the card if `has_found`;
    `apply_found`; let go of the card if it is where it was; `note_searched`;
    finish a hidden draft whose card isn't held; `step_waiting` until `None`,
    with `stepped` after each `Changed`. The desktop has no use for the id in it.
- [ ] **Step 6:** Run `cargo nextest run -p gui-egui -p noido-session` and
  `just lint`: all pass. Compare the desktop tests with those before the
  commit: no expectation differs. Run the random test of notes with more
  seeds: `NOIDO_SEEDS=0..1000`, in `note_writing.rs`.
- [ ] **Step 7:** Break each rule in the list above in turn, and see a session
  test fail. Add a test where none does.
- [ ] **Step 8:** Add highlights, notes and Undo to the line about
  `noido-session` in `CLAUDE.md`. Commit: `session: keep highlights, notes and
  Undo with the open document`.

### Task 5: a list of all highlights and notes

Android shows them in a list. The desktop has none, so this is new code, and
only tests use it until then.

**Files:** `noido-session/src/highlights.rs`.

**Produces:**

```rust
/// A highlight or note in the list of all.
pub struct Listed<'a> {
    pub id: AnnotationId,
    /// Its colour, note, quote and place, and whether its text is gone.
    pub annotation: &'a Annotation,
    /// The page it starts on; `None` if its text is gone.
    pub page: Option<usize>,
}
impl Session { pub fn list(&self) -> Vec<Listed<'_>>; }
```

- [ ] **Step 1:** Write the tests, and see them fail:
  `the_list_is_in_the_order_of_the_text` (made in another order; two at the
  same place are in the order they were made) and
  `a_highlight_whose_text_is_gone_is_listed_where_it_was_without_a_page`.
- [ ] **Step 2:** Sort by `span()` and then by id. The note being written isn't
  in the list until it is finished; the app has it from `draft`.
- [ ] **Step 3:** Run the tests: they pass. Commit: `session: list all
  highlights and notes in the order of the text`.

### Task 6: a random test

**Files:** `noido-session/src/highlights.rs`.

- [ ] **Step 1:** Write `highlights_stay_on_their_words_at_random`: 60 seeds of
  40 steps, with a seeded generator like `Dice` in the desktop tests. A step is
  one of: add a highlight, resize, recolour, remove, begin a note, write in
  it, finish it, Undo, Redo, edit the text (add, remove or move a line), lay it
  out anew, or take in the answers. Every word in the text is different, so a
  highlight on the wrong words is noticed. After each time that all answers are
  in: every highlight that is found has the words it was put on, and one is
  hidden only if its words are gone. At the end, Undo to the start and Redo to
  the end give the same lists as were there. A failure prints the seed and the
  steps.
- [ ] **Step 2:** See it fail with `contents_changed` left out of `replace`,
  and with the old answer put in after a change. Put both back: it passes.
- [ ] **Step 3:** Commit: `session: test highlights and Undo in random order`.
  Saving is added to the test in step 3.

### Task 7: check the whole

- [ ] **Step 1:** Run `just check`, `just android-check` and
  `just android-build`: all succeed. Note the size of the Android library.
- [ ] **Step 2:** `cargo tree -p noido-session` has no egui, eframe or winit.
- [ ] **Step 3:** One review of the whole by a fresh Opus agent, commit
  messages and PR text included. The Android agent reads Tasks 4 and 5.
- [ ] **Step 4:** `just build`. By hand: highlight, recolour and resize; write
  a note and undo it; edit a markdown file while a note is being written in it;
  press Undo right after such an edit; change the text size with a note open;
  quit while writing a note, and open the document again.
- [ ] **Step 5:** Hand over to the orchestrator as one pull request.
