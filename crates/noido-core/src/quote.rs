//! Quotes in text that reflows. A highlight there is kept where it is in the
//! source, and its quote is to say the same whatever pages the text is laid
//! out on. So it is taken from the characters that have a source only, in
//! source order: not from what the layout adds, such as a hyphen at a line's
//! end, a list's markers or a table's header repeated on the next page. The
//! page's number isn't in the page's text to begin with. The spaces that
//! stand for a line's end count only where the text itself has a break: the
//! spaces a line is broken at are in the text, and at a dash or inside a word
//! there is none.

use noido_text::{PageText, QUOTE_CONTEXT};

use crate::{Annotation, Location, LocationMap, Quote};

/// The quote of the text at `annotation`'s place, where `map` lays that out
/// on the pages that `text` gives; `None` when its place isn't in the text,
/// or the text on those pages isn't in the source's order.
/// `Err` is a page that is needed, whose text `text` doesn't have.
pub fn quote_in_flow<'a>(
    annotation: &Annotation,
    map: &LocationMap,
    page_count: usize,
    text: impl Fn(usize) -> Option<&'a PageText>,
) -> Result<Option<Quote>, usize> {
    let Some((start, end)) = annotation.carets(map) else {
        return Ok(None);
    };
    let has_text = |page: &usize| map.runs_on(*page).any(|(_, run)| run.chars > 0);
    let (mut first, mut last) = (start.page, end.page);
    loop {
        let pages = (first..=last).filter(has_text);
        let pages: Vec<(usize, &PageText)> = pages
            .map(|page| text(page).map(|text| (page, text)).ok_or(page))
            .collect::<Result<_, _>>()?;
        let mut flow = Flow::default();
        for (page, text) in pages {
            flow.add_page(text, map.runs_on(page));
        }
        let Some(quote) = flow.quote(annotation) else {
            return Ok(None);
        };
        // More of the text for a side that is short of neighbours.
        let short = |side: &str| side.chars().count() < QUOTE_CONTEXT;
        let before = (0..first).rev().find(has_text);
        let after = (last + 1..page_count).find(has_text);
        match (before, after) {
            (Some(page), _) if short(&quote.prefix) => first = page,
            (_, Some(page)) if short(&quote.suffix) => last = page,
            _ => return Ok(Some(quote)),
        }
    }
}

/// The text of consecutive pages without what their layout added.
#[derive(Default)]
struct Flow {
    /// Each character with its place; a space for a break in the text that
    /// has no character of its own has none.
    chars: Vec<(char, Option<Location>)>,
    /// A hyphen of the layout's came last: what follows goes on the word.
    joined: bool,
    /// Where the runs so far end in the source.
    end: Option<Location>,
    /// A run came before one that it goes after in the source, as on a line
    /// with words from right to left. What a place covers can't be told then.
    disordered: bool,
}

impl Flow {
    fn add_page(
        &mut self,
        text: &PageText,
        runs: impl Iterator<Item = (usize, noido_engine::Run)>,
    ) {
        let mut sources = vec![None; text.char_count()];
        for (offset, run) in runs {
            self.disordered |= self.end.is_some_and(|end| run.start < end);
            self.end = Some(Location {
                char: run.start.char + run.chars,
                ..run.start
            });
            for i in 0..run.chars {
                if let Some(source) = sources.get_mut(offset + i) {
                    *source = Some(Location {
                        char: run.start.char + i,
                        ..run.start
                    });
                }
            }
        }
        self.add('\n', None);
        for (c, source) in text.text().chars().zip(sources) {
            self.add(c, source);
        }
    }

    fn add(&mut self, c: char, source: Option<Location>) {
        if c == '\u{ad}' {
            // Also one of the text's own, which shows only at a line's end.
            self.joined = true;
            return;
        }
        let last = self.chars.last().copied();
        if source.is_some() {
            if c.is_whitespace() && last.is_some_and(|(c, at)| c.is_whitespace() && at.is_none()) {
                self.chars.pop();
            }
            self.chars.push((c, source));
            self.joined = false;
        } else if c.is_whitespace()
            && !self.joined
            // A line may end after a dash, with no space there.
            && last.is_some_and(|(c, _)| {
                !c.is_whitespace() && !matches!(c, '-' | '\u{2013}' | '\u{2014}')
            })
        {
            self.chars.push((' ', None));
        }
    }

    /// The quote at `annotation`'s place, its neighbours as far as there are
    /// any here; `None` for a highlight with no characters here, and for text
    /// that isn't in the source's order.
    fn quote(&self, annotation: &Annotation) -> Option<Quote> {
        if self.disordered {
            return None;
        }
        let (start, end) = annotation.span();
        // A break without a place, next to one end, is a neighbour.
        let mut from = (self.chars.iter())
            .position(|(_, at)| at.is_some_and(|at| at >= start))
            .unwrap_or(self.chars.len());
        let mut to = (self.chars.iter())
            .rposition(|(_, at)| at.is_some_and(|at| at < end))
            .map_or(0, |last| last + 1);
        if annotation.is_highlight() {
            if from >= to {
                return None;
            }
        } else {
            // A spot is right after a character or, failing that, before one.
            let next = |at: Location| Location {
                char: at.char + 1,
                ..at
            };
            let after = to.checked_sub(1).and_then(|last| self.chars[last].1);
            if after.is_some_and(|at| next(at) == start) {
                from = to;
            } else {
                to = from;
            }
        }
        let text = |range: &[(char, Option<Location>)]| collapse(range.iter().map(|(c, _)| *c));
        let exact = text(&self.chars[from..to]).trim().to_owned();
        let before = text(&self.chars[..from]);
        // The text's edges have no neighbours, and spaces there are none.
        let before: Vec<char> = before.trim_start().chars().collect();
        let after = text(&self.chars[to..]);
        Some(Quote {
            exact,
            prefix: before[before.len().saturating_sub(QUOTE_CONTEXT)..]
                .iter()
                .collect(),
            suffix: after.trim_end().chars().take(QUOTE_CONTEXT).collect(),
        })
    }
}

/// `chars` with each run of whitespace as one space.
fn collapse(chars: impl Iterator<Item = char>) -> String {
    let mut out = String::new();
    for c in chars {
        if !c.is_whitespace() {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use noido_engine::Run;
    use noido_text::testing::page;

    use super::*;
    use crate::{HighlightColour, Note};

    fn at(char: usize) -> Location {
        Location { part: 0, char }
    }

    fn on(start: usize, end: usize) -> Annotation {
        Annotation::range(at(start), at(end), HighlightColour::Yellow)
    }

    /// Some text and the source it starts at; without, it is the layout's.
    type Piece<'a> = (&'a str, Option<usize>);
    /// A page's lines, each made of pieces.
    type Lines<'a> = &'a [&'a [Piece<'a>]];

    fn laid_out(pages: &[Lines]) -> (Vec<PageText>, LocationMap) {
        let mut texts = vec![];
        let mut map = vec![];
        for lines in pages {
            let mut runs = vec![];
            let mut offset = 0;
            let mut drawn = vec![];
            for pieces in *lines {
                let mut line = String::new();
                for (text, start) in *pieces {
                    let chars = text.chars().count();
                    if let Some(start) = *start {
                        let run = Run {
                            start: at(start),
                            chars,
                            top: 0.0,
                            bottom: 10.0,
                        };
                        runs.push((offset, run));
                    }
                    offset += chars;
                    line.push_str(text);
                }
                // The newline.
                offset += 1;
                drawn.push(line);
            }
            let drawn: Vec<&str> = drawn.iter().map(String::as_str).collect();
            texts.push(PageText::with_marked_hyphens(page(&drawn)));
            map.push(runs);
        }
        (texts, LocationMap::from_placed(map))
    }

    fn quote_of(annotation: &Annotation, pages: &[Lines]) -> Option<(String, String, String)> {
        let (texts, map) = laid_out(pages);
        quote_in_flow(annotation, &map, texts.len(), |page| texts.get(page))
            .expect("every page is there")
            .map(|q| (q.prefix, q.exact, q.suffix))
    }

    fn quote(prefix: &str, exact: &str, suffix: &str) -> Option<(String, String, String)> {
        Some((prefix.into(), exact.into(), suffix.into()))
    }

    #[test]
    fn a_quote_is_the_same_however_the_lines_and_pages_break() {
        // "one pre-1990—now political" and a paragraph "two three", which
        // the source has two newlines before.
        let whole: &[Lines] = &[&[
            &[("one pre-1990—now political", Some(0))],
            &[("two three", Some(28))],
        ]];
        let broken: &[Lines] = &[
            &[
                &[("one ", Some(0))],
                &[("pre-", Some(4))],
                &[("1990—", Some(8))],
            ],
            &[&[("now poli", Some(13)), ("\u{ad}", None)]],
            &[&[("tical", Some(21))], &[("two ", Some(28))]],
            &[&[("three", Some(32))]],
        ];
        for pages in [whole, broken] {
            assert_eq!(
                quote_of(&on(13, 26), pages),
                quote("one pre-1990—", "now political", " two three")
            );
            assert_eq!(
                quote_of(&on(8, 23), pages),
                quote("one pre-", "1990—now politi", "cal two three")
            );
            assert_eq!(
                quote_of(&on(17, 31), pages),
                quote("one pre-1990—now ", "political two", " three")
            );
        }
    }

    #[test]
    fn what_the_layout_adds_is_no_neighbour() {
        // A list's marker, and a table's header repeated on the next page.
        let pages: &[Lines] = &[
            &[&[("• ", None), ("item", Some(2))], &[("Head", Some(8))]],
            &[&[("Head", None)], &[("cell", Some(14))]],
        ];
        assert_eq!(quote_of(&on(8, 12), pages), quote("item ", "Head", " cell"));
        assert_eq!(
            quote_of(&on(14, 18), pages),
            quote("item Head ", "cell", "")
        );
    }

    #[test]
    fn neighbours_are_read_from_as_many_pages_as_it_takes() {
        let text = "0123456789";
        let pieces: Vec<Piece> = (0..10).map(|n| (text, Some(n * 10))).collect();
        let lines: Vec<&[Piece]> = pieces.iter().map(std::slice::from_ref).collect();
        // A page without text among them, as of a picture.
        let mut pages: Vec<Lines> = lines.iter().map(std::slice::from_ref).collect();
        pages.insert(5, &[]);
        let (prefix, exact, suffix) = quote_of(&on(50, 60), &pages).unwrap();
        assert_eq!(exact, text);
        assert_eq!(prefix, "0123456789 ".repeat(3)[1..]);
        assert_eq!(suffix, " 0123456789".repeat(3)[..32]);
    }

    #[test]
    fn a_page_that_is_missing_is_asked_for() {
        let pages: &[Lines] = &[
            &[&[("one two three four five six seven", Some(0))]],
            &[&[("eight", Some(34))]],
        ];
        let (texts, map) = laid_out(pages);
        let ask = |annotation: &Annotation, known: &[usize]| {
            quote_in_flow(annotation, &map, 2, |page| {
                known.contains(&page).then(|| &texts[page])
            })
        };
        assert_eq!(ask(&on(34, 39), &[]), Err(1));
        assert_eq!(ask(&on(34, 39), &[1]), Err(0));
        assert!(ask(&on(34, 39), &[0, 1]).unwrap().is_some());
    }

    #[test]
    fn a_place_outside_the_text_has_no_quote() {
        let pages: &[Lines] = &[&[&[("one", Some(0))], &[("two", Some(8))]]];
        assert_eq!(quote_of(&on(20, 25), pages), None);
        // Between the lines, where only markup is.
        assert_eq!(quote_of(&on(4, 6), pages), None);
    }

    /// "אב 12" is drawn, and so read, from the 12 on. No map is made of it: a
    /// debug build stops at runs in another order than the source's.
    #[test]
    fn text_that_is_not_in_the_sources_order_has_no_quote() {
        let run = |start, chars| Run {
            start: at(start),
            chars,
            top: 0.0,
            bottom: 10.0,
        };
        let drawn = |lines: &[&str]| PageText::with_marked_hyphens(page(lines));
        let mixed = [(0, run(23, 2)), (2, run(22, 1)), (3, run(20, 2))];
        let mut flow = Flow::default();
        flow.add_page(
            &drawn(&["the text before it"]),
            [(0, run(0, 18))].into_iter(),
        );
        assert!(flow.quote(&on(4, 8)).is_some());
        flow.add_page(&drawn(&["12 \u{5d0}\u{5d1}"]), mixed.into_iter());
        assert_eq!(flow.quote(&on(20, 25)), None);
        assert_eq!(flow.quote(&on(4, 8)), None, "its neighbours are wrong");
        // Nor where only the pages are.
        let mut flow = Flow::default();
        for start in [10, 0] {
            flow.add_page(&drawn(&["three"]), [(0, run(start, 5))].into_iter());
        }
        assert_eq!(flow.quote(&on(0, 5)), None);
    }

    #[test]
    fn a_spots_neighbours_meet_at_it() {
        let pages: &[Lines] = &[&[&[("one two", Some(0))], &[("three", Some(9))]]];
        let spot = |char| Annotation::spot(at(char), Note::new("n"));
        assert_eq!(quote_of(&spot(3), pages), quote("one", "", " two three"));
        assert_eq!(quote_of(&spot(4), pages), quote("one ", "", "two three"));
        // At a paragraph's end, and at the next one's start.
        assert_eq!(quote_of(&spot(7), pages), quote("one two", "", " three"));
        assert_eq!(quote_of(&spot(9), pages), quote("one two ", "", "three"));
        assert_eq!(quote_of(&spot(0), pages), quote("", "", "one two three"));
        assert_eq!(quote_of(&spot(14), pages), quote("one two three", "", ""));
    }
}
