# Use the same numbers to fit figures and to break pages

## Problem

noido makes a figure with a caption less tall, or breaks a table earlier, so
that the headings and captions that belong with it fit on the same page. It
calculates that room in `book.rs`, before the pages are made. The rules for
page breaks are in `pages.rs`. Some numbers are written in both places, such
as how many lines of a caption stay with its table, and no test compares the
two.

If someone changes a rule and not the calculation, headings can end up alone
at the foot of a page, or figures smaller than they need to be.

## Approaches

- **Chosen:** move the calculation for headings into `pages.rs`, and let both
  places use the same numbers. Test the calculation against the real pages.
- Only add the test. The numbers would still be written twice.
- Let the page breaker itself choose the size of figures and tables. That is a
  larger change, and could change pages in every book.

## What changes

- `pages.rs` has the room that headings take over what they keep
  (`room_over`), the number of last lines that go with what follows (`GIVEN`),
  the number of lines that open a paragraph on a page (`OPENING`),
  and the most space after a table (`most_after`). `book.rs` uses them.
- No page looks different. The layout key stays as it is.

## Checking

- A random test in `pages.rs` puts headings over a figure, and compares the
  calculated room with the real one.
- The random documents in `book.rs` are checked the same way, as are some of
  only headings, figures and tables.
- The pages of 2000 random documents are compared before and after the
  change, by hand.

## Found by the test

At each edge of a block quote under a heading, the calculation counts half a
line of space that the page doesn't have. A figure can then be half a line
less tall than there is room for, or a heading is taken not to fit over it
when it just does. Nothing ends up on the wrong page. The test allows this;
whether to change it is decided on its own, as it would change pages.

On a page of ten lines or fewer, a heading, a table and its caption may not
fit together. The calculation then expects the heading on the page before, but
the caption goes to the next page instead. The test allows that too, as the
other checks do on such pages.
