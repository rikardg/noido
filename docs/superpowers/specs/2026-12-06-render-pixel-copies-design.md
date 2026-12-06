# A rendered page reaches egui without extra pixel copies

- Date: 2026-12-06.
- From: a profiling round with samply on macOS (startup and first pages
  of a paper, a book, an RPG rulebook, a scanned manga PDF and a CBZ).

## Intent

A rendered page is copied once between the buffer vello renders it into
and the `ColorImage` the window uploads, as one block. Today it is
copied three times, once pixel by pixel.

## Why

On text and vector PDFs the copies are 34–52 % of the render thread's
time: on the paper, about 7 ms of the 17 ms a page takes, where hayro's
own drawing is about 3 ms. They run on the render thread, so frames are
not dropped, but every page and every re-render after a zoom reaches the
screen that much later.

| Step | Where | Paper, 9 pages |
|---|---|---|
| `flat_map` from vello's pixmap into a `Vec<u8>` | `engine-hayro/src/lib.rs` | 16.5 ms |
| `turned(R0)` clones the image | `noido-engine/src/rotation.rs` | 18.8 ms |
| `ColorImage::from_rgba_premultiplied`, pixel by pixel | `noido-render/src/lib.rs` | 31.1 ms |
| hayro's drawing, for comparison | | 28.5 ms |

## Change

1. **hayro**: the page's pixels come from
   `pixmap.take_rgba8(ImageAlphaType::AlphaPremultiplied)`, which hands
   over vello's buffer as it is (its pixels are premultiplied RGBA8, the
   layout `Rgba8Image` holds). The pixels are the same as before.
2. **engine**: `Rgba8Image::turned` takes `self`. An R0 turn returns the
   image itself; the other turns still build a new buffer. Its callers in
   `noido-render/src/transformed.rs` already own the image.
3. **render**: `color_image` copies the image's bytes into a
   `Vec<Color32>` as one block (`bytemuck::cast_slice_mut` on the
   destination) and builds the image with `ColorImage::new`, instead of
   converting pixel by pixel. `Color32` is four premultiplied RGBA bytes,
   the image's own layout. The copy cannot be avoided here: `Color32` is
   aligned to four bytes and the image's buffer to one, so the buffer
   cannot become a `Vec<Color32>` in place. Avoiding it would take an
   `Rgba8Image` with an aligned buffer that hayro renders into directly,
   which reaches into every engine. noido-render depends on `bytemuck`
   and turns on epaint's `bytemuck` feature itself rather than relying on
   egui to.

The copy the window makes into wgpu's staging buffer stays: egui makes
it, and the texture needs it.

## Tests

- engine, written first and watched failing: an R0 turn keeps the
  image's buffer (the same address before and after). The rotations keep
  their corner-pixel test.
- render: `color_image` keeps every pixel's value. A block copy and a
  pixel-by-pixel one give the same image, so this test guards the change
  rather than failing before it; the gain shows in the profile only.
- hayro: no new test; the pixel-value tests in `tests/render.rs` (the red
  square, the white background) must still pass.

## Check

A second samply run on the paper: the `flat_map` and the clone are gone
from the render thread, the conversion is a block copy, and its time per
page drops by most of the 7 ms above.
