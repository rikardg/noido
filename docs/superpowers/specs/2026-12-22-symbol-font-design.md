# A last fallback font for emoji and symbols

Issue #338. The typesetter knows only its bundled fonts, and a character
none of them has is an empty box: ✅ ❌ ➡ 🚀 everywhere, and in text also
✓ ✗ ☑ ☐ ⚠, so that a done and an open task looked the same. Builds on
the typesetter (`2026-11-17-typesetter-design.md`).

## The fonts

- **Noto Emoji**, the one-colour family, goes last in every font stack.
  noido-fonts has it as the feature `noto-emoji`: one static face at
  weight 400, 887 KB, 581 KB deflated. It is unpacked with the others, on
  the first typeset document.
- **Monaspace Neon**, bundled already for code, goes before it in the
  stacks of text and headings, for the plain signs no text font has:
  ✓ ✗ ☐, which Noto Emoji lacks, and ☑ ⚠, which it has, so that the two
  task boxes are a pair and a sign looks the same in text and in code.
- Parley takes the first font in the stack that has most of a cluster, so
  a character an earlier font has looks as before (★ ✔ → ♥ ☺ © and all
  text), but for the emoji of the next point. ⚠, ⚠ with U+FE0F and ⚠ with
  U+FE0E are one glyph. There is one colour, hence one look.
- **Emoji an earlier font has too** are asked for from Noto Emoji first,
  in text, headings and code. Monaspace Neon has 🔒 🐛 ⚡ ⭐ ⬛, the clock
  faces and others, half as wide as their neighbours (🔑 😀) and in another
  style. The rule is Unicode's `Emoji_Presentation`, the characters shown
  as emoji by default, where Noto Emoji has them. It also takes the zodiac
  signs ♈ to ♓ from Libertinus. Added by hand are ⬅ ⬆ ⬇, to match ➡,
  🅰 🅱 🅾 🅿, to match 🆎, and ⏭ ⏮ ⏯ ⏸ ⏹ ⏺, to match ⏩ ⏪. The other
  emoji that Unicode shows as text by default stay where the order puts
  them: ✖ ↩ ♻ are Monaspace Neon's.
- Noto Emoji has a space, digits, `#` and `*` too, and the variation
  selectors, which most text fonts lack. One of these followed only by
  selectors or joiners is asked for from the first font of the stack, where
  it is without them.
- **Keycaps** (a digit, `#` or `*`, U+FE0F or not, then U+20E3) are asked
  for from Noto Emoji first too, where each is one glyph. New Computer
  Modern has the parts, and draws a frame wider than its digit over the
  text beside it. A keycap doesn't hang in the margin as its digit would.
- A ZWJ sequence, a skin tone, a flag or a keycap is one cluster, one
  ligature in the font, and one glyph with the whole cluster as its text.
- Bold and italic: the one face is used as it is, neither thickened nor
  slanted.

## Size, lines and baseline

- Not scaled in text: the glyphs reach from 0.17 em below the baseline to
  0.85 em above it, within the leading at every size, centred on the
  capitals.
- A line's height never depended on its fonts, but its baseline did: the
  text is centred in the line by the tallest font in the paragraph. A run
  set in a symbol font now counts as the font it stands in for, the first
  of its stack. So a paragraph, or a cell with only ✅ in it, has the
  baseline it would have with a letter there.
- **Code**: an emoji is set at the size (0.98) that makes it exactly two
  columns wide, as in terminals. A sequence the font has no ligature for
  takes two for each part. The signs that terminals give one column by
  default (➡ ❤ without U+FE0F) take two as well: at one they would be
  half the size. A column after such a sign is one too far right.

## What does not change

- The text for search, selection and copying: a cluster keeps its
  characters, whatever draws it.
- Line breaking: at spaces and dashes only, so an emoji stays with the
  word or the full stop it touches. A row of them without spaces, wider
  than the measure, breaks between any two, as any overlong word.

## Saved places

An emoji is wider than the box was, so lines and pages can shift. The
layout key changes, and places are found again by their text.

## Licences

`THIRD-PARTY.md`, which goes with the archives and the app bundle, names
every font of noido-fonts that noido enables, with its copyright and its
licence: the SIL OFL 1.1, and for New Computer Modern the GUST Font
License with the LPPL 1.3c. A test goes through the enabled fonts.

## Limits

- One colour, so the skin tones of an emoji all look alike.
- Emoji newer than Unicode 15.1 are still boxes.
- A flag that doesn't exist is a flag with a question mark.
- Parley numbers a paragraph's styles with 16 bits. Past some 32,000
  styles and characters asked for from one font in a paragraph, the rest
  of these characters are drawn by the order of the stack.
- Scripts no bundled font has (Chinese, Arabic) are still boxes.
