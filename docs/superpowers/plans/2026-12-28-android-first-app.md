# First Android App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Step 2 of the Android reading app: an app that opens one file from the file picker, and scrolls and zooms it.

**Architecture:** A thin JNI layer gives each open `Book` a number. Kotlin's `Document` wraps the number. `PagesView`, an Android View, draws the pages; where they are and which to draw next are plain Kotlin classes. Compose holds the View and the first screen. The open document lives in a ViewModel.

**Tech Stack:** `jni` 0.22, `cargo-ndk`; Gradle 9.9, Android Gradle Plugin 9.5, Kotlin, Compose; JUnit and Robolectric.

**Spec:** `docs/superpowers/specs/2026-12-28-android-reader-design.md`

## Global Constraints

- `minSdk` 28, application id `io.github.rikardg.noido`, `arm64-v8a` only for now.
- `just check` works without the Android SDK. `just android-check` and `just android-build` need it.
- Pixels go through a direct `ByteBuffer`, not `AndroidBitmap_*`: that also works in the tests on the desktop, at the cost of one copy.
- Kotlin tests run against the real Rust library, built for the desktop.
- TDD; no device names in anything that goes into the repo.

## Review Focus

1. A number that is closed, unknown or closed twice gives an exception, never a crash.
2. A buffer that is too small for the page is refused before anything is written.
3. Turning the device neither opens the document again nor loses the page.
4. A fling in a comic doesn't queue pages that are long gone, and page images stay within their limit.
5. The picked file is copied before it is opened, also when it can't be read a second time.

---

### Task 1: The JNI layer

**Files:** `crates/frontends/android/src/bridge.rs`, `src/handles.rs`; `Cargo.toml` (`crate-type`, `jni`).

```rust
// handles.rs, safe
pub(crate) fn add(book: Book) -> i64;
pub(crate) fn book(handle: i64) -> Result<Arc<Book>, String>;   // "the document is closed"
pub(crate) fn close(handle: i64);
/// Copies `image` into `buffer`; the size as width << 32 | height.
pub(crate) fn hand_over(image: &Rgba8Image, buffer: &mut [u8]) -> Result<i64, String>;
```

```kotlin
internal object Native {
    external fun open(path: String, width: Double, height: Double, insetTop: Double, insetBottom: Double): Long
    external fun close(handle: Long)
    external fun pageSizes(handle: Long): FloatArray              // width, height, width, …
    external fun drawPage(handle: Long, page: Int, width: Int, height: Int, to: ByteBuffer): Long
    external fun drawPart(handle: Long, page: Int, scale: Float, x: Int, y: Int, width: Int, height: Int, to: ByteBuffer): Long
    external fun releaseMemory(handle: Long)
}
```

Errors and panics become an `IOException` with the message.

### Task 2: The Gradle project and `Document`

**Files:** `android/` (settings, wrapper, version catalog, `app/`), `justfile`, `.gitignore`.

`Document` opens a path, is closed once, and draws into a `Bitmap`. Its tests run on the desktop against the Rust library. They cover Task 1 from the Kotlin side.

### Task 3: Where the pages are

**Files:** `app/.../PageColumn.kt`: page tops, fit to width, scroll limits, zooming around a point, the pages in view, and the place at the top. No Android types.

### Task 4: Which page is drawn next

**Files:** `app/.../PageImages.kt`: pages in view first, then two ahead and one behind; at most two draws at once; a small image of each page before the full one; the memory limit; pages that left are forgotten. No Android types.

### Task 5: The pages on the screen

**Files:** `app/.../PagesView.kt`: scroll, fling, pinch, double tap, and the sharp parts after a zoom.

### Task 6: The app

**Files:** `app/.../MainActivity.kt`, `Opened.kt` (ViewModel): an Open button, "Opening…", a message for files that can't be opened, a copy of the picked file, and the document through a turned device.

### Task 7: Check, CI and review

- [ ] `just check`, `just android-check`, and by hand on a phone: the measurements of the trial app again.
- [ ] A CI job on Linux, only for changes to the app or the crates, without secrets.
- [ ] Review by a fresh subagent, then fix what it finds.
