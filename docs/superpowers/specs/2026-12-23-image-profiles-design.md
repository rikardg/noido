# Images: the colour profile an image carries

- Date: 2026-12-23.
- From: #400, and "Not done" in `2026-12-23-print-comics-design.md`.

## Why

An RGB image was taken as sRGB whatever it says: one in Display P3 or
Adobe RGB came out paler than meant. A CMYK JPEG got the colours of
typical inks, also when it says which inks and paper it is for.

## Change (noido-image)

An image's ICC profile is read, and its pixels are turned into sRGB by it
with moxcms, as hayro does for a PDF. Comics, EPUB and Markdown all decode
here, so all three get it.

- **Which profile.** `image`'s decoders give it for JPEG, PNG, WebP, TIFF
  and GIF. In a JPEG it may be in several APP2 parts, in any order; with
  one missing or there twice, there is no profile.
- **For which images.** A profile for grey, RGB or CMYK is used for an
  image of that kind and ignored for any other. So is one that can't be
  read, or is over 4 MB (those for printing are up to 3). An image whose
  profile is ignored looks as it did: sRGB, or typical inks.
- **sRGB is left alone.** There are many sRGB profiles, so it is told by
  what a profile does: a few hundred colours go through it, and if all
  come out as they were, but for rounding, it is sRGB. Pixels then stay
  exactly as they are.
- **Grey.** A grey profile only has a curve, so its 256 levels are turned
  once and looked up.
- **Its own curves.** A profile may name a standard curve too, in a `cicp`
  tag. That is passed over: with PQ for a name and other curves, an image
  came out nearly black.
- **Alpha.** Colours are turned before they are premultiplied.
- **JPEGs at a part of their size** are turned after they are decoded, by
  whichever decoder, so a thumbnail has the colours of its page.
- **CMYK** is read as before, 0 where an ink is solid, as Adobe's programs
  write it, also with a profile.

**Kept.** What was made of a profile is kept for the last 8 of them, for
the whole program: the images of a book mostly share one. It is found by
the profile's bytes. A thread that needs one that another is making waits
for that one alone.

**Hostile profiles.** Their size bounds the work and the memory: only the
tags that the colours come from are read, each once, as tags can share
their bytes and moxcms copies them for each. moxcms checks what it reads;
should it panic all the same, it is caught, and the profile is ignored: it
is tried on colours from all over before it is used. If it fails half way
through an image after all, that image is not drawn.

A PNG's profile is packed, and half a megabyte can unpack to 500. So all
that a PNG's decoder keeps from before the pixels is bounded, by 16 MB and
three times the size of the file. Long texts are in that part too, and an
image with too much there is refused, so they must fit: they are kept as
they are, after a buffer that may have grown to twice their size.

**Memory.** Pixels are turned where they are, 64 KB at a time through a
small buffer. A second one for the whole image would be 128 MB for the
largest.

## Not done

- A CMYK TIFF, and a CMYK JPEG that only the fallback decoder takes, are
  turned into RGB by `image` first, so their profile is ignored.
- A grey profile whose connection space is Lab, not XYZ, is ignored:
  moxcms doesn't take one.
- PNG's own `gAMA`, `cHRM` and `cICP`.
- A screen wider than sRGB still gets sRGB.
- moxcms has no black point compensation.

## Tests

Each rule above, with profiles made by moxcms: an image in Display P3 has
the right sRGB colour as PNG, with alpha, and as JPEG whole and small; an
sRGB one is byte for byte the image without a profile; parts in the wrong
order or missing; a broken, too large or mismatched profile; CMYK with a
profile of other inks; the count of profiles built and kept. A profile that
unpacks to 32 MB is not read, and a PNG with 40 MB of text is; pixels stay
in their buffer, and are as if turned all at once.
