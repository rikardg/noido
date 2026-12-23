# A comic's series, number and publisher in Document info

Date: 2026-12-23. Issue #102.

`ComicInfo.xml` in a CBZ gives its title, writer, summary,
genre and date to the info page. It often says which series the comic is
of, too, and that is what tells one issue from the next.

## What is shown

Rows of their own in the page's Document section, each left out when the
file doesn't give it, as the others are:

| Row | From | Reads |
| --- | --- | --- |
| Title | `Title` | as before |
| Series | `Series` | Harbour Lights |
| Volume | `Volume` | 2 |
| Number | `Number`, `Count` | 5 of 12 |
| Author | `Writer` | as before |
| Publisher | `Publisher` | Small Press |

Not one line ("Harbour Lights, volume 2, number 5"): the page is a list
of keys and values, any of these can be missing, and many files have the
year the series began as its volume, which reads oddly in a sentence.

- A number is text: "1.5", "½" and "Annual 1" are shown as written. So
  is a volume.
- `Count` is how many numbers the series has. It is shown only behind a
  whole number from 1 up to it: "Annual 1 of 12" and "13 of 12" say
  something that isn't so. Without a number it is not shown.
- `-1` is ComicInfo's own word for "unknown", and an empty element says
  the same. Neither is shown as a number, volume or count.

## Files that are wrong

As for the fields there are: the first element of a name counts, its text
is trimmed, a file over 1 MB, not in UTF-8 or not XML gives nothing, and
a long value wraps in its row, on a page that scrolls.

## How

- `noido-engine`: `Properties` gets `series`, `volume`, `number` and
  `publisher` as text and `count` as a number.
- `engine-comic` fills them; the other engines leave them out.
- `gui-egui` shows the rows, and joins the number and the count.

## Not done

- The manga reading direction (`Manga`): it belongs with right-to-left
  spreads.
- `AlternateSeries`, `StoryArc`, `Imprint` and the artists' names.
- The publisher of an EPUB.

## Tests

- The reader: all fields; numbers that are not whole; `-1` and empty.
- The page: the rows for a comic that has them, none for one without; when
  the count is shown.
