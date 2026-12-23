//! The whole pipeline on the sample: the page text and the location map
//! must agree character for character.

use std::path::PathBuf;

use noido_blocks::markdown::parse;
use noido_blocks::{Block, BlockKind, Style, Text};
use noido_core::Typography;
use noido_engine::{LocationMap, Run};
use noido_text::{PageText, on_page};
use noido_typeset::{Book, typeset, typeset_in, typeset_with};
use unicode_normalization::UnicodeNormalization;

/// B-format, as the window sees it.
const PAGE: (f32, f32) = (365.67, 561.26);
/// The left of the measure on B-format.
const LEFT: f32 = (365.67 - 270.0) / 2.0;

/// A page's text as the window builds it: only the glyphs on the paper.
fn window_text(glyphs: Vec<noido_engine::Glyph>) -> PageText {
    text_on(PAGE, glyphs)
}

/// The same on a page of another size.
fn text_on(page: (f32, f32), glyphs: Vec<noido_engine::Glyph>) -> PageText {
    PageText::new(on_page(glyphs, page.0, page.1))
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn sample() -> String {
    std::fs::read_to_string(fixture("sample.md")).unwrap()
}

/// Every text of the tree, in source order.
fn texts<'a>(blocks: &'a [Block], out: &mut Vec<&'a Text>) {
    for block in blocks {
        match &block.kind {
            BlockKind::Heading { text, .. }
            | BlockKind::Paragraph(text)
            | BlockKind::Caption(text)
            | BlockKind::CaptionOver(text)
            | BlockKind::Code { text, .. } => out.push(text),
            BlockKind::Quote(inner) | BlockKind::Footnote { blocks: inner, .. } => {
                texts(inner, out);
            }
            BlockKind::List { lead, items, .. } => {
                texts(lead, out);
                for item in items {
                    texts(&item.blocks, out);
                }
            }
            BlockKind::Table { head, rows, .. } => {
                out.extend(head.iter().chain(rows.iter().flatten()).map(|c| &c.text));
            }
            _ => {}
        }
    }
}

/// The runs of `page`, each with its offset among the page's characters.
fn placed_runs(map: &LocationMap, page: usize, chars: usize) -> Vec<(usize, Run)> {
    let mut out: Vec<(usize, Run)> = Vec::new();
    for c in 0..chars {
        let Some(at) = map.location(page, c) else {
            break;
        };
        if map.page_char(at) != Some((page, c)) {
            continue; // a character without a source
        }
        let Some((p, run)) = map.line(at) else {
            continue;
        };
        let inside = at.char - run.start.char;
        if p != page || inside >= run.chars {
            continue;
        }
        let offset = c - inside;
        if out.last().is_none_or(|(o, _)| *o != offset) {
            out.push((offset, run));
        }
    }
    out
}

/// What the page should show for `run`: the drawn characters of its
/// source, or the stand-in drawn in their place. None: not checked
/// (a footnote number, which the notes numbering decides).
fn drawn_for(texts: &[&Text], run: &Run) -> Option<String> {
    let text = texts
        .iter()
        .find(|t| {
            t.segments
                .iter()
                .any(|s| s.source.start <= run.start.char && run.start.char < s.source.end)
        })
        .expect("a run starts in some text");
    let drawn = text
        .drawn_of(run.start.char)
        .expect("a run starts on a drawn character");
    // The text as shown from `drawn` on: stand-ins in place of what they
    // stand for. A footnote's number is not checked.
    let mut shown = String::new();
    let mut at = drawn;
    while at < text.string.len() && shown.chars().count() < run.chars + 2 {
        match text.styles.iter().find(|s| s.drawn.contains(&at)) {
            Some(s) => {
                match &s.style {
                    Style::FootnoteRef { .. } if shown.chars().count() < run.chars => return None,
                    Style::FootnoteRef { .. } => break,
                    Style::Image { alt, .. } if alt.is_empty() => shown.push_str("[image]"),
                    Style::Image { alt, .. } => shown.push_str(alt),
                    Style::TaskBox { checked } => {
                        shown.push(if *checked { '\u{2611}' } else { '\u{2610}' });
                    }
                    _ => shown.push_str(&text.string[at..s.drawn.end]),
                }
                at = s.drawn.end;
            }
            None => {
                let c = text.string[at..].chars().next().unwrap();
                shown.push(c);
                at += c.len_utf8();
            }
        }
    }
    // Page text is NFC; a composed accent is one character there.
    Some(shown.nfc().take(run.chars).collect())
}

fn page_text_and_runs_agree_on(source: &str, at_least: usize) -> usize {
    page_text_and_runs_agree_in(&typeset(source), source, at_least)
}

/// `book` is `source` typeset.
fn page_text_and_runs_agree_in(book: &Book, source: &str, at_least: usize) -> usize {
    page_text_and_runs_agree_at(PAGE, book, source, at_least)
}

/// `book` has pages of the size `paper`.
fn page_text_and_runs_agree_at(
    paper: (f32, f32),
    book: &Book,
    source: &str,
    at_least: usize,
) -> usize {
    let map = book.locations();
    let tree = parse(source);
    let mut all = Vec::new();
    texts(&tree.blocks, &mut all);
    let mut checked = 0;
    for page in 0..book.page_count() {
        let text = text_on(paper, book.glyphs(page));
        let chars = text.char_count();
        let runs = placed_runs(&map, page, chars);
        assert!(
            !runs.is_empty() || text.text().chars().all(char::is_whitespace),
            "page {page} has text but no runs"
        );
        for (offset, run) in runs {
            let on_page: String = text.text().chars().skip(offset).take(run.chars).collect();
            let Some(from_source) = drawn_for(&all, &run) else {
                continue;
            };
            assert_eq!(on_page, from_source, "page {page}, run {run:?}");
            checked += 1;
        }
    }
    assert!(checked >= at_least, "only {checked} runs checked");
    book.page_count()
}

#[test]
fn page_text_and_runs_agree() {
    page_text_and_runs_agree_on(&sample(), 20);
}

#[test]
fn the_locations_guarantee_holds_in_a4() {
    let a4 = |source: &str| {
        let book = typeset_with(source, &Typography::a4());
        page_text_and_runs_agree_at((595.28, 841.89), &book, source, 20)
    };
    let pocketbook = page_text_and_runs_agree_on(&sample(), 20);
    let a4_pages = a4(&sample());
    assert!(a4_pages <= pocketbook, "{a4_pages} against {pocketbook}");
    a4(&tables_source());
}

#[test]
fn page_text_and_runs_agree_with_images() {
    let source = std::fs::read_to_string(fixture("images.md")).unwrap();
    let book = typeset_in(&source, &fixture(""));
    page_text_and_runs_agree_in(&book, &source, 10);
}

#[test]
fn page_text_and_runs_agree_with_crlf_and_bom() {
    let source = format!("\u{feff}{}", sample().replace('\n', "\r\n"));
    page_text_and_runs_agree_on(&source, 20);
}

#[test]
fn an_empty_file_is_one_blank_page() {
    let book = typeset("");
    assert_eq!(book.page_count(), 1);
    assert!(book.glyphs(0).is_empty());
}

#[test]
fn front_matter_alone_is_one_blank_page() {
    assert_eq!(typeset("---\ntitle: x\n---\n").page_count(), 1);
}

#[test]
fn locations_come_in_source_order() {
    let book = typeset(&sample());
    let map = book.locations();
    let mut last = None;
    for page in 0..book.page_count() {
        let chars = window_text(book.glyphs(page)).char_count();
        for (_, run) in placed_runs(&map, page, chars) {
            assert!(last.is_none_or(|l| l < run.start), "{run:?} after {last:?}");
            last = Some(run.start);
        }
    }
    assert!(last.is_some());
}

#[test]
fn awkward_text_keeps_page_text_and_runs_together() {
    let long = "word ".repeat(1500);
    let source = format!(
        "# Title\n\ncaf\u{65}\u{301} naive \u{1F600} \u{4E2D}\u{6587} \u{fb01}ne\n\n\
         http://example.org/{}\n\n{long}\n\n## Two\n\nA &amp; B -- \"c\" `code` end  \nnext\n",
        "x".repeat(400)
    );
    let pages = page_text_and_runs_agree_on(&source, 50);
    assert!(pages > 2, "{pages} pages");
}

#[test]
fn spacing_diacritics_and_stray_marks_keep_page_text_and_runs_together() {
    let source = "a^b `c` \u{b4}d\u{a8}e \u{2dc}f and a \u{301}b\n\n\u{301}start ^ end\n\n\
                  ^caret\n";
    let book = typeset(source);
    let text = PageText::new(book.glyphs(0));
    assert!(text.char_count() > 20);
    page_text_and_runs_agree_on(source, 5);
}

/// Every glyph lies on the paper, and no non-blank character is lost.
fn sets_inside_the_paper(source: &str, expected: &str) {
    let book = typeset(source);
    let mut shown = String::new();
    for page in 0..book.page_count() {
        let glyphs = book.glyphs(page);
        for g in &glyphs {
            for c in g.quad.corners {
                assert!(
                    (0.0..=PAGE.0).contains(&c.x),
                    "page {page}: {:?} at x {}",
                    g.text,
                    c.x
                );
            }
        }
        let text = PageText::new(glyphs);
        // Break marks (soft hyphens) show nothing.
        shown.extend(
            text.text()
                .chars()
                .filter(|&c| !c.is_whitespace() && c != '\u{ad}'),
        );
    }
    assert_eq!(shown, expected);
    page_text_and_runs_agree_on(source, 1);
}

#[test]
fn long_inline_code_stays_on_the_paper() {
    let code = "a_b".repeat(40);
    sets_inside_the_paper(
        &format!("Before `{code}` after.\n"),
        &format!("Before{code}after."),
    );
}

#[test]
fn a_long_url_stays_on_the_paper() {
    let url = format!("http://example.org/{}", "x".repeat(400));
    sets_inside_the_paper(&format!("See {url} now.\n"), &format!("See{url}now."));
}

#[test]
fn a_cjk_paragraph_stays_on_the_paper() {
    let cjk: String = "\u{4E2D}\u{6587}\u{5B57}".repeat(70);
    sets_inside_the_paper(&format!("{cjk}\n"), &cjk);
}

/// What copying every page gives, the pages read as the window reads a
/// reflowing document.
fn copied(source: &str) -> String {
    let book = typeset(source);
    let pages: Vec<PageText> = (0..book.page_count())
        .map(|page| PageText::with_marked_hyphens(on_page(book.glyphs(page), PAGE.0, PAGE.1)))
        .collect();
    let pieces: Vec<(&PageText, std::ops::Range<usize>)> =
        pages.iter().map(|p| (p, 0..p.char_count())).collect();
    noido_text::copy_text(&pieces)
}

#[test]
fn a_word_broken_for_want_of_room_copies_whole() {
    let url = format!("http://example.org/{}", "x/".repeat(200));
    assert_eq!(
        copied(&format!("See {url} now.\n")),
        format!("See {url} now.")
    );
    let code = "a_b".repeat(40);
    assert_eq!(
        copied(&format!("Before `{code}` after.\n")),
        format!("Before {code} after.")
    );
    let cjk: String = "\u{4E2D}\u{6587}\u{5B57}".repeat(70);
    assert_eq!(copied(&format!("{cjk}\n")), cjk);
}

#[test]
fn a_wrapped_code_line_copies_whole() {
    let line = "let x = ".to_string() + &"a_b + ".repeat(30) + "c;";
    assert_eq!(copied(&format!("```\n{line}\n```\n")), line);
}

#[test]
fn a_document_nested_too_deep_is_set_without_running_out_of_stack() {
    let n = 10_000;
    // Blocks, then styles, which nest by a list of their own.
    let mut deep: Vec<String> = ["> ", "- ", "> - ", "1. "]
        .iter()
        .map(|open| format!("{}deep", open.repeat(n)))
        .collect();
    deep.push(format!("{}deep{}", "*".repeat(n), "*".repeat(n)));
    deep.push(format!("{}deep{}", "[".repeat(n), "](u)".repeat(n)));
    for body in deep {
        let what = body[..8].to_string();
        let source = format!("Before.\n\n{body}\n\nAfter.\n");
        // The default stack of a thread Rust starts, as the app's threads have.
        std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(move || page_text_and_runs_agree_on(&source, 3))
            .unwrap()
            .join()
            .unwrap_or_else(|_| panic!("{what:?}"));
    }
}

/// Tables of every kind the window meets in markdown: links, a note and
/// code in cells, a short row, a table that breaks over pages, one in a
/// list item.
fn tables_source() -> String {
    let mut md = String::from(
        "Before the tables.\n\n\
         | Name | Link | Note | Code |\n|---|---|---|---|\n\
         | a | [site](http://x.org) | see[^n] | `x = 1` |\n| b | c |\n\n\
         | Headword | Value |\n|---|---:|\n",
    );
    for i in 0..60 {
        md.push_str(&format!("| word{i} | {i}.5 |\n"));
    }
    md.push_str("\n- item\n\n  | Pq | Qq |\n  |---|---|\n  | Rr | Ss |\n\n[^n]: A note.\n");
    md
}

#[test]
fn page_text_and_runs_agree_in_tables() {
    let pages = page_text_and_runs_agree_on(&tables_source(), 20);
    assert!(pages >= 3, "the long table breaks: {pages} pages");
}

#[test]
fn a_repeated_header_is_found_once() {
    let source = tables_source();
    let book = typeset(&source);
    let map = book.locations();
    let at = source[..source.find("Headword").unwrap()].chars().count();
    let mut shown = 0;
    let mut mapped = 0;
    for page in 0..book.page_count() {
        let text = window_text(book.glyphs(page));
        if text.text().contains("Headword") {
            shown += 1;
        }
        for (_, run) in placed_runs(&map, page, text.char_count()) {
            if run.start.char <= at && at < run.start.char + run.chars {
                mapped += 1;
            }
        }
    }
    assert!(shown >= 2, "the header repeats: {shown}");
    assert_eq!(mapped, 1);
}

/// Sets `source` and checks that nothing is drawn outside the text
/// block, and that no page is without text.
fn sets_in_the_text_block(source: &str) -> noido_typeset::Book {
    let book = typeset(source);
    for page in 0..book.page_count() {
        let glyphs = book.glyphs(page);
        assert!(!glyphs.is_empty(), "page {page} is blank");
        for g in &glyphs {
            let (min, max) = g.quad.bounds();
            assert!(
                min.x >= LEFT - 3.0
                    && max.x <= PAGE.0 - LEFT + 3.0
                    && min.y >= 56.0 - 3.0
                    && max.y <= 56.0 + 434.0 + 3.0,
                "page {page}: {:?} at {:?}",
                g.text,
                g.quad
            );
        }
    }
    book
}

/// A table of `columns` columns and 60 rows, its first header cell
/// `words` words long.
fn tall_header_source(words: usize, columns: usize) -> String {
    let mut md = format!("Before.\n\n| {}|", "headword ".repeat(words));
    for c in 1..columns {
        md.push_str(&format!(" Column{c} |"));
    }
    md.push_str(&format!("\n{}|\n", "|---".repeat(columns)));
    for r in 0..60 {
        md.push_str(&format!(
            "| row{r}x |{}\n",
            " column99 |".repeat(columns - 1)
        ));
    }
    md.push_str("\nAfter.\n");
    md
}

#[test]
fn a_tall_header_stays_on_the_paper_and_is_set_once() {
    // Upright and, with nine columns, sideways.
    for (words, columns) in [(700, 1), (700, 2), (90, 9), (260, 9)] {
        let source = tall_header_source(words, columns);
        let book = sets_in_the_text_block(&source);
        let text: String = (0..book.page_count())
            .map(|p| window_text(book.glyphs(p)).text().to_string())
            .collect();
        let what = format!("{words} words, {columns} columns");
        let letters: String = text.chars().filter(|c| c.is_alphanumeric()).collect();
        assert_eq!(letters.matches("headword").count(), words, "{what}");
        for r in 0..60 {
            let row = format!("row{r}x");
            assert_eq!(letters.matches(&row).count(), 1, "{what}: {row}");
        }
        page_text_and_runs_agree_on(&source, 20);
    }
}

/// The left of the first glyph drawing `text`, over all pages.
fn left_of(source: &str, text: &str) -> f32 {
    let book = typeset(source);
    (0..book.page_count())
        .flat_map(|p| book.glyphs(p))
        .find(|g| g.text == text)
        .map(|g| g.quad.bounds().0.x)
        .expect("drawn")
}

#[test]
fn a_table_in_a_list_is_centred_in_the_inset_measure() {
    let table = "| Pq | Qq |\n|---|---|\n| Rr | Ss |\n";
    let plain = left_of(table, "P");
    let listed = left_of(&format!("- item\n\n  {}", table.replace('\n', "\n  ")), "P");
    // Centred: a narrow table is not at the left of its measure.
    assert!(plain > LEFT + 10.0, "{plain}");
    assert!(listed > plain + 1.0, "{listed} vs {plain}");
}

/// A table of nine one-word columns: too wide upright even at 8 pt, so
/// set sideways; `rows` body rows, the first cell of the first a link.
fn sideways_source(rows: usize) -> String {
    let mut md = String::from("Before the sideways table.\n\n");
    md.push_str("| Alpha | Bravo | Charlie | Delta | Echo | Foxtrot | Golfing | Hotel | India |\n");
    md.push_str("|---|---|---|---|---|---|---|---|---|\n");
    for r in 0..rows {
        let first = if r == 0 {
            "[linked](http://x.org)".to_string()
        } else {
            format!("row{r}")
        };
        md.push_str(&format!(
            "| {first} | column2 | column3 | column4 | column5 | column6 | column7 | column8 | column9 |\n"
        ));
    }
    md.push_str("\nAfter the sideways table.\n");
    md
}

/// The pages whose text holds `word`.
fn pages_with(book: &noido_typeset::Book, word: &str) -> Vec<usize> {
    (0..book.page_count())
        .filter(|&p| window_text(book.glyphs(p)).text().contains(word))
        .collect()
}

#[test]
fn page_text_and_runs_agree_on_sideways_tables() {
    page_text_and_runs_agree_on(&sideways_source(3), 5);
    let pages = page_text_and_runs_agree_on(&sideways_source(80), 20);
    assert!(pages >= 4, "{pages}");
}

#[test]
fn a_sideways_table_reads_in_order() {
    let book = typeset(&sideways_source(3));
    let page = pages_with(&book, "Charlie")[0];
    let text = window_text(book.glyphs(page)).text().to_string();
    let order = [
        "Alpha", "Bravo", "India", "linked", "column9", "row1", "row2", "column9",
    ];
    let mut at = 0;
    for word in order {
        let found = text[at..]
            .find(word)
            .unwrap_or_else(|| panic!("{word} after {at} in {text:?}"));
        at += found + word.len();
    }
}

#[test]
fn the_page_before_a_sideways_table_ends_early() {
    let book = typeset(&sideways_source(80));
    let before = pages_with(&book, "Before")[0];
    let table = pages_with(&book, "Charlie");
    let after = pages_with(&book, "After")[0];
    assert_eq!(table[0], before + 1);
    assert!(table.len() >= 2, "{table:?}");
    assert_eq!(after, table.last().unwrap() + 1);
    // Sideways: its glyphs run up the page.
    let glyphs = book.glyphs(table[0]);
    let g = glyphs.iter().find(|g| g.text == "C").unwrap();
    let [start, end, ..] = g.quad.corners;
    assert!(
        (end.x - start.x).abs() < 0.01 && end.y < start.y,
        "{:?}",
        g.quad
    );
}

#[test]
fn a_link_in_a_sideways_table_covers_its_text() {
    let book = typeset(&sideways_source(3));
    let page = pages_with(&book, "linked")[0];
    let links = book.links(page);
    assert_eq!(links.len(), 1, "{links:?}");
    let glyphs = book.glyphs(page);
    let l = glyphs.iter().find(|g| g.text == "k").unwrap(); // only "linked" has one
    let (min, max) = l.quad.bounds();
    let (cx, cy) = ((min.x + max.x) / 2.0, (min.y + max.y) / 2.0);
    assert!(
        links[0]
            .areas
            .iter()
            .any(|a| a.x <= cx && cx <= a.x + a.width && a.y <= cy && cy <= a.y + a.height),
        "{:?} misses ({cx}, {cy})",
        links[0].areas
    );
}

#[test]
fn the_tables_fixture_reads_as_it_is_set() {
    let md = std::fs::read_to_string(fixture("tables.md")).unwrap();
    let pages = page_text_and_runs_agree_on(&md, 10);
    assert!(pages >= 3, "{pages}");
}

#[test]
fn emoji_keep_their_characters_and_their_places() {
    let sequences = [
        "\u{2705}",
        "\u{26a0}\u{fe0f}",
        "\u{260e}\u{fe0e}",
        "\u{1f469}\u{200d}\u{1f680}",
        "\u{1f44d}\u{1f3fd}",
        "\u{1f1f8}\u{1f1ea}",
        "1\u{fe0f}\u{20e3}",
    ]
    .join(" ");
    let source = format!(
        "# Head {sequences} end\n\nBody {sequences} end\n\n- [x] item {sequences} end\n\n\
         `code {sequences} end`\n"
    );
    page_text_and_runs_agree_on(&source, 4);
    let book = typeset(&source);
    let text: String = (0..book.page_count())
        .flat_map(|p| book.glyphs(p))
        .map(|g| g.text)
        .collect();
    // An overlong line may break; what a break adds is not the text's.
    let text = text.replace('\u{ad}', "");
    for start in ["Head", "Body", "item", "code"] {
        assert!(text.contains(&format!("{start} {sequences} end")), "{text}");
    }
}
