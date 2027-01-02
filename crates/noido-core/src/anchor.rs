//! Finding a highlight's text again by its quote, after the document
//! changed. `check`, `Walk` and `requote` ask for the pages they need, so the
//! text thread can drive them with a few at hand; `anchor` drives them over
//! pages already in memory and is the reference they must agree with.

use std::cmp::{Ordering, Reverse};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use noido_text::{
    Agreed, Joined, Passage, Place, QUOTE_CONTEXT, Query, Span, folded_prefix, folded_suffix,
    is_hyphen, same_text, text_size,
};

use crate::pages::FOR_A_QUOTE;
use crate::{Annotation, FlowCheck, Location, Pages, Quote, check_in_flow, quote_in_flow};

impl Annotation {
    fn text_span(&self) -> Span {
        let (start, end) = self.span();
        Span {
            start: (start.part, start.char),
            end: (end.part, end.char),
        }
    }
}

/// The text at a highlight's place on fixed pages.
enum Beside<'a> {
    /// Its first page is past the end.
    Nowhere,
    /// A page of its own can't be read.
    Unread,
    /// With the text around it, and whether that ends too early at an unread
    /// page, before it and after it.
    Text(Joined<'a>, (bool, bool)),
}

/// The text at the place of `h`, with `need` characters on each side.
fn beside<'a>(
    h: &Annotation,
    pages: &'a dyn Pages,
    need: (usize, usize),
) -> Result<Beside<'a>, usize> {
    let (start, end) = h.span();
    if start.part >= pages.count() {
        return Ok(Beside::Nowhere);
    }
    let own = start.part..=end.part.min(pages.count() - 1);
    for page in own.clone() {
        if pages.size(page)?.is_none() {
            return Ok(Beside::Unread);
        }
    }
    let first = pages.read(*own.start())?.text().chars();
    let last = pages.read(*own.end())?.text().chars();
    let before = text_size(first.take(start.char));
    let after = text_size(last.skip(end.char).chain(['\n']));
    let need = (need.0.saturating_sub(before), need.1.saturating_sub(after));
    let around = pages.around(own, need)?;
    Ok(Beside::Text(pages.join(&around.pages)?, around.cut))
}

/// The quote of the text at the place of `h`; `None` when that isn't in the
/// text, or can't be read. `Err` is a page that is needed.
pub fn read_quote(h: &Annotation, pages: &dyn Pages) -> Result<Option<Quote>, usize> {
    if pages.locations().reflows() {
        return quote_in_flow(h, pages);
    }
    Ok(match beside(h, pages, FOR_A_QUOTE)? {
        Beside::Text(window, _) => quote_in(h, &window),
        Beside::Nowhere | Beside::Unread => None,
    })
}

/// The quote of the text at the place of `h` in `window`; `None` when the
/// place isn't in it.
fn quote_in(h: &Annotation, window: &Joined) -> Option<Quote> {
    let span = h.text_span();
    window.text_at(span)?;
    let (exact, prefix, suffix) = window.quote(span);
    Some(Quote {
        exact,
        prefix,
        suffix,
    })
}

/// What a check made of a highlight.
#[derive(Clone, Debug, PartialEq)]
pub enum Check {
    /// It is where it was (with a quote filled in, if asked).
    Keep(Annotation),
    /// It may be where it was: some of the text there is missing.
    Unsure(Annotation),
    /// Its text has to be looked for.
    Search,
}

/// Whether `h` still has its text where it was. A highlight without a quote
/// has nothing to compare and is kept, taking a quote from the text when
/// `fill_missing`, unless its place is an old one. `Err` is a page that is
/// needed.
pub fn check(h: &Annotation, pages: &dyn Pages, fill_missing: bool) -> Result<Check, usize> {
    let mut kept = h.clone();
    if h.quote.is_some() && pages.locations().reflows() {
        return Ok(match check_in_flow(h, pages)? {
            FlowCheck::Stands(now) => {
                kept.orphaned = false;
                match now {
                    Some(now) => {
                        kept.quote = Some(now);
                        stay_after_space(&mut kept, h, pages)?;
                        Check::Keep(kept)
                    }
                    // The one it has says more; the next check is to give it
                    // a new one.
                    None => Check::Unsure(kept),
                }
            }
            FlowCheck::Unknown if !h.orphaned => Check::Unsure(kept),
            FlowCheck::Unknown | FlowCheck::Gone => Check::Search,
        });
    }
    let Some(q) = &h.quote else {
        if fill_missing && !h.old_place {
            kept.quote = read_quote(h, pages)?;
        }
        return Ok(Check::Keep(kept));
    };
    // With the space next to it, or the break after a page.
    let need = |side: &[char]| side.len() + usize::from(!side.is_empty());
    let (prefix, suffix) = (folded_prefix(&q.prefix), folded_suffix(&q.suffix));
    let (window, cut) = match beside(h, pages, (need(&prefix), need(&suffix)))? {
        // Its text may be there still: it isn't looked for elsewhere, where
        // the same words may be. An orphan was not there before.
        Beside::Unread if !h.orphaned => return Ok(Check::Unsure(kept)),
        Beside::Unread | Beside::Nowhere => return Ok(Check::Search),
        Beside::Text(window, cut) => (window, cut),
    };
    if cut != (false, false) && !h.orphaned && stands(h, &window, cut) {
        return Ok(Check::Unsure(kept));
    }
    let span = h.text_span();
    let same = window
        .text_at(span)
        .is_some_and(|t| same_text(&t, &q.exact));
    let full = (prefix.len(), suffix.len());
    if !(same && window.agreement(span, &prefix, &suffix) == full) {
        return Ok(Check::Search);
    }
    kept.orphaned = false;
    Ok(Check::Keep(kept))
}

/// Puts a spot in text that reflows after the space next to it if it `was`
/// after one: as many characters may have been added before a paragraph as
/// there are in the break before that, and it would now end the paragraph
/// before.
fn stay_after_space(h: &mut Annotation, was: &Annotation, pages: &dyn Pages) -> Result<(), usize> {
    let after_space = |h: &Annotation| {
        let prefix = h.quote.as_ref().map_or("", |q| &q.prefix);
        prefix.chars().last().map(char::is_whitespace)
    };
    if h.is_highlight() || after_space(h) != Some(false) || after_space(was) != Some(true) {
        return Ok(());
    }
    let Some((at, _)) = h.carets(pages.locations()) else {
        return Ok(());
    };
    let around = pages.around(at.page..=at.page, (1, 1))?;
    let start = h.span().0;
    let (part, char) = (pages.passage(&around.pages)?).past_space((start.part, start.char));
    let after = Location { part, char };
    if after != start {
        h.set_span(after, after);
        requote(h, pages)?;
    }
    Ok(())
}

/// Whether nothing says that `h` is not where it was, in a `window` that ends
/// too early at an `unread` page before it, after it or both.
/// Its own words are there, and its neighbours on each side agree in full,
/// or as far as the text goes on the side of an unread page. A spot has no
/// words of its own, and stands by some neighbour.
fn stands(h: &Annotation, window: &Joined, unread: (bool, bool)) -> bool {
    let (Some(q), span) = (&h.quote, h.text_span()) else {
        return true;
    };
    if !window
        .text_at(span)
        .is_some_and(|text| same_text(&text, &q.exact))
    {
        return false;
    }
    let (prefix, suffix) = (folded_prefix(&q.prefix), folded_suffix(&q.suffix));
    let (back, forward) = window.agreement(span, &prefix, &suffix);
    let (_, before, after) = window.quote(span);
    let before = folded_prefix(before.trim_start()).len();
    let after = folded_suffix(after.trim_end());
    let after = after.len() - usize::from(ends_within_word(&after, &suffix));
    (back == prefix.len() || unread.0 && back >= before)
        && (forward == suffix.len() || unread.1 && forward >= after)
        && (h.is_highlight() || back + forward > 0)
}

/// Whether the text `after` a highlight, which goes on on an unread page,
/// ends in the hyphen of a word that `suffix` has whole: both folded. The
/// hyphen is then no neighbour that another one took the place of.
fn ends_within_word(after: &[char], suffix: &[char]) -> bool {
    let [.., letter, hyphen] = after else {
        return false;
    };
    letter.is_alphabetic()
        && is_hyphen(*hyphen)
        && suffix
            .get(after.len() - 1)
            .is_some_and(|c| c.is_alphabetic())
}

/// The letters and digits a quote needs to be taken where it is found only
/// once: about four words, which seldom come together twice by chance.
/// Not words, as some scripts have no spaces between them.
pub(crate) const LONG_QUOTE: usize = 20;

/// The letters and digits next to such a quote that must agree on one side:
/// a word or two. It tells the place from another copy of the quote, whose
/// own neighbours agree by chance for a few letters at most; and a page
/// number or an edit is often no further away than that.
pub(crate) const NEAR_NEIGHBOURS: usize = 8;

/// Whether `c`, of folded text, counts as a letter or digit. Folding takes
/// a Korean syllable apart: its first consonant counts for all of it, and
/// the vowel and the last consonant don't.
pub(crate) fn is_letter(c: char) -> bool {
    let rest_of_syllable = matches!(c, '\u{1160}'..='\u{11ff}' | '\u{d7b0}'..='\u{d7ff}');
    c.is_alphanumeric() && !rest_of_syllable
}

pub(crate) fn letters(text: &[char]) -> usize {
    text.iter().filter(|c| is_letter(**c)).count()
}

/// `text`, folded, cut in two at the space nearest its middle, by letters
/// and digits. Where that leaves less than a quarter of them on one side, or
/// there is no space, it is cut in the middle: a short piece is anywhere.
fn halves(text: &[char]) -> (&[char], &[char]) {
    let total = letters(text);
    let (mut before, mut middle) = (0, 0);
    // The space with the most on its poorer side, and how many that is.
    let (mut space, mut poorer) = (0, 0);
    for (i, &c) in text.iter().enumerate() {
        if c == ' ' && before.min(total - before) > poorer {
            (space, poorer) = (i, before.min(total - before));
        } else if is_letter(c) {
            if before == total / 2 {
                middle = i;
            }
            before += 1;
        }
    }
    text.split_at(if poorer * 4 >= total { space } else { middle })
}

/// A quote's neighbours on one side.
struct Side {
    /// Folded once for scoring.
    text: Vec<char>,
    /// They have less than [`NEAR_NEIGHBOURS`], as the text they are from had
    /// no more there. So few are beside other text by chance: they are only
    /// the same where the text has no more in the new version either.
    short: bool,
}

impl Side {
    /// `copied` are the neighbours as they are in the quote, and `text` is
    /// them folded.
    fn new(copied: &str, text: Vec<char>) -> Side {
        let short = letters(&text) < NEAR_NEIGHBOURS && copied.chars().count() < QUOTE_CONTEXT;
        Side { text, short }
    }

    /// Whether there are any, and all of them are among those that agree.
    fn all_agree(&self, agreed: Agreed) -> bool {
        !self.text.is_empty() && agreed.chars == self.text.len()
    }

    /// Whether they agree in full, as `side_agrees` has it for the check in
    /// place. The text beyond those that agree may be `cut` off.
    fn agrees(&self, agreed: Agreed, cut: bool) -> bool {
        self.all_agree(agreed) && (!self.short || agreed.at_edge && !cut)
    }
}

/// A place the quote was found, and how well its neighbours agree.
#[derive(Clone, Copy)]
struct Candidate {
    span: Span,
    context: usize,
    /// One side's neighbours agree in full (or the quote has none), so the
    /// highlight may move here, if all of the text was read.
    sure: bool,
    /// Those next to it on one side do, for [`NEAR_NEIGHBOURS`] or as many as
    /// there are: enough if a long quote is nowhere else.
    near: bool,
    /// It is sure, and all of the quote's neighbours agree: it may in any
    /// case.
    full: bool,
}

/// Which part of a match is the place: a highlight takes the whole
/// match; a spot, found by the text before it or after it, the match's
/// end or start.
#[derive(Clone, Copy)]
enum Edge {
    Whole,
    End,
    Start,
}

impl Edge {
    fn of(self, span: Span) -> Span {
        match self {
            Edge::Whole => span,
            Edge::End => Span {
                start: span.end,
                end: span.end,
            },
            Edge::Start => Span {
                start: span.start,
                end: span.start,
            },
        }
    }
}

/// A text that a highlight or a spot is looked for by.
struct Search {
    /// Into `Walk::sought`.
    query: usize,
    edge: Edge,
    /// A spot's text on the searched side ended in a space, which the
    /// search left off: the spot goes past it.
    spaced: bool,
}

struct Pending {
    index: usize,
    highlight: Annotation,
    /// None for a quote with nothing to search for.
    searches: Vec<Search>,
    /// The quote has [`LONG_QUOTE`]. A spot's has no text, so never.
    long: bool,
    prefix: Side,
    suffix: Side,
    /// The best candidates so far: a sure one, then the most context.
    best: Vec<Candidate>,
}

/// A text that is looked for, and what the pages walked have of it,
/// whatever its neighbours.
struct Sought {
    query: Query,
    matches: usize,
    /// Where the last match ends that overlaps none before it.
    end: Place,
    /// The two halves of a long quote, without accents, which another copy
    /// may lack; empty for another text.
    halves: Vec<Query>,
    /// From the first match of a half to the end of the last: outside of the
    /// quote's only match, when there is another copy that half agrees.
    halves_over: Option<Span>,
}

impl Sought {
    /// Records what starts `within` the places of a page, and gives the
    /// matches that don't overlap one before them, on that page or an earlier
    /// one.
    fn page(&mut self, within: Range<Place>, window: &Passage) -> Vec<Span> {
        for half in &self.halves {
            for span in window.find_within(within.clone(), half) {
                let over = self.halves_over.get_or_insert(span);
                over.start = over.start.min(span.start);
                over.end = over.end.max(span.end);
            }
        }
        let mut found = window.find_within(within, &self.query);
        self.matches += found.len();
        found.retain(|span| {
            let apart = span.start >= self.end;
            if apart {
                self.end = span.end;
            }
            apart
        });
        found
    }

    /// Whether the match at `span` is the only one, and neither half is
    /// anywhere outside of it.
    fn only_at(&self, span: Span) -> bool {
        self.matches == 1
            && self
                .halves_over
                .is_none_or(|over| span.start <= over.start && over.end <= span.end)
    }
}

/// The candidates for the highlights that need searching, collected page
/// by page.
pub struct Walk {
    pending: Vec<Pending>,
    /// Those with an index from this on are of the steps to undo and redo.
    listed: usize,
    /// One per distinct `exact`.
    sought: Vec<Sought>,
    /// The characters it takes before a page and after it, for a match that
    /// starts there and its neighbours.
    need: (usize, usize),
    /// How many characters the pages walked have, where each is a part.
    counts: Vec<usize>,
    /// The page to walk next.
    next: usize,
    /// The first page that the next ones need.
    from: usize,
}

impl Walk {
    /// `pending` holds each highlight with its index in the list. Those from
    /// `listed` on are not in it, but in the steps to undo and redo.
    pub fn new(pending: Vec<(usize, Annotation)>, listed: usize) -> Walk {
        let mut sought: Vec<Sought> = Vec::new();
        let mut known: HashMap<String, Option<usize>> = HashMap::new();
        let pending: Vec<Pending> = pending
            .into_iter()
            .map(|(index, highlight)| {
                let quote = highlight.quote.clone().unwrap_or_default();
                let prefix = Side::new(&quote.prefix, folded_prefix(&quote.prefix));
                let suffix = Side::new(&quote.suffix, folded_suffix(&quote.suffix));
                let mut texts = Vec::new();
                if highlight.is_highlight() {
                    texts.push((Edge::Whole, &*quote.exact, false));
                } else {
                    // A spot has no text of its own: it is looked for by the
                    // text before it, and where that is short or there is
                    // none, by the text after it.
                    let spaced = quote.prefix.ends_with(char::is_whitespace);
                    texts.push((Edge::End, quote.prefix.trim(), spaced));
                    if prefix.short {
                        let spaced = quote.suffix.starts_with(char::is_whitespace);
                        texts.push((Edge::Start, quote.suffix.trim(), spaced));
                    }
                }
                let search = |(edge, text, spaced): (Edge, &str, bool)| {
                    let query = *known.entry(text.to_owned()).or_insert_with(|| {
                        Query::new(text).map(|query| {
                            sought.push(Sought {
                                query,
                                matches: 0,
                                end: (0, 0),
                                halves: Vec::new(),
                                halves_over: None,
                            });
                            sought.len() - 1
                        })
                    });
                    query.map(|query| Search {
                        query,
                        edge,
                        spaced,
                    })
                };
                let searches: Vec<Search> = texts.into_iter().filter_map(search).collect();
                let exact = folded_prefix(&quote.exact);
                let long = letters(&exact) >= LONG_QUOTE;
                if let Some(&Search { query, .. }) = searches.first().filter(|_| long)
                    && sought[query].halves.is_empty()
                {
                    let (first, second) = halves(&exact);
                    sought[query].halves = [first, second]
                        .iter()
                        .filter_map(|half| Query::new(&half.iter().collect::<String>()))
                        .collect();
                }
                Pending {
                    index,
                    highlight,
                    searches,
                    long,
                    prefix,
                    suffix,
                    best: Vec::new(),
                }
            })
            .collect();
        let longest = |size: &dyn Fn(&Pending) -> usize| pending.iter().map(size).max();
        // With the spaces next to a match, or the break after a page, and one
        // more that says whether the text goes on.
        let before = longest(&|p| p.prefix.text.len() + 2);
        let after = longest(&|p| {
            let sizes = p.searches.iter().map(|s| sought[s.query].query.size());
            sizes.max().unwrap_or(0) + p.suffix.text.len() + 2
        });
        Walk {
            need: (before.unwrap_or(0), after.unwrap_or(0)),
            pending,
            listed,
            sought,
            counts: Vec::new(),
            next: 0,
            from: 0,
        }
    }

    /// Whether all of `pages` are walked.
    pub fn is_done(&self, pages: &dyn Pages) -> bool {
        self.next >= pages.count()
    }

    /// Walks the next page: records the matches that start on it, with their
    /// context. The answer is the first page that is still needed after that;
    /// `Err` is one that is needed first.
    pub fn page(&mut self, pages: &dyn Pages) -> Result<usize, usize> {
        let page = self.next;
        // Nothing starts on a page without text.
        if pages.size(page)?.is_some_and(|size| size > 0) {
            let around = pages.around(page..=page, self.need)?;
            let window = pages.passage(&around.pages)?;
            #[cfg(test)]
            for &page in &around.pages {
                WALKED.with(|c| c.set(c.get() + pages.read(page).unwrap().char_count()));
            }
            self.from = around.from;
            self.record(pages.places_on(page), &window, around.cut);
        }
        if !pages.locations().reflows() {
            let chars = pages.text(page).map_or(0, |text| text.char_count());
            self.counts.push(chars);
        }
        self.next += 1;
        Ok(self.from)
    }

    /// Records what starts `within` the places of a page, in a `window` that
    /// may be `cut` off, before it and after it, by a page that is missing.
    fn record(&mut self, within: Range<Place>, window: &Passage, cut: (bool, bool)) {
        let found: Vec<Vec<Span>> = self
            .sought
            .iter_mut()
            .map(|sought| sought.page(within.clone(), window))
            .collect();
        for p in &mut self.pending {
            let (prefix, suffix) = (&p.prefix, &p.suffix);
            let spans = p.searches.iter().flat_map(|search| {
                found[search.query].iter().map(|&found| {
                    let span = search.edge.of(found);
                    if search.spaced {
                        past_space(window, span, search.edge)
                    } else {
                        span
                    }
                })
            });
            for span in spans {
                let (back, forward) = window.agreement(span, &prefix.text, &suffix.text);
                let context = back.chars + forward.chars;
                let sure = (prefix.text.is_empty() && suffix.text.is_empty())
                    || prefix.agrees(back, cut.0)
                    || suffix.agrees(forward, cut.1);
                let near = letters(&prefix.text[prefix.text.len() - back.chars..])
                    >= NEAR_NEIGHBOURS
                    || letters(&suffix.text[..forward.chars]) >= NEAR_NEIGHBOURS
                    || prefix.all_agree(back)
                    || suffix.all_agree(forward);
                let full = sure && context == prefix.text.len() + suffix.text.len();
                let than_best = p.best.first().map_or(Ordering::Equal, |best| {
                    (sure, context).cmp(&(best.sure, best.context))
                });
                match than_best {
                    Ordering::Less => continue,
                    Ordering::Equal => {}
                    Ordering::Greater => p.best.clear(),
                }
                p.best.push(Candidate {
                    span,
                    context,
                    sure,
                    near,
                    full,
                });
            }
        }
    }

    /// Whether `p` may move to its candidate `c`, once every page is walked
    /// and if no other highlight takes the span: it is sure, or `p` has a
    /// long quote that is found nowhere else, not even half of it, and enough
    /// neighbours there. Half of it elsewhere may be the highlighted copy
    /// with an edit, or cut by a page number. With text `missing` there may
    /// be another match in that, a better one too: then only if the
    /// neighbours agree on both sides.
    fn accepts(&self, p: &Pending, c: &Candidate, missing: bool) -> bool {
        if missing {
            return c.full;
        }
        // Only a highlight is long, so its candidate is the whole match.
        let only = |s: &Search| self.sought[s.query].only_at(c.span);
        let once = || p.searches.iter().any(only);
        c.sure || p.long && c.near && once()
    }

    /// The pending highlights that no candidate would do for, once every page
    /// is walked, and none is missing: they are nowhere in the text, whichever
    /// others are looked for. One whose place another highlight takes is not
    /// among them.
    pub fn nowhere(&self) -> impl Iterator<Item = &Annotation> {
        self.pending
            .iter()
            .filter(|p| !p.best.iter().any(|c| self.accepts(p, c, false)))
            .map(|p| &p.highlight)
    }

    /// Puts each pending highlight in `items`, by the index that the walk was
    /// given, at its best candidate, or hides it; and gives the indices of
    /// those that were found.
    pub fn finish(mut self, items: &mut [Annotation], pages: &dyn Pages) -> Vec<usize> {
        let missing = pages.any_missing();
        let distances = if pages.locations().reflows() {
            Distances::new(&pages.locations().part_sizes())
        } else {
            Distances::new(&self.counts)
        };
        let (listed, steps) = (std::mem::take(&mut self.pending).into_iter())
            .partition::<Vec<_>, _>(|p| p.index < self.listed);
        let mut found = Vec::new();
        let mut place = |placed: Vec<(usize, Option<Candidate>)>, items: &mut [Annotation]| {
            for (index, candidate) in placed {
                if candidate.is_some() {
                    found.push(index);
                }
                put(&mut items[index], candidate);
            }
        };
        let placed = self.place(&listed, &distances, &items[..self.listed], missing);
        place(placed, items);
        let placed = self.place_steps(&steps, &distances, &items[..self.listed], missing);
        place(placed, items);
        found
    }

    /// Where each of `pending` goes, if anywhere: to its best candidate, a
    /// sure one, then the highest context, then the nearest its old start. It
    /// moves there, un-orphaned, only if the candidate is sure, or the only
    /// one of a long quote (see `accepts`), and no other highlight takes the
    /// span: one in `items` that isn't pending, orphaned or at an old place,
    /// or a pending one whose candidate there is sure where this isn't, has
    /// more context, or then is nearer; a twin, on the same old span with the
    /// same quote, moves with it. Otherwise it is orphaned where it was,
    /// keeping its quote. `items` is the whole list.
    fn place(
        &self,
        pending: &[Pending],
        distances: &Distances,
        items: &[Annotation],
        missing: bool,
    ) -> Vec<(usize, Option<Candidate>)> {
        let indices: HashSet<usize> = pending.iter().map(|p| p.index).collect();
        let held: Vec<Span> = items
            .iter()
            .enumerate()
            .filter(|(i, h)| {
                !indices.contains(i) && !h.orphaned && !h.old_place && h.is_highlight()
            })
            .map(|(_, h)| h.text_span())
            .collect();
        // Each pending highlight's best candidate, if it will do and is free,
        // with its distance from the old start.
        let chosen: Vec<Option<(Candidate, usize)>> = pending
            .iter()
            .map(|p| {
                self.choose(p, distances, missing)
                    // A spot holds no characters: it takes no place from a
                    // highlight.
                    .filter(|(c, _)| !p.highlight.is_highlight() || !is_held(&held, c.span))
            })
            .collect();
        // Where several want one span, a sure one, then the most context,
        // then the nearest, then the first in the list takes it.
        type Rank = (Reverse<bool>, Reverse<usize>, usize, usize);
        let mut taker: HashMap<Span, Rank> = HashMap::new();
        for (p, c) in pending.iter().zip(&chosen) {
            if !p.highlight.is_highlight() {
                continue;
            }
            if let Some((c, d)) = c {
                let rank = (Reverse(c.sure), Reverse(c.context), *d, p.index);
                taker
                    .entry(c.span)
                    .and_modify(|r| *r = (*r).min(rank))
                    .or_insert(rank);
            }
        }
        // Annotations on one span with one quote (two colours, two notes)
        // are twins: where one takes a span, the other moves with it.
        let by_index: HashMap<usize, &Annotation> =
            pending.iter().map(|p| (p.index, &p.highlight)).collect();
        let twins = |a: &Annotation, b: &Annotation| a.span() == b.span() && a.quote == b.quote;
        let takes = |p: &Pending, c: &Candidate| {
            !p.highlight.is_highlight()
                || (taker.get(&c.span)).is_some_and(|r| twins(by_index[&r.3], &p.highlight))
        };
        (pending.iter().zip(chosen))
            .map(|(p, c)| (p.index, c.map(|(c, _)| c).filter(|c| takes(p, c))))
            .collect()
    }

    /// As [`place`](Self::place), but each by itself: they are of the steps
    /// to undo and redo, and not all there at once. One of `items` only keeps
    /// one of these from a place if it is on the same words, and the
    /// neighbours there don't all agree: the place may be the other's alone.
    fn place_steps(
        &self,
        pending: &[Pending],
        distances: &Distances,
        items: &[Annotation],
        missing: bool,
    ) -> Vec<(usize, Option<Candidate>)> {
        let words = |h: &Annotation| h.quote.as_ref().map(|q| q.exact.trim().to_owned());
        let held: Vec<(Option<String>, Span)> = (items.iter())
            .filter(|h| !h.orphaned && !h.old_place && h.is_highlight())
            .map(|h| (words(h), h.text_span()))
            .collect();
        let choose = |p: &Pending| {
            let (c, _) = self.choose(p, distances, missing)?;
            let on = words(&p.highlight);
            let is_taken =
                |(words, span): &(Option<String>, Span)| *words == on && is_held(&[*span], c.span);
            let all_agree = c.context == p.prefix.text.len() + p.suffix.text.len();
            let free = all_agree || !p.highlight.is_highlight() || !held.iter().any(is_taken);
            free.then_some(c)
        };
        pending.iter().map(|p| (p.index, choose(p))).collect()
    }

    /// The best candidate of `p`, if it will do, with its distance from the
    /// old start.
    fn choose(
        &self,
        p: &Pending,
        distances: &Distances,
        missing: bool,
    ) -> Option<(Candidate, usize)> {
        let start = p.highlight.span().0;
        let old = distances.global((start.part, start.char));
        let distance = |c: &Candidate| distances.global(c.span.start).abs_diff(old);
        p.best
            .iter()
            .min_by_key(|c| {
                (
                    Reverse(c.context),
                    Reverse(c.sure),
                    distance(c),
                    c.span.start,
                )
            })
            .filter(|c| self.accepts(p, c, missing))
            .map(|c| (*c, distance(c)))
    }
}

/// Whether `span` is inside one of `held`, as a kept highlight may hold its
/// edge spaces too.
fn is_held(held: &[Span], span: Span) -> bool {
    held.iter()
        .any(|h| h.start <= span.start && span.end <= h.end)
}

/// Puts `h` at the place found, or hides it where it was if there is none.
fn put(h: &mut Annotation, found: Option<Candidate>) {
    if let Some(Candidate { span, .. }) = found {
        let at = |(part, char)| Location { part, char };
        h.set_span(at(span.start), at(span.end));
    }
    h.orphaned = found.is_none();
}

/// Where the parts start, counted in characters from the first.
struct Distances {
    before: Vec<usize>,
    total: usize,
}

impl Distances {
    fn new(char_counts: &[usize]) -> Distances {
        let mut before = Vec::with_capacity(char_counts.len());
        let mut total = 0;
        for &count in char_counts {
            before.push(total);
            total += count;
        }
        Distances { before, total }
    }

    /// A position past the document's end counts as its end.
    fn global(&self, (part, char): Place) -> usize {
        self.before.get(part).map_or(self.total, |b| b + char)
    }
}

/// A spot at `span` moved past the space next to it on the side its
/// search text was: forward after a prefix, back before a suffix; as it
/// was where there is no space.
fn past_space(window: &Passage, span: Span, edge: Edge) -> Span {
    let at = match edge {
        Edge::Whole => return span,
        Edge::End => window.past_space(span.end),
        Edge::Start => window.before_space(span.start),
    };
    Span { start: at, end: at }
}

/// The highlights after anchoring.
#[derive(Clone, Debug, PartialEq)]
pub struct Anchored {
    pub items: Vec<Annotation>,
    /// Whether any highlight's position or orphaned flag changed.
    pub relocated: bool,
    /// The fixed pages whose text was needed and could not be read, in order.
    /// With any, the search isn't done: what it didn't find may be on them.
    pub unread: Vec<usize>,
    /// In text that reflows, where pages have no numbers to go by: whether
    /// some with a quote couldn't be checked, or weren't in place, while some
    /// of the text was missing. They are still to be looked for.
    pub unsettled: bool,
    /// Those of the steps to undo and redo, as they were asked about and as
    /// they were found.
    pub steps: Vec<(Annotation, Annotation)>,
}

/// Gives a highlight found by the walk the quote of its new place, so its
/// prefix and suffix describe the new neighbours and a later check keeps it.
/// Beside a page that can't be read it keeps the neighbours it had, to be
/// found by. `Err` is a page that is needed.
///
/// The match is of the trimmed text; on fixed pages a highlight made with a
/// space at an edge takes it in again where the new place has one. Its quote
/// shows that: copying puts the space into the selection, not the neighbour,
/// so that side's neighbour doesn't end on whitespace.
pub fn requote(h: &mut Annotation, pages: &dyn Pages) -> Result<(), usize> {
    if pages.locations().reflows() {
        h.quote = quote_in_flow(h, pages)?.or(h.quote.take());
        return Ok(());
    }
    let Beside::Text(window, (false, false)) = beside(h, pages, FOR_A_QUOTE)? else {
        return Ok(());
    };
    // A spot has no edges to take a space in.
    if let Some(q) = h.quote.as_ref().filter(|_| h.is_highlight()) {
        let before = q.prefix.chars().last().is_some_and(|c| !c.is_whitespace());
        let after = q.suffix.chars().next().is_some_and(|c| !c.is_whitespace());
        let wide = window.widen(h.text_span(), before, after);
        h.set_span(
            Location {
                part: wide.start.0,
                char: wide.start.1,
            },
            Location {
                part: wide.end.0,
                char: wide.end.1,
            },
        );
    }
    h.quote = quote_in(h, &window).or(h.quote.take());
    Ok(())
}

// The characters that a walk has joined, counted only in tests: the linearity
// tests below read it. A release build has none of it.
#[cfg(test)]
thread_local! {
    static WALKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether `h` is to be checked: without `relocate`, not if it has a quote in
/// text that reflows, as nothing would come of it.
pub fn is_checked(h: &Annotation, pages: &dyn Pages, relocate: bool) -> bool {
    relocate || h.quote.is_none() || !pages.locations().reflows()
}

/// Anchors `highlights` against `pages`, all in memory: checks each where
/// it was, then, with `relocate`, walks the pages for those that need
/// searching; without it they are left as they are.
pub fn anchor(
    highlights: &[Annotation],
    pages: &dyn Pages,
    fill_missing: bool,
    relocate: bool,
) -> Anchored {
    const AT_HAND: &str = "every page is at hand";
    let mut items = highlights.to_vec();
    let mut pending = Vec::new();
    let mut unsettled = false;
    for (i, h) in highlights.iter().enumerate() {
        if !is_checked(h, pages, relocate) {
            continue;
        }
        match check(h, pages, fill_missing).expect(AT_HAND) {
            Check::Keep(kept) => items[i] = kept,
            Check::Unsure(kept) => {
                items[i] = kept;
                unsettled = true;
            }
            Check::Search if relocate => pending.push((i, h.clone())),
            Check::Search => {}
        }
    }
    if !pending.is_empty() {
        unsettled |= pages.any_missing();
        let mut walk = Walk::new(pending, items.len());
        while !walk.is_done(pages) {
            walk.page(pages).expect(AT_HAND);
        }
        for i in walk.finish(&mut items, pages) {
            requote(&mut items[i], pages).expect(AT_HAND);
        }
    }
    let relocated = items
        .iter()
        .zip(highlights)
        .any(|(a, b)| a.span() != b.span() || a.orphaned != b.orphaned);
    Anchored {
        items,
        relocated,
        unread: Vec::new(),
        unsettled: unsettled && pages.locations().reflows(),
        steps: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use noido_text::testing::page;
    use noido_text::{PageText, Span};

    use super::*;
    use crate::{AllPages, AnnotationTarget, HighlightColour, LocationMap};

    /// Fixed pages.
    fn fixed<'a>(texts: &'a [&'a PageText]) -> AllPages<'a, &'a PageText> {
        static MAP: std::sync::OnceLock<LocationMap> = std::sync::OnceLock::new();
        AllPages {
            locations: MAP.get_or_init(LocationMap::identity),
            texts,
        }
    }

    /// Pages of which one can't be read.
    struct Broken<'a, T> {
        pages: AllPages<'a, T>,
        unread: Option<usize>,
    }

    impl<T: std::borrow::Borrow<PageText>> Pages for Broken<'_, T> {
        fn count(&self) -> usize {
            self.pages.count()
        }

        fn locations(&self) -> &LocationMap {
            self.pages.locations()
        }

        fn text(&self, page: usize) -> Option<&PageText> {
            self.pages.text(page).filter(|_| !self.is_unread(page))
        }

        fn is_unread(&self, page: usize) -> bool {
            self.unread == Some(page)
        }
    }

    fn anchor(
        highlights: &[Annotation],
        pages: &[&PageText],
        fill_missing: bool,
        relocate: bool,
    ) -> Anchored {
        let anchored = super::anchor(highlights, &fixed(pages), fill_missing, relocate);
        if relocate {
            let walked = WALKED.with(|c| c.get());
            finds_as_much_in_a_flow(highlights, pages, fill_missing);
            WALKED.with(|c| c.set(walked));
        }
        anchored
    }

    /// `pages` as text that reflows: each line is a paragraph, with markup
    /// between them, and there are two pages to a part.
    fn reflowed(pages: &[&PageText]) -> LocationMap {
        let mut start = loc(0, 0);
        let on = |(n, page): (usize, &&PageText)| {
            if n % 2 == 0 {
                start = loc(n / 2, 0);
            }
            let mut offset = 0;
            let runs = page.text().split('\n').map(|line| {
                let chars = line.chars().count();
                let run = noido_engine::Run {
                    start,
                    chars,
                    drawn: chars,
                    top: 0.0,
                    bottom: 10.0,
                };
                let placed = (offset, run);
                offset += chars + 1;
                start.char += chars + 2;
                placed
            });
            runs.filter(|(_, run)| run.chars > 0).collect()
        };
        LocationMap::from_placed(pages.iter().enumerate().map(on).collect())
    }

    /// `h` at the same characters of [`reflowed`] pages.
    fn in_flow(h: &Annotation, pages: &[&PageText], map: &LocationMap) -> Annotation {
        let place = |at: Location| {
            let page = pages.get(at.part);
            if page.is_some_and(|page| at.char < page.char_count()) {
                return map.location(at.part, at.char).unwrap();
            }
            // Past the text: as far from the start of the page.
            let start = page.and_then(|_| map.page_start(at.part));
            let start = start.unwrap_or(loc(1000 + at.part, 0));
            loc(start.part, start.char + at.char)
        };
        let after = |at: Location| {
            let last = place(loc(at.part, at.char.saturating_sub(1)));
            loc(last.part, last.char + 1)
        };
        let (start, end) = h.span();
        // The break after a line has no place, so a spot there is after the
        // line's last character.
        let ends_line = |page: &&PageText| {
            let next = page.text().chars().nth(start.char);
            (1..=page.char_count()).contains(&start.char) && matches!(next, None | Some('\n'))
        };
        let (start, end) = if h.is_highlight() {
            (place(start), after(end))
        } else if pages.get(start.part).is_some_and(ends_line) {
            (after(start), after(start))
        } else {
            (place(start), place(start))
        };
        let mut h = h.clone();
        h.set_span(start, end);
        h
    }

    /// A search puts the highlights that aren't in their place on the same
    /// words whether `pages` are fixed or reflow.
    fn finds_as_much_in_a_flow(highlights: &[Annotation], pages: &[&PageText], fill: bool) {
        // There a hyphen that a layout adds isn't in the text, unlike these.
        let mut lines = pages.iter().flat_map(|page| page.text().lines());
        if lines.any(|line| line.ends_with(is_hyphen)) {
            return;
        }
        let map = reflowed(pages);
        if !map.reflows() {
            return;
        }
        let gone = |h: &Annotation| check(h, &fixed(pages), fill) == Ok(Check::Search);
        let search = |items: &mut [Annotation], pages: &dyn Pages| {
            let list = highlights.iter().enumerate();
            let pending = list.filter(|(_, h)| gone(h));
            let pending = pending.map(|(i, _)| (i, items[i].clone())).collect();
            let mut walk = Walk::new(pending, items.len());
            while !walk.is_done(pages) {
                walk.page(pages).unwrap();
            }
            walk.finish(items, pages)
        };
        let mut on_pages = highlights.to_vec();
        let found = search(&mut on_pages, &fixed(pages));
        let mut items: Vec<_> = highlights.iter().map(|h| in_flow(h, pages, &map)).collect();
        let flow = AllPages {
            locations: &map,
            texts: pages,
        };
        assert_eq!(search(&mut items, &flow), found);
        for i in found {
            let expected = in_flow(&on_pages[i], pages, &map);
            assert_eq!(items[i].span(), expected.span(), "{:?}", items[i].quote);
        }
    }

    /// All of `pages` as one.
    fn joined(pages: &[PageText]) -> Joined<'_> {
        Joined::new(pages.iter().enumerate().collect())
    }

    fn text(lines: &[&str]) -> PageText {
        PageText::new(page(lines))
    }

    fn refs(pages: &[PageText]) -> Vec<&PageText> {
        pages.iter().collect()
    }

    fn loc(part: usize, char: usize) -> Location {
        Location { part, char }
    }

    fn plain(start: (usize, usize), end: (usize, usize)) -> Annotation {
        Annotation {
            target: AnnotationTarget::Range {
                start: loc(start.0, start.1),
                end: loc(end.0, end.1),
            },
            colour: Some(HighlightColour::Green),
            note: None,
            quote: None,
            orphaned: false,
            old_place: false,
            record: crate::Record::default(),
        }
    }

    /// A highlight with the quote `pages` give its range.
    fn made(pages: &[PageText], start: (usize, usize), end: (usize, usize)) -> Annotation {
        let (exact, prefix, suffix) = joined(pages).quote(Span { start, end });
        Annotation {
            quote: Some(Quote {
                exact,
                prefix,
                suffix,
            }),
            ..plain(start, end)
        }
    }

    fn quoted(
        start: (usize, usize),
        end: (usize, usize),
        exact: &str,
        prefix: &str,
        suffix: &str,
    ) -> Annotation {
        Annotation {
            quote: Some(Quote {
                exact: exact.into(),
                prefix: prefix.into(),
                suffix: suffix.into(),
            }),
            ..plain(start, end)
        }
    }

    fn span_of(h: &Annotation) -> ((usize, usize), (usize, usize)) {
        {
            let (s, e) = h.span();
            ((s.part, s.char), (e.part, e.char))
        }
    }

    #[test]
    fn unchanged_text_changes_nothing() {
        let pages = [text(&["the cat sat. the cat ran."]), text(&["other"])];
        let items = vec![made(&pages, (0, 13), (0, 20)), made(&pages, (1, 0), (1, 5))];
        let out = anchor(&items, &refs(&pages), true, true);
        assert_eq!(out.items, items);
        assert!(!out.relocated);
    }

    #[test]
    fn fills_a_missing_quote_only_when_asked() {
        let pages = [text(&["the cat sat."])];
        let h = plain((0, 0), (0, 7));
        let out = anchor(std::slice::from_ref(&h), &refs(&pages), true, true);
        let expected = made(&pages, (0, 0), (0, 7)).quote;
        assert_eq!(out.items[0].quote, expected);
        assert_eq!(out.items[0].quote.as_ref().unwrap().exact, "the cat");
        assert!(!out.relocated);
        let out = anchor(&[h], &refs(&pages), false, true);
        assert_eq!(out.items[0].quote, None);
    }

    #[test]
    fn without_relocate_a_moved_highlight_stays() {
        let old = [text(&["the cat"])];
        let h = made(&old, (0, 0), (0, 7));
        let new = [text(&["so the cat"])];
        let out = anchor(std::slice::from_ref(&h), &refs(&new), true, false);
        assert_eq!(out.items, std::slice::from_ref(&h));
        assert!(!out.relocated);
        let gone = [text(&["nothing here."])];
        let orphan = anchor(std::slice::from_ref(&h), &refs(&gone), true, true).items;
        assert!(orphan[0].orphaned);
        let out = anchor(&orphan, &refs(&new), true, false);
        assert_eq!(out.items, orphan);
        assert!(!out.relocated);
    }

    #[test]
    fn follows_text_moved_on_its_page() {
        let old = [text(&["the cat"])];
        let h = made(&old, (0, 0), (0, 7));
        let new = [text(&["so the cat"])];
        let out = anchor(std::slice::from_ref(&h), &refs(&new), false, true);
        assert_eq!(span_of(&out.items[0]), ((0, 3), (0, 10)));
        let quote = out.items[0].quote.as_ref().unwrap();
        assert_eq!(quote.exact, "the cat");
        assert_eq!(quote.prefix, "so ");
        assert_eq!(out.items[0].colour, h.colour);
        assert!(out.relocated);
    }

    #[test]
    fn follows_text_moved_to_another_page() {
        let old = [text(&["beside it the cat"]), text(&["other"])];
        let h = made(&old, (0, 10), (0, 17));
        let new = [text(&["other"]), text(&["beside it the cat"])];
        let out = anchor(&[h], &refs(&new), false, true);
        assert_eq!(span_of(&out.items[0]), ((1, 10), (1, 17)));
        assert!(out.relocated);
    }

    #[test]
    fn deleted_text_orphans_and_comes_back() {
        let old = [text(&["the cat sat."])];
        let h = made(&old, (0, 0), (0, 7));
        let new = [text(&["nothing here."])];
        let out = anchor(std::slice::from_ref(&h), &refs(&new), false, true);
        assert!(out.items[0].orphaned);
        assert_eq!(span_of(&out.items[0]), ((0, 0), (0, 7)));
        assert!(out.relocated);
        let back = anchor(&out.items, &refs(&old), false, true);
        assert_eq!(back.items, [h]);
        assert!(back.relocated);
    }

    #[test]
    fn repeats_resolve_by_context() {
        let pages = [text(&["the cat sat. the cat ran."])];
        let h = quoted((0, 0), (0, 7), "the cat", "the cat sat. ", " ran");
        let out = anchor(&[h], &refs(&pages), false, true);
        assert_eq!(span_of(&out.items[0]), ((0, 13), (0, 20)));
    }

    #[test]
    fn moved_to_next_page_beats_a_repeat_on_the_old_page() {
        let pages = [
            text(&["the cat slept."]),
            text(&["the dog sat. the cat ran."]),
        ];
        let h = quoted((0, 13), (0, 20), "the cat", "the dog sat. ", " ran");
        let out = anchor(&[h], &refs(&pages), false, true);
        assert_eq!(span_of(&out.items[0]), ((1, 13), (1, 20)));
    }

    #[test]
    fn repeat_at_the_old_offset_does_not_hold_it() {
        let pages = [text(&["q. the cat gone. and later. the cat ran."])];
        let h = quoted((0, 3), (0, 10), "the cat", "and later. ", " ran");
        let out = anchor(&[h], &refs(&pages), false, true);
        assert_eq!(span_of(&out.items[0]), ((0, 28), (0, 35)));
        assert!(out.relocated);
    }

    #[test]
    fn now_straddling_a_page_break() {
        let old = [text(&["the cat sat on mat"])];
        let h = made(&old, (0, 4), (0, 11));
        assert_eq!(h.quote.as_ref().unwrap().exact, "cat sat");
        let new = [text(&["the cat"]), text(&["sat on mat"])];
        let out = anchor(&[h], &refs(&new), false, true);
        assert_eq!(span_of(&out.items[0]), ((0, 4), (1, 3)));
    }

    #[test]
    fn across_a_page_break_moves_as_a_whole() {
        let old = [text(&["one two three"]), text(&["four five six"])];
        let h = made(&old, (0, 8), (1, 4));
        assert_eq!(h.quote.as_ref().unwrap().exact, "three four");
        let new = [text(&["zero", "one two three"]), text(&["four five six"])];
        let out = anchor(&[h], &refs(&new), false, true);
        let at = new[0].text().find("three").unwrap();
        assert_eq!(span_of(&out.items[0]), ((0, at), (1, 4)));
    }

    #[test]
    fn long_highlight_over_three_pages_is_found() {
        let old = [
            text(&["head"]),
            text(&["alpha beta gamma"]),
            text(&["delta epsilon zeta"]),
            text(&["eta theta iota"]),
            text(&["tail"]),
        ];
        let gamma = old[1].text().find("gamma").unwrap();
        let h = made(&old, (1, gamma), (3, 3));
        assert_eq!(
            h.quote.as_ref().unwrap().exact,
            "gamma delta epsilon zeta eta"
        );
        let new = [
            text(&["head"]),
            text(&["extra", "alpha beta gamma"]),
            text(&["delta epsilon zeta"]),
            text(&["eta theta iota"]),
            text(&["tail"]),
        ];
        let out = anchor(&[h], &refs(&new), false, true);
        let at = new[1].text().find("gamma").unwrap();
        assert_eq!(span_of(&out.items[0]), ((1, at), (3, 3)));
        assert!(!out.items[0].orphaned);
    }

    #[test]
    fn past_the_last_page_reanchors_or_orphans() {
        let mut old: Vec<PageText> = (0..5).map(|_| text(&["nothing"])).collect();
        old.push(text(&["the cat"]));
        let h = made(&old, (5, 0), (5, 7));
        let new = [
            text(&["nothing"]),
            text(&["nothing nothing nothing nothing the cat"]),
        ];
        let out = anchor(std::slice::from_ref(&h), &refs(&new), false, true);
        assert_eq!(span_of(&out.items[0]), ((1, 32), (1, 39)));
        assert!(!out.items[0].orphaned);
        let gone = [text(&["nothing"]), text(&["nothing"])];
        let out = anchor(&[h], &refs(&gone), false, true);
        assert!(out.items[0].orphaned);
        assert_eq!(span_of(&out.items[0]), ((5, 0), (5, 7)));
    }

    #[test]
    fn equal_context_goes_to_the_nearest_old_start() {
        let pages = [text(&["the cat."]), text(&["x"]), text(&["the cat."])];
        let h = quoted((2, 3), (2, 6), "the cat", "zzz", ".");
        let out = anchor(&[h], &refs(&pages), false, true);
        assert_eq!(span_of(&out.items[0]), ((2, 0), (2, 7)));
    }

    #[test]
    fn past_the_end_counts_as_the_end_of_the_document() {
        let pages = [text(&["the cat."]), text(&["the cat."])];
        let h = quoted((5, 0), (5, 7), "the cat", "zzz", ".");
        let out = anchor(&[h], &refs(&pages), false, true);
        assert_eq!(span_of(&out.items[0]), ((1, 0), (1, 7)));
    }

    #[test]
    fn anchoring_again_is_a_no_op() {
        let old = [text(&["here lies a the cat b"])];
        let h = made(&old, (0, 12), (0, 19));
        let new = [text(&["so here lies a the cat sat"])];
        let first = anchor(std::slice::from_ref(&h), &refs(&new), false, true);
        assert!(first.relocated);
        let quote = first.items[0].quote.as_ref().unwrap();
        assert_eq!(
            (quote.prefix.as_str(), quote.suffix.as_str()),
            ("so here lies a ", " sat")
        );
        let again = anchor(&first.items, &refs(&new), false, true);
        assert_eq!(again.items, first.items);
        assert!(!again.relocated);
        assert_eq!(
            check(&first.items[0], &fixed(&refs(&new)), false),
            Ok(Check::Keep(first.items[0].clone()))
        );
    }

    #[test]
    fn one_side_agreeing_in_full_is_enough_to_move() {
        let old = [text(&["here xx aa the cat bb yy there"])];
        let h = made(&old, (0, 11), (0, 18));
        let prefix_kept = [text(&["more here xx aa the cat zz yy"])];
        let out = anchor(std::slice::from_ref(&h), &refs(&prefix_kept), false, true);
        assert_eq!(span_of(&out.items[0]), ((0, 16), (0, 23)));
        assert!(!out.items[0].orphaned);
        let suffix_kept = [text(&["more qq the cat bb yy there"])];
        let out = anchor(&[h], &refs(&suffix_kept), false, true);
        assert_eq!(span_of(&out.items[0]), ((0, 8), (0, 15)));
        assert!(!out.items[0].orphaned);
    }

    #[test]
    fn neighbours_changed_on_both_sides_orphan() {
        let old = [text(&["xx aa the cat bb yy"])];
        let h = made(&old, (0, 6), (0, 13));
        let new = [text(&["xx qq the cat zz yy"])];
        let out = anchor(std::slice::from_ref(&h), &refs(&new), false, true);
        assert!(out.items[0].orphaned);
        assert_eq!(out.items[0].quote, h.quote);
        assert_eq!(span_of(&out.items[0]), span_of(&h));
        assert!(out.relocated);
    }

    #[test]
    fn an_empty_side_is_not_agreement() {
        let old = [text(&["the cat sat"])];
        let h = made(&old, (0, 0), (0, 7));
        assert_eq!(h.quote.as_ref().unwrap().prefix, "");
        let new = [text(&["so the cat ran"])];
        let out = anchor(&[h], &refs(&new), false, true);
        assert!(out.items[0].orphaned);
    }

    #[test]
    fn the_best_match_must_be_sure_not_just_some_match() {
        // The best match agrees on most of both sides; a weaker one agrees
        // in full on one side only. Neither is taken.
        let h = quoted((0, 0), (0, 7), "the cat", "abcd ", " efgh");
        let pages = [text(&["Xbcd the cat efgX. abcd the cat qqqq"])];
        let out = anchor(&[h], &refs(&pages), false, true);
        assert!(out.items[0].orphaned);
    }

    #[test]
    fn a_deleted_repeat_orphans_rather_than_taking_the_other() {
        let first = "Waves broke on the wall. The keeper counted the ships that passed.";
        let second = "It grew late, so he slept. The keeper counted the ships for the last time.";
        let old = [text(&[first, second])];
        let at = old[0].text().find("The keeper").unwrap();
        let h = made(
            &old,
            (0, at),
            (0, at + "The keeper counted the ships".len()),
        );
        let new = [text(&[second])];
        let out = anchor(std::slice::from_ref(&h), &refs(&new), false, true);
        assert!(out.items[0].orphaned);
        assert_eq!(out.items[0].quote, h.quote);
        let back = anchor(&out.items, &refs(&old), false, true);
        assert_eq!(back.items, [h]);
    }

    #[test]
    fn never_onto_a_span_another_highlight_keeps() {
        let pages = [text(&["aa the cat bb"])];
        let kept = made(&pages, (0, 3), (0, 10));
        let q = kept.quote.clone().unwrap();
        // Same quote, from a passage that is gone.
        let gone = Annotation {
            colour: Some(HighlightColour::Blue),
            note: None,
            ..quoted((0, 40), (0, 47), &q.exact, &q.prefix, &q.suffix)
        };
        let out = anchor(&[gone.clone(), kept.clone()], &refs(&pages), false, true);
        assert!(out.items[0].orphaned);
        assert_eq!(span_of(&out.items[0]), span_of(&gone));
        assert_eq!(out.items[1], kept);
    }

    #[test]
    fn two_moving_onto_one_span_the_better_neighbours_take_it() {
        let pages = [text(&["new aa the cat bb"])];
        let weak = quoted((0, 30), (0, 37), "the cat", "aa ", " zz");
        let strong = quoted((0, 50), (0, 57), "the cat", "aa ", " bb");
        let out = anchor(&[weak, strong], &refs(&pages), false, true);
        assert!(out.items[0].orphaned);
        assert!(!out.items[1].orphaned);
        assert_eq!(span_of(&out.items[1]), ((0, 7), (0, 14)));
        // Equal neighbours: the nearer old start takes it.
        let far = quoted((0, 90), (0, 97), "the cat", "aa ", " bb");
        let near = quoted((0, 20), (0, 27), "the cat", "aa ", " bb");
        let out = anchor(&[far, near], &refs(&pages), false, true);
        assert!(out.items[0].orphaned);
        assert_eq!(span_of(&out.items[1]), ((0, 7), (0, 14)));
    }

    #[test]
    fn identical_passages_one_deleted_lose_nothing() {
        // Text alone can't tell which copy went: the deleted one's highlight
        // stays on the copy that slid into its place, and the other is
        // orphaned. Putting the passage back brings both back.
        let p =
            "The keeper counted the ships that passed in the bay at dawn, and wrote them down. ";
        let both = format!("Intro. {p}{p}Outro.");
        let old = [text(&[&both])];
        let at = both.find("counted").unwrap();
        let second = at + p.len();
        let len = "counted the ships".len();
        let a = made(&old, (0, at), (0, at + len));
        let b = Annotation {
            colour: Some(HighlightColour::Blue),
            note: None,
            ..made(&old, (0, second), (0, second + len))
        };
        let one = format!("Intro. {p}Outro.");
        let new = [text(&[&one])];
        let out = anchor(&[a.clone(), b.clone()], &refs(&new), false, true);
        assert_eq!(out.items[0], a);
        assert!(out.items[1].orphaned);
        assert_eq!(out.items[1].quote, b.quote);
        let back = anchor(&out.items, &refs(&old), false, true);
        assert_eq!(back.items, [a, b]);
    }

    #[test]
    fn a_selection_with_spaces_at_its_edges_stays_and_follows() {
        let old = [text(&["there was a quiet argument on tides"])];
        let h = made(&old, (0, 11), (0, 27));
        let out = anchor(std::slice::from_ref(&h), &refs(&old), false, true);
        assert_eq!(out.items, std::slice::from_ref(&h));
        assert!(!out.relocated);
        let new = [text(&["new words. there was a quiet argument on tides"])];
        let out = anchor(&[h], &refs(&new), false, true);
        assert!(!out.items[0].orphaned);
        assert_eq!(out.items[0].quote.as_ref().unwrap().exact, "quiet argument");
        // It keeps the spaces it was made with, and stays put after that.
        assert_eq!(span_of(&out.items[0]), ((0, 22), (0, 38)));
        let again = anchor(&out.items, &refs(&new), false, true);
        assert_eq!(again.items, out.items);
        assert!(!again.relocated);
    }

    #[test]
    fn edge_spaces_are_kept_on_each_side_alone() {
        let old = [text(&["there was a quiet argument, on tides"])];
        let start_only = made(&old, (0, 11), (0, 26));
        let end_only = made(&old, (0, 6), (0, 11));
        assert_eq!(end_only.quote.as_ref().unwrap().exact, "was a");
        let new = [text(&["new words. there was a quiet argument, on tides"])];
        let out = anchor(&[start_only, end_only], &refs(&new), false, true);
        assert_eq!(span_of(&out.items[0]), ((0, 22), (0, 37)));
        assert_eq!(span_of(&out.items[1]), ((0, 17), (0, 22)));
    }

    #[test]
    fn a_line_break_is_not_taken_in_for_a_space() {
        let old = [text(&["there was a quiet argument on tides"])];
        let h = made(&old, (0, 11), (0, 27));
        let new = [text(&["new words. there was a", "quiet argument on tides"])];
        let out = anchor(&[h], &refs(&new), false, true);
        let q = new[0].text().find("quiet").unwrap();
        assert_eq!(span_of(&out.items[0]), ((0, q), (0, q + 15)));
    }

    #[test]
    fn a_double_space_at_the_edge_stays_put_after_a_move() {
        let old = [text(&["there was a  quiet argument  on tides"])];
        let h = made(&old, (0, 12), (0, 28));
        let new = [text(&["new words. there was a  quiet argument  on tides"])];
        let out = anchor(&[h], &refs(&new), false, true);
        assert!(!out.items[0].orphaned);
        let again = anchor(&out.items, &refs(&new), false, true);
        assert_eq!(again.items, out.items);
        assert!(!again.relocated);
    }

    #[test]
    fn never_inside_a_span_another_highlight_keeps() {
        let pages = [text(&["new words. there was a quiet argument on tides"])];
        let kept = made(&pages, (0, 22), (0, 38));
        let other = quoted(
            (0, 60),
            (0, 74),
            "quiet argument",
            "there was a",
            "on tides",
        );
        let out = anchor(&[kept.clone(), other], &refs(&pages), false, true);
        assert_eq!(out.items[0], kept);
        assert!(out.items[1].orphaned);
    }

    /// Without a quote its place is where it was in other text: nothing says
    /// that it covers what is there now.
    #[test]
    fn an_old_place_holds_nothing() {
        let old = [text(&["the cat sat"])];
        let cat = made(&old, (0, 0), (0, 7));
        let new = [text(&["so the cat sat"])];
        for old_place in [true, false] {
            let wide = Annotation {
                old_place,
                ..plain((0, 0), (0, 14))
            };
            let out = anchor(&[wide.clone(), cat.clone()], &refs(&new), false, true);
            assert_eq!(out.items[0], wide);
            assert_eq!(out.items[1].orphaned, !old_place, "{old_place}");
            if old_place {
                assert_eq!(span_of(&out.items[1]), ((0, 3), (0, 10)));
            }
        }
    }

    #[test]
    fn a_selection_without_edge_spaces_does_not_gain_them() {
        let old = [text(&["there was a quiet argument on tides"])];
        let h = made(&old, (0, 12), (0, 26));
        let new = [text(&["new words. there was a quiet argument on tides"])];
        let out = anchor(&[h], &refs(&new), false, true);
        assert_eq!(span_of(&out.items[0]), ((0, 23), (0, 37)));
    }

    #[test]
    fn a_quote_saved_without_its_edge_spaces_still_holds() {
        let pages = [text(&["there was a quiet argument on tides"])];
        let h = quoted(
            (0, 11),
            (0, 27),
            "quiet argument",
            "there was a",
            "on tides",
        );
        let out = anchor(std::slice::from_ref(&h), &refs(&pages), false, true);
        assert_eq!(out.items, [h]);
        assert!(!out.relocated);
    }

    #[test]
    fn two_highlights_on_one_span_move_together() {
        let old = [text(&["aa the cat bb"])];
        let a = made(&old, (0, 3), (0, 10));
        let b = Annotation {
            colour: Some(HighlightColour::Blue),
            note: None,
            ..a.clone()
        };
        let new = [text(&["more aa the cat bb"])];
        let out = anchor(&[a, b], &refs(&new), false, true);
        for h in &out.items {
            assert!(!h.orphaned);
            assert_eq!(span_of(h), ((0, 8), (0, 15)));
        }
        let again = anchor(&out.items, &refs(&new), false, true);
        assert_eq!(again.items, out.items);
        assert!(!again.relocated);
    }

    #[test]
    fn a_highlight_on_a_broken_words_second_fragment_holds_in_place() {
        let pages = [text(&["the magis-", "trates ruled"]), text(&["other"])];
        let start = pages[0].text().find("trates").unwrap();
        let h = made(&pages, (0, start), (0, start + 6));
        let pages_read = refs(&pages);
        let checked = check(&h, &fixed(&pages_read), false);
        assert!(matches!(checked, Ok(Check::Keep(_))));
        WALKED.with(|c| c.set(0));
        let out = anchor(std::slice::from_ref(&h), &refs(&pages), false, true);
        assert_eq!(out.items, [h]);
        assert!(!out.relocated);
        assert_eq!(WALKED.with(|c| c.get()), 0, "it searched");
    }

    #[test]
    fn short_quote_many_times() {
        let line = "a a a a a a a a a a";
        let mut pages: Vec<PageText> = (0..300).map(|_| text(&[line; 5])).collect();
        pages[150] = text(&["a a a a a a a x a a a"]);
        let h = quoted((3, 0), (3, 1), "a", "a a a a a a a x ", " a a");
        WALKED.with(|c| c.set(0));
        let out = anchor(&[h], &refs(&pages), false, true);
        assert_eq!(span_of(&out.items[0]), ((150, 16), (150, 17)));
        // Each page joins a window of at most three pages, so a walk
        // that stays linear reads at most three times the document's
        // text, whatever its pages hold; six allows for the edges. A
        // window that grows with the document reads it once per page, a
        // few hundred times more.
        let walked = WALKED.with(|c| c.get());
        let total = pages.iter().map(|p| p.char_count()).sum::<usize>();
        assert!(
            walked < 6 * total,
            "walked {walked} characters over a document of {total}"
        );
    }

    /// A note at the gap before (`part`, `char`).
    fn spot_at(part: usize, char: usize) -> Annotation {
        Annotation::spot(loc(part, char), crate::Note::new("n"))
    }

    /// A note at the gap, with the quote `pages` give it there.
    fn spot_made(pages: &[PageText], part: usize, char: usize) -> Annotation {
        let at = (part, char);
        let (exact, prefix, suffix) = joined(pages).quote(Span { start: at, end: at });
        Annotation {
            quote: Some(Quote {
                exact,
                prefix,
                suffix,
            }),
            ..spot_at(part, char)
        }
    }

    #[test]
    fn a_spot_where_it_was_is_kept() {
        let pages = [text(&["the cat sat"])];
        let out = anchor(&[spot_at(0, 7)], &refs(&pages), true, true);
        let kept = &out.items[0];
        assert_eq!(span_of(kept), ((0, 7), (0, 7)));
        let quote = kept.quote.as_ref().unwrap();
        assert_eq!(
            (
                quote.exact.as_str(),
                quote.prefix.as_str(),
                quote.suffix.as_str()
            ),
            ("", "the cat", " sat")
        );
        assert!(!out.relocated);
        let again = anchor(&out.items, &refs(&pages), true, true);
        assert_eq!(again.items, out.items);
    }

    #[test]
    fn a_spot_follows_its_text() {
        let old = [text(&["the cat sat"])];
        let s = spot_made(&old, 0, 7);
        let new = [text(&["a big dog and the cat sat"])];
        let out = anchor(&[s], &refs(&new), true, true);
        assert!(!out.items[0].orphaned);
        assert_eq!(span_of(&out.items[0]), ((0, 21), (0, 21)));
        assert!(out.relocated);
    }

    #[test]
    fn a_spot_at_the_start_follows_its_suffix() {
        let old = [text(&["the cat sat"])];
        let s = spot_made(&old, 0, 0);
        assert_eq!(s.quote.as_ref().unwrap().prefix, "");
        let new = [text(&["new words", "the cat sat"])];
        let out = anchor(&[s], &refs(&new), true, true);
        assert!(!out.items[0].orphaned);
        let (at, _) = out.items[0].span();
        let after = joined(&new).quote(Span {
            start: (at.part, at.char),
            end: (at.part, at.char),
        });
        assert!(after.2.starts_with("the cat"), "{after:?}");
    }

    /// Of a page that could not be read there is nothing to compare: what is
    /// on the others decides, up to where it begins.
    #[test]
    fn what_stands_beside_a_page_without_text() {
        let line = "in the garden the cat sat by the door of the old red house";
        let old = [text(&["we see"]), text(&[line]), text(&["all day"])];
        let (h, s) = (made(&old, (1, 14), (1, 21)), spot_made(&old, 1, 14));
        let start = made(&old, (1, 0), (1, 13));
        let end = spot_made(&old, 1, 58);
        // The text around it goes on past the page on one side only.
        let short = [
            ("in the garden the cat", true),
            ("on the garden the cat", false),
        ];
        let long = [
            ("sat by the door of the old red house", true),
            ("ran", false),
        ];
        for ((before, left), (after, right)) in short.into_iter().flat_map(|a| long.map(|b| (a, b)))
        {
            let line = format!("{before} {after}");
            // The page before it, or the one after it, or both.
            for (first, last) in [("", "all day"), ("we see", ""), ("", "")] {
                let new = [text(&[first]), text(&[&line]), text(&[last])];
                let window = joined(&new);
                let unread = (first.is_empty(), last.is_empty());
                let case = format!("{line}, {unread:?}");
                let stand = |h: &Annotation| stands(h, &window, unread);
                assert_eq!(stand(&h), left && right, "{case}");
                assert_eq!(stand(&s), left && right, "{case}");
                if unread.0 {
                    assert_eq!(stand(&start), left && right, "{case}");
                }
            }
        }
        // All there is of a side is on the page that wasn't read.
        for (line, stand) in [
            (line, true),
            (
                "in the garden the cat sat by the door of the old red horse",
                false,
            ),
        ] {
            let new = [text(&["we see"]), text(&[line]), text(&[""])];
            let window = joined(&new);
            assert_eq!(stands(&end, &window, (false, true)), stand, "{line}");
        }
        // With nothing on either side to go by, a spot doesn't stand.
        let blank = [text(&[""]), text(&[""]), text(&[""])];
        let window = joined(&blank);
        let lone = Annotation {
            quote: s.quote.clone(),
            ..spot_at(1, 0)
        };
        assert!(!stands(&lone, &window, (true, true)));
    }

    #[test]
    fn a_spot_whose_text_went_is_orphaned() {
        let old = [text(&["the cat sat"])];
        let s = spot_made(&old, 0, 7);
        let new = [text(&["nothing alike"])];
        let out = anchor(std::slice::from_ref(&s), &refs(&new), true, true);
        assert!(out.items[0].orphaned);
        assert_eq!(out.items[0].span(), s.span());
        assert_eq!(out.items[0].quote, s.quote);
    }

    #[test]
    fn a_spot_inside_a_kept_highlight_still_moves() {
        let old = [text(&["the cat sat"])];
        let h = made(&old, (0, 0), (0, 11));
        let s = spot_made(&old, 0, 7);
        let new = [text(&["so the cat sat"])];
        let out = anchor(&[h, s], &refs(&new), true, true);
        assert!(!out.items[0].orphaned);
        assert!(!out.items[1].orphaned);
        assert_eq!(span_of(&out.items[1]), ((0, 10), (0, 10)));
    }

    #[test]
    fn a_spot_after_a_space_stays_after_it() {
        let old = [text(&["the cat sat"])];
        let s = spot_made(&old, 0, 8);
        let new = [text(&["so the cat sat"])];
        let out = anchor(&[s], &refs(&new), true, true);
        assert!(!out.items[0].orphaned);
        assert_eq!(span_of(&out.items[0]), ((0, 11), (0, 11)));
        let again = anchor(&out.items, &refs(&new), true, true);
        assert_eq!(again.items, out.items, "found where it was next time");
    }

    const PILOTS: &str = "The pilots were right and the tables were wrong.";
    /// 20 letters and digits: the least that counts as long.
    const TWENTY: &str = "abcdefghi, klmnopqrst 7";

    /// Where the highlight on the first `exact` in `old` is in `new`: the
    /// text it has there, or `None` if it is orphaned.
    fn after(old: &[PageText], new: &[PageText], exact: &str) -> Option<String> {
        let (page, byte) = old
            .iter()
            .enumerate()
            .find_map(|(i, p)| Some((i, p.text().find(exact)?)))
            .expect("the old text has it");
        let at = old[page].text()[..byte].chars().count();
        let h = made(old, (page, at), (page, at + exact.chars().count()));
        let out = anchor(std::slice::from_ref(&h), &refs(new), false, true);
        let item = &out.items[0];
        if item.orphaned {
            assert_eq!((item.span(), &item.quote), (h.span(), &h.quote));
            return None;
        }
        assert_eq!(anchor(&out.items, &refs(new), false, true).items, out.items);
        joined(new).text_at(item.text_span())
    }

    /// The few letters before a highlight near the start of the text, or after
    /// one near the end, are beside other words too.
    #[test]
    fn few_letters_beside_it_count_only_at_the_edge_of_the_text() {
        let old = [text(&[
            "The cat is black and sleeps.",
            "In spring all is well.",
        ])];
        let cat = |new: &[&str]| after(&old, &[text(new)], "cat");
        let other = "Then came the cat of my aunt.";
        assert_eq!(cat(&["In spring all is well.", other]), None);
        // The text starts there, or there is enough on the other side.
        assert!(cat(&["", " The cat of my aunt.", other]).is_some());
        assert!(
            cat(&[
                other,
                "Now the cat is black and sleeps.",
                "In spring all is well."
            ])
            .is_some()
        );
        let old = [text(&["Read this.", "Things to do: all done."])];
        let done = |new: &[&str]| after(&old, &[text(&["A page."]), text(new)], "done");
        assert_eq!(done(&["I was done. Then more came."]), None);
        assert!(done(&["I was done."]).is_some());
        assert!(done(&["Read this.", "Things to do: all done?"]).is_some());
    }

    /// As in a table of contents: the neighbours go on, with few letters.
    #[test]
    fn a_row_of_dots_beside_it_agrees_as_a_whole() {
        let dots = ". ".repeat(20);
        let line = |title: &str, page: &str| format!("{dots}{title} {dots}{page}");
        let old = [text(&[&line("Needles", "4")])];
        let new = [text(&["A page."]), text(&[&line("Needles", "5")])];
        assert_eq!(after(&old, &new, "Needles").as_deref(), Some("Needles"));
    }

    /// Its words are found once, so a short title beside it is enough.
    #[test]
    fn a_long_quote_found_once_moves_with_the_few_letters_beside_it() {
        let old = [text(&["To do", PILOTS, "zz old"])];
        let new = [text(&["A page."]), text(&["To do", PILOTS, "qq new"])];
        assert_eq!(after(&old, &new, PILOTS).as_deref(), Some(PILOTS));
        let twice = [
            text(&["A page.", "To do", PILOTS]),
            text(&["qq", PILOTS, "x"]),
        ];
        assert_eq!(after(&old, &twice, PILOTS), None);
    }

    /// While a page can't be read, there is no telling whether the text
    /// starts after it.
    #[test]
    fn the_text_does_not_start_at_a_page_that_cannot_be_read() {
        let old = [text(&["The cat."])];
        let new = [text(&["?"]), text(&["The cat."]), text(&["More."])];
        let new = refs(&new);
        let h = made(&old, (0, 4), (0, 7));
        for unread in [None, Some(0)] {
            let pages = Broken {
                pages: fixed(&new[usize::from(unread.is_none())..]),
                unread,
            };
            let mut items = [Annotation {
                orphaned: true,
                ..h.clone()
            }];
            let mut walk = Walk::new(vec![(0, items[0].clone())], 1);
            while !walk.is_done(&pages) {
                walk.page(&pages).unwrap();
            }
            walk.finish(&mut items, &pages);
            assert_eq!(items[0].orphaned, unread.is_some());
        }
    }

    /// The text before and after a note in `new` that was at the character `at`
    /// of `old`, or `None` if it is hidden.
    fn note_after(old: &[&str], at: usize, new: &[&[&str]]) -> Option<(String, String)> {
        let old = [text(old)];
        let new: Vec<PageText> = new.iter().map(|lines| text(lines)).collect();
        let out = anchor(&[spot_made(&old, 0, at)], &refs(&new), false, true);
        let found = &out.items[0];
        assert_eq!(
            anchor(&out.items, &refs(&new), false, true).items,
            out.items
        );
        let quote = found.quote.clone().unwrap();
        (!found.orphaned).then_some((quote.prefix, quote.suffix))
    }

    #[test]
    fn a_note_near_the_start_is_found_by_the_text_after_it_too() {
        let milk = "Buy the milk today and the bread.";
        let old = ["To do", milk, "Things we have to do later: paint."];
        let on = |at, new: &[&[&str]]| {
            let (before, after) = note_after(&old, at, new)?;
            let (_, before) = before.rsplit_once('.').unwrap_or(("", &before));
            Some((before.to_owned(), after[..4].to_owned()))
        };
        let goes = |before: &str, after: &str| Some((before.to_owned(), after.to_owned()));
        // The title has another name, on the page or on one before it.
        let renamed: [&[&[&str]]; 2] = [
            &[&["Tasks of today", milk, old[2]]],
            &[&["Tasks of today"], &[milk, old[2]]],
        ];
        for new in renamed {
            assert_eq!(on(6, new), goes("Tasks of today ", "Buy "));
            assert_eq!(on(5, new), goes("Tasks of today", " Buy"));
        }
        // Both are gone, though the title's words are there.
        assert_eq!(on(6, &[&["Plan", "We have to do it. No more."]]), None);
        assert_eq!(on(6, &[&["Plan", old[2]]]), None);
    }

    #[test]
    fn a_quote_found_once_moves_though_the_page_number_beside_it_changed() {
        let old = [
            text(&["so the needle lags by its usual delay.", "4"]),
            text(&[
                "4. Conclusion",
                PILOTS,
                "A correction that lives only in a pilot's head is lost.",
            ]),
        ];
        let new = [
            text(&["A page that was added in front.", "4"]),
            text(&["so the needle lags by its usual delay.", "5"]),
            text(&[
                "4. Conclusion",
                PILOTS,
                "Nobody had asked them. A correction that lives only in",
            ]),
        ];
        assert_eq!(after(&old, &new, PILOTS).as_deref(), Some(PILOTS));
    }

    #[test]
    fn a_quote_found_once_needs_enough_neighbours_on_either_side_alone() {
        // Eight letters and digits agree, or seven.
        for (beside, moves) in [("ab, cdefg 7", true), ("ab, cdef 7", false)] {
            let old = [text(&[&format!("old {beside} {PILOTS} zz old")])];
            let new = [text(&[&format!("new {beside} {PILOTS} qq new")])];
            assert_eq!(after(&old, &new, PILOTS).is_some(), moves, "{beside}");
            let old = [text(&[&format!("old zz {PILOTS} {beside} old")])];
            let new = [text(&[&format!("new qq {PILOTS} {beside} new")])];
            assert_eq!(after(&old, &new, PILOTS).is_some(), moves, "{beside}");
        }
        // The two sides aren't added up.
        let old = [text(&[&format!("old abcdefg {PILOTS} abcdefg old")])];
        let new = [text(&[&format!("new abcdefg {PILOTS} abcdefg new")])];
        assert_eq!(after(&old, &new, PILOTS), None);
        // Nor does what agrees past a difference count.
        let old = [text(&[&format!("old abcdefgh 4 {PILOTS} zz old")])];
        let new = [text(&[&format!("new abcdefgh 5 {PILOTS} qq new")])];
        assert_eq!(after(&old, &new, PILOTS), None);
    }

    #[test]
    fn a_short_quote_found_once_needs_a_side_in_full() {
        let nineteen = &TWENTY[1..];
        for (exact, moves) in [(TWENTY, true), (nineteen, false)] {
            let old = [text(&[&format!("old Conclusion {exact} zz old")])];
            let new = [text(&[&format!("new Conclusion {exact} qq new")])];
            assert_eq!(after(&old, &new, exact).is_some(), moves, "{exact}");
        }
    }

    #[test]
    fn a_long_quote_found_twice_needs_a_side_in_full() {
        let old = [text(&[&format!("old Conclusion {PILOTS} zz old")])];
        let first = format!("new Conclusion {PILOTS} qq new");
        // The other one has no neighbours in common, or is in other case.
        for other in [PILOTS.to_owned(), PILOTS.to_uppercase()] {
            for pages in [
                vec![text(&[&first]), text(&["a page"]), text(&[&other])],
                vec![text(&[&other]), text(&["a page"]), text(&[&first])],
                vec![text(&[&format!("{first} {other}")])],
            ] {
                assert_eq!(after(&old, &pages, PILOTS), None);
            }
        }
        // It runs over a page break.
        let (head, tail) = PILOTS.split_at(22);
        let pages = [text(&[&first]), text(&[head]), text(&[tail])];
        assert_eq!(after(&old, &pages, PILOTS), None);
    }

    #[test]
    fn matches_that_overlap_are_more_than_one() {
        let ha = |n: usize| vec!["ha"; n].join(" ");
        let old = [text(&[&format!("old Conclusion {} zz old", ha(10))])];
        for (n, moves) in [(10, true), (11, false)] {
            let line = format!("new Conclusion {} qq new", ha(n));
            let new = [text(&[&line])];
            assert_eq!(after(&old, &new, &ha(10)).is_some(), moves, "{n}");
        }
    }

    #[test]
    fn a_quote_found_once_over_a_page_break_moves() {
        let old = [text(&["old Conclusion", PILOTS, "zz old"])];
        let (head, tail) = PILOTS.split_at(22);
        let new = [
            text(&["a page"]),
            text(&["new Conclusion", head]),
            text(&[tail, "qq new"]),
        ];
        assert_eq!(after(&old, &new, PILOTS).as_deref(), Some(PILOTS));
    }

    #[test]
    fn a_quote_found_once_beside_unread_pages_needs_both_sides_in_full() {
        let pages = [
            text(&[&format!("new Conclusion {PILOTS} qq new")]),
            text(&["more"]),
        ];
        let h = quoted((0, 90), (0, 138), PILOTS, "old Conclusion ", " zz old");
        for unread in [None, Some(1)] {
            let pages = refs(&pages);
            let pages = Broken {
                pages: fixed(&pages),
                unread,
            };
            let mut walk = Walk::new(vec![(0, h.clone())], 1);
            while !walk.is_done(&pages) {
                walk.page(&pages).unwrap();
            }
            assert_eq!(walk.nowhere().count(), 0);
            let mut items = [h.clone()];
            assert_eq!(walk.finish(&mut items, &pages).is_empty(), unread.is_some());
            assert_eq!(items[0].orphaned, unread.is_some());
        }
    }

    #[test]
    fn a_sure_match_goes_before_one_only_found_once() {
        let pages = [text(&[&format!("new 4. Conclusion {PILOTS} qq new")])];
        let at = pages[0].text().find("The").unwrap();
        // More of its neighbours agree, and it is nearer and first.
        let once = quoted((0, 20), (0, 68), PILOTS, "old 4. Conclusion ", " zz");
        let sure = quoted((0, 90), (0, 138), PILOTS, "Conclusion ", " zz");
        let twin = Annotation {
            colour: Some(HighlightColour::Blue),
            ..once.clone()
        };
        let list = [once.clone(), twin.clone(), sure];
        let out = anchor(&list, &refs(&pages), false, true).items;
        assert_eq!(
            out.iter().map(|h| h.orphaned).collect::<Vec<_>>(),
            [true, true, false]
        );
        assert_eq!(span_of(&out[2]).0, (0, at));
        // On their own the twins move together, and none onto a kept one.
        let out = anchor(&list[..2], &refs(&pages), false, true).items;
        for h in &out {
            assert!(!h.orphaned);
            assert_eq!(span_of(h).0, (0, at));
        }
        let kept = made(&pages, (0, at), (0, at + PILOTS.len()));
        let out = anchor(&[once, kept.clone()], &refs(&pages), false, true).items;
        assert!(out[0].orphaned);
        assert_eq!(out[1], kept);
    }

    /// One that lost its place to another isn't nowhere: it may be free later.
    #[test]
    fn only_what_no_rule_takes_is_nowhere() {
        let pages = [text(&[&format!("new Conclusion {PILOTS} qq new")])];
        let once = quoted((0, 90), (0, 138), PILOTS, "old Conclusion ", " zz old");
        let other = quoted((0, 90), (0, 138), PILOTS, "old Introduction ", " zz old");
        let mut walk = Walk::new(vec![(0, once), (1, other.clone())], 2);
        walk.page(&fixed(&refs(&pages))).unwrap();
        assert_eq!(walk.nowhere().collect::<Vec<_>>(), [&other]);
    }

    #[test]
    fn an_orphan_found_once_comes_back() {
        let pages = [text(&[&format!("new Conclusion {PILOTS} qq new")])];
        let mut h = quoted((3, 0), (3, 48), PILOTS, "old Conclusion ", " zz old");
        h.orphaned = true;
        let out = anchor(&[h], &refs(&pages), false, true);
        assert!(out.relocated);
        assert!(!out.items[0].orphaned);
        assert_eq!(span_of(&out.items[0]), ((0, 15), (0, 63)));
    }

    /// The highlighted copy is still there, but not word for word, so the
    /// quote is found once: at another copy, with the same words before it.
    #[test]
    fn a_quote_does_not_move_from_a_copy_that_half_agrees() {
        const REALS: &str = "Every bounded sequence of reals has a convergent subsequence.";
        const KNOWN: &str = "this is a well-known result about bounded sequences";
        const HEADING: &str = "A survey of methods for measuring\nthe drift of magnetic needles";
        let theorem = format!("Theorem 3.1. {REALS}");
        let appendix = [
            "We restate the claim.",
            &theorem,
            "Proof. Halve the interval.",
        ];
        let known = format!("To begin with we note that {KNOWN}. More follows here.");
        let conclusion = format!("In conclusion we note that {KNOWN}, as promised.");
        let contents = [
            "Chapter three",
            "A survey of methods for measuring the drift of magnetic needles",
            "12",
        ];
        type Lines<'a> = Vec<Vec<&'a str>>;
        let cases: [(&str, &str, Lines, Lines); 5] = [
            (
                "cut by a page number",
                REALS,
                vec![
                    vec!["That settles it.", &theorem, "The proof is below."],
                    appendix.to_vec(),
                ],
                vec![
                    vec![
                        "That settles it.",
                        "Theorem 3.1. Every bounded sequence of",
                        "7",
                    ],
                    vec!["reals has a convergent subsequence.", "The proof is below."],
                    appendix.to_vec(),
                ],
            ),
            (
                "broken at its own hyphen",
                KNOWN,
                vec![vec![&known], vec![&conclusion]],
                vec![
                    vec![
                        "To begin with we do note that this is a well-",
                        "known result about bounded sequences. And so on.",
                    ],
                    vec![&conclusion],
                ],
            ),
            (
                "one word edited",
                KNOWN,
                vec![vec![&known], vec![&conclusion]],
                vec![
                    vec![
                        "To begin with we note that",
                        "this is a well-known result about all bounded sequences. More.",
                    ],
                    vec![&conclusion],
                ],
            ),
            (
                "one word edited, and the other half over a page break",
                KNOWN,
                vec![vec![&known], vec![&conclusion]],
                vec![
                    vec!["To begin with we note that this is a"],
                    vec!["well-known result about all bounded sequences. More."],
                    vec![&conclusion],
                ],
            ),
            (
                "a heading's first line edited, and the contents in front",
                HEADING,
                vec![
                    contents.to_vec(),
                    vec![
                        "Chapter three",
                        "A survey of methods for measuring",
                        "the drift of magnetic needles",
                        "Needles drift.",
                    ],
                ],
                vec![
                    contents.to_vec(),
                    vec![
                        "Chapter three",
                        "A survey of ways of measuring",
                        "the drift of magnetic needles",
                        "Needles drift.",
                    ],
                ],
            ),
        ];
        let pages = |p: &Lines| p.iter().map(|lines| text(lines)).collect::<Vec<_>>();
        let moved: Vec<_> = cases
            .iter()
            .filter(|(_, exact, old, new)| after(&pages(old), &pages(new), exact).is_some())
            .map(|(name, ..)| name)
            .collect();
        assert!(moved.is_empty(), "{moved:#?}");
    }

    /// Without spaces near its middle a quote is cut there all the same, and
    /// not at a space near its end, whose short piece is anywhere.
    #[test]
    fn a_quote_without_spaces_has_halves_too() {
        let chinese = "天地玄黃宇宙洪荒日月盈昃辰宿列張寒來暑往秋收冬藏";
        let code = "x reading.calibrated_needle_offset(first,second)";
        let beside = "閏餘成歲律呂調陽";
        for (exact, edited) in [
            (chinese, chinese.replace('藏', "臧")),
            (chinese, chinese.replace('地', "土")),
            (code, code.replace("second", "third")),
        ] {
            let old = [text(&[&format!("old {beside} {exact} zz old")])];
            let copy = format!("new {beside} {exact} qq x new");
            let with = |first: &str| after(&old, &[text(&[first]), text(&[&copy])], exact);
            assert_eq!(with("x marks a page").as_deref(), Some(exact));
            assert_eq!(with(&edited), None, "{edited}");
        }
    }

    #[test]
    fn a_quote_is_cut_at_the_space_nearest_its_middle() {
        for (quote, first) in [
            (
                "this is a well-known result about sequences",
                "this is a well-known",
            ),
            // By letters: the dots don't count.
            ("the drift of needles . . . . . . . . . . . .", "the drift"),
            // A quarter on one side is enough, and less is not.
            ("abcde fghijklmnopqrst", "abcde"),
            ("abcd efghijklmnopqrst", "abcd efghij"),
            ("天地玄黃宇宙洪荒", "天地玄黃"),
        ] {
            let folded = folded_prefix(quote);
            let (a, b) = halves(&folded);
            assert_eq!(a.iter().collect::<String>(), first);
            assert_eq!([a, b].concat(), folded);
        }
    }

    /// The halves inside the place itself are no other copy, whichever of
    /// its pages they begin on.
    #[test]
    fn a_quote_found_once_moves_wherever_a_page_break_cuts_it() {
        let old = [text(&["usual delay. 4", "4. Conclusion", PILOTS, "zz old"])];
        for (cut, _) in PILOTS.match_indices(' ') {
            let (head, tail) = PILOTS.split_at(cut);
            let new = [
                text(&["A page that was added in front."]),
                text(&["usual delay. 5", "4. Conclusion", head]),
                text(&[tail.trim(), "Nobody had asked them."]),
            ];
            let moved = after(&old, &new, PILOTS);
            assert_eq!(moved.as_deref(), Some(PILOTS), "{head}");
        }
    }

    /// Folding takes a syllable apart into two or three letters.
    #[test]
    fn a_korean_syllable_is_one_letter() {
        // 11 syllables, and 20.
        let short = "연구 결과의 요약과 결론들";
        let long = "나침반 바늘은 북쪽을 가리키며 천천히 흔들렸다";
        // 3 syllables beside it, and 8.
        let (few, enough) = ("의 문장", "앞에 있는 같은 문장");
        for (exact, beside, moves) in [
            (short, enough, false),
            (long, few, false),
            (long, enough, true),
        ] {
            let old = [text(&[&format!("old {beside} {exact} zz old")])];
            let new = [text(&[&format!("new {beside} {exact} qq new")])];
            let moved = after(&old, &new, exact).is_some();
            assert_eq!(moved, moves, "{beside} {exact}");
        }
    }

    /// A highlight made over text on one page, which is then on several.
    #[test]
    fn a_sentence_over_a_page_with_only_a_figure_is_found() {
        let old = [text(&["zz old", PILOTS, "A correction."])];
        let new = [
            text(&["a page"]),
            text(&["zz new The pilots were right"]),
            text(&[""]),
            text(&["  "]),
            text(&["and the tables were wrong. A correction."]),
        ];
        assert_eq!(after(&old, &new, PILOTS).as_deref(), Some(PILOTS));
        // It is as much there as another copy, so it isn't found once.
        let mut copied = Vec::from(new);
        copied.push(text(&["A correction.", PILOTS]));
        assert_eq!(after(&old, &copied, PILOTS).as_deref(), Some(PILOTS));
        copied[1] = text(&["qq new The pilots were right"]);
        copied[4] = text(&["and the tables were wrong. And so on."]);
        assert_eq!(after(&old, &copied, PILOTS), None);
        // Also when it is short, and over many short pages.
        let old = [text(&["zz old one two three four, and so on."])];
        let new = [
            "a page",
            "zz new one",
            "two",
            "",
            "three",
            "four, and",
            "so on.",
        ];
        let new = new.map(|line| text(&[line]));
        let found = after(&old, &new, "one two three four");
        assert_eq!(found.as_deref(), Some("one two three four"));
    }

    #[test]
    fn neighbours_beyond_a_short_page_count() {
        let old = [text(&["see the old harbour wall cat sat on it all day"])];
        let new = [
            text(&["a page"]),
            text(&["see the old harbour"]),
            text(&["wall"]),
            text(&["cat ran home"]),
        ];
        assert_eq!(after(&old, &new, "cat").as_deref(), Some("cat"));
        let new = [
            text(&["his cat"]),
            text(&["sat"]),
            text(&["on it"]),
            text(&["all day"]),
        ];
        assert_eq!(after(&old, &new, "cat").as_deref(), Some("cat"));
    }

    /// The new quote is read with as much text as the next check has.
    #[test]
    fn what_did_not_move_beside_a_short_page_is_not_searched_for() {
        let old = [text(&["we see the old harbour wall and the cat sat on it"])];
        let new = [
            text(&["we see the old harbour"]),
            text(&["wall and"]),
            text(&["the cat"]),
            text(&["sat"]),
            text(&["on it"]),
        ];
        let at = old[0].text().find("cat").unwrap();
        let h = made(&old, (0, at), (0, at + 3));
        let moved = anchor(&[h], &refs(&new), false, true).items;
        assert_eq!(span_of(&moved[0]), ((2, 4), (2, 7)));
        let quote = moved[0].quote.as_ref().unwrap();
        assert_eq!(quote.prefix, "ee the old harbour wall and the ");
        assert_eq!(quote.suffix, " sat on it");
        WALKED.with(|c| c.set(0));
        assert_eq!(anchor(&moved, &refs(&new), false, true).items, moved);
        assert_eq!(WALKED.with(|c| c.get()), 0, "it searched");
    }

    /// Pages of short lines, of which many end in a broken word.
    fn broken_lines(numbers: &mut Numbers) -> Vec<PageText> {
        let word = |numbers: &mut Numbers| -> String {
            let letters = 1 + numbers.below(7);
            let letter = |_| char::from(b'a' + numbers.below(26) as u8);
            (0..letters).map(letter).collect()
        };
        let line = |numbers: &mut Numbers| {
            let words: Vec<_> = (0..1 + numbers.below(3)).map(|_| word(numbers)).collect();
            let end = ["-", "- ", "\u{ad}", "\u{ff9e}", "", ""][numbers.below(6)];
            words.join(" ") + end
        };
        let page = |numbers: &mut Numbers| {
            let lines: Vec<_> = (0..numbers.below(8)).map(|_| line(numbers)).collect();
            text(&lines.iter().map(String::as_str).collect::<Vec<_>>())
        };
        (0..2 + numbers.below(6)).map(|_| page(numbers)).collect()
    }

    /// The pages that are read around a highlight are enough for its quote,
    /// and for the next check.
    #[test]
    fn a_quote_is_as_long_as_with_all_of_the_text() {
        let numbers = &mut Numbers(20_261_230);
        let (mut compared, mut kept) = (0, 0);
        for _ in 0..3000 {
            let texts = broken_lines(numbers);
            let page = numbers.below(texts.len());
            let chars = texts[page].char_count();
            if chars == 0 {
                continue;
            }
            let start = numbers.below(chars);
            let end = start + 1 + numbers.below(chars - start);
            let mut h = plain((page, start), (page, end));
            let with_text = texts.iter().enumerate().filter(|(_, t)| t.char_count() > 0);
            let all = Joined::new(with_text.collect());
            let lines = || texts.iter().map(PageText::text).collect::<Vec<_>>();
            h.quote = quote_in(&h, &all);
            assert_eq!(
                read_quote(&h, &fixed(&refs(&texts))),
                Ok(h.quote.clone()),
                "{:?}",
                lines()
            );
            compared += 1;
            let q = h.quote.as_ref().unwrap();
            let (prefix, suffix) = (folded_prefix(&q.prefix), folded_suffix(&q.suffix));
            // Not where the highlight or a neighbour ends within a word.
            if all.agreement(h.text_span(), &prefix, &suffix) == (prefix.len(), suffix.len())
                && same_text(&all.text_at(h.text_span()).unwrap(), &q.exact)
            {
                let checked = check(&h, &fixed(&refs(&texts)), false);
                assert_eq!(checked, Ok(Check::Keep(h)), "{:?}", lines());
                kept += 1;
            }
        }
        assert!(
            compared > 2000 && kept > 1500,
            "{compared} compared, {kept} kept"
        );
    }

    /// "ha ha" is twice in "ha ha ha", and is found in one of the two only:
    /// the same one wherever the pages break.
    #[test]
    fn overlapping_matches_are_the_same_wherever_the_pages_break() {
        let words = "so ha ha ha ha ha ha, no";
        let place = |lines: &[&str], n: usize| {
            let pages: Vec<PageText> = lines.iter().map(|line| text(&[line])).collect();
            let before = "ha ".repeat(n);
            let h = quoted((0, 90), (0, 95), "ha ha", &format!("so {before}"), "zz");
            let h = anchor(&[h], &refs(&pages), false, true).items.remove(0);
            let start = h.span().0;
            let before = lines[..start.part].iter().map(|line| line.len() + 1);
            (!h.orphaned).then(|| before.sum::<usize>() + start.char)
        };
        let gaps: Vec<usize> = words.match_indices(' ').map(|(at, _)| at).collect();
        for n in 0..5 {
            let whole = place(&[words], n);
            assert_eq!(whole, (n % 2 == 0).then_some(3 + 3 * n), "{n}");
            for (i, &a) in gaps.iter().enumerate() {
                assert_eq!(place(&[&words[..a], &words[a + 1..]], n), whole, "{n} {a}");
                for &b in &gaps[i + 1..] {
                    let pages = [&words[..a], &words[a + 1..b], &words[b + 1..]];
                    assert_eq!(place(&pages, n), whole, "{n} {a} {b}");
                }
            }
        }
    }

    #[test]
    fn a_document_without_text_is_not_joined_over_and_over() {
        let mut pages: Vec<PageText> = (0..2000).map(|_| text(&[" "])).collect();
        for page in (0..2000).step_by(500) {
            pages[page] = text(&["12"]);
        }
        let h = quoted((3, 0), (3, 48), PILOTS, "4. Conclusion ", " A correction");
        WALKED.with(|c| c.set(0));
        let out = anchor(&[h], &refs(&pages), false, true);
        assert!(out.items[0].orphaned);
        let walked = WALKED.with(|c| c.get());
        assert!(walked < 4 * pages.len(), "joined {walked} characters");
    }

    /// Some of a text that reflows, with the source it starts at; without, it
    /// is the layout's own.
    type Piece<'a> = (&'a str, Option<usize>);

    /// Puts text that reflows on pages, all of one part.
    #[derive(Default)]
    struct Layout {
        texts: Vec<PageText>,
        map: Vec<Vec<(usize, noido_engine::Run)>>,
        lines: Vec<String>,
        runs: Vec<(usize, noido_engine::Run)>,
        line: String,
        offset: usize,
    }

    impl Layout {
        fn piece(&mut self, (text, start): Piece) {
            let chars = text.chars().count();
            if let Some(char) = start {
                let run = noido_engine::Run {
                    start: loc(0, char),
                    chars,
                    drawn: chars,
                    top: 0.0,
                    bottom: 10.0,
                };
                self.runs.push((self.offset, run));
            }
            self.offset += chars;
            self.line += text;
        }

        fn end_line(&mut self) {
            self.offset += 1;
            self.lines.push(std::mem::take(&mut self.line));
        }

        fn end_page(&mut self) {
            let lines: Vec<&str> = self.lines.iter().map(String::as_str).collect();
            let text = PageText::with_marked_hyphens(page(&lines));
            self.texts.push(text);
            self.map.push(std::mem::take(&mut self.runs));
            (self.lines, self.offset) = (Vec::new(), 0);
        }
    }

    /// Pages of lines of pieces.
    fn laid_out(pages: &[&[&[Piece]]]) -> (Vec<PageText>, LocationMap) {
        let mut layout = Layout::default();
        for lines in pages {
            for pieces in *lines {
                pieces.iter().for_each(|piece| layout.piece(*piece));
                layout.end_line();
            }
            layout.end_page();
        }
        (layout.texts, LocationMap::from_placed(layout.map))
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
    }

    /// `source`, in ASCII and of paragraphs with a blank line between them, on
    /// lines and pages that break anywhere, some of them without text.
    fn laid_out_anyhow(source: &str, numbers: &mut Numbers) -> (Vec<PageText>, LocationMap) {
        let mut layout = Layout::default();
        let mut start = 0;
        let end_line = |layout: &mut Layout, numbers: &mut Numbers| {
            layout.end_line();
            while numbers.below(3) == 0 {
                layout.end_page();
            }
        };
        for paragraph in source.split("\n\n") {
            if numbers.below(4) == 0 {
                layout.piece(("\u{2022} ", None));
            }
            let mut at = 0;
            for (space, _) in paragraph.match_indices(' ').chain([(paragraph.len(), "")]) {
                let to = (space + 1).min(paragraph.len());
                if space > at + 3 && numbers.below(4) == 0 {
                    layout.piece((&paragraph[at..at + 2], Some(start + at)));
                    layout.piece(("\u{ad}", None));
                    end_line(&mut layout, numbers);
                    at += 2;
                }
                layout.piece((&paragraph[at..to], Some(start + at)));
                if to < paragraph.len() && numbers.below(3) == 0 {
                    end_line(&mut layout, numbers);
                }
                at = to;
            }
            end_line(&mut layout, numbers);
            start += paragraph.len() + 2;
        }
        layout.end_page();
        (layout.texts, LocationMap::from_placed(layout.map))
    }

    /// Where a search puts `h` in a text that reflows, if anywhere.
    fn found_in(h: &Annotation, pages: &[&[&[Piece]]]) -> Option<(Location, Location)> {
        let (texts, map) = laid_out(pages);
        let pages = AllPages {
            locations: &map,
            texts: &texts,
        };
        let mut walk = Walk::new(vec![(0, h.clone())], 1);
        while !walk.is_done(&pages) {
            walk.page(&pages).unwrap();
        }
        let mut items = [h.clone()];
        let found = walk.finish(&mut items, &pages);
        (!found.is_empty()).then(|| items[0].span())
    }

    /// A list's marker, a hyphen at a line's end and a table's header that is
    /// there again are the layout's.
    #[test]
    fn what_a_layout_adds_is_not_searched() {
        let h = |exact, prefix, suffix| quoted((0, 90), (0, 99), exact, prefix, suffix);
        let item = h("item two", "item one ", " Head");
        let cell = h("one Head two", "", " end");
        let pages: &[&[&[Piece]]] = &[
            &[&[("\u{2022} ", None), ("item one", Some(2))]],
            &[
                &[("\u{2022} ", None), ("it", Some(13)), ("\u{ad}", None)],
                &[("em two", Some(15))],
                &[("Head", Some(23))],
                &[("one", Some(30))],
            ],
            &[&[("Head", None)], &[("two end", Some(35))]],
        ];
        let at = |start, end| Some((loc(0, start), loc(0, end)));
        assert_eq!(found_in(&item, pages), at(13, 21));
        assert_eq!(found_in(&cell, pages), None);
        assert_eq!(
            found_in(&h("one two", "item two Head ", ""), pages),
            at(30, 38)
        );
    }

    /// The break before it has no character of its own.
    #[test]
    fn a_spot_at_a_paragraphs_start_stays_there() {
        let spot = |prefix: &str, suffix: &str| Annotation {
            quote: Some(Quote {
                exact: String::new(),
                prefix: prefix.into(),
                suffix: suffix.into(),
            }),
            ..spot_at(0, 90)
        };
        let whole: &[&[&[Piece]]] = &[&[
            &[("new", Some(0))],
            &[("one two", Some(5))],
            &[("three four", Some(14))],
        ]];
        let broken: &[&[&[Piece]]] = &[
            &[&[("new", Some(0))], &[("one ", Some(5))]],
            &[&[("two", Some(9))]],
            &[&[("three four", Some(14))]],
        ];
        for pages in [whole, broken] {
            for (prefix, suffix, at) in [
                ("one two ", "three four", 14),
                ("one two", " three four", 12),
                ("one ", "two three four", 9),
                ("one", " two three four", 8),
                ("", "one two three four", 5),
                ("one two three four", "", 24),
                // Nothing comes after it any more.
                ("one two three four ", "five", 24),
            ] {
                let found = found_in(&spot(prefix, suffix), pages);
                assert_eq!(found, Some((loc(0, at), loc(0, at))), "{prefix:?}");
            }
        }
    }

    /// Of two that agree as well the nearer one is taken, by the characters
    /// of the source: much of it may be on few pages, or on none.
    #[test]
    fn how_far_it_is_is_counted_in_the_source() {
        let h = quoted((0, 100), (0, 103), "cat", "he saw the ", " yy");
        let pages: &[&[&[Piece]]] = &[
            &[&[("he saw the cat ran", Some(0))]],
            &[&[("and so", Some(60))]],
            &[&[("on it", Some(80))]],
            &[&[("went", Some(110))]],
            &[&[("he saw the cat sat", Some(130))]],
        ];
        assert_eq!(found_in(&h, pages), Some((loc(0, 141), loc(0, 144))));
        let far: &[&[&[Piece]]] = &[pages[0], pages[1], &[&[("he saw the cat sat", Some(230))]]];
        assert_eq!(found_in(&h, far), Some((loc(0, 11), loc(0, 14))));
    }

    /// `n` paragraphs of a few words, which come again and again.
    fn paragraphs(n: usize, numbers: &mut Numbers) -> Vec<String> {
        let words = ["one", "two", "three", "harbour", "wall,", "ha", "keeper"];
        let paragraph = |_| {
            let words = (0..1 + numbers.below(12)).map(|_| words[numbers.below(words.len())]);
            words.collect::<Vec<_>>().join(" ")
        };
        (0..n).map(paragraph).collect()
    }

    #[test]
    fn the_places_are_the_same_however_the_text_is_laid_out() {
        let numbers = &mut Numbers(20_261_228);
        let (mut found, mut gone) = (0, 0);
        for _ in 0..150 {
            let mut text = paragraphs(8, numbers);
            let old = text.join("\n\n");
            let (texts, map) = laid_out_anyhow(&old, numbers);
            let quoted = |mut h: Annotation| {
                let pages = AllPages {
                    locations: &map,
                    texts: &texts,
                };
                h.quote = quote_in_flow(&h, &pages).unwrap();
                h.quote.is_some().then_some(h)
            };
            let asked: Vec<Annotation> = (0..10)
                .filter_map(|n| {
                    let at = numbers.below(old.len());
                    let to = (at + 1 + numbers.below(40)).min(old.len());
                    quoted(if n % 3 == 0 {
                        spot_at(0, at)
                    } else {
                        plain((0, at), (0, to))
                    })
                })
                .collect();
            // A paragraph is moved, one is gone and another is new.
            let moved = text.remove(numbers.below(text.len()));
            text.insert(numbers.below(text.len()), moved);
            text.remove(numbers.below(text.len()));
            text.insert(numbers.below(text.len()), paragraphs(1, numbers).remove(0));
            let new = text.join("\n\n");
            let mut first: Option<Vec<Annotation>> = None;
            for _ in 0..4 {
                let (texts, map) = laid_out_anyhow(&new, numbers);
                let pages = AllPages {
                    locations: &map,
                    texts: &texts,
                };
                let mut items = asked.clone();
                let pending = items.iter().cloned().enumerate().collect();
                let mut walk = Walk::new(pending, items.len());
                while !walk.is_done(&pages) {
                    walk.page(&pages).unwrap();
                }
                walk.finish(&mut items, &pages);
                let first = first.get_or_insert_with(|| items.clone());
                assert_eq!(items, *first, "{new:?}");
            }
            for h in first.unwrap() {
                if h.orphaned {
                    gone += 1;
                    continue;
                }
                found += 1;
                let (start, end) = h.span();
                let on = new[start.char..end.char].replace("\n\n", " ");
                assert_eq!(on, h.quote.unwrap().exact, "{new:?}");
            }
        }
        assert!(found > 500 && gone > 100, "{found} found, {gone} not");
    }

    /// It goes only where its neighbours are all as they were, or stays.
    #[test]
    fn beside_text_that_is_missing_only_sure_ones_move() {
        let numbers = &mut Numbers(20_261_229);
        let (mut moved, mut kept, mut hidden) = (0, 0, 0);
        for _ in 0..200 {
            let mut text = paragraphs(8, numbers);
            let old = text.join("\n\n");
            let (texts, map) = laid_out_anyhow(&old, numbers);
            let all = AllPages {
                locations: &map,
                texts: &texts,
            };
            let made: Vec<Annotation> = (0..10)
                .map(|_| {
                    let at = numbers.below(old.len());
                    let to = (at + 1 + numbers.below(40)).min(old.len());
                    plain((0, at), (0, to))
                })
                .collect();
            let made = super::anchor(&made, &all, true, false).items;
            let made: Vec<_> = made.into_iter().filter(|h| h.quote.is_some()).collect();
            text.insert(numbers.below(text.len()), paragraphs(1, numbers).remove(0));
            let new = text.join("\n\n");
            let (texts, map) = laid_out_anyhow(&new, numbers);
            let all = AllPages {
                locations: &map,
                texts: &texts,
            };
            let pages = Broken {
                unread: Some(texts.len() / 2),
                pages: all,
            };
            let missing = (&pages as &dyn Pages).any_missing();
            let answer = super::anchor(&made, &pages, true, true);
            for (h, now) in made.iter().zip(&answer.items) {
                if now.orphaned {
                    assert!(answer.unsettled || !missing);
                    assert_eq!((now.span(), &now.quote), (h.span(), &h.quote));
                    hidden += 1;
                } else if now.span() == h.span() {
                    kept += 1;
                } else {
                    assert!(answer.unsettled || !missing);
                    let (was, is) = (h.quote.as_ref().unwrap(), now.quote.as_ref().unwrap());
                    let (start, end) = now.span();
                    let on = new[start.char..end.char].replace("\n\n", " ");
                    assert_eq!(on.trim(), was.exact);
                    if missing {
                        // One may have a space more, and so a letter less.
                        let (a, b) = (was.prefix.trim(), is.prefix.trim());
                        assert!(a.ends_with(b) || b.ends_with(a), "{new:?}");
                        let (a, b) = (was.suffix.trim(), is.suffix.trim());
                        assert!(a.starts_with(b) || b.starts_with(a), "{new:?}");
                    }
                    moved += 1;
                }
            }
        }
        let all = format!("{moved} moved, {kept} kept, {hidden} hidden");
        assert!(moved > 100 && kept > 100 && hidden > 100, "{all}");
    }

    /// A step to undo is kept from the words of a highlight in the list only
    /// where some of its neighbours differ. How few they are doesn't matter.
    #[test]
    fn a_step_on_the_words_of_another_is_found_between_short_neighbours() {
        let old = [text(&["To do", PILOTS])];
        let new = [text(&["A page.", "To do", PILOTS])];
        let new = refs(&new);
        let h = made(&old, (0, 6), (0, 6 + PILOTS.chars().count()));
        let mut items = [h.clone(), h];
        let mut walk = Walk::new(items.iter().cloned().enumerate().collect(), 1);
        let pages = fixed(&new);
        while !walk.is_done(&pages) {
            walk.page(&pages).unwrap();
        }
        walk.finish(&mut items, &pages);
        assert!(!items[0].orphaned, "the one in the list");
        assert!(!items[1].orphaned, "the one of the step");
        assert_eq!(items[0].span(), items[1].span());
    }

    /// More of the neighbours agree at the second "the cat", but it isn't at
    /// the start of the text.
    #[test]
    fn a_place_at_the_start_comes_before_one_that_only_looks_similar() {
        let old = [text(&["The cat is black and sleeps."])];
        let new = [text(&["The cat sleeps all day.", "Then the cat is small."])];
        let h = made(&old, (0, 4), (0, 7));
        let out = anchor(&[h], &refs(&new), false, true);
        assert_eq!(span_of(&out.items[0]), ((0, 4), (0, 7)));
        assert!(!out.items[0].orphaned);
    }
}
