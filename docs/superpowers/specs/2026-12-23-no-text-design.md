# A search in a document without text says so

Issue #98. A comic or a scanned PDF has no text, so every search in it
ends in "No matches", as if another word might do better. It should say
"This document has no text to search". Builds on search
(`2026-10-25-search-ui-design.md`).

## When noido knows

- When a search has read every page and none of them has a character that
  isn't a space. The search does that anyway: nothing more is read, and
  nothing is read earlier than today.
- Until then it shows what it shows today: "Searching… page 12 of 600" in
  the results list, nothing beside the search field.
- A comic's pages have no text to read, so its search is over at once,
  and a page whose image is broken changes nothing. No signal of its own
  from the engine is needed.
- Once known it holds for the document: the next letters and queries show
  it straight away, without "Searching…" in between.
- A reload forgets it. The search runs again in the new version, which may
  have got its text by then.

## When it is not said

- Some pages have text, if only a stamp on a scan: "No matches".
- A page's text can't be read: "No matches". noido can't say that the page
  has none. (An encrypted PDF isn't opened at all.)
- The search field is empty, or holds only spaces: nothing, as today.
- An EPUB of images only has their alt texts, or "[image]", which a
  search finds: "No matches".

A document with nothing in it, such as an empty markdown file, has no text
to search, and says so.

## Where

Wherever "No matches" is said:

- **The results list:** the whole sentence, in place of the status line.
  It wraps in a narrow sidebar.
- **Beside the search field:** the whole sentence, where the title bar
  has room for it and still 320 points for the title and the buttons;
  else "No text". When the sidebar shows the results, "No text": the
  sentence is just below. On another tab of the sidebar it is not. The
  short form has the sentence as its tooltip, and as its name for a
  screen reader.

Both are plain labels, read as "No matches" is. Nothing is announced
when a search ends, today or after this.

## Left as it is

The search field isn't disabled or muted: whether there is text is known
only after a search. Selecting text does nothing on a page without text;
the select tool and the menus don't change, and there is no hint. It would
have to be a new message in the window, for something the reader sees at
once.

## Tests

- The text thread: blank pages; one page with text; a page that fails; no
  pages; a comic with broken pages.
- The window: both places, sidebar open and closed, on the results and on
  another tab, a narrow window; the search under way; the next query; some
  text; a reload with text; the names in the tree.
