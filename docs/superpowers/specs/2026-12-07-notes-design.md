# Notes: highlight notes, text notes and point notes

Date: 2026-12-07. Worked out with the user in conversation. Continues the
annotations project (`2026-11-04-annotations-design.md`); this design
replaces that plan's "point notes" and its step 3 for notes, and leaves
regions, tags and the right sidebar (#173) for later.

## Intent and why

The reader can highlight text, but can't write anything down. Notes are
the reader's own words attached to a place in the document: what they
think of a passage, a reminder, a link to another article. They are read
while reading, next to what they are about, so how they are shown on the
page is the heart of this design. Finding notes again from a list (the
right sidebar) is a separate, later piece.

## Terms

- **Note**: the general word.
- **Highlight note**: a note on a highlight.
- **Text note**: a note at one spot in the text, between two characters,
  with no range.
- **Point note**: a note at an x,y spot on an image or a page.

## Goals

### Making notes

- **Highlight note**: the selection bar gets a **Note** button after the
  colour swatches.
  - On a selected highlight: opens its note card for writing, creating
    the note if it has none.
  - On a fresh text selection: makes a highlight in the colour last used
    in this session (yellow before any) and opens its note card for
    writing. *(Our call: the user asked for a note option on the bar; one
    click giving highlight and note together is what that bar does for
    colours.)*
- **Text and point notes**: an **Add note** action (title-bar menu,
  key `N`) starts a one-shot placing mode. The cursor changes; the next
  plain click on a page places the note and opens its card for writing;
  `Esc`, or a click off the pages, cancels. The right-click page menu
  offers **Add note here**, which places it at the click directly (so
  that menu keeps the click point, not only the page). *(Our call: the
  page menu is the right-click menu, so "Add note" there would mean
  right-click, choose, click again.)*
- **What's under the click decides the kind**:
  - On text (within a line's box, or nearer a word than a threshold):
    a text note at the nearest gap between characters.
  - On an image in typeset text (EPUB, Markdown): a point note on that
    image.
  - Otherwise on a fixed page (PDF, comic): a point note on the page.
  - Otherwise on a typeset page (blank space, no image): a text note at
    the nearest gap. Page coordinates mean nothing after a reflow.
  - In step 1, before point notes exist: a click that would make a point
    note snaps to the nearest gap on that page if it has text, and is
    ignored (placing mode stays on) if it has none, as on a comic.
- A persistent note tool (placing several in a row) is not part of this;
  maybe later.

### Showing notes

- **Icons, always.** Every placed note has a small icon at its anchor,
  drawn faint enough not to hide the text (look and opacity tuned by
  hand), at a constant size on screen whatever the zoom:
  - highlight note: at the end of its highlight, at the top of the last
    line;
  - text note: at its spot, sitting above the line;
  - point note: on its point.
- **Peek**: hovering an icon opens the note's card hanging from the icon.
  It closes when the pointer leaves, after a short grace time that lets
  the pointer move from icon into card (so a long note can be scrolled).
  A peek card **can be resized but not moved**; the size is kept per note.
- **Open**: clicking the icon or the peek card opens the card. An open
  card stays until closed (its × or `Esc` with the card focused, or a
  second click on the icon). After that click there is no peek until the
  pointer has left the icon. The card can be **moved and resized**. Once moved
  away from its icon a thin line joins card and icon. Its offset is kept
  per note, relative to the icon.
- **Cards scroll with the page.** Their place is in document terms (the
  icon's position plus the offset), so they move with the text, unlike
  the pagelet, which belongs to the screen.
- Cards are at most a set size by default (about 280 × 200 points) and
  scroll inside when the note is longer.
- **Colour**: a highlight note's card is framed in its highlight's
  colour. A text or point note has a neutral frame, unless the reader
  gives it a colour from the card's bar. Hovering a card brightens its
  icon, so a card in the margin can be matched to its spot.

### The card

```
 ┌─ ● ● ● ● ●   🗑  × ─┐
 │ Magic checks: roll  │
 │ d20 + INT, see p.42 │
 └─────────────────────┘
```

- A header bar: the five colour swatches (current one ringed; on a
  highlight note they recolour the highlight), delete, close.
- Below: the note's text, multi-line, plain, stored as Markdown and shown
  as written. A click in the text starts editing (and opens the card if
  it was a peek).
- **Delete** removes the note. On a highlight note the highlight stays;
  deleting the highlight itself (from its bar, or `Backspace`) takes its
  note with it.
- **An empty note goes away**: when editing ends with no text, the note
  is removed (a highlight keeps its highlight). Cancelling a new note is
  just leaving it empty.

### Notes in the margin

- When the wallpaper beside a page is wide enough for a card (about 160
  points, tuned by hand), the notes of that page's visible part are shown
  there as open cards, in reading order, each as near its icon's height
  as it can be, stacked downward when they would overlap, each joined to
  its icon by a thin line.
- The right page of a spread, and a single page, use the right margin;
  the left page of a spread uses the left margin.
- Icons stay on the page; the margin only adds the cards.
- **A toggle**, *Notes in margin* (in `view_entries()`, so in the
  title-bar menu and the page menu alike; key `Shift+N`), turns margin
  cards off, kept in the settings.
- **Open and margin cards** *(our call)*: which cards are open is a
  per-session set. With the margin on and room beside the page, a note
  whose card isn't open is shown in the margin stack; an open card is
  drawn at its offset (or at its icon, if never moved) and is left out of
  the stack. A margin card has no ×: the toggle is what hides them.
  Clicking a margin card opens it, which takes it out of the stack. A
  stored offset only matters once a card is opened. Whether icons
  can be hidden as well is left until the user has tried it.

### Undo

- One history for highlights and notes: adding, recolouring, resizing,
  deleting highlights; adding, editing, moving and deleting notes.
- Typing in a card uses egui's own undo inside the field (`Mod+Z` goes to
  the focused field already). When editing ends, a changed text is one
  step in the document's history.
- Moving or resizing a card is a step of its own. *(Our call: cheap with
  snapshots, and an accidental drag can be taken back. The user isn't
  sure: built this way, to be revisited once tried.)*

## Non-goals

- Tags, regions, the right sidebar, export (#231), searching note text.
- Rendering the note's Markdown.
- Hiding icons (until tried by hand).
- A persistent note tool.
- Re-anchoring by quote after the text changes (#224) beyond what
  highlights already do.
- Saving which cards are open across launches, for now. *(Our call:
  reopening with cards scattered over the page could surprise; size and
  offset are kept. The user may want it: revisit once tried.)*

## Anti-goals

- Losing a note without a trace: a note that can't be placed is kept,
  marked orphaned, and not drawn, like a highlight (the sidebar will list
  them).
- Notes that depend on zoom or layout: anchors are text locations, image
  fractions or page points.
- A card that drifts away when glanced at, or vanishes from under the
  pointer while being read or written in.
- Zooming changing what a note *is*: notes are icons plus cards at every
  zoom; the margin only shows more.

## Approaches

The data model, chosen by the user:

- **A. Note text as a field on a highlight, plus a separate list for text
  and point notes.** Deleting a highlight takes its note; but notes live
  in two places, with two undo histories for `Mod+Z` to choose from.
- **B. One list of notes; a highlight note refers to its highlight by a
  new id.** Uniform notes, but highlights need ids and every delete and
  undo must keep two lists consistent.
- **C. One list of annotations (chosen).** Each has a target (a range of
  text, a spot in the text, or a point), an optional colour and an
  optional note. A highlight note is a highlight with a note. One undo
  history, one way of finding things again, one list for the sidebar and
  export later; close to the W3C Web Annotation model the annotations
  plan had in mind.

For showing notes the user's first idea was two modes: cards in the
margin when there is room, icons otherwise. Dropped: zooming would make
every note jump between the two. Icons always, with the margin adding
cards, keeps a note the same thing at every zoom. A sidebar widget (like
the thumbnails) was the third idea; it stays a separate, later thing.

## Design

### Model (`noido-core`)

`Highlights` becomes `Annotations`, keeping its snapshot undo and redo
(`UNDO_LIMIT`):

```rust
pub struct Annotation {
    pub target: Target,
    pub colour: Option<HighlightColour>, // always Some for a highlight
    pub note: Option<Note>,
    pub quote: Option<Quote>,
    pub orphaned: bool,
}

pub enum Target {
    /// A highlight: start < end.
    Range { start: Location, end: Location },
    /// A text note: the gap before `at`.
    Spot { at: Location },
    /// A point note on the image drawn as the object character at `at`,
    /// at fractions of its width and height.
    Image { at: Location, x: f32, y: f32 },
    /// A point note on a fixed page, in page points.
    Page { page: usize, x: f32, y: f32 },
}

pub struct Note {
    pub text: String,           // Markdown, as written
    pub size: Option<Vec2>,     // card size in points, if resized
    pub offset: Option<Vec2>,   // card offset from the icon, if moved
}
```

- A `Range` without a note is a plain highlight, as today; everything
  that works on highlights works on `Range` targets.
- `at_point` keeps its shortest-first rule for ranges; an icon hit is
  tested first and wins over highlights and links.
- Anchoring: `Range` as today. `Spot` and `Image` are checked at their
  location against a quote whose `exact` is empty (a spot) or the object
  character (an image), with prefix and suffix around it. Finding them
  again after a change is **new search code** in `anchor.rs`: today's
  walk searches for `exact` and can't take an empty one. It searches for
  the prefix and suffix meeting at a gap (or around an object
  character), ranked by how much of each agrees, with the same
  near-the-old-place preference; prefix and suffix are what tell one
  image from another. `from_items`' `start < end` rule applies to
  `Range` only. `Page` keeps page and point and is never moved; it is
  orphaned only if its page no longer exists.

### Storage (`noido-state`)

- Range annotations go on being written to `[[highlights]]`, which gains
  optional note fields (`note`, `note_width`, `note_height`,
  `note_dx`, `note_dy`). Spots and points go in a new `[[notes]]` table
  with a `kind` (`spot`, `image`, `page`), its location or page and
  point, colour if any, quote, orphaned, and the note fields.
  Older files load unchanged.
- **Older builds lose notes, accepted by the user.** A build from before
  notes reads a newer file and keeps its highlights, but drops the
  `[[notes]]` table and the note fields when it saves the entry back.
  To close this for the future, step 1 makes the state file **keep the
  fields and tables it doesn't know** through a save (a catch-all on
  `Entry` and on each stored row), so only builds older than notes can
  lose them. (A separate notes file per document was the alternative;
  dropped as two files to keep in step.)
- An entry with notes counts as worth keeping, like one with highlights
  or pins.

### Window (`gui-egui`)

- Note icons are painted in the page layer above highlights and below
  the text selection.
- Cards are egui `Area`s placed each frame from the icon's projected
  position plus the offset, clipped to the page view; resizing and
  moving work like the pagelet's grip and drag.
- The card's text field is an egui `TextEdit::multiline`; while it has
  focus the keymap is in `editing` mode, as for the search field.
- Margin layout is a pure function in `noido-core`: given the visible
  notes' icon positions, card heights and the margin rect, it returns
  each card's rect; the frontend only draws it.

## Steps

Each is planned, built and reviewed on its own:

1. **Model, storage, highlight notes and text notes**: `Annotations`,
   the stored note fields and `[[notes]]` table, the bar's Note button,
   Add note (`N`, page menu, right-click), icons, peek, open, edit,
   move, resize, delete, undo.
2. **Point notes**: on PDF and comic pages, and on images in EPUB and
   Markdown.
3. **Margin cards and the toggle.**

## Tests

- **Core**: the target kinds and their anchoring (a spot and an image
  found again after text before them changes; a page point kept); undo
  across highlight and note changes in one history; deleting a
  highlight with a note and undoing it; an emptied note removed; the
  margin layout (stacking, nearest to the icon, left margin for the
  left page, moved cards skipped); the keymap's `N` and `Shift+N`.
- **State**: round-trip of every kind with and without note fields;
  files without notes load as before.
- **Harness**: Note on the bar for a fresh selection and a selected
  highlight; Add note by `N` then a click on text, and cancelled with
  `Esc`; right-click Add note here; hover peek opens and closes after
  the grace time; a click opens; moving and resizing; the card scrolls
  with the page; delete from the card; leaving a new note empty removes
  it; `Mod+Z` inside the field edits text, outside it undoes the edit as
  one step; margin cards appear only with room and the toggle on.

## Left to the builder

The icon's shape, size and opacity; card colours in light and dark
themes; the peek grace time; the margin width threshold and the default
card size; the line's style; the text-or-not threshold for placing; the
cursor in placing mode.
