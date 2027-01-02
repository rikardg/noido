# noido

A cross-platform PDF reader and note taker in Rust. Linux (GNOME, Wayland)
is the daily driver; macOS and Windows build but are unchecked.

## Where things are

- GitHub issues (`gh`, repo `rikardg/noido`): everything not done yet.
  Labels: `bug` (known issues), `enhancement` (deferred features),
  `idea`, `next-up`, `try-by-hand` (things the user should check),
  `review-minor`. Review minors: one issue per review, titled
  `<Feature>: review minors (YYYY-MM-DD)`, a checklist in the body.
  Close an issue when it is fixed, with `Fixes #N` in the commit message.
- `docs/superpowers/specs/`: one design per change, `YYYY-MM-DD-<topic>-design.md`.
- `docs/superpowers/plans/`: implementation plans for the larger ones.
- `docs/investigations/`: write-ups of things looked into, once the
  user has made the exploration a task (see "How work goes").
- `rikardg/homebrew-tap`: the snapshot cask for macOS;
  `brew install --cask rikardg/tap/noido-snapshot` taps it and records
  Homebrew's trust in one step (`brew trust --cask …` is only needed for
  the short name after `brew tap`). Its hourly workflow reads this
  repo's snapshot releases and rewrites the cask; nothing here pushes to
  it, and it never needs a token. It strips `com.apple.quarantine` from
  the bundle, which is why an unsigned snapshot opens without a prompt:
  see `docs/superpowers/specs/2026-11-14-homebrew-snapshot-design.md`.
- Test documents: tiny generated ones in `fixtures/` (`make_fixtures.py`),
  PDFs and `comic.cbz`; tests and examples use only these, so the repo
  stands on its own.
  `../testfiles/` (outside the repo; books, papers, scans) is for trying
  things by hand and for measuring; no test or example refers to it, and
  docs name its files by kind ("a network analysis paper"), not by name.

## Crates

- `noido-engine`: the engine trait (pages, rendering, glyphs).
- `engine-hayro`: the engine on hayro.
- `engine-comic`: the engine on ZIP comic archives.
- `noido-image`: reading, decoding and resizing images, bounded.
- `noido-text`: lines and words from glyphs; search (folding, accents,
  de-hyphenation).
- `noido-core`: pure, no GUI: layout (`spread_of` / `spread_pages` /
  `spread_count`; every spread question goes through these), view state
  and actions, keymap, menu; which page images to make and keep
  (`render_plan`); typeset presets, their limits and which one a document
  gets. Most behaviour is tested here.
- `noido-render`: render, thumbnail and search threads.
- `noido-session`: what every app does with an open document, without its
  pages on the screen. `Session` is one document: its text thread, the
  search, the text of the pages in use, the highlights and notes with their
  Undo, saving, and where the reader is. It finds the text at a point, for
  selecting, and says what to draw on a page. `AnyEngine` chooses the engine
  for a file.
- `noido-state`: per-document view state, TOML via serde.
- `noido-settings`: `settings.toml`, and the reader's typeset presets in
  `presets.toml`: a change is made in the file as it is then, and
  neither file is ever overwritten unasked when it is damaged.
- `frontends/android`: the crate `noido-android`, the Rust side of the
  Android app; it is tested on the desktop.
- `android/`: the Android app, a Gradle project in Kotlin, not a crate.
  Where pages are and what is drawn next are plain classes (`PageColumn`,
  `PageImages`); `PagesView` shows them. Its tests run on the desktop
  against the Rust crate.
- `frontends/gui-egui`: the `noido` binary (eframe/egui 0.37). `app.rs`
  is the app; its tests are in `app/tests/`, one file per subject, with
  the headless harness in `mod.rs` (`Harness`: real app, fake engine, key
  presses and window sizes via `RawInput`). GUI behaviour is tested there.
  `feed.rs` owns `settings.toml` and `presets.toml`: windows change them
  through a feed, whose thread alone reads and writes the file.
- `stories/`: end-to-end tests, one step on each line, shared by the desktop
  and Android apps. `steps.txt` lists the steps, and which app has each.
  `app/tests/stories/` in `gui-egui` carries them out on the desktop, where a
  new story also goes in `stories!`. `StoryDriver.kt` does for the Android
  app; its tests find new stories by themselves. A new story counts only
  once you have broken the code on purpose and seen it fail.

## Build and check

- Toolchain pinned in `rust-toolchain.toml`. Edition 2024.
- The `justfile` holds the commands; `just` lists them.
- `just test` (nextest if installed), `just lint` (clippy, must be
  clean), `just fmt`; `just check` runs all three.
- `just android-check` tests and lints the Android app, `just android-build`
  builds it. They need the Android SDK, and the build also the NDK and
  `cargo-ndk`; `just check` needs none of them.
- `just build`, then run `target/release/noido <file.pdf>`;
  `just run <file.pdf>` does both, with a scratch `XDG_STATE_HOME`.
  `~/.cargo/bin/noido` is a separate copy from `just install`;
  building doesn't update it, so say which one the user should run.
- `noido --install` / `--uninstall` adds noido to the desktop's apps,
  pointing at the binary that ran it. Both ask before changing anything;
  `-y` / `--yes` skips the question.
- noido-image builds libjpeg-turbo (the `mozjpeg` crate) from C with `cc`.
  On x86 its SIMD needs `nasm`; without it the build only warns and
  JPEG pages decode more slowly. CI and the snapshot builds install it.
  Its errors unwind, so no profile may set `panic = "abort"`.
- Tests never assert speed by wall clock: CI runners (the Intel macOS
  one above all) are slow. Count the work with a test-only counter and
  bound it in n; a deadline that only guards against a hang is generous
  (30 s).

## How work goes

- **A question is not a task.** Talk, hunches and exploration happen in chat
  and leave no files. No investigation, spec, plan or other document is
  opened until the user says the thing is a task ("let's start on this",
  "make it a task"); for a question, the chat answer is the deliverable. If
  an answer looks worth keeping, say so and wait for the go-ahead before
  writing it down.
- Larger work: brainstorm → spec → plan → execute inline with a ledger in
  `.superpowers/sdd/<plan>/progress.md` (git-ignored; delete when done) →
  final review → minors settled as below.
- Small changes: a short spec, agreed with the user, then the change.
- Always TDD: the failing test first, watched failing.
- After a change: a review by a fresh subagent on the most capable model.
  Critical and Important findings are fixed test-first. Minors the agent
  would fix are fixed without asking, test-first, squashed into the
  commit they correct, when the fix is small, within that commit's scope
  and changes nothing the user sees; the report lists them in a line
  each. The other minors are presented to the user in chat, each with a
  recommendation (backlog, drop, or a fix that needs the user's eye), and
  the user picks one of three for each: fix it now, put it on the backlog
  (the review-minors issue), or drop it.
- The review also covers the commit messages and the PR text. The
  reviewer checks them against the `writing-style` skill and the
  "Commits" section: are they true, and would someone who uses noido but
  hasn't seen the code understand them? Reword them before the PR is
  pushed; commits in `main` can't be changed.
- Rebuild release after anything the user will try, and tell them what to
  check by hand, each with the reason why it can't be a story.

## Commits

- jj, colocated with git. Commit with `jj commit -m "<message>"`; the
  `main` bookmark is not moved by the agent.
- One commit per step that stands on its own; specs and plans get their
  own commit (`Spec: …`, `Plan: …`).
- Load the `writing-style` skill before writing a message. The rules here
  win where they differ.
- Titles: `prefix: imperative, in plain words`, e.g. `egui: show the page
  number briefly after a page turn in fullscreen`, not `egui: a page turn
  in fullscreen shows the page number for a moment`. Lowercase after the
  prefix, no final period, at most 72 characters. Older commits often
  have a statement as the title; don't copy that.
- Bodies start with the problem, then give the solution in the
  imperative, wrapped at 72. Many commits need no body.
- The prefix is the crate, by its short name in lowercase: `engine`,
  `hayro`, `text`, `core`, `render`, `state`, `settings`, `egui` (and so
  on for new crates). The feature goes in the words after it. A commit
  spanning crates takes the one where its point is: logic in core with
  wiring in a frontend is `core`; how something looks or behaves in the
  window is the frontend's.
- Docs and process: `Spec`, `Plan`, `Backlog`, `Investigation`, and
  `Repo` for CLAUDE.md, crate metadata and workspace setup.
- A fix from a review is, first choice, a fixup commit: marked as such
  in the title (`fixup: <crate>: <imperative>`), so the user can follow
  the fix as a separate commit, then squashed into the commit it
  corrects before the work is reported done. A fixup does not belong in
  the finished history. A fix large or distinct enough to stand on its
  own is a regular commit instead: its crate's prefix, and "A review fix."
  in the body.

## Hard rules

- Never send synthetic keyboard or mouse input to the user's desktop
  (XTest, xdotool, ydotool …); on GNOME it triggers a remote-desktop
  prompt. Launching the app, screenshots and signals are fine; drive the
  app through the headless harness instead.
- When launching noido for a check, use a scratch `XDG_STATE_HOME` (and
  `XDG_DATA_HOME` for `--install`) so the user's state isn't touched.
- Stop it with `pgrep -x noido | xargs -r kill -INT`. Never `pkill -f`
  with a pattern that also matches the shell's own command line.
- Don't change the user's default apps or other desktop settings.

## egui notes learned the hard way

- Clicks don't give a widget focus; Tab does. `memory().focused()` and
  `Popup::is_any_open` tell when egui is using the arrow keys itself.
- `ScrollArea` has no keyboard scrolling.
- Nested `ctx` locks deadlock: resolve `global_style()` before
  `fonts_mut`.
- `painter().with_clip_rect` intersects with the existing clip;
  `set_clip_rect` replaces it.
