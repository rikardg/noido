//! Where the reader is, or where a jump goes: a point on a fixed page, or
//! a character in text that reflows. And where a document opens that was read
//! before.

use noido_engine::{Location, LocationMap, Size};

use crate::{DocPoint, ViewAnchor};

/// Where the reader is, or where a jump goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// On a fixed page: a point in its page space (PDF, CBZ).
    Point(DocPoint),
    /// In text that reflows: a character, the first in view when it was
    /// taken.
    Text(Location),
}

impl Place {
    /// `page` as a place to keep: its top left on a fixed page, its first
    /// character in text that reflows (its top left if it has no text).
    pub fn of_page(page: usize, map: &LocationMap) -> Self {
        match map.page_start(page) {
            Some(at) if map.reflows() => Self::Text(at),
            _ => Self::Point(DocPoint {
                page,
                x: 0.0,
                y: 0.0,
            }),
        }
    }

    /// The page it is on now.
    pub fn page(&self, map: &LocationMap) -> Option<usize> {
        match self {
            Self::Point(p) => Some(p.page),
            Self::Text(at) => map.page_char(*at).map(|(page, _)| page),
        }
    }

    /// Where the view goes for it: the point itself, or the left edge of
    /// its line's top (its page's top on fixed pages).
    pub fn point(&self, map: &LocationMap) -> Option<DocPoint> {
        match self {
            Self::Point(p) => Some(*p),
            Self::Text(at) => {
                let (page, y) = match map.line(*at) {
                    Some((page, run)) => (page, run.top),
                    None => (map.page_char(*at)?.0, 0.0),
                };
                Some(DocPoint { page, x: 0.0, y })
            }
        }
    }
}

/// Where a document opens that was read before.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Resume {
    /// The point that was saved, brought onto a page that is there.
    Point(DocPoint),
    /// The left edge of the top of the line that has the saved character: the
    /// pages are laid out in another way now, or the saved page is gone.
    Line(DocPoint),
}

/// Where to open a document that was left at `saved`, with `anchor` if its
/// text reflows. It is laid out as `layout` now, with characters where `map`
/// says. `size` gives the size of a page. `None` without pages.
///
/// That is the point if it was saved in this layout and its page is still
/// there, or if there is no anchor or its character is gone. Otherwise it is the
/// line of the character.
pub fn resume(
    saved: DocPoint,
    anchor: Option<&ViewAnchor>,
    layout: Option<&str>,
    map: &LocationMap,
    page_count: usize,
    size: impl Fn(usize) -> Option<Size>,
) -> Option<Resume> {
    let point = clamp_to_page(saved, page_count, size)?;
    let line = anchor
        .filter(|anchor| anchor.layout.as_deref() != layout || saved.page >= page_count)
        .and_then(|anchor| Place::Text(anchor.at).point(map));
    Some(line.map_or(Resume::Point(point), Resume::Line))
}

/// `p` brought into a document of `page_count` pages: the page to one that is
/// there, and x and y onto it. What isn't a finite number is 0. `None` without
/// pages. A damaged or hand-edited value must not lead off the page.
pub fn clamp_to_page(
    p: DocPoint,
    page_count: usize,
    size: impl Fn(usize) -> Option<Size>,
) -> Option<DocPoint> {
    let page = p.page.min(page_count.checked_sub(1)?);
    let size = size(page).unwrap_or(Size {
        width: 0.0,
        height: 0.0,
    });
    let on_page = |v: f32, length: f32| {
        if v.is_finite() {
            v.clamp(0.0, length.max(0.0))
        } else {
            0.0
        }
    };
    Some(DocPoint {
        page,
        x: on_page(p.x, size.width),
        y: on_page(p.y, size.height),
    })
}

#[cfg(test)]
mod tests {
    use noido_engine::Run;

    use super::*;

    fn at(part: usize, char: usize) -> Location {
        Location { part, char }
    }

    /// Part 0 over two pages, page 1's first line starting at char 120,
    /// 50 points down.
    fn two_pages() -> LocationMap {
        let run = |char, chars, top: f32| Run {
            start: at(0, char),
            chars,
            drawn: chars,
            top,
            bottom: top + 10.0,
        };
        LocationMap::from_lines(vec![vec![run(0, 120, 36.0)], vec![run(120, 30, 50.0)]])
    }

    #[test]
    fn a_point_is_its_own_page() {
        let p = DocPoint {
            page: 4,
            x: 1.0,
            y: 2.0,
        };
        let place = Place::Point(p);
        assert_eq!(place.page(&LocationMap::identity()), Some(4));
        assert_eq!(place.point(&LocationMap::identity()), Some(p));
    }

    #[test]
    fn text_goes_to_its_line_top() {
        let place = Place::Text(at(0, 125));
        assert_eq!(place.page(&two_pages()), Some(1));
        assert_eq!(
            place.point(&two_pages()),
            Some(DocPoint {
                page: 1,
                x: 0.0,
                y: 50.0
            })
        );
    }

    #[test]
    fn text_on_fixed_pages_goes_to_its_page_top() {
        let place = Place::Text(at(3, 125));
        assert_eq!(
            place.point(&LocationMap::identity()),
            Some(DocPoint {
                page: 3,
                x: 0.0,
                y: 0.0
            })
        );
    }

    #[test]
    fn a_page_is_its_top_left_or_its_first_character() {
        assert_eq!(
            Place::of_page(3, &LocationMap::identity()),
            Place::Point(DocPoint {
                page: 3,
                x: 0.0,
                y: 0.0
            })
        );
        assert_eq!(Place::of_page(1, &two_pages()), Place::Text(at(0, 120)));
    }

    #[test]
    fn text_past_the_end_has_no_page() {
        let place = Place::Text(at(0, 151));
        assert_eq!(place.page(&two_pages()), None);
        assert_eq!(place.point(&two_pages()), None);
    }

    const PAGE: Size = Size {
        width: 400.0,
        height: 600.0,
    };

    fn point(page: usize, x: f32, y: f32) -> DocPoint {
        DocPoint { page, x, y }
    }

    /// What was saved as `p`, with character `char` first in view in the
    /// layout "a", in [`two_pages`] laid out as `layout`.
    fn resumed(p: DocPoint, char: usize, layout: &str) -> Option<Resume> {
        let anchor = ViewAnchor {
            at: at(0, char),
            layout: Some("a".into()),
        };
        let size = |page| (page < 2).then_some(PAGE);
        resume(p, Some(&anchor), Some(layout), &two_pages(), 2, size)
    }

    #[test]
    fn the_same_layout_resumes_at_the_very_point() {
        let p = point(1, 3.25, 123.5);
        assert_eq!(resumed(p, 5, "a"), Some(Resume::Point(p)));
    }

    #[test]
    fn another_layout_resumes_at_the_line_of_the_character() {
        let line = Resume::Line(point(1, 0.0, 50.0));
        assert_eq!(resumed(point(0, 3.25, 123.5), 125, "b"), Some(line));
    }

    #[test]
    fn a_page_that_is_gone_resumes_at_the_character() {
        let line = Resume::Line(point(0, 0.0, 36.0));
        assert_eq!(resumed(point(2, 3.25, 123.5), 5, "a"), Some(line));
    }

    #[test]
    fn a_character_that_is_gone_leaves_the_point() {
        let p = point(1, 3.25, 123.5);
        assert_eq!(resumed(p, 151, "b"), Some(Resume::Point(p)));
        let gone = point(7, 3.25, 123.5);
        assert_eq!(resumed(gone, 151, "a"), Some(Resume::Point(p)));
    }

    #[test]
    fn a_damaged_point_is_brought_onto_the_page() {
        for (damaged, whole) in [
            (point(0, f32::NAN, f32::INFINITY), point(0, 0.0, 0.0)),
            (point(0, -1.0, -40.0), point(0, 0.0, 0.0)),
            (point(0, 9000.0, 9000.0), point(0, 400.0, 600.0)),
        ] {
            assert_eq!(resumed(damaged, 5, "a"), Some(Resume::Point(whole)));
        }
    }

    #[test]
    fn a_document_without_pages_resumes_nowhere() {
        let map = LocationMap::identity();
        assert_eq!(
            resume(point(0, 0.0, 0.0), None, None, &map, 0, |_| None),
            None
        );
    }
}
