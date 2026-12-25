//! Inline code broken between its parts: no text is lost or added, and
//! highlights, links and places are as over any line's end.

use noido_core::{Annotation, HighlightColour, Typography, quote_in_flow};
use noido_engine::{Document, Location, LocationMap, PdfBytes, PdfEngine};
use noido_text::{PageText, Query, copy_text, on_page};
use noido_typeset::TypesetEngine;

struct LaidOut {
    document: Box<dyn Document>,
    texts: Vec<PageText>,
    map: LocationMap,
}

impl LaidOut {
    fn new(source: &str, typography: &Typography) -> Self {
        let bytes = PdfBytes::from(source.as_bytes().to_vec());
        let document = TypesetEngine::new(None, typography).open(bytes).unwrap();
        let text = |page| {
            let size = document.page_size(page).unwrap();
            let glyphs = document.text(page).unwrap();
            PageText::with_marked_hyphens(on_page(glyphs, size.width, size.height))
        };
        let texts = (0..document.page_count()).map(text).collect();
        let map = document.locations();
        Self {
            document,
            texts,
            map,
        }
    }

    fn copied(&self) -> String {
        let pages: Vec<_> = (self.texts.iter())
            .map(|text| (text, 0..text.char_count()))
            .collect();
        copy_text(&pages)
    }

    fn key(&self) -> String {
        self.document.layout_key().unwrap()
    }
}

/// Pages from a few words wide to the usual, in millimetres.
fn presets() -> Vec<Typography> {
    let narrow = |width| Typography {
        width,
        height: 400.0,
        left: 10.0,
        right: 10.0,
        ..Typography::pocketbook()
    };
    let widths = (40..130).step_by(6).map(|w| narrow(f64::from(w)));
    [Typography::pocketbook(), Typography::a4()]
        .into_iter()
        .chain(widths)
        .collect()
}

const CODE: &[&str] = &[
    "docs/superpowers/specs/settings-design.md",
    "std::collections::HashMap::with_capacity",
    "CFBundleExecutable=noido,CFBundleIdentifier=org.example.noido",
    "x1-y2-z3-x4-y5-z6-x7-y8-z9-x1-y2-z3-x4-y5-z6",
    "internationalizationrepresentationdocumentation",
    "שלום/עולם/ספר::שלום/עולם/ספר",
];

#[test]
fn copying_and_searching_over_a_break_in_code_gives_the_code() {
    let mut over = 0;
    for code in CODE {
        let source = format!("Some words and `{code}`, then a few `{code}` more.");
        for typography in &presets() {
            let laid_out = LaidOut::new(&source, typography);
            let at = typography.width;
            assert_eq!(laid_out.copied(), source.replace('`', ""), "at {at}");
            let query = Query::new(code).unwrap();
            let found = laid_out.texts.iter().map(|t| t.find(&query).len());
            assert_eq!(found.sum::<usize>(), 2, "{code} at {at}");
            over += usize::from(!laid_out.texts[0].text().contains(code));
        }
    }
    assert!(
        over > 40,
        "only {over} of the layouts had a break in the code"
    );
}

#[test]
fn a_highlight_over_a_break_in_code_has_the_same_quote_in_every_layout() {
    for code in CODE {
        let source = format!("Some words and `{code}`, then a few `{code}` more.");
        let from = source.chars().position(|c| c == '`').unwrap() + 1;
        let at = |char| Location { part: 0, char };
        let highlight = Annotation::range(
            at(from),
            at(from + code.chars().count()),
            HighlightColour::Yellow,
        );
        let mut first = None;
        for typography in &presets() {
            let laid_out = LaidOut::new(&source, typography);
            let text = |page: usize| laid_out.texts.get(page);
            let quote = quote_in_flow(&highlight, &laid_out.map, laid_out.texts.len(), text);
            let quote = quote.expect("every page is there").expect("a quote");
            assert_eq!(&quote.exact, code, "at {}", typography.width);
            assert_eq!(first.get_or_insert_with(|| quote.clone()), &quote);
        }
    }
}

#[test]
fn every_character_looks_up_to_itself_over_a_break_in_code() {
    for code in CODE {
        let source = format!("Some words and `{code}`, then a few `{code}` more.");
        for typography in &presets() {
            let laid_out = LaidOut::new(&source, typography);
            for (page, text) in laid_out.texts.iter().enumerate() {
                for (offset, run) in laid_out.map.runs_on(page) {
                    assert!(offset + run.chars <= text.char_count());
                    for i in 0..run.chars {
                        let at = Location {
                            char: run.start.char + i,
                            ..run.start
                        };
                        assert_eq!(laid_out.map.page_char(at), Some((page, offset + i)));
                    }
                }
            }
        }
    }
}

#[test]
fn a_link_on_code_that_breaks_covers_it_on_each_line() {
    let source = "Some words and [`docs/superpowers/specs/settings-design.md`](http://u.org) \
                  and on.";
    let narrow = Typography {
        width: 80.0,
        left: 10.0,
        right: 10.0,
        ..Typography::pocketbook()
    };
    let laid_out = LaidOut::new(source, &narrow);
    let lines = laid_out.texts[0].text().lines();
    let with_code = lines.filter(|l| l.contains('/') || l.contains(".md"));
    let links = laid_out.document.links(0).unwrap();
    let [link] = &links[..] else {
        panic!("{links:?}");
    };
    assert!(link.areas.len() > 1, "{}", laid_out.texts[0].text());
    assert_eq!(link.areas.len(), with_code.count());
}

#[test]
fn only_a_document_broken_anew_has_a_new_layout_key() {
    let key = |source: &str| LaidOut::new(source, &Typography::pocketbook()).key();
    let plain = key("Text, naïve 12.\n");
    assert_eq!(key("Text with `code/of/its` own.\n"), plain);
    assert_eq!(key(&"Some words of a long text. ".repeat(40)), plain);
    let long = "/some/where/that/is/far/away".repeat(2);
    let anew = key(&format!("Internationalization. `{long}` `{long}`\n"));
    assert_eq!(anew, format!("{plain} code-breaks"));
}

/// The lines that end with `turned off (with_` and `carries its` have gaps
/// about as wide as they may be; `renders in milliseconds` would have wider
/// ones.
#[test]
fn a_line_beside_long_code_is_stretched_up_to_a_limit() {
    let source = "\
The system frame is turned off (`with_decorations(false)`). We then provide \
what it did:

- The single-instance hand-over: the running noido's answer to \"activate\" \
carries its pid, and the process that found the file open calls \
`activateWithOptions:` on that pid's `NSRunningApplication` before it exits.
- A page that renders in milliseconds (`RecordingEngine`) keeps only the \
visible and beside spreads; one that takes 30 ms a page \
(`SlowRecordingEngine`, above the 1/60 s frame) keeps the full window.
";
    let typography = Typography::pocketbook();
    let laid_out = LaidOut::new(source, &typography);
    let edge = (typography.width - typography.right) as f32 * 72.0 / 25.4;
    let glyphs = laid_out.document.text(0).unwrap();
    // How far the line with `words` ends before the margin.
    let short = |words: &str| {
        let text = laid_out.texts[0].text();
        let line = text.lines().find(|line| line.contains(words)).unwrap();
        assert!(
            line.trim_end_matches([' ', '\u{ad}']).ends_with(words),
            "{text}"
        );
        let all: String = glyphs.iter().map(|g| g.text.as_str()).collect();
        let end = all.find(words).unwrap() + words.len();
        let mut at = 0;
        let last = glyphs.iter().find(|g| {
            at += g.text.len();
            at >= end
        });
        let corners = last.unwrap().quad.corners;
        edge - corners.map(|c| c.x).into_iter().fold(0.0, f32::max)
    };
    for words in [
        "turned off (with_",
        "hand-over: the running",
        "carries its",
        "found the file",
        "on that pid\u{2019}s",
    ] {
        let short = short(words);
        assert!(short.abs() < 5.0, "{words}: {short}");
    }
    let short = short("renders in milliseconds");
    assert!(short > 40.0, "{short}");
}

/// Every glyph is on the paper, and past the text's right edge by no more
/// than what a sign at a line's end hangs by.
#[test]
fn no_text_is_off_the_page_whatever_it_is() {
    let long = "abcdefghij".repeat(12);
    let signs = |n: usize| {
        let before = "word ".repeat(n);
        format!("{before} `git log origin/main...feature/branch` {before} `https://example.org/`")
    };
    let mut blocks = vec![
        format!("- item `{long}` with `{long}/{long}`"),
        format!("> > quote https://example.org/{long}?q={long}"),
        format!("| a | b | c |\n|---|---|---|\n| `{long}` | {long} | c |\n| x | y | `a/{long}` |"),
        format!("# Heading `{long}`"),
        format!("text[^1]\n\n[^1]: note `{long}` {long}"),
        format!("1. - 1. - 1. deep `{long}` {long}"),
    ];
    // Signs that are shaped as one, at one line's end or another.
    blocks.extend((1..12).map(signs));
    for typography in &presets() {
        for block in &blocks {
            let laid_out = LaidOut::new(block, typography);
            for page in 0..laid_out.texts.len() {
                for glyph in laid_out.document.text(page).unwrap() {
                    let [a, b, ..] = glyph.quad.corners;
                    let right = a.x.max(b.x);
                    let edge = (typography.width - typography.right) as f32 * 72.0 / 25.4;
                    let most = edge + 0.45 * glyph.size;
                    let at = typography.width;
                    assert!(
                        right <= most,
                        "{:?} at {right} of {at}: {block}",
                        glyph.text
                    );
                }
            }
        }
    }
}

/// Words wider than a line, held together by no-break spaces, one of them
/// narrow.
fn held_together() -> Vec<String> {
    (3..12)
        .step_by(4)
        .flat_map(|n| {
            let word = "m".repeat(n);
            ["\u{a0}", "\u{202f}", "-\u{a0}"].map(|space| vec![word.as_str(); 20].join(space))
        })
        .collect()
}

#[test]
fn a_word_broken_at_a_no_break_space_is_copied_as_it_is() {
    for words in held_together() {
        let code_block = format!("```\n{words}\n```");
        for source in [
            words.clone(),
            format!("`{words}`"),
            format!("# {words}"),
            code_block,
        ] {
            for typography in &presets() {
                let copied = LaidOut::new(&source, typography).copied();
                let at = typography.width;
                assert!(!copied.contains('\u{ad}'), "at {at}: {copied:?}");
                let spaced = |text: &str| text.replace(['\u{a0}', '\u{202f}'], " ");
                assert_eq!(spaced(&copied), spaced(&words), "at {at}");
            }
        }
    }
}

/// Two words with more no-break spaces between them than fit on a line.
fn far_apart() -> String {
    format!("Name:{}x", "\u{a0}".repeat(200))
}

#[test]
fn a_long_run_of_no_break_spaces_stays_on_the_page() {
    let words = far_apart();
    for source in [
        words.clone(),
        format!("`{words}`"),
        format!("# {words}"),
        format!("[{words}](http://u.org)"),
        format!("[`{words}`](http://u.org)"),
    ] {
        for typography in &presets() {
            let document = LaidOut::new(&source, typography).document;
            let edge = (typography.width - typography.right) as f32 * 72.0 / 25.4;
            let at = typography.width;
            for page in 0..document.page_count() {
                for glyph in document.text(page).unwrap() {
                    let right = glyph.quad.corners.map(|c| c.x).into_iter();
                    let right = right.fold(0.0, f32::max);
                    let most = edge + 0.45 * glyph.size;
                    assert!(right <= most, "a glyph at {right} of {at}: {source}");
                }
                for area in document.links(page).unwrap().iter().flat_map(|l| &l.areas) {
                    let right = area.x + area.width;
                    assert!(right <= edge + 6.0, "a link at {right} of {at}: {source}");
                }
            }
        }
    }
}

#[test]
fn a_break_before_a_no_break_space_is_found_and_quoted_as_the_space() {
    let mut words = held_together();
    words.push(far_apart());
    for words in words {
        for (source, from) in [(words.clone(), 0), (format!("`{words}`"), 1)] {
            let at = |char| Location { part: 0, char };
            let highlight = Annotation::range(
                at(from),
                at(from + words.chars().count()),
                HighlightColour::Yellow,
            );
            let mut first = None;
            for typography in &presets() {
                let laid_out = LaidOut::new(&source, typography);
                let width = typography.width;
                let query = Query::new(&words).unwrap();
                let found = laid_out.texts.iter().map(|t| t.find(&query).len());
                assert_eq!(found.sum::<usize>(), 1, "{source} at {width}");
                let text = |page: usize| laid_out.texts.get(page);
                let quote = quote_in_flow(&highlight, &laid_out.map, laid_out.texts.len(), text);
                let quote = quote.expect("every page is there").expect("a quote");
                assert_eq!(first.get_or_insert_with(|| quote.clone()), &quote);
                assert!(!quote.exact.contains('\u{ad}'), "at {width}: {quote:?}");
            }
        }
    }
}
