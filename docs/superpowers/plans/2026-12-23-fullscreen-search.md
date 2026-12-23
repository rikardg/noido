# Fullscreen Search Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fullscreen has no title bar on any platform, and its search field is at the top of the sidebar.

**Architecture:** The search field leaves `titlebar::show` for a module of its own, drawn by the bar in a window and by the sidebar in fullscreen. `App` acts on what it reports in one place. `App` also watches the window's fullscreen state, which AppKit changes without asking noido.

**Tech Stack:** Rust 2024, egui/eframe 0.37; tests in the headless `Harness` in `app.rs`.

**Spec:** `docs/superpowers/specs/2026-12-23-fullscreen-search-design.md`

## Global Constraints

- In a window, nothing changes.
- TDD; `just check` is clean before each commit; commits by `jj commit`, titles within 72 characters.
- Tests never assert speed, and never send input to the desktop.
- All paths below are in `crates/frontends/gui-egui/src/` unless given in full.

## Review Focus

1. Text typed in the sidebar's field is drawn after the frame's search update: it must still be searched with no further input (Task 2, `typing_in_fullscreen_asks_for_another_frame`).
2. The counter appearing or growing must not take the cursor from the field (Task 2, `typing_in_fullscreen_finds_matches`).
3. F9 while typing leaves no hidden field holding Esc (Task 2, `f9_while_typing_in_fullscreen_keeps_the_search`).
4. The green button pressed while the field or the menu is in use: the next Esc still leaves fullscreen (Task 3).
5. A sidebar at its minimum width with a long counter, "5000+ matches" or "No text": the row stays inside it (Task 2, `the_fullscreen_search_row_fits_the_narrowest_sidebar`).

---

### Task 1: The search field on its own

**Files:** Create `search_field.rs`; modify `titlebar.rs`, `app.rs`, `main.rs` (`mod`).

**Produces:**

```rust
// search_field.rs
pub const HEIGHT: f32 = 24.0;          // was titlebar::SEARCH_HEIGHT
#[derive(Clone, Copy, Debug)]
pub struct Output { pub step: Option<bool>, pub cancelled: bool, pub left: bool, pub changed: bool, pub rect: Rect }
impl Default for Output // rect: Rect::NOTHING
pub fn show(ui: &mut egui::Ui, search: &mut String, width: f32, focus: bool) -> Output
// app.rs
fn search_field_used(&mut self, ctx: &egui::Context, output: search_field::Output)
```

`titlebar::Output` holds `search: search_field::Output` in place of `step`, `cancelled`, `left` and `focused`. The minimum width stays the bar's.

- [ ] Move the code; behaviour is unchanged, so the existing tests are the proof. Run `just check`: clean.
- [ ] Commit: `egui: the search field is drawn by a function of its own`

### Task 2: No bar in fullscreen; the field in the sidebar

**Files:** `sidebar.rs`, `app.rs`, `titlebar.rs`, `crates/noido-macos/src/title_bar.rs` (comment), `docs/investigations/2026-11-13-macos-fullscreen-title-bar.md` (status line: superseded, with the spec's path).

**Consumes:** Task 1's `search_field::show` and `App::search_field_used`.

**Produces:**

```rust
// sidebar.rs
pub struct SearchRow<'a> { pub text: &'a mut String, pub focus: bool, pub counter: String, pub means: Option<&'static str> }
// Input gains:  pub search: Option<SearchRow<'a>>   (Some in fullscreen)
// Output gains: pub search: Option<search_field::Output>
```

- [ ] **Failing tests** in `app.rs`:
  - Remove the `cfg` from `fullscreen_hides_the_title_bar`, `leaving_fullscreen_brings_the_title_bar_back` and `esc_in_the_search_field_stays_in_fullscreen`. Those that enter with F11 (`fullscreen_fit_page_fills_the_height`, `fullscreen_fit_width_fills_the_width`, `fullscreen_custom_zoom_keeps_no_margin`) set `h.fullscreen = true` instead, and lose it too.
  - `another_fit_scale_on_a_short_version_keeps_the_place`: drop its macOS exception.
  - Delete `macos_fullscreen_title_bar_keeps_its_sides` and `esc_closing_the_menu_stays_in_fullscreen`: no bar, no menu.
  - `esc_lets_go_of_a_focused_button_before_it_leaves_fullscreen`: Tab twice, since the field is now first.
  - `mod_f_leaves_fullscreen_and_focuses_the_search_field` becomes `mod_f_in_fullscreen_opens_the_sidebar_and_focuses_its_field`: `h.fullscreen`, `h.app.sidebar.open`, `h.ctx.text_edit_focused()`; the field's rect lies inside the sidebar's width.
  - `mod_f_in_fullscreen_selects_the_text`: with "cat" searched, Mod+F and typing "dog" leaves `h.app.search == "dog"`.
  - `esc_keeps_a_sidebar_the_reader_opened_in_fullscreen`: F9, Mod+F, Esc: sidebar open, still fullscreen; Esc: `fullscreen_left == 1`. And opened by Mod+F, the first of those Escs closes it.
  - `typing_in_fullscreen_finds_matches`: matches found, the counter is drawn, the field keeps focus; Enter and Shift+Enter move the current hit forward and back.
  - `typing_in_fullscreen_asks_for_another_frame`: after one frame with a typed letter, `h.repaint_delay` is zero.
  - `f9_while_typing_in_fullscreen_keeps_the_search`: sidebar closed, `h.app.search` kept, Mod+G moves the current hit, then Esc: `fullscreen_left == 1`.
  - `the_fullscreen_search_row_fits_the_narrowest_sidebar`: width 160, a counter showing: the counter's right edge is within the sidebar, and it does not overlap the field.
  - `the_fullscreen_search_row_is_on_every_tab`: the field is drawn on each of the four tabs.
- [ ] Run them: they fail for the bar or the missing field.
- [ ] **Implement:**
  - `App::show`: `fullscreen` alone decides that the bar goes and the margins are 0.
  - The row is drawn above the tabs' strip. The counter's width is measured first; the field takes the rest, at least 64 pt, and the counter truncates to what is left. The counter is weak text, as in the bar; `means` is its hover text and accessible value.
  - The field has a fixed id salt, so nothing drawn around it moves its focus.
  - After the sidebar is drawn, `App` calls `search_field_used` and asks for a repaint if the field changed, stepped or was cancelled.
  - `App.bar.search` is the field's rect, wherever it was drawn.
  - `Action::FocusSearch` in fullscreen with the sidebar closed: open it, `sidebar_opened_by_search = true`. It no longer sends `Fullscreen(false)`.
  - `titlebar::show`: the macOS inset is always `TRAFFIC_LIGHTS_INSET`.
- [ ] `just check`: clean. Commit: `egui: fullscreen has no title bar; search is in the sidebar there`

### Task 3: Fullscreen entered or left behind noido's back

**Files:** `app.rs`.

**Produces:** `App.was_fullscreen: bool` and `fn fullscreen_changed(&mut self, ctx: &egui::Context)`, called first in `App::show`.

- [ ] **Failing tests**, setting `h.fullscreen` directly, as AppKit would:
  - `the_green_button_while_searching_leaves_esc_free`: Mod+F in a window, `h.fullscreen = true`, one frame, then Esc in the next: `fullscreen_left == 1`.
  - `the_green_button_closes_the_menu`: the same with noido's menu open.
  - `going_in_and_out_of_fullscreen_keeps_the_search`: "cat" searched; in, then out: `search`, the hit count and `sidebar.open` are unchanged, and no field has focus after either change.
- [ ] Run them. One that already passes, since egui drops the focus of what isn't drawn, stays as a guard; say so in the ledger.
- [ ] **Implement:** on a change, surrender the search field's focus (a note's field keeps its own), close noido's popups, and count the sidebar as the reader's (`sidebar_opened_by_search = false`), as leaving the field does.
- [ ] `just check`: clean. Commit: `egui: entering fullscreen lets go of the search field and the menu`

### Finish

- [ ] A review by a fresh subagent on Opus; findings settled as `CLAUDE.md` says.
- [ ] `just build`, and tell the user what to try by hand (the spec's list).
