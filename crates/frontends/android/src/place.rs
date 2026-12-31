//! The place the reader is at, as text to save.
//!
//! It is the page and the height on it. For text that reflows, the words
//! there and the layout they were in follow, as "page y part char layout":
//! in another layout the words are what counts.

use noido_engine::{Location, LocationMap};

use crate::Book;

impl Book {
    /// The place with `y` of `page` at the top of the screen, to save.
    pub fn place_at(&self, page: usize, y: f32) -> String {
        let words = words_at(&self.locations, self.page_sizes().len(), page, y);
        match (words, &self.layout_key) {
            (Some(at), Some(layout)) => format!("{page} {y} {} {} {layout}", at.part, at.char),
            _ => format!("{page} {y}"),
        }
    }

    /// The page of a saved place and the height on it. A place that is no
    /// longer in the document is on its last page, at most; `None` if
    /// `saved` isn't a place.
    pub fn find_place(&self, saved: &str) -> Option<(usize, f32)> {
        let mut fields = saved.splitn(5, ' ');
        let page: usize = fields.next()?.parse().ok()?;
        let y: f32 = fields.next()?.parse().ok()?;
        if !y.is_finite() {
            return None;
        }
        let last = self.page_sizes().len() - 1;
        if fields.clone().nth(2) != self.layout_key.as_deref() {
            let words = (|| {
                let part = fields.next()?.parse().ok()?;
                let char = fields.next()?.parse().ok()?;
                self.locations.line(Location { part, char })
            })();
            return Some(match words {
                Some((page, line)) => (page, line.top),
                None => (page.min(last), 0.0),
            });
        }
        if page > last {
            return Some((last, 0.0));
        }
        Some((page, y.clamp(0.0, self.page_sizes()[page].height)))
    }
}

/// The first words from `y` of `page` on, of `pages`, else the last ones
/// there are.
/// `None` on fixed pages, and without any text.
fn words_at(map: &LocationMap, pages: usize, page: usize, y: f32) -> Option<Location> {
    if !map.reflows() {
        return None;
    }
    let after = |page| map.first_from(page, f32::NEG_INFINITY);
    let before = |page| map.last_before(page, f32::INFINITY);
    map.first_from(page, y)
        .or_else(|| (page + 1..pages).find_map(after))
        .or_else(|| (0..=page).rev().find_map(before))
        .map(|(at, _)| at)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use noido_core::{Field, Typography};
    use noido_engine::Run;

    use super::*;

    fn open(name: &str, size: f64) -> Book {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures")
            .join(name);
        let mut typography = Typography::pocketbook();
        typography.set(Field::Size, size);
        Book::open(&path, &typography).unwrap()
    }

    /// The text of the line at the top of the screen, with `y` of `page`
    /// there.
    fn line_at(book: &Book, page: usize, y: f32) -> String {
        let glyphs = book.ask(move |document| document.text(page)).unwrap();
        let bottom = |glyph: &noido_engine::Glyph| glyph.quad.bounds().1.y;
        let first = glyphs.iter().find(|glyph| bottom(glyph) > y).unwrap();
        let baseline = first.origin.y;
        glyphs
            .iter()
            .filter(|glyph| (glyph.origin.y - baseline).abs() < 0.1)
            .map(|glyph| glyph.text.as_str())
            .collect()
    }

    #[test]
    fn the_same_layout_gives_the_same_place() {
        for name in ["outline.pdf", "layout.md", "images.epub"] {
            let book = open(name, 11.0);
            for page in 0..book.page_sizes().len() {
                let saved = book.place_at(page, 123.5);
                let again = open(name, 11.0);
                assert_eq!(again.find_place(&saved), Some((page, 123.5)), "{name}");
            }
        }
    }

    #[test]
    fn another_text_size_finds_the_same_words() {
        let small = open("layout.md", 9.0);
        let large = open("layout.md", 16.0);
        let page = small.page_sizes().len() - 1;
        let y = 100.0;
        let (found, top) = large.find_place(&small.place_at(page, y)).unwrap();
        assert!(found > page, "it has more pages");
        let was = line_at(&small, page, y);
        let word = was.split_whitespace().next().unwrap();
        let is = line_at(&large, found, top);
        assert!(is.contains(word), "{was:?} became {is:?}");
    }

    /// Three pages of one line each, but none on the second.
    fn with_a_picture() -> LocationMap {
        let line = |char| Run {
            start: Location { part: 0, char },
            chars: 10,
            drawn: 10,
            top: 20.0,
            bottom: 30.0,
        };
        LocationMap::from_lines(vec![vec![line(0)], vec![], vec![line(10)]])
    }

    #[test]
    fn a_place_goes_by_the_first_words_from_there() {
        let map = with_a_picture();
        assert_eq!(
            words_at(&map, 3, 0, 25.0),
            Some(Location { part: 0, char: 0 })
        );
        assert_eq!(
            words_at(&map, 3, 2, 0.0),
            Some(Location { part: 0, char: 10 })
        );
    }

    #[test]
    fn a_place_without_words_goes_by_the_next_ones() {
        let next = Some(Location { part: 0, char: 10 });
        assert_eq!(words_at(&with_a_picture(), 3, 0, 40.0), next);
        assert_eq!(words_at(&with_a_picture(), 3, 1, 0.0), next);
    }

    #[test]
    fn a_place_after_all_words_goes_by_the_last_ones() {
        let map = with_a_picture();
        assert_eq!(
            words_at(&map, 3, 2, 40.0),
            Some(Location { part: 0, char: 10 })
        );
    }

    #[test]
    fn a_document_that_got_shorter_gives_its_last_page() {
        let saved = open("outline.pdf", 11.0).place_at(4, 700.0);
        assert_eq!(
            open("two-pages.pdf", 11.0).find_place(&saved),
            Some((1, 0.0))
        );
        let saved = open("layout.md", 11.0).place_at(2, 100.0);
        let short = open("sample.md", 11.0);
        assert_eq!(
            short.find_place(&saved),
            Some((short.page_sizes().len() - 1, 0.0))
        );
    }

    #[test]
    fn a_height_outside_the_page_is_brought_onto_it() {
        let book = open("outline.pdf", 11.0);
        assert_eq!(book.find_place(&book.place_at(1, -40.0)), Some((1, 0.0)));
        assert_eq!(book.find_place(&book.place_at(1, 9000.0)), Some((1, 792.0)));
    }

    #[test]
    fn text_that_is_no_place_gives_none() {
        let book = open("outline.pdf", 11.0);
        for saved in ["", "here", "1", "-1 5", "1 NaN", "1 high"] {
            assert_eq!(book.find_place(saved), None, "{saved:?}");
        }
    }
}
