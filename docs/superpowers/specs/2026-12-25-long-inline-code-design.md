# Long inline code and other text that can't be broken

Date: 2026-12-25. Issue #441.

## Why

In EPUB and markdown a line with long inline code can run past the right
margin and off the paper, and the lines beside it are stretched wide.

The line breaker tries three limits for how far spaces may stretch. When
none works, its last pass takes any lines, too long ones too. In
Pocketbook's preset a word that leaves the line before it with a single
word ends there: such a line has no space to stretch, so it counts as
worse than one that is too long. Other presets may set a short line
instead, so they have no lines that are too long, but stretched ones.

Inline code makes this common. It isn't hyphenated, and breaks only at
its spaces and after a `-`. Code wider than the whole line breaks at any
character, wherever the line happens to end.

## What changes

The lines are found as now first. Only where they turn out badly is the
paragraph broken again, so all that is set well keeps its breaks.

**Where inline code may break.** Without a hyphen, after `/ . , ; : = ? &
| _ @ +`, or a run of one of them (`::`, `//`), if:

- what is before it isn't a start: `./x`, `--flag`, `.config` and
  `__init__` keep their first signs, and `!=`, `=>`, `->` and `=~` stay
  whole;
- a letter, a digit, or a sign that starts something is next; so never
  before closing punctuation;
- it isn't between two digits (`1.5`, `12:30`), for `. , :`;
- two letters or digits at least are on each side of it in the word;
- after a `.`, a name of six characters or more is next, so that a file
  keeps its extension.

Before a `\`, as it may start an escape (`\s`), unless a quote is before it;
but after it in a word with a Windows path that has its drive
(`C:\Users\name`).

A break after `.`, `_`, `+` or `@` costs more than one after the others, so
that a path breaks at its `/` where it can. A `-` works as before, after
which any text may break.

**When they are used.** The paragraph has inline code, and with the usual
breaks a line

- is too long, or
- is stretched past the first limit, to spaces twice their width, or
- breaks inside code at just any character.

The new lines are taken if they are better: less text past the margin, then
less stretch past that limit and fewer such breaks, one of which counts as
several stretched or short lines. In ragged text (cells, headings) nothing
is stretched, so there only the other two count.

**A line may be short.** In a paragraph broken again, in every preset, a line
is stretched while none of its gaps gets wider than 1.4 times the text size,
and left short otherwise; narrower gaps read better than a short line. A
line with spaces only in code is never stretched. A space in the code font is
wider than one in the text. It stretches only once those in the text are half
as wide again, and by as much as they do where the gaps get wide. The same
goes for lines kept from the usual breaks, where the new ones were no better
and one of them has a wider gap.

**Text without code** is broken again where a line is too long, with short
lines too. A word wider than the line breaks at any character, as before, and
now also where only a hyphen could go. Every line then fits, unless a single
character is wider than the measure.

A break is between the shaper's clusters, which are grapheme clusters or
ligatures of them.

**Copying, search, highlights, links.** A break in a word has the mark that
breaks inside long words have already: a soft hyphen of no width that
nothing is drawn for, which copying, search and quotes drop. A line of
inline code that ends after its own `-` gets it too: after `x1-` a space
was copied. A line that ends before a no-break space has no mark: it would
be copied, as the next line starts with a space. The mark has no place in
the source, so highlights and links are as over any other line's end. Lines
are broken in the order of the text, so right-to-left text needs nothing of
its own.

## What stays

- Text without inline code whose lines all fit, and all code whose lines
  are good: the same breaks, to the same positions.
- Code blocks, which wrap at any character.
- How wide a table's columns are made. A column still asks for room for
  its longest code; code breaks at its signs when it doesn't get it.

## The layout key

A document where a paragraph was broken again gets `code-breaks` in its key,
and the place saved in it is found by its text once. Others keep theirs.

## Speed

A paragraph that is set well costs one look at its lines. Another is
broken once more, and where code may break is found in one pass over it.
Tests count the breaker's steps.

## Tests

- Code after a short word, in every preset and at many widths: no line
  ends past the margin, and none breaks in a bad place.
- The places in code: a table of words and where they break.
- Prose with a URL, a long word in a narrow cell and in a narrow preset,
  and clusters of several characters: nothing past the margin, no cluster
  is split.
- Copying and searching over each kind of break give the source; a
  highlight's quote is the same in each preset; a link has an area on
  both lines; also in Hebrew.
- The steps grow with the paragraph's length.
- By hand: every EPUB and markdown sample laid out before and after, in
  three presets, and compared line by line.
