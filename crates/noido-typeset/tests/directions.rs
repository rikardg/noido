//! Text with right-to-left letters is on the page in the source's order.

use noido_core::{
    Annotation, FlowCheck, HighlightColour, Location, LocationMap, Typography, check_in_flow,
    quote_in_flow,
};
use noido_engine::{PdfBytes, PdfEngine};
use noido_text::{PageText, Query, copy_text, on_page};
use noido_typeset::TypesetEngine;

/// A document's pages as the window reads them, and where their characters
/// are from.
struct LaidOut {
    texts: Vec<PageText>,
    map: LocationMap,
    key: String,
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
        Self {
            texts: (0..document.page_count()).map(text).collect(),
            map: document.locations(),
            key: document.layout_key().unwrap(),
        }
    }

    fn copied(&self) -> String {
        let pages: Vec<_> = (self.texts.iter())
            .map(|text| (text, 0..text.char_count()))
            .collect();
        copy_text(&pages)
    }

    fn quote(&self, start: Location, chars: usize) -> Option<String> {
        let end = Location {
            char: start.char + chars,
            ..start
        };
        let highlight = Annotation::range(start, end, HighlightColour::Yellow);
        let text = |page: usize| self.texts.get(page);
        let quote = quote_in_flow(&highlight, &self.map, self.texts.len(), text);
        let quote = quote.expect("every page is there")?;
        Some([quote.prefix, quote.exact, quote.suffix].join("|"))
    }
}

/// A page of a few words, so that lines and pages break often.
fn narrow() -> Typography {
    Typography {
        width: 90.0,
        height: 110.0,
        left: 10.0,
        right: 10.0,
        size: 14.0,
        leading: 18.0,
        ..Typography::pocketbook()
    }
}

fn presets() -> [Typography; 3] {
    [Typography::pocketbook(), Typography::a4(), narrow()]
}

/// The same numbers every time.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }

    fn of<'a>(&mut self, all: &[&'a str]) -> &'a str {
        all[self.below(all.len())]
    }

    fn words(&mut self, words: &[&str], count: usize) -> String {
        let after = ["", " ", " ", " ", " - ", ", "];
        (0..count)
            .flat_map(|_| [self.of(words), self.of(&after)])
            .collect()
    }

    /// A document of a few blocks of `words`.
    fn document(&mut self, words: &[&str]) -> String {
        let mut source = String::new();
        for _ in 0..1 + self.below(4) {
            let most = if self.below(4) == 0 { 60 } else { 8 };
            let count = 1 + self.below(most);
            let text = self.words(words, count);
            source.push_str(&match self.below(8) {
                0 => format!("# {text}"),
                1 => format!("- {text}\n- {text}"),
                2 => format!("> {text}"),
                3 => format!("| {text} | {text} |\n|---|---|\n| b | {text} |"),
                4 => format!("```\n{text}\n{text}\n```"),
                5 => format!("before [{text}](#x) after"),
                _ => text,
            });
            source.push_str("\n\n");
        }
        source + "[^1]: \u{5d0}\u{5d1} note 12.\n"
    }
}

const HEBREW: &[&str] = &["אב", "א", "שלום", "עולם", "ספר"];
const NUMBERS: &[&str] = &[
    "אב", "שלום", "12", "3.5", "(ב)", "[א]", "א1", "ב-ג", "א[^1]",
];
const POINTS: &[&str] = &["בְּרֵאשִׁית", "אֱלֹהִים", "word", "וֹ", "\u{5b0}"];
const ARABIC: &[&str] = &["سلام", "لا", "كتاب", "و", "١٢", "محمد", "مُحَمَّد"];
const MIXED: &[&str] = &[
    "שלום",
    "word",
    "سلام",
    "12",
    "(ב)",
    "`אב code`",
    "**אב**",
    "*x*",
    "~~אב~~",
    "[א b](#x)",
    "internationalization",
];
const MARKS: &[&str] = &[
    "\u{202e}abc\u{202c}",
    "\u{200f}",
    "\u{2067}x 1\u{2069}",
    "\u{200e}",
    "👨‍👩‍👧",
    "word",
    "שלום",
    "Z\u{351}\u{36b}",
];

#[test]
fn every_character_looks_up_to_itself_whatever_the_direction() {
    let mut numbers = Numbers(88172645463325252);
    for words in [HEBREW, NUMBERS, POINTS, ARABIC, MIXED, MARKS] {
        let mut looked_up = 0;
        for _ in 0..20 {
            let source = numbers.document(words);
            for typography in &presets() {
                let laid_out = LaidOut::new(&source, typography);
                for (page, text) in laid_out.texts.iter().enumerate() {
                    for (offset, run) in laid_out.map.runs_on(page) {
                        assert!(offset + run.chars <= text.char_count(), "{source:?}");
                        for i in 0..run.chars {
                            let at = Location {
                                char: run.start.char + i,
                                ..run.start
                            };
                            let here = Some((page, offset + i));
                            assert_eq!(laid_out.map.page_char(at), here, "{source:?}");
                            looked_up += 1;
                        }
                    }
                }
            }
        }
        assert!(looked_up > 5000, "only {looked_up} of {words:?}");
    }
}

#[test]
fn highlights_in_right_to_left_text_have_the_same_quote_in_every_layout() {
    let mut numbers = Numbers(362436069);
    for words in [HEBREW, NUMBERS, POINTS, ARABIC, MIXED] {
        for _ in 0..5 {
            let source = numbers.document(words);
            let [first, others @ ..] = presets().map(|t| LaidOut::new(&source, &t));
            let runs: Vec<_> = (0..first.texts.len())
                .flat_map(|page| first.map.runs_on(page))
                .collect();
            for (_, run) in runs.iter().filter(|(_, run)| run.chars > 0) {
                let quote = first.quote(run.start, run.chars);
                assert!(quote.is_some(), "no quote in {source:?}");
                for other in &others {
                    assert_eq!(other.quote(run.start, run.chars), quote, "{source:?}");
                }
            }
        }
    }
}

#[test]
fn a_highlight_in_hebrew_is_there_while_its_words_are() {
    let source = "Some words, שלום עולם 12 (ספר) אב, and more of them.";
    let start = source.chars().position(|c| c == 'ש').unwrap();
    let at = |char| Location { part: 0, char };
    let highlight = Annotation::range(at(start), at(start + 9), HighlightColour::Yellow);
    let check = |highlight: &Annotation, laid_out: &LaidOut| {
        let text = |page: usize| laid_out.texts.get(page);
        let pages = laid_out.texts.len();
        check_in_flow(highlight, &laid_out.map, pages, text, |_| false).unwrap()
    };
    let [first, others @ ..] = presets().map(|t| LaidOut::new(source, &t));
    let text = |page: usize| first.texts.get(page);
    let quote = quote_in_flow(&highlight, &first.map, first.texts.len(), text).unwrap();
    assert_eq!(quote.as_ref().unwrap().exact, "שלום עולם");
    let highlight = Annotation { quote, ..highlight };
    for other in &others {
        let stands = FlowCheck::Stands(highlight.quote.clone());
        assert_eq!(check(&highlight, other), stands);
    }
    for changed in [
        source.replace("שלום", "ספר"),
        "Some.".into(),
        "אב 12 ג".into(),
    ] {
        for typography in &presets() {
            let laid_out = LaidOut::new(&changed, typography);
            assert_eq!(check(&highlight, &laid_out), FlowCheck::Gone, "{changed}");
        }
    }
}

#[test]
fn hebrew_words_are_found_and_copied() {
    let words = "בראשית ברא אלהים את השמים ואת הארץ";
    let source = format!("In 1948 {words} (or so) was written, {words} 12 times.");
    for typography in &presets() {
        let laid_out = LaidOut::new(&source, typography);
        assert_eq!(laid_out.copied(), source);
        // A word, and all of them, which are on more than one line of the
        // narrow page.
        let one = laid_out.texts.len() == 1;
        for query in ["אלהים", words] {
            let query = Query::new(query).unwrap();
            let hits = |text: &PageText| text.find(&query).len();
            let found: usize = laid_out.texts.iter().map(hits).sum();
            assert!(found == 2 || !one && found > 0, "{found} of {query:?}");
        }
    }
}

/// A letter's vowel points are drawn before it and have no width: no space
/// comes between them. Some of the fonts have Hebrew and others don't.
#[test]
fn pointed_hebrew_has_no_spaces_in_its_words() {
    use noido_core::{HEADING_FONTS, TEXT_FONTS};
    use unicode_normalization::UnicodeNormalization;

    let words = "בְּרֵאשִׁית בָּרָא אֱלֹהִים אֵת הַשָּׁמַיִם וְאֵת הָאָרֶץ";
    // As a page has it, with composed characters taken apart where Unicode
    // wants that.
    let read = |text: &str| text.nfc().collect::<String>();
    let source = format!("# {words}\n\nIn {words} (or so) *{words}* 12.\n\n- {words}\n");
    let plain = read(&format!(
        "{words} In {words} (or so) {words} 12. \u{2022} {words}"
    ));
    let fonts =
        (TEXT_FONTS.iter()).flat_map(|text| HEADING_FONTS.map(|headings| (*text, headings)));
    let mut first: Option<Vec<Option<String>>> = None;
    for (text, headings) in fonts {
        for (typography, size) in [
            (Typography::pocketbook(), 9.0),
            (Typography::pocketbook(), 11.0),
            (Typography::a4(), 12.0),
            (narrow(), 14.0),
        ] {
            let typography = Typography {
                text: text.to_owned(),
                headings: headings.to_owned(),
                size,
                ..typography
            };
            let of = format!("{text}, {headings}, {size}");
            let laid_out = LaidOut::new(&source, &typography);
            let copied = laid_out.copied().replace('\n', " ");
            assert_eq!(copied, plain, "{of}");
            for word in words.split(' ') {
                let query = Query::new(word).unwrap();
                let hits = |text: &PageText| text.find(&query).len();
                let found: usize = laid_out.texts.iter().map(hits).sum();
                assert!(found >= 4, "{found} of {word} in {of}");
            }
            // Some characters from every one on.
            let quotes: Vec<_> = (0..source.chars().count() - 9)
                .map(|char| laid_out.quote(Location { part: 0, char }, 9))
                .collect();
            let same = first.get_or_insert_with(|| quotes.clone());
            assert_eq!(&quotes, same, "{of}");
        }
    }
}

/// A mark that the letter's font doesn't have is a box of its own, as wide as
/// some letters or wider, before the letter or after it.
#[test]
fn marks_without_a_glyph_put_no_space_in_a_word() {
    for word in [
        "ab\u{652}c.\u{653}d",
        "אב\u{652}ג\u{652}ד",
        "a\u{5b0}b\u{5bc}",
    ] {
        for text in noido_core::TEXT_FONTS {
            let typography = Typography {
                text: text.to_owned(),
                ..Typography::pocketbook()
            };
            let source = format!("{word} {word}, `{word}`");
            let copied = LaidOut::new(&source, &typography).copied();
            assert_eq!(copied, source.replace('`', ""), "{text}");
        }
    }
}

#[test]
fn only_text_that_was_in_another_order_has_a_new_layout_key() {
    let key = |source: &str| LaidOut::new(source, &Typography::pocketbook()).key;
    let plain = key("Text, naïve 12.\n");
    assert!(!plain.contains("source-order"));
    let mixed = "Some שלום עולם here.";
    for source in [
        format!("{mixed}\n"),
        format!("Text.\n\n| a | b |\n|---|---|\n| c | {mixed} |\n"),
    ] {
        assert_eq!(key(&source), format!("{plain} source-order"), "{source}");
    }
    // One word, and Hebrew all in one font, were in order.
    for source in ["Some שלום here.\n", "Some בְּרָא here.\n", "漢字 नमस्ते\n"]
    {
        assert_eq!(key(source), plain, "{source}");
    }
}
