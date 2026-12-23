# Typeset Presets Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** EPUB and markdown are typeset by named presets that the reader can choose per document, make, change and delete.

**Architecture:** A preset is plain data in `noido-core`. `noido-typeset` turns one into a `Style`, which replaces the constants of `house.rs` and travels with the `Shaper`; an engine is made with one style and never changes it. A new preset means a new engine, laid out on a worker, whose result goes into the window the way a file reload does. All windows of a process read the presets from one `PresetsFeed`, which also follows `presets.toml` on disk.

**Tech Stack:** Rust 2024, parley, egui 0.37, `toml`/`serde`, `notify`; no new third-party crate.

**Spec:** `docs/superpowers/specs/2026-12-23-typeset-presets-design.md`

## Global Constraints

- Pocketbook stays as it is: same pages, glyph places, pixels, and the layout key `b-format 11/14 images lists tables ragged headers signs emoji`.
- A4: 210 × 297 mm; sides 40, top 30, bottom 35 mm; 12 pt on 15 pt lines; Pocketbook's fonts.
- Limits: paper 70–500 mm each way; text 6–36 pt; line spacing 1–3 times the text size; at least 40 mm by 6 lines for text.
- Built-in ids `pocketbook` and `a4`; they can't be changed, renamed or deleted, and aren't in the file.
- First defaults: EPUB `pocketbook`, markdown (and plain text) `a4`.
- PDFs and comics see none of it.
- Work on top of the orchestrator's line in the leased workspace; `jj commit`, never move `main`, never push. Refer to commits by change id.
- Test-first; `just check` clean before each commit; tests use `fixtures/` only and never assert wall-clock speed.
- Commit titles at most 72 characters, prefixed by crate.

## Review Focus

- The smallest page allowed (40 mm by 6 lines) with a wide table, a tall image and a long word: lays out, no panic or endless loop (Task 6).
- The document's file is gone or its share is away when the preset changes: the new layout uses the bytes at hand (Task 9).
- The file changes on disk while a new layout is on its way, or the other way round: the window ends with the new file in the new preset (Task 9).
- `presets.toml` can't be written: the page says so, and the change holds for this run (Task 11).
- A4 has fewer pages than Pocketbook, with a pin, an open pagelet, a turned page or the search on a page past the new end: nothing panics, and going back shows them again (Task 9).

## File Structure

| File | Holds |
|---|---|
| `noido-core/src/typography.rs` (new) | `Typography`, its limits, the two built-in ones |
| `noido-core/src/presets.rs` (new) | `Preset`, `PresetId`, `Presets`, `TextKind`, which preset a document gets |
| `noido-settings/src/presets.rs` (new) | `PresetsFile`: `presets.toml` |
| `noido-state/src/lib.rs` | the document's `preset` key |
| `noido-typeset/src/house.rs` | `Style` in place of the constants |
| `noido-core/src/view.rs` | the place held through several layouts |
| `gui-egui/src/presets.rs` (new) | `PresetsFeed` |
| `gui-egui/src/relayout.rs` (new) | laying out again on a worker |
| `gui-egui/src/typesetting.rs` (new) | the Typesetting page |

---

### Task 1: core — what a preset holds, and its limits

**Files:** Create `crates/noido-core/src/typography.rs`; modify `crates/noido-core/src/lib.rs` (module and re-exports).

**Produces:**

```rust
/// Lengths in mm (f64, so that points survive the way there and back), type in points.
#[derive(Clone, Debug, PartialEq)]
pub struct Typography {
    pub width: f64, pub height: f64,
    pub top: f64, pub bottom: f64, pub left: f64, pub right: f64,
    /// Font families by name; one that isn't bundled is kept as it is.
    pub text: String, pub headings: String,
    pub size: f64, pub leading: f64,
}
pub enum Field { Width, Height, Top, Bottom, Left, Right, Size, Leading } // Copy
pub const TEXT_FONTS: [&str; 3];    // "Libron", "Libertinus Serif", "New Computer Modern"
pub const HEADING_FONTS: [&str; 5]; // "Libertinus Sans", "Alegreya Sans", then TEXT_FONTS
pub const CODE_FONT: &str;          // "Monaspace Neon"
pub const PAPERS: [(&str, f64, f64); 4]; // B-format 129×198, A5 148×210, A4 210×297, Letter 215.9×279.4
pub const POINTS_PER_MM: f64;       // 72.0 / 25.4
impl Typography {
    pub fn pocketbook() -> Self;
    pub fn a4() -> Self;
    pub fn get(&self, field: Field) -> f64;
    pub fn range(&self, field: Field) -> std::ops::RangeInclusive<f64>;
    pub fn set(&mut self, field: Field, value: f64);
    pub fn set_paper(&mut self, width: f64, height: f64);
    pub fn paper_name(&self) -> Option<&'static str>; // within 0.05 mm of a PAPERS entry
    pub fn fitted(self) -> Self;
}
```

`pocketbook()` is defined from today's points (365.67 × 561.26, left and right `(365.67 - 270) / 2` in f32, top 56, bottom what 31 lines of 14 leave), converted to mm.

- [ ] **Step 1: Write the failing tests** in `typography.rs`:
  - `the_built_in_ones_are_within_the_limits`: `t.clone().fitted() == t` for both.
  - `a4_has_the_agreed_values`: the figures in Global Constraints; `paper_name() == Some("A4")`, and `Some("B-format")` for Pocketbook.
  - `a_field_stops_where_the_others_leave_no_room`: on `a4()`, `set(Left, 500.0)` gives `left == 130.0` (210 − 40 − 40); `set(Bottom, 500.0)` leaves exactly 6 lines of 15 pt.
  - `the_line_spacing_goes_along_with_the_size`: `a4()` with `set(Size, 16.0)` gives leading 20; then `set(Leading, 10.0)` gives 16 and `set(Leading, 90.0)` gives 48.
  - `a_smaller_paper_shrinks_the_margins_first`: `a4()` with `set_paper(100.0, 297.0)` gives left = right = 30, and top, bottom, size and leading as before.
  - `and_then_the_text`: size 36, leading 108, `set_paper(148.0, 210.0)`: top = bottom = 0, 6 lines fit, `leading / size` still 3, size below 36.
  - `values_out_of_range_are_mended`: `fitted()` of width 5000, size 0, leading −3, left NaN, height infinite: finite, each within `range` of its field, and `fitted` again changes nothing.
- [ ] **Step 2:** `cargo nextest run -p noido-core typography` — FAIL, nothing defined.
- [ ] **Step 3: Implement.** `set` clamps to `range`; for `Size` it scales `leading` by the same factor, and `range(Size)` allows for that. `fitted` puts non-finite values at A4's, clamps each to its fixed limits, then does what `set_paper` does.
- [ ] **Step 4:** the same command — PASS.
- [ ] **Step 5:** `jj commit -m "core: how a page is typeset, as values with limits"`

### Task 2: core — the presets, and which one a document gets

**Files:** Create `crates/noido-core/src/presets.rs`; modify `lib.rs`.

**Consumes:** `Typography`.

**Produces:**

```rust
pub struct PresetId(pub String);            // Clone, Eq, Hash
impl PresetId { pub fn pocketbook() -> Self; pub fn a4() -> Self; pub fn is_built_in(&self) -> bool; }
pub struct Preset { pub id: PresetId, pub name: String, pub typography: Typography }
pub enum TextKind { Epub, Markdown }        // Copy
pub struct Presets { /* own presets, the two defaults */ } // Clone, PartialEq, Default
impl Presets {
    pub fn all(&self) -> impl Iterator<Item = &Preset>; // built-in first, then in the order made
    pub fn get(&self, id: &PresetId) -> Option<&Preset>;
    pub fn default_for(&self, kind: TextKind) -> &PresetId; // always one that exists
    pub fn set_default(&mut self, kind: TextKind, id: PresetId);
    pub fn add(&mut self, id: PresetId, name: &str, typography: Typography) -> PresetId; // name made unique
    pub fn rename(&mut self, id: &PresetId, name: &str);
    pub fn change(&mut self, id: &PresetId, typography: Typography);
    pub fn delete(&mut self, id: &PresetId);
    /// The preset to typeset with, for a document whose state names `chosen`.
    pub fn resolve(&self, kind: TextKind, chosen: Option<&PresetId>) -> &Preset;
}
/// What a document's state is to name: `saved` as its state has it, `seen` whether it has one.
pub fn preset_of(saved: Option<PresetId>, seen: bool, kind: TextKind, presets: &Presets) -> PresetId;
```

- [ ] **Step 1: Write the failing tests:**
  - `new_documents_get_the_default_of_their_kind`: `preset_of(None, false, Epub, &Presets::default())` is `pocketbook`, `Markdown` is `a4`.
  - `a_document_from_before_presets_keeps_pocketbook`: `preset_of(None, true, Markdown, ..)` is `pocketbook`.
  - `a_lost_preset_is_still_named_and_resolves_to_the_default`: `preset_of(Some("x"), true, Markdown, ..)` is `x`; `resolve(Markdown, Some(x)).id` is `a4`, and follows `set_default`.
  - `names_are_unique`: adding "A4" twice gives "A4 2" and "A4 3"; renaming one to its own name keeps it; to "" or blanks keeps the old name; surrounding blanks go.
  - `built_in_presets_cannot_be_changed`: `rename`, `change`, `delete` on `a4` leave `Presets` equal.
  - `deleting_a_default_brings_the_built_in_one_back`, for each kind.
- [ ] **Step 2:** `cargo nextest run -p noido-core presets` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** PASS.
- [ ] **Step 5:** `jj commit -m "core: typeset presets, and which one a document gets"`

### Task 3: settings — `presets.toml`

**Files:** Create `crates/noido-settings/src/presets.rs`; modify `crates/noido-settings/src/lib.rs` (module; `config_dir` shared; `LoadError` reused, its version message naming the file).

**Consumes:** `Presets`, `Preset`, `PresetId`, `Typography::fitted`.

**Produces:**

```rust
pub struct PresetsFile { /* path */ } // Clone
pub enum Change {
    Put(Preset),            // added, changed or renamed
    Delete(PresetId),
    Default(TextKind, PresetId),
}
impl PresetsFile {
    pub fn at(dir: &Path) -> Self;
    pub fn open_default() -> Option<Self>;
    pub fn path(&self) -> &Path;
    pub fn load(&self) -> Result<Presets, LoadError>;
    /// Reads the file again, makes `change` in it, writes it, and gives what it then holds.
    pub fn save(&self, change: &Change) -> Result<Presets, SaveError>;
    /// Writes `presets` over whatever is there, when the reader asks.
    pub fn replace(&self, presets: &Presets) -> io::Result<Presets>;
}
pub enum SaveError { Load(LoadError), Write(io::Error) } // Display
pub fn fresh_id() -> PresetId; // 16 hex digits, random (`RandomState`)
```

File form:

```toml
version = 1

[defaults]
epub = "pocketbook"
markdown = "a4"

[[presets]]
id = "3f9ac1d2e4b7a605"
name = "My A4"
width = 210.0
height = 297.0
top = 30.0
bottom = 35.0
left = 40.0
right = 40.0
text = "Libron"
headings = "Libertinus Sans"
size = 12.0
leading = 15.0
```

- [ ] **Step 1: Write the failing tests** (temp dirs, as in `lib.rs`):
  - `missing_file_gives_the_built_in_presets`; `round_trip` through `Put`, `Default`, `Delete`.
  - `a_copy_of_pocketbook_comes_back_to_the_bit`: `Put` with `Typography::pocketbook()`, `load`, equal.
  - `two_writers_keep_each_others_presets`: two `PresetsFile`s on one dir each `Put` one; both are there after.
  - `keys_and_rows_from_a_newer_noido_survive`: a top key, a key in a row, a row without `width`: all still in the file after a `Put` of another preset; the last isn't in `load()`.
  - `values_out_of_range_are_mended_when_read`; `a_wrong_typed_value_costs_only_itself` (it takes A4's value).
  - `a_built_in_id_in_the_file_is_ignored`, and one id twice reads as the first.
  - `a_damaged_or_newer_file_is_not_saved_over`: `not toml [` and `version = 2`: `save` is `Err(SaveError::Load(_))` and the bytes are unchanged; `replace` writes.
- [ ] **Step 2:** `cargo nextest run -p noido-settings` — FAIL.
- [ ] **Step 3: Implement** on `toml::Table`, not on a serde struct, so that unknown parts stay. Written to a temp file and renamed, as `SettingsFile::save`.
- [ ] **Step 4:** PASS.
- [ ] **Step 5:** `jj commit -m "settings: presets.toml keeps the reader's presets"`

### Task 4: state — a document names its preset

**Files:** Modify `crates/noido-state/src/lib.rs` (`DocState`, `Entry`, the list of fields read one by one, building the entry), `unknown.rs` (`LEFT_OUT`); every `DocState { … }` in the workspace.

**Produces:** `DocState { pub preset: Option<PresetId>, .. }`; TOML key `preset`, left out when `None`.

- [ ] **Step 1: Write the failing tests:** `the_preset_round_trips`; `an_entry_without_a_preset_reads_as_none`; `no_preset_writes_no_key` (a PDF); `a_preset_that_is_no_text_is_kept_until_another_is_chosen` (`preset = 3`: loads as `None`, is written back by a save with `None`, replaced by one with `Some`).
- [ ] **Step 2:** `cargo nextest run -p noido-state preset` — FAIL.
- [ ] **Step 3: Implement**, as `sidebar_tab` is.
- [ ] **Step 4:** `cargo nextest run -p noido-state` — PASS.
- [ ] **Step 5:** `jj commit -m "state: a document remembers its typeset preset"`

### Task 5: typeset — the constants become a style

A refactoring: nothing drawn changes. This is the task that could quietly break Pocketbook, so it is compared as a whole.

**Files:** Modify `house.rs` and everything that uses it: `book.rs`, `lines.rs`, `pages.rs`, `paragraphs.rs`, `tables.rs`, `draw.rs`, `links.rs`, `folio.rs`, `engine.rs`.

**Produces:**

```rust
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Style {
    pub paper: Size, pub measure: f32, pub left: f32, pub top: f32,
    pub leading: f32, pub lines: usize, pub body: f32,
    pub folio: f32, pub folio_bottom: f32, pub heading: [f32; 6],
}
impl Style {
    pub(crate) fn pocketbook() -> Self;
    pub(crate) fn column(&self) -> f32;           // lines * leading; was TURNED_WIDTH too
    pub(crate) fn turn(&self, x: f32, y: f32) -> (f32, f32);
    pub(crate) fn marker_gap(&self) -> f32;
    /// A length meant for 11 pt text, at this text size.
    pub(crate) fn scaled(&self, at_11: f32) -> f32; // at_11 * (body / 11.0): exact at 11
}
impl Shaper { pub(crate) fn with_style(style: Style) -> Self; pub(crate) fn style(&self) -> &Style; }
impl Book { pub(crate) fn style(&self) -> &Style; }
```

- [ ] **Step 1: Record what is drawn now.** In a throwaway test (not committed), write for each `.md` and `.epub` in `fixtures/` every page's size, glyphs, links, and a hash of its pixels at scale 1.5 to a file in the scratchpad.
- [ ] **Step 2: Refactor.** `Shaper::with_style` carries the style through layout; functions without a shaper (`paginate` takes its lengths already, but uses `LEADING`; `turn`, `flow`, `expand`, `ties`, `captions_room`, `headings_before`, links) take `&Style`. `tables.rs`: `SIZES`, `BOOK_FLOOR`, `MEASURED`, `SLACK` and every length in `spacing` go through the style; a table's leading is `style.leading * size / style.body`. `CODE_SCALE` and `INDENT_EM` stay constants. The old constants stay in `house.rs` under `#[cfg(test)]`, and `Shaper::new()` too, as Pocketbook's, so existing tests don't change.
- [ ] **Step 3: No layout code uses a constant any more:** `cargo build -p noido-typeset` passes with those constants test-only.
- [ ] **Step 4:** run the throwaway test again; `cmp` of the two files shows no difference. Remove it. `cargo nextest run -p noido-typeset` — PASS with no test changed.
- [ ] **Step 5:** `jj commit -m "typeset: the house style is a value, not constants"`

### Task 6: typeset — a style from a preset

**Files:** Modify `Cargo.toml` (`noido-core`; feature `alegreya-sans`), `house.rs`, `fonts.rs`, `lines.rs`, `engine.rs`, `lib.rs`, `book.rs`; `THIRD-PARTY.md` (Alegreya Sans, its licence).

**Consumes:** `noido_core::Typography`.

**Produces:**

```rust
impl From<&Typography> for Style      // public type `Style`, opaque outside the crate
impl TypesetEngine {
    pub fn new(folder: Option<PathBuf>, typography: &Typography) -> Self; // replaces in_folder
}                                     // Default stays: no folder, Pocketbook
pub fn typeset_with(source: &str, typography: &Typography) -> Book;
// Style gains `faces: Faces`; Family::stack and Family::first take it:
pub(crate) struct Faces { text: TextFace, headings: HeadingFace } // Copy enums of what is bundled
```

- [ ] **Step 1: Write the failing tests:**
  - `house.rs`, `pocketbook_is_todays_page`: `Style::from(&Typography::pocketbook()) == Style::pocketbook()`, bit for bit, `lines == 31`, `measure == 270.0`.
  - `a4_has_its_lines`: 43 lines, body 12, leading 15, folio `9 × 12 / 11`, headings scaled the same; the folio's height above the trim keeps Pocketbook's share of the bottom margin.
  - `fonts.rs`, `each_font_on_offer_is_the_one_used`: for every name in `TEXT_FONTS` and `HEADING_FONTS`, "a" shaped as body, or as a heading, is in that family, regular, bold and (text) italic; an unknown name gives Libron, or Libertinus Sans.
  - `every_stack_still_covers_the_fallbacks`: Greek, `✓` and `✅` draw with each text font.
  - `book.rs`, `twice_the_size_on_twice_the_paper_breaks_alike`: every length and size of Pocketbook doubled: `fixtures/sample.md` gives the same page count and the same text on every line.
  - `text_stays_within_the_margins`: for A4, the smallest page allowed (40 mm by 6 lines, 6 pt), and 36 pt on A4: every glyph of `sample.md` without code or tables lies within the measure plus what hangs, and within the column.
  - `the_smallest_page_takes_anything` (Review Focus): a 12-column table, a figure 100 × 5000 px, a 400-letter word, `# ` headings in a row, on 40 mm by 6 lines at 36 pt where it fits and at 6 pt: returns, with every source letter on some page.
  - `the_locations_guarantee_holds_in_a4`: the test in `tests/sample.rs`, run for both.
  - `engine.rs`, `the_layout_key_follows_the_values`: Pocketbook gives today's string; changing any one field of `Typography` gives another key; equal values give equal keys.
- [ ] **Step 2:** `cargo nextest run -p noido-typeset` — the new ones FAIL.
- [ ] **Step 3: Implement.** Lengths are computed in f64 and rounded to f32 last; `lines = floor(height / leading + 1e-3)`. The key of anything but Pocketbook is the version words of today's key (`images lists tables ragged headers signs emoji`) after the values written out, so a later change in the typesetter still changes every key.
- [ ] **Step 4:** PASS, `the_notices_carry_the_licence_of_every_bundled_font` too.
- [ ] **Step 5:** `jj commit -m "typeset: paper, margins, fonts and sizes come from a preset"`

### Task 7: core — the place is held through several layouts

**Files:** Modify `crates/noido-core/src/view.rs`; tests in `reflow_tests.rs`.

**Produces:** `View::reflow(sizes, old, new)` keeps its signature. The view remembers the anchor of the first reflow, with the first character it landed on; the next one uses it again if that character is still the first in view, and takes a new anchor otherwise.

- [ ] **Step 1: Write the failing tests** (a map of many small pages against one of few large ones), in paged and continuous mode:
  - `there_and_back_ends_where_it_began`: ten times back and forth; the first character in view is the original, every second time.
  - `moving_between_two_layouts_moves_the_held_place`: reflow, turn a page, reflow back: the first in view is from the page turned to.
  - `a_place_held_without_a_viewport_is_kept`: two reflows before the first `set_viewport_size`.
- [ ] **Step 2:** `cargo nextest run -p noido-core reflow` — FAIL (drifts).
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** PASS.
- [ ] **Step 5:** `jj commit -m "core: layouts in a row don't walk the reader backwards"`

### Task 8: egui — documents open in their preset

**Files:** Create `crates/frontends/gui-egui/src/presets.rs`; modify `document.rs` (`AnyEngine`, `Shared`, `open`), `app.rs` (`doc_state`, fields), `main.rs` (module).

**Consumes:** Tasks 2, 3, 4, 6.

**Produces:**

```rust
/// The presets as every window of the process has them.
pub struct PresetsFeed { /* Mutex: presets, version, load error, file */ }
impl PresetsFeed {
    pub fn load(file: Option<PresetsFile>) -> Arc<Self>;
    pub fn latest(&self) -> (u64, Arc<Presets>);
    pub fn trouble(&self) -> Option<String>;     // why the file isn't used
    /// Makes the change for this run, and in the file; the error is for the page to show.
    pub fn change(&self, change: Change) -> Result<(), String>;
    pub fn replace_file(&self) -> Result<(), String>;
    pub fn wake(&self, waker: Waker);            // called at each new version
}
impl AnyEngine { pub(crate) fn for_document(real: &Path, typography: &Typography) -> Self; }
pub(crate) fn text_kind(bytes: &PdfBytes) -> TextKind; // EPUB, or anything else
// Shared { pub presets: Arc<PresetsFeed>, .. }
// NoidoApp { preset: Option<PresetId>, kind: TextKind, presets: Option<Arc<PresetsFeed>>, .. }
impl NoidoApp { fn is_typeset(&self) -> bool; } // layout_key is Some
```

- [ ] **Step 1: Write the failing tests** in `document.rs`, with a temp state and config dir:
  - `a_new_markdown_file_opens_in_a4_and_an_epub_in_pocketbook`: page sizes 595.28 × 841.89 and 365.67 × 561.26 (within 0.01), and the saved state names them.
  - `a_file_with_a_state_from_before_presets_opens_in_pocketbook`.
  - `a_file_whose_preset_is_gone_opens_in_the_default_and_still_names_it` after a save.
  - `a_pdf_and_a_comic_name_no_preset`.
  - `a_change_reaches_the_feed_when_the_file_cannot_be_written` (Review Focus): `change` is `Err`, `latest` has it, the version went up.
- [ ] **Step 2:** `cargo nextest run -p gui-egui document presets` — FAIL.
- [ ] **Step 3: Implement.** The state is read before the engine is made, as it is now. Existing harness tests that open markdown fixtures get Pocketbook unless they say otherwise.
- [ ] **Step 4:** `cargo nextest run -p gui-egui` — PASS.
- [ ] **Step 5:** `jj commit -m "egui: a document opens in its typeset preset"`

### Task 9: egui — an open document is laid out again

**Files:** Create `crates/frontends/gui-egui/src/relayout.rs`; modify `watch.rs` (`open_new` split; the watcher's engine; `Reload`), `app.rs` (`reload`), `info.rs` (`Source.engine` replaced).

**Consumes:** `View::reflow` (Task 7), `PresetsFeed::latest`, `AnyEngine::for_document`.

**Produces:**

```rust
// watch.rs
pub type CurrentEngine = Arc<Mutex<Arc<dyn PdfEngine>>>; // what the watcher opens new versions with
pub fn open_bytes(engine: &Arc<dyn PdfEngine>, transforms: &Transforms, bytes: PdfBytes,
                  key: DocKey, waker: &Waker) -> Result<Reload, NoReload>;
// Reload gains `engine: Arc<dyn PdfEngine>`
// relayout.rs: one worker thread per window, started at the first request
pub struct Relayout { .. }
impl Relayout {
    pub fn ask(&mut self, engine: Arc<dyn PdfEngine>, bytes: PdfBytes, key: DocKey); // the last one asked wins
    pub fn take(&self) -> Option<Reload>; // only the one asked for last
}
// app.rs
impl NoidoApp {
    pub fn choose_preset(&mut self, id: PresetId);
    fn follow_presets(&mut self);          // each frame: another Typography than the shown one asks
    fn relaid(&mut self, reload: Reload, ctx: &egui::Context);
}
```

What `reload` and `relaid` share goes into one function. `relaid` differs: the place comes from `View::reflow`; no `rekey`, `set_unanchored`, `contents_changed` or `old_steps`; Undo and Redo stay; `clamped` is cleared; an open question, card or info page stays.

Two crossings (Review Focus): a file reload whose `engine` isn't the current one is shown and then laid out again; a layout whose `bytes` aren't the shown read (`is_same_read`) is dropped and asked for again with the shown ones.

- [ ] **Step 1: Write the failing tests** in the harness, on a markdown document of 30 pages or more made in the test:
  - `choosing_a_preset_lays_out_again_and_keeps_the_place`: the old pages are drawn until the result is taken; then page size A4 and the same first words in view; and back.
  - `the_last_of_two_quick_choices_wins`: a gated engine counts layouts; the first result is never shown.
  - `highlights_notes_and_undo_survive_a_new_layout`: the highlight covers the same words, Undo still removes it, the text thread was asked for no search, the state's `anchored_in` is unchanged.
  - `a_changed_preset_reaches_every_window_that_uses_it`: two apps on one feed; one with another preset isn't laid out (counted). A changed name or default lays out nothing.
  - `deleting_the_preset_in_use_goes_to_the_default`.
  - `a_file_that_changes_during_a_new_layout_ends_in_both`, in either order.
  - `a_new_layout_needs_no_file`: the file is deleted first.
  - `fewer_pages_keep_pins_turns_and_the_pagelet_for_later`: on a page past A4's end; then back.
- [ ] **Step 2:** `cargo nextest run -p gui-egui` — the new ones FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** PASS, the existing reload tests unchanged.
- [ ] **Step 5:** `jj commit -m "egui: a new preset lays the open document out again"`

### Task 10: egui — `Typeset as` in the menus

**Files:** Modify `noido-core/src/menu.rs` and `Action` (`EditPresets`, entry "Edit presets…" after "Settings…"), `titlebar.rs`, `rotation_menu.rs`, `app.rs`.

**Produces:** `Action::EditPresets`; one function drawing the submenu for both menus, giving `Choice::Preset(PresetId)` or the action; `rotation_menu::State` gains `presets: Option<…>` (`None` on fixed pages, thumbnails and pin cards).

- [ ] **Step 1: Write the failing tests:** `menu_sections` gets the entry; harness: `the_page_menu_offers_the_presets_of_a_markdown_file` (names in order, the document's checked, accessible names and roles as the angles have), `choosing_one_typesets_the_document`, `a_pdf_has_no_typeset_as` in either menu, `a_lost_preset_checks_none`, `a_long_list_scrolls` (60 presets in a small window; the last can be reached).
- [ ] **Step 2:** FAIL. **Step 3: Implement**, as the "Rotate page" submenu is. **Step 4:** PASS.
- [ ] **Step 5:** `jj commit -m "egui: Typeset as chooses a document's preset"`

### Task 11: egui — the Typesetting page

**Files:** Create `crates/frontends/gui-egui/src/typesetting.rs`; modify `app.rs`, `sidebar.rs`, `titlebar.rs`.

**Consumes:** `Typography::{range, set, set_paper, paper_name}`, `PresetsFeed`, `fresh_id`, `choose_preset`.

**Produces:**

```rust
pub struct Page { selected: PresetId, draft: Option<Preset>, deleting: bool, pub error: Option<String> }
impl Page { pub fn open(selected: PresetId) -> Self; }
pub struct Output { pub changes: Vec<Change>, pub use_for_document: Option<PresetId>, pub replace_file: bool, pub close: bool }
pub fn show(page: &mut Page, ctx: &egui::Context, presets: &Presets, document: Option<&PresetId>, trouble: Option<&str>) -> Output;
```

Laid out as the spec's sketch, in a movable `egui::Window` with the dialog's theme and no backdrop. The page counts in `page_open()`, and the places that a modal's backdrop covered until now check it as well: links, selection, icons and cards, the right-click menus, the title bar's controls and the sidebar are inert, while wheel, trackpad and the document's scroll bar work. Texts: "Copy this preset to change it." on a built-in one; "Delete “{name}”? Documents that use it go back to the default." with Delete and Cancel.

- [ ] **Step 1: Write the failing tests** in the harness:
  - `it_opens_on_the_documents_preset`, and on Pocketbook for a PDF.
  - `a_built_in_preset_cannot_be_changed`: its fields are disabled, Delete too; Copy isn't.
  - `copy_makes_one_and_selects_its_name`; `new_starts_from_a4`; both are in the file.
  - `a_dragged_size_is_saved_when_let_go`: during the drag no write and no layout, one of each after. The same for a typed margin on Tab, and on closing with it half typed.
  - `choosing_a_smaller_paper_shrinks_the_margins_shown`.
  - `delete_asks_first`; Cancel and Escape keep it, and leave the page open.
  - `use_for_this_document_typesets_it`; not offered for a PDF.
  - `the_defaults_are_chosen_here`.
  - `the_document_scrolls_behind_the_page_and_nothing_else_answers`: wheel moves the view; a click on a link, a drag over text, a right-click, W, Ctrl+Z and a click on a thumbnail do nothing.
  - `a_file_that_cannot_be_used_says_why`: damaged: the reason and "Replace it" show, nothing is written until it is pressed.
  - `a_failed_save_is_said_and_the_change_holds` (Review Focus).
  - `every_control_has_a_name`: added to the existing accessible-names test.
- [ ] **Step 2:** FAIL. **Step 3: Implement.** **Step 4:** PASS.
- [ ] **Step 5:** `jj commit -m "egui: a page to make and change typeset presets"`

### Task 12: other processes, and the macOS menu bar

**Files:** Modify `gui-egui/src/presets.rs`, `noido-macos/src/menu.rs`, `gui-egui/src/shell.rs`.

**Produces:** `PresetsFeed` watches the config directory with `notify` (made if missing; no watch is no error) and reads the file again after 300 ms of quiet; `MenuCommand::EditPresets`, "Edit Presets…" after "Settings…", handled as Settings is, and disabled without a document window if Settings is.

- [ ] **Step 1: Write the failing tests:** `a_change_by_another_process_reaches_this_one`: a second `PresetsFile` saves, the feed's version goes up within 30 s and its wakers are called; `its_own_save_is_not_news`: same version after; `a_file_damaged_meanwhile_keeps_the_presets_at_hand` and sets `trouble`; the `noido-macos` menu test gets the item.
- [ ] **Step 2:** FAIL. **Step 3: Implement.** **Step 4:** PASS.
- [ ] **Step 5:** two commits: `egui: presets changed by another noido are taken up`, `macos: Edit Presets in the menu bar`.

### Task 13: ready to try

- [ ] **Step 1:** README: presets, where `presets.toml` is. `CLAUDE.md`: a word on presets under `noido-core` and `noido-settings`.
- [ ] **Step 2:** `just check` — clean.
- [ ] **Step 3:** `just build`; open a long novel and a markdown file from `../testfiles/` with scratch `XDG_STATE_HOME` and `XDG_CONFIG_HOME`; take screenshots of both presets and the page.
- [ ] **Step 4:** `jj commit -m "Repo: typeset presets in the README and CLAUDE.md"`
- [ ] **Step 5:** the final review by a fresh subagent on Opus; findings and minors as `CLAUDE.md` says. The last commit's body has `Fixes #217`.
- [ ] **Step 6:** tell the user what to check by hand: both presets on a big screen, A4 beside a LaTeX PDF, each font, the page's feel; on Linux, two documents open and a preset changed in one. Then tell the orchestrator the change ids.
