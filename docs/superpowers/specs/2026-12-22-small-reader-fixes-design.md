# Small reader fixes

Five small things from the review backlog (#285, #167, #39, #157, #45),
one found in review, and two tests that fail now and then.

## Back only has places to go back to

A jump that leaves the view where it was adds no Back entry, and keeps
Forward: nothing was left. This holds for every jump that adds one: a
search hit, a thumbnail, a link, an outline entry, Home and End, a page or
named place asked for from outside. One rule says whether a jump moved,
`View::moves` in noido-core: to another spread or scale, or by more than
half a point. It looks at the view, not at the place it shows:

- egui rounds the size of the pages to 1/32 point, so at the end of the
  document it hands back an offset a little off the one asked for.
- In text that reflows a place is the first character in view, and pages
  of pictures one after the other share it.

So that Back returns to the right one of those pages, an entry keeps the
point at the centre of the view beside its place, for as long as the
characters stay on the pages they were on. It isn't saved: after a restart
or a new layout of the text Back goes to the place, which for pictures is
the first of them.

The centre may be beside its page: next to a short page of a spread, or in
the gap below. There it says where the reader was on what is around the
page, so it is exact only while the page's row is as it was: the same
arrangement, the same pages side by side, of the same sizes. In another
row Back goes to the nearest point of the page. That the centre would
still be on its page is not enough: beside another neighbour, or one that
was turned, it is a height the reader never was at.

An entry that would move nothing is passed over for the one before it, so
a press of Back or Forward does nothing only when no entry moves the view.
Then the history stays as it was: with every page in view nothing moves,
and zoomed in again the entries are places to go to. For the same reason
an entry passed over is not dropped but goes to the other side, between
the place gone to and the one left, so Forward comes by it on the way
back. Only one that is the very place left is dropped, since that place
takes its position.

A jump that moves nothing also leaves the screen edge's line and a link's
flash: they still mark the page shown. A followed link flashes its target
either way.

- A click on the current page's thumbnail from the middle of the page
  goes to its top and adds its entry; a second click adds none.
- A search counts as one jump. It is the first hit that moves the view
  that adds the entry, so hits already in view don't use it up.

## Shift+click on a page whose text hasn't arrived

`Selection::extend_to` moves the end nearer to the click. For a click
still waiting for its page's text it compares pages, which are known: the
same rule as between placed ends on different pages. When the click and
both ends are on one page, nothing says which is nearer, and the focus
moves, as today.

## The results list shows from the first letter

The Search tab shows as soon as the field has text that isn't blank, not
0.2 s later when the search starts. Until then it says what the search
says at its start, "Searching… page 0 of N", so neither "No search" nor
"No matches" flashes by and the line doesn't move. If the text is deleted
(or made blank) before the search starts, the tab before returns at once.
A later letter changes nothing: the old query's results stay until the
new one starts.

## Open… on macOS starts where the panel was last

⌘O from the menu bar gives the panel no directory, so AppKit opens it
where it was last. The in-window Open… gives it the document's folder. On
macOS it gives none either. Elsewhere it stays the document's folder.

## A note's card keeps its place unless it was moved

A press on a card's header is a drag from the start, and letting go saved
where the card was, moved or not: one press, and a card placed
automatically was kept there for good. Letting go now saves a place only
if the drag left the card somewhere else than where it stood, by more than
a tenth of a point.

- A drag that comes back to where it began saves nothing.
- Nor does one against the edge of the view that already holds the card.
  Along the edge it moves, and is saved where it was put.
- A card moved before keeps the place it was given, also when it is
  pressed while the view has no room for it there.
- The same goes for the size and the grip in the corner: a size is saved
  only if the drag left the card another size than it had, so a press on
  the grip leaves a card fitting its text, or at the size it was given.
- A drag changes, and saves, only the axis it went along. A card that fits
  its text can be lower than the least height a card is resized to: it
  keeps its height in a sideways drag, wobble included, until the grip is
  dragged past that height. The state file keeps a width and a height or
  neither, so the height such a card is shown at is saved with its width.

## Two tests that fail under load

`a_click_after_a_fling_across_pages_that_fit_follows_a_link` and
`a_click_that_stops_a_glide_follows_no_link` run a fixed number of frames
and then click a link that the links thread may not have read yet. They
wait for the pages' links before the fling: waiting after it would let the
glide run out. The wait's deadline only guards against a hang. With the
links known, no link followed means that the click was held back.
