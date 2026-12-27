//! A highlight made on the page, as a reader makes it, ends with its words:
//! what is written after them later isn't in it.

use std::io::{Cursor, Write};

use noido_core::{
    Annotation, Annotations, Caret, FlowCheck, HighlightColour, LocationMap, PageTextState,
    Typography, check_in_flow, quote_in_flow,
};
use noido_engine::{PdfBytes, PdfEngine};
use noido_text::{PageText, on_page};
use noido_typeset::TypesetEngine;

struct LaidOut {
    texts: Vec<PageText>,
    map: LocationMap,
}

impl LaidOut {
    fn new(bytes: Vec<u8>, typography: &Typography) -> Self {
        let engine = TypesetEngine::new(None, typography);
        let document = engine.open(PdfBytes::from(bytes)).unwrap();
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

    /// A highlight from the start of `words`, which are on one line, to
    /// `more` characters after them; past the page's, to the next page.
    fn highlight(&self, words: &str, more: usize) -> Annotation {
        let on = |text: &PageText| text.text().find(words);
        let page = self.texts.iter().position(|text| on(text).is_some());
        let page = page.unwrap_or_else(|| panic!("no {words:?}"));
        let text = self.texts[page].text();
        let start = text[..on(&self.texts[page]).unwrap()].chars().count();
        let at = |char| Caret { page, char };
        let end = start + words.chars().count() + more;
        let end = if end > self.texts[page].char_count() {
            Caret {
                page: page + 1,
                char: 0,
            }
        } else {
            at(end)
        };
        let known = |page: usize| PageTextState::Known(&self.texts[page]);
        let colour = HighlightColour::Yellow;
        let made = Annotation::from_carets(at(start), end, colour, &self.map, known);
        let mut made = made.unwrap();
        let text = |page: usize| self.texts.get(page);
        made.quote = quote_in_flow(&made, &self.map, self.texts.len(), text).unwrap();
        assert_eq!(made.quote.as_ref().unwrap().exact, words);
        made
    }

    fn has(&self, highlight: &Annotation) -> bool {
        let text = |page: usize| self.texts.get(page);
        let pages = self.texts.len();
        let check = check_in_flow(highlight, &self.map, pages, text, |_| false).unwrap();
        assert_ne!(check, FlowCheck::Unknown);
        matches!(check, FlowCheck::Stands(_))
    }
}

/// Pocketbook, A4 and a narrow page of large type.
fn presets() -> [Typography; 3] {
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
}

/// The highlight on `words` in `source`, made in Pocketbook with its end at
/// `more` characters after them, is there in every layout of each of
/// `versions`.
fn stays(words: &str, more: usize, source: &[u8], versions: &[Vec<u8>]) {
    let made = LaidOut::new(source.to_vec(), &presets()[0]).highlight(words, more);
    for (n, version) in versions.iter().enumerate() {
        for typography in &presets() {
            let laid_out = LaidOut::new(version.clone(), typography);
            assert!(laid_out.has(&made), "{words:?} and {more} in version {n}");
        }
    }
}

/// `text` with each of `changes` made to it, `from` to `to`.
fn changed(text: &str, changes: &[(&str, &str)]) -> Vec<Vec<u8>> {
    let change = |(from, to): &(&str, &str)| {
        assert_eq!(text.matches(from).count(), 1, "{from:?}");
        text.replace(from, to).into_bytes()
    };
    changes.iter().map(change).collect()
}

const FOX: &str = "The first line is here.\n\nA fox jumps over the lazy dog today.\n\n\
                   ## A heading\n\nThe last words are said.\n";

#[test]
fn text_written_after_a_highlighted_paragraph_is_not_in_the_highlight() {
    let versions = changed(
        FOX,
        &[
            ("today.\n", "today. It was fun.\n"),
            ("today.\n", "today.)\n"),
            ("today.\n\n## A heading\n\n", "today.\n"),
            ("## A", "Another paragraph.\n\n## A"),
            ("## A", "A"),
            ("## A heading\n\n", ""),
            ("today.\n", "today.[^1]\n"),
        ],
    );
    // To the caret after the last word, and to the next line's start.
    for more in [0, 1] {
        stays(
            "jumps over the lazy dog today.",
            more,
            FOX.as_bytes(),
            &versions,
        );
        // Fewer than 20 letters: the words before it tell.
        stays("lazy dog today.", more, FOX.as_bytes(), &versions);
    }
}

#[test]
fn text_written_after_a_highlighted_list_item_or_cell_is_not_in_it() {
    let list = "- buy the milk today\n- buy the eggs today\n- buy the bread today\n";
    let changes = [
        ("eggs today", "eggs today."),
        ("eggs today", "eggs today, please"),
    ];
    stays(
        "buy the eggs today",
        0,
        list.as_bytes(),
        &changed(list, &changes),
    );
    // A word that is a longer one now is there still, as far as it went.
    let table = "| Name | Size |\n|---|---|\n| apple tree | large |\n| pear tree | small |\n";
    let changes = [("apple tree", "apple trees"), ("large", "huge")];
    stays("apple tree", 0, table.as_bytes(), &changed(table, &changes));
}

#[test]
fn text_written_at_the_documents_end_or_a_line_s_is_not_in_the_highlight() {
    let source = "Some words come first.\n\nThe last paragraph is a long one.\n";
    let changes = [
        ("long one.", "long one. More."),
        ("long one.\n", "long one.\n\nMore.\n"),
    ];
    let words = "last paragraph is a long one.";
    stays(words, 0, source.as_bytes(), &changed(source, &changes));

    // To the end of a line in a paragraph, where a space hangs.
    let source = "Some plain words that run on for a while so that the line is broken \
                  somewhere in the middle of it, and then go on.\n";
    let page = LaidOut::new(source.into(), &presets()[0]);
    let line = page.texts[0].text().lines().next().unwrap();
    let words = line.trim_end();
    assert_eq!(line.len(), words.len() + 1);
    let comma = source.replace(words, &format!("{words},")).into_bytes();
    for more in [0, 1, 2] {
        stays(words, more, source.as_bytes(), std::slice::from_ref(&comma));
    }
}

#[test]
fn a_highlight_that_ends_at_an_image_ends_with_its_words() {
    let source = "The first line is here.\n\nA fox jumps over the lazy dog today.\n\n\
                  ![a dog](dog.png)\n\nThe last words are said.\n";
    let changes = [
        ("today.\n", "today. It was fun.\n"),
        ("![a dog](dog.png)\n\n", ""),
        ("![", "<!-- no -->\n\n!["),
    ];
    for more in [0, 1] {
        let words = "jumps over the lazy dog today.";
        stays(words, more, source.as_bytes(), &changed(source, &changes));
    }
}

/// A book of `chapters`, each a file of paragraphs.
fn epub(chapters: &[&str]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut add = |name: &str, text: &str| {
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(name, options).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    };
    add("mimetype", "application/epub+zip");
    add(
        "META-INF/container.xml",
        r#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
    );
    let (mut items, mut spine) = (String::new(), String::new());
    for (n, text) in chapters.iter().enumerate() {
        items +=
            &format!(r#"<item id="c{n}" href="c{n}.xhtml" media-type="application/xhtml+xml"/>"#);
        spine += &format!(r#"<itemref idref="c{n}"/>"#);
        add(
            &format!("c{n}.xhtml"),
            &format!(r#"<html xmlns="http://www.w3.org/1999/xhtml"><body>{text}</body></html>"#),
        );
    }
    add(
        "book.opf",
        &format!(
            r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest>{items}</manifest><spine>{spine}</spine></package>"#
        ),
    );
    zip.finish().unwrap().into_inner()
}

#[test]
fn text_written_after_a_highlight_at_a_chapters_end_is_not_in_it() {
    let next = "<p>Another chapter is here.</p>";
    let last = "<p>The first line is here.</p><p>A fox jumps over the lazy dog today.</p>";
    let versions = [
        last.replace("today.", "today. It was fun."),
        format!("{last}<p>It was fun.</p>"),
        last.replace("today.", "today.<br/>It was fun."),
    ];
    let versions = versions.map(|last| epub(&[&last, next]));
    for more in [0, 1] {
        let words = "jumps over the lazy dog today.";
        stays(words, more, &epub(&[last, next]), &versions);
    }
}

/// Its ends on the page, where its handles are, are those it was made with:
/// letting go of them there changes nothing.
#[test]
fn a_highlights_own_ends_make_the_same_highlight() {
    for name in ["sample.md", "tables.md", "images.md", "book.epub"] {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/");
        let bytes = std::fs::read(format!("{folder}{name}")).unwrap();
        for typography in &presets() {
            let LaidOut { texts, map } = LaidOut::new(bytes.clone(), typography);
            let known = |page: usize| match texts.get(page) {
                Some(text) => PageTextState::Known(text),
                None => PageTextState::Unknown,
            };
            let mut made = 0;
            for (page, text) in texts.iter().enumerate() {
                let chars = text.text().chars().enumerate();
                let ends = chars.filter(|(_, c)| c.is_whitespace()).map(|(at, _)| at);
                for char in ends.flat_map(|at| [at, at + 1]) {
                    let from = Caret {
                        page,
                        char: char.saturating_sub(30),
                    };
                    let to = Caret { page, char };
                    let colour = HighlightColour::Yellow;
                    let highlight = Annotation::from_carets(from, to, colour, &map, known);
                    let Some(highlight) = highlight else {
                        continue;
                    };
                    let (from, to) = highlight.carets(&map).expect("on the text");
                    let mut list = Annotations::from_items(vec![highlight]);
                    assert!(
                        !list.set_range(list.ids()[0], from, to, &map, known),
                        "{name} {to:?}"
                    );
                    made += 1;
                }
            }
            assert!(made > 20, "only {made} in {name}");
        }
    }
}
