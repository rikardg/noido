# Fullscreen with no title bar, and search in the sidebar

Date: 2026-12-23. The approach was agreed with the user. A small change:
fullscreen on macOS loses the title bar, as it already has on Linux and
Windows, and on every platform the search field moves to the top of the
sidebar there.

## Intent and why

Fullscreen should be the pages and nothing else. On macOS the bar stayed
because the search field needs a place, and sliding the bar out at the
top, as Preview does, clashes with AppKit's own strip
(`docs/investigations/2026-11-13-macos-fullscreen-title-bar.md`). Off
macOS the bar is gone, but Mod+F has to leave fullscreen to reach the
field. A search already opens the sidebar for its results, so the field
can sit above them.

This replaces three earlier decisions: "its bar stays shown in fullscreen"
on macOS, and "Mod+F leaves fullscreen" elsewhere (both in
`2026-11-19-fullscreen-menu-design.md`), and the places the bar's glyphs
take in macOS fullscreen (`2026-11-13-macos-title-bar-height-design.md`).

## Goals

- **No bar.** In fullscreen a document window has no title bar on any
  platform, and the pages get the whole window, with no margins.
- **The field.** In fullscreen the open sidebar has a row above its tabs:
  the search field, with the match counter to its right. It is there
  on every tab.
- **Mod+F** stays in fullscreen. It opens the sidebar if it is closed and
  puts the cursor in the field, with its text selected. A sidebar it opens
  counts as opened by search.
- **Esc**, one thing per press, by the rules the field has now: it clears
  the search; then it leaves the field, closing the sidebar if search
  opened it; then it leaves fullscreen.
- **F9** shows and hides the sidebar, also while typing. Hiding it keeps
  the search and its highlights, and Mod+G and F3 still step through the
  matches. The next Esc is not lost to the hidden field.
- **Entering and leaving fullscreen** keeps the search, its results and
  whether the sidebar is open.
- In a window, nothing changes.

## Non-goals

- A bar that appears when the pointer reaches the top.
- The page number in fullscreen. A brief floating one when pages are
  turned is a later idea.
- The area beside the notch: macOS keeps a native fullscreen window below
  it.
- A View menu in the macOS menu bar.

## What is given up

- The title, page number and zoom are not visible in fullscreen.
- The menu button and the sidebar button are gone there. Their actions
  have keys, or are in the page's right-click menu or the macOS menu bar;
  a reader who doesn't know them leaves fullscreen to look.
- The pages shift, or refit, when the sidebar opens, as in a window.
- On macOS, AppKit's strip with the window buttons still slides over the
  window's top while the pointer is up there, now over the page and the
  search field instead of the bar.

## Approaches

1. **The field at the top of the sidebar** (chosen). The field and its
   results are together, nothing covers the page, and it is the same on
   every platform. The pages move when it opens.
2. **A small field floating over the page.** The pages stay put, but it
   covers some of the page, and the results still need the sidebar.
3. **The whole bar laid over the pages on Mod+F.** Every button stays
   within reach, but it is the title bar showing for search again.
4. **Native toolbar items on macOS.** AppKit would do the sliding, as in
   Preview. Much more work, and it leaves the other platforms as they are.

## Design

All in `gui-egui`.

- **One field, two places.** The search field in `titlebar::show`, with
  its handling of Enter, Esc, focus and select-all, becomes a function of
  its own that both the bar and the sidebar draw. What `App::title_bar`
  does with the field's output (step, cancel, leave) becomes a method both
  use, so the two places can't come to differ.
- **`App::show`** skips the bar in fullscreen on every platform and drops
  the margins; the `cfg!(target_os = "macos")` exceptions go.
- **The sidebar** draws the row when its input says the window is
  fullscreen. The field takes the width the counter leaves, down to the
  sidebar's minimum width.
- **`Action::FocusSearch`** in fullscreen opens the sidebar and sets
  `sidebar_opened_by_search`, instead of leaving fullscreen.
- **Changing mode.** AppKit's menu and green button change it without
  passing through noido's own action, so `App` watches the window's
  fullscreen state. When it changes, the field lets go of the cursor and
  noido's menu closes: neither may keep the next Esc for itself.
- **`titlebar.rs`** loses the document bar's layout for macOS fullscreen.
  A window that is still opening its document, or couldn't, keeps its
  plain bar.
- **`noido-macos`** keeps hiding the empty toolbar in fullscreen: shown,
  it would be a grey strip over the page.

## Testing

Harness, on every platform unless noted:

- Fullscreen has no bar, and the pages fill the window. The tests for this
  that were off macOS only now run there too.
- Mod+F in fullscreen stays there, opens the sidebar and focuses the
  field; with text in the field, it is selected.
- Typing finds matches; Enter and Shift+Enter step; the counter shows.
- Esc three times: clears, closes the sidebar, leaves fullscreen. With a
  sidebar the reader opened, the second Esc leaves it open.
- F9 while typing hides the sidebar and keeps the search; Mod+G steps;
  the next Esc leaves fullscreen.
- Going in and out of fullscreen keeps the search and the sidebar, also
  when the window changes without noido's action.
- At the sidebar's minimum width, the field and the counter fit in it.

By hand, on macOS: entering and leaving with the green button and ⌃⌘F;
whether AppKit's strip gets in the way of clicking the field, on a screen
with a notch and one without; scrolling still smooth.
