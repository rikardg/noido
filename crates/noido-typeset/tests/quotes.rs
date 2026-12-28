//! A highlight's quote says the same however the text is laid out.

use std::path::PathBuf;

use noido_core::{
    AllPages, Annotation, HighlightColour, Location, LocationMap, Note, Quote, Typography,
    quote_in_flow,
};
use noido_engine::{PdfBytes, PdfEngine};
use noido_text::{PageText, on_page};
use noido_typeset::TypesetEngine;

/// A document as laid out: its pages' text, as the window has it, and where
/// their characters are from.
struct LaidOut {
    texts: Vec<PageText>,
    map: LocationMap,
}

impl LaidOut {
    fn new(bytes: &[u8], typography: &Typography) -> Self {
        let engine = TypesetEngine::new(None, typography);
        let document = engine.open(PdfBytes::from(bytes.to_vec())).unwrap();
        let text = |page| {
            let size = document.page_size(page).unwrap();
            let glyphs = document.text(page).unwrap();
            PageText::with_marked_hyphens(on_page(glyphs, size.width, size.height))
        };
        Self {
            texts: (0..document.page_count()).map(text).collect(),
            map: document.locations(),
        }
    }

    fn pages(&self) -> AllPages<'_, PageText> {
        AllPages {
            locations: &self.map,
            texts: &self.texts,
        }
    }

    fn quote(&self, annotation: &Annotation) -> Option<Quote> {
        quote_in_flow(annotation, &self.pages()).expect("every page is there")
    }

    /// Where the characters are that have a source.
    fn sources(&self) -> Vec<Location> {
        (0..self.texts.len())
            .flat_map(|page| self.map.runs_on(page))
            .flat_map(|(_, run)| {
                (0..run.chars).map(move |i| Location {
                    char: run.start.char + i,
                    ..run.start
                })
            })
            .collect()
    }
}

/// Pocketbook, A4 and a narrow page of large type.
fn layouts(bytes: &[u8]) -> Vec<LaidOut> {
    let narrow = Typography {
        width: 90.0,
        height: 110.0,
        left: 10.0,
        right: 10.0,
        size: 14.0,
        leading: 18.0,
        ..Typography::pocketbook()
    };
    [Typography::pocketbook(), Typography::a4(), narrow]
        .iter()
        .map(|typography| LaidOut::new(bytes, typography))
        .collect()
}

/// Quotes from every `step`th character on, the same in every layout.
fn check(bytes: &[u8], step: usize) {
    let layouts = layouts(bytes);
    let sources = layouts[0].sources();
    let mut quotes = 0;
    for (i, &start) in sources.iter().enumerate().step_by(step) {
        let ranges = [1, 9, 60].into_iter().filter_map(|chars| {
            let end = *sources.get(i + chars)?;
            Some(Annotation::range(start, end, HighlightColour::Yellow))
        });
        let spot = Annotation::spot(start, Note::new("n"));
        for annotation in ranges.chain([spot]) {
            let first = layouts[0].quote(&annotation);
            let quote = first.as_ref().expect("no quote");
            let all = [&quote.prefix, &quote.exact, &quote.suffix];
            assert!(all.iter().all(|text| !text.contains(['\u{ad}', '\n'])));
            for other in &layouts[1..] {
                assert_eq!(other.quote(&annotation), first, "{:?}", annotation.span());
            }
            quotes += 1;
        }
    }
    assert!(quotes > 50, "only {quotes}");
}

fn fixture(name: &str) -> Vec<u8> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    std::fs::read(folder.join(name)).unwrap()
}

#[test]
fn fixtures_give_the_same_quotes_in_every_layout() {
    for name in ["sample.md", "tables.md", "book.epub", "book2.epub"] {
        check(&fixture(name), 1);
    }
}

/// Words that are hyphenated, lines that end after a dash, words wider than
/// the page, long lines of code, and a table that goes on on the next page
/// with its header again.
#[test]
fn text_that_breaks_in_every_way_gives_the_same_quotes() {
    let mut source = String::from("# Internationalization\n\n");
    for n in 0..12 {
        source.push_str(&format!(
            "Representational considerations—internationalization, say—were *pre*-1990 \
             or in 1990–{n} characteristically **well**-known—*unfortunately*: \
             see http://example.org/{}/{n} for incomprehensibilities.\n\n",
            "abcdefghij".repeat(6)
        ));
        source.push_str(&format!("- item {n} ends in a dash—\n- another item\n\n"));
    }
    source.push_str("```\n");
    source.push_str(&"let characteristically = representational(considerations);".repeat(3));
    source.push_str("\n  indented\n```\n\n| Head | Characteristic |\n|---|---|\n");
    for n in 0..60 {
        source.push_str(&format!("| row {n} | internationalization {n} |\n"));
    }
    source.push_str("\nThe end.\n");
    check(source.as_bytes(), 5);
}

/// The page's number is drawn on the page and isn't in its text.
#[test]
fn a_quote_across_pages_has_no_page_number() {
    let source = "Some words that are set on many pages. ".repeat(400);
    for layout in layouts(source.as_bytes()) {
        assert!(layout.texts.len() > 2);
        let start = layout.map.page_start(1).unwrap();
        let around = Annotation::range(
            Location {
                char: start.char - 60,
                ..start
            },
            Location {
                char: start.char + 60,
                ..start
            },
            HighlightColour::Yellow,
        );
        let quote = layout.quote(&around).unwrap();
        assert_eq!(quote.exact, source[start.char - 60..start.char + 60].trim());
    }
}
