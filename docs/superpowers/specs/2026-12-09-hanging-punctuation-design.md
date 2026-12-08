# Hanging punctuation, with microtype's defaults

- Date: 2026-12-09.
- From: the microtypography survey
  (`docs/investigations/2026-11-26-microtypography.md`), "Hanging
  punctuation, applied after breaking", with microtype's amounts in
  place of typst's.

## Intent

In set text, the characters at a line's edges hang a little into the
margin, so that the edges look straight to the eye rather than to the
ruler: a full stop or hyphen at a line's end, a bracket or quote at its
start, and the slanted sides of letters like A, T, V, W, y. The amounts
are microtype's defaults, which the user knows and likes from LaTeX.
Line breaks don't change.

## Why microtype's amounts, not typst's

Two documents were measured, line by line with `pdftotext -bbox`
against the glyph widths of their embedded fonts:

| Character | A network analysis paper (LuaLaTeX, microtype) | A typst thesis (typst defaults) |
|---|---|---|
| `.` | 0.70 of its width | 0.80 |
| `,` | 0.50 | 0.80 |
| hyphen | 0.50 | 0.55 |
| `:` | 0.50 | 0.30 |
| `)` `”` | 0.20, 0.30 | 0 |
| k r y x A at the end, T A w W ( at the start | 0.05 to 0.1 | 0 |

Every value in the paper is microtype's default. The user finds the
typst document overdone: its comma hangs as far as its full stop, and
only a few characters hang at all, so the edge has deep bites rather
than an even optical line. microtype hangs more characters by less.

## Approaches

1. **Hang after breaking** (chosen). Lines are broken as today; each
   line is then placed with its edge glyphs hanging, and a justified
   line's spaces are stretched again to fill the width it gained. Line
   breaks, page counts and saved places stay; `LAYOUT_KEY` doesn't
   change. This is typst's method, with microtype's amounts.
2. **Hang while breaking**, as pdfTeX and LuaTeX do: Knuth–Plass sees
   the hang, so a line ending in a full stop may take a little more
   text. Changes line breaks, bumps `LAYOUT_KEY`, and adds to costs the
   survey says to tune first. At body sizes the edge looks the same
   either way. Not now.

## Change

All in `noido-typeset`.

1. **The table.** microtype's `default` protrusion set and its
   `T1-default` additions (`microtype.cfg` in TeX Live, which is the
   reference; copy the values from it, not from here), as
   `(start, end)` fractions of the glyph's advance, keyed by character:
   - `.` (0, 0.7), `,` (0, 0.5), `:` (0, 0.5), `;` (0, 0.3), `!` `?`
     (0, 0.1)
   - hyphen `-` and U+2010 (0.5, 0.5); en dash (0.2, 0.2), em dash
     (0.15, 0.15)
   - ‘ ’ (0.3, 0.4), “ ” (0.3, 0.3), ‚ „ (0.4, 0.4), ‹ (0.4, 0.3),
     › (0.3, 0.4), « » (0.2, 0.2)
   - `(` (0.1, 0), `)` (0, 0.2), `/` (0.1, 0.2), `{` (0.4, 0.2), `}`
     (0.2, 0.4), `<` (0.2, 0.1), `>` (0.1, 0.2), `\` (0.1, 0.2), `_`
     (0.1, 0.1)
   - `@` `%` (0.05, 0.05), `*` (0.2, 0.2), `+` (0.25, 0.25), `~` (0.2,
     0.25), ¡ ¿ (0.1, 0)
   - letters and digits at 0.05: A T V W X Y v w x 1 4 7 both sides;
     F K L k r y the end; J the start; Æ the start.
   The same table serves italic: microtype's italic sets (`OT1-it`,
   `T1-it-default`) apply only to the 8-bit encodings, and with
   OpenType fonts (encoding TU, as in LuaLaTeX and XeLaTeX, and in the
   measured paper) italic takes `T1-default` like upright.
   A character not in the table doesn't hang.
2. **Placing a line** (`set_text`, after `kp::breaks`):
   - The line's *first* glyph: the first glyph of its first box. It
     moves left by its start fraction × its advance.
   - The line's *last* glyph: the added hyphen if the line ends in one,
     else the last glyph of the last box before the break. The spaces a
     break swallows (emitted at zero width after it) are not it.
   - A justified line (not the paragraph's last, not ragged) is widened
     by start hang + end hang, and its glue is stretched again for the
     new width: the ratio is recomputed from the line's natural width,
     stretch and shrink. It still starts at its hung position and ends
     at the measure plus the end hang.
   - A paragraph's last line and a ragged line take only the start
     hang; their spaces stay as they are.
   - A justified line with no space to stretch (a lone word, a piece
     of a word too wide for the measure) can't fill the width it would
     gain, so it doesn't hang at either edge and stays where it is.
   - Each glyph keeps its source range; only positions change.
3. **What doesn't hang:**
   - a first line that begins with the paragraph indent (as in TeX,
     where the indent box comes first);
   - a list item's marker, and the first glyph after it on the marker's
     line; likewise a footnote's number (its paragraph's prefix);
   - a line broken inside a word too wide for the measure, at that
     break (it ends in a zero-width mark, not a glyph that could hang);
   - inline images and figure lines;
   - a page number: it is centred, with no margin to hang into;
   - code blocks (`set_code`) and anything else not set by `set_text`.

## Tests

In `lines.rs`'s tests, on the fixture fonts, each watched failing
first:

- a justified line ending in `.` reaches 0.7 × the full stop's advance
  past the measure; one ending in `,` 0.5 ×; one ending in a letter
  not in the table reaches exactly the measure;
- a line ending in an added hyphen hangs it by 0.5 × its advance;
- a line starting with `(` or `“` starts left of zero by its fraction;
  one starting with an ordinary letter starts at zero;
- the swallowed trailing space doesn't count as the last glyph;
- an indented first line, a list marker's line and an inline image at
  either edge don't hang;
- a paragraph's last line ending in `.` is not stretched or widened;
- line breaks are unchanged: the same text breaks at the same places
  with and without hanging (glyph source ranges per line are equal).

## Non-goals

- Hanging while breaking (approach 2), font expansion, the cost
  tuning: later steps in the survey.
- Hanging in PDF documents: this is the typesetter only (markdown,
  EPUB, and whatever else it sets).
- A setting to turn it off or choose amounts.
