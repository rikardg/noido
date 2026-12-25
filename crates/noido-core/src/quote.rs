//! Quotes in text that reflows. A highlight there is kept where it is in the
//! source, and its quote is to say the same whatever pages the text is laid
//! out on. So it is taken from the characters that have a source only, in
//! source order: not from what the layout adds, such as a hyphen at a line's
//! end, a list's markers or a table's header repeated on the next page. The
//! page's number isn't in the page's text to begin with. The spaces that
//! stand for a line's end count only where the text itself has a break: the
//! spaces a line is broken at are in the text, and at a dash or inside a word
//! there is none.

use noido_engine::Run;
use noido_text::{PageText, QUOTE_CONTEXT, folded_prefix, folded_suffix, same_text};

use crate::anchor::{LONG_QUOTE, NEAR_NEIGHBOURS, letters};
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
    let read = read_in_flow(annotation, map, page_count, text, |_| false)?;
    Ok(match read {
        Read::Text { quote, .. } => Some(quote),
        Read::Nothing | Read::Unknown => None,
    })
}

/// What the text at a highlight's place says of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlowCheck {
    /// Its text is there: with the quote it has now, unless some of its
    /// neighbours couldn't be read.
    Stands(Option<Quote>),
    /// Other text is, or none.
    Gone,
    /// It can't be told: it has no quote, its page can't be read, or the
    /// text isn't in the source's order.
    Unknown,
}

/// Whether `annotation` still has the text of its quote where it is, in text
/// that reflows; the pages are as for [`quote_in_flow`], and those that are
/// `unread` have a text that can't be read. It isn't looked for elsewhere.
pub fn check_in_flow<'a>(
    annotation: &Annotation,
    map: &LocationMap,
    page_count: usize,
    text: impl Fn(usize) -> Option<&'a PageText>,
    unread: impl Fn(usize) -> bool,
) -> Result<FlowCheck, usize> {
    let Some(old) = &annotation.quote else {
        return Ok(FlowCheck::Unknown);
    };
    let read = read_in_flow(annotation, map, page_count, text, unread)?;
    Ok(match read {
        Read::Text { quote, cut } => {
            let whole = cut == (false, false);
            match agrees(annotation.is_highlight(), old, &quote, cut) {
                Some(true) => FlowCheck::Stands(whole.then_some(quote)),
                Some(false) => FlowCheck::Gone,
                None => FlowCheck::Unknown,
            }
        }
        // The map finds a place only among runs that are in order.
        Read::Nothing if in_order((0..page_count).flat_map(|page| map.runs_on(page))) => {
            FlowCheck::Gone
        }
        Read::Nothing | Read::Unknown => FlowCheck::Unknown,
    })
}

/// Whether the text of the quote `now`, read at a highlight's or a spot's
/// place, is that of the quote it has, `old`; `None` if that hangs on the
/// neighbours before it, after it or both that are `cut` off by a page that
/// can't be read. The same with the two quotes swapped, so a quote that is
/// replaced by one that agrees goes on agreeing with the old text.
fn agrees(highlight: bool, old: &Quote, now: &Quote, cut: (bool, bool)) -> Option<bool> {
    if !same_text(&old.exact, &now.exact) {
        return Some(false);
    }
    let whole = cut == (false, false);
    if highlight {
        let alone = |quote: &Quote| quote.prefix.is_empty() && quote.suffix.is_empty();
        if letters(&folded_prefix(&old.exact)) >= LONG_QUOTE || whole && (alone(old) || alone(now))
        {
            return Some(true);
        }
    }
    let backwards = |prefix: &str| {
        let mut prefix = folded_prefix(prefix);
        prefix.reverse();
        prefix
    };
    if side_agrees(&backwards(&old.prefix), &backwards(&now.prefix), cut.0)
        || side_agrees(
            &folded_suffix(&old.suffix),
            &folded_suffix(&now.suffix),
            cut.1,
        )
    {
        return Some(true);
    }
    whole.then_some(false)
}

/// Whether the neighbours on one side, from the quote outwards, agree: the
/// nearest letters, or all there are, unless those are `cut` off.
fn side_agrees(old: &[char], now: &[char], cut: bool) -> bool {
    let same = (old.iter().zip(now)).take_while(|(a, b)| a == b).count();
    letters(&old[..same]) >= NEAR_NEIGHBOURS || !cut && !old.is_empty() && old == now
}

/// What is at a place in text that reflows.
enum Read {
    /// Its quote, and whether an unread page cuts off the neighbours before
    /// it, and after it.
    Text { quote: Quote, cut: (bool, bool) },
    /// The place isn't in the text.
    Nothing,
    /// Its own page is unread, or the text isn't in the source's order.
    Unknown,
}

fn read_in_flow<'a>(
    annotation: &Annotation,
    map: &LocationMap,
    page_count: usize,
    text: impl Fn(usize) -> Option<&'a PageText>,
    unread: impl Fn(usize) -> bool,
) -> Result<Read, usize> {
    let Some((start, end)) = annotation.carets(map) else {
        return Ok(Read::Nothing);
    };
    let has_text = |page: &usize| map.runs_on(*page).any(|(_, run)| run.chars > 0);
    let (mut first, mut last) = (start.page, end.page);
    if (first..=last).filter(has_text).any(&unread) {
        return Ok(Read::Unknown);
    }
    let mut cut = (false, false);
    loop {
        let pages = (first..=last).filter(has_text);
        let pages: Vec<(usize, &PageText)> = pages
            .map(|page| text(page).map(|text| (page, text)).ok_or(page))
            .collect::<Result<_, _>>()?;
        let mut flow = Flow::default();
        for (page, text) in pages {
            flow.add_page(text, map.runs_on(page));
        }
        if flow.disordered {
            return Ok(Read::Unknown);
        }
        let Some(quote) = flow.quote(annotation) else {
            return Ok(Read::Nothing);
        };
        // More of the text for a side that is short of neighbours.
        let short = |side: &str| side.chars().count() < QUOTE_CONTEXT;
        let before = (0..first).rev().find(has_text);
        let after = (last + 1..page_count).find(has_text);
        match (before, after) {
            (Some(page), _) if !cut.0 && short(&quote.prefix) => {
                cut.0 = unread(page);
                if !cut.0 {
                    first = page;
                }
            }
            (_, Some(page)) if !cut.1 && short(&quote.suffix) => {
                cut.1 = unread(page);
                if !cut.1 {
                    last = page;
                }
            }
            _ => return Ok(Read::Text { quote, cut }),
        }
    }
}

/// Whether each of `runs` comes after the one before it in the source too.
fn in_order(runs: impl Iterator<Item = (usize, Run)>) -> bool {
    let mut end = None;
    runs.into_iter().all(|(_, run)| {
        let ordered = end.is_none_or(|end| end <= run.start);
        end = Some(run.end());
        ordered
    })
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
    fn add_page(&mut self, text: &PageText, runs: impl Iterator<Item = (usize, Run)>) {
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

    /// What `annotation`, quoted from the source `old`, is told in `new`,
    /// where the pages `broken` can't be read. Both are laid out in pages of
    /// twenty characters.
    fn told(annotation: &Annotation, old: &str, new: &str, broken: &[usize]) -> FlowCheck {
        let lay = |source: &str| {
            let chars: Vec<char> = source.chars().collect();
            let texts: Vec<String> = chars.chunks(20).map(|c| c.iter().collect()).collect();
            let pieces: Vec<Piece> = (texts.iter().enumerate())
                .map(|(n, text)| (text.as_str(), Some(n * 20)))
                .collect();
            let lines: Vec<&[Piece]> = pieces.iter().map(std::slice::from_ref).collect();
            let pages: Vec<Lines> = lines.iter().map(std::slice::from_ref).collect();
            laid_out(&pages)
        };
        let (texts, map) = lay(old);
        let quote = quote_in_flow(annotation, &map, texts.len(), |page| texts.get(page));
        let quoted = Annotation {
            quote: Some(quote.unwrap().expect("a quote of the old text")),
            ..annotation.clone()
        };
        let (texts, map) = lay(new);
        let unread = |page: usize| broken.contains(&page);
        let text = |page: usize| (!unread(page)).then(|| &texts[page]);
        check_in_flow(&quoted, &map, texts.len(), text, unread).expect("no page is missing")
    }

    /// The place of `words` in `source`, both in ASCII.
    fn on_words(source: &str, words: &str) -> Annotation {
        let start = source.find(words).unwrap();
        on(start, start + words.len())
    }

    /// Whether a highlight on `words` is still there, both when the text goes
    /// from `old` to `new` and when it goes back.
    fn stays(words: &str, old: &str, new: &str) -> bool {
        let there = |old, new| match told(&on_words(old, words), old, new, &[]) {
            FlowCheck::Stands(quote) => {
                assert!(quote.is_some(), "no new quote");
                true
            }
            FlowCheck::Gone => false,
            FlowCheck::Unknown => panic!("not told"),
        };
        let stays = there(old, new);
        if stays {
            assert!(there(new, old), "not when it is put back");
        }
        stays
    }

    #[test]
    fn a_highlight_is_there_while_its_words_are() {
        let old = "One day the quick fox came over the hill to us.";
        assert!(stays("the quick fox", old, old));
        for new in [
            "One fine day the quick fox came over the hill to us.",
            "One day the quack fox came over the hill to us.",
            "One day.",
            "",
        ] {
            assert!(!stays("the quick fox", old, new), "{new}");
        }
    }

    #[test]
    fn a_short_highlight_needs_eight_letters_beside_it() {
        // Other words on the other side, always.
        let old = "aaaa bbbb cccc dddd the eeee ffff gggg hhhh";
        assert!(stays(
            "the",
            old,
            "aaaa bbbb cccc dddd the xxxx xxxx gggg hhhh"
        ));
        assert!(stays(
            "the",
            old,
            "aaaa xxxx cccc dddd the xxxx xxxx gggg hhhh"
        ));
        assert!(!stays(
            "the",
            old,
            "aaaa xxxx xccc dddd the xxxx xxxx gggg hhhh"
        ));
        assert!(stays(
            "the",
            old,
            "aaaa xxxx xxxx xxxx the eeee ffff xxxx hhhh"
        ));
        assert!(!stays(
            "the",
            old,
            "aaaa xxxx xxxx xxxx the eeee fffx xxxx hhhh"
        ));
    }

    #[test]
    fn a_short_side_must_agree_and_end_where_it_did() {
        let old = "aaaa bbbb cccc the end.";
        assert!(stays("the", old, "aaaa bbbb xxxx the end."));
        assert!(!stays("the", old, "aaaa bbbb xxxx the end. And so on."));
        // At the very start every text is at its start.
        assert!(!stays("the", "the cat sat on it", "the dog ran to it"));
    }

    #[test]
    fn a_long_highlight_stays_by_its_words_alone() {
        // Twenty letters, and nineteen.
        let old = "aaaa one two three fourth six bbbb";
        let new = "xxxx one two three fourth six xxxx";
        assert!(stays("one two three fourth six", old, new));
        assert!(!stays("one two three fourth si", old, new));
    }

    #[test]
    fn a_highlight_on_all_there_is_needs_no_neighbours() {
        assert!(stays("the", "the", "the cat sat"));
        assert!(!stays("the", "the", "a cat sat"));
    }

    #[test]
    fn a_spot_goes_by_its_neighbours() {
        let old = "aaaa bbbb cccc dddd eeee ffff";
        let spot = Annotation::spot(at(14), Note::new("n"));
        let there = |new| matches!(told(&spot, old, new, &[]), FlowCheck::Stands(Some(_)));
        assert!(there(old));
        assert!(there("aaaa bbbb cccc xxxx eeee ffff"));
        assert!(there("aaaa bbbb cccx dddd eeee ffff"));
        assert!(!there("aaaa bbbx cccc dddx eeee ffff"));
        assert_eq!(told(&spot, old, "aaaa", &[]), FlowCheck::Gone);
    }

    /// Two pages before the highlight's own and two after it.
    #[test]
    fn a_page_that_cannot_be_read_hides_nothing() {
        let old = "aaaa aaaa aaaa aaaa bbbb the cccc cccc c dddd dddd dddd dddd";
        let the = on_words(old, "the");
        assert_eq!(told(&the, old, old, &[1]), FlowCheck::Unknown);
        // No neighbours but the four letters before it and nine after it.
        assert_eq!(told(&the, old, old, &[0]), FlowCheck::Stands(None));
        assert_eq!(told(&the, old, old, &[0, 2]), FlowCheck::Stands(None));
        let near = old.replace("cccc cccc", "xxxx cccc");
        assert_eq!(told(&the, old, &near, &[0]), FlowCheck::Unknown);
        assert!(matches!(told(&the, old, &near, &[2]), FlowCheck::Stands(_)));
        // Its own words were read.
        let other = old.replace("the", "one");
        assert_eq!(told(&the, old, &other, &[0, 2]), FlowCheck::Gone);
    }

    #[test]
    fn a_check_asks_for_the_pages_it_needs() {
        let (texts, map) = laid_out(&[&[&[("one two", Some(0))]], &[&[("three", Some(9))]]]);
        let quoted = Annotation {
            quote: Some(Quote {
                exact: "three".into(),
                prefix: "one two ".into(),
                suffix: String::new(),
            }),
            ..on(9, 14)
        };
        let ask = |known: &[usize]| {
            let text = |page: usize| known.contains(&page).then(|| &texts[page]);
            check_in_flow(&quoted, &map, 2, text, |_| false)
        };
        assert_eq!(ask(&[]), Err(1));
        assert_eq!(ask(&[1]), Err(0));
        let same = FlowCheck::Stands(quoted.quote.clone());
        assert_eq!(ask(&[0, 1]), Ok(same));
        let bare = Annotation {
            quote: None,
            ..quoted.clone()
        };
        let told = check_in_flow(&bare, &map, 2, |page| texts.get(page), |_| false);
        assert_eq!(told, Ok(FlowCheck::Unknown));
    }

    /// No map can be made of runs in another order here, see above.
    #[test]
    fn runs_are_in_order_or_not() {
        let run = |start, chars| {
            let run = Run {
                start: at(start),
                chars,
                top: 0.0,
                bottom: 10.0,
            };
            (0, run)
        };
        assert!(in_order([run(0, 5), run(5, 2), run(9, 1)].into_iter()));
        assert!(!in_order([run(0, 5), run(7, 2), run(5, 2)].into_iter()));
    }
}
