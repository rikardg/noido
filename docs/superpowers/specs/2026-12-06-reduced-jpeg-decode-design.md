# A comic page shown small decodes its JPEG small

- Date: 2026-12-06.
- From: a profiling round with samply on macOS (P6), on a 406-page CBZ
  of baseline JPEGs, about 2450×3375 each.

## Intent

When a CBZ page is rendered smaller than its own pixel size, as every
thumbnail and most fitted pages are, its JPEG is decoded at the smallest size libjpeg-turbo can
make from the compressed data (n/8 of the image, n = 1…8) that still
covers the request, and only that is resized. Today the whole image is
decoded, converted to RGBA, premultiplied and then resized.

## Why

On the CBZ the thumbnail thread spends 4.2 s of CPU in the first five
seconds, all of it in `ComicDocument::render_page`:

| Step | CPU |
|---|---|
| zune-jpeg decode (1.7 s of it Huffman) | 2.5 s |
| RGB to RGBA (`into_rgba8`) | 0.48 s |
| Catmull-Rom resize of the full 8 MP page to 120 px | 0.76 s |
| premultiply, zip reading and the rest | 0.3 s |

It runs off the main thread, so the window does not freeze, but the
thumbnail strip fills slowly and a large book keeps a core busy.

Measured in a throwaway bench on 29 pages of the same book, the whole
thumbnail path (decode, RGBA, resize to 120 px wide):

| Path | 29 pages |
|---|---|
| today | 1.07–1.16 s |
| jpeg-decoder at 1/8 | 0.75 s |
| zune-jpeg to RGBA directly, super-sampling resize | 0.71 s |
| libjpeg-turbo, full size | 0.83 s |
| libjpeg-turbo at 1/8 | 0.46 s |

The pure-Rust decoders are held back by Huffman decoding, which no
reduced decode skips; libjpeg-turbo's is several times faster. The user
chose libjpeg-turbo.

## Change

1. **image**: noido-image depends on the `mozjpeg` crate (libjpeg-turbo
   with mozjpeg's encoder, built from source with `cc`; only its
   decoder is used). It gains:

   `pub fn decode_at_least(data: &[u8], width: u32, height: u32) ->
   Result<image::RgbaImage, DecodeError>`

   - For a JPEG whose colour space libjpeg-turbo can turn into RGBA
     (YCbCr, RGB, greyscale): the scale is the smallest `n/8` with both
     sides at least `width` × `height`, capped at 8/8; a request larger
     than the image gets the whole image. The output is RGBA with alpha
     255, so it needs no premultiplying.
   - The pixel cap holds as in `decode`: the size libjpeg-turbo reads
     from the header is checked against `MAX_PIXELS` before any pixel is
     decoded.
   - Anything else falls back to `decode(data)`: not a JPEG, a CMYK or
     YCCK JPEG, or any error from libjpeg-turbo. libjpeg-turbo reports
     errors by unwinding (the `mozjpeg` crate's design), so the call is
     wrapped in `catch_unwind`, and its panic message is not printed.
     The fallback means a JPEG libjpeg-turbo refuses still gets
     zune-jpeg's chance, and its error if zune-jpeg also refuses.
2. **comic**: `ComicDocument::render_page` works out the size it will
   return first (the request, never above the image's own size, as
   today) and calls `decode_at_least` with it, then resizes the result
   to that size exactly. `render_tile` asks for the whole image: tiles
   are asked for at zoom, where a reduced decode never applies. Its JPEGs
   now go through libjpeg-turbo too, at full size, so a page's tiles and
   its thumbnail come from the same decoder.
3. **EXIF orientation (#103)** is being added in parallel by another
   session: `noido_image::orientation(data)` and `oriented(image,
   orientation)`, with `dimensions` returning the size as shown. If it
   lands first, `decode_at_least` swaps the request to the image's
   stored orientation for 90°/270° before choosing the scale, and
   applies `oriented` after decoding. If this lands first, #103 does the
   same in `decode_at_least`.
4. **Build**: on x86 and x86_64, libjpeg-turbo's SIMD needs `nasm`;
   without it the crate builds, warns, and decodes without SIMD. CI and
   the snapshot workflow install `nasm` on their Linux and Intel macOS
   legs and fail if it is missing, so what ships has SIMD. Apple Silicon
   and ARM need nothing extra. A local build without `nasm` still works,
   only slower; CLAUDE.md says so.
5. **Notice**: libjpeg-turbo's licences (IJG and BSD-3-Clause) ask that
   binary distributions acknowledge it. A `THIRD-PARTY.md` names it and
   its licence texts, and the snapshot tarball and the app bundle carry
   it next to `LICENSE`.

## Tests

- image, written first and watched failing: a 64×48 JPEG made in the
  test (`image`'s encoder), asked for at least 8×6, decodes to 8×6; at
  least 9×6, to 16×12; at least 64×48 or more, to 64×48. A solid colour
  stays within a few levels.
- image: a PNG asked for at least 8×6 decodes at its full size,
  premultiplied (the fallback).
- image: a CMYK JPEG (made with `mozjpeg`'s encoder) asked for at least
  8×6 decodes at its full size through the fallback.
- image: data that starts as a JPEG and is cut off in the header gives
  the same error as `decode`, and does not panic.
- image: a JPEG whose header claims more than `MAX_PIXELS` is refused
  with `TooManyPixels` before decoding.
- comic: a CBZ built in the test with a 64×48 JPEG page renders at
  16×12 to exactly 16×12, in its colour.
- No speed test: the gain is checked in a samply profile of the same
  book before and after.

## Not in this change

- Scanned PDFs (P7): hayro decodes their images with its own JPEG path;
  whether it can use this decode is P7's question.
- PNG and WebP pages: no format offers a reduced decode; they keep
  today's path.
- Tiles: decoded whole, as today.
