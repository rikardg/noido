# A link to a place in text that reflows

Date: 2026-12-25. Issue #448.

## Why

"Copy link to page" gives `#page=51`. In an EPUB or a markdown file the
page numbers depend on the preset, so the link means another place as soon
as the preset is another. There the link gets the place in the text too.

## The form

`noido:///b/Some%20Book.epub#page=51&at=7.1234`: the part and the character
in it, both from 0, as `Location` has them. The reader sees parts nowhere in
the window; the state file has the same two numbers, and the link agrees
with it. `page` is the page at the time of copying, from 1 as always.

- **Which place**: the first character on the page (`page_start`). A page
  without text has none, and gets a link with only the page.
- **PDFs and comics** keep `#page=N`; an `at` in a link to one is ignored.
- **Reading**: `at` belongs to a `page`; without one it is skipped. The
  last `at` that parses counts, wherever it stands, as for the other
  parameters. Anything but two numbers with a dot between (junk, a negative
  one, one too large) doesn't parse, and the page is used. If the last
  parameter of `page` and `nameddest` is a `nameddest`, that wins as before.
- **An older noido** skips `at`, whatever the order, and goes to the page. A
  copy of its rules stays in the tests, so that the form keeps to them.

## Following it

`Target` gets `Text { page, at }`. It is carried unresolved, as the fragment,
through everything that hands a target on: the launch, a second launch, the
macOS app's socket, a window still loading. It is resolved where the page is
gone to, in `arrive`, against the layout the window has in that frame.

1. If `at` is the first character of page `page` in this layout, it is a
   link to that page: the same view as `#page=` gives. So a link opened in
   the preset it was copied in shows that page, also when its first line
   continues a paragraph, or when pictures on several pages share one
   character.
2. Otherwise, if the text has the place, its line goes to the top of the
   window, as when a place is restored in another preset. In a paged mode
   its page or spread is shown, with the line as near the top as the page
   scrolls.
3. Otherwise (a part that isn't there, a character past the part's end, a
   document that doesn't reflow) the page, at most the last one.

The rest is as for a page: Back returns to the place left, and the page gone
to is the current one. If the document is laid out anew right after, before
the reader has gone anywhere, the linked character is what is kept, not the
first in view: in a paged mode those differ. `View` does so already between
two reflows (`held`); going to a text link sets the same. Any other jump,
page turn or scroll lets go of it, also a jump that moves nothing: the
heading at the top of the page that a link led to is another place than the
link's line at its foot.

On a page the reader has turned, the link's line lands at the height it has
on the unturned page, and the label's heading can be the wrong one. The place
kept over a new layout is off there in the same way, from before this.

Text that was edited can put the link a little off. #3 is the better answer.

Links in a PDF to another file never have this form. The message of a launch
on an open file says "at a place in the text", as the page may be another.

## The Markdown label

`[Some Book, Chapter 7](…)`: the nearest heading in place of the page. It is
the outline's last entry at or before the place; of several at one spot the
innermost. With no heading there, the title alone. A PDF, a comic and a page
without text keep "p. 51".

- **Line breaks** and other white space become one space, control characters
  too. A heading is cut after 80 characters, with "…".
- **Escaped**: `\`, `[` and `]` as before, and now `` ` `` and `<`, as code
  and HTML bind tighter than a link and would swallow its end. This holds for
  the title too, so for the rare PDF with one of them in its name. Also `*`,
  `~` and `_`, which would format the text (`__init__` would be a bold
  "init"), but not a `_` between two letters or digits, as in `snake_case`;
  and an `&` that starts an entity (`&amp;`).
- **The outline not read yet**: the title alone. Just after opening, or after
  a new layout, whose old outline has the headings on the old pages. It takes
  a moment; a label without its chapter beats a copy that comes late, or a
  wrong chapter.
- **Endings left out of the name**: `.pdf`, `.epub`, `.md`, `.markdown` and
  `.txt`, in any case: those the open dialog offers, but `.cbz`, as comics
  stay as they are.

The menu still says "Copy link to page": it is the page one copies from, and
the link shows what is on it.
