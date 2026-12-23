//! Images made in tests, here and in the crates that read them.

use image::ImageEncoder;

/// A raw EXIF chunk (big-endian TIFF) holding only `Orientation`.
pub(crate) fn exif_orientation(value: u16) -> Vec<u8> {
    let mut exif = b"MM\x00\x2a\x00\x00\x00\x08".to_vec();
    exif.extend_from_slice(&1u16.to_be_bytes()); // one entry
    exif.extend_from_slice(&0x0112u16.to_be_bytes()); // Orientation
    exif.extend_from_slice(&3u16.to_be_bytes()); // SHORT
    exif.extend_from_slice(&1u32.to_be_bytes()); // one value
    exif.extend_from_slice(&value.to_be_bytes());
    exif.extend_from_slice(&[0, 0]); // padding to four bytes
    exif.extend_from_slice(&0u32.to_be_bytes()); // no next IFD
    exif
}

/// An 8x8 orange JPEG whose header claims `width` x `height`: the decoder
/// makes up the pixels missing. With `orientation` for its EXIF tag, if any.
pub fn jpeg_claiming(width: u16, height: u16, orientation: Option<u16>) -> Vec<u8> {
    let mut data = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 95);
    if let Some(tag) = orientation {
        encoder.set_exif_metadata(exif_orientation(tag)).unwrap();
    }
    encoder
        .write_image(
            &[200, 100, 50].repeat(64),
            8,
            8,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    // The baseline frame header: FFC0, length, precision, height, width.
    let sof = data
        .windows(2)
        .position(|bytes| bytes == [0xff, 0xc0])
        .expect("a baseline frame");
    data[sof + 5..sof + 7].copy_from_slice(&height.to_be_bytes());
    data[sof + 7..sof + 9].copy_from_slice(&width.to_be_bytes());
    data
}

/// A 64x64 JPEG of a pattern in grey, `progressive` or in one scan.
pub fn jpeg_of_a_pattern(progressive: bool) -> Vec<u8> {
    let mut compress = mozjpeg::Compress::new(mozjpeg::ColorSpace::JCS_GRAYSCALE);
    compress.set_size(64, 64);
    if progressive {
        compress.set_progressive_mode();
    }
    let mut started = compress.start_compress(Vec::new()).unwrap();
    let pixels: Vec<u8> = (0..64 * 64u32).map(|n| (n * n / 64) as u8).collect();
    started.write_scanlines(&pixels).unwrap();
    started.finish().unwrap()
}

/// A `width` x `height` CMYK JPEG of one colour, `ink` being 255 where
/// it is solid. Stored the other way round, as Adobe's programs do.
#[cfg(test)]
pub(crate) fn jpeg_of_inks(
    width: u32,
    height: u32,
    ink: [u8; 4],
    stored_as: mozjpeg::ColorSpace,
) -> Vec<u8> {
    let mut compress = mozjpeg::Compress::new(mozjpeg::ColorSpace::JCS_CMYK);
    compress.set_color_space(stored_as);
    compress.set_size(width as usize, height as usize);
    let mut started = compress.start_compress(Vec::new()).unwrap();
    let pixels = ink.map(|ink| 255 - ink).repeat((width * height) as usize);
    started.write_scanlines(&pixels).unwrap();
    started.finish().unwrap()
}

/// `jpeg` with an APP2 segment for each of `parts`, before all others.
#[cfg(test)]
pub(crate) fn with_app2(jpeg: &[u8], parts: &[Vec<u8>]) -> Vec<u8> {
    let mut out = jpeg[..2].to_vec();
    for part in parts {
        out.extend([0xff, 0xe2]);
        out.extend((part.len() as u16 + 2).to_be_bytes());
        out.extend(part);
    }
    out.extend(&jpeg[2..]);
    out
}

/// A 16x8 lossless WebP with an EXIF chunk saying `Orientation=6`,
/// padded to `exif_len` bytes. WebP puts EXIF after the image data.
pub fn webp_turned(exif_len: usize) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(16, 8, image::Rgba([255, 0, 0, 255]));
    let mut exif = exif_orientation(6);
    exif.resize(exif_len, 0);
    let mut out = Vec::new();
    let mut encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
    encoder.set_exif_metadata(exif).unwrap();
    encoder
        .write_image(image.as_raw(), 16, 8, image::ExtendedColorType::Rgba8)
        .unwrap();
    out
}

/// `webp` with chunks of `size` bytes that mean nothing, `count` of them,
/// before its EXIF: with the pixels, all that is between header and EXIF.
pub fn webp_with_junk(webp: &[u8], size: u32, count: usize) -> Vec<u8> {
    let exif = webp.windows(4).position(|w| w == b"EXIF").expect("EXIF");
    let mut out = webp[..exif].to_vec();
    for _ in 0..count {
        out.extend(b"JUNK");
        out.extend(size.to_le_bytes());
        out.resize(out.len() + size as usize, 0);
    }
    out.extend(&webp[exif..]);
    let riff = out.len() as u32 - 8;
    out[4..8].copy_from_slice(&riff.to_le_bytes());
    out
}

/// A grey TIFF, with its directory after its pixels.
pub fn tiff(width: u32, height: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::GrayImage::new(width, height)
        .write_to(&mut out, image::ImageFormat::Tiff)
        .unwrap();
    out.into_inner()
}

/// The checksum of a PNG chunk: of its name and `data` together.
#[cfg(test)]
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}
