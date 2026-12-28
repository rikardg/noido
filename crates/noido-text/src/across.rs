//! Finding text across a few consecutive pages, and taking a quote with its
//! neighbours. Built over a small window of pages, never a whole book.

use unicode_normalization::char::is_combining_mark;

use crate::search::{Folds, fold, folded_char, is_hyphen};
use crate::{PageText, Query, copy_text};

/// Characters of a quote's prefix and suffix.
pub const QUOTE_CONTEXT: usize = 32;

/// A range of text over pages, as (document page, char): `end` is one past
/// the last character, on that character's page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: (usize, usize),
    pub end: (usize, usize),
}

/// Some pages' text as one, joined with `'\n'`, with its folded forms.
/// Dropped with the window; the pages don't keep them.
pub struct Joined<'a> {
    /// Each with its number in the document, in order.
    pages: Vec<(usize, &'a PageText)>,
    /// Where each page starts in the joined characters.
    starts: Vec<usize>,
    folds: Folds,
}

impl<'a> Joined<'a> {
    /// `pages` have their numbers in the document, in order. Those between
    /// that are left out are taken to have no text.
    pub fn new(pages: Vec<(usize, &'a PageText)>) -> Joined<'a> {
        let mut chars = Vec::new();
        let mut starts = Vec::new();
        for (i, (_, page)) in pages.iter().enumerate() {
            if i > 0 {
                chars.push('\n');
            }
            starts.push(chars.len());
            chars.extend(page.text().chars());
        }
        let page_of = |i: usize| starts.partition_point(|&s| s <= i).saturating_sub(1);
        let folds = fold(&chars, true, |i| pages[page_of(i)].1.marked_hyphens());
        Joined {
            pages,
            starts,
            folds,
        }
    }

    /// (document page, char) of joined character `i`. The separator after a
    /// page counts as that page's last-plus-one character.
    fn locate(&self, i: usize) -> (usize, usize) {
        let p = self.starts.partition_point(|&s| s <= i).saturating_sub(1);
        (self.pages[p].0, i - self.starts[p])
    }

    /// The character at (page, char); `None` for a page separator, and off
    /// the window.
    fn char_at(&self, (page, char): (usize, usize)) -> Option<char> {
        self.pages[self.index_of_page(page)?]
            .1
            .text()
            .chars()
            .nth(char)
    }

    /// Where `page` is among those of the window.
    fn index_of_page(&self, page: usize) -> Option<usize> {
        self.pages.binary_search_by_key(&page, |(n, _)| *n).ok()
    }

    /// The joined index of a (page, char), if inside the window.
    fn index_of(&self, (page, char): (usize, usize)) -> Option<usize> {
        let p = self.index_of_page(page)?;
        (char <= self.pages[p].1.char_count()).then(|| self.starts[p] + char)
    }

    /// The matches of `query` that start on `page`, in text order, also those
    /// that overlap: "ha ha" is twice in "ha ha ha". A space in it matches
    /// whitespace only, unlike in [`PageText::find`]: this finds a quote
    /// again, and other punctuation makes it another text.
    pub fn find_on(&self, page: usize, query: &Query) -> Vec<Span> {
        let (chars, source) = if query.accented {
            (&self.folds.accented, &self.folds.accented_source)
        } else {
            (&self.folds.plain, &self.folds.plain_source)
        };
        let Some(p) = self.index_of_page(page) else {
            return Vec::new();
        };
        let until = self.starts[p] + self.pages[p].1.char_count();
        let from = source.partition_point(|&s| s < self.starts[p]);
        let to = source.partition_point(|&s| s < until);
        let needle = &query.folded[..];
        (from..to)
            .filter(|&start| chars[start..].starts_with(needle))
            .map(|start| {
                let end = self.locate(source[start + needle.len() - 1]);
                Span {
                    start: self.locate(source[start]),
                    end: (end.0, end.1 + 1),
                }
            })
            .collect()
    }

    /// How many folded characters before the match agree with the folded
    /// `prefix`, counting back from the match, plus how many after it agree
    /// with `suffix`, counting forward. Stops at the window's edges.
    pub fn context(&self, span: Span, prefix: &str, suffix: &str) -> usize {
        self.context_folded(span, &folded_prefix(prefix), &folded_suffix(suffix))
    }

    /// [`Self::context`] with `prefix` and `suffix` already folded by
    /// [`folded_prefix`] and [`folded_suffix`], for scoring many matches
    /// against one quote.
    pub fn context_folded(&self, span: Span, prefix: &[char], suffix: &[char]) -> usize {
        let (back, forward) = self.agreement_folded(span, prefix, suffix);
        back + forward
    }

    /// [`Self::context_folded`] for each side: how many characters of
    /// `prefix` agree, and how many of `suffix`. A space where the match
    /// meets its neighbours doesn't count, on either side: a selection may
    /// or may not take in the space next to it, and its copied text is
    /// trimmed. A hyphen that broke a word just before the match, which
    /// the window's fold drops, agrees with a prefix ending on it.
    pub fn agreement_folded(&self, span: Span, prefix: &[char], suffix: &[char]) -> (usize, usize) {
        let (Some(start), Some(end)) = (self.index_of(span.start), self.index_of(span.end)) else {
            return (0, 0);
        };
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
            && self.char_at(self.locate(source[before - 1] + 1)) == Some(hyphen)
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
            .count()
            + dropped;
        let forward = suffix
            .iter()
            .zip(window_after)
            .take_while(|(a, b)| a == b)
            .count();
        (back, forward)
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
        self.index_of(span.start)?;
        self.index_of(span.end)?;
        if span.end < span.start {
            return None;
        }
        let (first, last) = (
            self.index_of_page(span.start.0)?,
            self.index_of_page(span.end.0)?,
        );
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

/// A quote's prefix folded the way [`Joined::context_folded`] wants it:
/// without the space where it meets the match.
pub fn folded_prefix(s: &str) -> Vec<char> {
    let mut f = folded(s);
    if f.last() == Some(&' ') {
        f.pop();
    }
    f
}

/// A quote's suffix folded the way [`Joined::context_folded`] wants it:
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

/// The length of `s` after search folding.
pub fn folded_len(s: &str) -> usize {
    folded(s).len()
}

/// The context a match scores when both neighbours agree in full.
pub fn context_full(prefix: &str, suffix: &str) -> usize {
    folded_prefix(prefix).len() + folded_suffix(suffix).len()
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
        let pages = j.pages.iter();
        pages
            .flat_map(|(page, _)| j.find_on(*page, query))
            .collect()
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
        assert_eq!(j.find_on(3, &q("ha ha")), first);
        assert_eq!(j.find_on(4, &q("ha ha")), [at((4, 0), (4, 5))]);
        assert_eq!(j.find_on(5, &q("ha ha")), []);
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
        let first = j.context(spans[0], "sat. ", " ran");
        let second = j.context(spans[1], "sat. ", " ran");
        assert!(second > first);
        assert_eq!(second, context_full("sat. ", " ran"));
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
        j.context(span, prefix, suffix) == context_full(prefix, suffix)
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
        assert_eq!(
            j.context(span, &prefix, &suffix),
            context_full(&prefix, &suffix)
        );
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
