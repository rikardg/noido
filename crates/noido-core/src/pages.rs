//! The text around a highlight or a page, for all that compares a quote with
//! it: the search, the checks and the reading of new quotes. They are to have
//! the same text, or what one finds the next wouldn't.

use std::borrow::Borrow;
use std::ops::{Range, RangeInclusive};

use noido_text::{Joined, PageText, Passage, Place, QUOTE_CONTEXT, text_size};

use crate::LocationMap;
use crate::quote::Flow;

/// A document's text, as far as it has been read. What needs a page that
/// hasn't been answers `Err` with its number, and is asked again once it has.
pub trait Pages {
    fn count(&self) -> usize;
    fn locations(&self) -> &LocationMap;
    /// The text of `page`, if it is at hand.
    fn text(&self, page: usize) -> Option<&PageText>;
    /// Whether the text of `page` can't be read.
    fn is_unread(&self, page: usize) -> bool;
}

/// A document with all of its text at hand.
pub struct AllPages<'a, T> {
    pub locations: &'a LocationMap,
    pub texts: &'a [T],
}

impl<T: Borrow<PageText>> Pages for AllPages<'_, T> {
    fn count(&self) -> usize {
        self.texts.len()
    }

    fn locations(&self) -> &LocationMap {
        self.locations
    }

    fn text(&self, page: usize) -> Option<&PageText> {
        self.texts.get(page).map(T::borrow)
    }

    fn is_unread(&self, _: usize) -> bool {
        false
    }
}

/// How many characters it takes before a place and after it to read a quote
/// there. A page's last is the break after it, which is only there if another
/// page follows.
pub(crate) const FOR_A_QUOTE: (usize, usize) = (QUOTE_CONTEXT, QUOTE_CONTEXT + 1);

/// Some pages with those around them.
pub(crate) struct Around {
    /// In order, without those between them that have no text.
    pub pages: Vec<usize>,
    /// Whether the text before them, and after them, ends too early at a page
    /// that is missing.
    pub cut: (bool, bool),
    /// The first page that was looked at, with text or without.
    pub from: usize,
}

/// The pages with text on one side of others, from those outwards.
#[derive(Default)]
struct Side {
    pages: Vec<usize>,
    cut: bool,
    /// The last that was looked at.
    last: Option<usize>,
}

impl dyn Pages + '_ {
    /// Whether `page` is known to have no text of the source.
    fn is_blank(&self, page: usize) -> bool {
        let map = self.locations();
        map.reflows() && !map.runs_on(page).any(|(_, run)| run.chars > 0)
    }

    /// Whether the text of `page` is missing: it can't be read, or isn't in
    /// the order of the source.
    fn is_missing(&self, page: usize) -> bool {
        let missing = self.is_unread(page) || self.locations().is_out_of_order(page);
        missing && !self.is_blank(page)
    }

    /// Whether some of the text is missing, once each page was asked for.
    pub fn any_missing(&self) -> bool {
        (0..self.count()).any(|page| self.is_missing(page))
    }

    pub(crate) fn read(&self, page: usize) -> Result<&PageText, usize> {
        self.text(page).ok_or(page)
    }

    /// How many characters `page` adds to a text at least, 0 for one without
    /// text; `None` if it is missing.
    pub(crate) fn size(&self, page: usize) -> Result<Option<usize>, usize> {
        let map = self.locations();
        if self.is_blank(page) || page >= self.count() {
            return Ok(Some(0));
        }
        if self.is_missing(page) {
            return Ok(None);
        }
        if map.reflows() {
            // There may be no break after it: it may end in half a word.
            let flow = self.flow([page])?;
            return Ok(Some(text_size(['\n'].into_iter().chain(flow.text()))));
        }
        let text = self.read(page)?.text().chars();
        // It starts a line, so a hyphen there breaks no word.
        Ok(Some(text_size(
            ['\n'].into_iter().chain(text).chain(['\n']),
        )))
    }

    /// The pages `own`, with as many before and after them as it takes for
    /// `need` characters on each side. Pages without text are passed over,
    /// and one that is missing ends the text.
    pub(crate) fn around(
        &self,
        own: RangeInclusive<usize>,
        need: (usize, usize),
    ) -> Result<Around, usize> {
        let (first, last) = (*own.start(), *own.end());
        let before = self.reach((0..first).rev(), need.0)?;
        let mut pages: Vec<usize> = before.pages.into_iter().rev().collect();
        for page in own {
            if page == first || page == last || self.size(page)? != Some(0) {
                pages.push(page);
            }
        }
        let after = self.reach(last + 1..self.count(), need.1)?;
        pages.extend(after.pages);
        Ok(Around {
            pages,
            cut: (before.cut, after.cut),
            from: before.last.unwrap_or(first),
        })
    }

    /// The first of `pages` with text that have `need` characters together.
    fn reach(&self, pages: impl Iterator<Item = usize>, need: usize) -> Result<Side, usize> {
        let (mut side, mut size) = (Side::default(), 0);
        for page in pages {
            if size >= need {
                break;
            }
            let Some(chars) = self.size(page)? else {
                side.cut = true;
                break;
            };
            if chars > 0 {
                side.pages.push(page);
                size += chars;
            }
            side.last = Some(page);
        }
        Ok(side)
    }

    /// The text of `pages`, which are fixed, as one.
    pub(crate) fn join(&self, pages: &[usize]) -> Result<Joined<'_>, usize> {
        let read = |&page: &usize| self.read(page).map(|text| (page, text));
        let pages: Result<_, usize> = pages.iter().map(read).collect();
        Ok(Joined::new(pages?))
    }

    /// The text of `pages`, which reflow, as one.
    pub(crate) fn flow(&self, pages: impl IntoIterator<Item = usize>) -> Result<Flow, usize> {
        let mut flow = Flow::default();
        for page in pages {
            // It isn't read, and so never fails to be.
            if self.is_blank(page) {
                continue;
            }
            flow.add_page(self.read(page)?, self.locations().runs_on(page));
        }
        Ok(flow)
    }

    /// The text of `pages` as one, to search in.
    pub(crate) fn passage(&self, pages: &[usize]) -> Result<Passage, usize> {
        if self.locations().reflows() {
            Ok(self.flow(pages.iter().copied())?.into_passage())
        } else {
            Ok(self.join(pages)?.into_passage())
        }
    }

    /// The places of the characters on `page`, which has text.
    pub(crate) fn places_on(&self, page: usize) -> Range<Place> {
        let mut runs = (self.locations().runs_on(page))
            .map(|(_, run)| run)
            .filter(|run| run.chars > 0);
        match runs.next() {
            Some(first) => {
                let end = runs.last().unwrap_or(first).end();
                (first.start.part, first.start.char)..(end.part, end.char)
            }
            None => (page, 0)..(page + 1, 0),
        }
    }
}
