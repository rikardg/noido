# Pages rendered ahead at the scale they will have

Date: 2026-12-23. Issue #149.

## Why

In paged mode with fit page, each spread gets a scale of its own. The
pages rendered ahead (the spreads around the reader, those of the next
and previous search hit, and the places Back and Forward go to) are
rendered at the scale of the spread on screen. In a document of mixed
page sizes each of them is rendered again when the reader gets there,
and the page just left is rendered again at the new spread's scale, for
nothing.

## Changes

1. **A page off screen in paged mode is rendered at the scale its own
   spread will be shown at.** A flip or a step to a hit then needs no
   second render, and neither does the page left behind.
2. **That scale comes from the code that lays a spread out**, asked about
   another spread than the one shown: the same fit, in the room the same
   scroll bars leave.
3. **The memory budget counts each page at its own scale.** The number
   of spreads kept follows from what they will really take.
4. **A document is cheap to render only if each spread that could be kept
   is**, in paged mode. A cheap document keeps no more than the spreads
   beside the reader's, and today the reader's spread alone decides: a
   small page among large ones would throw their renders away, and they
   would be rendered again a flip later.

## Case by case

- **Fit page:** each spread's own fit, one page or two, with the gap and
  the empty half of a page alone in its spread.
- **Fit width:** one scale for the document, that of its widest spread,
  so nothing changes with bars that take no room. With solid bars a
  spread taller than the window has a bar and is a little smaller than
  one that fits; each is rendered ahead with the bar it will have.
- **Turned pages and scale to fit:** the layout has the pages as they
  are shown, so their fit is the turned page's.
- **A manual zoom:** one scale for every spread, unchanged.
- **Continuous mode:** one scale for the whole column, unchanged.
- **A window being resized:** the pages rendered ahead follow as they do
  today: a page is asked for again once the scale it will have is more
  than 2 percent off the one it was asked for at, and a newer request
  replaces one still waiting. The number of renders per step is at most
  what it was.
- **The memory limits:** unchanged. In fit page no spread takes more
  than the window has pixels, whatever its pages' size. Until now a
  large page beside a small one was rendered at the small one's scale,
  and could take many times that.
- **The pagelet's page** keeps the scale of its panel, or the page's on
  screen if that is larger, as today.
- **Back and Forward** keep the zoom mode, so in paged mode the spread
  they go to has its own scale, like the others.

## Approaches

- **Ask the view for another spread's scale (chosen).** The fit already
  takes the spread as an argument; only the scroll bars' room has to be
  worked out for it too.
- Render ahead only pages of the same size as the one shown: no wasted
  render, but a wait at every change of size.
- Keep renders at two scales for a page: more memory, and the first
  render is still wasted.

## Cost

The scales are worked out once a frame for each spread that is asked
about: at most the spreads kept and the few beyond them, and only in
paged mode with a fit. The widest spread, which takes a pass over every
page, is looked for once a frame for each room, not once a spread.

## Tests

- **Core:** the scale given for a spread is the one the view has once it
  goes there, for fit page, fit width and a manual zoom, one and two
  pages, odd pages left and right, a turned page, solid bars and none,
  and after a resize; in continuous mode it is the view's own.
- **Harness, counting renders by page and scale:** a flip forwards and
  back and a step between two hits render nothing at a second scale; the
  same with two pages, a turned page and solid bars; after a resize each
  page is rendered at its new scale before the flip; the budget keeps
  more spreads where the neighbours are small on screen.
