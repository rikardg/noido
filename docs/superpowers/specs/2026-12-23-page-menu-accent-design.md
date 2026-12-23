# The page menu's rows are highlighted as the title bar menu's

Date: 2026-12-23. Issue #435.

## Problem

The title bar's menu fills the row under the pointer with the theme's menu
highlight, which is the accent on macOS and KDE. The menu on a right-click
on a page takes the theme's button colours, so its row turns grey. AppKit
uses the accent in both kinds of menu.

## What changes

The rows of the page menu and of its "Rotate page" submenu get the colours
of the title bar menu's rows, on every desktop: the text at rest, and fill
and text under the pointer, pressed, or reached with the keyboard. The same
menu opens on a page, a thumbnail and a pin card. noido has no other
right-click menu; egui gives its text fields none.

One function in the theme decides those colours. The title bar's menu calls
it as part of its own style, the page menu calls it alone.

What 2026-12-23-hovered-menu-row-design.md says of text and fill holds for
the page menu's new fill: black text where the theme's is under 3:1, text
and fill changing in one frame, the shortcut in the label's colour on a
highlight, a disabled row at rest. Both menus have the same background, so
the rule judges the text over the right one.

## Choices

- **The row of view mode icons keeps the button colours.** The chosen icon
  is filled with the accent. With the menu's highlight, an icon only pointed
  at would look chosen too.
- **An open submenu's entry** has the theme's checked button in both menus
  already. That stays.
- **Only the rows' colours change.** The page menu keeps its own row height,
  padding, corner radius, font size, frame and separators.

## Tests

In the window's harness, on the colours painted:

- On every desktop's theme, light and dark: a row at rest, under the
  pointer and reached with the keyboard has the same colours in both menus,
  submenus' rows and the open entry included. The page menu's highlighted
  and open rows are at least 4.5:1; the shortcut at rest is muted, as before.
- The same on yellow, orange and green accents, at least 3:1; black on
  yellow.
- Text and fill change in one frame in both menus.
- The menu on a thumbnail and on a pin card has the highlight too.
- On every desktop, and on a yellow and a blue accent, a view mode icon
  pointed at has another fill than the chosen one and than the menu's
  highlight where that is the accent.

In the theme: the rows' colours leave the rest of a style as it was.
