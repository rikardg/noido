# Figure captions: keep a caption with its figure (E5)

## Why

A caption is read as an ordinary paragraph, so a figure at the foot of a
page can leave its caption at the head of the next, or move on and leave
its caption behind. A figure and its caption belong on one page. This is
also the unit a later float placement (E6) would move.

## What books do

None of the test books uses `<figcaption>`. The ones with captions put
the image and its caption in sibling paragraphs, the caption known only
by its class (`caption`, `caption1`, `captiona`):

```html
<p class="image"><img src="images/f0187-01.jpg"/></p>
<p class="caption"><strong><em>Seven of the dozen …</em></strong></p>
```

EPUB 3's own form is `<figure><img/><figcaption>…</figcaption></figure>`,
with the caption before or after the image.

## Goals

- **The reader marks captions.** A new block kind, `Caption(Text)`, for
  a paragraph inside `<figcaption>` (its loose text or its `<p>`s) or a
  `<p>` with a class starting with `caption` (any case; not
  `nocaption`). Markdown makes none.
- **The typesetter decides.** A run of caption blocks directly before or
  after a figure, in the same part, is that figure's caption. Anything
  else marked as one is an ordinary body paragraph: a caption with no
  figure next to it (a table's caption, an image still a stand-in), and
  a caption run longer than half the text block (15 lines), taken to be
  mislabelled. A run touching two figures belongs to the one before it.
  A run before a figure that starts a page (a chapter's opening image)
  is left behind as paragraphs: the page break comes between them.
- **Pages: a figure keeps its caption.** A figure and its caption are
  never split by a page break: the "keep with what follows" rule headings
  have now is widened to them. A caption after its figure: the figure
  keeps all of it. A caption before its figure: it keeps the figure.
  A heading in front keeps the whole group. A caption is not split.
- **Shrinking:** a figure with a caption is shrunk further (aspect kept)
  so that it, the space around it and its caption fit the text block.
  Since a caption is at most half the block, the figure keeps at least
  half of it, less that space.
- **No styling:** a caption is set as a body paragraph is, never
  indented (house style is E2). It keeps its source map; selection, search and highlights work in
  it as in any paragraph.

## Non-goals

- Caption styling (smaller, centred, italic): E2.
- Floating a figure past text to fill the gap it leaves (E6).
- Captions in markdown, and `<caption>` of tables.

## Approaches

- **A new block kind, marked by the reader** (chosen): the class and
  `<figcaption>` are only known while reading the XHTML; the reader drops
  both today. Two places read paragraphs, so the new kind is cheap.
- **A flag on `Paragraph`:** the same information, but every match on a
  paragraph must then remember to look at it.
- **The reader builds figure-with-caption blocks:** whether an image is
  a figure is decided by the typesetter (its size, whether it stands
  alone), so the reader can't know which images to group.

## Tests

- reader: `<figcaption>` text (loose and in `<p>`), before and after the
  image, and `<p class="Caption1">` become `Caption`; `<p class="image">`
  does not;
- a figure at a page's foot moves to the next page with its caption;
- a caption before its figure moves with it;
- a heading, a figure and its caption stay together;
- a caption with no figure next to it, and one longer than 15 lines, are
  body paragraphs and paginate as such;
- a figure as tall as the text block is shrunk so its caption fits below
  it on the same page.
