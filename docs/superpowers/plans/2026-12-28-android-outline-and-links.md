# Android Outline, Links and Back Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Step 6 of the Android reading app: the menu has the outline of the document, a tap on a link follows it, and Back returns to where a link was followed from.

**Architecture:** The Rust side already gives the outline and the links with their places. `Document` gets them over JNI. `PagesView` knows the links of the pages in view and tells which one a tap hit. The outline is a Compose screen over the pages; its folding and the heading the reader is in are a plain class.

**Spec:** `docs/superpowers/specs/2026-12-28-android-reader-design.md`, "Reading"

## Global Constraints

- TDD; `just check` works without the Android SDK.
- No device names in anything that goes into the repo.
- Kotlin opens only the web and mail addresses that the Rust side lets through.
- A tap must not wait for the links: they are asked for when the pages rest.

## Review Focus

1. A tap at the side turns the page unless it is on a link, also right after a page turn.
2. A second tap soon after one on a link does nothing at the new place.
3. Back never does nothing: a place that is already on the screen is passed over.
4. A link under the camera cutout or in the strip for the menu can be followed, and what it goes to is below the cutout, as far as its page allows.
5. The outline of a long document opens at the heading the reader is in.
6. Links that arrive after the document was closed or another was opened.

---

### Task 1: The outline and the links over JNI

**Files:** `crates/frontends/android/src/{targets,bridge}.rs`; `Native.kt`, `Document.kt`.

```kotlin
sealed interface Goes {
    data class To(val place: Place) : Goes
    data class Web(val address: String) : Goes
}
data class Heading(val depth: Int, val title: String, val open: Boolean, val goes: Goes?)
data class Link(val areas: List<Area>, val goes: Goes)
fun outline(): List<Heading>
fun links(page: Int): List<Link>
```

Where a link goes is one string on the way: "page y", or an address, which always has a colon.

### Task 2: Taps on links

**Files:** `Links.kt`, `PagesView.kt`.

- The links of the pages in view are asked for once the pages rest, and kept for the document.
- A tap follows the link it is on, else the nearest one within 8 dp: a line of text is lower than a fingertip. Where two overlap, the later one is on top.
- It acts at once, before the tap areas. With the menu open, it only closes that.
- `goTo` for a link or a heading leaves some room above, more with a cutout. It says whether anything moved.

### Task 3: Following and going back

**Files:** `Screens.kt`.

- Back goes to where the last link was followed from, then to the one before. After that it shows the menu.
- The button with "Back to page 87" is there after a link too. If the reader has read on since they followed the link, it is also there after Back, to return to where they were.
- An address is opened in another app. If there is none, a message says so.

### Task 4: The outline

**Files:** `Outline.kt` (folding, and the heading the reader is in), `OutlineScreen.kt`, `Menu.kt`, `Screens.kt`, `ic_outline.xml`, `ic_unfold.xml`, `strings.xml`.

- A button in the title bar, for documents that have an outline.
- A list over the whole screen. It opens at the heading the reader is in, which is marked and unfolded. Each row has the title and the page.
- A tap goes to the heading, and closes the outline and the menu. Back closes only the outline.
- Headings that go nowhere are dimmed. They can still be unfolded.

### Task 5: Checks

Mutations of the new behaviour, all checks, and the final review. Then on a phone: links in the text and at the edge, footnotes there and back, an address, the outline of a long book, and Back.
