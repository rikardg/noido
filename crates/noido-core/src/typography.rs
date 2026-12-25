//! How a page of typeset text is laid out: its paper, margins, fonts and
//! sizes, within limits that leave room for text.

use std::ops::RangeInclusive;

pub const POINTS_PER_MM: f64 = 72.0 / 25.4;

/// The bundled families for text, by the names the reader sees.
pub const TEXT_FONTS: [&str; 5] = [
    "Libron",
    "Libertinus Serif",
    "New Computer Modern",
    "Libertinus Sans",
    "Alegreya Sans",
];
/// The bundled families for headings.
pub const HEADING_FONTS: [&str; 5] = [
    TEXT_FONTS[3],
    TEXT_FONTS[4],
    TEXT_FONTS[0],
    TEXT_FONTS[1],
    TEXT_FONTS[2],
];
/// The family code is set in.
pub const CODE_FONT: &str = "Monaspace Neon";

/// The papers offered by name, with their width and height in mm.
pub const PAPERS: [(&str, f64, f64); 4] = [
    ("B-format", 129.0, 198.0),
    ("A5", 148.0, 210.0),
    ("A4", 210.0, 297.0),
    ("Letter", 215.9, 279.4),
];

/// The least and the greatest side of a paper, in mm.
const SIDE: (f64, f64) = (70.0, 500.0);
/// The least and the greatest text size, in points.
const SIZE: (f64, f64) = (6.0, 36.0);
/// The line spacing is at most this many times the text size.
const LOOSEST: f64 = 3.0;
/// What the margins leave for text at least: a width in mm, and lines.
const LEAST_WIDTH: f64 = 40.0;
const LEAST_LINES: f64 = 6.0;
/// Rounding doesn't count as too little room.
const EPS: f64 = 1e-9;

/// The values of a preset. Lengths are in mm, in f64 so that a length in
/// points survives the way there and back; the text size and line spacing
/// are in points.
#[derive(Clone, Debug, PartialEq)]
pub struct Typography {
    pub width: f64,
    pub height: f64,
    pub top: f64,
    pub bottom: f64,
    pub left: f64,
    pub right: f64,
    /// Font families by name; one that isn't bundled is kept as it is.
    pub text: String,
    pub headings: String,
    pub size: f64,
    pub leading: f64,
}

/// A number of a [`Typography`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Width,
    Height,
    Top,
    Bottom,
    Left,
    Right,
    Size,
    Leading,
}

impl Typography {
    /// A trade paperback, as every document was typeset before there were
    /// presets. Its lengths were given in points, in f32.
    pub fn pocketbook() -> Self {
        const PAPER: (f32, f32) = (365.67, 561.26);
        const MEASURE: f32 = 270.0;
        const TOP: f64 = 56.0;
        const LEADING: f64 = 14.0;
        const LINES: f64 = 31.0;
        let mm = |points: f64| points / POINTS_PER_MM;
        let side = mm(((PAPER.0 - MEASURE) / 2.0).into());
        Self {
            width: mm(PAPER.0.into()),
            height: mm(PAPER.1.into()),
            top: mm(TOP),
            bottom: mm(f64::from(PAPER.1) - TOP - LINES * LEADING),
            left: side,
            right: side,
            text: TEXT_FONTS[0].to_owned(),
            headings: HEADING_FONTS[0].to_owned(),
            size: 11.0,
            leading: LEADING,
        }
    }

    /// A4, much as an article set in LaTeX.
    pub fn a4() -> Self {
        Self {
            width: 210.0,
            height: 297.0,
            top: 30.0,
            bottom: 35.0,
            left: 40.0,
            right: 40.0,
            text: TEXT_FONTS[0].to_owned(),
            headings: HEADING_FONTS[0].to_owned(),
            size: 12.0,
            leading: 15.0,
        }
    }

    pub fn get(&self, field: Field) -> f64 {
        match field {
            Field::Width => self.width,
            Field::Height => self.height,
            Field::Top => self.top,
            Field::Bottom => self.bottom,
            Field::Left => self.left,
            Field::Right => self.right,
            Field::Size => self.size,
            Field::Leading => self.leading,
        }
    }

    /// What `field` can be set to while the other values stay; for the
    /// text size, with the line spacing going along.
    pub fn range(&self, field: Field) -> RangeInclusive<f64> {
        let across = self.width - LEAST_WIDTH;
        let down = self.height - least_height(self.leading);
        // The loosest the lines can be, in points.
        let leading = (self.height - self.top - self.bottom) * POINTS_PER_MM / LEAST_LINES;
        let (least, most) = match field {
            Field::Width => (SIDE.0.max(self.left + self.right + LEAST_WIDTH), SIDE.1),
            Field::Height => {
                let least = self.top + self.bottom + least_height(self.leading);
                (SIDE.0.max(least), SIDE.1)
            }
            Field::Left => (0.0, across - self.right),
            Field::Right => (0.0, across - self.left),
            Field::Top => (0.0, down - self.bottom),
            Field::Bottom => (0.0, down - self.top),
            Field::Size => (SIZE.0, SIZE.1.min(leading * self.size / self.leading)),
            Field::Leading => (self.size, leading.min(LOOSEST * self.size)),
        };
        least..=most.max(least)
    }

    /// Sets `field`, stopping where the other values leave no more room.
    /// The line spacing goes along with the text size, in proportion.
    pub fn set(&mut self, field: Field, value: f64) {
        if !value.is_finite() {
            return;
        }
        let range = self.range(field);
        let value = value.clamp(*range.start(), *range.end());
        match field {
            Field::Width => self.width = value,
            Field::Height => self.height = value,
            Field::Top => self.top = value,
            Field::Bottom => self.bottom = value,
            Field::Left => self.left = value,
            Field::Right => self.right = value,
            Field::Size => {
                self.leading = self.leading * value / self.size;
                self.size = value;
            }
            Field::Leading => self.leading = value,
        }
    }

    /// Changes the paper, whatever the other values are: if it is too small
    /// for them the margins shrink, and only if that isn't enough the text
    /// and its line spacing do.
    pub fn set_paper(&mut self, width: f64, height: f64) {
        if !width.is_finite() || !height.is_finite() {
            return;
        }
        self.width = width.clamp(SIDE.0, SIDE.1);
        self.height = height.clamp(SIDE.0, SIDE.1);
        shrink(&mut self.left, &mut self.right, self.width - LEAST_WIDTH);
        let room = self.height - least_height(self.leading);
        shrink(&mut self.top, &mut self.bottom, room.max(0.0));
        if room < -EPS {
            let leading = self.height * POINTS_PER_MM / LEAST_LINES;
            self.size = self.size * leading / self.leading;
            // Rounding doesn't take it past its limits.
            self.leading = leading.clamp(self.size, LOOSEST * self.size);
        }
    }

    /// The name of the paper, if it is one that is offered.
    pub fn paper_name(&self) -> Option<&'static str> {
        let near = |a: f64, b: f64| (a - b).abs() < 0.05;
        PAPERS
            .iter()
            .find(|(_, width, height)| near(self.width, *width) && near(self.height, *height))
            .map(|(name, ..)| *name)
    }

    /// With every value within its limits, whatever a file held.
    pub fn fitted(mut self) -> Self {
        let sound = Self::a4();
        for (value, sound) in [
            (&mut self.width, sound.width),
            (&mut self.height, sound.height),
            (&mut self.top, sound.top),
            (&mut self.bottom, sound.bottom),
            (&mut self.left, sound.left),
            (&mut self.right, sound.right),
            (&mut self.size, sound.size),
            (&mut self.leading, sound.leading),
        ] {
            if !value.is_finite() {
                *value = sound;
            }
        }
        for margin in [
            &mut self.top,
            &mut self.bottom,
            &mut self.left,
            &mut self.right,
        ] {
            *margin = margin.clamp(0.0, SIDE.1);
        }
        self.size = self.size.clamp(SIZE.0, SIZE.1);
        self.leading = self.leading.clamp(self.size, LOOSEST * self.size);
        self.set_paper(self.width, self.height);
        self
    }
}

/// The height of the fewest lines a page must have room for, in mm.
fn least_height(leading: f64) -> f64 {
    LEAST_LINES * leading / POINTS_PER_MM
}

/// Shrinks two margins in proportion until they take no more than `room`.
fn shrink(a: &mut f64, b: &mut f64, room: f64) {
    let taken = *a + *b;
    if taken > room + EPS {
        let share = room / taken;
        *a *= share;
        *b *= share;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIELDS: [Field; 8] = [
        Field::Width,
        Field::Height,
        Field::Top,
        Field::Bottom,
        Field::Left,
        Field::Right,
        Field::Size,
        Field::Leading,
    ];

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "{a} is not {b}");
    }

    /// How many lines the margins leave room for.
    fn lines(t: &Typography) -> f64 {
        (t.height - t.top - t.bottom) * POINTS_PER_MM / t.leading
    }

    #[test]
    fn a_paper_that_is_no_number_changes_nothing() {
        let mut t = Typography::a4();
        t.set_paper(f64::NAN, 200.0);
        t.set_paper(200.0, f64::INFINITY);
        assert_eq!(t, Typography::a4());
    }

    #[test]
    fn fitted_is_the_same_when_fitted_again() {
        for n in 0..2000 {
            let part = |of: usize| (n * of % 997) as f64 / 997.0;
            let size = 6.0 + 30.0 * part(7);
            let t = Typography {
                width: 70.0 + 430.0 * part(13),
                height: 70.0 + 60.0 * part(29),
                top: 40.0 * part(31),
                bottom: 40.0 * part(37),
                size,
                leading: 3.0 * size,
                ..Typography::a4()
            }
            .fitted();
            assert_eq!(t.clone().fitted(), t, "{n}");
        }
    }

    #[test]
    fn the_built_in_ones_are_within_the_limits() {
        for t in [Typography::pocketbook(), Typography::a4()] {
            assert_eq!(t.clone().fitted(), t);
        }
    }

    #[test]
    fn a4_has_the_agreed_values() {
        let t = Typography::a4();
        assert_eq!((t.width, t.height), (210.0, 297.0));
        assert_eq!((t.left, t.right, t.top, t.bottom), (40.0, 40.0, 30.0, 35.0));
        assert_eq!((t.size, t.leading), (12.0, 15.0));
        let house = Typography::pocketbook();
        assert_eq!((&t.text, &t.headings), (&house.text, &house.headings));
        assert_eq!(t.paper_name(), Some("A4"));
    }

    #[test]
    fn pocketbook_is_the_b_format_page() {
        let t = Typography::pocketbook();
        assert_eq!(t.paper_name(), Some("B-format"));
        near(t.width * POINTS_PER_MM, f64::from(365.67f32));
        near((t.width - t.left - t.right) * POINTS_PER_MM, 270.0);
        near(t.top * POINTS_PER_MM, 56.0);
        near(lines(&t), 31.0);
        assert_eq!((t.size, t.leading), (11.0, 14.0));
        assert_eq!((&*t.text, &*t.headings), ("Libron", "Libertinus Sans"));
    }

    #[test]
    fn a_paper_of_its_own_has_no_name() {
        let mut t = Typography::a4();
        t.set(Field::Width, 209.0);
        assert_eq!(t.paper_name(), None);
    }

    #[test]
    fn a_field_stops_where_the_others_leave_no_room() {
        let mut t = Typography::a4();
        t.set(Field::Left, 500.0);
        assert_eq!(t.left, 130.0);
        let mut t = Typography::a4();
        t.set(Field::Bottom, 500.0);
        near(lines(&t), 6.0);
        t.set(Field::Height, 0.0);
        near(lines(&t), 6.0);
        t.set(Field::Size, 36.0);
        near(t.size, 12.0);
        let mut t = Typography::a4();
        t.set(Field::Width, 0.0);
        assert_eq!(t.width, 120.0);
        t.set(Field::Width, 9000.0);
        assert_eq!(t.width, 500.0);
        t.set(Field::Top, -3.0);
        assert_eq!(t.top, 0.0);
        t.set(Field::Top, f64::NAN);
        assert_eq!(t.top, 0.0);
    }

    #[test]
    fn the_line_spacing_goes_along_with_the_size() {
        let mut t = Typography::a4();
        t.set(Field::Size, 16.0);
        assert_eq!((t.size, t.leading), (16.0, 20.0));
        t.set(Field::Leading, 10.0);
        assert_eq!((t.size, t.leading), (16.0, 16.0));
        t.set(Field::Leading, 90.0);
        assert_eq!((t.size, t.leading), (16.0, 48.0));
    }

    #[test]
    fn a_smaller_paper_shrinks_the_margins_first() {
        let mut t = Typography::a4();
        t.set_paper(100.0, 297.0);
        let expected = Typography {
            width: 100.0,
            left: 30.0,
            right: 30.0,
            ..Typography::a4()
        };
        assert_eq!(t, expected);
    }

    #[test]
    fn and_then_the_text() {
        let mut t = Typography::a4();
        (t.size, t.leading) = (36.0, 108.0);
        t.set_paper(148.0, 210.0);
        assert_eq!((t.top, t.bottom), (0.0, 0.0));
        near(lines(&t), 6.0);
        near(t.leading / t.size, 3.0);
        assert!(t.size < 36.0);
    }

    #[test]
    fn values_out_of_range_are_mended() {
        let t = Typography {
            width: 5000.0,
            size: 0.0,
            leading: -3.0,
            left: f64::NAN,
            height: f64::INFINITY,
            bottom: 400.0,
            ..Typography::a4()
        }
        .fitted();
        for field in FIELDS {
            let (value, range) = (t.get(field), t.range(field));
            assert!(
                value >= range.start() - EPS && value <= range.end() + EPS,
                "{field:?}: {value} is not in {range:?}"
            );
        }
        assert_eq!(t.width, 500.0);
        assert_eq!(t.height, 297.0);
        assert_eq!(t.left, 40.0);
        assert_eq!(t.size, 6.0);
        assert_eq!(t.clone().fitted(), t);
    }
}
