# Notes: show all cards, in the margin or on the page — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `Shift+N` toggles a remembered *Show notes* mode that shows every note's card, in the wallpaper beside its page when there is room and on the page otherwise, with no two cards overlapping.

**Architecture:** A pure layout function in `noido-core` (`note_layout`) takes pages, margins, icons, card sizes and fixed cards in screen coordinates and returns a rectangle per card; it is translation-invariant, so scrolling never re-stacks. The setting lives in `noido-settings`; the action, key and menu entry in core. The window gathers the input each frame from the icons it already records, draws cards where the layout says, and keeps step 1's peek, move, resize, edit, delete and undo.

**Tech Stack:** Rust 2024, egui/eframe 0.37, nextest, `just`.

**Spec:** `docs/superpowers/specs/2026-12-09-notes-show-all-design.md` (revises step 3 of `docs/superpowers/specs/2026-12-07-notes-design.md`).

## Global Constraints

- Margin threshold: the wallpaper beside a page, inside the view, at least about 160 points wide (`MARGIN_MIN = 160.0`, tuned by hand) after the gaps.
- Single page and the right page of a spread: right margin. Left page of a spread: left margin.
- Default card size 280 × 200 points (`notes::CARD_SIZE`); a card's minimum 160 × 80 (`notes::CARD_MIN`).
- On-page candidates in this order: below the icon, above, right, left; then the fallback below the lowest card it would overlap.
- On-page cards stay within the document's width (the widest spread), not the view.
- The setting defaults to **on**; a settings file without it reads as on.
- `Shift+N` and the checked entry *Show notes* in `view_entries()`.
- Commits: `prefix: what changed`, title ≤ 72 chars; jj (`jj commit -m`); never move `main`.
- TDD: each test watched failing first. Tests never assert speed by wall clock.

## Review Focus

1. Undo or redo while the mode is on (step 1's `cards.reset()`): every card is still shown afterwards, the hidden set is emptied, nothing points at a removed index. Test in Task 4.
2. A newer settings file (version from a later noido): `Shift+N` toggles for this session but never saves over it. Test in Task 4.
3. The window narrowed or zoomed in until the margin is gone: cards move onto the page and still don't overlap. Test in Task 4.
4. × or `Esc` on a laid-out card in the mode hides that card (adds it to the hidden set); it does not leave a card that can't be closed. Test in Task 4.
5. A note deleted from its card while the mode is on: the cards after it stay shown and the hidden set's indices shift with it. Test in Task 5.

---

### Task 1: The Show notes setting

**Files:**
- Modify: `crates/noido-settings/src/lib.rs` (`Settings`, `File`, `read`, tests)

**Interfaces:**
- Produces: `Settings::show_notes: bool`; `Settings::default().show_notes == true` (replace `#[derive(Default)]` with a hand-written `impl Default`).

- [ ] **Step 1: Write the failing tests** in the crate's test module:

```rust
#[test]
fn show_notes_round_trips() {
    let dir = TempDir::new().unwrap();
    let settings = Settings { show_notes: false, ..Settings::default() };
    file(&dir).save(&settings).unwrap();
    assert_eq!(file(&dir).load().unwrap(), settings);
}

#[test]
fn a_file_without_show_notes_shows_them() {
    let dir = TempDir::new().unwrap();
    write(&dir, "version = 1\npaper = \"sepia\"\n");
    assert!(file(&dir).load().unwrap().show_notes);
    assert!(Settings::default().show_notes);
}

#[test]
fn a_wrong_typed_show_notes_is_on_and_noted() {
    // `show_notes = "x"`: loads as true, and the key is in the mended list
    // (as `a_wrong_typed_paper_is_white` does for paper).
}
```

- [ ] **Step 2: Run** `cargo nextest run -p noido-settings show_notes` — Expected: FAIL (no field `show_notes`).
- [ ] **Step 3: Implement**: field `show_notes: bool` on `Settings` and `File` (TOML key `show_notes`, a boolean), read with the existing `boolean(&table, mended, "show_notes", true)`.
- [ ] **Step 4: Run** `cargo nextest run -p noido-settings` — Expected: PASS.
- [ ] **Step 5: Commit** `jj commit -m "settings: remember whether notes are shown"`

---

### Task 2: The Show notes action, key and menu entry

**Files:**
- Modify: `crates/noido-core/src/keymap.rs` (`Action`, the table, tests), `crates/noido-core/src/menu.rs` (`Check`, `view_entries`, tests)
- Modify: `crates/frontends/gui-egui/src/titlebar.rs`, `crates/frontends/gui-egui/src/rotation_menu.rs` (the new `Check` arm), `crates/frontends/gui-egui/src/app.rs` (pass the state)

**Interfaces:**
- Consumes: `Settings::show_notes` (Task 1).
- Produces: `Action::ToggleNotes`; `Check::Notes`; title-bar state field `notes: bool` and `rotation_menu::State::notes: bool`, both filled from `self.settings.show_notes`. The action itself does nothing yet in the window (Task 4).

- [ ] **Step 1: Write the failing tests** in core:

```rust
#[test]
fn shift_n_toggles_notes() {
    let keymap = Keymap::native();
    assert_eq!(keymap.action(shifted(Key::N, false), false), Some(Action::ToggleNotes));
    assert_eq!(keymap.action(press(Key::N, false), false), Some(Action::AddNote));
}

#[test]
fn view_entries_offer_show_notes_checked() {
    let entry = view_entries().into_iter().find(|e| e.action == Action::ToggleNotes).unwrap();
    assert_eq!(entry.label, "Show notes");
    assert_eq!(entry.check, Some(Check::Notes));
}
```

Also extend whatever test lists every `Shift+<letter>` that must be unbound (around `keymap.rs:757`) so `N` is no longer in it.

- [ ] **Step 2: Run** `cargo nextest run -p noido-core shift_n view_entries_offer` — Expected: FAIL.
- [ ] **Step 3: Implement**: `(shift(plain(Key::N)), Action::ToggleNotes)`; the entry after *Scale to fit*; the `Check::Notes` arms in the title bar and page menu reading the new state fields. `ToggleNotes` is a frontend action: `ViewState::apply` ignores it, like `ToggleSelectTool`.
- [ ] **Step 4: Run** `just test` — Expected: all pass.
- [ ] **Step 5: Commit** `jj commit -m "core: a Show notes toggle on Shift+N, in the view menu"`

---

### Task 3: The card layout

**Files:**
- Create: `crates/noido-core/src/note_layout.rs` (export from `lib.rs`)

**Interfaces:**
- Produces:

```rust
/// A rectangle in screen points; y grows downward.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area { pub x: f32, pub y: f32, pub width: f32, pub height: f32 }
// with: right(), bottom(), overlaps(&Area) -> bool (strict: touching is not overlap)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side { Left, Right }

pub struct LaidPage { pub page: usize, pub rect: Area, pub side: Side }

pub struct LaidCard {
    pub key: usize,          // the note's index, or the window's NEW
    pub page: usize,
    pub icon: Area,
    pub width: f32,          // the card's own width (stored or default)
    pub fixed: Option<Area>, // moved by hand, being written, or new: kept as is
}

pub const MARGIN_MIN: f32 = 160.0;
pub const GAP: f32 = 8.0;

/// Every card's place. `view_x` is the view's horizontal extent (for the
/// margins); `doc_x` the document's (for cards on a page). `height` gives
/// a card's height at a width: the window measures text, core doesn't.
pub fn lay_out(
    pages: &[LaidPage],
    cards: &[LaidCard],
    view_x: (f32, f32),
    doc_x: (f32, f32),
    height: impl Fn(usize, f32) -> f32,
) -> Vec<(usize, Area)>
```

The algorithm (the spec's rules, in the order core applies them):
1. Fixed cards are output as given and are obstacles for the rest; they may overlap each other.
2. Margin per page: the room on its `side` between the page edge and `view_x`, less `GAP` on each side. If it is at least `MARGIN_MIN`, the page's cards go there, at width `min(card.width, room)`.
3. Margin stacking: per column (side), pages in order, a page's cards by icon (y, then x). Each card's y is the larger of its icon's y and the previous card's bottom plus `GAP`, then below any obstacle it overlaps. If the page's stack ends below the page's bottom, slide the page's whole stack up by the overflow, but not above the page's top and not into an obstacle (if it would, don't slide). A stack still past the bottom carries over: the next page's stack in that column starts below it.
4. Pages without margin room: cards by page, then icon (y, x). Candidates: below `(icon.x, icon.bottom + GAP)`, above `(icon.x, icon.y − GAP − h)`, right `(icon.right + GAP, icon.y)`, left `(icon.x − GAP − w, icon.y)`, each with x clamped into `doc_x`. The first that overlaps nothing placed wins; else start below and move under the lowest overlapping card plus `GAP` until free.

- [ ] **Step 1: Write the failing tests** (in `note_layout.rs`), with a helper building a page at (100, 0, 600 × 800) and cards with heights from a closure:

```rust
#[test] fn margin_cards_sit_at_their_icons_heights()      // two far-apart icons: y == icon.y each; x == page.right + GAP
#[test] fn margin_cards_stack_when_they_would_overlap()  // icons 10 apart: second.y == first.bottom + GAP
#[test] fn a_stack_past_the_page_bottom_slides_up()       // icons near the bottom: last.bottom <= page.bottom, first.y >= page.y
#[test] fn a_stack_taller_than_its_page_pushes_the_next_pages_stack() // continuous pages; next page's first.y >= previous last.bottom + GAP
#[test] fn the_left_page_of_a_spread_uses_the_left_margin()          // Side::Left: card.right() == page.x - GAP
#[test] fn below_the_threshold_cards_go_on_the_page()     // room 150: card is below its icon on the page
#[test] fn a_margin_card_is_narrowed_to_the_room()        // room 200 (after gaps): width == 200, height from the closure at 200
#[test] fn page_cards_try_below_above_right_left()         // obstacles placed so each candidate in turn is the first free one
#[test] fn a_page_card_with_no_free_candidate_goes_below() // all four blocked: y == lowest overlapping bottom + GAP, no overlap
#[test] fn fixed_cards_are_kept_and_avoided()               // a fixed card's output == its fixed area; others don't overlap it
#[test] fn page_cards_stay_within_the_document_width()     // icon at doc_x.1 - 10: card.right() <= doc_x.1
#[test] fn crowded_notes_never_overlap()                    // 40 cards, pseudo-random icons (fixed seed, no new crate: an LCG), margin on and off: no non-fixed pair overlaps, nor a non-fixed with a fixed
#[test] fn a_translated_input_gives_a_translated_layout()   // shift every y by 300: every output y shifted by 300, x unchanged
```

- [ ] **Step 2: Run** `cargo nextest run -p noido-core note_layout` — Expected: FAIL (module missing).
- [ ] **Step 3: Implement** `lay_out` as above.
- [ ] **Step 4: Run** `cargo nextest run -p noido-core` — Expected: PASS.
- [ ] **Step 5: Commit** `jj commit -m "core: lay out notes' cards in the margin or on the page, apart"`

---

### Task 4: Show every card in the window

**Files:**
- Modify: `crates/frontends/gui-egui/src/notes.rs` (`Cards`: `hidden`, `shown_all`), `crates/frontends/gui-egui/src/app.rs` (action, `note_cards`, `note_card`, tests)

**Interfaces:**
- Consumes: `Settings::show_notes`, `Action::ToggleNotes`, `note_layout::{lay_out, LaidPage, LaidCard, Area, Side}`.
- Produces:
  - `Cards::hidden: Vec<usize>` (shifted by `Cards::removed`, emptied by `reset()` and on turning the mode on).
  - `NoidoApp::toggle_notes(&mut self)`: commits the draft; on → empties `hidden`; off → empties `open`, `peek`, `hidden`. Saves the setting: load the file first (keep another window's changes), set `show_notes`, save, send `Request::SettingsSaved`; a `LoadError::Version` file is not saved over (the value still changes for this session).
  - `NoidoApp::card_places(&self, ctx, view) -> Vec<(usize, Rect)>`: builds the layout input from `note_icons` (page per icon recorded alongside: change `note_icons` to `Vec<(usize, usize, Rect)>` = (index, page, icon) and update `note_at` and `icon_of`), each visible page's rect and its side (left page of a dual spread → `Left`), `view_x` from `view`, `doc_x` from the content's left and `layout.widest_spread() * scale`; heights from `notes::card_height(ctx, text, width)`, a new function measuring the text the way the card lays it out (stored size wins).
  - `note_card(ctx, index, view, place: Option<Rect>)`: with `Some(place)` the card is drawn there (no `card_rect`), shown while `place` intersects the view, movable and with a line to its icon.
  - In the mode: a click on an icon toggles it in `hidden`; × and `Esc` on a laid-out card add it to `hidden`; a hidden card's icon peeks as in step 1 (drawn at `card_rect`, over the others).

- [ ] **Step 1: Write the failing tests** (app.rs tests; `h.app.settings.show_notes` set in setup; `h.size` for room):

```rust
#[test] fn shift_n_shows_every_card_and_hides_them_all()
    // two spots, mode off: Shift+N → both in controls; one also opened by hand; Shift+N → no controls, open is empty
#[test] fn with_room_cards_sit_beside_the_page()
    // h.size = 1600 × 1000, FitPage: every card's rect is right of the page rect, none intersects it
#[test] fn without_room_cards_sit_on_the_page_apart()
    // h.size = 700 × 1000, FitWidth, three spots on one line: cards intersect the page, no two overlap
#[test] fn clicking_an_icon_hides_and_shows_its_card()
#[test] fn the_close_button_hides_a_laid_out_card()
#[test] fn scrolling_moves_cards_with_the_page()
    // record each card's min relative to its icon; scroll down 100; the same offsets
#[test] fn undo_while_shown_keeps_every_card_shown()          // Review Focus 1
#[test] fn a_newer_settings_file_is_not_saved_over_by_shift_n() // Review Focus 2 (as a_newer_settings_file_says_so_and_is_not_saved_over)
#[test] fn narrowing_the_window_moves_cards_onto_the_page()   // Review Focus 3
#[test] fn the_toggle_is_saved_and_shared()                    // settings file has show_notes = false after Shift+N; SettingsSaved sent
```

- [ ] **Step 2: Run** `cargo nextest run -p gui-egui shift_n_shows with_room without_room clicking_an_icon_hides the_close_button_hides scrolling_moves_cards undo_while_shown newer_settings_file_is_not_saved_over_by narrowing_the_window the_toggle_is_saved` — Expected: FAIL.
- [ ] **Step 3: Implement** the interfaces above. Step 1's behaviour with the mode off is unchanged; its tests set `show_notes = false` in a shared setup helper where they open cards by hand (rule each such change in the ledger).
- [ ] **Step 4: Run** `just check` — Expected: all pass, lint clean.
- [ ] **Step 5: Commit** `jj commit -m "egui: show every note's card with Shift+N, beside the page or on it"`

---

### Task 5: Cards that stay put

**Files:**
- Modify: `crates/frontends/gui-egui/src/notes.rs` (`Cards::pinned`), `crates/frontends/gui-egui/src/app.rs`

**Interfaces:**
- Consumes: Task 4's `card_places` and `LaidCard::fixed`.
- Produces:
  - Moved cards: a note with a stored offset gives `fixed = Some(icon.min + offset, at its size)`, unclamped in the mode. Dragging a laid-out card's header stores its offset (one undo step), as step 1 does.
  - `Cards::pinned: Option<(usize, Vec2)>`: set when a card's text gains focus, to the card's last drawn min less its icon's min; cleared when the draft is committed or dropped; shifted by `removed`. A pinned card is `fixed` at icon.min + that offset, at its current size. `NEW` is pinned at its icon (step 1's place below it).

- [ ] **Step 1: Write the failing tests:**

```rust
#[test] fn a_moved_card_stays_where_it_was_put_and_undo_puts_it_back()
#[test] fn a_card_being_written_does_not_move_when_a_note_is_added()
    // write in A's card; add a spot B whose card would take A's place: A's rect unchanged while focused, no overlap
#[test] fn a_card_rejoins_the_layout_when_writing_ends_without_an_offset()
    // after clicking away: card_of(A).offset == None, no undo step beyond the text edit
#[test] fn a_note_deleted_from_its_card_keeps_the_others_shown()  // Review Focus 5: hidden set shifts too
```

- [ ] **Step 2: Run** `cargo nextest run -p gui-egui a_moved_card_stays a_card_being_written a_card_rejoins a_note_deleted_from_its_card_keeps` — Expected: FAIL.
- [ ] **Step 3: Implement** the interfaces above.
- [ ] **Step 4: Run** `just check` — Expected: all pass, lint clean.
- [ ] **Step 5: Commit** `jj commit -m "egui: keep moved cards and the card being written where they are"`

---

After Task 5: `just build`, final whole-branch review on the most capable model, fixes test-first as fixups, minors to the user.
