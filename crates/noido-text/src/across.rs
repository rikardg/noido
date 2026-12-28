//! Finding text across a few consecutive pages, and taking a quote with its
//! neighbours. Built over a small window of pages, never a whole book.

use std::ops::Range;

use unicode_normalization::char::is_combining_mark;

use crate::search::{Folds, fold, folded_char, is_hyphen};
use crate::{PageText, Query, copy_text};

/// Characters of a quote's prefix and suffix.
pub const QUOTE_CONTEXT: usize = 32;

/// Where a character is kept, as (part, char): its page and its number there
/// on fixed pages, its place in the source in text that reflows.
pub type Place = (usize, usize);

/// A range of text: `end` is one past the last character, in the part of that
/// character.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: Place,
    pub end: Place,
}

/// How a quote's neighbours on one side agree with a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Agreed {
    /// The folded characters that agree, counting from the match.
    pub chars: usize,
    /// The text has nothing beyond those.
    pub at_edge: bool,
}

/// Some text to find a quote in, with its folded forms.
pub struct Passage {
    chars: Vec<char>,
    /// Of each character, in order. A break in the text that has no character
    /// of its own has the place of the character before it.
    places: Vec<Place>,
    folds: Folds,
}

impl Passage {
    /// The text of `chars`, each with its place: in order, and `None` for a
    /// break that has no character of its own. No hyphen in it is a layout's.
    pub fn new(chars: impl IntoIterator<Item = (char, Option<Place>)>) -> Passage {
        let mut places = Vec::new();
        let chars: Vec<char> = (chars.into_iter())
            .map(|(c, place)| {
                places.push(place.or(places.last().copied()).unwrap_or_default());
                if c.is_whitespace() { ' ' } else { c }
            })
            .collect();
        Passage {
            folds: fold(&chars, false, |_| false),
            chars,
            places,
        }
    }

    /// The first character that is at `place` or after it.
    fn index_of(&self, place: Place) -> usize {
        self.places.partition_point(|&p| p < place)
    }

    /// Whether character `i` is a break without a place.
    fn is_break(&self, i: usize) -> bool {
        i > 0 && self.places.get(i) == Some(&self.places[i - 1])
    }

    /// The matches of `query` that start `within` these places, in text
    /// order, also those that overlap: "ha ha" is twice in "ha ha ha". A
    /// space in it matches whitespace only, unlike in [`PageText::find`]:
    /// this finds a quote again, and other punctuation makes it another text.
    pub fn find_within(&self, within: Range<Place>, query: &Query) -> Vec<Span> {
        let (chars, source) = if query.accented {
            (&self.folds.accented, &self.folds.accented_source)
        } else {
            (&self.folds.plain, &self.folds.plain_source)
        };
        let first = |place| {
            let index = self.index_of(place);
            source.partition_point(|&s| s < index)
        };
        let needle = &query.folded[..];
        (first(within.start)..first(within.end))
            .filter(|&start| chars[start..].starts_with(needle))
            .map(|start| {
                let end = self.places[source[start + needle.len() - 1]];
                Span {
                    start: self.places[source[start]],
                    end: (end.0, end.1 + 1),
                }
            })
            .collect()
    }

    /// How many folded characters before the match agree with the folded
    /// `prefix`, counting back from the match, and how many after it agree
    /// with `suffix`, counting forward. They are folded by [`folded_prefix`]
    /// and [`folded_suffix`]. Stops at the text's edges. A space where the
    /// match meets its neighbours doesn't count, on either side: a selection
    /// may or may not take in the space next to it, and its copied text is
    /// trimmed. A hyphen that broke a word just before the match, which
    /// the text's fold drops, agrees with a prefix ending on it.
    pub fn agreement(&self, span: Span, prefix: &[char], suffix: &[char]) -> (Agreed, Agreed) {
        let (start, end) = (self.index_of(span.start), self.index_of(span.end));
        let (chars, source) = (&self.folds.plain, &self.folds.plain_source);
        let mut before = source.partition_point(|&s| s < start);
        let mut after = source.partition_point(|&s| s < end).max(before);
        // Spaces inside the span's edges, then the one just outside.
        while before < after && chars[before] == ' ' {
            before += 1;
        }
        while after > before && chars[after - 1] == ' ' {
            after -= 1;
        }
        let mut window_before = &chars[..before];
        let trimmed = window_before.last() == Some(&' ');
        if trimmed {
            window_before = &window_before[..before - 1];
        }
        // A span starting on a broken word's second fragment: the window's
        // fold dropped the hyphen and line break before it, but the quote's
        // prefix, copied from that fragment's start, ends on the hyphen.
        let mut prefix = prefix;
        let mut dropped = 0;
        if let Some(&hyphen) = prefix.last()
            && is_hyphen(hyphen)
            && !trimmed
            && before > 0
            && source[before - 1] + 1 < start
            && self.chars[source[before - 1] + 1] == hyphen
        {
            prefix = &prefix[..prefix.len() - 1];
            dropped = 1;
        }
        let mut window_after = &chars[after..];
        if window_after.first() == Some(&' ') {
            window_after = &window_after[1..];
        }
        let back = prefix
            .iter()
            .rev()
            .zip(window_before.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let forward = suffix
            .iter()
            .zip(window_after)
            .take_while(|(a, b)| a == b)
            .count();
        let is_blank = |rest: &[char]| rest.iter().all(|&c| c == ' ');
        let before = Agreed {
            chars: back + dropped,
            at_edge: is_blank(&window_before[..window_before.len() - back]),
        };
        let after = Agreed {
            chars: forward,
            at_edge: is_blank(&window_after[forward..]),
        };
        (before, after)
    }

    /// `end`, where a match ends, moved past the space after it, if there is
    /// one: to the next character that has a place, if the space has none.
    pub fn past_space(&self, end: Place) -> Place {
        let mut next = self.index_of(end);
        while self.is_break(next - 1) {
            next -= 1;
        }
        if self.is_break(next) {
            self.places.get(next + 1).copied().unwrap_or(end)
        } else if self.chars.get(next) == Some(&' ') {
            let space = self.places[next];
            (space.0, space.1 + 1)
        } else {
            end
        }
    }

    /// `start`, where a match starts, moved before the space before it, if
    /// there is one: to right after the character before it, if the space has
    /// no place.
    pub fn before_space(&self, start: Place) -> Place {
        match self.index_of(start).checked_sub(1) {
            Some(last) if self.is_break(last) => (self.places[last].0, self.places[last].1 + 1),
            Some(last) if self.chars[last].is_whitespace() => self.places[last],
            _ => start,
        }
    }
}

/// Some fixed pages' text as one, joined with `'\n'`. Dropped with the
/// window; the pages don't keep its folded forms.
pub struct Joined<'a> {
    /// Each with its number in the document, in order.
    pages: Vec<(usize, &'a PageText)>,
    /// The separator after a page counts as that page's last-plus-one
    /// character.
    passage: Passage,
}

impl<'a> Joined<'a> {
    /// `pages` have their numbers in the document, in order. Those between
    /// that are left out are taken to have no text.
    pub fn new(pages: Vec<(usize, &'a PageText)>) -> Joined<'a> {
        let mut chars = Vec::new();
        let mut places = Vec::new();
        let mut marked = Vec::new();
        for (i, (number, page)) in pages.iter().enumerate() {
            let last = i + 1 == pages.len();
            let end = (!last).then_some('\n');
            for (at, c) in page.text().chars().chain(end).enumerate() {
                chars.push(c);
                places.push((*number, at));
                marked.push(page.marked_hyphens());
            }
        }
        let folds = fold(&chars, true, |i| marked[i]);
        Joined {
            pages,
            passage: Passage {
                chars,
                places,
                folds,
            },
        }
    }

    pub fn into_passage(self) -> Passage {
        self.passage
    }

    /// Where `page` is among those of the window.
    fn index_of_page(&self, page: usize) -> Option<usize> {
        self.pages.binary_search_by_key(&page, |(n, _)| *n).ok()
    }

    /// The character at a place; `None` for a page separator, and off the
    /// window.
    fn char_at(&self, (page, char): Place) -> Option<char> {
        let (_, text) = self.pages[self.index_of_page(page)?];
        text.text().chars().nth(char)
    }

    /// How many folded characters before `span` agree with `prefix`, and how
    /// many after it with `suffix`: see [`Passage::agreement`].
    pub fn agreement(&self, span: Span, prefix: &[char], suffix: &[char]) -> (usize, usize) {
        let (before, after) = self.passage.agreement(span, prefix, suffix);
        (before.chars, after.chars)
    }

    /// `span` taking in the space just before it (with `before`) and just
    /// after it (with `after`), where its page has one; a line break isn't
    /// taken in for a space.
    pub fn widen(&self, span: Span, before: bool, after: bool) -> Span {
        let mut out = span;
        if before && span.start.1 > 0 && self.char_at((span.start.0, span.start.1 - 1)) == Some(' ')
        {
            out.start.1 -= 1;
        }
        if after && self.char_at(span.end) == Some(' ') {
            out.end.1 += 1;
        }
        out
    }

    /// The copied text of `span`, or `None` when it isn't inside the window.
    pub fn text_at(&self, span: Span) -> Option<String> {
        if span.end < span.start {
            return None;
        }
        let (first, last) = (
            self.index_of_page(span.start.0)?,
            self.index_of_page(span.end.0)?,
        );
        let is_in = |i: usize, char: usize| char <= self.pages[i].1.char_count();
        if !is_in(first, span.start.1) || !is_in(last, span.end.1) {
            return None;
        }
        let pieces: Vec<_> = (self.pages[first..=last].iter())
            .map(|&(page, text)| {
                let from = if page == span.start.0 {
                    span.start.1
                } else {
                    0
                };
                let to = if page == span.end.0 {
                    span.end.1
                } else {
                    text.char_count()
                };
                (text, from..to)
            })
            .collect();
        Some(copy_text(&pieces))
    }

    /// The exact text, and up to 32 characters of the joined text before and
    /// after it, whitespace runs collapsed to one space.
    pub fn quote(&self, span: Span) -> (String, String, String) {
        let (Some(exact), Some(sp), Some(ep)) = (
            self.text_at(span),
            self.index_of_page(span.start.0),
            self.index_of_page(span.end.0),
        ) else {
            return Default::default();
        };
        // The neighbours read as copied text, so folding them matches the
        // window's dehyphenated fold.
        let whole = |(_, page): &(usize, &'a PageText)| (*page, 0..page.char_count());
        let mut before: Vec<_> = self.pages[..sp].iter().map(whole).collect();
        before.push((self.pages[sp].1, 0..span.start.1));
        let last = self.pages[ep].1;
        let mut after = vec![(last, span.end.1..last.char_count())];
        after.extend(self.pages[ep + 1..].iter().map(whole));
        let mut before: Vec<char> = copy_text(&before).chars().collect();
        let mut after: Vec<char> = copy_text(&after).chars().collect();
        // Copying drops the whitespace at the cut; the window has it.
        let left = match span.start {
            (_, 0) => (sp > 0).then_some('\n'),
            (page, i) => self.char_at((page, i - 1)),
        };
        if left.is_some_and(char::is_whitespace) && before.last() != Some(&' ') {
            before.push(' ');
        }
        let right = match self.char_at(span.end) {
            None if ep + 1 < self.pages.len() => Some('\n'),
            c => c,
        };
        if right.is_some_and(char::is_whitespace) && after.first() != Some(&' ') {
            after.insert(0, ' ');
        }
        let prefix = &before[before.len().saturating_sub(QUOTE_CONTEXT)..];
        let suffix = &after[..after.len().min(QUOTE_CONTEXT)];
        (exact, collapse(prefix), collapse(suffix))
    }
}

fn collapse(chars: &[char]) -> String {
    let mut out = String::new();
    for &c in chars {
        if c.is_whitespace() {
            if !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// How many characters `chars` come to at least, both folded and copied, and
/// never more: a run of whitespace is one, and none at their start. A hyphen
/// that may break a word at a line's end isn't counted, nor the break after
/// it; that includes one at the very start, which may come after a letter.
pub fn text_size(chars: impl IntoIterator<Item = char>) -> usize {
    let (mut size, mut in_space, mut after_letter) = (0, true, true);
    // Of a hyphen and the space after it, which count if the line goes on.
    let mut held = 0;
    for c in chars {
        if c == '\n' && held > 0 {
            (held, in_space, after_letter) = (0, true, false);
            continue;
        }
        if c.is_whitespace() {
            let counts = usize::from(!in_space);
            if held > 0 {
                held += counts;
            } else {
                size += counts;
            }
            (in_space, after_letter) = (true, false);
            continue;
        }
        size += std::mem::take(&mut held);
        if after_letter && is_hyphen(c) {
            held = 1;
        } else {
            // One that folds to an accent alone goes too.
            size += usize::from(c.is_ascii() || !folded_char(c).all(is_combining_mark));
        }
        (in_space, after_letter) = (false, c.is_alphabetic());
    }
    size
}

/// `s` folded plain, not trimmed.
fn folded(s: &str) -> Vec<char> {
    fold(&s.chars().collect::<Vec<_>>(), false, |_| false).plain
}

/// A quote's prefix folded the way [`Passage::agreement`] wants it:
/// without the space where it meets the match.
pub fn folded_prefix(s: &str) -> Vec<char> {
    let mut f = folded(s);
    if f.last() == Some(&' ') {
        f.pop();
    }
    f
}

/// A quote's suffix folded the way [`Passage::agreement`] wants it:
/// without the space where it meets the match.
pub fn folded_suffix(s: &str) -> Vec<char> {
    let mut f = folded(s);
    if f.first() == Some(&' ') {
        f.remove(0);
    }
    f
}

/// Whether `a` and `b` are the same after search folding (accents kept).
pub fn same_text(a: &str, b: &str) -> bool {
    let accented = |s: &str| {
        let mut f = fold(&s.chars().collect::<Vec<_>>(), true, |_| false).accented;
        while f.first() == Some(&' ') {
            f.remove(0);
        }
        while f.last() == Some(&' ') {
            f.pop();
        }
        f
    };
    accented(a) == accented(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::page;
    use crate::{PageText, Query};

    fn text(lines: &[&str]) -> PageText {
        PageText::new(page(lines))
    }

    /// Consecutive pages from number `first` on.
    fn joined<'a>(first: usize, pages: &[&'a PageText]) -> Joined<'a> {
        Joined::new((first..).zip(pages.iter().copied()).collect())
    }

    fn find(j: &Joined, query: &Query) -> Vec<Span> {
        j.passage.find_within((0, 0)..(usize::MAX, 0), query)
    }

    /// How many characters agree on both sides, and how many there are.
    fn context(j: &Joined, span: Span, prefix: &str, suffix: &str) -> (usize, usize) {
        let (prefix, suffix) = (folded_prefix(prefix), folded_suffix(suffix));
        let (back, forward) = j.agreement(span, &prefix, &suffix);
        (back + forward, prefix.len() + suffix.len())
    }

    fn q(s: &str) -> Query {
        Query::new(s).unwrap()
    }

    #[test]
    fn a_quote_is_not_found_over_other_punctuation() {
        let a = text(&["Divinity: Original", "Divinity Original"]);
        let j = joined(0, &[&a]);
        let spans = find(&j, &q("Divinity Original"));
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].start, (0, 19));
    }

    #[test]
    fn finds_text_across_a_page_break() {
        let (a, b) = (text(&["the nature and"]), text(&["limits of power"]));
        let j = joined(0, &[&a, &b]);
        let spans = find(&j, &q("and limits"));
        assert_eq!(
            spans,
            [Span {
                start: (0, 11),
                end: (1, 6)
            }]
        );
        assert_eq!(j.text_at(spans[0]).unwrap(), "and limits");
    }

    #[test]
    fn window_reports_document_pages() {
        let (a, b) = (text(&["the nature and"]), text(&["limits of power"]));
        let j = joined(7, &[&a, &b]);
        let spans = find(&j, &q("and limits"));
        assert_eq!(spans[0].start, (7, 11));
        assert_eq!(spans[0].end, (8, 6));
    }

    #[test]
    fn finds_matches_that_overlap_on_the_page_they_start_on() {
        let pages = [text(&["so ha ha ha ha"]), text(&["ha ha"])];
        let j = joined(3, &pages.iter().collect::<Vec<_>>());
        let at = |start, end| Span { start, end };
        let first = [
            at((3, 3), (3, 8)),
            at((3, 6), (3, 11)),
            at((3, 9), (3, 14)),
            at((3, 12), (4, 2)),
        ];
        let on = |page| j.passage.find_within((page, 0)..(page + 1, 0), &q("ha ha"));
        assert_eq!(on(3), first);
        assert_eq!(on(4), [at((4, 0), (4, 5))]);
        assert_eq!(on(5), []);
    }

    #[test]
    fn pages_left_out_have_no_part_in_the_text() {
        let (a, b) = (text(&["see the magis-"]), text(&["trates here"]));
        let j = Joined::new(vec![(2, &a), (7, &b)]);
        let span = find(&j, &q("magistrates"))[0];
        assert_eq!((span.start, span.end), ((2, 8), (7, 6)));
        assert_eq!(j.text_at(span).unwrap(), "magistrates");
        let (exact, prefix, suffix) = j.quote(span);
        assert_eq!(exact, "magistrates");
        assert_eq!((&*prefix, &*suffix), ("see the ", " here"));
        let left_out = Span {
            start: (3, 0),
            end: (7, 6),
        };
        assert_eq!(j.text_at(left_out), None);
    }

    #[test]
    fn a_texts_size_is_what_is_left_of_it() {
        for (text, size) in [
            ("", 0),
            (" \n ", 0),
            (" one  two", 7),
            ("one two \n", 8),
            // Folded they are more.
            ("\u{fb01}ne", 3),
            // An accent apart from its letter is no letter.
            ("cafe\u{301}", 4),
            // Nor is one that folds to such an accent.
            ("\u{ff76}\u{ff9e}", 1),
            // A word that is broken at a line's end is whole again.
            ("magis-\ntrates", 11),
            ("magis- \n trates", 11),
            ("magis-", 5),
            ("one-two - \nthree", 15),
            // It may come after a letter, or not.
            ("-\n", 0),
            ("\n-\n", 2),
        ] {
            assert_eq!(text_size(text.chars()), size, "{text:?}");
        }
    }

    #[test]
    fn no_character_counts_for_more_than_is_left_of_it() {
        for c in '\0'..='\u{ffff}' {
            let text = ['a', c, 'b'];
            let folded = fold(&text, true, |_| false).plain;
            assert!(text_size(text) <= folded.len(), "{c:?}");
        }
    }

    #[test]
    fn finds_a_word_hyphenated_across_pages() {
        let (a, b) = (text(&["the magis-"]), text(&["trates ruled"]));
        let j = joined(3, &[&a, &b]);
        let spans = find(&j, &q("magistrates"));
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].start, (3, 4));
        assert_eq!(spans[0].end, (4, 6));
    }

    #[test]
    fn finds_with_search_folding() {
        let a = text(&["Ligature \u{fb01}ne"]);
        let j = joined(0, &[&a]);
        assert_eq!(find(&j, &q("ligature fine")).len(), 1);
    }

    #[test]
    fn context_prefers_matching_neighbours() {
        let a = text(&["the cat sat. the cat ran."]);
        let j = joined(0, &[&a]);
        let spans = find(&j, &q("the cat"));
        assert_eq!(spans.len(), 2);
        let (first, _) = context(&j, spans[0], "sat. ", " ran");
        let (second, full) = context(&j, spans[1], "sat. ", " ran");
        assert!(second > first);
        assert_eq!(second, full);
    }

    #[test]
    fn quote_takes_32_characters_each_side() {
        let line: String = (0..100)
            .map(|i| char::from(b'a' + (i % 26) as u8))
            .collect();
        let a = text(&[&line]);
        let j = joined(0, &[&a]);
        let (exact, prefix, suffix) = j.quote(Span {
            start: (0, 40),
            end: (0, 50),
        });
        assert_eq!(exact, line[40..50]);
        assert_eq!(prefix, line[8..40]);
        assert_eq!(suffix, line[50..82]);
        let (_, prefix, _) = j.quote(Span {
            start: (0, 0),
            end: (0, 5),
        });
        assert_eq!(prefix, "");
    }

    #[test]
    fn quote_neighbours_cross_pages() {
        let (a, b) = (text(&["end of one"]), text(&["start of two"]));
        let j = joined(0, &[&a, &b]);
        let (exact, prefix, _) = j.quote(Span {
            start: (1, 0),
            end: (1, 5),
        });
        assert_eq!(exact, "start");
        assert_eq!(prefix, "end of one ");
    }

    /// Whether `span`'s own quote, and `quote`, score full there.
    fn scores_full(j: &Joined, span: Span, prefix: &str, suffix: &str) -> bool {
        let (agree, full) = context(j, span, prefix, suffix);
        agree == full
    }

    #[test]
    fn spaces_at_the_junction_do_not_count() {
        // A selection with a space at each end, its copied text trimmed.
        let a = text(&["there was a quiet argument on tides"]);
        let j = joined(0, &[&a]);
        let wide = Span {
            start: (0, 11),
            end: (0, 27),
        };
        let (exact, prefix, suffix) = j.quote(wide);
        assert_eq!(exact, "quiet argument");
        assert!(scores_full(&j, wide, &prefix, &suffix));
        let trimmed = find(&j, &Query::new(&exact).unwrap())[0];
        assert!(scores_full(&j, trimmed, &prefix, &suffix));
        // With or without the spaces in the stored neighbours.
        for (p, s) in [("there was a", "on tides"), ("there was a ", " on tides")] {
            assert!(scores_full(&j, wide, p, s), "{p:?} {s:?}");
            assert!(scores_full(&j, trimmed, p, s), "{p:?} {s:?}");
        }
    }

    #[test]
    fn a_span_of_only_a_space_scores_full() {
        let a = text(&["alpha beta gamma"]);
        let j = joined(0, &[&a]);
        let span = Span {
            start: (0, 5),
            end: (0, 6),
        };
        let (_, prefix, suffix) = j.quote(span);
        assert!(scores_full(&j, span, &prefix, &suffix));
    }

    #[test]
    fn a_span_starting_at_a_page_end_scores_full() {
        let (a, b) = (text(&["end of one"]), text(&["start of two"]));
        let j = joined(0, &[&a, &b]);
        let at_end = Span {
            start: (0, a.char_count()),
            end: (1, 5),
        };
        let (exact, prefix, suffix) = j.quote(at_end);
        assert_eq!(exact, "start");
        assert!(scores_full(&j, at_end, &prefix, &suffix));
    }

    #[test]
    fn a_span_ending_on_a_hyphen_break_scores_full() {
        let a = text(&["an inter-", "preter came"]);
        let j = joined(0, &[&a]);
        let start = a.text().find("inter").unwrap();
        let end = a.text().find("preter").unwrap();
        let span = Span {
            start: (0, start),
            end: (0, end),
        };
        let (_, prefix, suffix) = j.quote(span);
        assert!(scores_full(&j, span, &prefix, &suffix));
    }

    #[test]
    fn a_span_starting_on_a_broken_words_second_fragment_scores_full() {
        // Each hyphen that breaks a word, on one page and at a page end.
        for hyphen in ['-', '\u{2010}', '\u{ad}', '¬'] {
            let broken = format!("the magis{hyphen}");
            let one = text(&[&broken, "trates ruled"]);
            let (a, b) = (text(&[&broken]), text(&["trates ruled"]));
            let start = one.text().find("trates").unwrap();
            let cases = [
                (
                    vec![&one],
                    Span {
                        start: (0, one.text()[..start].chars().count()),
                        end: (0, one.text()[..start].chars().count() + 6),
                    },
                ),
                (
                    vec![&a, &b],
                    Span {
                        start: (1, 0),
                        end: (1, 6),
                    },
                ),
            ];
            for (pages, span) in cases {
                let j = joined(0, &pages);
                let (exact, prefix, suffix) = j.quote(span);
                assert_eq!(exact, "trates");
                assert!(scores_full(&j, span, &prefix, &suffix), "{prefix:?}");
            }
        }
    }

    #[test]
    fn a_hyphen_before_the_span_must_be_a_break_to_be_dropped() {
        // "magis-" agrees with "magis" only where the window's hyphen
        // broke the word: not where the window has no hyphen at all.
        let a = text(&["the magis trates ruled"]);
        let j = joined(0, &[&a]);
        let span = find(&j, &q("trates"))[0];
        assert!(!scores_full(&j, span, "the magis- ", " ruled"));
    }

    #[test]
    fn same_text_folds() {
        assert!(same_text("Magis-\ntrates", "magistrates"));
        assert!(!same_text("café", "cafe"));
    }

    #[test]
    fn a_quote_scores_full_across_hyphens_in_its_neighbours() {
        let a = text(&["a inter-", "preter one magis-"]);
        let b = text(&["trates two NEEDLE five", "magis-"]);
        let c = text(&["trates end"]);
        let j = joined(0, &[&a, &b, &c]);
        let span = find(&j, &q("needle"))[0];
        let (exact, prefix, suffix) = j.quote(span);
        assert_eq!(exact, "NEEDLE");
        assert!(prefix.contains("magistrates"), "{prefix:?}");
        assert!(suffix.contains("magistrates"), "{suffix:?}");
        assert!(scores_full(&j, span, &prefix, &suffix));
    }

    #[test]
    fn a_hyphen_at_a_page_end_is_judged_by_its_own_page() {
        let marked = PageText::with_marked_hyphens(page(&["the well-"]));
        let plain = text(&["known cat"]);
        let j = joined(0, &[&marked, &plain]);
        assert_eq!(find(&j, &q("well-known")).len(), 1);
        assert!(find(&j, &q("wellknown")).is_empty());
        let plain = text(&["the well-"]);
        let marked = PageText::with_marked_hyphens(page(&["known cat"]));
        let j = joined(0, &[&plain, &marked]);
        assert_eq!(find(&j, &q("wellknown")).len(), 1);
    }
}
