# State entries from a newer noido, and highlights not yet anchored

Date: 2026-12-23. The five items left of #380, from the review of
`2026-12-21-damaged-state-files-design.md`, whose rules hold but for what
is said here.

## 1. A highlight in a colour this build doesn't know

A row whose `colour` is a name this build doesn't have, and that reads in
every other way, is kept as it was read and written back with each save,
like the notes of an unknown kind. That goes for `highlights` and for a
spot note's colour.

It isn't shown, nor is its note. Shown in a neutral colour it could be
recoloured, resized, deleted and moved by the anchoring, and each of those
would need a rule for the colour that can't be named. Kept aside, nothing
this build does can change it. The price is that its place isn't followed
when the document is rebuilt. Its quote goes along, so a noido that knows
the colour can look for it, and section 5 says how that one is told to.

Nothing is lost, so no copy is made for it. A `colour` that is no name at
all (`colour = 3`) is damage, as before: the row is dropped, and the file
copied.

## 2. Fields of the view are read one by one

`zoom`, `scale`, `continuous`, `dual`, `odd_left`, `gapless`, `page`, `x`,
`y`, `anchor_part`, `anchor_char`, `layout`, `sidebar_open`,
`sidebar_width`, `sidebar_tab`, `scale_to_fit`, `pagelet` and `frame`: one
that is missing or can't be read is its default, and the rest of the entry
loads. The defaults are those of a new document with untouched settings:
fit width, continuous, single pages, at the top.

What couldn't be read is written back as it was, for as long as the field
still has the default it was given: a newer noido finds its own zoom again
after this one has only been read in. Once the field has another value,
because the reader chose one, that is what is saved, and the old value
doesn't come back in this session, whatever is chosen later. `page`, `x`
and `y` are one place, and so are the two halves of the anchor and its
layout: they are kept or given up together.

The file is copied to `.damaged` before a save that gives such a value up,
and not before one that writes it back. So the rule that a damaged or
newer file is copied before it is replaced still holds, and only costs a
copy when something goes. `prune` keeps an entry with such a value.

`version`, `path` and `saved` aren't the view's, and refuse the entry as
before; so does a list that isn't a list.

## 3. `prune` and keys at the top

An old entry also stays while it has anything in it that this build
doesn't know: that may be a newer noido's annotations. `window` is the
exception, a key that noido itself wrote until December 2026: it counts as
known, and is no longer written back.

## 4. A load that was given up

The writer remembers one owner for each file, the document that last read
or wrote it. A second document that reads the file, as a load does that
its window has given up on, takes it over, and the first, though it was
given everything in the file, then has it copied when it deletes a
highlight. The same happens when such a load read the file before the
last save, and says so after it.

The writer now remembers each open document that was given a file, with
the hash of the bytes it was given or wrote. Any of them may replace the
file without a copy while it holds those bytes: it knew all that was in
it. One document's claim no longer ends another's, and neither does a read
that fails.

A move goes by the last of them, as before, so that of two documents on
one entry only one takes it away; but by the last that is still open. A
closed document's claim counts only while there is no other.

A claim ends when its document leaves the file. One whose move is refused,
or fails, goes on under its new name, and what the reader deletes there is
deleted there: back on the old contents, it is copied like any other's.
And a file that is moved takes along the claim of the document that moves
it, not those of the documents that stay.

## 5. Highlights not yet looked for in the text at hand

A rebuilt document's entry is moved to its new hash first, and the
highlights are found again after. When the save after that fails, or
noido ends before it, the next start finds the entry by its hash and takes
the places in it for good.

Each entry now says which contents its places are for: `anchored_in`, a
document hash, or nothing (`""`) where that isn't known. A save writes the
new hash only once the text thread has answered. On opening, an entry whose
`anchored_in` isn't the document's hash is treated as an edited document's:
its highlights are checked where they are, those that don't match are
looked for in the whole text, and those from other contents without a quote
are given none.

After a move the mark is never the document's hash, so any change of
contents has the highlights looked for:

- An entry without the key, from before it, is given one by the move: the
  hash it was named for. The file is written again with it under its old
  name, and renamed after. The mark is right under the old name too, so a
  crash between the steps loses nothing. On a full disk the file can't be
  written, and stays where it was: the next start finds it by its path.
  Nothing else in it changes. Where the mark can't be put in as a line of
  its own (a note has one like it, the key is quoted, the file starts with
  a byte order mark), the entry is written anew from its values, all of
  them: only its form changes. A file this build can't read is moved as it
  is.
- A mark that is the hash the entry moves to becomes `""`. An older noido
  leaves the mark alone when it moves the highlights, so back in the
  contents of the mark they need not be where they were in them.

A large file's hash is of samples of it, and doesn't see every change. So a
reload takes the mark away (`""`) whatever the new hash is, and the entry is
saved with that before the answer, even if nothing else changed.

Why a mark, and not a search whenever a quote doesn't match its place: the
mark also covers a highlight that was orphaned and whose text is back, and
one without a quote, which mustn't take one from the new text. And it
costs nothing where nothing was missed: an unchanged document reads the
same pages as today, the ones around its highlights, and a walk of the
whole text comes only after a change, once. That matters for a large file
on a network share, which is mapped and read as it is used.

- An entry without the key that isn't moved goes by the name of its file:
  as today.
- After the answer the entry is saved even if no highlight moved, so the
  next opening is an ordinary one.
- A document without annotations is anchored as it is.
- In text that reflows highlights aren't anchored yet; the mark stays at
  the contents they were made in, or `""` after a reload.
- An older noido keeps the key as one it doesn't know, with its old value.
  The next newer one then checks the highlights once more.

### Highlights without a quote

A highlight gets its quote as it is made or resized, from the text that the
window has; the pages beside a selection's ends are read for that. Where
the window doesn't have all of it, the text thread gives the quote, and
until then the highlight has none.

A quote may only come from the contents that the place is for. So each
highlight without one knows whether that is those at hand; a rebuild makes
it an old place, in the lists to undo and redo too. One with an old place
never gets a quote: not from the search, not with the next highlight that
is made, and not at a later start. Nor does it keep one that is found by its
quote from a place within its own. One made in the text at hand gets its
own whatever else is looked for, also when it is undone and redone or
noido is closed before the answer.

In the file the row says so with an `anchored_in` of its own, where the
entry's mark says something else: the document's hash on one that was made
before the others were looked for, `""` on one with an old place in an
entry that is anchored. It can't be looked for, so the document doesn't
count as edited for it.

### Rows that weren't looked for

The mark speaks for the rows that this build shows. One that it keeps
aside, in a colour or of a kind that it doesn't know, isn't looked for with
them: once the entry's mark is another than the one it was read with, the
row gets that one as an `anchored_in` of its own. It says so only then, and
never in place of one that the row has. A noido that opens an entry with
such a mark on a row with a quote that it does know treats the document as
edited: all are looked for, and are saved without marks of their own. Until
then the entry's mark is `""`.

### Pages that can't be read

The search goes on without a page whose text can't be read, and tells which
ones it missed:

- A highlight that is surely found on a page that was read moves there. If
  the page beside it is a missed one, it keeps the quote it had. While
  pages are missed, it is only sure if its neighbours agree on both sides,
  where it has both; otherwise one side will do. Its own place may be on a
  missed page, and with the quote of a twin it would never be found there.
- One on a missed page keeps its place: its text may well be there still.
  So does one beside a missed page whose own words are where they were, if
  its neighbours are too. Only those that would be on the missed page
  aren't asked for: nor is the rest of a word that the page before it ends
  within, so the hyphen there doesn't count against the highlight.
- The rest is orphaned, as its text isn't where it was. That is undone when
  it is found.

The entry is saved with the hash of the contents searched and with
`unread_pages`, the missed pages counted from 0. With those the document
still counts as edited. The next opening checks the highlights where they
are; if none needs a search, it is done with. Otherwise it tries the missed
pages, and only if one of them can be read now is the whole text searched
again. So a page that is broken for good costs each opening one failed
read. The list means nothing in other contents, and goes with the mark.

### Undo and Redo

A step may bring back a list from before the contents changed, or from
before the search after it answered. While there may be such a list, each
step takes the mark away (`""`) and has the highlights looked for as after
a change. There may be from a reload, or from opening an edited document,
until a search was done with nothing to undo or redo left. That holds with
missed pages too: the text thread doesn't try them again.

The answer for a step leaves the lists to undo and redo, though highlights
moved or were orphaned: else only the first Undo after a rebuild would work,
and the rest would be gone for good. What was found goes for the same
highlights in those lists, so they are a change apart as before, and each
note keeps its card. The answer for the rebuild itself clears them, as ever,
if highlights moved.

A highlight that a walk of all the pages didn't find isn't looked for again
in the same contents: the steps after that read only the pages around the
others. That goes only for what is nowhere, not for one whose place another
highlight has, and not while pages are missed.

## Tests

- `noido-state`: a row in an unknown colour survives saves, a move and
  `prune`, beside known rows on the same range that have unknown fields of
  their own; each field of the view alone unreadable, or missing, loads
  the rest; the value survives a save, is given up with one copy, and
  doesn't come back; `prune` keeps `[[drawings]]`; a second load, dropped
  or late or failing, leaves the first document's save without a copy and
  its move possible; the mark through a save, a rename whose save never
  comes, and an entry without the key, also on a full disk; a document that
  is back on an entry it left; one that changes back; the mark on a row in
  an unknown colour; the missed pages.
- `gui-egui`, headless: a rebuilt document whose save never landed has its
  highlight orphaned, or moved, at the next start; a document already
  anchored isn't walked again, counted in page reads, nor is one with a
  page that stays broken; Undo and Redo after a reload, and of a deletion
  made during the search; several steps after a reload, before and after
  the answers, their cards and their page reads; a highlight made during
  the search, undone and redone, or found at the next start.
- `noido-core`, `noido-render`: what stands beside a page that can't be
  read; a twin while pages are missed; what is nowhere is searched for
  once.
