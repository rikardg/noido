# Comics made for print: very large pages, and CMYK colours

- Date: 2026-12-23.
- From: a comic whose cover was refused. Agreed with the user in chat.

## Why

Some publishers put the files made for the press in their CBZs. Of 413
on the user's share, three pages looked at in each:

- 28 had a page over the 32-megapixel cap, which was refused: a cover
  spread of 8103×6112, or every page of an issue at 5300×8150.
- 53 had a CMYK page. These were always decoded whole, and turned into RGB
  by multiplying: a teal uniform came out bright green, where the same
  book's PDF, and macOS, show it teal.

## Change (noido-image)

1. **The cap is on what is decoded.** libjpeg-turbo makes n/8 of a JPEG,
   and n is now also the largest that stays within `MAX_PIXELS`. A JPEG of
   up to three times that (`MAX_JPEG_PIXELS`) is decoded; one larger, and
   any other image over `MAX_PIXELS`, is refused as before. Zoomed in, such
   a page is softer than its file.
2. **CMYK goes through libjpeg-turbo too**, at n/8, and then through the
   profile hayro uses for a PDF's CMYK, with moxcms, as hayro does.
3. `decode`, for images in EPUB and Markdown, is `decode_at_least` for the
   whole image, so they get the same colours, and all JPEGs one decoder.
4. A JPEG of over 100 scans is left to `image`, which refuses it:
   libjpeg-turbo has no limit, and a small file could take minutes.

Page sizes and layout are as before: they come from the header.

## Not done

- A profile in the image itself isn't read, CMYK or RGB.
- EPUB and Markdown still leave out images over `MAX_PIXELS`.
