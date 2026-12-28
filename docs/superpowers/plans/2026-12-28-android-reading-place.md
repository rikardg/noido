# Android Reading Place Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Step 4 of the Android reading app: a document opens where the reader left it, also after Android closed the app, and the list shows how far the reader has come.

**Architecture:** `Book::place_at` and `find_place` turn a place into text and back, and survive another layout. The shelf keeps that text and the progress in `about.toml`. `Opened` saves them, and Android keeps which document was shown.

**Spec:** `docs/superpowers/specs/2026-12-28-android-reader-design.md`, "The reading place" and "Opening and drawing"

## Global Constraints

- TDD; `just check` works without the Android SDK.
- No device names in anything that goes into the repo.
- No file is read or written on the main thread.
- The change in `noido-typeset` is a commit of its own below the Android ones, as the desktop app uses that crate too.

## Review Focus

1. The place is saved when the reader leaves the document, opens another, or leaves the app within a second of scrolling.
2. A later save is never overwritten by an earlier one.
3. A place that can't be read, or is no longer in the document, opens the document at the start or as near as there is, and never fails.
4. Saving the place doesn't disturb what a later noido wrote in the file, or bring back a document that was removed.
5. After Android closed the app, the same document is shown at the same place. After the reader closed it, the list is.

---

### Task 1: Let go of the pictures of a book

**Files:** `crates/noido-typeset/src/{images,engine}.rs`; `crates/frontends/android/src/{book,engine}.rs`.

`TypesetEngine::release_pictures()` empties the cache of decoded pictures, up to 64 MB, and keeps the layout. A `Book` calls it on its own threads in `release_memory`, so that it neither blocks the caller nor leaves a picture that was being drawn.

### Task 2: Keep the place

**Files:** `shelf.rs`, `bridge.rs`, `Native.kt`, `Shelf.kt`, `Document.kt`.

```rust
/// Remembers where the reader is, and how far that is, from 0 to 1.
pub fn set_place(&self, id: &str, place: &str, progress: f32) -> Result<(), String>;
pub fn place(&self, id: &str) -> Option<String>;
// Entry gets `progress: Option<f32>`
```

`Document` gets `save(Place): String` and `find(String): Place?`.

### Task 3: Save and restore

**Files:** `PageColumn.kt` (`progress`), `PagesView.kt`, `Opened.kt`, `Library.kt`, `MainActivity.kt`.

- Saved a second after the last move, and at once when the reader leaves the document, when another is opened, and in `onStop`. Written on one thread, in order; a place that is saved already isn't written again.
- The place is found while the document is opened, also for one that was added again.
- `SavedStateHandle` has the id of the shown document. When Android makes the app anew, that document is opened.

### Task 4: Progress in the list

**Files:** `ListScreen.kt`, `strings.xml`.

"17 MB · 42 %" under the title. Nothing for a document that wasn't moved in yet. The end of the document on the screen is 100 %.

### Task 5: On a phone

Leave and return, close the app, have Android close it in the background, turn the device. Measure the memory in the background, and what it is made of. Then the final review.
