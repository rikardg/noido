/// A size in PDF points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

/// A rectangle in the pixel space of a page rendered at a given scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// A premultiplied RGBA8 image, row-major, without row padding.
#[derive(Clone, Debug)]
pub struct Rgba8Image {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Rgba8Image {
    /// Returns `None` unless `pixels` holds exactly `width * height` RGBA pixels.
    pub fn from_premultiplied(width: u32, height: u32, pixels: Vec<u8>) -> Option<Self> {
        let expected = width as usize * height as usize * 4;
        (pixels.len() == expected).then_some(Self {
            width,
            height,
            pixels,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// The pixel at (`x`, `y`). Panics if out of bounds.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        self.pixels[i..i + 4].try_into().unwrap()
    }
}

/// A point on a page in PDF points, origin top-left, y down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// A glyph's outline on the page. Corners in order: start-bottom, end-bottom,
/// end-top, start-top, along the writing direction; bottom is the descent
/// side. A quad rather than a rectangle, so rotated text keeps its shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub corners: [Point; 4],
}

impl Quad {
    /// The top-left and bottom-right corners of the smallest upright
    /// rectangle holding the quad.
    pub fn bounds(&self) -> (Point, Point) {
        let mut min = self.corners[0];
        let mut max = self.corners[0];
        for c in &self.corners[1..] {
            min.x = min.x.min(c.x);
            min.y = min.y.min(c.y);
            max.x = max.x.max(c.x);
            max.y = max.y.max(c.y);
        }
        (min, max)
    }
}

/// One glyph drawn on a page, in content-stream order.
#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    /// Its Unicode text: possibly several characters (a ligature), empty
    /// when the font doesn't say.
    pub text: String,
    /// Where its baseline starts.
    pub origin: Point,
    /// The font size: the em, in points.
    pub size: f32,
    pub quad: Quad,
    /// Drawn invisibly, as OCR text layers are.
    pub invisible: bool,
    /// Which drawing of a text-showing operator (one Tj or TJ) it came
    /// from: glyphs of one run share the number, counted up from 0 on each
    /// page. A run has one font, size and letter-spacing. Text drawn both
    /// filled and stroked is one run: the stroke repeats the fill.
    pub run: u32,
}

/// An upright rectangle on the page, in PDF points from its top-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    /// How far the point (`x`, `y`) is from it; 0 inside it and at its edge,
    /// and NaN if the point has one.
    pub fn distance(&self, x: f32, y: f32) -> f32 {
        // `max` would leave it out, and the point would seem to be inside.
        if x.is_nan() || y.is_nan() {
            return f32::NAN;
        }
        let gap = |from: f32, size: f32, at: f32| (from - at).max(at - from - size).max(0.0);
        gap(self.x, self.width, x).hypot(gap(self.y, self.height, y))
    }
}

/// A link on a page: where it is and where it goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    /// The areas that follow it: one, or several for a link over wrapped
    /// lines.
    pub areas: Vec<Rect>,
    pub target: LinkTarget,
}

/// One entry of the document's outline.
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineEntry {
    /// Never empty.
    pub title: String,
    /// Where it goes; `None` when the document gives none we can use.
    pub target: Option<LinkTarget>,
    /// Whether the document has it unfolded.
    pub open: bool,
    pub children: Vec<OutlineEntry>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LinkTarget {
    /// A place in this document.
    Internal(Destination),
    /// A URI, as the document gives it.
    Web(String),
    /// A page beside the current one, or at an end of the document.
    Step(PageStep),
    /// Another file, as the document names it, and a place in it if it
    /// gives one.
    File { file: String, place: Option<Target> },
}

/// Where a page button goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageStep {
    Next,
    Previous,
    First,
    Last,
}

/// Where in a document to arrive, asked for from outside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A page, from 0.
    Page(usize),
    /// A named destination.
    Named(String),
    /// A character in text that reflows, and the page (from 0) it was on
    /// when the link was made: where to go when the text hasn't got it.
    Text { page: usize, at: Location },
}

/// A place in the document: a page, and optionally a point on it in page
/// points. A missing coordinate means the destination doesn't say.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Destination {
    pub page: usize,
    pub x: Option<f32>,
    pub y: Option<f32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_is_as_far_from_a_rect_as_from_its_nearest_edge() {
        let rect = Rect {
            x: 10.0,
            y: 20.0,
            width: 30.0,
            height: 5.0,
        };
        assert_eq!(rect.distance(40.0, 22.0), 0.0);
        assert_eq!(rect.distance(6.0, 22.0), 4.0);
        assert_eq!(rect.distance(43.0, 29.0), 5.0);
        assert!(rect.distance(f32::NAN, 22.0).is_nan());
        assert!(rect.distance(12.0, f32::NAN).is_nan());
    }

    #[test]
    fn quad_bounds_hold_every_corner() {
        let p = |x, y| Point { x, y };
        let quad = Quad {
            corners: [p(2.0, 5.0), p(4.0, 1.0), p(3.0, 0.0), p(1.0, 4.0)],
        };
        assert_eq!(quad.bounds(), (p(1.0, 0.0), p(4.0, 5.0)));
    }

    #[test]
    fn rgba_rejects_wrong_length() {
        assert!(Rgba8Image::from_premultiplied(2, 2, vec![0; 15]).is_none());
        assert!(Rgba8Image::from_premultiplied(2, 2, vec![0; 16]).is_some());
    }

    #[test]
    fn rgba_pixel_reads_row_major() {
        let image = Rgba8Image::from_premultiplied(2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
        assert_eq!(image.pixel(1, 0), [5, 6, 7, 8]);
    }

    #[test]
    fn a_document_without_a_format_is_unknown() {
        assert_eq!(Properties::default().format, Format::Unknown);
    }
}

/// What kind of document a [`Properties`] describes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Unknown,
    Pdf,
    Comic,
    Markdown,
    Epub,
}

/// What a document says about itself. Fields it doesn't give are `None`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Properties {
    pub format: Format,
    pub title: Option<String>,
    /// The series a comic is of.
    pub series: Option<String>,
    /// The volume of the series, as written: "2", "2016".
    pub volume: Option<String>,
    /// The number in the series, as written: "5", "1.5", "Annual 1".
    pub number: Option<String>,
    /// How many numbers the series has.
    pub count: Option<u32>,
    pub author: Option<String>,
    pub publisher: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    /// The application the document was made in.
    pub creator: Option<String>,
    /// The application that made the PDF.
    pub producer: Option<String>,
    pub created: Option<Date>,
    pub modified: Option<Date>,
    /// "1.7", "2.0".
    pub version: Option<String>,
    /// Marked as tagged (structured for accessibility).
    pub tagged: bool,
    pub has_outline: bool,
    /// Each font once, by name.
    pub fonts: Vec<Font>,
}

/// A date as the document writes it. `utc_offset` is in minutes, `None`
/// when the date doesn't say or says zero (a PDF Info date can't tell
/// "Z" from no offset, so neither source claims UTC). Fields finer than
/// `precision` aren't given: they hold their least value (1 or 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub utc_offset: Option<i16>,
    pub precision: DatePrecision,
}

/// How much of a date the document gives: "2024", "2024-03",
/// "2024-03-05", or a time of day as well.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DatePrecision {
    Year,
    Month,
    Day,
    Time,
}

/// A font the document uses.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Font {
    /// As the document names it: "ABCDEF+MinionPro-It".
    pub name: String,
    /// Whether the document carries the font; if not, it only names it and
    /// the reader's system stands in.
    pub embedded: bool,
}

/// A place in a document's text: before character `char` of text part
/// `part` (a page, for a PDF), in document order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Location {
    pub part: usize,
    pub char: usize,
}
