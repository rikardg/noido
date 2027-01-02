# Ids and dates for highlights and notes

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task by task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** Each highlight and note is saved with a permanent id, and when it
was made and last changed.

**Architecture:** `Annotation` gets one new field, a `Record` with the id and
the dates. `Annotations` notes which ones a change touched, and `stamp` gives
those their id and dates. `Session` changes the list only through one helper
that stamps right after, so no place can forget it. `noido-state` reads and
writes the record as three fields of the row.

**Tech stack:** Rust 2024. New dependency of `noido-session`: `uuid` with the
feature `v4`, a package that is in `Cargo.lock` already.

**Spec:** `docs/superpowers/specs/2027-01-02-annotation-ids-design.md`

## Global constraints

- `id` is a random UUID (version 4) as text; any text that is read is kept.
- `created` and `changed` are in UTC, to the second.
- `AnnotationId` stays a `u64`.
- No new calls for the apps to make, and nothing new on the screen.
- `noido-core` has no clock and no random numbers.
- Builds use `nice`, `-j 4` and `CARGO_INCREMENTAL=0`, one at a time.

## Review focus

- A note left open without typing: one save, then none (task 3).
- A file with a broken id or date: the highlight is there all the same
  (task 2).
- A file moved or replaced, where entries are compared: a note is the same
  with or without its record (task 2).
- Undo of a removal: the same id and `created` (tasks 1 and 3).
- Two rows with the same id: the later one gets another (tasks 1 and 3).

### Task 1: The record in `noido-core`

**Files:** `crates/noido-core/src/annotations.rs`, `lib.rs` (export), and the
places that list all fields of an `Annotation`.

**Produces:**

```rust
/// Seconds since 1970 in UTC.
pub type Seconds = u64;
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub id: Option<String>,
    pub created: Option<Seconds>,
    pub changed: Option<Seconds>,
}
// Annotation: pub record: Record
impl Annotations {
    /// Gives those that were changed since the last call their record.
    pub fn stamp(&mut self, now: Seconds, new_id: impl FnMut() -> String);
    /// Gives an id to those without one, and to the later of two with the same.
    pub fn give_ids(&mut self, new_id: impl FnMut() -> String);
}
```

- [ ] Tests, each watched failing: a new one gets id, `created` and `changed`;
  colour, note text, range, adding and removing a note set only `changed`;
  `set_card`, `anchored`, `fill_quotes` and `contents_changed` set nothing;
  Undo and Redo keep id and `created` and set `changed`, also for a removal;
  one without dates keeps `created` empty after a change; a change that
  changes nothing sets nothing; `give_ids` sets no dates and leaves the first
  of two with the same id alone; `without_steps` keeps the records.
- [ ] Implement with a list of touched ids in `Annotations`, filled by `add`,
  `record_change` and `step`, and emptied by `stamp`.
- [ ] Tests of the crate pass. Commit `core: add ids and dates to highlights
  and notes`.

### Task 2: Reading and writing in `noido-state`

**Files:** `crates/noido-state/src/lib.rs`; a new `crates/noido-state/src/date.rs`
for seconds to and from a TOML date.

**Consumes:** `Record`, `Seconds`.

**Produces:** `date::to_toml(Seconds) -> Option<toml::value::Datetime>` and
`date::from_toml(&toml::value::Datetime) -> Option<Seconds>`.

- [ ] Tests, each watched failing: the three fields are written as in the spec
  and read back, on a highlight and on a note; a date with another offset is
  converted; one without an offset, a text, and a date before 1970 count as
  unknown; an id that isn't text counts as none; none of these costs the
  highlight; a file without the fields loads as before; `has_all_of`,
  `has_notes_of` and `Work::is` see no difference between a row with and
  without a record; leap days and the years 1970 and 2100 convert both ways.
- [ ] Implement with `Option<toml::Value>` fields on both row types, as
  `anchored_in` has.
- [ ] Tests of the crate pass. Commit `state: save ids and dates with
  highlights and notes`.

### Task 3: Giving them in `noido-session`

**Files:** `crates/noido-session/src/highlights.rs`, `draft.rs`, `session.rs`,
`Cargo.toml`, the workspace `Cargo.toml`.

**Consumes:** `stamp`, `give_ids`.

**Produces:** `Session::set_clock(impl Fn() -> Seconds + Send + 'static)`, for
tests only (`test-util`).

- [ ] Tests, each watched failing: a highlight and a note get a UUID and the
  time; a change sets `changed`, before the text thread is asked; a saved
  highlight without an id gets one that is on disk after the next timed save,
  and the same after another opening; a note left open is saved once while the
  clock goes on, and its id is the same once finished; opening a note without
  typing leaves its dates alone; typing starts no new search; a new version of
  the file keeps records. The random test also checks that ids are unique, and
  that neither id nor `created` changes.
- [ ] Implement: a helper `Highlights::change` that runs a closure on the list
  and stamps it; `Draft` keeps its id, when it was begun and when its text
  last changed, and `finish` stamps with those. `Draft::spot` leaves them out.
- [ ] `just lint`, `just fmt`, `just test` pass. Break the code on purpose, one
  rule at a time, and see a test fail for each. Commit `session: give
  highlights and notes ids and dates`.

### Task 4: Review

- [ ] A fresh reviewer on Opus reads the whole change, the commit messages and
  the PR text. Fix what is Critical or Important test-first.
- [ ] Hand over to the orchestrator; tell the Android agent once merged.
