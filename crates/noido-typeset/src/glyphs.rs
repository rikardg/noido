//! The text of a page in little room: a long book has millions of glyphs,
//! and few of its pages are read at a time.

use noido_engine::{Glyph, Point, Quad};

use crate::book::{ASCENT, DESCENT};
use crate::house::Style;
use crate::lines::SetLine;

#[cfg(test)]
thread_local! {
    /// How many [`Glyph`]s were made, to bound the work in tests.
    pub(crate) static MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The glyphs of a page, line by line, to make its [`Glyph`]s from.
#[derive(Default)]
pub(crate) struct PageGlyphs {
    glyphs: Vec<Kept>,
    lines: Vec<Line>,
    /// The glyphs that are images, and their heights.
    images: Vec<(usize, f32)>,
    /// The texts that are more than a character.
    longer: Vec<Box<str>>,
}

/// A glyph: what isn't the same for all of its line, or worked out from
/// the rest.
struct Kept {
    /// Where its box starts and ends.
    x0: f32,
    x1: f32,
    /// Its baseline; the foot of an image.
    y: f32,
    size: f32,
    text: Chars,
}

struct Line {
    /// Its first glyph.
    first: usize,
    /// Set in a turned page's frame.
    turned: bool,
}

/// The text of a glyph: none, a character, or one of the page's longer
/// texts.
#[derive(Clone, Copy)]
struct Chars(u32);

impl Chars {
    const NONE: u32 = u32::MAX;
    /// Set for a place in the longer texts. Characters are far below it.
    const LONGER: u32 = 1 << 31;

    fn new(text: &str, longer: &mut Vec<Box<str>>) -> Self {
        let mut chars = text.chars();
        Self(match (chars.next(), chars.next()) {
            (None, _) => Self::NONE,
            (Some(c), None) => u32::from(c),
            _ => {
                longer.push(text.into());
                Self::LONGER | u32::try_from(longer.len() - 1).expect("a page's texts fit in u32")
            }
        })
    }

    fn text(self, longer: &[Box<str>]) -> String {
        if self.0 == Self::NONE {
            String::new()
        } else if self.0 & Self::LONGER != 0 {
            longer[(self.0 & !Self::LONGER) as usize].to_string()
        } else {
            char::from_u32(self.0).map(String::from).unwrap_or_default()
        }
    }
}

impl PageGlyphs {
    /// Adds a line whose top is at `top`; `turned`: in the frame of a
    /// turned page. The box of a glyph runs on over the glyphs after it
    /// that have no text of their own, so that no gap shows between it and
    /// the next glyph with text.
    pub(crate) fn add_line(&mut self, style: &Style, line: &SetLine, top: f32, turned: bool) {
        self.lines.push(Line {
            first: self.glyphs.len(),
            turned,
        });
        self.glyphs.reserve(line.glyphs.len());
        let baseline = top + line.ascent;
        for (i, g) in line.glyphs.iter().enumerate() {
            let mut end = g.x + g.advance;
            if !g.text.is_empty() {
                for next in line.glyphs[i + 1..]
                    .iter()
                    .take_while(|n| n.text.is_empty())
                {
                    end = end.max(next.x + next.advance);
                }
            }
            if let Some((_, height)) = g.image {
                self.images.push((self.glyphs.len(), height));
            }
            self.glyphs.push(Kept {
                x0: style.left + g.x,
                x1: style.left + end,
                y: baseline - g.rise,
                size: g.size,
                text: Chars::new(&g.text, &mut self.longer),
            });
        }
    }

    /// Gives back the room left over from adding.
    pub(crate) fn shrink(&mut self) {
        self.glyphs.shrink_to_fit();
        self.lines.shrink_to_fit();
        self.images.shrink_to_fit();
        self.longer.shrink_to_fit();
    }

    /// How many more items there is room for.
    #[cfg(test)]
    pub(crate) fn spare(&self) -> usize {
        (self.glyphs.capacity() - self.glyphs.len())
            + (self.lines.capacity() - self.lines.len())
            + (self.images.capacity() - self.images.len())
            + (self.longer.capacity() - self.longer.len())
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.glyphs.len()
    }

    /// The glyphs in reading order. A line is one run: it has no
    /// letter-spacing.
    pub(crate) fn glyphs(&self, style: &Style) -> Vec<Glyph> {
        #[cfg(test)]
        MADE.set(MADE.get() + self.glyphs.len());
        let mut out = Vec::with_capacity(self.glyphs.len());
        let mut images = self.images.iter().peekable();
        for (run, line) in self.lines.iter().enumerate() {
            let end = (self.lines.get(run + 1)).map_or(self.glyphs.len(), |next| next.first);
            let place = |x: f32, y: f32| {
                let (x, y) = if line.turned {
                    style.turn(x, y)
                } else {
                    (x, y)
                };
                Point { x, y }
            };
            for (i, g) in (line.first..end).zip(&self.glyphs[line.first..end]) {
                // An image is its rectangle, on the baseline.
                let (above, below) = match images.next_if(|image| image.0 == i) {
                    Some((_, height)) => (g.y - height, g.y),
                    None => (g.y - ASCENT * g.size, g.y + DESCENT * g.size),
                };
                out.push(Glyph {
                    text: g.text.text(&self.longer),
                    origin: place(g.x0, g.y),
                    size: g.size,
                    quad: Quad {
                        corners: [
                            place(g.x0, below),
                            place(g.x1, below),
                            place(g.x1, above),
                            place(g.x0, above),
                        ],
                    },
                    invisible: false,
                    run: u32::try_from(run).expect("a page's lines fit in u32"),
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::FaceId;
    use crate::images::ImageId;
    use crate::lines::{SetGlyph, image_line};

    fn glyph(text: &str, x: f32, advance: f32) -> SetGlyph {
        SetGlyph {
            face: FaceId(0),
            thick: false,
            id: 1,
            size: 11.0,
            x,
            advance,
            rise: 0.0,
            text: text.into(),
            drawn: None,
            image: None,
        }
    }

    fn line(glyphs: Vec<SetGlyph>) -> SetLine {
        SetLine {
            glyphs,
            height: 14.0,
            ascent: 10.0,
            ..SetLine::default()
        }
    }

    /// The corners of an upright box.
    fn corners(x0: f32, x1: f32, top: f32, bottom: f32) -> [Point; 4] {
        [(x0, bottom), (x1, bottom), (x1, top), (x0, top)].map(|(x, y)| Point { x, y })
    }

    /// The page of `lines`, each with its top and whether it is turned.
    fn page(style: &Style, lines: &[(SetLine, f32, bool)]) -> Vec<Glyph> {
        let mut page = PageGlyphs::default();
        for (line, top, turned) in lines {
            page.add_line(style, line, *top, *turned);
        }
        assert_eq!(page.len(), page.glyphs(style).len());
        page.glyphs(style)
    }

    #[test]
    fn a_glyph_has_its_text_place_and_size() {
        let style = Style::pocketbook();
        let raised = SetGlyph {
            rise: 3.0,
            size: 7.0,
            ..glyph("2", 30.0, 4.0)
        };
        let texts = ["a", "ffi", "e\u{301}", "\u{ad}", "\u{1f600}", "שׁ"];
        let mut set: Vec<SetGlyph> = (texts.iter().zip(0u8..))
            .map(|(text, n)| glyph(text, 5.0 * f32::from(n), 5.0))
            .collect();
        set.push(raised);
        let made = page(&style, &[(line(set), 100.0, false)]);
        let read: Vec<&str> = made.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(
            read,
            ["a", "ffi", "e\u{301}", "\u{ad}", "\u{1f600}", "שׁ", "2"]
        );
        let x = style.left + 5.0;
        assert_eq!(
            made[1],
            Glyph {
                text: "ffi".into(),
                origin: Point { x, y: 110.0 },
                size: 11.0,
                quad: Quad {
                    corners: corners(
                        x,
                        style.left + 10.0,
                        110.0 - ASCENT * 11.0,
                        110.0 + DESCENT * 11.0
                    ),
                },
                invisible: false,
                run: 0,
            }
        );
        assert_eq!((made[6].origin.y, made[6].size), (107.0, 7.0));
    }

    #[test]
    fn a_glyph_reaches_over_those_without_text_after_it() {
        let style = Style::pocketbook();
        let set = vec![
            glyph("a", 0.0, 5.0),
            glyph("", 4.0, 3.0),
            glyph("", 5.0, 1.0),
            glyph("b", 9.0, 5.0),
        ];
        let made = page(&style, &[(line(set), 0.0, false)]);
        assert_eq!(made[0].quad.corners[1].x, style.left + 7.0);
        assert_eq!(made[1].quad.corners[1].x, style.left + 7.0);
        assert_eq!(made[1].text, "");
        assert_eq!(made[3].quad.corners[1].x, style.left + 14.0);
    }

    #[test]
    fn an_image_has_its_rectangle() {
        let style = Style::pocketbook();
        let mut image = image_line(ImageId::test(0), 10.0, (60.0, 40.0), "[a cat]".into(), None);
        image.glyphs[0].size = 12.0;
        let text = line(vec![glyph("a", 0.0, 5.0)]);
        let made = page(&style, &[(text, 0.0, false), (image, 50.0, false)]);
        let (x0, x1) = (style.left + 10.0, style.left + 70.0);
        assert_eq!(made[1].quad.corners, corners(x0, x1, 50.0, 90.0));
        assert_eq!(made[1].origin, Point { x: x0, y: 90.0 });
        assert_eq!((made[1].text.as_str(), made[1].size), ("[a cat]", 12.0));
    }

    #[test]
    fn a_line_in_a_turned_frame_is_turned() {
        let style = Style::pocketbook();
        let set = line(vec![glyph("a", 3.0, 5.0)]);
        let upright = page(&style, &[(set.clone(), 60.0, false)]);
        let turned = page(&style, &[(set, 60.0, true)]);
        let turn = |p: Point| {
            let (x, y) = style.turn(p.x, p.y);
            Point { x, y }
        };
        assert_eq!(turned[0].origin, turn(upright[0].origin));
        assert_eq!(turned[0].quad.corners, upright[0].quad.corners.map(turn));
    }

    #[test]
    fn the_glyphs_of_a_line_share_its_number_on_the_page() {
        let two = || line(vec![glyph("a", 0.0, 5.0), glyph("b", 5.0, 5.0)]);
        let lines = [two(), line(Vec::new()), two()].map(|l| (l, 0.0, false));
        let runs: Vec<u32> = (page(&Style::pocketbook(), &lines).iter())
            .map(|g| g.run)
            .collect();
        assert_eq!(runs, [0, 0, 2, 2]);
    }

    #[test]
    fn shrinking_leaves_no_room_over() {
        let mut page = PageGlyphs::default();
        for _ in 0..5 {
            let mut image = glyph("[a cat]", 5.0, 5.0);
            image.image = Some((ImageId::test(0), 40.0));
            let set = line(vec![glyph("ffi", 0.0, 5.0), image]);
            page.add_line(&Style::pocketbook(), &set, 0.0, false);
        }
        page.shrink();
        assert_eq!(page.spare(), 0);
    }

    #[test]
    fn a_glyph_is_kept_in_20_bytes() {
        assert_eq!(size_of::<Kept>(), 20);
    }
}
