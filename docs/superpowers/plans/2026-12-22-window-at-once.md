# Window at Once Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The window comes up at once, says "Opening…", and then becomes the document or says why it can't open.

**Architecture:** A new `Pane` holds what a window shows: opening, a document, or a failure. The macOS shell puts a `Pane` in its window list when a load starts and fills it when the load is done. Linux and Windows get a small `Single` app around one `Pane`, loading on a worker. A launch learns whether its failure has been shown already, so it is shown once.

**Tech Stack:** Rust 2024, eframe/egui 0.37, noido's headless tests.

**Spec:** `docs/superpowers/specs/2026-12-21-window-at-once-design.md`

## Global Constraints

- Texts, exactly: "Opening…" (after 200 ms on egui's clock), "Cannot open" (exists in `failure.rs`), "closed before it was open".
- Restored documents on macOS: no window until loaded, skipped quietly if they fail; one asked for while loading gets its window then.
- The filled window: no second window, no jump, no new focus; a move or resize made meanwhile stays.
- Answers, messages and exit status of launches stay as they are; a failure is shown once.
- `NoidoApp` always has a document.
- Tests never judge speed by the wall clock. Failing test first, watched failing.
- Commits with `jj commit -m`, titles of at most 72 characters, prefix `state` or `egui`. `main` is not moved; the #259 commits are not rewritten.
- Linux-only code is checked with clippy for `x86_64-unknown-linux-gnu`, with a stand-in C compiler (`linuxcheck/` in the session's scratchpad).

## Review Focus

1. A window closed and its file opened again while the first read still runs: the old result must not fill the new window. (Task 3)
2. A load longer than the 30 s a launch waits for its answer: the launch must not put up an error window beside "Opening…". (Task 4)
3. The document arrives while the reader works in another app or window: it must not take the focus. (Tasks 2, 3)
4. A load that panics on Linux: the window says so rather than "Opening…" for ever. (Task 5)
5. Quitting with a failed window up: the file is not reopened at the next start, as today; one still opening is. (Task 3)

## Files

- `crates/noido-state/src/lib.rs`: the frame lookup by path.
- `gui-egui/src/pane.rs` (new): what a window shows, whichever platform.
- `gui-egui/src/single.rs` (new): the app of a process with one window (Linux, Windows); compiled and tested everywhere.
- `gui-egui/src/titlebar.rs`, `failure.rs`: parts shared with the pane.
- `gui-egui/src/shell.rs`, `main.rs`: the wiring.

---

### Task 1: The frame saved for a path

**Files:** Modify and test `crates/noido-state/src/lib.rs`

**Interfaces:** Produces `Store::frame_for(&self, path: &Path) -> Option<Frame>`: the frame a document at `path` opens with, before its content is known.

- [ ] **Step 1: Failing tests**, beside those of `last_frame`:
  - `the_frame_for_a_path_is_the_one_saved_for_it`: save A with a placed frame, then B with another; `frame_for(A) == Some(A's frame)`. Ask through a symlink to A on unix as well.
  - `an_unknown_path_gets_the_last_windows_size`: `frame_for(unknown) == last_frame()`; `None` in an empty store.
- [ ] **Step 2:** `cargo nextest run -p noido-state frame` fails: no such method.
- [ ] **Step 3: Implement**: `flush`, `find_by_path` on the canonical path, its `frame`, else `last_frame()`: the same choice as `NoidoApp::with_persistence`.
- [ ] **Step 4:** The tests pass.
- [ ] **Step 5:** Commit `state: the frame saved for a path can be asked for`.

### Task 2: The pane

**Files:** Create `gui-egui/src/pane.rs`; modify `titlebar.rs`, `failure.rs`, `app.rs`, `main.rs` (`mod pane`)

**Interfaces:**
- Consumes `failure::show(ui, message) -> bool` (made `pub(crate)`).
- Produces in `titlebar.rs`: `pub fn show_plain(ui: &mut egui::Ui, name: &str)`: the bar with the name and, off macOS, the window buttons; an empty part moves the window, a double-click maximizes. The background handling moves out of `show` into a function both call.
- Produces in `app.rs`: `pub(crate) fn take_over(&mut self, target: Option<Target>)`: the window is up already, so no pending maximize; goes to `target` if there is one, else where it was going. `key_presses` becomes `pub(crate)`.
- Produces in `pane.rs`:

```rust
pub struct Pane { /* name, activation, requests, stage */ }
impl Pane {
    pub fn opening(name: String, activation: Activation, requests: Option<Requests>, frame: Option<Frame>) -> Pane;
    pub fn document(app: NoidoApp) -> Pane;
    pub fn fill(&mut self, app: NoidoApp);     // the document takes the window over
    pub fn fail(&mut self, message: String);
    pub fn reopen(&mut self);                  // a failed one opens again
    pub fn app(&mut self) -> Option<&mut NoidoApp>;
    pub fn is_opening(&self) -> bool;
    pub fn is_failed(&self) -> bool;
    pub fn logic_pass(&mut self, ctx: &egui::Context);
    pub fn show(&mut self, ui: &mut egui::Ui, frame: Option<&eframe::Frame>);
}
```

- [ ] **Step 1: Failing tests** in `pane.rs`, with a small screen like the one in `failure.rs` that sets `RawInput::time`:
  - `opening_is_said_after_200_ms`: not among the texts at 0 and 0.19 s, there at 0.21 s; the first frame asks for a repaint within 200 ms.
  - `the_name_is_in_the_bar_while_opening`, and in a failed one.
  - `the_bar_moves_the_window_while_opening`: a drag on the bar sends `StartDrag`. Off macOS also: the close button sends `Close`, an edge press `BeginResize`.
  - `close_and_quit_work_while_opening`: Mod+W sends `Close`; Mod+Q sends `Request::Quit` with requests, `Close` without. The same in a failed one.
  - `escape_closes_a_failed_window_only`.
  - `a_failure_is_drawn_with_its_reason`: "Cannot open" and the message.
  - `asked_forward_while_opening_it_comes_and_remembers_the_target`: `activation.request(Some(Page(1)))` sends `Focus`; after `fill`, the app goes to page 1.
  - `the_last_target_wins`: two requests, the later one is used; one without a target keeps the earlier.
  - `filling_sends_no_focus_and_no_resize`: no `Focus`, `Maximized`, `InnerSize` or `OuterPosition` on the frames after `fill`.
  - `a_maximized_frame_maximizes_the_opening_window_once` (off macOS, where `LIVE_MAXIMIZED`).
- [ ] **Step 2:** They fail to compile; with an empty stub, they fail.
- [ ] **Step 3: Implement.** The pane draws `resize_edges` and `border` off macOS, as `NoidoApp::show` does, and its bar in the same panel and theme frame as `NoidoApp::title_bar`. "Opening…" is weak text in the middle of the window.
- [ ] **Step 4:** `cargo nextest run -p gui-egui` passes, the existing title bar and failure tests included.
- [ ] **Step 5:** Commit `egui: a pane that is opening, a document or a failure`.

### Task 3: The macOS shell shows the window first

**Files:** Modify and test `gui-egui/src/shell.rs`; modify `main.rs` (`run_app`)

**Interfaces:**
- Consumes `Pane`, `Store::frame_for`.
- `Window.app: Arc<Mutex<NoidoApp>>` becomes `Window.pane: Arc<Mutex<Pane>>`. `Loading` and `Loaded` get `id: u64`, counted by the shell. `Opens::Behind(ViewportId)` always names a window now.
- `Shell::open_now` is removed; `run_app` calls `Shell::open` for the file the launch names.
- `Shell::open_paths()` leaves out failed windows.

- [ ] **Step 1: Failing tests:**
  - `a_window_is_up_before_the_load_runs`: held shell, `open`: one window, `is_opening`, title "text.pdf — noido", no load run, root asked to paint.
  - `the_document_takes_over_the_same_window`: after `finish` and `receive`: same `ViewportId`, one window, `app()` is `Some`, answered `Opened`, the window asked to repaint, no `Focus` sent to it.
  - `the_window_opens_at_the_frame_saved_for_the_path`: `opens_at` right after `open`, and unchanged once filled.
  - `a_failed_load_stays_up_and_opens_again_in_the_same_window`: missing file: `is_failed`, answered `Failed`; open again: the window is opening, a second load is made, `Focus` is sent.
  - `closing_an_opening_window_gives_the_open_up`: `Closed(id)`: everyone waiting is told `Failed` with "closed before it was open"; the finished load then adds no window.
  - `a_late_result_does_not_fill_a_window_opened_again`: open, close, open at another target, finish the first job: still opening; finish the second: filled.
  - `a_second_open_brings_the_opening_window_forward`: `Focus` at once; answered `Forward` once loaded, with no second `Focus`.
  - `a_restored_document_asked_for_gets_its_window_at_once`: none after `open_all_quietly`, one opening after `open`; noted as recent once loaded; its failure is shown.
  - `a_failed_window_is_not_kept_at_quit`, while an opening one is, once.
  - `settings_and_menu_commands_pass_an_opening_window_by`: neither panics, the document filled in later has the recent list.
- [ ] **Step 2:** They fail.
- [ ] **Step 3: Implement.** Tests that used `open_now` use `open`; tests that say no window exists while loading now say it is opening (`a_document_loads_off_the_root_pass…`, `a_finder_open_still_loading…`, `a_file_that_fails…`, `a_failed_load_answers_everyone…`). The restored-document tests stay as they are.
- [ ] **Step 4:** `cargo nextest run -p gui-egui` passes.
- [ ] **Step 5:** Commit `egui: on macOS the window comes up before the document is open`.

### Task 4: A failure is shown once

**Files:** Modify and test `gui-egui/src/main.rs`

**Interfaces:** Produces

```rust
/// Why a launch failed.
enum LaunchError {
    /// Nobody has been told: a window, a line on stderr, exit status 1.
    Untold(String),
    /// Shown and said already: exit status 1 only.
    Told,
}
impl From<String> for LaunchError; // Untold
```

`launch`, `run`, `run_app`, `handed_to_app`, `show_failure` and `exit_code` use it.

- [ ] **Step 1: Failing tests:**
  - `a_failure_the_app_has_shown_is_not_shown_again`: `handed_to_app` with `Answer::Failed("a.pdf: no such file")` is `Told`; `show_failure` does not call `show` for it; `exit_code` is `FAILURE`.
  - `an_app_that_has_not_answered_in_time_gets_no_window`: answer `None` is `Told`; the line on stderr is "noido: the running noido has not answered; it may still be opening the file".
  - `a_quitting_app_is_still_shown`: `Answer::Quitting` is `Untold(STILL_QUITTING)`.
- [ ] **Step 2:** They fail.
- [ ] **Step 3: Implement.** With `--foreground`, the named file is opened with an answerer that prints a failure on stderr at once and notes it; `run_app` then returns `Told` when the app quits, so the exit status is 1 as today. A later successful open does not clear it.
- [ ] **Step 4:** `cargo nextest run -p gui-egui` passes.
- [ ] **Step 5:** Commit `egui: a failure the running app has shown is not shown twice`.

### Task 5: Linux and Windows

**Files:** Create `gui-egui/src/single.rs`; modify `main.rs` (`run` for non-macOS)

**Interfaces:**
- Consumes `Pane`, `shell::{OpenDoc, Spawn}`, `Store::frame_for`, `LaunchError`. `shell::load_guarded(open_doc: &OpenDoc, path: &Path, target: Option<Target>, id: ViewportId) -> Result<NoidoApp, String>` is the shell's panic-catching load, taken out so that both use it.
- Produces `Single`, an `eframe::App`:

```rust
impl Single {
    /// Starts loading at once. `finish` gets the opened document's app: theme, recent files, activation.
    pub fn open(ctx: &egui::Context, path: PathBuf, target: Option<Target>, pane: Pane, activation: Activation,
        open_doc: OpenDoc, spawn: Spawn, finish: Box<dyn FnOnce(NoidoApp) -> NoidoApp>) -> Single;
    /// Set while the last try to open failed or was given up; read after the window has gone.
    pub fn failed(&self) -> Arc<AtomicBool>;
}
```

- [ ] **Step 1: Failing tests** in `single.rs`, with a held spawn and `blank_app`:
  - `the_window_is_opening_until_its_load_is_in`: opening; the job wakes the root; the next pass has the document, `finish` was called once.
  - `a_failed_load_is_shown_and_a_later_launch_tries_again`: failed and `failed()` true; `activation.request(Some(Page(1)))`: one more load, to page 1, the window comes forward; it succeeds: `failed()` false.
  - `a_load_that_panics_is_a_failure`.
  - `closing_while_opening_is_a_failure`: `on_exit` while opening sets `failed()`.
  - `on_exit_saves_the_document`.
- [ ] **Step 2:** They fail.
- [ ] **Step 3: Implement**, and wire `run`: claim, then the window with `frame_for(path)` and `Single`; the recent files are noted in `finish`, so only for a file that opened. A failure's line goes to stderr when it happens; `run` returns `Told` if `failed()` once the window has gone. Ctrl-C is handled from before the window is up. The claim is held while a failure is shown, so a later launch reaches this window.
- [ ] **Step 4:** `cargo nextest run -p gui-egui` passes, and clippy for `x86_64-unknown-linux-gnu` with `-D warnings` is clean.
- [ ] **Step 5:** Commit `egui: elsewhere too the window comes up before the document`.

### Task 6: Check and hand over

- [ ] **Step 1:** `just check` passes; Linux clippy is clean.
- [ ] **Step 2:** The whole change is reviewed by a fresh subagent on the most capable model; findings are settled as CLAUDE.md says.
- [ ] **Step 3:** `just build`. Run the release binary with a scratch `XDG_STATE_HOME` on a fixture and on a missing file; take a screenshot of each. Stop it as CLAUDE.md says.
- [ ] **Step 4:** Tell the user what to check by hand: the SMB file on macOS; the title bar, moving and closing on Linux (add to #370).
- [ ] **Step 5:** Tell the batch session that `Pane`, `Single` and `LaunchError` exist, #137 and #260 can start.
