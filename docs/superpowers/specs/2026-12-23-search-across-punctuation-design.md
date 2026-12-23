# Search across punctuation between words

Part of #181 (its second item; hit previews and fuzzy search stay there).

"divinity original" finds nothing in "Divinity: Original Sin". The words
stand next to each other, so it should.

## The rule

A space in the query matches any gap in the text: one or more characters,
each of them whitespace or Unicode punctuation (categories P*).

- **Punctuation typed must be there.** "divinity: original" finds
  "Divinity: Original" and not "Divinity Original", as a typed accent must
  be there.
- **Within a word nothing changes.** "dont" doesn't find "don't".
- **Symbols (S*) stay significant.** "x y" doesn't find "x + y", "x = y"
  or "x | y". Unicode decides what is a symbol: the ASCII hyphen, `/`, `*`,
  `&` and the bullet `•` are punctuation; the minus sign `−` is a symbol.
- **The highlight covers the gap**, over a line end too, and so does the
  bold text in the sidebar.

Everything found before is still found.

## What follows from it

- **A gap needs no whitespace.** "well known" finds "well-known", "word
  word" finds "word—word" and "foo bar" finds "foo/bar": an unspaced dash
  is how much English is set, and the reader who types a space can't know.
  So "don t" finds "don't", and "3 14" finds "3.14".
- **Punctuation next to a space in the query.** The space still stands for
  at least one character, and the punctuation comes after or before it. "a
  - b" finds "a - b" and "a, - b", not "a-b" and not "a b". "divinity :
  original" doesn't find "Divinity: Original": nothing stands before the
  colon.
- **Quotes and brackets round a word** are part of the gap: "the cat sat"
  finds "the (cat) sat" and "the “cat” sat".
- **Spaces first and last in the query** are dropped, as before, so a hit
  starts and ends with what was typed and takes in no punctuation outside
  it.
- **Lines, columns and pages** are as before: a line break is whitespace,
  text is searched in the page's reading order, and a hit doesn't run from
  one page to the next.
- **A word broken by a line-end hyphen** is one word, as before: "inter
  preter" doesn't find "inter-" / "preter". A hyphen that belongs to the
  word ("Anglo-" / "Saxon") is punctuation there as on one line.
- **Languages written without spaces.** "你好 世界" finds "你好，世界", as
  the comma is punctuation; "你好世界" doesn't.
- **No limit on a gap's length.** Whitespace never had one, and a contents
  page's leader dots are a gap: "introduction 12" finds "Introduction
  ........ 12". The text on both sides has to match in any case.

## How

Only the reader's search, `PageText::find`, changes. `Joined::find`, which
finds a highlight's quote again after the document changed, keeps matching
a space with whitespace alone: a quote with other punctuation is other
text, and a highlight mustn't move there.

The folded query is cut at its spaces into pieces. A match is the first
piece, then for each further piece a gap and the piece, at the first place
in the gap where it fits. The first place is enough: a piece that could fit
at two places in one gap is punctuation only, so what is skipped by taking
the later one is gap too.

The cost stays linear in the page. A page of dots searched for ". x" would
otherwise read the rest of the dots from each of them. How far each piece
has been looked for in a gap is kept, so a later start in the same gap goes
on from there. The test counts the places compared with the query.

Categories come from `unicode-general-category`, which is in the tree
already (noido-typeset and egui use it); noido-text gains it as a direct
dependency. They are asked of the folded characters, so a full-width comma
counts as a comma.

## Tests

In `noido-text`: the rule and each point above, the rectangles and the bold
text of a hit over punctuation and a line end, quotes still matched as
written, and the count.
