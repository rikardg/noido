# About noido on macOS: AppKit's own panel

Date: 2026-12-21. The macOS half of #376, agreed with the user. Linux and
Windows get their panel later and are unchanged here.

## Why

**About noido** in the macOS menu opens Document info for the document in
front, which says nothing about noido, and is greyed out with no document
window in front.

## What changes

- **About noido** shows AppKit's standard About panel
  (`orderFrontStandardAboutPanelWithOptions:`). The item is always
  enabled, also with no document open.
- noido passes every value itself, so the panel is the same in noido.app
  and from a bare binary, which has no Info.plist:
  - name: `noido`;
  - icon: the one noido gives the Dock (`icon::app_icon_macos`);
  - version: `0.1.0`, the part of `NOIDO_VERSION` before the `+`;
  - build: the commit after the `+`, which AppKit shows in parentheses.
    Left out when there is none; `unknown`, which `build.rs` stamps when
    it finds no commit, counts as none.
- Credits, centred: "Reader and note taker for PDFs, comics, EPUB and
  markdown", the wording `noido --help` gets in #383; the licence,
  GPL-3.0-or-later; and a link to https://github.com/rikardg/noido. The
  text is in AppKit's label colour, which follows light and dark mode;
  the text view colours the link.
- **Document Info…**, ⌘I, is a new item in the File menu, after Open
  Recent, now that About no longer opens it. It opens Document info for
  the document window in front, and is greyed out with none, as Settings
  is. With Settings or Document info already open in that window it does
  nothing, as ⌘I did there before.

## How

- `noido-macos` does it alone (`about.rs`). The menu item has an action
  of its own on the menu's target, so nothing goes through the shell or a
  document window. `MenuCommand::About` goes away, in `noido-macos` and
  in the shell.
- `install_menu` is given the full version and the icon's pixels;
  `noido-macos` can know neither by itself.
- The icon's `NSImage` is built from the pixels, with its own copy of
  them. `applicationIconImage` is not read back: eframe makes that image
  over a buffer it then frees. It is not built from a PNG or the `.icns`
  either, for the reason eframe avoids them (emilk/egui#7155).

- Document Info goes the way Settings does: `MenuCommand::DocumentInfo`,
  queued for the shell, which gives the focused window
  `Action::ShowDocumentInfo`.
- AppKit offers ⌘I to the menu first and, when an item takes it, does not
  pass it to the window, so the keymap's ⌘I doesn't act on it as well.
  This is how ⌘, and ⌘O already work. With the item disabled no document
  window is in front to get the key.
- The key now reaches the window as a chosen item, past the check that
  holds keys back behind an open page, and repeats while held. So
  `ShowDocumentInfo` itself does nothing while a page is open.

## Not changed

- Settings still goes to the focused document window and is disabled with
  none.
- Document info keeps ⌘I in the keymap and its entry in noido's in-window
  menu.

## Tests

Without showing a panel: the split of the version, the credits' text,
link and colour, the option values with and without a build, the icon's
size and pixels, and that the item is enabled with and without a document
window while Settings and Document Info need one. The shell sends
Document Info to the focused window and nowhere without one; in the
window it opens from the search field, leaves an open Document info page
as it is and stays behind Settings. The panel itself, and one press of ⌘I
acting once, are checked by hand.
