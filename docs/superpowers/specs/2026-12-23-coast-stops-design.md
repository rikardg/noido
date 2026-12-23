# A coast stops where noido moves what is coasting

The last two items of #294. Builds on the drag to pan
(`2026-10-25-drag-pan-design.md`): a glide of the pages stops where noido
moves them itself (a key, a jump, a zoom).

## The sidebar's glide

Let go of while moving, a sidebar list glides on. When noido moves the
list during that, to follow the current page, outline entry, pin or match,
egui kept the speed and the list drifted on from the new place. The glide
now stops there, in all four lists. A change of page that leaves the list
where it is stops nothing.

## The trackpad's coast on macOS

There a flick on the trackpad goes on as wheel events that the system
sends (`MouseWheelSource::Momentum`), not as egui's glide, so nothing
stopped it: after a zoom or a jump the pages drifted on in the new place.

- When noido moves the list or the pages that the pointer is over, the
  rest of that coast is dropped, from that frame on. It neither scrolls nor
  zooms.
- The next coast counts again: the first wheel event that isn't momentum,
  or that starts or ends a gesture, ends the drop. Fingers on the trackpad
  are never ignored.
- Only the part under the pointer is concerned, as that is the one that
  coasts: a sidebar that follows the page leaves a coast of the pages
  alone, and a jump leaves a coast of the sidebar alone.
- A move that the coast itself makes doesn't end it: scrolling the pages
  through a note's card, and zooming with Cmd held.

Other systems send no such events; nothing changes there.

## Tests

In the window's harness, with momentum events made by hand: a key, a zoom
and a jump during a coast; a new flick after it; a coast through a card,
one that zooms, one over the pages while the sidebar follows; each sidebar
list moved during a glide, and during a coast. How it feels takes a real
trackpad.
