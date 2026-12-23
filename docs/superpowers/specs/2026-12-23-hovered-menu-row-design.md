# The highlighted menu row's text goes with its fill

Date: 2026-12-23. Issue #378.

## Problem

In noido's own menus (the title bar's, `titlebar.rs`, and the one on a
right-click on a page, `rotation_menu.rs`) the row under the pointer gets
another fill, but its label, check mark and shortcut keep the colours of a
row at rest. The title bar menu's fill is the accent on macOS and KDE. The
label on it goes down to 2.14:1 and the shortcut to 1.65:1.

The page menu has the theme's button colours, not the menu's. No desktop's
theme gives those the accent, so its labels can be read today; its shortcut
goes down to 2.12:1 (Adwaita, light).

## What changes

A row has one of four looks, and egui picks it: at rest, under the pointer,
pressed or reached with the keyboard, and, for an entry that opens a
submenu, open. Each has a fill and a text colour in the theme. The text now
comes from the same look as the fill:

- **Label**: no colour of its own, so egui draws it in the look's.
- **Check mark**: the look's text colour made solid, as at rest today. An
  entry that is not checked keeps its transparent mark, in every look: it
  only holds the room.
- **Shortcut**: the muted colour at rest. In any other look, the label's.
- **A submenu's arrow** follows already.

A disabled row stays at rest, faded, also under the pointer.

The text on the title bar menu's highlight goes through `selection_text`: the
theme's, or black where that is under 3:1 and black is better. The rule
looks at the fill as it shows, laid over the menu: on Windows it is a few
percent of black or white. The same goes for the text on an open and on a
pressed button's fill, which these menus share with every other button.

## Choices

- **No flicker.** egui styles a row by what its last frame's response says,
  fill and text alike. noido asks that same response (the next widget's id
  is known before it is drawn), so no frame has one without the other.
- **The shortcut is not muted on a highlight.** The muted colour is chosen
  for the menu's background. Halfway between the label and an accent it
  can fall under 3:1 for any accent the label itself just clears. AppKit
  draws both in one colour too. The shortcut then has the label's contrast.
- **The limit stays 3:1**, the one for all text on the accent, agreed in
  2026-12-21-macos-accent-design.md. A menu row and a selected row in the
  sidebar are the same colours side by side; a stricter limit here would
  make one black and the other white. What it gives on the highlight:

  | | Light | Dark |
  |---|---|---|
  | Adwaita | 10.32 | 11.32 |
  | macOS, blue | 5.37 | 6.27 |
  | KDE Breeze | 8.43 | 8.43 |
  | Windows 11 | 15.43 | 11.73 |
  | macOS, yellow | 10.11 | 8.60 |
  | macOS, orange | 3.47 | 4.07 |
  | macOS, green | 3.29 | 3.86 |

  So 4.5:1 holds for every desktop's own colours, not for every accent:
  with orange, green, or graphite and pink in light mode, the row is as
  AppKit draws it, white.
- **The page menu's colours stay the theme's.** Its label is at least 4.5:1
  in every look on every desktop's theme. Some of the other themes bundled
  with `native-theme` (Solarized, One Dark, Tokyo Night, iOS) are lower,
  but noido never loads those.
- **An open entry keeps its fill**, the theme's checked button. It is not
  the accent on macOS. It is on Windows, where the theme's text for it is
  fixed, white in light mode, whatever the accent: by the rule above it is
  black on a light one, such as yellow. KDE mixes the pressed fill from the
  accent, so that look goes by the rule too.
- **The row of view mode icons** draws icon and fill from one look already.
- **What a screen reader hears** is unchanged.

## Tests

In the window's harness, on the colours painted, with the fill as it shows:

- Under the pointer, for each desktop's theme, light and dark: label, mark
  and shortcut are at least 4.5:1, in both menus.
- With a yellow, orange and green accent: at least 3:1, black on yellow.
- In every frame while the pointer goes from row to row, text and fill
  belong together.
- The same for a row reached with the keyboard, a recent file and
  "Clear recent", an angle, "Open Recent" and "Rotate page" while open, and
  the view mode icons.
- An unchecked mark is transparent in every look; a disabled row looks the
  same with the pointer on it.
- With a yellow accent as Windows gives it, the entry of an open submenu is
  at least 3:1 in both menus; so is any open or pressed button.
- For every bundled theme, highlighted text in the title bar's menu is at
  least 3:1.
