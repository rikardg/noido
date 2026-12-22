# Accessible names for the painted controls

Date: 2026-12-22. Three review minors: the item in #77, the open item on
the pagelet's close chip in #153, and the item on the "Paper" label in
#166. The other open items in those issues are not part of this.

## Why

noido paints many of its controls itself. egui gives each one a node in
the tree a screen reader reads, since it can be pressed or focused, but
the node has no name, no role and no state: VoiceOver and Orca find
something at that place and can't say what.

## 1. Every control has a name (#77)

- `icons::button` takes a label, and whether it is a toggle: `None` for a
  plain button, `Some(on)` for one that is on or off. Only a toggle
  reports a state, so "Menu" isn't heard as switched off.
- Names are the words the window already uses: the tooltip's without its
  key ("Sidebar"), a tab's text, an outline entry's title, "Page 61 (79)"
  as on a search card, a colour's name.
- Where there are no words yet: "Pin page 3" and "Preview page 3" (both
  toggles), "Close preview", "Close note", "Move note", "Resize note",
  "Unfold <title>" (a toggle). They name what they act on, as there is a
  window's "Close" and one pin per page.
- A card's `×` and `A` are read out as those signs: they get "Close note"
  and "Place automatically" (its tooltip). The search field and a note's
  text get "Search" and "Note"; the fixed zoom gets "Fixed", from the
  radio button beside it.
- Highlight colours are radio buttons, as the paper squares are; the
  sidebar's tabs are tabs, the shown one selected.
- An outline entry that goes nowhere is a disabled button.
- A menu entry is called by its label and its key, in the title bar's
  menu, the page menu and their submenus. egui named it by all its text,
  so also by the "✓", which every entry has, drawn transparent when the
  entry is off ("✓ Zoom in ⌘="). An entry that can be on or off is a
  toggle; the others, such as "Zoom in", say neither. The view modes and
  the angles are radio buttons. A recent file is called by its whole name,
  also where the submenu cuts it.
- An entry's key comes last in its name: "Zoom in ⌘=". An entry with no
  key is just its label. AccessKit has a property for a keyboard shortcut,
  but the adapters noido is built with (AccessKit's for macOS, Windows and
  Linux) don't pass it on, so a key told only there isn't heard. The
  property is not set as well: if an adapter began to pass it on, the key
  would be heard twice.

Nothing is drawn differently, and what takes focus is unchanged.

egui's scroll bars have a role and no name. They are egui's own widgets,
and a scroll bar is known by its role; they are left as they are.

Left out: the note icons and the links on the pages are only painted and
have no node at all, so there is nothing to name.

## 2. Focus on the pagelet's close chip shows (#153)

Two ways: show the focus, or don't take it, as the pagelet's resize
handles don't. The chip shows it. The handles are of no use from the
keyboard; the chip is. No key closes the pagelet, and the only other
control that does is the arrow on the page's card, there only while the
sidebar is open on a tab with that card in view. Without focus on the
chip, a reader with no pointer could be left with a pagelet over the page.

The ring is the theme's focus ring, as round a paper square, drawn inside
the chip's edge. The pagelet is opaque while the chip has focus, as it is
under the pointer: half faded, over a light page in the dark theme, the
ring was hard to see. It eases there and back as it does for the pointer,
and the easing doesn't dim the ring. The arrow keys still don't scroll
while the chip has focus, as with every focused control; now the reader
sees why.

## 3. The rows in settings are groups (#166)

`labelled_by` replaces a square's own name: every one would be "Paper"
and none "Sepia". So the row is a radio group named by its label, with
the squares in it. The zoom choices have the same gap, and get the same.
The checkboxes and buttons carry their own text.

In the page menu the view modes and the angles have the same gap: "90°"
doesn't say what it is the angle of. They are radio groups too, called
"View mode" and "Rotate page". The menu draws no label for all of a
group's choices, so the group has the name itself. The angles' group is
inside the submenu, which stays a menu.

## Tests

In the window's harness, on the tree egui hands the platform:

- One test walks the tree in each state of the window (menus and their
  submenus, each sidebar tab, pagelet, settings, document info, the
  selection's bar, a note's card) and fails on any control without a
  name, or with the menus' "✓" in it.
- Names, roles and states of the toggles, tabs, colours and menu entries,
  with the key in a menu entry's name and not in the property.
- Tab reaches the close chip, the ring is drawn and the pagelet eases to
  opaque; it fades again when Tab goes on. Enter closes the pagelet, and
  the arrow keys scroll again.
- Each square and zoom choice is in its named group, and so is each view
  mode and angle of the page menu.
