//! The outline and the links of a document, and where they go.

use std::fmt;

use noido_engine::{LinkTarget, OutlineEntry, PageStep, Rect, Size};

use crate::Book;

/// Where a link or a heading goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Goes {
    /// A page, and how far below its top, in points.
    To { page: usize, y: f32 },
    /// A web or mail address.
    Web(String),
}

/// The page and the height on it, or the address, which always has a colon:
/// so `Document.kt` can tell them apart.
impl fmt::Display for Goes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::To { page, y } => write!(f, "{page} {y}"),
            Self::Web(address) => f.write_str(address),
        }
    }
}

/// An entry of the outline.
#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    /// 0 for the entries at the top.
    pub depth: usize,
    pub title: String,
    /// Whether the document has it unfolded.
    pub open: bool,
    /// `None` if the document gives no place that the app can go to.
    pub goes: Option<Goes>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageLink {
    /// Where it is on its page, in points: one area for each line.
    pub areas: Vec<Rect>,
    pub goes: Goes,
}

impl Book {
    /// The outline from top to bottom, each heading before those in it.
    pub fn outline(&self) -> Result<Vec<Heading>, String> {
        let entries = self.ask(|document| Ok(document.outline()))?;
        let mut headings = Vec::new();
        list(entries, 0, self.page_sizes(), &mut headings);
        Ok(headings)
    }

    /// The links on `page` that the app can follow. Where two overlap, the
    /// later one is on top.
    pub fn links(&self, page: usize) -> Result<Vec<PageLink>, String> {
        let links = self.ask(move |document| document.links(page))?;
        let pages = self.page_sizes();
        Ok(links
            .into_iter()
            .filter_map(|link| {
                Some(PageLink {
                    areas: usable(link.areas)?,
                    goes: resolve(link.target, Some(page), pages)?,
                })
            })
            .collect())
    }
}

/// Adds `entries` and what is in them to `headings`.
fn list(entries: Vec<OutlineEntry>, depth: usize, pages: &[Size], headings: &mut Vec<Heading>) {
    for entry in entries {
        headings.push(Heading {
            depth,
            title: entry.title,
            open: entry.open,
            goes: (entry.target).and_then(|target| resolve(target, None, pages)),
        });
        list(entry.children, depth + 1, pages, headings);
    }
}

/// Those of `areas` that have a place on the page, if there are any.
fn usable(mut areas: Vec<Rect>) -> Option<Vec<Rect>> {
    areas.retain(|area| {
        let sides = [area.x, area.y, area.width, area.height];
        sides.iter().all(|side| side.is_finite())
    });
    (!areas.is_empty()).then_some(areas)
}

/// Where `target` goes in a document of `pages` pages; `None` if the app
/// can't go there. `from` is the page a link is on. A place past the end is
/// the top of the last page, and a height is on its page.
fn resolve(target: LinkTarget, from: Option<usize>, pages: &[Size]) -> Option<Goes> {
    let last = pages.len().checked_sub(1)?;
    let (page, y) = match target {
        LinkTarget::Internal(place) if place.page > last => (last, None),
        LinkTarget::Internal(place) => (place.page, place.y),
        LinkTarget::Step(PageStep::First) => (0, None),
        LinkTarget::Step(PageStep::Last) => (last, None),
        LinkTarget::Step(PageStep::Next) => (from.filter(|&page| page < last)? + 1, None),
        LinkTarget::Step(PageStep::Previous) => (from?.checked_sub(1)?, None),
        LinkTarget::Web(address) => return opened(&address).map(Goes::Web),
        // The app has only this file.
        LinkTarget::File { .. } => return None,
    };
    // This way round, a height that is no number is the top.
    let y = y.unwrap_or(0.0).max(0.0).min(pages[page].height);
    Some(Goes::To { page, y })
}

/// In bytes. Android ends an app that hands more than some hundred
/// kilobytes to another, and servers take less than this.
const LONGEST: usize = 16 << 10;

/// What a link to `address` opens: web and mail addresses only, as on the
/// desktop. Another could start something in another app.
fn opened(address: &str) -> Option<String> {
    let address = address.trim_matches(|c: char| c <= ' ');
    if address.len() > LONGEST {
        return None;
    }
    let (scheme, _) = address.split_once(':')?;
    ["http", "https", "mailto"]
        .iter()
        .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
        .then(|| address.to_owned())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use noido_core::Typography;

    use super::*;

    fn open(name: &str) -> Book {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures")
            .join(name);
        Book::open(&path, &Typography::pocketbook()).unwrap()
    }

    fn to(page: usize, y: f32) -> Goes {
        Goes::To { page, y }
    }

    #[test]
    fn the_outline_is_a_list_with_depths() {
        let outline = open("outline.pdf").outline().unwrap();
        let first: Vec<_> = outline
            .iter()
            .take(7)
            .map(|heading| (heading.depth, heading.title.as_str(), heading.open))
            .collect();
        assert_eq!(
            first,
            [
                (0, "Chapter 1", true),
                (1, "Section 1.1", true),
                (2, "Deep", false),
                (1, "Section 1.2", false),
                (0, "Chapter 2", false),
                (1, "Hidden", false),
                (0, "Part", true),
            ]
        );
    }

    #[test]
    fn headings_go_to_places_and_addresses() {
        let outline = open("outline.pdf").outline().unwrap();
        let goes = |title: &str| {
            let heading = outline.iter().find(|heading| heading.title == title);
            heading.expect(title).goes.clone()
        };
        // 792 points high, and a PDF counts from the bottom.
        assert_eq!(goes("Section 1.1"), Some(to(1, 192.0)));
        assert_eq!(goes("Deep"), Some(to(2, 0.0)));
        assert_eq!(
            goes("Chapter 2"),
            Some(Goes::Web("https://example.org/".into()))
        );
        assert_eq!(goes("Unresolved"), None);
        assert_eq!(goes("Two lines"), None, "it goes to another file");
    }

    #[test]
    fn the_headings_of_a_book_go_to_its_pages() {
        let book = open("book.epub");
        let outline = book.outline().unwrap();
        assert!(!outline.is_empty());
        for heading in outline {
            if heading.title == "Missing" {
                assert_eq!(heading.goes, None);
                continue;
            }
            let Some(Goes::To { page, .. }) = heading.goes else {
                panic!("{heading:?}");
            };
            assert!(page < book.page_sizes().len());
        }
    }

    #[test]
    fn links_have_their_areas_and_places() {
        let links = open("links.pdf").links(0).unwrap();
        assert_eq!(links[0].goes, to(1, 192.0));
        let area = links[0].areas[0];
        assert_eq!(
            (area.x, area.y, area.width, area.height),
            (72.0, 82.0, 100.0, 20.0)
        );
        let web = links
            .iter()
            .find(|link| link.goes == Goes::Web("https://example.org/".into()))
            .unwrap();
        assert_eq!(web.areas.len(), 2, "it is over two lines");
    }

    #[test]
    fn buttons_go_to_the_pages_beside_their_own() {
        let book = open("page-buttons.pdf");
        let goes = |page: usize| -> Vec<Goes> {
            let links = book.links(page).unwrap();
            links.into_iter().map(|link| link.goes).collect()
        };
        assert_eq!(goes(1), [to(2, 0.0), to(0, 0.0), to(0, 0.0), to(3, 0.0)]);
        // The first page has none before it, and its links to other files
        // go nowhere: neither is a link here.
        assert_eq!(goes(0), [to(1, 0.0), to(0, 0.0), to(3, 0.0)]);
        assert_eq!(goes(3), [to(2, 0.0), to(0, 0.0), to(3, 0.0)]);
    }

    const PAGES: [Size; 3] = [Size {
        width: 50.0,
        height: 80.0,
    }; 3];

    fn place(page: usize, y: f32) -> Option<Goes> {
        let target = LinkTarget::Internal(noido_engine::Destination {
            page,
            x: None,
            y: Some(y),
        });
        resolve(target, Some(0), &PAGES)
    }

    fn address(address: &str) -> Option<Goes> {
        resolve(LinkTarget::Web(address.into()), Some(0), &PAGES)
    }

    #[test]
    fn a_link_without_an_area_is_none() {
        let area = |width| Rect {
            x: 1.0,
            y: 2.0,
            width,
            height: 4.0,
        };
        assert_eq!(usable(vec![]), None);
        assert_eq!(usable(vec![area(f32::INFINITY)]), None);
        assert_eq!(
            usable(vec![area(f32::NAN), area(3.0)]),
            Some(vec![area(3.0)])
        );
    }

    #[test]
    fn a_place_and_an_address_can_be_told_apart_as_text() {
        assert_eq!(to(12, 192.5).to_string(), "12 192.5");
        let web = Goes::Web("mailto:a@example.org".into());
        assert_eq!(web.to_string(), "mailto:a@example.org");
        for goes in [to(3, 0.0), web] {
            assert_eq!(goes.to_string().contains(':'), matches!(goes, Goes::Web(_)));
        }
    }

    #[test]
    fn a_place_past_the_end_is_the_top_of_the_last_page() {
        assert_eq!(place(9, 5.0), Some(to(2, 0.0)));
    }

    #[test]
    fn a_height_outside_the_page_is_brought_onto_it() {
        assert_eq!(place(1, -5.0), Some(to(1, 0.0)));
        assert_eq!(place(1, 81.0), Some(to(1, 80.0)));
        assert_eq!(place(1, f32::NAN), Some(to(1, 0.0)));
    }

    #[test]
    fn web_and_mail_addresses_are_links() {
        let web = |address: &str| Some(Goes::Web(address.into()));
        assert_eq!(
            address("HTTPS://example.org/a"),
            web("HTTPS://example.org/a")
        );
        assert_eq!(address("mailto:a@example.org"), web("mailto:a@example.org"));
        assert_eq!(
            address(" \nhttp://example.org\t"),
            web("http://example.org")
        );
    }

    #[test]
    fn other_addresses_are_no_links() {
        for other in [
            "javascript:alert(1)",
            "intent://a#Intent;end",
            "file:///etc/hosts",
            "content://a/b",
            "tel:123",
            "chapter2.md",
            "",
        ] {
            assert_eq!(address(other), None, "{other:?}");
        }
    }

    #[test]
    fn an_address_of_a_senseless_length_is_no_link() {
        let long = |length: usize| format!("https://example.org/{}", "a".repeat(length));
        assert!(address(&long(2000)).is_some());
        // Android ends an app that hands a very long one to another.
        assert_eq!(address(&long(100_000)), None);
    }

    #[test]
    fn the_links_of_a_page_past_the_end_are_an_error() {
        assert!(open("links.pdf").links(3).is_err());
    }
}
