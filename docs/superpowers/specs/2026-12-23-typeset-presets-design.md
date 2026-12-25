# Typeset presets

Date: 2026-12-23. Issue: #217. Status: design, awaiting approval.

## Intent and why

EPUB and markdown are typeset on one fixed page: a B-format paperback,
129 × 198 mm, 11 pt on 14 pt lines. That page isn't good on a big
computer screen. There the reader wants pages like the PDF files they
usually read: about A4. So how a document is typeset becomes a named
preset. Two come with noido, and the reader can make more.

## Goals

- Two built-in presets, Pocketbook (today's page) and A4.
- Presets can be made, copied, changed, renamed and deleted; the built-in
  ones can only be copied.
- A preset holds the paper size, margins, fonts, text size and line
  spacing.
- One preset is the default for new EPUBs, another for new markdown
  (plain text files count as markdown).
- Each document has its own preset.

## Non-goals

- **System fonts.** To be evaluated later. Presets name fonts by family,
  so adding them doesn't change the file.
- **Page rotations that follow the content** (#293). A turned page keeps
  its number when the preset changes. How places are saved is to be
  evaluated separately.
- A size for each of text, headings and code. One text size is tried
  first, to see if it is enough.
- Two columns; different inner and outer margins; changing one document
  without a preset; exporting presets.
- The Settings window (#41). This page is a view of its own, so that #41
  can move it into a window or make it a section.

## Anti-goals

- Pocketbook must not change: the same lines, pages and pixels as before,
  and the same layout key, so no saved place moves.
- A changed preset must not lose the reader's place, highlights or notes.
- PDFs and comics see nothing of this.

## Approaches

Where presets are edited:

1. A section of the Settings page. Least new UI, but it is a narrow dialog
   that would get long, and it covers the page being adjusted.
2. In the sidebar. The document stays visible, but it is cramped, and the
   sidebar is about the document while presets are shared by all.
3. **A page of its own (picked by the user):** the list on the left, the
   fields on the right, the document not dimmed behind it.

In the code there is one sensible way: the constants of `house.rs` become
a value that is passed through the typesetter. A global that can be
changed would let two documents, or an old and a new layout of one, mix
their sizes.

## The presets

| | Pocketbook | A4 |
|---|---|---|
| Paper | 129 × 198 mm | 210 × 297 mm |
| Margins | as today | sides 40, top 30, bottom 35 mm |
| Text | 11 pt on 14 pt lines | 12 pt on 15 pt lines |
| Per line, per page | about 63 characters, 31 lines | about 79 characters, 43 lines |
| Fonts | Libron, Libertinus Sans, Monaspace Neon | the same |

A4 is meant to look like an article set in LaTeX. Its values may be tuned
when looked at by hand.

- **What scales.** Headings, code, tables, footnote marks and the page
  number keep their proportion to the text size; spaces between blocks
  keep theirs to the line spacing. The page number keeps its place in
  proportion to the bottom margin. Every fixed length in the typesetter
  that assumes 11 on 14 pt has to follow, those in `tables.rs` included.
- **Fonts on offer** (all bundled):
  - Text and headings alike: Libron, Libertinus Serif, New Computer
    Modern, Libertinus Sans, Alegreya Sans. The list for headings has the
    two sans-serif ones first.
  - Neither sans-serif font comes with a bold italic. In text, bold italic
    is their italic with thicker strokes, drawn by noido; its letters are
    as wide as the italic's. Emphasis in a heading in such a font is their
    plain italic, as Pocketbook has it.
  - Alegreya Sans is in `noido-fonts` already; its feature is turned on
    and its licence added to THIRD-PARTY.md.
  - Code: Monaspace Neon only, for now. The page shows it, but there is
    nothing to choose.
  - Whatever is chosen, the other bundled fonts stay behind it as the
    fallback for characters it lacks.
- **Limits:** paper 70–500 mm each way; text 6–36 pt; line spacing from
  the text size to three times it. The margins leave at least 40 mm by
  6 lines for text. Changing the text size takes the line spacing along in
  proportion; the spacing can then be changed on its own. A field that is typed or dragged stops where the other
  values leave no more room. Choosing a paper always works: if it is too
  small for the rest, the margins shrink in proportion, and only if that
  isn't enough the text size and line spacing do, together. Values out of
  range in the file are mended by the same rule when read.
- Paper sizes are offered by name (B-format, A5, A4, Letter) and as Custom,
  with width and height.

## What the reader sees

### Choosing a document's preset

A submenu, `Typeset as`, in the application menu and in the right-click
menu on a page, for EPUB and markdown only:

    Typeset as ▸  Pocketbook
                  A4            ✓
                  My A4
                  ─────────────
                  Edit presets…

The document is laid out again in the background. The old pages stay until
the new ones are ready, and the place in the text is kept. Choosing
another preset meanwhile gives up the one on its way.

The place is the text that was in view before the first change. It is held
until the reader moves, so several changes in a row, or a change and back,
don't walk the reader backwards a page at a time. It is held only while the
document is open.

### The Typesetting page

Opened by `Edit presets…`, which the application menu also has beside
`Settings…`, whatever the document is. On macOS the native menu bar has it
too; the `Typeset as` submenu is only in noido's own menus.

    ┌ Typesetting ──────────────────────────────────┐
    │ Pocketbook        Name     [My A4           ] │
    │ A4                Paper    [A4 ▾] 210 × 297 mm│
    │ My A4  ●          Margins  top 30   bottom 35 │
    │                            left 40  right 40  │
    │                   Text     [Libron ▾]         │
    │                   Headings [Libertinus Sans ▾]│
    │                   Code     Monaspace Neon     │
    │                   Size 12 pt   Lines 15 pt    │
    │ [New] [Copy] [Delete]  [Use for this document]│
    │                                               │
    │ New EPUBs: [Pocketbook ▾]  New markdown: [A4 ▾]│
    └───────────────────────────────────────────────┘
    ● used by this document

- It can be moved, and the document behind it isn't dimmed. The document
  can be scrolled and its pages turned with the wheel, the trackpad and the
  scroll bar, to judge a preset on more than one page. Nothing else in it
  answers while the page is open: no shortcuts, selection, notes or
  right-click menu. The window itself can be moved, resized and closed.
  Escape and Close close the page.
- It opens on the preset of the document, or the first one for a PDF.
- A built-in preset shows its values, but they can't be changed; a line
  says to copy it.
- **New** starts from the values of A4, **Copy** from the chosen preset. The
  new one is selected, with its name ready to type over.
- Names are unique: one that is taken gets a number after it. An empty name
  goes back to the last one.
- **Delete** asks first: "Delete “My A4”? Documents that use it go back to
  the default." If it was a default, that default is the built-in one again.
- A change is saved, and seen in documents, when its field is let go or
  left, not while it is dragged or typed. Closing the page saves too.

### Which preset a document gets

- The one chosen for it. The document remembers which preset, not its
  values: changing a preset changes every document that uses it. To
  change one only, copy the preset.
- A document noido hasn't seen gets the default for its format, and keeps
  it. Changing a default changes no document seen before.
- A document from before presets keeps Pocketbook.
- One whose preset is gone gets the default for its format: at once if the
  preset is deleted while the document is open, else as it is next opened.
  Its state goes on naming the lost preset until the reader chooses
  another, in case the file with it comes back. So this one does follow a
  changed default, at once if it is open. The menu and the page mark the
  default as the one in use; choosing it there makes it the document's own.
- To begin with, new EPUBs get Pocketbook and new markdown gets A4.

### Other open windows

Open documents that use a changed preset are laid out again at once, in
every window, those of other noido processes too (Linux and Windows have
one per file). A changed name or default lays nothing out, except in a
document whose preset is gone.

## Storage

**`presets.toml`**, beside `settings.toml`. A file of its own because an
older noido that saves `settings.toml` drops keys it doesn't know.

- `version`, `[defaults]` with `epub` and `markdown`, and a list of
  presets, each with an `id`, a `name` and its values. Built-in presets
  aren't in the file; their ids are `pocketbook` and `a4`.
- The id is made once and never used again, so renaming a preset keeps its
  documents.
- Lengths are in mm, type in pt. A copy of Pocketbook must break its lines
  and pages as Pocketbook does, so values aren't rounded when copied; the
  page shows them rounded.
- Before each save the file is read again and only what the reader changed
  is changed in it, as another process may have saved since. Presets and
  keys this build doesn't know are written back as they were.
- A damaged, unreadable or newer file: the built-in presets are used, the
  page says why, and the file is replaced only when the reader asks. This
  is stricter than `settings.toml`, which is written afresh when damaged:
  presets are work the reader would miss. It is written atomically.

**The document's state** gets a key with the preset's id. An older noido
keeps it as a key it doesn't know. An id that doesn't resolve is written
back unchanged.

## In the code

- `noido-core`: the preset as plain data, its limits, the built-in two, and
  which preset a document gets.
- `noido-settings`: `presets.toml`.
- `noido-state`: the document's key.
- `noido-typeset`: a style made from a preset replaces the constants. The
  engine is made with one, and a book belongs to its style.
- `noido-macos`: `Edit presets…` in the menu bar.
- `gui-egui`: the page, the menus, and laying out again. That goes the way
  a reload of a changed file goes, but with the same bytes and a new
  style, and it must not count as a change of the document: highlights
  aren't searched for again, Undo stays, and the file's key is the same.
  A later reload of the file uses the new style. Unlike a reload, which
  keeps the page number, it finds the place by its text (`View::reflow`).
- **The layout key** names every value that moves text. Pocketbook's is the
  string it is today; a preset's name isn't in it.

## Testing

Test-first, with `fixtures/` only.

- Typeset: Pocketbook gives the same pages, glyph places and layout key as
  before the change; a style at twice the size on twice the paper gives the
  same line breaks; each font on offer is the one used; text stays within
  the margins at the limits; the locations guarantee holds for A4.
- Core and settings: limits, unique names, which preset a document gets in
  each case above; round trip; unknown keys and presets kept; two writers;
  a damaged and a newer file.
- State: the key survives a save, an older entry reads as Pocketbook, an id
  that doesn't resolve is kept.
- Harness: choosing a preset keeps the place, highlights and Undo; A4 and
  back, several times, ends where it began; scrolling between two changes
  moves the held place; the last
  of two quick choices wins; a changed preset reaches another window; a
  built-in one can't be changed; deleting one in use; the submenu isn't
  there for a PDF.

By hand: both presets on a long novel and a markdown file, on a big screen;
A4 beside a LaTeX PDF; each font.

## Left to the builder

Type and function names, the form of the ids and the layout key, how other
processes notice a changed `presets.toml`, and the page's exact spacing.
