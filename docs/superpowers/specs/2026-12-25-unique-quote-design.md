# A quote found only once needs less around it

Date: 2026-12-25 · Status: agreed 2026-12-25 · Adds to "Finding a
highlight's text again" in `2026-11-15-unified-locations-design.md`

## The problem

After a rebuild, a highlight moves to where its quote is found only if
the neighbours on one side agree in full: all 32 characters or so. Found
by hand, with a LaTeX document:

- before: "… by its usual delay. 4 4. Conclusion **The pilots were right
  and the tables were wrong.** A correction that lives only in …"
- after: a page was added in front, so the page number above the heading
  went from 4 to 5, and a new sentence follows the quote.

Both sides differ somewhere, so the highlight was orphaned. Yet its text
is there word for word, once, and "4. Conclusion" is still right before
it.

## The rule

A match that isn't sure by the rule there is may be taken all the same,
when all of these hold:

- It is a highlight's. A spot has no text of its own: its neighbours are
  all there is to go by.
- The quote has at least **20 letters and digits**, after search folding.
  Not words, as some scripts have no spaces; and not characters, so that
  a row of dots or a rule doesn't count as long. A Korean syllable is one
  letter, though folding takes it apart into two or three.
- It is found **exactly once** in the whole document. Matches are counted
  as they are found, whatever their neighbours: with other case, over a
  page break, and overlapping each other (in "ha ha ha", "ha ha" is
  there twice).
- **Neither half of it is anywhere else.** The highlighted copy may still
  be there but not word for word: with a word edited, or cut by a page
  number. Then one half of it mostly still is as it was, and the
  highlight must not go to another copy. The quote is cut at the space
  nearest its middle, by letters and digits. Where that leaves less than
  a quarter of them on one side, or there is no space (Chinese, code), it
  is cut in the middle, as a short piece is found anywhere. The halves
  are looked for without accents. Those inside the match itself don't
  count.
- **At least 8 letters and digits** agree on one side, counted from the
  quote outwards up to the first difference. The two sides are not added
  up: a few letters on each are easily chance.
- Every page was read. A page that wasn't may have another match, so
  then both sides must agree in full, as before.

Everything else is as it was. Short quotes and repeated ones need one
side in full. No highlight moves onto a span that another one keeps, and
twins move together. Where several want one span, one that is sure comes
before one taken by this rule, even if the latter has more neighbours
that agree; then the most neighbours, then the nearest.

A highlight that moved takes a new quote, so it is sure again next time.
One that was orphaned earlier comes back by this rule too, the next time
the document changes.

The text thread remembers what is nowhere in the text, and doesn't look
for it again. A highlight that this rule would take, but whose place
another one has, is not among those: the place may become free.

It costs no more reading. During the walk there is, the matches are
counted, and it is kept from where to where halves of the quote were
seen; both are settled at its end. Only long quotes have halves to look
for.

## The risk

A sentence stood twice, with similar neighbours, and the highlighted
copy was deleted. The other copy is now the only one, and the highlight
moves there if 8 letters beside it happen to be the same, as under a
heading that is repeated ("Summary of results"). It then takes a new
quote, and putting the first copy back doesn't return it. The old rule
had the same risk with 32 characters. It is taken because a sentence of
some length is seldom repeated, while page numbers and edits beside a
highlight are in most rebuilds.

The highlight can also still go to another copy when the highlighted one
is there but is edited, or cut, in both halves. This is likeliest for a
heading, which the contents page has too, often after the same words: the
heading in the text is deleted, or reworded in both halves, and the
highlight goes to the contents page.

A match may run on to the next page, and further only if a highlight that
is looked for ran over more pages before. A copy cut by a page without
text, as one with only a figure, isn't seen then: it isn't counted, and a
highlight doesn't move to it. Its halves are seen, unless both are cut.

The half rule hides some highlights that could have moved: half of a
quote just long enough is two or three words, which may well be
elsewhere. That is the better mistake, as a hidden highlight keeps its
quote.

A hidden highlight can come back later onto a place that another highlight
has freed, by being moved or deleted.

## Tests

In core: the case above; one letter under each limit; a repeated quote,
also when the matches overlap or one is over a page break; neighbours
agreeing on either side alone; the highlighted copy cut by a page number,
broken at its own hyphen, with one word edited, as a heading whose first
line is edited, and over a page without text; quotes without spaces; a
match over a page break, wherever it is cut; Korean; a page not read; a
sure and an unsure highlight on one span, and a span that is kept; an
orphan coming back.
Through the text thread: the case above, and a place that becomes free.
