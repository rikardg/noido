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
