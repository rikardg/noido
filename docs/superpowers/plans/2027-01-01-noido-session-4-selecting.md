# The crate noido-session, step 4: selecting text and drawing highlights

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task by task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** An app can select text, draw highlights and notes, and find the one
under a finger, by giving `Session` a page and a point. In the background it
can let go of the page text it doesn't need.

**Architecture:** A new file `on_page.rs` in `noido-session` has the calls.
They read only text that is at hand, and give plain data for one page at a
time. The rules themselves stay in `noido-core` and `noido-text`, where they
are now. The text thread gets a command to close its document until it is
needed again.

**Tech stack:** Rust 2024, the crates of the workspace. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-30-noido-session-design.md`, step 4
of 5: "Selecting text and drawing highlights" and "Memory".

## Global constraints

- No change for desktop readers. Desktop tests keep their expectations.
- Points and rectangles are in points of the page as it is shown, turned and
  scaled, from its top left corner with y downwards.
- No call waits for the text of a page or for the disk.
- No egui type in the interface of `noido-session`. It has no thread of its
  own and no timer.
- Tests don't assert speed; a wait that guards against a hang is 30 s.
- Builds use `nice`, `-j 4` and `CARGO_INCREMENTAL=0`, one at a time.

## Decisions that the spec leaves open

- **The calls don't ask for text.** The spec has each call ask for the text it
  misses. Here it only answers `Err(Unread(page))`, and the app asks with
  `want_text`, as it does for the pages in view anyway. The sidebar thumbnails
  are the reason: they show highlights only where the text is at hand, and
  would otherwise have the whole document read.
- **A page without highlights and notes needs no text.** `marks_on` then
  answers at once that there are none. So an app that shows a document nobody
  has marked doesn't have its text read at all, which saves memory and battery
  on a phone.
- **The session knows the page sizes.** A point outside a page is the start or
  the end of that page, so `Source` gets the sizes from the engine instead of
  the number of pages. The session turns and scales them itself, so that they
  are right after a page is turned.
- **Carets for a selection, a place for a note.** A selection is two `Caret`s,
  as `add_highlight` takes. They hold until the next `replace`. A point for a
  note gives the `Location` that `begin_note_at` takes.
- **A finger may miss, but not by much.** `mark_at` and `word_at` take how far
  from the point a highlight or a word may be. So a long press in a wide margin
  selects nothing. A highlight right under the point always wins. The desktop
  keeps what it has: a click finds only the highlight under it, and a double
  click the nearest word, however far.
- **Note icons are the app's.** The session gives the caret that an icon
  belongs to. How large the icon is, and whether a finger is on it, is up to
  the app.
- **The text thread stays when memory is released.** The spec starts a new
  thread. Instead, the thread closes its document once it has nothing to do,
  and opens it again for the next request. So no request is lost in between,
  and the session needn't know what the thread is doing.

## Review focus

- The point is between two pages, left of the text, below the last line of the
  first of two columns, or on a page without text. (Tasks 1 and 3)
- A page is turned or scaled, and then tapped. (Task 3)
- A selection goes over several pages, and the text of one in the middle has
  been let go of: the answer names that page. (Task 3)
- Two highlights overlap, and a highlight has a note that is being written for
  the first time. (Task 4)
- A document without highlights is read from start to end: its text isn't
  asked for. (Task 4)
- Memory is released during a search, while highlights are looked for, and
  twice in a row; then something is asked for. (Task 6)

## Files

| File | What it has |
|---|---|
| `crates/noido-core/src/selection.rs` | `spot_at` takes the size of the page |
| `crates/noido-core/src/hits.rs` | `Hits::current_on` |
| `crates/noido-core/src/annotations.rs` | `at_point` with a reach |
| `crates/noido-text/src/page.rs` | `PageText::line_ranges` |
| `crates/noido-session/src/on_page.rs` | the calls of this step, with their tests |
| `crates/noido-session/src/session.rs` | `Source::page_sizes`, `release_memory` |
| `crates/noido-render/src/text.rs` | `TextSearcher::release` |
| `gui-egui/src/app.rs`, `sidebar.rs`, `notes.rs` | draw from the calls; `note_location` and `icon_anchor` go |

`gui-egui` is in `crates/frontends/`.

---

### Task 1: place a point without a layout

`spot_at` takes a `Layout`, but only to know how large the page is.

**Files:** `noido-core/src/selection.rs`, `hits.rs`; callers in
`gui-egui/src/select.rs` and `app/tests/highlights.rs`.

**Produces:**

```rust
/// As now. `size` is that of the page; `None` if there is no such page.
pub fn spot_at(size: Option<Size>, p: DocPoint, text: PageTextState) -> Spot;

impl Hits {
    /// Which of the hits on `page` is the current one, if it is there.
    pub fn current_on(&self, page: usize) -> Option<usize>;
}
```

- [ ] **Step 1:** Write `the_current_hit_is_counted_on_its_page`: with hits on
  pages 1, 1 and 3 and the second current, `current_on` is `Some(1)` for page 1
  and `None` for pages 2 and 3. See it fail.
- [ ] **Step 2:** Write `current_on`, and change `spot_at` and its callers.
- [ ] **Step 3:** Run `cargo nextest run -p noido-core -p gui-egui`: all pass.
- [ ] **Step 4:** Commit: `core: place a point on a page without the layout`.

### Task 2: give the session the page sizes

**Files:** `noido-session/src/session.rs`, `testing.rs`; `document.rs` and
`app.rs` in `gui-egui`, and its tests.

**Produces:**

```rust
pub struct Source {
    // engine, bytes, transforms, locations: as now. Instead of `page_count`:
    /// The size of each page, neither turned nor scaled. They have to be
    /// those that the app shows the pages by, also for a page whose own size
    /// can't be read: points on it would be off otherwise.
    pub page_sizes: Vec<Size>,
}

impl Session {
    /// The size of `page` as it is shown, turned and scaled.
    pub fn page_size(&self, page: usize) -> Option<Size>;
}
```

`Session::new` still takes the number of pages. Until `replace` there are no
sizes.

- [ ] **Step 1:** Write `a_page_has_the_size_it_is_shown_in`: a page of 612 by
  792 is 792 by 612 after a quarter turn in the shared transforms, and 306 by
  396 at a scale of 0.5. After `replace` with other sizes, it has those. See it
  fail.
- [ ] **Step 2:** Implement it. The desktop passes `info.engine_sizes`.
- [ ] **Step 3:** Run `cargo nextest run -p noido-session -p gui-egui`: all
  pass.
- [ ] **Step 4:** Commit: `session: know how large the pages are`.

### Task 3: select text by points

**Files:** `noido-session/src/on_page.rs` (new), `lib.rs`.

**Produces:**

```rust
/// The text of this page isn't at hand. Ask for it with
/// [`Session::want_text`]; the app is woken when it has come. A page that
/// can't be read comes as one without text. Nothing comes any more once
/// [`Session::is_gone`] says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unread(pub usize);

impl Session {
    /// The caret nearest to `p`: for an end of a selection. Above or left of
    /// the page it is the start of the page, below or right of it the end.
    pub fn caret_at(&self, p: DocPoint) -> Result<Caret, Unread>;
    /// The word at `p`, or else the nearest one within `reach` points; `None`
    /// if there is none, or outside the page.
    pub fn word_at(&self, p: DocPoint, reach: f32)
    -> Result<Option<(Caret, Caret)>, Unread>;
    /// Where a note put at `p` goes, for `begin_note_at`: the nearest place in
    /// the text. `None` outside the page, or on a page without text.
    pub fn note_place_at(&self, p: DocPoint) -> Result<Option<Location>, Unread>;
    /// The text between two carets, in either order, as it is copied.
    pub fn text_between(&self, a: Caret, b: Caret) -> Result<String, Unread>;
    /// What of that is on `page`: a rectangle for each line.
    pub fn areas_between(&self, a: Caret, b: Caret, page: usize) -> Result<Vec<Rect>, Unread>;
}
```

A page that doesn't exist has no text and is never `Unread`: nothing would
come. `text_between` names the first page it misses. An app that copies many
pages asks for all of them, from the one caret to the other.

- [ ] **Step 1:** Write the tests, and see them fail:
  - `a_point_finds_the_nearest_text`: on a letter, between two lines, and in
    the left margin;
  - `a_point_off_the_page_is_its_start_or_end`: above it `(page, 0)`, below it
    `(page + 1, 0)`; also for the last page;
  - `a_point_on_a_turned_page_finds_the_text_shown_there`;
  - `a_page_without_text_has_nothing_to_select`: `word_at` and `note_place_at`
    are `Ok(None)`, and the text from above the page to below it is empty;
  - `a_long_press_in_the_margin_selects_no_word`: 30 points from the nearest
    word, with a reach of 10 there is none, with 40 it is that word, and on the
    word itself it is there with a reach of 0;
  - `text_that_is_not_there_is_said_so`: `Err(Unread(1))` before `want_text(1)`
    and its answer, and `Ok` after them;
  - `text_over_three_pages_names_the_one_that_is_missing`;
  - `a_selection_has_an_area_for_each_line`: in either order of the carets, and
    none on a page beside it;
  - `a_place_for_a_note_is_where_its_icon_goes`: `begin_note_at` with it,
    write, finish: the caret of the note is the one nearest to the point, also
    in text that reflows.
- [ ] **Step 2:** Implement them with `spot_at`, `PageText::word_at`,
  `Selection::text` and `PageText::rects`.
- [ ] **Step 3:** Run `cargo nextest run -p noido-session`: all pass.
- [ ] **Step 4:** Commit: `session: select text by points on a page`.

### Task 4: what to draw on a page

**Files:** `noido-session/src/on_page.rs`; `noido-core/src/annotations.rs`;
`noido-text/src/page.rs`.

**Produces:**

```rust
/// A highlight or a note, as it is drawn on one page.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub id: AnnotationId,
    /// `None` for a note without a colour.
    pub colour: Option<HighlightColour>,
    /// A rectangle for each highlighted line; none for a note at a spot.
    pub areas: Vec<Rect>,
    /// The caret that the icon of its note belongs to, without a width; `None`
    /// if it has no note, or if the icon is on another page. A note that is
    /// being written counts.
    pub icon: Option<Rect>,
}

/// A line of text on a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// As on the page, but without a soft hyphen at its end.
    pub text: String,
    /// Its characters on the page, to make carets of.
    pub chars: Range<usize>,
    pub area: Rect,
}

impl Session {
    /// The highlights and notes on `page`, in the order they are drawn: a
    /// later one is on top. Those whose text is gone aren't on any page. Where
    /// there are none, the text of the page isn't needed to say so.
    pub fn marks_on(&self, page: usize) -> Result<Vec<Mark>, Unread>;
    /// The caret for the icon of the new note being written, if it is on
    /// `page`. It isn't in the document yet, and has no id. Needs no text if
    /// it isn't on `page`.
    pub fn new_note_on(&self, page: usize) -> Result<Option<Rect>, Unread>;
    /// The highlight under `p`: of several the shortest, and of those the
    /// newest. If there is none, the nearest within `reach` points; only among
    /// equally near ones does the shortest win. Where the page has no
    /// highlights, its text isn't needed.
    pub fn mark_at(&self, p: DocPoint, reach: f32) -> Result<Option<AnnotationId>, Unread>;
    /// The lines of `page` in the order they are read and selected, for
    /// screen readers.
    pub fn lines_on(&self, page: usize) -> Result<Vec<Line>, Unread>;
}

impl PageText {
    /// The characters of each line, without its newline.
    pub fn line_ranges(&self) -> impl Iterator<Item = Range<usize>> + '_;
}
```

`Annotations::at_point` gets the `reach`. Search hits need no call: they have
their rectangles, in `search().hits().on_page(page)`.

- [ ] **Step 1:** Write the tests, and see them fail:
  - `a_highlight_over_two_pages_has_areas_on_both`, and its icon only where it
    ends;
  - `marks_come_in_the_order_they_are_drawn`;
  - `a_highlight_whose_text_is_gone_is_on_no_page`;
  - `a_page_without_highlights_needs_no_text`: with a highlight on page 1 only,
    `marks_on(0)`, `new_note_on(0)` and `mark_at` on page 0 answer that there is
    nothing, and the engine has not been asked to open the document;
  - `a_first_note_being_written_has_its_icon`: after `begin_note` on a
    highlight without a note, and no longer after `drop_note`;
  - `a_new_note_has_its_icon_before_it_is_finished`;
  - `a_finger_beside_a_highlight_finds_it`: with a reach of 10, 8 points
    beside it finds it and 12 doesn't; with a reach of 0, 1 point beside it
    doesn't; one right under the point wins over a shorter one beside it;
  - `the_lines_of_a_page_are_those_shown`: their text and areas; a soft hyphen
    isn't in the text, and the carets of `chars` select the line; a page
    without text has no lines.
- [ ] **Step 2:** Implement them.
- [ ] **Step 3:** In `highlights_stay_on_their_words_at_random`, after each
  step and for each page at hand: the characters under the `areas` of each mark
  are those of the highlight on that page, and `mark_at` in the middle of an
  area finds a highlight that covers that point. Run 4000 seeds: all pass.
- [ ] **Step 4:** Break each of these on purpose, and see a test fail: the
  orphaned ones are left out; the icon is only where the highlight ends; the
  one under the point goes first.
- [ ] **Step 5:** Commit: `session: say what to draw on a page`.

### Task 5: the desktop draws from the session

**Files:** `gui-egui/src/app.rs`, `sidebar.rs`, `notes.rs`.

- [ ] **Step 1:** `app.rs`: the loop over the visible pages draws from
  `marks_on`. The highlight being edited still follows the selection, by
  `areas_between`. The selection uses that too. The icon of a note being
  written is still drawn last, and so on top.
- [ ] **Step 2:** `sidebar.rs`: the thumbnails draw from `marks_on`, and nothing
  for `Unread`. They ask only for the text of pages with highlights, as now.
- [ ] **Step 3:** The three places that use `note_location` use `note_place_at`,
  and the current hit is drawn by `current_on`. `note_location` and
  `notes::icon_anchor` go.
- [ ] **Step 4:** Run `cargo nextest run -p gui-egui` and `just lint`: all pass,
  and no expectation in a desktop test differs from before.
- [ ] **Step 5:** Commit: `egui: draw highlights and notes from the session`.

### Task 6: release memory

**Files:** `noido-render/src/text.rs`, `noido-session/src/session.rs`.

**Produces:**

```rust
impl TextSearcher {
    /// Closes the document, and lets go of its text, once all that was asked
    /// for is answered. The next request opens it again.
    pub fn release(&self);
}

impl Session {
    /// Lets go of page text but for the pages that are `needed`, and has the
    /// text thread close its document until it is needed again. Hits,
    /// highlights, counts and Undo stay. Call
    /// [`save_and_wait`](Self::save_and_wait) first: it takes the quotes of new
    /// highlights from the text at hand.
    pub fn release_memory(&mut self, needed: impl Fn(usize) -> bool);
}
```

The thread keeps its counts, and which pages couldn't be read, over a release.
A request that comes before it is idle is answered first. Text that is on its
way to the session still comes. If the document can't be opened again, the
thread ends as it does when the first opening fails, and `is_gone` says so.

- [ ] **Step 1:** Write the tests, and see them fail. In `noido-render`, with an
  engine that counts its open documents:
  - `a_released_document_is_closed_and_opened_for_the_next_request`;
  - `a_release_waits_for_the_search_under_way`: all its hits come;
  - `counts_stay_when_memory_is_released`: no page is read twice for them;
  - `a_document_that_cannot_be_opened_again_is_gone`.

  In `noido-session`:
  - `released_text_is_read_again_when_wanted`;
  - `pages_that_are_needed_keep_their_text`;
  - `highlights_hits_and_undo_stay_when_memory_is_released`, also when they
    were being looked for;
  - `releasing_twice_is_releasing_once`;
  - `text_on_its_way_at_a_release_still_comes`: asked for before the release
    and received after it, and let go of by the next release; `want_text` asks
    for it again after that.
- [ ] **Step 2:** Implement it. `TextSearcher::start` opens the document in a
  loop around the worker, which ends either because nobody listens or because
  it was released.
- [ ] **Step 3:** Add `release_memory` to the steps of the random test, and run
  4000 seeds: all pass.
- [ ] **Step 4:** Commit: `session: release page text in the background`.

### Task 7: check the whole

- [ ] **Step 1:** Run `just check`, `just android-check` and
  `just android-build`: all succeed. Note the size of the Android library.
- [ ] **Step 2:** `cargo tree -p noido-session` has no egui, eframe or winit.
- [ ] **Step 3:** Add selecting, and what to draw on a page, to the line about
  `noido-session` in `CLAUDE.md`.
- [ ] **Step 4:** Change the spec where the plan decides otherwise: the app
  asks for missing text, and the text thread stays when memory is released.
  Commit: `Spec: let the app ask for page text when selecting`.
- [ ] **Step 5:** One review of the whole by a fresh Opus agent, commit messages
  and PR text included. The Android agent reads Tasks 3, 4 and 6.
- [ ] **Step 6:** `just build`. By hand, or as stories if those are there by
  then: highlights look the same on the page and in the thumbnails; resize a
  highlight over a line break; write the first note of a highlight and see its
  icon; rotate a page with a highlight and a note, then click both.
- [ ] **Step 7:** Hand over to the orchestrator as one pull request.
