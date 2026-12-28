# Android Page Turning Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Step 5 of the Android reading app: pages can be turned with a tap or a swipe, and a menu has the title, the way back to the list, a slider for the page, and the choice between turning pages and scrolling.

**Architecture:** `PagesView` shows a `PageLayout`: `PageColumn` for scrolling, or the new `PageTurner`, one page at a time. Which tap area was hit is a plain function. The menu is Compose and lies over the view.

**Spec:** `docs/superpowers/specs/2026-12-28-android-reader-design.md`, "Reading"

## Global Constraints

- TDD; `just check` works without the Android SDK.
- No device names in anything that goes into the repo.
- Tap areas and page geometry are plain Kotlin without Android types.
- The outline, links and "Back to page 87" after a link are step 6.

## Review Focus

1. A quick series of taps turns as many pages, also while a turn is still moving.
2. A tap that turns the page doesn't wait for a second one; one in the middle does.
3. The place is the same after a change between turning and scrolling, after turning the device, and after a zoom.
4. The first and the last page: nothing turns further, and nothing gets stuck between two pages.
5. Back never closes the document in one go.
6. Showing the menu doesn't move the text.

---

### Task 1: Which way a document is read

**Files:** `crates/frontends/android/src/{shelf,bridge,book}.rs`; `Native.kt`, `Shelf.kt`, `Document.kt`.

`about.toml` gets `turning`, true or false, once the reader has chosen. Before that, EPUB and comic archives are turned; PDF, markdown and text are scrolled. The Rust side says which, as Kotlin knows no formats.

### Task 2: One page at a time

**Files:** `PageLayout.kt` (what `PagesView` needs of `PageColumn`), `PageTurner.kt`.

- Held upright, the whole page is on the screen. Held on its side, the page fills the width and is scrolled.
- `turn(by)` goes to the next or previous page. A page that is scrolled starts at its top.
- A swipe moves the page with the finger, with its neighbour beside it. Let go, it goes on or back, by distance and speed.
- Progress is the page among all pages; the last page is all the way.

### Task 3: Tap areas

**Files:** `Taps.kt`, `PagesView.kt`.

```kotlin
enum class Tap { Previous, Next, Menu }
fun tapAt(x: Float, y: Float, width: Int, height: Int, strip: Float, turning: Boolean): Tap
```

A tap at the side acts at once. One in the middle or in the strip waits for a second, which zooms. In a page that is zoomed in, a drag moves the page and only a tap turns it.

### Task 4: The menu

**Files:** `Menu.kt`, `Screens.kt`, `Opened.kt`, `strings.xml`.

- The system bars come back with it, and it lies over the page.
- The slider shows the page it would go to, and goes there when it is let go. A button with "Back to page 87" is then shown for a few seconds.
- Back shows the menu; with the menu open, it goes to the list. A tap on the page closes the menu and does nothing else.

### Task 5: The first time

The tap areas are shown over the page the first time a document is opened with page turning, until the reader taps.

### Task 6: On a phone

Late frames while turning, a swipe from the edge with gesture navigation, Back, zoom, and a device on its side. Then the final review.
