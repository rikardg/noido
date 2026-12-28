# Android Document List Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Step 3 of the Android reading app: documents stay in the app, and it opens on a list of them.

**Architecture:** A `Shelf` in Rust owns the folder with the documents and their TOML files. Kotlin copies a picked file into it, draws the cover, and shows the list with Compose. `Opened` opens a document from the shelf instead of a file that was just picked.

**Tech Stack:** as step 2, plus `noido-state` (the hash), `serde` and `toml` in `noido-android`.

**Spec:** `docs/superpowers/specs/2026-12-28-android-reader-design.md`, "The list of documents" and "Copies"

## Global Constraints

- TDD; `just check` works without the Android SDK.
- No device names in anything that goes into the repo.
- Nothing slow on the main thread: copying, hashing, opening and reading the list all run in the background.

## In this step, and not

- In: adding one or more files, the list, opening, removing.
- Step 4: how far the reader has come, as places aren't saved before that.
- Step 7: the group for documents from other apps, and new versions. The file format has room for both from the start.

## Review Focus

1. A copy that was cut short, or a file that can't be opened, never shows up in the list and leaves nothing behind.
2. The same contents added twice, also at the same time, give one document.
3. A damaged or unknown TOML file hides no other document, and is neither overwritten nor removed.
4. Removing touches only the folder of that document, whatever its id says.
5. Removing the open document closes it first.

---

### Task 1: The shelf

**Files:** `crates/frontends/android/src/shelf.rs`; `Cargo.toml`.

A document is a folder in `files/documents/`, named by a number that is never used again:

- `document`: the copy. Its path never changes, so the folder can't be named by the hash: a new version has another one.
- `about.toml`: title, file name, size, hash, link to the original, whether another app opened it, when it was added and last read. Unknown keys are kept when it is written.
- `cover.webp`: the first page, drawn small. May be missing.

```rust
pub struct Shelf { /* the folder, and a lock for adding */ }
pub struct Origin { pub name: Option<String>, pub link: Option<String>, pub from_other_app: bool }
pub struct Entry { pub id: String, pub title: String, pub bytes: u64, pub last_read: u64 }

impl Shelf {
    /// Removes what was left of copies that were cut short.
    pub fn at(dir: &Path) -> Result<Self, String>;
    /// A new folder beside the others for a copy, which isn't listed.
    pub fn begin(&self) -> Result<PathBuf, String>;
    /// Moves a complete copy into place. Gives the id of the document that
    /// has the same contents, if there is one, and drops the copy.
    pub fn finish(&self, copy: &Path, title: Option<String>, origin: Origin, now: u64) -> Result<String, String>;
    /// The last read first.
    pub fn entries(&self) -> Vec<Entry>;
    pub fn read_now(&self, id: &str, now: u64) -> Result<(), String>;
    pub fn remove(&self, id: &str) -> Result<(), String>;
}
```

A folder is moved into place as a whole, with its TOML and cover in it. Removing renames it out of the list first, then deletes it.

Tests: each point of the review focus; the order of the list; a title that is empty falls back to the file name.

### Task 2: The shelf for Kotlin

**Files:** `bridge.rs`, `Native.kt`, `Shelf.kt`, `ShelfTest.kt`.

`Native` gets a call for each function above, and one for `Book::title`. An id from Kotlin is checked to be a number before it becomes a path.

### Task 3: Adding

**Files:** `Library.kt` (a ViewModel), `LibraryTest.kt`; the copying moves there from `Opened.kt`.

Copy, open, take the title, draw the cover, finish. Files are added one after another, so that several large ones don't fill the memory. Each is in the list as "Adding…" until then, and can be stopped. A file that fails is reported by name with the reason; the others go on. If there isn't room for the copy, the message says so.

A single file that is added opens at once. Several stay in the list.

### Task 4: The list

**Files:** `ListScreen.kt`, `ListScreenTest.kt`, `Screens.kt`, `MainActivity.kt`, `strings.xml`.

Rows with the cover, the title on up to two lines, and the size. An Add button at the bottom right. An empty list says what noido opens and has the same button. A long press or the menu of a row has Remove, with the question from the spec. Everything has a name for TalkBack.

Back from a document goes to the list. The document stays open until another is opened or Android asks for memory, so that going back in is immediate.

### Task 5: No copies outside the device

**Files:** `AndroidManifest.xml`, `res/xml/data_extraction_rules.xml`.

Books and the links to them stay out of cloud backups and transfers to another device, on Android 12 and later too, where `allowBackup` doesn't cover transfers.

### Task 6: On a phone

Add several files at once, add one twice, remove the open one, close the app during a copy, and start with a long list. Then the final review.
