# Two pages side by side on Android: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:executing-plans to implement this plan task by task.

**Goal:** show two pages side by side on a screen on its side, at first on
tablets and by choice on phones.

**Architecture:** `Groups` decides which pages are on the screen together.
`PageTurner` turns groups instead of pages; a single page is a group of one.
`Ways` holds how a document is read upright and on its side, and `PagesView`
picks the layout from it and its own shape.

**Tech stack:** Kotlin, Compose, Robolectric; Rust for what is saved.

**Spec:** `docs/superpowers/specs/2026-12-29-android-two-pages-design.md`

## Global constraints

- A tablet is `smallestScreenWidthDp >= 600`. On its side is wider than tall.
- Saved names: `turning`, `on-its-side` (`turn`, `two-pages`, `scroll`),
  `first-page-alone`, `zoom-two-pages`.
- Menu: "Turn pages", "Two pages", "Scroll", "First page alone",
  "Pages 4–5 of 120".
- The present tests for single pages keep their expectations.

## Review focus

- A PDF is scrolled so that a strip of page 3 is above page 4, and the
  tablet is turned: the pair with page 4 is shown, not the one with page 3.
- A link or the slider goes to the other page of the pair on the screen:
  nothing moves, and no way back is offered.
- The last group has one page or two: the document counts as read to the end.
- Saved data is from before this, or damaged: the document opens as new in
  that respect, and the other zooms are kept.
- The window changes shape without a new activity (split screen): the
  layout follows, and a zoom is saved for the right one.

### Task 1: turn pages in pairs

**Files:** create `Groups.kt`, `GroupsTest.kt`; modify `PageTurner.kt`,
`PageTurnerTest.kt`.

**Produces:** `class Groups` with `Groups.single(count: Int)`,
`Groups.pairs(pages: List<PageSize>, firstAlone: Boolean)`, `size`,
`of(page: Int): Int`, `get(group: Int): IntRange`, and
`half(group: Int): Half` (`None`, `Left`, `Right`: where a page without a
partner is). `PageTurner(pages, groups = Groups.single(pages.size))` with
`group: Int`.

- [ ] Failing tests for `Groups`: 5 pages with the first alone give 0, 1–2,
  3–4 and without 0–1, 2–3, 4; a wide page 2 of 6 gives 0, 1, 2, 3–4, 5;
  wide pages first, last and in a row; one page.
- [ ] Failing tests for `PageTurner`: both pages have the same height and
  touch; the pair is whole and centred, clear of the sides; a first page is
  on the right half and a last on the left; a wide page is centred; turning
  goes from pair to pair; zoom keeps the focus and doesn't go below 1;
  `place` is the left page, or the one asked for until the reader moves;
  `progress` is 1 for the last group.
- [ ] Implement, run `PageTurnerTest` and `GroupsTest`, commit.

### Task 2: remember how a document is read on its side

**Files:** `shelf.rs`, `bridge.rs`, `Native.kt`, `Shelf.kt`,
`PageLayout.kt` (`Zooms.twoPages`), create `Ways.kt`; tests beside them.

**Produces:** `enum class Way { Turn, TwoPages, Scroll }`,
`data class Ways(upright: Way, onItsSide: Way? = null, firstAlone: Boolean = true)`
with `on(itsSide: Boolean, tablet: Boolean): Way` and
`with(way: Way, itsSide: Boolean): Ways`; `Shelf.setOnItsSide(id, way)`,
`Shelf.onItsSide(id)`, `Shelf.setFirstAlone(id, alone)`,
`Shelf.firstAlone(id)`; `Zooms.twoPages`.

- [ ] Failing tests: `Ways.on` for a tablet and a phone, each way it is held; each
  value is remembered per document; zooms from before keep their values and
  get 1 for pairs; an unknown word for `on-its-side` counts as no choice.
- [ ] Implement, run `cargo nextest run -p noido-android` and `ShelfTest`,
  commit.

### Task 3: show and choose two pages

**Files:** `PagesView.kt`, `Reader.kt`, `Opened.kt`, `Screens.kt`,
`Menu.kt`, `strings.xml`; tests beside them; the first spec's "Left out".

**Consumes:** everything above.

- [ ] Failing tests, one for each point under "Review focus", and: the menu
  has three choices on its side and two upright; "First page alone" is there
  only with pairs, and moves them; the page count names both pages; a tablet
  on its side starts with pairs and a phone doesn't; the zoom of pairs is
  separate; the tap areas are shown for pairs too.
- [ ] Implement, run all Android tests, commit.

### Final

- [ ] `just check`, `just android-check`, `just android-build`, a review by a
  fresh Opus subagent, then ask before installing.
