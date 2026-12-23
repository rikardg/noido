# Books: very large JPEGs are drawn

- Date: 2026-12-23.
- From: #417. Follows `2026-12-23-print-comics-design.md`, which did this
  for comics.

## Why

An image over 32 megapixels (`MAX_PIXELS`) in an EPUB or Markdown file is
left out; Markdown shows its alt text. The decoder both go through can now
decode a JPEG of up to 96 (`MAX_JPEG_PIXELS`) at a part of its size, but
they refuse the image by its header before asking it.

## Change

1. **One rule, in noido-image.** `can_decode(data, size)` says whether an
   image of this kind and size is decoded: it has pixels, and no more than
   `MAX_JPEG_PIXELS` for a JPEG, `MAX_PIXELS` for all else. The kind is
   told by the first three bytes. Comics, EPUB and Markdown all ask it.
2. **The layout goes by the header's size**, as shown (after the EXIF
   orientation), as it does for every image.
3. **A changed file is still caught, by its header.** `images.rs` dropped
   an image whose decoded size wasn't the one laid out. It now compares
   the size in the header of the bytes it decodes, which is the same
   check for an image decoded whole, and holds for one decoded at a part.
4. The layout key of books changes: a book with such an image has other
   pages than before. A place saved in it is looked up by its text once.
   Markdown's key already follows the images found.

## Memory

As before: what is decoded is at most `MAX_PIXELS` (128 MB), whatever the
header says. The cache holds the decode and what is resized from it, and a
page asks for no more than `MAX_PIXELS`, so a decode smaller than what is
drawn is enlarged within the same limit. While libjpeg-turbo decodes a
progressive JPEG it holds all of it, unpacked in part, as for comics.

## Not done

- PNG and other formats over 32 megapixels are still left out: they are
  decoded whole.
- A JPEG that libjpeg-turbo refuses, and which is over 32 megapixels, has
  its place on the page but is drawn as a frame, as any image is whose
  header reads and whose pixels don't.
- Zoomed in, such an image is softer than its file.
