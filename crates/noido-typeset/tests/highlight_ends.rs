//! A highlight made on the page, as a reader makes it, ends with its words:
//! what is written after them later isn't in it.

mod laid_out;

use std::ops::Range;

use laid_out::{LaidOut, epub, presets};
use noido_core::{
    Annotation, Annotations, Caret, FlowCheck, HighlightColour, Location, PageTextState,
    check_in_flow, quote_in_flow,
};
use noido_text::PageText;

impl LaidOut {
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
        made.quote = quote_in_flow(&made, &self.pages()).unwrap();
        assert_eq!(made.quote.as_ref().unwrap().exact, words);
        made
    }

    fn has(&self, highlight: &Annotation) -> bool {
        let check = check_in_flow(highlight, &self.pages()).unwrap();
        assert_ne!(check, FlowCheck::Unknown);
        matches!(check, FlowCheck::Stands(_))
    }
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

/// Highlights each of `items`, words that `bytes` has once, in every layout:
/// it covers nothing else, and the icon of its note is at its end. How many of
/// them have the next on a later page.
fn colours_only_its_words(bytes: &[u8], items: &[String]) -> usize {
    let mut at_page_ends = 0;
    for typography in &presets() {
        let laid_out = LaidOut::new(bytes.to_vec(), typography);
        let last_page = |words: &str| {
            let highlight = laid_out.over(words);
            let mut covered = String::new();
            for (page, text) in laid_out.texts.iter().enumerate() {
                let on = laid_out.on_page(&highlight, page);
                covered.extend(on.into_iter().flat_map(|on| {
                    let chars = text.text().chars().skip(on.start).take(on.len());
                    chars.collect::<Vec<_>>()
                }));
            }
            assert_eq!(unbroken(&covered), unbroken(words));

            // The icon of its note is right after its last character.
            let caret = highlight.caret(&laid_out.map).unwrap();
            assert_eq!(caret.page, *highlight.pages(&laid_out.map).end());
            let text = &laid_out.texts[caret.page];
            let last = text.rects(caret.char - 1..caret.char);
            let last = last.first().expect("the last character is drawn");
            let icon = text.caret_rect(caret.char).unwrap();
            assert_eq!(icon.y, last.y, "{words:?}");
            assert!(
                (icon.x - (last.x + last.width)).abs() < 0.1,
                "{words:?}: {icon:?} after {last:?}"
            );
            caret.page
        };
        let pages: Vec<_> = items.iter().map(|words| last_page(words)).collect();
        at_page_ends += pages.windows(2).filter(|on| on[0] < on[1]).count();
    }
    at_page_ends
}

/// `text` without what the layout adds in words, and without spaces.
fn unbroken(text: &str) -> String {
    let added = |c: char| c.is_whitespace() || c == '\u{ad}';
    text.chars().filter(|&c| !added(c)).collect()
}

impl LaidOut {
    fn on_page(&self, highlight: &Annotation, page: usize) -> Option<Range<usize>> {
        highlight.on_page(page, self.texts[page].char_count(), &self.map)
    }

    /// A highlight on `words`, which may be on several lines, and which the
    /// source has as they are.
    fn over(&self, words: &str) -> Annotation {
        let mut chars = Vec::new();
        for (page, text) in self.texts.iter().enumerate() {
            let text: Vec<char> = text.text().chars().collect();
            for (offset, run) in self.map.runs_on(page) {
                let place = |i| Location {
                    char: run.start.char + i,
                    ..run.start
                };
                chars.extend((0..run.chars).map(|i| (text[offset + i], place(i))));
            }
        }
        chars.retain(|(c, _)| !unbroken(&c.to_string()).is_empty());
        let words: Vec<char> = unbroken(words).chars().collect();
        let on = (chars.windows(words.len()))
            .find(|on| on.iter().map(|(c, _)| c).eq(&words))
            .unwrap_or_else(|| panic!("no {words:?}"));
        let last = on[on.len() - 1].1;
        let end = Location {
            char: last.char + 1,
            ..last
        };
        Annotation::range(on[0].1, end, HighlightColour::Yellow)
    }
}

/// Texts for `count` items, some longer than a line.
fn items(count: usize) -> Vec<String> {
    let item = |n: usize| {
        let more = " and some more words that take up room".repeat(n % 3);
        format!("Item number{n}x{more}")
    };
    (0..count).map(item).collect()
}

#[test]
fn a_highlighted_list_item_leaves_the_next_items_mark_as_it_is() {
    let items = items(60);
    type Mark = fn(usize) -> String;
    let marks: [Mark; 4] = [
        |_| "- ".into(),
        |n| format!("{}. ", n + 1),
        |n| ["- ", "  - ", "    - "][n % 3].into(),
        |_| "- [ ] ".into(),
    ];
    for mark in marks {
        let lines = items.iter().enumerate();
        let source: String = lines.map(|(n, i)| format!("{}{i}\n", mark(n))).collect();
        let at_page_ends = colours_only_its_words(source.as_bytes(), &items);
        assert!(at_page_ends > 5, "only {at_page_ends} ended a page");
    }
    let list: String = items.iter().map(|i| format!("<li>{i}</li>")).collect();
    let book = epub(&[
        &format!("<ul>{list}</ul>"),
        &format!("<ol><li>{NEXT}</li></ol>"),
    ]);
    let items = [items, vec![NEXT.into()]].concat();
    let at_page_ends = colours_only_its_words(&book, &items);
    assert!(at_page_ends > 5, "only {at_page_ends} ended a page");
}

const NEXT: &str = "The next chapter starts with a list.";

/// A header that is there again on the next page has no place in the source.
#[test]
fn a_highlighted_cell_leaves_the_next_and_a_repeated_header_as_they_are() {
    let cells: Vec<_> = (0..120).map(|n| format!("cell{n}x")).collect();
    let mut source = String::from("| Name | Size |\n|---|---|\n");
    for row in cells.chunks(2) {
        source += &format!("| {} | {} |\n", row[0], row[1]);
    }
    let at_page_ends = colours_only_its_words(source.as_bytes(), &cells);
    assert!(at_page_ends > 2, "only {at_page_ends} ended a page");
}

/// What stands for an image that isn't shown is longer than its place in the
/// source, and may be on several lines. On the page where the highlight ends,
/// it covers all of that, and nothing that comes after.
#[test]
fn a_highlight_over_an_image_covers_all_that_stands_for_it() {
    let alts = [
        "a dog",
        "",
        "a dog -",
        "a dog ",
        "a dog that ran far away–over the hills–and never came back–to us",
        "a dog that ran far away—over the hills—and never came back—to us",
        "photos/of/a/dog/that/ran/far/away/over/the/hills/and/never/came/back",
        "a dog that stands far away on the meadow in the last of the sun today",
    ];
    type Source = fn(usize, &str) -> String;
    let sources: [Source; 4] = [
        |n, alt| format!("- w{n}x ![{alt}](x.png)\n"),
        |n, alt| format!("{}. w{n}x ![{alt}](x.png)\n", n + 1),
        |n, alt| format!("w{n}x ![{alt}](x.png) and more.\n\n"),
        |n, alt| format!("w{n}x\n\n![{alt}](x.png)\n\n- The next.\n\n"),
    ];
    let (mut ending_a_page, mut broken_over_pages) = (0, 0);
    for (alt, source) in alts.iter().flat_map(|alt| sources.map(|s| (alt, s))) {
        let shown = if alt.is_empty() { "[image]" } else { alt };
        let source: String = (0..60).map(|n| source(n, alt)).collect();
        for typography in &presets() {
            let laid_out = LaidOut::new(source.clone().into_bytes(), typography);
            for n in 0..60 {
                let words = format!("w{n}x");
                let (page, text, from) = (laid_out.texts.iter().enumerate())
                    .find_map(|(page, text)| Some((page, text, text.text().find(&words)?)))
                    .unwrap();
                let chars: Vec<char> = text.text().chars().collect();
                let from = text.text()[..from].chars().count();
                let after = from + words.len();
                let Some(gap) = chars[after..].iter().position(|c| !c.is_whitespace()) else {
                    continue; // The image is on the next page.
                };
                let at = |char| Caret { page, char };
                let known = |page: usize| PageTextState::Known(&laid_out.texts[page]);
                let made = |end| {
                    let colour = HighlightColour::Yellow;
                    Annotation::from_carets(at(from), at(end), colour, &laid_out.map, known)
                };
                // Made with an end anywhere in it.
                let highlight = made(after + gap + 1).unwrap();
                let on = laid_out.on_page(&highlight, page).unwrap();
                assert_eq!(on.start, from);
                let covered: String = chars[on.clone()].iter().collect();
                let rest: String = chars[on.end..].iter().collect();
                let all = unbroken(&format!("{words}{shown}"));
                if unbroken(&covered) == all {
                    ending_a_page += usize::from(rest.is_empty());
                } else {
                    let is_part = all.starts_with(&unbroken(&covered));
                    assert!(is_part, "{covered:?} of {all:?}");
                    assert_eq!(unbroken(&rest), "", "after {covered:?} of {all:?}");
                    broken_over_pages += 1;
                }
                assert!(!covered.ends_with(['\n', '\u{ad}']), "{covered:?}");
                assert_eq!(made(on.end).as_ref(), Some(&highlight));
                let (start, end) = highlight.carets(&laid_out.map).unwrap();
                assert_eq!((start, end), (at(from), at(on.end)));
                let mut list = Annotations::from_items(vec![highlight]);
                assert!(!list.set_range(list.ids()[0], start, end, &laid_out.map, known));
            }
        }
    }
    assert!(ending_a_page > 5, "only {ending_a_page}");
    assert!(broken_over_pages > 5, "only {broken_over_pages}");
}

/// The hyphen that the layout adds where a line is broken in a word isn't
/// coloured by a highlight that ends there.
#[test]
fn a_highlight_that_ends_where_a_word_is_broken_leaves_the_hyphen_out() {
    let source = "Extraordinary responsibilities notwithstanding, internationalization \
                  incomprehensibly characterizes representatives. "
        .repeat(20);
    let mut hyphens = 0;
    for typography in &presets() {
        let laid_out = LaidOut::new(source.clone().into_bytes(), typography);
        for (page, text) in laid_out.texts.iter().enumerate() {
            let added = |&(_, c): &(usize, char)| c == '\u{ad}';
            for (hyphen, _) in text.text().chars().enumerate().filter(added) {
                let at = |char| Caret { page, char };
                for end in [hyphen, hyphen + 1] {
                    let colour = HighlightColour::Yellow;
                    let known = |page: usize| PageTextState::Known(&laid_out.texts[page]);
                    let (from, to) = (at(hyphen - 2), at(end));
                    let made = Annotation::from_carets(from, to, colour, &laid_out.map, known);
                    let on = laid_out.on_page(&made.unwrap(), page);
                    assert_eq!(on, Some(hyphen - 2..hyphen));
                }
                hyphens += 1;
            }
        }
    }
    assert!(hyphens > 5, "only {hyphens}");
}
