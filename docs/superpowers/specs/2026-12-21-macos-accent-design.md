# The accent on macOS: selection text that reads on it

Date: 2026-12-21 · Status: agreed · Issue: #170 (macOS half)

## Problem

#170 asks for selection highlights to follow the system accent, because
they used egui's built-in blue. That was written before the native theme
(2026-11-01). On macOS they follow the accent now. What is left is where
the colour put on top of the accent can't be read.

## What was found

- `native-theme` reads AppKit's `selectedContentBackgroundColor`, light and
  dark, as `defaults.selection_background` (its `src/macos.rs:124,168`).
  That is the accent as macOS darkens it behind white text. The sidebar's
  selection inherits it. All its calls exist on macOS 11.
- `theme/style.rs:31` and `:378` put it in `visuals.selection`, globally
  and for the sidebar. The native theme spec intends this, so following the
  accent contradicts nothing.
- It is read on the main thread: at startup (`main.rs:227`) and in
  `Live::poll` (`theme/live.rs`) after a change. The watcher listens for
  `NSSystemColorsDidChangeNotification`, which covers the accent.
- Measured on macOS 15.8.2, with the accent overridden for a probe process
  only. White text on the selection, as a contrast ratio:

  | Accent | Light | Dark |
  |---|---|---|
  | Yellow | 2.08 | 2.44 |
  | Green | 3.29 | 3.86 |
  | Orange | 3.47 | 4.07 |
  | Graphite | 3.95 | 5.49 |
  | Pink | 4.27 | 4.96 |
  | Red | 5.74 | 4.91 |
  | Blue | 5.37 | 6.27 |
  | Purple | 8.39 | 7.69 |

- Four places draw with the selection's *text* colour but without its fill
  under it: a pinned page's pin (`sidebar.rs:1769`), the open pagelet's
  arrow (`sidebar.rs:1714`), and the ring round the chosen highlight colour
  in the selection bar and in a note's card (`app.rs:3081`, `:3746`). On
  macOS that colour is white. On a light panel (`#ececec`) it is 1.18:1,
  close to invisible, with every accent.

## Design

1. **Colour source.** Keep `native-theme`'s. No new AppKit call in
   `noido-macos`, no second watcher.
2. **Text on the accent.** Where the theme's selection text is under 3:1 on
   its background, use black if black contrasts more. Otherwise keep the
   theme's. One function in `theme/`, used by the global style,
   the sidebar role and `Palette`. Of the macOS accents only yellow changes;
   of GNOME's, none (yellow is closest, 3.01). KDE Breeze's default
   selection, `#3daee9`, changes too: its white is 2.49 in light mode and
   2.43 in dark. The default colours of GNOME (Adwaita), both macOS presets
   and Windows 11 don't. The search field sets its own selection colours and
   doesn't follow the rule yet; that is in #170, the Linux half.
3. **Pin and arrow.** When on, the chip is filled with the selection
   colour, as the page number's pill is, and the ink stays the selection's
   text colour. The chip is then opaque, so neither the page under it nor
   the pointer changes it.
4. **Swatch rings.** Drawn in the normal text colour.
5. **Fallback.** Unchanged: a colour AppKit can't give is the macOS
   preset's blue (`#0064e1` light, `#0059d1` dark); a failed theme read at
   startup is Adwaita, and later keeps the current theme.
6. **Linux.** The seam is `ResolvedTheme`: whatever fills
   `defaults.selection_background` reaches everything above.

## What the user sees

- Yellow accent: black text on the selected page number, tab, outline row
  and search result. Other macOS accents: no change there.
- KDE Breeze's default blue: black text in the same places, a visible change
  on Linux. Text selected in the search field stays white for now.
- A pinned pin and an open pagelet's arrow are accent-coloured chips.
- The chosen highlight colour has a visible ring in light mode.
- Follow the accent, as today: the sidebar's frame, pill, tabs, rows and
  results; selected text on the page and its handles; the chosen paper
  colour's frame.
- Don't: search hits (the theme's warning orange) and note highlights
  (their own five colours).

## Tests

Each written first and watched failing.

- `theme`: a yellow selection gets black text, globally and in the sidebar;
  so does Breeze's `#3daee9`, which is closer to the 3:1 limit; green, orange
  and blue keep white; dark text that black wouldn't improve is untouched.
- `theme`: `Live::poll` with a loader giving a yellow accent changes the
  selection and its text in both modes.
- Harness, light theme: the pinned pin's and open arrow's chips have the
  selection fill, and an unpinned one doesn't; both swatch rings have the
  text colour.
- By hand: change the accent while noido runs. No test sees AppKit post the
  notification.

## Left out

- The Linux half of #170.
- macOS's separate highlight colour for selected text.
- The grey selection macOS uses in inactive windows.
- The menu row under the pointer (#378). It is filled with the accent, but
  its text doesn't change: both menus (`titlebar.rs`, `rotation_menu.rs`)
  colour their labels with the inactive text colour, and egui draws the
  shortcut in the weak colour. `menu.hover_text_color` reaches neither.
- An orange accent makes selected text and search hits look alike.
