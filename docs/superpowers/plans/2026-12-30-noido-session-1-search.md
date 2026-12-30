# The crate noido-session, step 1: search and page text

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task by task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** a crate `noido-session` that chooses the engine for a file, owns the
text thread, searches, and keeps the text of the pages in use, with the
desktop using it for all of that.

**Architecture:** `Session` is one open document. It owns the handle to the
text thread, a `Search` (query and hits, no thread) and a `Texts` (page text).
The app reads the last two through `&`, and changes them only by calls to
`Session`.

**Tech stack:** Rust 2024, the crates of the workspace. No new dependency from
outside.

**Spec:** `docs/superpowers/specs/2026-12-30-noido-session-design.md`, step 1
of 5. Steps 2–5 each get a plan once the step before is reviewed: their code
depends on how this one turns out.

## Global constraints

- No change for desktop readers.
- No egui type in the interface of `noido-session`.
- `Session` is `Send` but not `Sync`. It has no thread and no timer.
- No call to a session waits for the disk or for the text of a page.
- The wake callback never runs on a thread that is inside a call to the
  session.
- Desktop tests keep their expectations. Only how they reach the search and
  the page text changes.
- Moved code is in a commit of its own. Besides the move, it changes only
  paths, visibility and what `cfg(test)` can no longer reach.
- `unsafe_code = "forbid"` (`[lints] workspace = true`).
- Tests don't assert speed; a wait that guards against a hang is 30 s.
- Based on `moved-text-edges`. The commit prefix of the crate is `session`.
- Builds use `nice`, `-j 4` and `CARGO_INCREMENTAL=0`, one at a time.

## Review focus

- A page is turned while its text is on the way: the old text is not kept, and
  the text is there again after it is next asked for. (Task 5)
- The file changes while text or hits of the old version are on the way: none
  of them turn up in the new version. (Task 5)
- The document can't be opened by the text thread, or the engine panics on
  it: `is_gone` says so after a wake. (Tasks 4 and 5)
- The callback is called while the app holds the lock around the session: no
  deadlock, as it only posts a message. (Task 5)
- Text is asked for on a page that isn't there, or before there is anything to
  read: nothing happens. (Task 5)

## Files

| File | What it has |
|---|---|
| `crates/noido-session/Cargo.toml`, `src/lib.rs` | the crate and its exports |
| `crates/noido-session/src/engine.rs` | `AnyEngine` |
| `crates/noido-session/src/search.rs` | `Search`, `First`, `Arrived`, the counter and status texts |
| `crates/noido-session/src/texts.rs` | `Texts`, `AtHand`, `TEXT_BUDGET` |
| `crates/noido-session/src/session.rs` | `Session`, `Source`, `Received`, `Wake` |
| `crates/noido-render/src/text.rs` | a wake also when opening panics |
| `gui-egui/src/search.rs` | only the two colours of hits and their test |
| `gui-egui/src/texts.rs` | removed |
| `gui-egui/src/watch.rs` | `Version` without its `searcher` |
| `android/src/engine.rs` | the `Engine` trait, implemented for the shared `AnyEngine` |

`gui-egui` and `android` are in `crates/frontends/`.

---

### Task 1: one choice of engine for both apps

**Files:** create the crate with `Cargo.toml`, `src/lib.rs`, `src/engine.rs`;
modify the workspace `Cargo.toml` (member and workspace dependency),
`gui-egui/src/document.rs`, `gui-egui/Cargo.toml`, `android/src/engine.rs`,
`android/src/book.rs`, `android/Cargo.toml`, `CLAUDE.md`.

**Produces:**

```rust
#[derive(Default)]
pub struct AnyEngine { /* pdf, typeset */ }
impl AnyEngine {
    /// `folder` is where markdown finds its images; `None`: it has none.
    pub fn new(folder: Option<PathBuf>, typography: &Typography) -> Self;
    /// Lets go of what can be made again quickly.
    pub fn release_memory(&self);
}
impl PdfEngine for AnyEngine {}
```

- [ ] **Step 1:** Create the crate, depending on `noido-core`, `noido-engine`,
  `noido-epub`, `noido-typeset`, `engine-hayro` and `engine-comic`.
- [ ] **Step 2:** Move the desktop's `AnyEngine` to `engine.rs`, with
  `for_document` replaced by `new`. `release_memory` is Android's: it calls
  `self.typeset.release_pictures()`. The two `open` functions choose the same
  way, so take the desktop's.
- [ ] **Step 3:** Move the tests of the choice from `document.rs`, from
  `unknown_bytes_are_not_called_a_pdf` to
  `a_cbz_is_opened_by_the_comic_engine`. `AnyEngine::new()` becomes
  `AnyEngine::default()`. The fixtures are at `../../fixtures` from the new
  crate. The desktop keeps the helper `fixture` if other tests use it.
- [ ] **Step 4:** Add a test for the argument that is new to Android's side:

```rust
#[test]
fn markdown_finds_its_images_only_with_a_folder() {
    // fixtures/images.md, which has its images in fixtures/pics. `drawn`
    // opens it and renders every page, one pixel for each point.
    let with = drawn(Some(fixtures()));
    let without = drawn(None);
    assert_ne!(with, without);
    // The same twice, so the difference is the folder.
    assert_eq!(without, drawn(None));
}
```

- [ ] **Step 5:** Use it on the desktop. `document::open` passes
  `real.parent().map(Path::to_owned)`, and keeps the comment that the path is
  taken as given, so a symbolic link is where it points. The tests that call
  `for_document(path, t)` pass `path.parent().map(Path::to_owned)`.
  `text_kind` stays in `document.rs`.
- [ ] **Step 6:** Use it on Android. `engine.rs` keeps the trait `Engine` and
  implements it for `noido_session::AnyEngine`; `Book::open` calls
  `AnyEngine::new(None, typography)`. The trait's method calls
  `AnyEngine::release_memory(self)`, so that it is clear it doesn't call
  itself. The tests' fake engine stays.
- [ ] **Step 7:** Correct the dependencies. The desktop drops `engine-hayro`,
  and `engine-comic` becomes a dev-dependency; it still needs `noido-epub` and
  `noido-typeset`. Android drops `engine-hayro`, `engine-comic`, `noido-epub`
  and `noido-typeset`. Add a line about `noido-session` to "Crates" in
  `CLAUDE.md`, and `session` to the prefixes only if they are listed one by
  one.
- [ ] **Step 8:** Run `cargo nextest run -p noido-session -p gui-egui -p
  noido-android` and `just lint`: all pass, no warnings. Run
  `just android-check` and `just android-build`: `BUILD SUCCESSFUL`. The commit
  changes how Android opens every file.
- [ ] **Step 9:** Commit: `session: choose the engine for a file in one place`.

### Task 2: move the search and the page text

**Files:** `gui-egui/src/search.rs` → `noido-session/src/search.rs`,
`gui-egui/src/texts.rs` → `noido-session/src/texts.rs`; both `Cargo.toml`;
imports in `app.rs`, `select.rs`, `sidebar.rs` and the tests.

**Produces:** `noido_session::{Search, First, Arrived, Texts, AtHand,
TEXT_BUDGET, NO_TEXT}`, all as they are now, and the feature `test-util`.

- [ ] **Step 1:** Move both files. `highlight_fill`, `current_fill`, their
  alphas and the test `hits_use_the_warning_colour` stay in the desktop's
  `search.rs`; nothing else does.
- [ ] **Step 2:** Add the feature `test-util`, and turn it on in the desktop's
  dev-dependencies. `Search::{is_counting, finished, first}`,
  `Texts::{with_budget, retained_bytes}` go from `#[cfg(test)]` to
  `#[cfg(any(test, feature = "test-util"))]`. The crate needs `noido-render`
  and `noido-text`, the latter with `testing` for its own tests.
- [ ] **Step 3:** Change the imports. In the tests, `search::First` becomes
  `First` from `noido_session`.
- [ ] **Step 4:** Run `cargo nextest run -p noido-session -p gui-egui` and
  `just lint`: the same tests as before pass, those of the two files now in
  `noido-session`.
- [ ] **Step 5:** Commit: `session: move search and page text out of the
  desktop app`. The body says that nothing but paths and visibility changes.

### Task 3: have the sidebar say which text it needs

The sidebar asks the text thread itself, through a `&mut Texts` and a closure.
A session can't lend both together with the hits, which it shows too.

**Files:** `gui-egui/src/sidebar.rs`, `gui-egui/src/app.rs`.

**Produces:** `sidebar::Input::texts: &'a Texts`, no `request_text`, and
`sidebar::Output::wanted_texts: Vec<usize>`: the pages near the view that hold
a highlight, also those whose text is there already, as asking also keeps a
page's text from being let go.

- [ ] **Step 1:** The behaviour stays, so the present tests are the check. See
  that they can fail: leave `wanted_texts` unused in `app.rs` for one run of
  `cargo nextest run -p gui-egui sidebar_lists`. The tests around
  `sidebar_lists.rs:1449–1515` fail. If none does, add to that file
  `a_highlight_out_of_view_is_marked_on_its_thumbnail`: a highlight on a page
  that only the sidebar shows; wait until
  `matches!(h.app.texts.get(page), PageTextState::Known(_))`.
- [ ] **Step 2:** In `app.rs`, after `sidebar_view.show`, call
  `self.texts.want(page, …)` for each of `output.wanted_texts`.
- [ ] **Step 3:** Run `cargo nextest run -p gui-egui`: all pass.
- [ ] **Step 4:** Commit: `egui: have the sidebar return the pages whose text
  it needs`.

### Task 4: wake the app when opening panics

If the engine panics while the text thread opens the document, the thread ends
without a wake. The app is then never told that no answer comes.

**Files:** `noido-render/src/text.rs`, `noido-render/tests/searcher.rs`.

- [ ] **Step 1:** Write the test
  `an_engine_that_panics_on_opening_is_gone_after_a_wake` in `searcher.rs`: an
  engine whose `open` panics, and a waker that sends on a channel. After
  `request_text(0)` a wake comes within 30 s, `try_recv()` is `None`, and
  `is_gone()` is true.
- [ ] **Step 2:** Run `cargo nextest run -p noido-render --test searcher`: it
  fails, as no wake comes.
- [ ] **Step 3:** Call `open_transformed` through `crate::caught` in
  `TextSearcher::start`. A panic then takes the path of a failed opening.
- [ ] **Step 4:** Run it again: all pass.
- [ ] **Step 5:** Commit: `render: tell the app when opening panics in the text
  thread`.

### Task 5: the session

**Files:** create `noido-session/src/session.rs`; modify `search.rs`,
`texts.rs`, `lib.rs` there; `gui-egui/src/app.rs`, `watch.rs`, `document.rs`
and the desktop tests.

**Consumes:** `Search`, `Texts` (Task 2), `Output::wanted_texts` (Task 3).

**Produces:**

```rust
/// Says that there may be something to take in. It may be called while the
/// app holds its lock around the session, so it must only post a message.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// What a session reads. The same engine and bytes as the threads that draw,
/// so that the file is opened or laid out once.
pub struct Source {
    pub engine: Arc<dyn PdfEngine>,
    pub bytes: PdfBytes,
    pub transforms: Transforms,
    pub page_count: usize,
}

/// What `Session::receive` took in.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Received {
    /// What to do about the first hit of a query, if it came.
    pub arrived: Option<Arrived>,
    /// The hits, or how far the search has come, changed.
    pub search: bool,
    /// The pages whose text came.
    pub pages: Vec<usize>,
    /// The counts of words and characters came.
    pub counts: bool,
}

/// How far a search has come, for an app with its own words for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub pages_searched: usize,
    /// Every page was searched, or it was cut short.
    pub finished: bool,
    /// It stopped at the most hits a search finds; there may be more.
    pub cut_short: bool,
    /// Some pages couldn't be read; there may be more on them.
    pub unread: bool,
    /// The document has no text to search.
    pub no_text: bool,
}
impl Search {
    /// `None` without a search.
    pub fn progress(&self) -> Option<Progress>;
}

impl Session {
    /// Without anything to read until `replace`.
    pub fn new(page_count: usize, wake: Wake) -> Session;
    /// Reads `source` from now on. Page text, counts and answers of the old
    /// one go; hits stay until the search is run again.
    pub fn replace(&mut self, source: Source);
    pub fn receive(&mut self) -> Received;

    pub fn search(&self) -> &Search;
    /// Notes the `text` of the search field at the time `now`: seconds by any
    /// clock that never goes back. Returns the seconds until it is to be
    /// searched, if it is. The app then calls this again with the same text,
    /// and `start_search` once that says 0 or less.
    pub fn edit_query(&mut self, text: &str, now: f64) -> Option<f64>;
    pub fn start_search(&mut self, from_page: usize, first: First);
    pub fn clear_search(&mut self);
    pub fn rerun_search(&mut self, from_page: usize) -> bool;
    /// Makes hit `index` current; `hit_shown` then says that the view is
    /// where that put it.
    pub fn pick_hit(&mut self, index: usize);
    pub fn hit_shown(&mut self);
    pub fn reader_moved(&mut self);

    pub fn count(&mut self);
    pub fn counts(&self) -> Option<Counted>;

    pub fn texts(&self) -> &Texts;
    pub fn want_text(&mut self, page: usize);
    /// Lets go of text over the limit, but not of pages in view or `pinned`.
    pub fn trim_texts(&mut self, in_view: Range<usize>, pinned: impl Fn(usize) -> bool);
    pub fn set_text_budget(&mut self, bytes: usize);
    /// The pages `turned` have other transforms now: their text is read
    /// again and, if one had hits, so is the search, from `from_page`.
    pub fn pages_turned(&mut self, turned: &[usize], from_page: usize);

    // Until step 2 moves what calls them, as `Search` has them now:
    pub fn quote(&self, highlights: Vec<Annotation>) -> bool;
    pub fn find_again(&self, highlights: Vec<Annotation>, steps: Vec<Annotation>,
        unread: Vec<usize>) -> bool;
    pub fn take_anchored(&mut self) -> Vec<(Vec<Annotation>, Anchored)>;
    pub fn is_gone(&self) -> bool;

    // Under `test-util`:
    pub fn put_text(&mut self, page: usize, text: Arc<PageText>);
    pub fn forget_texts(&mut self);
    /// Only the text thread forgets it.
    pub fn forget_on_thread(&self, page: usize);
}
```

The crate also exports `noido_render::Transforms`, as it is in `Source`.
`counter`, `status` and `counter_means` stay as they are for the desktop.
`Search::finished` goes: tests use `progress()`.

`Search` keeps its reading methods public and loses its thread, `texts` and
`anchored`; its changing methods become `pub(crate)`, and `hits` and `at_hit`
get methods `hits()` and `at_hit()`. So do the changing methods of `Texts`.
`Session::receive` is the only place that reads the thread's answers. It
drops a page's text if its transform isn't the one in `Source::transforms`
now, as `app.rs` does today.

- [ ] **Step 1:** Write the tests of `session.rs`, with a small engine whose
  pages have given lines, and which can be held until it is let go. `until`
  calls `receive` after each wake, for 30 s at most.

```rust
fn is_send<T: Send>() {}
#[test]
fn a_session_can_go_to_another_thread() { is_send::<Session>(); }

#[test]
fn a_search_finds_its_hits() {
    let mut s = session(&["a cat", "a dog", "the cat"]);
    s.edit_query("cat", 0.0);
    s.start_search(0, First::Jump);
    let seen = until(&mut s, |s| s.search().progress().is_some_and(|p| p.finished));
    assert_eq!(seen.arrived, Some(Arrived::Jump));
    assert!(seen.search);
    assert_eq!(s.search().hits().len(), 2);
    let all = Progress { pages_searched: 3, finished: true, ..Progress::default() };
    assert_eq!(s.search().progress(), Some(all));
}

#[test]
fn progress_says_why_there_may_be_more() {
    // No search: None. More than MAX_HITS "a": cut_short. A page whose text
    // can't be read: unread. Pages without text: no_text. Each has finished.
}

#[test]
fn text_that_came_is_told_by_its_page() {
    // want_text(1): Unknown at once, then Received::pages == [1] and Known.
}

#[test]
fn text_of_a_page_that_has_turned_since_is_not_kept() {
    // Held engine. want_text(0); turn page 0 in the transforms;
    // pages_turned(&[0], 0); let go. want_text(0) again.
    // The text kept is that of the turned page: its first glyph's box
    // has the turned page's place, and Received::pages names 0 once.
}

#[test]
fn nothing_of_the_old_version_turns_up_in_the_new_one() {
    // Held engine with "cat" on page 0. want_text(0), search "cat",
    // replace with a source where page 0 is "a dog", let go of the first.
    // want_text(0) and rerun_search(0), until both are answered:
    assert_eq!(text_of(&s, 0), "a dog");
    assert!(s.search().hits().is_empty());
    assert!(s.take_anchored().is_empty());
}

#[test]
fn the_counts_are_asked_for_again_in_a_new_version() {
    // count(); until counts().is_some(); replace: counts() == None;
    // until counts() is that of the new text, without another count(). The
    // receive that takes counts in says Received::counts, and no other.
}

#[test]
fn a_document_that_cannot_be_opened_is_gone_after_a_wake() {
    // Engine whose open fails. want_text(0); until is_gone().
}

#[test]
fn a_session_without_anything_to_read_answers_nothing() {
    let mut s = Session::new(2, Arc::new(|| panic!("woke")));
    s.want_text(0);
    s.want_text(9);
    s.edit_query("cat", 0.0);
    s.start_search(0, First::Jump);
    assert_eq!(s.receive(), Received::default());
    assert!(s.is_gone());
}

#[test]
fn a_page_that_is_not_there_has_no_text() {
    // One page, with a source. want_text(9), then want_text(0), until 0 is
    // Known: Received::pages == [0].
}

#[test]
fn a_wake_comes_from_another_thread_and_may_come_under_the_lock() {
    // Session in a Mutex; the callback records thread::current().id() and
    // sends on a channel. Take the lock, want_text(0), wait for the message
    // with the lock still held: it comes. receive() under the same lock then
    // has the text. No recorded id is this thread's.
}

#[test]
fn text_over_the_limit_is_let_go_and_asked_for_again() {
    // set_text_budget(1); pages 0 and 1 Known; trim_texts(1..2, |_| false):
    // 0 Unknown, 1 Known; want_text(0) and it is Known again.
}

#[test]
fn a_turned_page_keeps_the_current_hit() {
    // "cat" on pages 0 and 1; pick_hit(1), hit_shown(); turn page 1;
    // pages_turned(&[1], 0); until finished: current() == Some(1), at_hit().
}
```

  Where a body is given as a comment, it is the exact order of calls and what
  is asserted.
- [ ] **Step 2:** Run `cargo nextest run -p noido-session`: it doesn't compile,
  as there is no `Session`. Add the signatures with `todo!()` and run again:
  the new tests fail.
- [ ] **Step 3:** Implement `Session`, and take the thread out of `Search`.
- [ ] **Step 4:** Run `cargo nextest run -p noido-session`: all pass.
- [ ] **Step 5:** Move the desktop over. `NoidoApp` has one field `session` in
  place of `search_state` and `texts`. `with_searcher` becomes
  `with_session(session: Session)`, still followed by `anchor_opened`.
  `Version` loses `searcher`; `document::open` makes the session with
  `shared_waker(ctx, viewport)` and gives it the `Version`'s engine and bytes
  and the shared transforms. The code that takes in a new version calls
  `session.replace` where it called `set_searcher` and `texts.reset`.
  `reshape` calls `pages_turned` once instead of `forget` for each page.
  Page text is now taken in by `receive` in `update_search`, just before
  `update_anchoring` instead of just after. A highlight without a quote may so
  get it a frame earlier; the tests in `anchoring.rs` show if anything else
  depends on the order.
- [ ] **Step 6:** Change how the desktop tests reach it, and nothing else in
  them: `search_state.hits` → `session.search().hits()`,
  `search_state.finished()` → `session.search().progress().is_some_and(|p|
  p.finished)`, in a helper of the harness, `search_state.<other>` →
  `session.search().<other>`, `app.texts.get` →
  `app.session.texts().get`, `texts.insert` → `session.put_text`,
  `texts.reset` → `session.forget_texts`, `search_state.forget` →
  `session.forget_on_thread`. `with_searcher(TextSearcher::start(engine, bytes,
  transforms, …))` becomes the test helper
  `with_text(engine, bytes, transforms)`; pages are counted from the layout.
- [ ] **Step 7:** Run `cargo nextest run -p gui-egui`: as many tests as before,
  all pass. Look through the changes to the tests: no `assert` has another
  expected value.
- [ ] **Step 8:** Commit: `session: give each open document one object for its
  search and text`.

### Task 6: check the whole

- [ ] **Step 1:** Run `just check` and `just android-check`: all pass.
- [ ] **Step 2:** Run `just android-build`: `BUILD SUCCESSFUL`. Give the size
  of `libnoido_android.so` before the first task and now in the PR text.
- [ ] **Step 3:** Run `cargo tree -p noido-session -e normal | grep -E
  'egui|eframe|winit'`: nothing. `epaint` is there through `noido-render`,
  which the spec accepts.
- [ ] **Step 4:** Run `just build`, for the user to try: search, step through
  hits, turn a page with hits, edit a markdown file while it is searched,
  select text over a page break, and open the page with the word counts.
- [ ] **Step 5:** A review by a fresh subagent (Opus) of the code, the commit
  messages and the PR text. Fix what it finds as `CLAUDE.md` says.
- [ ] **Step 6:** The Android agent reads the code of Tasks 1 and 5.
- [ ] **Step 7:** Hand the change ids to the orchestrator, which runs the tests
  on Linux and merges.
