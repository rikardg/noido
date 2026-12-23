//! noido comic-archive engine: CBZ (a ZIP of images), read with `zip` and
//! decoded by `noido-image`: libjpeg-turbo for JPEGs, `image` otherwise.
//!
//! Pages are the archive's images, in natural order of their names, and a
//! page is as many points as the image is pixels. Renders above that size
//! return the image's own pixels rather than an upscale: a raster page has
//! no more detail, and the frontend's texture budget should not pay for it.

use std::cmp::Ordering;
use std::io::{Cursor, Read};

use noido_engine::{
    Date, DatePrecision, Document, EngineError, Format, PdfBytes, PdfEngine, PixelRect, Properties,
    Rgba8Image, Size,
};
use noido_image::{MAX_ENTRY_BYTES, MAX_PIXELS};
use zip::ZipArchive;

/// A ridiculous number of entries is not a comic, and listing them all would
/// be work an archive should not be able to ask for.
const MAX_ENTRIES: usize = 20_000;
/// ComicInfo.xml is a few kilobytes; a megabyte is already generous, and the
/// read must be bounded even when the entry's declared size lies.
const MAX_COMIC_INFO_BYTES: u64 = 1024 * 1024;

/// A CBZ document engine.
#[derive(Clone, Copy, Debug, Default)]
pub struct ComicEngine;

impl PdfEngine for ComicEngine {
    fn open(&self, bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        let mut zip = archive(&bytes)?;
        if zip.len() > MAX_ENTRIES {
            return Err(EngineError::Open(format!(
                "not a readable CBZ: the archive has {} entries, more than a comic",
                zip.len()
            )));
        }
        let mut pages = Vec::new();
        let mut properties = Properties {
            format: Format::Comic,
            ..Properties::default()
        };
        let mut read_info = false;
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).map_err(zip_error)?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().map_err(zip_error)?.into_owned();
            if junk(&name) {
                continue;
            }
            if is_comic_info(&name) {
                if !read_info {
                    if let Some(xml) = read_capped(&mut entry, MAX_COMIC_INFO_BYTES) {
                        properties = parse_comic_info(&xml);
                    }
                    read_info = true;
                }
                continue;
            }
            let size = match sniff(&mut entry, &name) {
                Sniffed::Image { width, height } => Size {
                    width: width as f32,
                    height: height as f32,
                },
                // Keep the entry in the book so its place, number and spread
                // pairing stay right; rendering it reports the failure.
                Sniffed::Unreadable => Size {
                    width: 1.0,
                    height: 1.0,
                },
                Sniffed::NotAnImage => continue,
            };
            pages.push(Page {
                index,
                number: 0,
                name,
                size,
            });
        }
        if pages.is_empty() {
            return Err(EngineError::Open(
                "not a readable CBZ: no images in the archive".into(),
            ));
        }
        pages.sort_by(|a, b| natural_cmp(&a.name, &b.name).then(a.index.cmp(&b.index)));
        for (number, page) in pages.iter_mut().enumerate() {
            page.number = number;
        }
        Ok(Box::new(ComicDocument {
            bytes,
            pages,
            properties,
        }))
    }
}

struct Page {
    /// The entry's index in the archive.
    index: usize,
    /// The page's place in the book, 0-based, after natural sorting.
    number: usize,
    name: String,
    /// One point per image pixel. At 100% on a 2x display the renderer
    /// requests four times the source area (a 2456x3375 page is 133 MB),
    /// but `render_page` returns the image's own 33 MB; fit-width requests
    /// the window's pixels, not the page's. The texture budget bills the
    /// request, so it may keep fewer pages than the returned textures
    /// would allow.
    size: Size,
}

struct ComicDocument {
    bytes: PdfBytes,
    pages: Vec<Page>,
    properties: Properties,
}

impl ComicDocument {
    fn page(&self, page: usize) -> Result<&Page, EngineError> {
        self.pages.get(page).ok_or(EngineError::PageOutOfRange {
            page,
            count: self.pages.len(),
        })
    }

    fn archive(&self) -> Result<ZipArchive<Cursor<&[u8]>>, EngineError> {
        archive(&self.bytes)
    }

    /// `page`'s image, decoded at no less than `width` x `height` where its
    /// format allows less than the whole image.
    fn decode(
        &self,
        page: &Page,
        width: u32,
        height: u32,
    ) -> Result<image::RgbaImage, EngineError> {
        let mut zip = self.archive()?;
        let mut entry = zip.by_index(page.index).map_err(zip_error)?;
        if entry.size() > MAX_ENTRY_BYTES {
            return Err(EngineError::Render(format!(
                "page {} is {} MB, too large",
                page.number + 1,
                entry.size() / (1024 * 1024)
            )));
        }
        let too_large = EngineError::TooLarge {
            width: page.size.width as u32,
            height: page.size.height as u32,
        };
        let failed = |e| EngineError::Render(format!("page {}: {e}", page.number + 1));
        let mut data = Vec::new();
        entry
            .by_ref()
            .take(3)
            .read_to_end(&mut data)
            .map_err(failed)?;
        // Only a JPEG can be decoded smaller; the rest needn't be read.
        let pixels = page.size.width as u64 * page.size.height as u64;
        if pixels > MAX_PIXELS && !noido_image::is_jpeg(&data) {
            return Err(too_large);
        }
        data.reserve_exact(entry.size() as usize);
        entry.read_to_end(&mut data).map_err(failed)?;
        let image = noido_image::decode_at_least(&data, width, height).map_err(|e| match e {
            noido_image::DecodeError::TooManyPixels(_) => too_large,
            noido_image::DecodeError::Image(e) => {
                EngineError::Render(format!("page {}: {e}", page.number + 1))
            }
        })?;
        #[cfg(test)]
        DECODED.set(Some(image.dimensions()));
        Ok(image)
    }
}

#[cfg(test)]
thread_local! {
    /// The size the last page this thread decoded came out at.
    static DECODED: std::cell::Cell<Option<(u32, u32)>> = const { std::cell::Cell::new(None) };
}

impl Document for ComicDocument {
    fn page_count(&self) -> usize {
        self.pages.len()
    }

    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        Ok(self.page(page)?.size)
    }

    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        rect: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        let page = self.page(page)?;
        // A tile is asked for at zoom: all the image has.
        let image = self.decode(page, u32::MAX, u32::MAX)?;
        let scale = scale.max(0.0);
        let width = ((page.size.width * scale).round() as u32).max(1);
        let height = ((page.size.height * scale).round() as u32).max(1);
        if u64::from(width) * u64::from(height) > MAX_PIXELS {
            return Err(EngineError::TooLarge { width, height });
        }
        let full = noido_image::resized(image, width, height);
        let x = rect.x.min(full.width().saturating_sub(1));
        let y = rect.y.min(full.height().saturating_sub(1));
        let width = rect.width.min(full.width() - x);
        let height = rect.height.min(full.height() - y);
        if width == 0 || height == 0 {
            return Err(EngineError::Render("empty tile".into()));
        }
        let stride = full.width() as usize * 4;
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        for row in y..y + height {
            let start = row as usize * stride + x as usize * 4;
            pixels.extend_from_slice(&full.as_raw()[start..start + width as usize * 4]);
        }
        Rgba8Image::from_premultiplied(width, height, pixels)
            .ok_or_else(|| EngineError::Render("tile size".into()))
    }

    fn render_page(&self, page: usize, width: u32, height: u32) -> Result<Rgba8Image, EngineError> {
        let page = self.page(page)?;
        // The size comes from the image's header, read at open, so the image
        // is decoded no larger than it will be returned.
        let source_width = page.size.width.max(1.0);
        let source_height = page.size.height.max(1.0);
        // Never upscale: the extra pixels carry no detail, and the reader
        // pays for them in texture budget.
        let scale = (width.max(1) as f32 / source_width)
            .min(height.max(1) as f32 / source_height)
            .min(1.0);
        let width = ((source_width * scale).round() as u32).max(1);
        let height = ((source_height * scale).round() as u32).max(1);
        let image = self.decode(page, width, height)?;
        // Smaller than asked for, if the image is over the pixel cap.
        let (width, height) = (width.min(image.width()), height.min(image.height()));
        let image = noido_image::resized(image, width, height);
        Rgba8Image::from_premultiplied(width, height, image.into_raw())
            .ok_or_else(|| EngineError::Render("page size".into()))
    }

    fn properties(&self) -> Properties {
        self.properties.clone()
    }
}

fn archive(bytes: &PdfBytes) -> Result<ZipArchive<Cursor<&[u8]>>, EngineError> {
    ZipArchive::new(Cursor::new(&bytes[..]))
        .map_err(|e| EngineError::Open(format!("not a readable CBZ: {e}")))
}

fn zip_error(error: zip::result::ZipError) -> EngineError {
    EngineError::Open(format!("not a readable CBZ: {error}"))
}

/// Files a comic archive carries around its pages, not pages themselves.
fn junk(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("__macosx/")
        || lower == ".ds_store"
        || lower.ends_with("/.ds_store")
        || name
            .rsplit('/')
            .next()
            .is_some_and(|file| file.starts_with("._"))
}

fn is_comic_info(name: &str) -> bool {
    name.rsplit('/')
        .next()
        .is_some_and(|file| file.eq_ignore_ascii_case("ComicInfo.xml"))
}

/// What an archive entry looks like from its first bytes.
enum Sniffed {
    /// A readable image header, with the image's size.
    Image { width: u32, height: u32 },
    /// The entry looks like an image but its header could not be read; keep
    /// it as a page that fails, rather than making the page disappear.
    Unreadable,
    /// Not an image, so not a page.
    NotAnImage,
}

/// Reads at most `cap` bytes from `entry` as UTF-8. `None` when the entry is
/// larger than the cap, is not UTF-8, or cannot be read.
fn read_capped(entry: &mut impl Read, cap: u64) -> Option<String> {
    let mut bytes = Vec::new();
    entry.take(cap + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > cap {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// The image's size from as much of its header as it takes, without decoding
/// the pixels. An image whose header cannot be read is `Unreadable`, not
/// skipped; a non-image is `NotAnImage`.
fn sniff(entry: &mut impl Read, name: &str) -> Sniffed {
    let (data, size) = noido_image::read_header(entry);
    if let Some((width, height)) = size {
        return Sniffed::Image { width, height };
    }
    if looks_like_image(&data) || looks_like_image_name(name) {
        Sniffed::Unreadable
    } else {
        Sniffed::NotAnImage
    }
}

fn looks_like_image(data: &[u8]) -> bool {
    image::guess_format(data).is_ok()
}

fn looks_like_image_name(name: &str) -> bool {
    matches!(
        name.rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff"
    )
}

/// The text of the first `tag` in a ComicInfo document.
fn parse_comic_info(xml: &str) -> Properties {
    let Ok(document) = roxmltree::Document::parse(xml) else {
        return Properties {
            format: Format::Comic,
            ..Properties::default()
        };
    };
    let text = |tag: &str| {
        document
            .descendants()
            .find(|node| node.is_element() && node.tag_name().name() == tag)
            .and_then(|node| node.text())
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    // ComicInfo writes -1 for a number that is not known.
    let known = |tag: &str| text(tag).filter(|text| text != "-1");
    let number = |tag: &str| text(tag).and_then(|text| text.parse::<u16>().ok());
    let created = number("Year").map(|year| {
        // A day counts only within a month.
        let month = number("Month");
        let day = month.and(number("Day"));
        Date {
            year,
            month: month.unwrap_or(1).clamp(1, 12) as u8,
            day: day.unwrap_or(1).clamp(1, 31) as u8,
            hour: 0,
            minute: 0,
            second: 0,
            utc_offset: None,
            precision: match (month, day) {
                (None, _) => DatePrecision::Year,
                (Some(_), None) => DatePrecision::Month,
                (Some(_), Some(_)) => DatePrecision::Day,
            },
        }
    });
    Properties {
        format: Format::Comic,
        title: text("Title"),
        series: text("Series"),
        volume: known("Volume"),
        number: known("Number"),
        count: known("Count").and_then(|count| count.parse().ok()),
        author: text("Writer"),
        publisher: text("Publisher"),
        subject: text("Summary"),
        keywords: text("Genre").or_else(|| text("Tags")),
        created,
        ..Properties::default()
    }
}

/// Natural order, case-insensitively: `page2` before `page10`.
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (a_bytes, b_bytes) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a_bytes[i].is_ascii_digit() && b_bytes[j].is_ascii_digit() {
            let (start_i, start_j) = (i, j);
            while i < a.len() && a_bytes[i].is_ascii_digit() {
                i += 1;
            }
            while j < b.len() && b_bytes[j].is_ascii_digit() {
                j += 1;
            }
            let (run_a, run_b) = (&a_bytes[start_i..i], &b_bytes[start_j..j]);
            let trimmed_a = trim_zeros(run_a);
            let trimmed_b = trim_zeros(run_b);
            let order = trimmed_a
                .len()
                .cmp(&trimmed_b.len())
                .then_with(|| trimmed_a.cmp(trimmed_b))
                .then_with(|| run_a.len().cmp(&run_b.len()));
            if order != Ordering::Equal {
                return order;
            }
        } else {
            let (char_a, char_b) = (a[i..].chars().next(), b[j..].chars().next());
            let (Some(char_a), Some(char_b)) = (char_a, char_b) else {
                break;
            };
            let order = char_a.cmp(&char_b);
            if order != Ordering::Equal {
                return order;
            }
            i += char_a.len_utf8();
            j += char_b.len_utf8();
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

fn trim_zeros(run: &[u8]) -> &[u8] {
    let first = run.iter().position(|&byte| byte != b'0');
    first.map_or(&run[run.len()..], |first| &run[first..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comic_date_keeps_its_precision() {
        let precision = |fields: &str| {
            parse_comic_info(&format!("<ComicInfo>{fields}</ComicInfo>"))
                .created
                .map(|d| d.precision)
        };
        assert_eq!(precision("<Year>2024</Year>"), Some(DatePrecision::Year));
        assert_eq!(
            precision("<Year>2024</Year><Month>3</Month>"),
            Some(DatePrecision::Month)
        );
        assert_eq!(
            precision("<Year>2024</Year><Month>3</Month><Day>5</Day>"),
            Some(DatePrecision::Day)
        );
        // A day without a month says no more than the year.
        assert_eq!(
            precision("<Year>2024</Year><Day>5</Day>"),
            Some(DatePrecision::Year)
        );
    }

    #[test]
    fn a_comic_says_where_in_its_series_it_is() {
        let read = |fields: &str| parse_comic_info(&format!("<ComicInfo>{fields}</ComicInfo>"));
        let p = read(
            "<Series> Harbour Lights </Series><Number>5</Number><Count>12</Count>\
             <Volume>2</Volume><Publisher>Small &amp; Press</Publisher>",
        );
        assert_eq!(p.series.as_deref(), Some("Harbour Lights"));
        assert_eq!(p.volume.as_deref(), Some("2"));
        assert_eq!(p.number.as_deref(), Some("5"));
        assert_eq!(p.count, Some(12));
        assert_eq!(p.publisher.as_deref(), Some("Small & Press"));
        // A number is text.
        for number in ["1.5", "\u{bd}", "Annual 1", "0", "007"] {
            let p = read(&format!("<Number>{number}</Number>"));
            assert_eq!(p.number.as_deref(), Some(number));
        }
    }

    #[test]
    fn a_comic_s_unknown_numbers_are_left_out() {
        for unknown in ["-1", " -1 ", "", " "] {
            let p = parse_comic_info(&format!(
                "<ComicInfo><Number>{unknown}</Number><Volume>{unknown}</Volume>\
                 <Count>{unknown}</Count></ComicInfo>"
            ));
            assert_eq!((p.number, p.volume, p.count), (None, None, None));
        }
        let count = |text| parse_comic_info(&format!("<a><Count>{text}</Count></a>")).count;
        assert_eq!(count("many"), None);
        assert_eq!(count("99999999999"), None);
    }

    #[test]
    fn sniffing_a_non_image_is_not_an_image() {
        use std::io::Cursor;

        let mut reader = Cursor::new(vec![0u8; 1024]);
        assert!(matches!(
            sniff(&mut reader, "notes.txt"),
            Sniffed::NotAnImage
        ));
    }

    #[test]
    fn natural_order_counts_runs_of_digits() {
        assert_eq!(natural_cmp("page2", "page10"), Ordering::Less);
        assert_eq!(natural_cmp("page10", "page2"), Ordering::Greater);
        assert_eq!(natural_cmp("Page2", "page10"), Ordering::Less);
        assert_eq!(natural_cmp("page02", "page2"), Ordering::Greater);
        assert_eq!(natural_cmp("page2", "page02"), Ordering::Less);
        assert_eq!(natural_cmp("pages/1.png", "pages/10.png"), Ordering::Less);
        assert_eq!(natural_cmp("page2a", "page2b"), Ordering::Less);
    }

    #[test]
    fn a_capped_read_refuses_text_over_its_cap() {
        use std::io::Cursor;

        let mut over = Cursor::new(vec![b'a'; 9]);
        assert_eq!(read_capped(&mut over, 8), None);
        let mut under = Cursor::new(b"abcd".to_vec());
        assert_eq!(read_capped(&mut under, 8).as_deref(), Some("abcd"));
    }

    #[test]
    fn a_jpeg_page_rendered_small_is_decoded_small() {
        use std::io::{Cursor, Write};

        let page = image::RgbImage::from_pixel(64, 48, image::Rgb([200, 100, 50]));
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95)
            .encode_image(&page)
            .unwrap();
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file("1.jpg", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&jpeg).unwrap();
        let bytes = writer.finish().unwrap().into_inner();
        let doc = ComicEngine.open(PdfBytes::from(bytes)).unwrap();

        doc.render_page(0, 12, 9).unwrap();
        assert_eq!(DECODED.get(), Some((16, 12)));
        doc.render_page(0, 64, 48).unwrap();
        assert_eq!(DECODED.get(), Some((64, 48)));
    }

    #[test]
    fn junk_is_not_a_page() {
        assert!(junk("__MACOSX/._1.png"));
        assert!(junk("pages/.DS_Store"));
        assert!(junk("._1.png"));
        assert!(!junk("pages/1.png"));
    }
}
