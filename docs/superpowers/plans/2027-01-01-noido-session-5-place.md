# The crate noido-session, step 5: the reading place

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task by task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** An app without a `View` can save where the reader is through
`Session`, and get it back at the next opening and after a change of text size.

**Architecture:** `View::restore_in` in `noido-core` has the rule for where a
saved document opens. That rule becomes a function of its own, which both
`View` and `Session` call. The place is saved where it is now, in the `view`
and `anchor` of `DocState`, so the format on disk doesn't change.

**Tech stack:** Rust 2024, the crates of the workspace. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-30-noido-session-design.md`, step 5
of 5: "The reading place".

## Global constraints

- No change for desktop readers. Desktop tests keep their expectations.
- Points are in points of the page as it is shown, turned and scaled, from its
  top left corner with y downwards.
- No call waits for the text of a page or for the disk.
- No egui type in the interface of `noido-session`.
- Builds use `nice`, `-j 4` and `CARGO_INCREMENTAL=0`, one at a time.

## Decisions that the spec leaves open

- **The desktop shares the rule, not the calls.** It already saves the place
  with its zoom and page arrangement, through `set_state`. `View` also keeps a
  place waiting until the window has a size. Going through `set_place` and
  `place` would add a second way to do the same.
- **The place is asked for, not handed out at opening.** `place` can be called
  at any time. So it also says where to go after `replace` with
  `Change::LaidOut`, when the reader has picked another text size.
- **Only the reader moves the place.** The app calls `set_place` when the
  reader has moved, and not after it has put the pages back itself. Otherwise
  the place would move to an earlier word with each change of text size, as
  the top line of the screen often starts before the saved word.
- **Android hands over its own place once.** When the app still has a place of
  its own for the document, it calls `set_place` with it right after `keep_in`,
  whatever `place` says. It removes its own once a save has landed. Going by
  `place` being `None` would be wrong: if a highlight was saved first, the
  document has the top of page 1 as its place.
- **Words that are gone.** If the saved character isn't in the text any more,
  the saved point is used, brought onto a page that exists. The desktop does
  that now.

## Review focus

- The point is not a number, or is outside the page or the document. A saved
  NaN would also never equal itself, and the document would be saved again and
  again. (Task 2)
- The text size is changed several times without the reader moving. (Task 2)
- The file got shorter, in the same layout. (Tasks 1 and 2)
- The document has a turned page, pins and history from the desktop, and only
  its place is changed. (Task 2)
- A page has only a picture, so the first character comes from a later page.
  (Task 2)

## Files

| File | What it has |
|---|---|
| `crates/noido-core/src/place.rs` | `Resume`, and the rule |
| `crates/noido-core/src/view.rs` | `restore_in` uses the rule |
| `crates/noido-session/src/reading_place.rs` | `set_place` and `place`, with their tests |
| `crates/noido-session/src/session.rs` | `Source::layout_key` |
| `gui-egui/src/app.rs`, `document.rs`, `app/tests/mod.rs` | give the layout key |

`gui-egui` is in `crates/frontends/`.

---

### Task 1: one rule for where a document opens

**Files:** `noido-core/src/place.rs`, `view.rs`, `lib.rs`.

**Produces:**

```rust
/// Where a document opens that was read before.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Resume {
    /// The point that was saved.
    Point(DocPoint),
    /// The left edge of the top of the line that has the saved character:
    /// the pages are laid out in another way now.
    Line(DocPoint),
}

/// `saved` and `anchor` as they were saved, for a document laid out as
/// `layout`, with characters where `map` says. `size` gives the size of a
/// page. `None` without pages.
pub fn resume(
    saved: DocPoint,
    anchor: Option<&ViewAnchor>,
    layout: Option<&str>,
    map: &LocationMap,
    page_count: usize,
    size: impl Fn(usize) -> Option<Size>,
) -> Option<Resume>;

/// `p` brought onto a page that exists; what isn't a finite number is 0.
pub fn clamp_to_page(
    p: DocPoint,
    page_count: usize,
    size: impl Fn(usize) -> Option<Size>,
) -> Option<DocPoint>;
```

It is `Line` if there is an anchor whose character is in `map`, and either the
layout differs or the saved page is gone. Otherwise it is `Point`, clamped.

- [ ] **Step 1:** Write the tests in `place.rs`, and see them fail:
  - `the_same_layout_resumes_at_the_very_point`: page 1, x 3.25, y 123.5 comes
    back as `Point` with the same numbers;
  - `another_layout_resumes_at_the_line_of_the_character`: `Line`, x 0 and y the
    top of the line;
  - `a_page_that_is_gone_resumes_at_the_character`, in the same layout: `Line`;
  - `a_character_that_is_gone_leaves_the_point`: `Point` on the last page;
  - `a_damaged_point_is_brought_onto_the_page`: NaN becomes 0, y -40 becomes 0,
    y 9000 becomes the height of the page.
- [ ] **Step 2:** Write `clamp_to_page`, moved from `View::clamped_point`, and
  `resume`. `View::clamped_point` calls the first. `View::restore_in` calls
  `resume`, and goes to the line if that is the answer.
- [ ] **Step 3:** Run `cargo nextest run -p noido-core -p gui-egui`: all pass,
  with the tests of `restore_in` in `reflow_tests.rs` unchanged.
- [ ] **Step 4:** Commit: `core: decide where a document opens without a view`.

### Task 2: the session keeps the place

**Files:** `noido-session/src/reading_place.rs` (new), `session.rs`, `lib.rs`,
`testing.rs`, and the places in `gui-egui` that make a `Source`.

**Consumes:** `resume`, `clamp_to_page` and `Resume` from Task 1.

**Produces:**

```rust
pub struct Source {
    // as now, and:
    /// The key of the layout that the pages are in, from
    /// `Document::layout_key`.
    pub layout_key: Option<String>,
}

impl Session {
    /// The reader has moved to `p`, a point that the app chooses. `first` is
    /// the first character in view in text that reflows. Without text from `p`
    /// on, it is the next there is, or else the last before. It is `None` only
    /// on fixed pages and in a document without text. Not for pages that the
    /// app has moved by itself, such as after a change of text size: the place
    /// would creep.
    ///
    /// It is saved like all else, so call
    /// [`save_settled`](Self::save_settled) or [`update`](Self::update) after
    /// it. Comes after [`replace`](Self::replace).
    pub fn set_place(&mut self, p: DocPoint, first: Option<Location>);

    /// Where the reader was, on the pages as they are now. `None` if nothing is
    /// saved for the document, or if it has no pages. Also `None` before
    /// [`replace`](Self::replace) and [`keep_in`](Self::keep_in), which says
    /// nothing of what is saved. A document that had only a highlight saved
    /// gives the top of page 1.
    pub fn place(&self) -> Option<Resume>;
}
```

`set_place` changes only `view.centre` and `anchor` in the state, with the
session's own layout key in the anchor. It starts from `DocState::default()` if
there is no state. `Resume` is exported from `noido-session` as well.

- [ ] **Step 1:** Write the tests, and see them fail. Each opens anew from the
  disk where it says so:
  - `a_place_comes_back_exactly_however_often`: set, save, open anew, and set
    what came back; ten times, with the point equal each time;
  - `another_text_size_gives_the_top_of_the_line`: the same lines with three
    instead of five on a page and another layout key;
  - `text_sizes_in_a_row_keep_the_place`: five layouts by `Change::LaidOut`
    without `set_place`, then the first again: the very point;
  - `a_new_place_after_a_new_layout_is_in_that_layout`: set after `replace`, and
    it comes back as a `Point`;
  - `a_place_leaves_the_rest_of_the_state_alone`: pins, history, a turned page,
    zoom and frame are equal before and after;
  - `a_place_on_a_fixed_page_has_no_anchor`;
  - `a_shorter_file_gives_a_page_that_exists`;
  - `a_place_that_is_no_number_is_saved_once`: after NaN, `is_saved` is true
    once the save has landed;
  - `a_picture_page_keeps_its_point_and_goes_by_the_next_words`: `first` is on
    the page after `p`;
  - `a_new_document_has_no_place_until_one_is_set`;
  - `a_place_set_after_a_saved_highlight_wins`: first `place` is the top of
    page 1; after `set_place` it is the new one, and the highlight is still
    there, also when opened anew;
  - `a_file_that_became_shorter_while_open_gives_a_page_that_exists`, by
    `Change::Edited`;
  - `a_document_moved_to_the_path_brings_its_place`, by `restore_moved`.
- [ ] **Step 2:** Implement both calls, and give the layout key wherever a
  `Source` is made.
- [ ] **Step 3:** Add a step to the random test that sets a place, and check
  after each opening from the disk that the place is the one set last: the very
  point in the same layout, and the line of its character in another. Run 4000
  seeds: all pass.
- [ ] **Step 4:** Run `cargo nextest run -p noido-session -p gui-egui` and
  `just lint`: all pass.
- [ ] **Step 5:** Commit: `session: remember where the reader is`.

### Task 3: check the whole

- [ ] **Step 1:** Run `just check`, `just android-check` and
  `just android-build`: all succeed.
- [ ] **Step 2:** `cargo tree -p noido-session` has no egui, eframe or winit.
- [ ] **Step 3:** Add the reading place to the line about `noido-session` in
  `CLAUDE.md`, and to the spec that `place` can be asked for at any time and
  that Android hands over its own place once. Commit:
  `Spec: let the app ask for the reading place at any time`.
- [ ] **Step 4:** One review of the whole by a fresh Opus agent, commit messages
  and PR text included. The Android agent reads Task 2.
- [ ] **Step 5:** Hand over to the orchestrator as one pull request. What the
  desktop does is unchanged and covered by its tests, so there is nothing to
  check by hand.
