# Images honour EXIF orientation

Issue #103. A comic page photographed on a phone often carries an EXIF
`Orientation` tag (6 = turn 90° clockwise) instead of rotated pixels.
noido ignores it, so the page shows sideways and the per-page rotation is
the only workaround.

## Change

All in `noido-image`, so every user of it gets the same answer: the comic
engine, and the typesetter's EPUB and Markdown images (CSS's default,
`image-orientation: from-image`, also honours the tag).

- `orientation(data) -> image::metadata::Orientation`: the tag from the
  image's header, through `image`'s decoder (`ImageDecoder::orientation`:
  JPEG, PNG `eXIf`, WebP, TIFF). No tag, or a header that doesn't parse,
  is `NoTransforms`.
- `oriented(image: RgbaImage, orientation) -> RgbaImage`: the image turned
  and flipped as the tag says. Public, so a decoder that bypasses
  `image` (the reduced-size JPEG decode planned in repo-f9's P6) applies
  the same thing.
- `dimensions` (and so `read_header`) returns the size as shown: width and
  height swap for the four orientations that turn by 90° or 270°. The comic
  engine's page sizes, and so layout, spreads and fit, come out right
  without a change there.
- `decode` applies the orientation after decoding, before premultiplying.
  The pixel cap is unchanged: turning doesn't change the count.

The user's per-page rotation applies on top, as today.

## Not changed

- `engine-comic` code: it already sizes pages through `read_header` and
  renders through `decode`.
- How far `read_header` reads: on a JPEG the EXIF block (APP1) comes
  before the frame header, so a size that parses has passed it; on a PNG
  `eXIf` comes before `IDAT`. A WebP keeps EXIF after the image data, so
  `read_header` takes a size only once the orientation has been read, and
  reads on otherwise; once the entry has ended it takes the size as it is.

## Tests

- `noido-image`: a 16x8 JPEG (red left half, blue right) with EXIF
  `Orientation=6`, built in the test with `image`'s encoder:
  `dimensions` says 8x16, `decode` gives 8x16 with red on top; the same
  image without the tag stays 16x8. `oriented` on a known 2x2 image for
  each of the eight values. A WebP whose EXIF chunk straddles
  `read_header`'s first step still sizes as shown.
- `engine-comic`: a fixture `comic-oriented.cbz` (`make_fixtures.py`: a
  2x1 PNG with an `eXIf` chunk, `Orientation=6`): `page_size` is 1x2 and
  `render_page` has red on top.
