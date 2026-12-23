# Search: Back after a thumbnail, steps, and pages that can't be read

Two items of #157 and one of #371. Builds on search
(`2026-10-25-search-ui-design.md`), Back
(`2026-12-22-small-reader-fixes-design.md`) and the search without text
(`2026-12-23-no-text-design.md`).

## Back stops where a jump went in the middle of a search

A search counts as one jump: the first hit that moves the view adds the
Back entry, and stepping on from hit to hit adds none. A thumbnail, a link,
an outline entry or a place asked for from outside ends that jump: the
reader went somewhere themselves. The next hit that moves the view is then
a jump of its own and adds an entry, so Back returns to the page the
thumbnail opened, and Back again to where the reader was before it.

A click that moves nothing ends nothing, as it adds no entry.

## Next and previous go on from the current hit

Moved a little by the reader, the view made next and previous go by what
it shows: they could pick the same hit again, or one already passed. On a
page with columns, next at the foot of the left one passed over the hits
at the head of the right one, which are higher up but still to come.

**While any of the current hit's first line is in view, next and previous
go on from it**, to the hit after or before it in the text. That holds
across columns, and across pages side by side.

This narrows the rule of the search design, that next goes to the first
visible hit and previous to the last. That still holds when the current hit
is out of view: next goes to the first hit whose top is below the view's
top edge, and previous to the last whose top is above its bottom edge.

## A search that couldn't read every page says so

While the file can't be read, as when a share has gone away, a page's text
counts as empty, and the search found less without saying so. A finished
search now says it: "Some pages couldn't be read". A reload searches again
with a new text thread, and forgets it.

- **The results list:** the sentence is the status line, above the hits
  that were found, and in place of "No matches" when there are none.
- **Beside the search field**, when there are hits: the total gets the "+"
  it has when a search is cut short, "3 of 41+", as there may be more.
  Where there is room, and the results list doesn't show the sentence, it
  is "3 of 41+ (some pages couldn't be read)".
- With no hits: the sentence where there is room, else "Incomplete".
- As with "No text", the short form has the long one as its tooltip and as
  its name for a screen reader.

While the search is under way it shows its progress as before. "This
document has no text to search" is already said only when every page was
read. The sentence is the same for one page and for all of them, and for a
page that is broken in the file: noido can't tell that from an outage.

## Tests

- The text thread: a page that fails, before and during the search; none.
- The window: Back after a thumbnail, and after one that moved nothing;
  next and previous after a nudge, from column to column and between
  pages side by side; by height with the current hit out of view, also
  past a header drawn last; the sentence in both places, narrow and wide,
  with and without hits, after a reload.

## Not done

**Going by the reader's column when the current hit is out of view.** It
was built and taken out again. The order of the text is the order the PDF
draws it in, so a header, footer or margin note drawn out of its place is
"still to come" for ever, and next or previous returns to it each time. A
wide header drawn before the left column becomes a part of that column, and
hits in the right one are then passed over. So with the current hit out of
view, next can still pass over the head of the right column.
