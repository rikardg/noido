# Highlights whose text has moved, in text that reflows

Date: 2026-12-25 · Issue: #453 · A step towards #224

## The problem

When an EPUB or markdown file is edited, its highlights and notes stay at
the same characters of the source, whatever words are there now. Nothing
shows that they are on the wrong ones.

Decided: until #224 finds them again, a highlight whose text is no longer
at its place is hidden. It is kept and saved, `orphaned`, as one that can't
be found again in a PDF. It is shown again when a version of the file has
its text at that place. One without a quote can't be checked and stays
shown.

## What counts as still there

The quote is read anew at the place, as it was when the highlight was made
(`quote_in_flow`), and the two are compared, after search folding:

- **The words must be the same** (`same_text`, as for PDFs).
- With **20 letters and digits** or more, that is enough: so many don't
  come to stand at the same character by chance. Whatever was edited
  around them, the highlight stays.
- **A shorter one needs a neighbour too**, as another "the" may be there
  now. On one side, the 8 letters and digits nearest to it must agree; or
  all of that side, where the text begins or ends before that, and still
  does. An edit on one side leaves the other as it was. Only a short
  highlight edited close by on both sides, with nothing moved, is hidden
  though it is in place. That is the better mistake: it keeps its quote.
- **A spot** has only neighbours, and follows the rule for short ones.
- A highlight that had no neighbours, or has none now, is all there is of
  the text: its words are enough.

The numbers are those of `2026-12-25-unique-quote-design.md`. PDFs are not
changed: there both sides must agree in full, or the text is looked for.

Text that repeats with a fixed length, as rows of a table, can still put
the same words with the same neighbours at the place. That can't be told
from the quote.

**After a match the quote is read anew**, neighbours and all: they are what
the next version is compared with, so edits on one side now and on the
other later don't add up. The rule is the same both ways round, so the old
text, put back, matches the new quote. Text that doesn't match never
changes a quote.

## Where a highlight ends

A caret at a line's end was kept as the start of the next line's text. The
range then held the markup between, such as the blank line after a
paragraph, and what was written there later came into the highlight, which
was hidden though its own words were the same.

So a highlight that is made or resized ends one past the last character
drawn in it. The space that a line is broken at has no width and is left
out; the text of the page tells. A figure is drawn but has a place only: a
highlight over it ends one past that, but as before where the figure ends a
chapter or the document, or has text right after it. On the page, all of this is the caret
where the end was let go of, or the one before the space.

- Text added right after a highlight is not in it, at a paragraph's, a list
  item's, a cell's, a chapter's or the document's end. A short highlight at
  the very start of the text is still hidden by it: it has no neighbour
  before it that stays.
- **A word that becomes a longer one** ("apple tree", then "apple trees")
  is there still, on the letters it was on. That follows from the rules
  above: its words are the same, and a short one has its neighbours before
  it. Whole words would need a rule of their own, and a highlight may start
  or end inside one.
- Spots stay the gap before a character. PDFs are not changed.
- One saved with the longer range keeps it until it is resized. It is hidden
  if text is added there, kept as any other, and back when that is undone.

## What can't be told

The highlight stays as it is, shown or hidden:

- A page of its own can't be read. If only a page beside it can't, what was
  read may still decide: other words hide it, and words that are enough or
  neighbours that agree keep it. The quote isn't renewed then.
- The runs aren't in source order (#444), on those pages; or anywhere, when
  the place seems to be outside the text.

## The mark

`anchored_in` says which contents the places are for, and so when there is
something to check: at an opening with another mark than the document's
hash, after each reload, and after an Undo or Redo that may bring back a
list from before the change.

The mark becomes the document's hash only when every highlight with a quote
was found in its place. With one hidden, or one that couldn't be checked,
it stays another: the document counts as edited, so a noido with #224 looks
for them. Those without a quote have a mark of their own in the file
already and don't hold the entry's back; that mark says that they were
never looked for.

So a document with a hidden highlight is checked at each opening: on the
text thread, each page around its highlights read once. Nothing is saved if
nothing is new. An unchanged document with none hidden reads nothing, as
today.

## Undo, presets, closing

Hiding moves nothing, so the steps to undo and redo stay, unlike in a PDF
after a rebuild. What was found goes for the same highlights in them, and
after each step the list is checked while there may be old ones. A change of
preset asks again for what the old pages' thread hadn't answered.

**Undo and Redo pass over what can't be seen.** A step is one change of one
highlight, so it can be undone though later ones, of others, are not.

- A step on a hidden highlight is passed over, and so are the earlier ones
  on it: the latest that the reader can see is taken. It stays in the list,
  and can be undone once its highlight is shown again.
- Whether a removed highlight still has its text, or a resized one its old
  text, is only known once it is back and looked for. If not, the step is
  put back, and the next one is taken instead.
- With only such steps left, Undo and Redo do nothing, as with none.
- A new change clears Redo as ever. A hidden highlight and its note are in
  the list itself, so nothing is lost but what the reader saw go.

**Undo and Redo wait for the text.** Which step is the next that can be
seen is only known once the last one's highlight has been looked for. So
while highlights are being looked for, a press waits for the answer, and
those that wait are then carried out in order. With nobody to answer, as
when the text can't be opened, each is carried out at once.

- **A change made before the answer drops the presses that wait.** They
  were made before it and are not to undo it. A note that is being written
  counts as one, also with nothing typed yet: a step would close its card.
  It isn't written into the document for that. A note that was being written
  when Undo was pressed is written first and its field let go of; the press
  still counts.
- If the step's highlight then turns out to be hidden, it is put back as a
  change of its own, the last one there is to undo. What was made in
  between stays, on that highlight too, and no other step is taken instead:
  that would be what was just made. A removal that was undone is a removal
  again, with what was written on it since.
- **What is saved before the answer** has the highlight where it was before
  the step, so closing the window can't leave it hidden. It closes without
  that step, and without the presses that wait.

PDFs take each step as before. The ids that tell highlights apart for this
are not saved.

A hidden highlight is drawn, clicked, listed and noted nowhere, as for
PDFs: all of that goes by `orphaned` already.

## Where it is

`check_in_flow` in `noido-core/src/quote.rs` is the rule, the text thread's
`flow_step` drives it, and `Anchored::unsettled` keeps the mark back. #224
goes on from `FlowCheck::Gone`, and then drops the last.

## Tests

- Core: the rule and its limits, both ways round; a spot; a page that can't
  be read; runs out of order; a place outside the text.
- Highlights made from carets, as a reader makes them, to the ends of
  paragraphs, list items, cells, lines, chapters and the document, and up to
  a figure: text added there leaves them, in every layout. Their own ends on
  the page make the same highlight.
- Text thread: each page is read once for many highlights.
- `gui-egui`, headless, in markdown: an edit under an open window and
  between two runs; text added before; the highlight's own words edited,
  and restored; several of which one moves; a note; Undo and Redo, also at
  random with highlights hidden and shown in between (core); a
  preset change, also before the answer; Undo pressed again, a change, a
  reload, a new layout and a close before the answer; one without a quote;
  no save at a later opening.
