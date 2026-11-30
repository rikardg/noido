# The document's window frame lives in its state entry

- Issue: #232, "Keep window geometry in the document's state file, not
  eframe's .ron".
- Date: 2026-11-30.
- Follows: this change comes before #229 (prune must not delete
  highlights); after it, prune has no window or frame sweep left to
  protect, and #229 becomes the annotation check alone.

## Intent

Every document's window geometry is kept in its own
`docs/<hash>.toml` entry, written and restored by noido itself on every
platform. The separate window files go away: eframe's
`<name>.window.ron` on Linux and Windows, and noido's
`<name>.frame.toml` on macOS.

The why is not only tidiness. There are three stores for one thing
today, and the entry has to name the window file that eframe keeps
writing under the hash the document had at launch. That naming is what
makes rekeying, edited-in-place files and prune's window sweep
complicated, and it has already produced bugs (#194). One store removes
the whole category, makes the planned SQLite store (#230) simpler, and
lets #229 be a small, obvious change.

## Today

- Linux and Windows: eframe persists `WindowSettings` in
  `<name>.window.ron` (enabled by `persist_window: true` and
  `persistence_path`). Those settings are the normal geometry (inner
  size in points, outer position in pixels, scale factor), plus
  `maximized` and `fullscreen`. eframe saves every 30 seconds and at
  exit. A new document gets a copy of the newest window file, so it
  opens where the last window was.
- macOS: two or more document windows share one process; eframe persists
  only the root viewport, so noido saves `Frame` per window in
  `<name>.frame.toml` on close and quit, and restores it when it builds
  the viewport. A document without a frame file takes the newest frame's
  size, with no position.
- `Slot` carries the `window` name; `Entry` records it; `rekey` leaves
  the window file where it is; `prune` keeps the window and frame files
  that kept entries use, and sweeps the ones no entry names once they
  are an hour old.

## Goals

- The frame is part of `DocState` and is written in the document's TOML
  entry as a `[frame]` table.
- It is captured every shown pass and saved by the same two-second
  debounce, `save_now` and `on_exit` path that save the rest of the
  state; closing a macOS window and quitting save it too.
- Every platform restores it: Linux and Windows in `NativeOptions`, the
  macOS shell in the deferred viewport's builder.
- eframe's window persistence is off and its `.ron` is neither read nor
  written.
- No window or frame files, no `Slot.window`, no `Entry.window`, and no
  window/frame sweep in `prune`.
- The macOS behavior becomes the behavior everywhere: outer position and
  inner size in points; a frame without a position carries only a size;
  a document without a frame takes the newest frame's size, not its
  place.
- On Linux and Windows, a maximized window reopens maximized, and its
  normal geometry is what is kept (eframe restored `maximized` today;
  dropping it there would be a regression). macOS stays geometry-only,
  as it is today: egui-winit samples `maximized` once at window creation
  and never refreshes it there (querying it later deadlocks AppKit), so
  a later user zoom or unzoom is invisible and the flag cannot be
  trusted.
- `.window.ron` and `.frame.toml` files left by the old version are
  removed by `prune` once they are an hour old.

## Non-goals

- Migrating the old files. The first launch after the upgrade opens the
  window at the default size (or, for a new document, at the last
  window's size). eframe's `.ron` is its own layout with private fields;
  parsing it once is not worth the fragility, and `prune` runs before
  any document opens, so a `.frame.toml` migration would have to live in
  `prune`.
- Restoring fullscreen. Fullscreen is transient, and reopening straight
  into it is surprising. A frame captured while fullscreen is ignored;
  the last normal frame stays.
- Restoring `maximized` on macOS. Its window state is not readable live
  (see the constraint below), and macOS never restored it.
- SQLite (#230), annotation pruning (#229), or any other state change.
- Pixel-exact restoration across monitors with different scale factors.
  Positions and sizes are in points, as macOS has them today.
- Restoring macOS window order, focus or non-document windows. None of
  that is saved today.

## Anti-goals

- Two writers to one entry (a frame saver and a state saver). A frame
  read-modify-write would race the debounced save and re-parse the file
  for every window move.
- A second file just for the frame.
- Making annotation retention harder: #229 will add "keep entries with
  highlights or pins" to `prune`; this change must leave `prune`'s
  entry selection simple.

## Constraints

- Everything in `Frame` is written into a TOML entry, and TOML has no
  NaN. `Frame::sized` used `f32::NAN` for its absent position.
- `DocState` is compared with `PartialEq` to decide when to save. NaN
  never equals itself, so a sized frame with NaN positions would look
  changed every frame and save every two seconds.
- On Wayland winit's `Window::inner_position` returns `Err(NotSupported)`,
  so egui-winit's `inner_rect` and `outer_rect` are both `None` every
  pass; the size has to come from `egui::Context::content_rect()`.
  macOS can also report neither rect on a transient pass (a failed
  position query); a placeless capture must not erase a placed frame.
- On macOS egui-winit sets `ViewportInfo.maximized` and `minimized` only
  at window creation (`is_init`), because querying them later deadlocks
  AppKit; an app `ViewportCommand::Maximized` updates the cached value.
  A user's later zoom or unzoom is never reported.
- eframe 0.37's `NativeOptions::persist_window` and
  `persistence_path` exist whatever the feature; the `persistence`
  feature brings `App::save`/auto-save and eframe's storage. With the
  feature off, eframe creates no storage directory and reads no
  `app.ron`.
- `Entry.pages` is an array of tables and must stay last in the entry;
  `[frame]` is written before it.
- Old entries with `window = "…"` must keep loading. `Entry` has no
  `deny_unknown_fields`, so serde ignores the key once the field is
  gone.
- `just check` runs with `--locked`; changing eframe's features must
  leave `Cargo.lock` updated.
- The state file's `VERSION` stays 1: the new field and table are
  additive and absent from old files, which is what `#[serde(default)]`
  is for.

## Approaches

### Where the frame lives

1. **`DocState.frame` (chosen).** `DocState` is already the entry's
   content, so the frame needs no second writer: `doc_state()` includes
   it, `Store::save` writes it, `Store::load` returns it. `Persistence`'s
   existing "saved vs current" comparison covers it. Every test that
   builds a `DocState` gains `frame: None`, but the save and load
   signatures do not change.
2. **A `Persistence.frame` passed to `Store::save(slot, state, frame)`.**
   Leaves `DocState` alone, but changes `save` and `load` everywhere, and
   `load` has to return the frame in some new tuple or wrapper. More
   churn for the same data.
3. **`Store::update_frame` read-modify-write.** Keeps `DocState` but
   gives the entry two writers, re-parses it on every frame save, and can
   lose a concurrent state save. Rejected.

### Maximized and fullscreen

1. **Geometry only.** What macOS does now: a maximized window's enlarged
   rectangle is saved and reopens as a large normal window; fullscreen is
   ignored. Least code, but a regression on Linux and Windows, where
   eframe restored `maximized`.
2. **Geometry + `maximized` on Linux and Windows (chosen).**
   `Frame.maximized` is captured only where the platform reports it
   live; while the window is maximized the last normal geometry is kept;
   restore places the window and then maximizes it. macOS stays
   geometry-only: its flag is a creation-time cache, so trusting it
   would record a later user zoom as "not maximized" and a later unzoom
   after a restore as "maximized". Fullscreen is not restored anywhere.
3. **Full parity with eframe, including macOS via AppKit.** The query is
   easy (`NSWindow::isZoomed`), but noido has no reliable mapping from a
   deferred viewport to its `NSWindow` (egui hands out no window, and the
   `ViewportId` is a hash of the document path), so it would need new
   window bookkeeping. Not worth it for a state macOS never restored.
4. **Full parity with eframe's `fullscreen`.** Rejected as surprising
   and transient.

### The old files

1. **No migration (chosen).** The stale `.window.ron` and `.frame.toml`
   are swept by `prune` after `STALE_AFTER`. One launch opens at the
   default size.
2. **Migrate macOS `.frame.toml` only.** It is our own `Frame` TOML, so
   parsing is easy, but `prune` runs before documents load; the sweep
   would have to move into `prune` or wait a run, for one window
   position. Rejected.

## Design

### `Frame`

```rust
pub struct Frame {
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}
```

- `Frame::sized(width, height)` sets `x`/`y` to `None`.
- `has_position` is true when both are `Some` and finite; `has_size` is
  unchanged (positive and finite).
- Serde: `x` and `y` are `#[serde(default, skip_serializing_if =
  "Option::is_none")]`; `maximized` is `#[serde(default,
  skip_serializing_if = "std::ops::Not::not")]`. Old `.frame.toml` files
  with numeric `x`/`y` still parse, into `Some`.

### `DocState` and the entry

- `DocState` gains `pub frame: Option<Frame>`, documented as where the
  document's window was and whether it was maximized.
- `Entry` gains `frame: Option<Frame>` before `pages`; absent when
  `None`. It is written as a `[frame]` table:

  ```toml
  [frame]
  x = 40.0
  y = 60.0
  width = 700.0
  height = 800.0
  maximized = true
  ```

  A sized-only frame has only `width` and `height`.
- `Entry::new` writes `doc.frame`; `Entry::state` drops a frame whose
  size is unusable (`filter(Frame::has_size)`), as it drops other
  unreadable values on load.
- `Store::save` is unchanged apart from `Entry::new` no longer taking a
  window name.
- `Store::load` returns the entry's frame as-is. A frame-less entry is
  not an error; the frontend decides the opening size.
- New `Store::last_frame() -> Option<Frame>`: the size (no position, not
  maximized) of the most recently written entry that has a usable frame,
  skipping entries without one. This is the old `load_frame` fallback
  for a document with no frame of its own.

### Capture

`crates/frontends/gui-egui/src/frame.rs` gains:

```rust
pub(crate) fn frame_of(info: &egui::ViewportInfo, content: egui::Rect) -> Option<Frame>;
```

- `None` while minimized or fullscreen: those say nothing about the
  normal frame.
- The size is `info.inner_rect`'s size, else `content.size()` (Wayland,
  where both rects are missing). A non-positive or non-finite size gives
  `None`.
- The position is `info.outer_rect`'s top-left when present; otherwise
  the frame is sized-only.
- `maximized` is `info.maximized.unwrap_or(false)` on platforms that
  report it live; on macOS it is always false. A
  `const LIVE_MAXIMIZED: bool = !cfg!(target_os = "macos")` names the
  distinction.

`NoidoApp` gains `frame: Option<Frame>` and `maximized_pending: bool`:

- `show` first runs `maximize_if_restored`: when `maximized_pending` was
  set, it sends `ViewportCommand::Maximized(true)` once and skips this
  pass's capture. The builder never maximizes, so placement and
  maximizing do not fight (the X11 workaround eframe does for itself).
- Every other shown pass calls `capture_frame(frame_of(...))`; a missing
  frame keeps the last one.
- `capture_frame` replaces the frame, except that a maximized frame only
  sets the `maximized` flag on the last frame (the saved geometry stays
  the normal one; with no frame yet, the maximized one is kept as a best
  effort), and a frame without a position never replaces one that has
  one. The last rule is what keeps a restored position through a
  transient rect-less pass on macOS or X11, while Wayland (which never
  reports a position) still gets its size-only frames.
- `doc_state()` includes `self.frame`; the existing two-second debounce,
  `save_now` and `on_exit` therefore save it. Moving a window resets the
  debounce like any other state change.
- `window_frame()` exposes the frame the window opens at.

### Restore and opening

- `NoidoApp::with_persistence` sets

  ```rust
  self.frame = restored.and_then(|state| state.frame).or_else(|| store.last_frame());
  self.maximized_pending =
      LIVE_MAXIMIZED && self.frame.is_some_and(|frame| frame.maximized);
  ```

  So a document with a saved frame opens there; a document with none
  (new, or written before this change) opens as big as the last window,
  where the system puts it.
- `window_builder(builder, frame) -> ViewportBuilder` moves to
  `frame.rs`: minimum inner size, the default size when there is no
  frame, the saved size clamped to the minimum, and the position when
  `has_position`.
- Linux and Windows (`main.rs::run`): `NativeOptions.viewport` is
  `own_title_bar(...)` wrapped by `window_builder(..., opened.app.window_frame())`.
  `Opened` loses `slot`; `document::open` still builds the app with the
  store and restored state.
- macOS (`shell.rs`): `Shell::insert` takes `opens_at` from
  `app.window_frame()`; `Window.kept`, `Window.frame`, `save_frame` and
  the per-window capture in `show_windows` are removed. `Request::Closed`
  and `shut_down` still call `app.save_now()`, which now saves the frame.

### Removal

- eframe's `persistence` feature is removed from the workspace
  dependency; `persist_window` and `persistence_path` are removed from
  the three `NativeOptions` sites. `Cargo.lock` is regenerated.
- `noido-state` removes `Store::window_file`, `save_frame`,
  `load_frame`, `window_path`, `frame_path`, `window_name` and
  `window_stem`; `Slot.window` and `Entry.window` go; `rekey` renames
  only the entry. `WINDOW_SUFFIX` and `FRAME_SUFFIX` stay, renamed
  `LEGACY_WINDOW_SUFFIX` and `LEGACY_FRAME_SUFFIX`, for the sweep only.
- `prune` becomes: sort entries by write time, delete the ones after
  `keep`, then sweep stale temp files and stale legacy window/frame
  files. The window naming, the lazy kept-entry reads and the orphan
  sweep go. (This is what #229 then extends with annotations.)
- The crate's module docs describe one file per document, with its
  frame, and no window files.

### Deliberate behavior changes

- First launch after the upgrade: default size, once (no migration).
- Linux and Windows: `maximized` is restored as eframe did; fullscreen
  is not. Windows are saved when they settle (2 s) and at exit rather
  than every 30 s.
- macOS: unchanged — a zoomed window saves its enlarged rectangle and
  reopens as a large normal window; `maximized` is neither read nor
  written there.
- A new document takes the last window's size but not its place
  (Linux used to copy both).
- Scale changes between monitors are resolved in points, not pixels.

## Testing

- **`noido-state`:** a framed state round-trips (with position, sized
  only, maximized); an entry without `[frame]` loads `None`; a frame
  without a usable size is dropped on load; an old entry with
  `window = "…"` still loads; `rekey` keeps the frame; `last_frame` is
  the newest usable size and skips entries without frames; `prune` keeps
  the newest entries and sweeps aged legacy window/frame files, keeping
  fresh ones.
- **`frame.rs`:** outer position and inner size; no rects gives
  `content`'s size; minimized and fullscreen give `None`; the builder's
  default, minimum and position.
- **App (headless harness):** with the harness reporting window rects,
  the frame is saved with the state after the debounce; a maximized pass
  keeps the last normal frame; a document restored maximized sends
  `Maximized` on its first pass and keeps the restored geometry; a
  placeless pass does not erase a placed frame. macOS's `LIVE_MAXIMIZED`
  branch is not reachable from the harness; it is checked by building on
  macOS and by hand.
- **macOS shell:** closing a window and quitting save its frame into the
  entry; a never-shown window leaves none; a window opens at the app's
  frame; a new document opens at the last window's size.
- **By hand:** X11 and Wayland (position vs size only), macOS (position
  restored), maximize → quit → relaunch, move and quit immediately,
  upgrade with existing `.window.ron`/`.frame.toml` present.

## Left to the builder

- Whether `last_frame` keeps scanning past frame-less entries (it must,
  to find one) and how expensive that is on the first launch after the
  upgrade; the plan keeps it as a short scan of the newest entries.
- The exact place of the new fields in `DocState`/`NoidoApp` and the
  test names; the plan fixes them.
- macOS's cached `maximized` was verified in egui-winit 0.37
  (`update_viewport_info` gates the native query on `is_init`); the
  shell-side AppKit alternative was considered and rejected for want of
  a viewport-to-window mapping.
