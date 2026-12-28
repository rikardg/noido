//! noido image support: sniffing sizes from headers, decoding with a pixel
//! cap, and resizing, shared by the comic engine and the typesetter.

use std::cell::Cell;
use std::fmt;
use std::io::{self, BufRead, Cursor, Read, Seek};
use std::panic::AssertUnwindSafe;

use image::{ImageDecoder, ImageFormat, ImageResult};

mod files;
mod profile;
#[cfg(any(test, feature = "test-util"))]
pub mod test_util;

use profile::{MAX_PROFILE_BYTES, Space, in_srgb, inks_in_srgb};

pub use files::{FileStamp, file_data, file_size, file_stamp, size_as_file};

// libjpeg-turbo reports a refused JPEG by unwinding; under abort, every
// broken comic page would end the process.
#[cfg(panic = "abort")]
compile_error!("noido-image needs panic = \"unwind\": libjpeg-turbo reports errors by unwinding");

/// An image is decoded to no more pixels than this, so a zip bomb or a stray
/// poster scan cannot take a render thread down. One that has more is
/// refused, unless it is a JPEG.
pub const MAX_PIXELS: u64 = 32 * 1024 * 1024;
/// A JPEG up to this size is decoded at a part of it that [`MAX_PIXELS`]
/// allows: comics have cover spreads in print resolution. Bounded too, as
/// a progressive one is held whole, unpacked in part, while it is decoded.
pub const MAX_JPEG_PIXELS: u64 = 3 * MAX_PIXELS;
/// A JPEG of more scans is not for libjpeg-turbo, which has no limit of its
/// own: each goes over the whole image, so a small file could take minutes.
/// `image` refuses it. Real ones have about ten.
const MAX_SCANS: usize = 100;
/// An archive entry larger than this is refused: an image is decoded whole.
pub const MAX_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
/// How much of an entry is read looking for an image header. A real header is
/// in the first few kilobytes; this only bounds a hostile or unusual entry.
pub const MAX_HEADER_BYTES: u64 = 8 * 1024 * 1024;

/// Why an image could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// The decoder refused the data.
    Image(String),
    /// The image has this many pixels, over [`MAX_PIXELS`] or, for a JPEG,
    /// [`MAX_JPEG_PIXELS`].
    TooManyPixels(u64),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Image(message) => f.write_str(message),
            Self::TooManyPixels(pixels) => {
                write!(f, "{} megapixels, too large", pixels / 1_000_000)
            }
        }
    }
}

impl std::error::Error for DecodeError {}

/// Reads from `entry` until an image's size parses, in growing steps (4 KB,
/// 64 KB, 4 MB, then up to [`MAX_HEADER_BYTES`] in all). Returns the bytes
/// read and the size as shown (see [`dimensions`]), if one was found.
///
/// A size counts only once the orientation has been read too: a WebP keeps
/// its EXIF after the image data, so a step can end inside it. Once the
/// entry has ended, a size whose orientation can't be read is taken as it
/// is, as [`dimensions`] does.
pub fn read_header(entry: &mut impl Read) -> (Vec<u8>, Option<(u32, u32)>) {
    let mut data = Vec::new();
    for more in [4_096u64, 64 * 1024, 4 * 1024 * 1024] {
        let before = data.len();
        if entry.take(more).read_to_end(&mut data).is_err() {
            break;
        }
        if let Some((size, true)) = shown_size(&data) {
            return (data, Some(size));
        }
        // The entry ended: reading more would tell us nothing.
        if data.len() == before {
            let size = dimensions(&data);
            return (data, size);
        }
    }
    let remaining = MAX_HEADER_BYTES.saturating_sub(data.len() as u64);
    if remaining > 0 && entry.take(remaining).read_to_end(&mut data).is_err() {
        return (data, None);
    }
    let size = dimensions(&data);
    (data, size)
}

/// The image's size from its header, without decoding the pixels: the size
/// as shown, after its EXIF orientation (see [`orientation`]).
pub fn dimensions(data: &[u8]) -> Option<(u32, u32)> {
    shown_size(data).map(|(size, _)| size)
}

/// The size as shown, and whether the orientation was read. One that can't
/// be read (EXIF cut short) counts as `NoTransforms`.
fn shown_size(data: &[u8]) -> Option<((u32, u32), bool)> {
    shown_size_in(Cursor::new(data), data.len() as u64)
}

/// [`shown_size`], of an image that is read as its decoder asks, `len`
/// bytes at most.
fn shown_size_in(image: impl BufRead + Seek, len: u64) -> Option<((u32, u32), bool)> {
    let mut decoder = decoder(image, len).ok()?;
    let (width, height) = decoder.dimensions();
    let orientation = decoder.orientation();
    let read = orientation.is_ok();
    let turned = orientation.is_ok_and(turns_a_quarter);
    Some((
        if turned {
            (height, width)
        } else {
            (width, height)
        },
        read,
    ))
}

/// How the image's header (EXIF `Orientation`) says to turn and flip its
/// pixels for showing. No tag, or a header that doesn't parse, is
/// `NoTransforms`.
pub fn orientation(data: &[u8]) -> image::metadata::Orientation {
    decoder_of(data)
        .and_then(|mut decoder| decoder.orientation())
        .unwrap_or(image::metadata::Orientation::NoTransforms)
}

/// How to turn `data`'s image (see [`orientation`]), and the colour profile
/// it carries, if any.
fn orientation_and_profile(data: &[u8]) -> (image::metadata::Orientation, Option<Vec<u8>>) {
    match decoder_of(data) {
        Ok(mut decoder) => its_orientation_and_profile(&mut decoder),
        Err(_) => (image::metadata::Orientation::NoTransforms, None),
    }
}

/// [`orientation_and_profile`], of the image that `decoder` is at.
fn its_orientation_and_profile(
    decoder: &mut impl ImageDecoder,
) -> (image::metadata::Orientation, Option<Vec<u8>>) {
    let profile = decoder.icc_profile().ok().flatten();
    let orientation = decoder.orientation();
    (
        orientation.unwrap_or(image::metadata::Orientation::NoTransforms),
        profile,
    )
}

/// `image` turned and flipped as `orientation` says: what [`decode`] does
/// after decoding, for a decoder that bypasses `image`.
pub fn oriented(
    image: image::RgbaImage,
    orientation: image::metadata::Orientation,
) -> image::RgbaImage {
    if orientation == image::metadata::Orientation::NoTransforms {
        return image;
    }
    let mut dynamic = image::DynamicImage::ImageRgba8(image);
    dynamic.apply_orientation(orientation);
    dynamic.into_rgba8()
}

/// Whether `orientation` swaps width and height.
fn turns_a_quarter(orientation: image::metadata::Orientation) -> bool {
    use image::metadata::Orientation::*;
    matches!(
        orientation,
        Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH
    )
}

/// The decoder of the image that `data` holds.
fn decoder_of(data: &[u8]) -> ImageResult<impl ImageDecoder> {
    decoder(Cursor::new(data), data.len() as u64)
}

/// The decoder of `image`, of which `len` bytes at most are read. It has
/// read the header, and all that a PNG has before its pixels.
fn decoder<'a>(image: impl BufRead + Seek + 'a, len: u64) -> ImageResult<impl ImageDecoder + 'a> {
    let mut reader = image::ImageReader::new(image).with_guessed_format()?;
    let mut limits = image::Limits::default();
    if reader.format() == Some(ImageFormat::Png) {
        // A small PNG can have a profile that unpacks to gigabytes. A real
        // one can have megabytes of text, and is refused if that is too
        // much: it is kept as it is, after a buffer with up to twice its
        // room. What is left is for the profile and a row of pixels.
        let most = len * 3 + 4 * MAX_PROFILE_BYTES as u64;
        limits.max_alloc = limits.max_alloc.map(|usual| usual.min(most));
    }
    reader.limits(limits);
    reader.into_decoder()
}

/// Decodes `data` to premultiplied RGBA8 in sRGB, by the colour profile it
/// carries if any, turned and flipped as its EXIF orientation says, at its
/// own size: a JPEG over [`MAX_PIXELS`] comes out smaller, and any other
/// image over it is refused.
pub fn decode(data: &[u8]) -> Result<image::RgbaImage, DecodeError> {
    decode_at_least(data, u32::MAX, u32::MAX)
}

/// An image decoded from a file that may still have been written.
pub struct FromFile {
    /// As [`decode`] gives it.
    pub image: image::RgbaImage,
    /// Whether the file may lack a part of the image: a JPEG that is cut
    /// off is decoded as far as it goes, and grey from there. Other formats
    /// fail then.
    pub cut_off: bool,
}

/// [`decode`], which also tells whether all of the image was there.
pub fn decode_file(data: &[u8]) -> Result<FromFile, DecodeError> {
    let cut_off = Cell::new(false);
    let image = decode_noting(data, (u32::MAX, u32::MAX), &cut_off)?;
    let cut_off = cut_off.get();
    Ok(FromFile { image, cut_off })
}

/// [`decode`], for all that libjpeg-turbo doesn't. An image over
/// [`MAX_PIXELS`] is refused, by its header, before any pixel is decoded.
fn decode_whole(data: &[u8]) -> Result<image::RgbaImage, DecodeError> {
    let refused = |e: image::ImageError| DecodeError::Image(e.to_string());
    let mut decoder = decoder_of(data).map_err(refused)?;
    let (width, height) = decoder.dimensions();
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_PIXELS {
        return Err(DecodeError::TooManyPixels(pixels));
    }
    let (orientation, profile) = its_orientation_and_profile(&mut decoder);
    let mut decoded = image::DynamicImage::from_decoder(decoder).map_err(refused)?;
    // Turned before the switch to RGBA: a quarter turn copies the image,
    // and an RGB one is the smaller copy.
    decoded.apply_orientation(orientation);
    let space = if decoded.color().has_color() {
        Space::Rgb
    } else {
        Space::Grey
    };
    let rgba = decoded.into_rgba8();
    let pixels = u64::from(rgba.width()) * u64::from(rgba.height());
    if pixels > MAX_PIXELS {
        return Err(DecodeError::TooManyPixels(pixels));
    }
    let (width, height) = rgba.dimensions();
    let pixels = in_srgb(rgba.into_raw(), space, profile.as_deref())
        .ok_or_else(|| DecodeError::Image("its colour profile fails".into()))?;
    let mut rgba = image::RgbaImage::from_raw(width, height, pixels).expect("as many pixels");
    premultiply(&mut rgba);
    Ok(rgba)
}

/// Decodes `data` to premultiplied RGBA8, at least `width` x `height` but
/// no larger than it has to be where the format allows: a JPEG is decoded
/// by libjpeg-turbo at the smallest eighth of its size that covers the
/// request, which skips most of the work of a thumbnail, or the largest
/// that [`MAX_PIXELS`] allows. Anything else, or a JPEG libjpeg-turbo
/// refuses, is decoded whole. The size asked for, and the image returned,
/// are as shown, after the EXIF orientation.
pub fn decode_at_least(
    data: &[u8],
    width: u32,
    height: u32,
) -> Result<image::RgbaImage, DecodeError> {
    decode_noting(data, (width, height), &Cell::new(false))
}

/// [`decode_at_least`], which sets `cut_off` as [`FromFile`] has it.
fn decode_noting(
    data: &[u8],
    (width, height): (u32, u32),
    cut_off: &Cell<bool>,
) -> Result<image::RgbaImage, DecodeError> {
    if !is_jpeg(data) {
        return decode_whole(data);
    }
    let (orientation, profile) = orientation_and_profile(data);
    // libjpeg-turbo scales the image as stored.
    let (width, height) = if turns_a_quarter(orientation) {
        (height, width)
    } else {
        (width, height)
    };
    let jpeg = Jpeg {
        left: data,
        cut_off,
    };
    match jpeg_at_least(jpeg, width, height, profile.as_deref()) {
        Some(Ok(image)) => Ok(oriented(image, orientation)),
        Some(Err(error)) => Err(error),
        None => {
            // `image` doesn't tell, and libjpeg-turbo may have refused it
            // for being cut off.
            cut_off.set(true);
            decode_whole(data).map_err(|error| match error {
                // libjpeg-turbo would have made it smaller.
                DecodeError::TooManyPixels(_) => DecodeError::Image("a damaged JPEG".into()),
                error => error,
            })
        }
    }
}

/// Whether an image of `width` x `height` is decoded, by its size and its
/// kind, which the first three bytes of its `data` tell: it has pixels, and
/// no more than [`MAX_JPEG_PIXELS`] for a JPEG, which can be decoded at a
/// part of its size, or [`MAX_PIXELS`] for any other. Its data may still
/// be broken.
pub fn can_decode(data: &[u8], (width, height): (u32, u32)) -> bool {
    let most = if is_jpeg(data) {
        MAX_JPEG_PIXELS
    } else {
        MAX_PIXELS
    };
    (1..=most).contains(&(u64::from(width) * u64::from(height)))
}

/// Whether `data`, or the start of it, is a JPEG's.
fn is_jpeg(data: &[u8]) -> bool {
    data.starts_with(&[0xff, 0xd8, 0xff])
}

/// A JPEG for libjpeg-turbo to read, which takes one for ended where its
/// data ends, and says so only in a warning that isn't passed on. It reads
/// no further than the marker of the end, so what follows that is no matter,
/// and other warnings, which many good images give, aren't either.
struct Jpeg<'a> {
    left: &'a [u8],
    /// Set when more is asked for than there is.
    cut_off: &'a Cell<bool>,
}

impl Read for Jpeg<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        self.left.read(into)
    }
}

impl BufRead for Jpeg<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.left.is_empty() {
            self.cut_off.set(true);
        }
        Ok(self.left)
    }

    fn consume(&mut self, amount: usize) {
        self.left.consume(amount);
    }
}

/// `data`, a JPEG that carries `profile`, decoded by libjpeg-turbo as
/// [`decode_at_least`] says but as stored, without its orientation; or
/// `None` when libjpeg-turbo cannot turn it into RGBA.
fn jpeg_at_least(
    data: Jpeg,
    width: u32,
    height: u32,
    profile: Option<&[u8]>,
) -> Option<Result<image::RgbaImage, DecodeError>> {
    // The marker of a scan, which compressed pixels can't contain.
    if data.left.windows(2).filter(|b| *b == [0xff, 0xda]).count() > MAX_SCANS {
        return None;
    }
    // libjpeg-turbo reports an error by unwinding out of the call, without
    // the panic hook, so a refused JPEG prints nothing; it falls back.
    let decode = || {
        let mut jpeg = mozjpeg::Decompress::new_reader(data).ok()?;
        use mozjpeg::ColorSpace::*;
        let space = match jpeg.color_space() {
            JCS_YCbCr | JCS_RGB => Some(Space::Rgb),
            JCS_GRAYSCALE => Some(Space::Grey),
            JCS_CMYK | JCS_YCCK => None,
            _ => return None,
        };
        let (full_width, full_height) = (jpeg.width() as u64, jpeg.height() as u64);
        let pixels = full_width * full_height;
        if pixels > MAX_JPEG_PIXELS {
            return Some(Err(DecodeError::TooManyPixels(pixels)));
        }
        // libjpeg-turbo makes n/8 of each side, rounded up.
        let eighth = |side: u64, n: u64| (side * n).div_ceil(8);
        let allowed = |n: &u64| eighth(full_width, *n) * eighth(full_height, *n) <= MAX_PIXELS;
        let largest = (1..=8).rev().find(allowed)?;
        let n = (1..largest)
            .find(|&n| {
                eighth(full_width, n) >= u64::from(width)
                    && eighth(full_height, n) >= u64::from(height)
            })
            .unwrap_or(largest);
        jpeg.scale(n as u8);
        let mut started = match space {
            Some(_) => jpeg.rgba().ok()?,
            None => jpeg.to_colorspace(JCS_CMYK).ok()?,
        };
        let (width, height) = (started.width() as u32, started.height() as u32);
        let pixels: Vec<u8> = started.read_scanlines().ok()?;
        started.finish().ok()?;
        let rgba = match space {
            Some(space) => in_srgb(pixels, space, profile)?,
            None => inks_in_srgb(pixels, profile)?,
        };
        // Every pixel's alpha is 255: already premultiplied.
        image::RgbaImage::from_raw(width, height, rgba).map(Ok)
    };
    // What a decode cut short leaves behind is that it was cut off.
    std::panic::catch_unwind(AssertUnwindSafe(decode))
        .ok()
        .flatten()
}

/// `image` scaled to `width` x `height` with Catmull-Rom. Its alpha must
/// already be premultiplied.
pub fn resized(image: image::RgbaImage, width: u32, height: u32) -> image::RgbaImage {
    if image.width() == width && image.height() == height {
        return image;
    }
    resized_from(&image, width, height)
}

/// [`resized`], from a borrowed image: its pixels are read where they
/// are, not copied first. Always a new image, even at the same size.
pub fn resized_from(image: &image::RgbaImage, width: u32, height: u32) -> image::RgbaImage {
    resized_part(image, (width, height), (0, 0), (width, height))
}

/// The part at `x`, `y` with `width` x `height` pixels of what
/// [`resized_from`] gives for `full`, without making the rest. The part has
/// to be inside it.
pub fn resized_part(
    image: &image::RgbaImage,
    full: (u32, u32),
    (x, y): (u32, u32),
    (width, height): (u32, u32),
) -> image::RgbaImage {
    let (source_width, source_height) = image.dimensions();
    // Where a side of the part starts in the source, and its length there.
    // Rounding must not take it past the end, which the resizer refuses.
    let side = |start: u32, length: u32, full: u32, source: u32| {
        let scale = f64::from(source) / f64::from(full);
        let start = f64::from(start) * scale;
        let length = (f64::from(length) * scale).min(f64::from(source) - start);
        (start, length)
    };
    let (left, source_part_width) = side(x, width, full.0, source_width);
    let (top, source_part_height) = side(y, height, full.1, source_height);
    let source = fast_image_resize::images::ImageRef::new(
        source_width,
        source_height,
        image.as_raw(),
        fast_image_resize::PixelType::U8x4,
    )
    .expect("an RGBA image is the right size");
    let mut destination =
        fast_image_resize::images::Image::new(width, height, fast_image_resize::PixelType::U8x4);
    // The pixels are already premultiplied; convolving them as they are is
    // the right thing, so the resizer must not scale them by alpha again.
    let mut options = fast_image_resize::ResizeOptions::new().resize_alg(
        fast_image_resize::ResizeAlg::Convolution(fast_image_resize::FilterType::CatmullRom),
    );
    options.mul_div_alpha = false;
    let options = options.crop(left, top, source_part_width, source_part_height);
    fast_image_resize::Resizer::new()
        .resize(&source, &mut destination, Some(&options))
        .expect("both images are RGBA");
    image::RgbaImage::from_raw(width, height, destination.into_vec())
        .expect("the resizer made the right size")
}

/// `image`'s pixels in the premultiplied form the engines carry.
pub fn premultiply(image: &mut image::RgbaImage) {
    for pixel in image.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        if alpha != 255 {
            for channel in &mut pixel.0[..3] {
                *channel = (u32::from(*channel) * alpha / 255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{
        crc32, exif_orientation, jpeg_claiming, jpeg_of_a_pattern, jpeg_of_inks, webp_turned,
    };
    use std::io::Cursor;

    fn png_1x1(pixel: [u8; 4]) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(1, 1, image::Rgba(pixel));
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    /// A 1x1 PNG whose IHDR claims `width` x `height`.
    fn png_claiming(width: u32, height: u32) -> Vec<u8> {
        let mut png = png_1x1([1, 2, 3, 255]);
        // Signature (8), length (4), "IHDR" (4), then the 13 data bytes.
        png[16..20].copy_from_slice(&width.to_be_bytes());
        png[20..24].copy_from_slice(&height.to_be_bytes());
        let crc = crc32(&png[12..29]);
        png[29..33].copy_from_slice(&crc.to_be_bytes());
        png
    }

    #[test]
    fn read_header_stops_at_the_header_cap() {
        let mut reader = Cursor::new(vec![0u8; (MAX_HEADER_BYTES * 2) as usize]);
        let (data, size) = read_header(&mut reader);
        assert_eq!(size, None);
        assert_eq!(data.len() as u64, MAX_HEADER_BYTES);
        assert_eq!(reader.position(), MAX_HEADER_BYTES);
    }

    #[test]
    fn read_header_finds_the_size() {
        let mut reader = Cursor::new(png_1x1([0, 0, 0, 255]));
        assert_eq!(read_header(&mut reader).1, Some((1, 1)));
    }

    #[test]
    fn decode_premultiplies() {
        let image = decode(&png_1x1([200, 100, 50, 128])).unwrap();
        let pixel = image.get_pixel(0, 0).0;
        for (got, want) in pixel.into_iter().zip([100u8, 50, 25, 128]) {
            assert!(got.abs_diff(want) <= 1, "{pixel:?}");
        }
    }

    #[test]
    fn decode_refuses_too_many_pixels() {
        let result = decode(&png_claiming(8000, 8000));
        assert!(
            matches!(result, Err(DecodeError::TooManyPixels(64_000_000))),
            "{result:?}"
        );
    }

    /// A 16x8 JPEG, red on the left half and blue on the right, with the
    /// EXIF `Orientation` tag set to `tag` (none for `None`).
    fn jpeg_red_blue(tag: Option<u16>) -> Vec<u8> {
        use image::ImageEncoder;

        let image = image::RgbImage::from_fn(16, 8, |x, _| {
            if x < 8 {
                image::Rgb([255, 0, 0])
            } else {
                image::Rgb([0, 0, 255])
            }
        });
        let mut out = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95);
        if let Some(tag) = tag {
            encoder.set_exif_metadata(exif_orientation(tag)).unwrap();
        }
        encoder
            .write_image(image.as_raw(), 16, 8, image::ExtendedColorType::Rgb8)
            .unwrap();
        out
    }

    fn is_red(pixel: [u8; 4]) -> bool {
        pixel[0] > 200 && pixel[2] < 60
    }

    #[test]
    fn orientation_reads_the_exif_tag() {
        use image::metadata::Orientation;

        assert_eq!(orientation(&jpeg_red_blue(Some(6))), Orientation::Rotate90);
        assert_eq!(orientation(&jpeg_red_blue(None)), Orientation::NoTransforms);
        assert_eq!(orientation(b"not an image"), Orientation::NoTransforms);
    }

    #[test]
    fn dimensions_are_the_size_as_shown() {
        assert_eq!(dimensions(&jpeg_red_blue(Some(6))), Some((8, 16)));
        assert_eq!(dimensions(&jpeg_red_blue(Some(3))), Some((16, 8)));
        assert_eq!(dimensions(&jpeg_red_blue(None)), Some((16, 8)));
    }

    #[test]
    fn decode_applies_the_orientation() {
        let turned = decode(&jpeg_red_blue(Some(6))).unwrap();
        assert_eq!(turned.dimensions(), (8, 16));
        // Turned 90° clockwise, the left (red) half is on top.
        assert!(
            is_red(turned.get_pixel(4, 2).0),
            "{:?}",
            turned.get_pixel(4, 2)
        );
        assert!(!is_red(turned.get_pixel(4, 13).0));

        let plain = decode(&jpeg_red_blue(None)).unwrap();
        assert_eq!(plain.dimensions(), (16, 8));
        assert!(is_red(plain.get_pixel(2, 4).0));
    }

    #[test]
    fn read_header_reads_on_through_an_exif_chunk_cut_short() {
        let webp = webp_turned(8 * 1024);
        let exif_at = webp.windows(4).position(|w| w == b"EXIF").unwrap();
        assert!(
            exif_at < 4_096 && 4_096 < webp.len(),
            "{exif_at} {}",
            webp.len()
        );

        let (_, size) = read_header(&mut Cursor::new(&webp));
        assert_eq!(size, Some((8, 16)));
        assert_eq!(decode(&webp).unwrap().dimensions(), (8, 16));
    }

    #[test]
    fn read_header_still_sizes_an_image_whose_exif_chunk_is_cut_off() {
        let mut webp = webp_turned(8 * 1024);
        webp.truncate(5_000);
        let (_, size) = read_header(&mut Cursor::new(&webp));
        assert_eq!(size, Some((16, 8)));
    }

    #[test]
    fn oriented_turns_and_flips_for_each_tag() {
        use image::metadata::Orientation;

        // 2x2, rows top to bottom: A B / C D.
        let px = |v: u8| image::Rgba([v, 0, 0, 255]);
        let (a, b, c, d) = (1, 2, 3, 4);
        let source =
            image::RgbaImage::from_fn(2, 2, |x, y| px([[a, b], [c, d]][y as usize][x as usize]));
        let cases = [
            (Orientation::NoTransforms, [[a, b], [c, d]]),
            (Orientation::FlipHorizontal, [[b, a], [d, c]]),
            (Orientation::Rotate180, [[d, c], [b, a]]),
            (Orientation::FlipVertical, [[c, d], [a, b]]),
            (Orientation::Rotate90FlipH, [[a, c], [b, d]]),
            (Orientation::Rotate90, [[c, a], [d, b]]),
            (Orientation::Rotate270FlipH, [[d, b], [c, a]]),
            (Orientation::Rotate270, [[b, d], [a, c]]),
        ];
        for (orientation, rows) in cases {
            let out = oriented(source.clone(), orientation);
            let got: Vec<u8> = out.pixels().map(|p| p.0[0]).collect();
            assert_eq!(got, rows.concat(), "{orientation:?}");
        }

        let wide = image::RgbaImage::from_pixel(3, 1, px(0));
        assert_eq!(
            oriented(wide.clone(), Orientation::Rotate90).dimensions(),
            (1, 3)
        );
        assert_eq!(oriented(wide, Orientation::Rotate180).dimensions(), (3, 1));
    }

    const ORANGE: [u8; 3] = [200, 100, 50];

    /// A `width` x `height` JPEG of one colour.
    fn jpeg(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
        let image = image::RgbImage::from_pixel(width, height, image::Rgb(rgb));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95)
            .encode_image(&image)
            .unwrap();
        out
    }

    /// [`jpeg_of_inks`], stored as they are.
    fn cmyk_jpeg(width: u32, height: u32, ink: [u8; 4]) -> Vec<u8> {
        jpeg_of_inks(width, height, ink, mozjpeg::ColorSpace::JCS_CMYK)
    }

    fn assert_solid(image: &image::RgbaImage, rgb: [u8; 3]) {
        for pixel in image.pixels() {
            for (got, want) in pixel.0.into_iter().zip([rgb[0], rgb[1], rgb[2], 255]) {
                assert!(got.abs_diff(want) <= 4, "{:?} is not {rgb:?}", pixel.0);
            }
        }
    }

    #[test]
    fn a_jpeg_decodes_at_the_smallest_eighth_that_covers_the_request() {
        let data = jpeg(64, 48, ORANGE);
        for (asked, decoded) in [
            ((8, 6), (8, 6)),
            ((9, 6), (16, 12)),
            ((8, 7), (16, 12)),
            ((33, 1), (40, 30)),
            ((64, 48), (64, 48)),
            ((100, 100), (64, 48)),
        ] {
            let image = decode_at_least(&data, asked.0, asked.1).unwrap();
            assert_eq!(image.dimensions(), decoded, "asked for {asked:?}");
            assert_solid(&image, ORANGE);
        }
    }

    #[test]
    fn a_turned_jpeg_decodes_small_and_turned() {
        // 16x8 stored, shown 8x16. Asked for 4x9 as shown, it is 9x4 as
        // stored: 5/8 of it, 10x5, shown 5x10.
        let image = decode_at_least(&jpeg_red_blue(Some(6)), 4, 9).unwrap();
        assert_eq!(image.dimensions(), (5, 10));
        // Turned 90° clockwise, the left (red) half is on top.
        assert!(
            is_red(image.get_pixel(2, 1).0),
            "{:?}",
            image.get_pixel(2, 1)
        );
        assert!(
            !is_red(image.get_pixel(2, 8).0),
            "{:?}",
            image.get_pixel(2, 8)
        );
    }

    #[test]
    fn a_greyscale_jpeg_decodes_small() {
        let grey = image::GrayImage::from_pixel(64, 48, image::Luma([90]));
        let mut data = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 95)
            .encode_image(&grey)
            .unwrap();
        let image = decode_at_least(&data, 8, 6).unwrap();
        assert_eq!(image.dimensions(), (8, 6));
        assert_solid(&image, [90, 90, 90]);
    }

    #[test]
    fn a_png_decodes_whole_and_premultiplied() {
        let image = decode_at_least(&png_1x1([200, 100, 50, 128]), 1, 1).unwrap();
        assert_eq!(image, decode_whole(&png_1x1([200, 100, 50, 128])).unwrap());
    }

    #[test]
    fn a_cmyk_jpeg_decodes_small() {
        let image = decode_at_least(&cmyk_jpeg(64, 48, [0, 100, 155, 55]), 8, 6).unwrap();
        assert_eq!(image.dimensions(), (8, 6));
    }

    /// Ink is duller than a screen's own colours: a page of cyan ink is no
    /// (0, 255, 255).
    #[test]
    fn a_cmyk_jpeg_has_the_colours_of_its_inks() {
        for (ink, rgb) in [
            ([0, 0, 0, 0], [255, 255, 255]),
            ([255, 0, 0, 0], [0, 173, 239]),
            ([0, 255, 0, 0], [236, 0, 140]),
            ([0, 0, 255, 0], [255, 242, 0]),
            ([0, 0, 0, 255], [35, 31, 32]),
        ] {
            for stored_as in [mozjpeg::ColorSpace::JCS_CMYK, mozjpeg::ColorSpace::JCS_YCCK] {
                let data = jpeg_of_inks(16, 16, ink, stored_as);
                for image in [
                    decode(&data).unwrap(),
                    decode_at_least(&data, 2, 2).unwrap(),
                ] {
                    let pixel = image.get_pixel(0, 0).0;
                    for (got, want) in pixel.into_iter().zip(rgb) {
                        assert!(
                            got.abs_diff(want) <= 12,
                            "ink {ink:?} is {pixel:?}, not {rgb:?}"
                        );
                    }
                    assert_eq!(pixel[3], 255);
                }
            }
        }
    }

    #[test]
    fn a_jpeg_cut_off_in_its_header_fails_as_decode_whole_does() {
        let data = jpeg(64, 48, ORANGE);
        let cut = &data[..40];
        let result = decode_at_least(cut, 8, 6);
        assert!(result.is_err());
        assert_eq!(result, decode_whole(cut));
    }

    #[test]
    fn a_jpeg_that_is_cut_off_says_so() {
        for progressive in [false, true] {
            let whole = jpeg_of_a_pattern(progressive);
            let decoded = decode_file(&whole).unwrap();
            assert!(!decoded.cut_off);
            // What follows the end is no part of it.
            let trailed = [&whole[..], &[0; 100]].concat();
            let same = decode_file(&trailed).unwrap();
            assert!(!same.cut_off && same.image == decoded.image);
            // Wherever it is cut, from its first scan on.
            let scan = whole.windows(2).position(|b| b == [0xff, 0xda]).unwrap();
            let mut drawn = 0;
            for len in scan..whole.len() {
                // As one that has its full length, but isn't filled in.
                let mut zeros = whole[..len].to_vec();
                zeros.resize(whole.len(), 0);
                for cut in [&whole[..len], &zeros] {
                    if let Ok(part) = decode_file(cut) {
                        assert!(part.cut_off, "{len} of {}: {progressive}", whole.len());
                        drawn += 1;
                    }
                }
            }
            assert!(drawn > whole.len() - scan, "{drawn}");
        }
    }

    #[test]
    fn any_other_image_that_is_cut_off_fails() {
        use image::ImageFormat::*;
        let pattern = image::RgbImage::from_fn(64, 64, |x, y| {
            image::Rgb([x * y, x * x + y, y * 7].map(|c| c as u8))
        });
        for format in [Png, Gif, WebP, Bmp, Tiff] {
            let mut data = Cursor::new(Vec::new());
            pattern.write_to(&mut data, format).unwrap();
            let data = data.into_inner();
            assert!(!decode_file(&data).unwrap().cut_off, "{format:?}");
            for eighths in 1..8 {
                let cut = &data[..data.len() * eighths / 8];
                assert!(decode_file(cut).is_err(), "{eighths}/8 of {format:?}");
            }
        }
    }

    #[test]
    fn a_jpeg_over_the_pixel_cap_decodes_under_it() {
        let data = jpeg_claiming(8000, 8000, None);
        let small = decode_at_least(&data, 900, 900).unwrap();
        assert_eq!(small.dimensions(), (1000, 1000));
        // Six eighths would be 36 megapixels.
        let largest = decode_at_least(&data, 8000, 8000).unwrap();
        assert_eq!(largest.dimensions(), (5000, 5000));
        assert_eq!(decode(&data).unwrap().dimensions(), (5000, 5000));
    }

    /// A few bytes a scan, and each goes over the whole image.
    #[test]
    fn a_jpeg_of_very_many_scans_is_refused() {
        let mut compress = mozjpeg::Compress::new(mozjpeg::ColorSpace::JCS_GRAYSCALE);
        compress.set_size(16, 16);
        compress.set_progressive_mode();
        let mut started = compress.start_compress(Vec::new()).unwrap();
        started.write_scanlines(&[90; 256]).unwrap();
        let data = started.finish().unwrap();
        assert!(decode(&data).is_ok());

        let scan = data.windows(2).rposition(|b| b == [0xff, 0xda]).unwrap();
        let end = data.len() - 2;
        let mut many = data[..end].to_vec();
        for _ in 0..MAX_SCANS {
            many.extend_from_slice(&data[scan..end]);
        }
        many.extend_from_slice(&data[end..]);
        let cut_off = &Cell::new(false);
        let jpeg = Jpeg {
            left: &many,
            cut_off,
        };
        assert!(jpeg_at_least(jpeg, 1, 1, None).is_none());
        assert!(decode(&many).is_err());
    }

    /// Its size is not what is wrong with it.
    #[test]
    fn a_damaged_jpeg_over_the_pixel_cap_is_not_called_too_large() {
        let mut data = jpeg_claiming(8000, 8000, None);
        // The scan names a table that isn't there.
        let scan = data.windows(2).position(|b| b == [0xff, 0xda]).unwrap();
        data[scan + 6] = 0x33;
        let result = decode(&data);
        assert!(matches!(result, Err(DecodeError::Image(_))), "{result:?}");
    }

    #[test]
    fn a_jpeg_far_over_the_pixel_cap_is_refused() {
        let result = decode_at_least(&jpeg_claiming(12_000, 12_000, None), 8, 8);
        assert!(
            matches!(result, Err(DecodeError::TooManyPixels(144_000_000))),
            "{result:?}"
        );
    }

    #[test]
    fn resized_keeps_a_solid_colour() {
        let solid = image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]));
        let out = resized(solid, 2, 2);
        assert_eq!(out.dimensions(), (2, 2));
        for pixel in out.pixels() {
            assert_eq!(pixel.0, [10, 20, 30, 255]);
        }
    }
}
