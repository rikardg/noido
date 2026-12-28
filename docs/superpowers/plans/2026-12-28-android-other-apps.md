# Android Files From Other Apps Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Step 7 of the Android reading app: noido is offered under "Open with" and "Share" in other apps, their documents are in a group of their own in the list, and the app offers the new version of a file that has changed.

**Architecture:** `MainActivity` turns an intent into the addresses of files, and `Library` copies them as it does for the file picker. The shelf knows which documents came from other apps, and can replace the contents of one.

**Spec:** `docs/superpowers/specs/2026-12-28-android-reader-design.md`, "The list of documents" and "Copies"

## Global Constraints

- TDD; `just check` works without the Android SDK.
- No device names in anything that goes into the repo.
- What another app sends is not trusted: only `content:` addresses are read, and anything may be missing or wrong.
- The path of a copy never changes, also when a new version replaces it.

## Review Focus

1. An intent is handled once: not again after the device is turned, after Android closed the app, or when noido is opened from the recent apps.
2. A file from another app while a document is open, is being opened, or while noido is in the background.
3. The app that sent the file is gone, or takes its permission back, during the copy.
4. A new version that can't be opened, or isn't complete, leaves the old one as it was.
5. The document that is open now is replaced or removed.
6. Nothing is said if the original can't be reached.

---

### Task 1: The shelf

**Files:** `crates/frontends/android/src/{shelf,bridge}.rs`; `Native.kt`, `Shelf.kt`.

- An entry says whether it came from another app. `keep(id)` moves it to the other documents.
- A document that is there already stays in its group if another app sends it, and moves to the other documents if the reader adds it.
- `replace(id, begun, changed)` puts a complete copy in the place of the old one, with its cover, size, hash and time. The title, the reading place and the choice between turning and scrolling stay.

### Task 2: Files from other apps

**Files:** `AndroidManifest.xml`, `Incoming.kt` (from an intent to addresses), `MainActivity.kt`, `Library.kt`, `Opened.kt`.

- "Open with" for PDF, EPUB, markdown, plain text and CBZ. "Share" for the same but plain text: there it is mostly a piece of text, and not a file.
- The activity is `singleTask`, so that there is one window and one open document.
- One file is opened right away, with "Opening…" until then; several go to the list.

### Task 3: The group in the list

**Files:** `ListScreen.kt`, `Library.kt`, `strings.xml`.

- Below the other documents, with the heading "Opened from other apps" and a button that removes them all, after a question.
- "Move to my documents" in the menu of each.

### Task 4: New versions

**Files:** `Library.kt`, `Opened.kt`, `Screens.kt`.

- The app asks to keep its access to a file from the file picker, and gives it back when the document is removed.
- When a document is opened from the list, the app looks in the background whether the original has changed. If so, it offers the new version over the page. The reader can say no, and isn't asked about that version again.
- It goes by the date alone: comparing the contents could load a large file from the network, unasked. If they turn out to be the same, the app says so and the document stays as it is.
- If the new version was also added as a document of its own, both stay in the list.

### Task 5: Checks

Mutations of the new behaviour, all checks, and the final review. Then on a phone: "Open with" and "Share" from a file manager and a mail app, with noido closed, in the list and in a document; a changed file; removing the group.
