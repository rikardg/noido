# The steps of a frame

Split `NoidoApp::show` in the desktop app into seven methods, in the order
the code has today. Nothing changes for the reader. Approved on 2 January 2027.

## Problem

`show` draws one frame of the window. It is about 450 lines long, and the
order of its parts matters. If something moves the pages after they have been
laid out, that frame draws them in the wrong place. Only scattered comments
say so, and no test checks it.

## Design

`show` calls seven methods, one after the other:

| Method | What it does |
|---|---|
| `window` | size, fullscreen, open menus, the theme |
| `take_in` | finished page images, scrolling, a changed file, answers from other threads, the view mode and page rotations chosen in the last frame |
| `act` | keys, menu actions, clicked links |
| `around_pages` | title bar, search, sidebar; starting a drag, and scrolling at the edge while selecting |
| `place` | lay out the pages for the room that is left |
| `draw` | the pages and their scroll bars |
| `on_top` | the pagelet, note cards, open pages such as the settings, messages, saving |

- `place` returns a `Placed`: what `draw` needs to know about the layout.
  `draw` takes it, so it can't be called before `place`.
- `Placed` also has the place of the pages: their offset, scale and, in paged
  mode, spread. At the end of `show`, a `debug_assert!` checks that the pages
  are still there. It runs in debug builds and tests; release builds leave it
  out. Every desktop test then guards the rule.
- A later frame may still move the pages because of something in `draw` or
  `on_top`. Such a request waits, as it does today.

The check was tried on the code before the split: all 1952 desktop tests
passed.

## Not included

- No other order, and no bug fixes. What is found on the way is reported
  separately.
- No change to existing tests.

## Checking

- All tests, and a comparison of everything painted in the desktop tests
  before and after.
- Move the pages on purpose after `place`, and see the check fail.
