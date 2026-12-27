# Android Crate Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Step 1 of the Android reading app: a Rust crate that opens a document, draws its pages, and gives its outline, links and reading places, tested on the desktop.

**Architecture:** A `Book` owns two drawing threads, each with a document of its own, as an engine document can't leave its thread. Callers wait for the answer, on any thread. So the JNI layer needs no rules about threads.

**Tech Stack:** Rust 2024, the shared crates; no GUI and no JNI yet.

**Spec:** `docs/superpowers/specs/2026-12-28-android-reader-design.md`

## Global Constraints

- The JNI layer comes in step 2 with its Kotlin half, so that both sides are tested together.
- No changes to shared crates. Choosing an engine by the first bytes is copied from `gui-egui/src/document.rs` until `noido-session` does it for both.
- TDD; `just check` is clean before each commit; `cargo ndk` checks the crate for `arm64-v8a`.
- Tests use only `fixtures/`, and never assert speed.

## Review Focus

1. A panic in an engine reaches the caller as an error, and the next page is still drawn.
2. Closing a `Book` while pages are waited for leaves no caller hanging.
3. A place saved on a page without text comes back to the same page in the same layout, and near it in another.
4. The mapping is of a file that nobody changes in place: say so where the `unsafe` is.

---

### Task 1: The page of a screen

**Files:** Create `crates/frontends/android/Cargo.toml`, `src/lib.rs`, `src/paper.rs`; modify `Cargo.toml` (member).

```rust
/// A screen held upright, in mm; the insets are what the camera cutout takes.
pub struct Screen { pub width: f64, pub height: f64, pub inset_top: f64, pub inset_bottom: f64 }
pub fn typography_for(screen: &Screen) -> Typography
```

- [ ] Tests: a phone 65 mm wide gets a 70 mm page of the same shape; the cutout is added to the top margin, enlarged as the page is; a screen over 110 mm wide gets the paperback; nonsense (0, NaN) gives a page that can be laid out.
- [ ] Commit: `android: lay out text for the screen of the device`

### Task 2: Opening and drawing

**Files:** Create `src/engine.rs`, `src/book.rs`.

```rust
pub struct Book;
impl Book {
    /// `path` is the copy that belongs to the app.
    pub fn open(path: &Path, typography: &Typography) -> Result<Book, String>;
    pub fn page_sizes(&self) -> &[Size];
    pub fn title(&self) -> Option<String>;
    pub fn draw_page(&self, page: usize, width: u32, height: u32) -> Result<Rgba8Image, String>;
    pub fn draw_part(&self, page: usize, scale: f32, part: PixelRect) -> Result<Rgba8Image, String>;
    /// Lets go of what can quickly be made again, for the background.
    pub fn release_memory(&self);
    /// Whoever waits gets an error.
    pub fn close(&self);
}
```

- [ ] Tests: each format in `fixtures/` opens and draws; damaged, empty, missing and zero-page files give a message; a page out of range is an error; an engine that panics gives an error and then draws the next page; two callers draw at once; `release_memory` drops both documents and the next page is drawn; dropping the book ends the threads.
- [ ] Commit: `android: open documents and draw their pages`

### Task 3: Outline and links

**Files:** Create `src/targets.rs`; modify `src/book.rs`.

```rust
pub enum Goes { To { page: usize, y: f32 }, Web(String) }
pub struct Heading { pub depth: usize, pub title: String, pub open: bool, pub goes: Option<Goes> }
pub struct PageLink { pub areas: Vec<Rect>, pub goes: Goes }
impl Book { pub fn outline(&self) -> Result<Vec<Heading>, String>; pub fn links(&self, page: usize) -> Result<Vec<PageLink>, String>; }
```

- [ ] Tests: the nested outline is a list with depths; next and previous page buttons go to a page, and nowhere at the ends; a page past the end is the last page; only web and mail addresses are links.
- [ ] Commit: `android: give the outline and links of a document`

### Task 4: Reading places

**Files:** Create `src/place.rs`; modify `src/book.rs`.

```rust
impl Book {
    /// Where the reader is, with `y` of `page` at the top of the screen, as text to save.
    pub fn place_at(&self, page: usize, y: f32) -> String;
    /// The page and the height on it of a saved place; `None` if it can't be read.
    pub fn find_place(&self, saved: &str) -> Option<(usize, f32)>;
}
```

- [ ] Tests: the same layout gives the same page and height, also without text there; another text size finds the same first words; a PDF with fewer pages gives its last page; text that isn't a place gives none.
- [ ] Commit: `android: remember the reading place`

### Task 5: Check and review

- [ ] `just check`; `cargo ndk -t arm64-v8a -P 28 check -p noido-android`.
- [ ] Add the crate to "Crates" in `CLAUDE.md`, in the commit of Task 1.
- [ ] Review by a fresh subagent, then fix what it finds.
