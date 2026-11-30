# The Window Frame in the Document's State — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Keep each document's window geometry in its `docs/<hash>.toml`
entry on every platform, and delete eframe's `.window.ron` and noido's
`.frame.toml` files and the code that names and sweeps them.

**Architecture:** `Frame` (with optional `x`/`y`) becomes part of
`DocState` and is written as a `[frame]` table in the entry. `NoidoApp`
captures the viewport frame every shown pass and the existing two-second
debounce/`save_now` path saves it. Linux and Windows build
`NativeOptions` from the restored frame; the macOS shell opens each
deferred viewport from the app's frame. eframe's persistence feature, the
window-file API, `Slot.window`, `Entry.window` and prune's window sweep
are removed; prune sweeps old legacy files instead.

**Tech Stack:** Rust (edition 2024), eframe/egui 0.37, serde + TOML,
jj, `just test` / `just lint` / `just check`.

**Spec:** `docs/superpowers/specs/2026-11-30-window-frame-in-state-design.md`

## Global Constraints

- Do not push, open a PR, or move `main`. Commit with
  `jj commit -m "…"`; the last commit's body ends `Fixes #232.`.
- Every code step is test-first: write the failing test, watch it fail
  for the intended reason, then implement. Deleting an obsolete test is
  not a substitute for a test of the new behavior.
- Keep `Entry.pages` (an array of tables) last in the entry; `[frame]`
  is written before it.
- No NaN in `Frame`: positions are `Option<f32>`; `Frame::sized` leaves
  them out.
- The state file's `VERSION` stays 1; new fields are additive and rely on
  `#[serde(default)]`.
- No new dependencies. eframe's `persistence` feature is removed, not
  replaced.
- `just check` (fmt-check, clippy `-D warnings`, nextest, notes-check)
  must be green before each commit; run `just fmt` first when needed.
  `just check` uses `--locked`, so update `Cargo.lock` with a plain
  `cargo check` after the feature change.
- Do not change annotation handling, `prune`'s entry selection, or
  anything else #229 owns. If a plan step seems to need it, stop and
  ask.
- Wayland: `ViewportInfo.inner_rect` and `outer_rect` are `None`; the
  size comes from `egui::Context::content_rect()`, and no position is
  stored. A frame without a position never replaces one with a position.
- On macOS `ViewportInfo.maximized` is a creation-time cache (egui-winit
  queries it only when `is_init`, because later queries deadlock AppKit).
  Do not read it there: `LIVE_MAXIMIZED` is false on macOS, and
  `maximized` is neither captured nor restored on macOS.

## Review Focus

- **Quitting right after a move or maximize:** the last frame, not the
  one from the previous save point, must be in the entry. Tests:
  `save_now_saves_the_frame` (Task 3), `quitting_keeps_the_frames`
  (Task 5).
- **Wayland and transient rect-less passes:** a pass with no rects must
  save the content size, never 0×0 or NaN, and must not replace a
  positioned frame with a placeless one. Tests:
  `a_window_without_rects_is_as_big_as_its_content`,
  `a_sized_pass_does_not_erase_a_known_position`,
  `a_frame_less_pass_keeps_the_last_frame` (Task 3).
- **A maximized window (Linux/Windows):** un-maximizing after a relaunch
  returns to the normal geometry; the pre-maximize rect of the first
  pass must not overwrite the restored one. Tests:
  `a_maximized_frame_round_trips_with_the_state`,
  `a_maximized_window_keeps_its_normal_frame`,
  `a_restored_maximized_window_is_maximized` (Task 3). macOS is
  geometry-only and is checked by hand.
- **Old state on disk:** an entry with `window = "…"`, an existing
  `.window.ron`/`.frame.toml`, and a downgrade within the hour must not
  break loading or lose files. Tests:
  `an_entry_from_before_frames_still_loads` (Task 2),
  `prune_removes_the_old_window_and_frame_files`,
  `prune_keeps_a_fresh_old_window_file` (Task 6).
- **New documents:** opening several in a row takes the newest usable
  frame's size, never a frame-less entry's or a zero size. Tests:
  `last_frame_is_the_newest_usable_size`,
  `last_frame_skips_entries_without_one` (Task 2),
  `a_new_document_opens_at_the_last_windows_size` (Task 5).

---

## File Structure

- `crates/noido-state/src/lib.rs` — `Frame`, `DocState`, `Entry`,
  `Slot`, `Store` (load/save/rekey/prune/`last_frame`); the one writer
  and reader of the entry.
- `crates/noido-state/tests/store.rs` — all state tests; the frame,
  rekey, `last_frame` and prune tests live here.
- `crates/frontends/gui-egui/src/frame.rs` — window-frame geometry:
  `frame_of`, `window_builder`; it already draws the Linux/Windows
  border.
- `crates/frontends/gui-egui/src/app.rs` — `NoidoApp`: capture, restore,
  `doc_state`, `window_frame`, and the headless `Harness` with its
  viewport rects.
- `crates/frontends/gui-egui/src/shell.rs` — the macOS multi-window
  shell: `opens_at` from the app, no per-window frame store.
- `crates/frontends/gui-egui/src/main.rs` — Linux/Windows `run`:
  `NativeOptions` from the restored frame; remove the persistence
  fields.
- `crates/frontends/gui-egui/src/document.rs` — `Opened` loses `slot`.
- `crates/frontends/gui-egui/src/failure.rs` — remove `persist_window`.
- `Cargo.toml` — eframe without the `persistence` feature.

---

### Task 1: A frame's place as an option

**Files:**
- Modify: `crates/noido-state/src/lib.rs:98-129` (`Frame`).
- Modify: `crates/frontends/gui-egui/src/shell.rs:267-300`
  (`window_builder`, `frame_of`), and its frame tests at `:1950-2050`.
- Test: `crates/noido-state/tests/store.rs` (new test near `save_then_load`).

**Interfaces:**
- Produces: `Frame { x: Option<f32>, y: Option<f32>, width: f32, height: f32 }`;
  `Frame::sized(width, height)`; `has_position()`; `has_size()`.
- Consumes: nothing.

- [ ] **Step 1: Write the failing test**

In `crates/noido-state/tests/store.rs`:

```rust
#[test]
fn a_sized_frame_equals_itself() {
    let frame = Frame::sized(700.0, 800.0);
    assert_eq!(frame, Frame::sized(700.0, 800.0));
    assert!(!frame.has_position());
    assert!(frame.has_size());
}
```

- [ ] **Step 2: Run it and watch it fail**

Run: `cargo test -p noido-state a_sized_frame_equals_itself`
Expected: FAIL — the two frames hold `NaN` for `x`/`y`, so `assert_eq!`
reports `left: Frame { x: NaN, y: NaN, … }` and `right: …`.

- [ ] **Step 3: Implement**

In `crates/noido-state/src/lib.rs`:

```rust
pub struct Frame {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f32>,
    pub width: f32,
    pub height: f32,
}

impl Frame {
    pub fn sized(width: f32, height: f32) -> Self {
        Self { x: None, y: None, width, height }
    }

    pub fn has_position(&self) -> bool {
        matches!((self.x, self.y), (Some(x), Some(y)) if x.is_finite() && y.is_finite())
    }
}
```

Keep `has_size` as it is. In `shell.rs`, `frame_of` builds
`Frame { x: Some(outer.min.x), y: Some(outer.min.y), … }`;
`window_builder` positions only when `frame.x` and `frame.y` are both
`Some`; `some_frame()` in the tests uses `Some(40.0)`/`Some(60.0)`.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p noido-state` and `cargo test -p gui-egui frame`
Expected: PASS; every existing frame test still passes with the option
fields.

- [ ] **Step 5: Commit**

Run:

```bash
just fmt
just check
jj commit -m "state: keep a window frame's place in an option, not a NaN"
```

---

### Task 2: The frame in `DocState` and the entry

**Files:**
- Modify: `crates/noido-state/src/lib.rs` (`DocState`, `Entry`,
  `Entry::new`, `Entry::state`, `Store::load`, `Store::save`,
  `Store::rekey`, new `Store::last_frame`).
- Modify: every `DocState` literal: `crates/noido-state/tests/store.rs`
  (`state()` and any full literal) and
  `crates/frontends/gui-egui/src/app.rs` (`doc_state()` and the 17 test
  fixtures, including `remembered`, `flow_state_past_the_end`,
  `keyed_flow_state`).
- Test: `crates/noido-state/tests/store.rs`.

**Interfaces:**
- Consumes: `Frame` with `Option` positions (Task 1).
- Produces: `DocState.frame: Option<Frame>`;
  `Store::last_frame() -> Option<Frame>`; `Entry`'s `[frame]` table.

- [ ] **Step 1: Write the failing tests**

In `crates/noido-state/tests/store.rs` (the file already imports
`Frame`; add the rest):

```rust
#[test]
fn a_frame_round_trips_with_the_state() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        frame: Some(Frame {
            x: Some(40.0),
            y: Some(60.0),
            width: 700.0,
            height: 800.0,
        }),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key), Some(saved));
}

#[test]
fn a_frame_without_a_place_round_trips() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState { frame: Some(Frame::sized(700.0, 800.0)), ..state(3) };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key), Some(saved));
    let text = fs::read_to_string(docs(&dir).join(format!("{}.toml", key.hex()))).unwrap();
    assert!(text.contains("[frame]"), "{text}");
    // The top level also has the view's x/y; only the frame table must
    // have neither.
    let frame_table = text.split("[frame]").nth(1).unwrap();
    assert!(!frame_table.contains("x = "), "{text}");
    assert!(!frame_table.contains("y = "), "{text}");
    assert!(frame_table.contains("width = 700.0"), "{text}");
}

#[test]
fn entries_without_a_frame_load_none() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    assert_eq!(loaded(&store, &key).unwrap().frame, None);
    let text = fs::read_to_string(docs(&dir).join(format!("{}.toml", key.hex()))).unwrap();
    assert!(!text.contains("[frame]"), "{text}");
}

#[test]
fn a_frame_without_a_size_is_dropped_on_load() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState { frame: Some(Frame::sized(700.0, 800.0)), ..state(3) };
    store.save(&slot(&store, &key), &saved).unwrap();
    let file = docs(&dir).join(format!("{}.toml", key.hex()));
    let text = fs::read_to_string(&file).unwrap().replace("width = 700.0", "width = 0.0");
    fs::write(&file, text).unwrap();
    assert_eq!(loaded(&store, &key).unwrap().frame, None);
}

#[test]
fn an_entry_from_before_frames_still_loads() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    let file = docs(&dir).join(format!("{}.toml", key.hex()));
    let text = format!(
        "{}\nwindow = \"{}\"\n",
        fs::read_to_string(&file).unwrap(),
        "a".repeat(64)
    );
    fs::write(&file, text).unwrap();
    assert_eq!(loaded(&store, &key), Some(state(3)));
}
```

Add `frame: None` to `state()` first so these compile once the field
exists. Then:

```rust
#[test]
fn rekey_moves_state_and_keeps_the_frame() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let before = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let mut slot = slot(&store, &before);
    let frame = Some(Frame::sized(700.0, 800.0));
    store.save(&slot, &DocState { frame, ..state(1) }).unwrap();
    let after = DocKey::new(b"pdf a, recompiled", Path::new("/papers/a.pdf"));
    store.rekey(&mut slot, after.clone());
    assert_eq!(loaded(&store, &after).unwrap().frame, frame);
}

#[test]
fn last_frame_is_the_newest_usable_size() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let old = DocKey::new(b"pdf old", Path::new("/papers/old.pdf"));
    let new = DocKey::new(b"pdf new", Path::new("/papers/new.pdf"));
    let framed = |width: f32, height: f32| DocState {
        frame: Some(Frame::sized(width, height)),
        ..state(1)
    };
    store.save(&slot(&store, &old), &framed(700.0, 800.0)).unwrap();
    store.save(&slot(&store, &new), &framed(500.0, 600.0)).unwrap();
    set_age(&docs(&dir).join(format!("{}.toml", old.hex())), 100);
    assert_eq!(store.last_frame(), Some(Frame::sized(500.0, 600.0)));
}

#[test]
fn last_frame_skips_entries_without_one() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let framed = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let bare = DocKey::new(b"pdf b", Path::new("/papers/b.pdf"));
    store
        .save(
            &slot(&store, &framed),
            &DocState { frame: Some(Frame::sized(700.0, 800.0)), ..state(1) },
        )
        .unwrap();
    store.save(&slot(&store, &bare), &state(2)).unwrap();
    set_age(&docs(&dir).join(format!("{}.toml", framed.hex())), 100);
    assert_eq!(store.last_frame(), Some(Frame::sized(700.0, 800.0)));
}
```

- [ ] **Step 2: Run them and watch them fail**

Run: `cargo test -p noido-state frame` and
`cargo test -p noido-state last_frame`
Expected: compile errors naming the missing `DocState.frame` field and
`Store::last_frame`; after the field exists, the serialization/lookup
assertions fail.

- [ ] **Step 3: Implement**

- `DocState`: add
  ```rust
  /// Where the document's window was; absent from entries written before
  /// frames moved into the state.
  pub frame: Option<Frame>,
  ```
  after `transforms`.
- `Entry`: add, immediately before `pages`:
  ```rust
  // Absent from entries written before the frame moved here.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  frame: Option<Frame>,
  ```
- `Entry::new`: `frame: doc.frame` (keep the `window` argument for now;
  Task 6 removes it).
- `Entry::state`: `frame: self.frame.filter(Frame::has_size)`.
- `Store::load`: no change to its signature; the entry's `state()`
  already carries the frame.
- `Store::last_frame`:
  ```rust
  /// The size of the most recently written frame that has one, with no
  /// place: a document with no frame of its own opens as big as the last.
  pub fn last_frame(&self) -> Option<Frame> {
      let mut entries = self.files_with(STATE_SUFFIX);
      entries.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
      entries.into_iter().find_map(|(hex, _)| {
          let entry = read_entry(&self.docs.join(format!("{hex}{STATE_SUFFIX}")))?;
          let frame = entry.frame?;
          frame
              .has_size()
              .then_some(Frame::sized(frame.width, frame.height))
      })
  }
  ```
- Add `frame: None` to the `DocState` literals in `app.rs`.
- Keep `VERSION` at 1.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p noido-state` and `cargo test -p gui-egui`
Expected: PASS, including `a_pdf_state_file_is_written_as_before` (no
`[frame]` when the frame is `None`).

- [ ] **Step 5: Commit**

```bash
just fmt
just check
jj commit -m "state: keep the window frame in the document's entry"
```

---

### Task 3: Capture the frame, and keep the normal one while maximized

**Files:**
- Modify: `crates/noido-state/src/lib.rs` (`Frame.maximized`).
- Modify: `crates/noido-state/tests/store.rs`
  (`a_maximized_frame_round_trips_with_the_state`).
- Modify: `crates/frontends/gui-egui/src/frame.rs` (add `frame_of`,
  `LIVE_MAXIMIZED` and their tests, moved from `shell.rs`).
- Modify: `crates/frontends/gui-egui/src/shell.rs` (delete `frame_of`
  and its test; keep `window_builder` until Task 5).
- Modify: `crates/frontends/gui-egui/src/app.rs` (`NoidoApp` fields,
  `new`, `show`, `capture_frame`, `with_persistence`, `doc_state`,
  `window_frame`; `Harness` rects; tests).
- Test: `crates/noido-state/tests/store.rs`,
  `crates/frontends/gui-egui/src/frame.rs` (unit), `app.rs` (harness).

**Interfaces:**
- Consumes: `DocState.frame`, `Store::last_frame` (Task 2).
- Produces: `Frame.maximized: bool`;
  `frame::frame_of(info, content) -> Option<Frame>`;
  `NoidoApp::window_frame() -> Option<Frame>`.

- [ ] **Step 1: Write the failing tests**

In `crates/frontends/gui-egui/src/frame.rs`, move the existing
`the_frame_is_the_outer_position_and_the_inner_size` and
`a_window_is_never_opened_smaller_than_the_minimum` tests from
`shell.rs`, then add:

```rust
#[test]
fn a_window_without_rects_is_as_big_as_its_content() {
    let info = egui::ViewportInfo::default();
    let content = egui::Rect::from_min_size(
        egui::pos2(0.0, 0.0),
        egui::vec2(700.0, 800.0),
    );
    assert_eq!(frame_of(&info, content), Some(Frame::sized(700.0, 800.0)));
}

#[test]
fn a_minimized_or_fullscreen_window_has_no_frame() {
    let content = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(700.0, 800.0));
    let mut info = egui::ViewportInfo::default();
    info.minimized = Some(true);
    assert_eq!(frame_of(&info, content), None);
    info.minimized = Some(false);
    info.fullscreen = Some(true);
    assert_eq!(frame_of(&info, content), None);
}
```

In `crates/noido-state/tests/store.rs`:

```rust
#[test]
fn a_maximized_frame_round_trips_with_the_state() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        frame: Some(Frame {
            x: Some(40.0),
            y: Some(60.0),
            width: 700.0,
            height: 800.0,
            maximized: true,
        }),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key), Some(saved));
    let text = fs::read_to_string(docs(&dir).join(format!("{}.toml", key.hex()))).unwrap();
    let frame_table = text.split("[frame]").nth(1).unwrap();
    assert!(frame_table.contains("maximized = true"), "{text}");
}
```

In `app.rs` tests, with the `Harness` reporting rects (Step 3):

```rust
#[test]
fn a_window_frame_is_saved_with_the_state() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h = Harness::build(|app| {
        app.with_persistence(store.clone(), test_slot(dir.path()), None)
    });
    h.frames(150, vec![]);
    let frame = store.load(test_key()).1.unwrap().frame.unwrap();
    assert_eq!(
        frame,
        Frame {
            x: Some(0.0),
            y: Some(0.0),
            width: 900.0,
            height: 1000.0,
            maximized: false,
        }
    );
}

#[test]
fn save_now_saves_the_frame() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h = Harness::build(|app| {
        app.with_persistence(store.clone(), test_slot(dir.path()), None)
    });
    h.frames(1, vec![]);
    h.app.save_now();
    assert!(store.load(test_key()).1.unwrap().frame.is_some());
}

#[test]
#[cfg(not(target_os = "macos"))]
fn a_maximized_window_keeps_its_normal_frame() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut h = Harness::build(|app| {
        app.with_persistence(store.clone(), test_slot(dir.path()), None)
    });
    let normal = h.app.window_frame().unwrap();
    h.maximized = true;
    h.frames(1, vec![]);
    assert_eq!(
        h.app.window_frame(),
        Some(Frame { maximized: true, ..normal })
    );
}

#[test]
#[cfg(not(target_os = "macos"))]
fn a_restored_maximized_window_is_maximized() {
    let dir = tempfile::TempDir::new().unwrap();
    let saved = Frame {
        x: Some(40.0),
        y: Some(60.0),
        width: 700.0,
        height: 800.0,
        maximized: true,
    };
    let restored = DocState { frame: Some(saved), ..remembered(0) };
    let h = Harness::build(|app| {
        app.with_persistence(
            Store::at(dir.path()),
            test_slot(dir.path()),
            Some(restored),
        )
    });
    assert!(h.maximized, "the window was not asked to maximize");
    assert_eq!(h.app.window_frame(), Some(saved));
}

The two `maximized` harness tests are gated off macOS: `LIVE_MAXIMIZED`
is false there, so the app neither reads nor restores the flag (the
macOS CI leg runs these tests too).

#[test]
fn a_frame_less_pass_keeps_the_last_frame() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = Harness::build(|app| {
        app.with_persistence(
            Store::at(dir.path()),
            test_slot(dir.path()),
            None,
        )
    });
    let before = h.app.window_frame();
    h.fullscreen = true;
    h.frames(1, vec![]);
    assert_eq!(h.app.window_frame(), before);
}

#[test]
fn a_sized_pass_does_not_erase_a_known_position() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = Harness::build(|app| {
        app.with_persistence(
            Store::at(dir.path()),
            test_slot(dir.path()),
            None,
        )
    });
    let placed = h.app.window_frame().unwrap();
    h.app.capture_frame(Frame::sized(700.0, 800.0));
    assert_eq!(
        h.app.window_frame(),
        Some(placed),
        "a placeless pass erased the window's place"
    );
}
```

- [ ] **Step 2: Run them and watch them fail**

Run: `cargo test -p gui-egui a_window_without_rects` and
`cargo test -p gui-egui a_window_frame_is_saved`
Expected: `frame_of` has the wrong arity / no `maximized` field; the
harness tests fail because `window_frame` does not exist and no frame is
written.

- [ ] **Step 3: Implement**

- `Frame.maximized`: `#[serde(default, skip_serializing_if =
  "std::ops::Not::not")] pub maximized: bool`; `Frame::sized` sets it
  `false`. Add `maximized: false` to every `Frame` literal in the state
  and frontend tests (`some_frame()`, the frame tests in `store.rs`).
- In `frame.rs`:
  ```rust
  /// Whether the platform reports a live maximized state. macOS's
  /// `ViewportInfo` caches the creation-time value (querying it later
  /// deadlocks AppKit), so a user's later zoom or unzoom is invisible.
  pub(crate) const LIVE_MAXIMIZED: bool = !cfg!(target_os = "macos");

  pub(crate) fn frame_of(
      info: &egui::ViewportInfo,
      content: egui::Rect,
  ) -> Option<Frame> {
      if info.minimized == Some(true) || info.fullscreen == Some(true) {
          return None;
      }
      let size = info.inner_rect.map(|rect| rect.size()).unwrap_or_else(|| content.size());
      if !size.x.is_finite()
          || !size.y.is_finite()
          || size.x <= 0.0
          || size.y <= 0.0
      {
          return None;
      }
      let maximized = LIVE_MAXIMIZED && info.maximized.unwrap_or(false);
      let position = info.outer_rect.map(|rect| rect.min);
      Some(match position {
          Some(pos) if pos.x.is_finite() && pos.y.is_finite() => Frame {
              x: Some(pos.x),
              y: Some(pos.y),
              width: size.x,
              height: size.y,
              maximized,
          },
          _ => Frame { maximized, ..Frame::sized(size.x, size.y) },
      })
  }
  ```
  (`frame_of` returns the placeless frame on a rect-less pass; the
  capture guard below decides whether it may replace a placed one.)
- `NoidoApp`: add `frame: Option<Frame>` and `maximized_pending: bool`,
  both initialized in `new` to `None` and `false`.
- `with_persistence`:
  ```rust
  let frame = restored
      .as_ref()
      .and_then(|state| state.frame)
      .or_else(|| store.last_frame());
  self.frame = frame;
  self.maximized_pending =
      crate::frame::LIVE_MAXIMIZED && frame.is_some_and(|frame| frame.maximized);
  ```
- At the start of `show`, after `let ctx = ui.ctx().clone();`:
  ```rust
  let restoring = std::mem::take(&mut self.maximized_pending);
  if restoring {
      ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
  } else if let Some(frame) = crate::frame::frame_of(
      ctx.input(|i| i.viewport()),
      ctx.content_rect(),
  ) {
      self.capture_frame(frame);
  }
  ```
- `capture_frame`:
  ```rust
  /// Remembers the window's frame; a maximized one keeps the size and
  /// place it had before, so un-maximizing returns to them, and a frame
  /// with no place never replaces one that has a place.
  pub(crate) fn capture_frame(&mut self, frame: Frame) {
      if frame.maximized
          && let Some(last) = &mut self.frame
      {
          last.maximized = true;
          return;
      }
      if !frame.has_position() && self.frame.is_some_and(|last| last.has_position()) {
          return;
      }
      self.frame = Some(frame);
  }
  ```
- `doc_state()`: `frame: self.frame`.
- `window_frame()`: `pub(crate) fn window_frame(&self) -> Option<Frame> { self.frame }`.
- `Harness::frames`: build
  `let rect = Rect::from_min_size(pos2(0.0, 0.0), self.size);` and put
  `inner_rect: Some(rect), outer_rect: Some(rect)` in the ROOT
  `ViewportInfo`.
- Delete `frame_of` and its test from `shell.rs`. Its legacy per-window
  capture in `show_windows` keeps working until Task 5: it calls
  `crate::frame::frame_of(ui.ctx().input(|i| i.viewport()), ui.ctx().content_rect())`
  there. Task 5 removes the capture and the `Window.frame` plumbing.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p gui-egui frame` and `cargo test -p gui-egui window_frame`
Expected: PASS; `just test` still green for the state crate.

- [ ] **Step 5: Commit**

```bash
just fmt
just check
jj commit -m "egui: remember the window's frame in the document's state"
```

---

### Task 4: Stop using eframe's persistence

**Files:**
- Modify: `Cargo.toml:58` (eframe without `features = ["persistence"]`),
  `Cargo.lock`.
- Modify: `crates/frontends/gui-egui/src/main.rs` (the Linux `run`'s
  `persistence_path` and `persist_window: true`, and the macOS
  `run_app`'s `persist_window: false`).
- Modify: `crates/frontends/gui-egui/src/failure.rs:31`
  (`persist_window: false`).

**Interfaces:**
- Consumes: nothing.
- Produces: no eframe `persistence` feature, no persistence fields.

- [ ] **Step 1: Change the dependency and the fields**

`Cargo.toml`:

```toml
eframe = "0.37"
```

Remove `persist_window` (three sites: the Linux `run`, `run_app`, and
`failure.rs`) and `persistence_path` (the Linux `run`).

- [ ] **Step 2: Update the lock and check**

Run: `cargo check --workspace` (updates `Cargo.lock`), then
`grep -n "persistence" Cargo.toml crates/frontends/gui-egui/Cargo.toml`
(expected: nothing) and `just check`.

- [ ] **Step 3: Verify eframe no longer persists**

Run: `cargo tree -p eframe -e features | grep -i persistence`
Expected: no `persistence` feature edge. Optionally, in a scratch
`XDG_DATA_HOME`, run `just build` and start the app, quit, and confirm
no `noido/app.ron` and no `docs/*.window.ron` appear.

- [ ] **Step 4: Commit**

```bash
just check
jj commit -m "egui: stop using eframe's window persistence

The frame goes in the document's entry from now on; eframe has no
window store left to keep."
```

---

### Task 5: Open each window at its saved frame

**Files:**
- Modify: `crates/frontends/gui-egui/src/frame.rs`
  (`window_builder` moved from `shell.rs`, with its tests).
- Modify: `crates/frontends/gui-egui/src/main.rs:560-600` (Linux/Windows
  `run` builds the viewport from the frame).
- Modify: `crates/frontends/gui-egui/src/document.rs` (`Opened` loses
  `slot`; the `slot` local goes).
- Modify: `crates/frontends/gui-egui/src/shell.rs` (`Window.kept`,
  `Window.frame`, `Window::save_frame`, the capture in `show_windows`,
  `Shell::insert`, `Request::Closed`, `shut_down`; tests).
- Modify: `crates/frontends/gui-egui/src/app.rs` (remove
  `NoidoApp::persistence`; update `reload_saves_under_new_key`).
- Test: `frame.rs` (moved builder tests), `shell.rs` (frame tests),
  `app.rs` (`reload_saves_under_new_key`).

**Interfaces:**
- Consumes: `NoidoApp::window_frame` (Task 3), `DocState.frame` (Task 2).
- Produces: `frame::window_builder(builder, frame) -> ViewportBuilder`.

- [ ] **Step 1: Write the failing tests**

In `shell.rs`, adapt the existing frame tests:

```rust
#[test]
fn closing_a_window_keeps_its_frame() {
    let dir = tempfile::TempDir::new().unwrap();
    let ctx = egui::Context::default();
    let mut shell = shell_with(&ctx, Some(dir.path().to_path_buf()));
    let path = fixture("text.pdf");
    handle_now(&mut shell, &ctx, open(path.clone(), None));
    seen_at(&shell, id_of(&path), some_frame());
    shell.handle(&ctx, Request::Closed(id_of(&path)));
    let store = Store::at(dir.path());
    let saved = store.load(DocKey::new(b"x", &path)).1.unwrap();
    assert_eq!(saved.frame, Some(some_frame()));
}
```

`seen_at` becomes:

```rust
fn seen_at(shell: &Shell, id: ViewportId, frame: Frame) {
    let (_, window) = shell.windows.iter().find(|(i, _)| *i == id).unwrap();
    lock(&window.app).capture_frame(frame);
}
```

Add (`remembered` is private to `app::tests`; make it `pub(crate)` for
this test):

```rust
#[test]
fn a_new_document_opens_at_the_last_windows_size() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let other = DocKey::new(b"some other pdf", Path::new("/papers/other.pdf"));
    let saved = DocState {
        frame: Some(Frame::sized(700.0, 800.0)),
        ..crate::app::tests::remembered(0)
    };
    store.save(&store.load(other).0, &saved).unwrap();
    let ctx = egui::Context::default();
    let mut shell = shell_with(&ctx, Some(dir.path().to_path_buf()));
    handle_now(&mut shell, &ctx, open(fixture("text.pdf"), None));
    let (_, window) = shell.windows.iter().next().unwrap();
    assert_eq!(window.opens_at, Some(Frame::sized(700.0, 800.0)));
}
```

Add the saved-frame case as well (the shell test module imports only
`DocKey`, `Frame`, `Store` today; add `DocState`, and make `remembered`
`pub(crate)`). It needs the fake loader to hand the app the state it
finds, not `None`: change `fake_open_doc` to

```rust
let (slot, restored) = Store::at(dir).load(DocKey::new(b"x", path));
app.with_persistence(Store::at(dir), slot, restored)
```

instead of passing `None`; a saved frame is then restored by
`with_persistence` rather than falling back to `last_frame`.

```rust
#[test]
fn a_document_opens_at_its_saved_frame() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let path = fixture("text.pdf");
    let frame = Frame {
        x: Some(40.0),
        y: Some(60.0),
        width: 700.0,
        height: 800.0,
        maximized: false,
    };
    let saved = DocState {
        frame: Some(frame),
        ..crate::app::tests::remembered(0)
    };
    store
        .save(&store.load(DocKey::new(b"x", &path)).0, &saved)
        .unwrap();
    let ctx = egui::Context::default();
    let mut shell = shell_with(&ctx, Some(dir.path().to_path_buf()));
    handle_now(&mut shell, &ctx, open(path.clone(), None));
    let (_, window) = shell.windows.iter().next().unwrap();
    assert_eq!(window.opens_at, Some(frame));
}
```

Update `reload_saves_under_new_key` in `app.rs`: it calls
`store.window_file(&slot)` (`app.rs:9049`), which Task 6 deletes.
Capture `let frame = h.app.window_frame();` before the reload, and
replace the assertion with one that the entry under the recompiled key
still carries the frame:

```rust
assert_eq!(
    store.load(recompiled_key()).1.unwrap().frame,
    frame
);
```

`some_frame()` gains `maximized: false`; the builder tests
(`a_window_opens_where_it_was`,
`a_window_with_only_a_size_is_placed_by_the_system`,
`a_window_is_never_opened_smaller_than_the_minimum`) move to `frame.rs`
and import `window_builder` from there.

- [ ] **Step 2: Run them and watch them fail**

Run: `cargo test -p gui-egui closing_a_window_keeps_its_frame`,
`cargo test -p gui-egui a_document_opens_at_its_saved_frame` and
`cargo test -p gui-egui a_new_document_opens_at_the_last_windows_size`
Expected: the two `opens_at` tests fail because the shell still reads
`store.load_frame`, which finds no `.frame.toml`; the close test may
already pass once `seen_at` uses `capture_frame` (Task 3 gave the app
the frame) and must stay passing after the cleanup.

- [ ] **Step 3: Implement**

- Move `window_builder` (unchanged behavior) to `frame.rs` as
  `pub(crate)`; keep `MIN_WINDOW_SIZE`/`DEFAULT_WINDOW_SIZE` in
  `main.rs`, referenced as `crate::…`.
- `main.rs::run`: replace the viewport construction with
  ```rust
  let options = eframe::NativeOptions {
      viewport: crate::frame::window_builder(
          own_title_bar(
              egui::ViewportBuilder::default()
                  .with_title(format!("{name} — noido"))
                  .with_app_id("noido")
                  .with_icon(icon::window_icon()),
          ),
          opened.app.window_frame(),
      ),
      ..Default::default()
  };
  ```
  The `NativeOptions` fields `persist_window` and `persistence_path`
  are already gone (Task 4).
- `app.rs`: remove `NoidoApp::persistence()`; nothing uses it now that
  the shell takes the frame from the app.
- `document.rs`: `Opened { app, name }`; remove the `slot` local and
  field; update `main.rs`.
- `shell.rs`: `Window` loses `kept` and `frame`, and
  `Window::save_frame` goes; `Shell::insert` uses
  `let opens_at = app.window_frame();`; `Request::Closed` and
  `shut_down` only call `save_now()`; `show_windows` loses the
  `frame`/`frame_of` capture. Delete the `window_builder` function and
  its tests (moved), and the now-unused imports.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p gui-egui` and `cargo test -p noido-state`
Expected: PASS. `just check` green.

- [ ] **Step 5: Commit**

```bash
just fmt
just check
jj commit -m "egui: open each window at its saved frame"
```

---

### Task 6: Delete the window files and their prune sweep

**Files:**
- Modify: `crates/noido-state/src/lib.rs` (`Slot`, `load`, `save`,
  `rekey`, `prune`, `window_file`, `save_frame`, `load_frame`,
  `window_path`, `frame_path`, `window_name`, `window_names`,
  `window_stem`, module docs, suffix constants).
- Modify: `crates/noido-state/tests/store.rs`.
- Modify: `crates/frontends/gui-egui/src/shell.rs` (imports only).

**Interfaces:**
- Consumes: nothing new.
- Produces: `Store` without window/frame APIs; `Slot { key, edited }`.

- [ ] **Step 1: Write the failing tests**

Add to `store.rs`:

```rust
#[test]
fn prune_removes_the_old_window_and_frame_files() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(1)).unwrap();
    let window = docs(&dir).join(format!("{}.window.ron", key.hex()));
    let frame = docs(&dir).join(format!("{}.frame.toml", key.hex()));
    for path in [&window, &frame] {
        fs::write(path, "old").unwrap();
        set_age(path, 2 * 60 * 60);
    }
    store.prune(10);
    assert!(!window.exists(), "left the old window file");
    assert!(!frame.exists(), "left the old frame file");
    assert!(docs(&dir).join(format!("{}.toml", key.hex())).exists());
}

#[test]
fn prune_keeps_a_fresh_old_window_file() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(1)).unwrap();
    let window = docs(&dir).join(format!("{}.window.ron", key.hex()));
    fs::write(&window, "being written by an old noido").unwrap();
    store.prune(10);
    assert!(window.exists(), "swept a file an old noido may be writing");
}
```

- [ ] **Step 2: Run them and watch them fail**

Run: `cargo test -p noido-state prune_removes_the_old_window_and_frame_files`
Expected: FAIL — the kept entry owns the window/frame hash, so the old
sweep leaves both files.

- [ ] **Step 3: Implement**

- `Slot`: remove `window`; `load` no longer reads `entry.window`; both
  constructions are `Slot { key, edited }`.
- `Entry`: remove `window`; `Entry::new(path, doc)` drops the argument
  (old entries' `window` key is ignored by serde).
- Delete `window_file`, `save_frame`, `load_frame`, `window_path`,
  `frame_path`, `window_name`, `window_names`, `window_stem`.
- `rekey`: only `fs::rename` the entry.
- `prune`:
  ```rust
  pub fn prune(&self, keep: usize) {
      let mut entries = self.files_with(STATE_SUFFIX);
      entries.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
      for (hex, _) in entries.iter().skip(keep) {
          let _ = fs::remove_file(self.docs.join(format!("{hex}{STATE_SUFFIX}")));
      }
      // Written by noido before the frame moved into the entry.
      self.remove_stale(&self.docs, is_legacy_window);
      self.remove_stale(&self.docs, is_temp);
      self.remove_stale(&self.dir, is_temp);
  }
  ```
  with
  ```rust
  fn is_legacy_window(name: &str) -> bool {
      name.ends_with(LEGACY_WINDOW_SUFFIX) || name.ends_with(LEGACY_FRAME_SUFFIX)
  }
  ```
  and the two constants renamed. Remove the `HashSet` import if it is
  now unused.
- Update the module docs: one file per document, holding its state and
  frame; no window files.
- Delete the tests this makes obsolete: `entry_without_window_uses_its_own_hash`,
  `rekey_moves_state_keeps_window` (replaced in Task 2),
  `save_after_rekey_records_window`, `new_document_window_copies_newest`,
  `prune_removes_orphan_window_files`, `prune_keeps_a_fresh_orphan_window`,
  `prune_keeps_the_window_of_a_kept_entry_that_names_none`,
  `prune_keeps_the_old_window_and_frame_of_a_kept_document`,
  `prune_keeps_the_window_of_a_rekeyed_document`,
  `prune_keeps_the_window_a_kept_entry_names_when_the_stale_one_goes`,
  `prune_keeps_the_hash_window_of_a_kept_entry_a_stale_entry_names`,
  `prune_removes_named_window_file`, `frame_round_trips`,
  `a_new_document_takes_the_newest_size_only`, `prune_removes_frames`.
  Replace `path_fallback_refiles_state_and_keeps_window` with
  `path_fallback_refiles_state_and_keeps_frame` (save a frame, load by a
  new hash, assert the frame survives and only one `.toml` remains).
  Update `a_pdf_state_file_is_written_as_before` (`store.rs:1616`): drop
  the `window = "…"` line and the `let window` variable from its
  expected text, since `Entry.window` is gone.
- `shell.rs`: fix the `noido_state` import (no `Slot`).

- [ ] **Step 4: Run the tests**

Run: `cargo test -p noido-state` and `cargo test -p gui-egui`
Expected: PASS; `just check` green. Check that no code mentions
`window_file`, `save_frame` or `load_frame`:
`grep -rn "window_file\|save_frame\|load_frame" crates`.

- [ ] **Step 5: Commit**

```bash
just fmt
just check
jj commit -m "state: drop the window files the frame no longer needs

The frame lives in the entry now, on every platform.
Fixes #232."
```

---

## Self-Review Notes

- Spec coverage: `Frame` options (Task 1), entry table and `last_frame`
  (Task 2), capture/maximized/first-pass rule (Task 3), eframe feature
  (Task 4), restore on both platforms and the shell (Task 5), removal
  and legacy sweep (Task 6). Non-goals (migration, fullscreen, SQLite,
  #229) have no tasks, by design.
- #229 is not touched: `prune` here only drops the window sweep; its
  entry-selection rule still keeps the newest `keep` and is left ready
  for the annotation exception.
- Type names used across tasks: `Frame { x, y, width, height,
  maximized }`; `DocState.frame`; `Store::last_frame`;
  `frame::frame_of`; `frame::window_builder`;
  `NoidoApp::window_frame`; `NoidoApp::capture_frame`.
