//! Where each page's characters sit in the document's parts.

use std::ops::Range;

use crate::Location;

/// One line of a laid-out page: `chars` characters from `start`, between
/// `top` and `bottom` in page space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pub start: Location,
    pub chars: usize,
    /// How many of the page's characters are drawn for them, `chars` or more:
    /// a figure, or the text that stands for one, has more on the page than
    /// in the source, over several lines if need be. Only those on this page.
    pub drawn: usize,
    pub top: f32,
    pub bottom: f32,
}

impl Run {
    /// One past its last character.
    pub fn end(&self) -> Location {
        Location {
            part: self.start.part,
            char: self.start.char + self.chars,
        }
    }
}

/// Where each page's characters sit in the parts. A fixed-page document
/// has the identity: each page is its own part. Text laid out on pages
/// (EPUB, markdown) has its lines, which move on every reflow.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LocationMap {
    /// Every line in the order of the text, with its page and how many of the
    /// page's characters come before it. Empty for the identity.
    lines: Vec<Line>,
    /// Each page's lines in `lines`. Empty for the identity.
    pages: Vec<Range<usize>>,
    /// How many of `lines` are in the order of the text. After those come the
    /// lines of the pages that are [out of order](Self::is_out_of_order).
    ordered: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct Line {
    page: usize,
    offset: usize,
    run: Run,
}

impl LocationMap {
    /// Each page its own part, a page's characters its part's.
    pub fn identity() -> Self {
        Self::default()
    }

    /// Text laid out on pages: each page's lines in reading order, every
    /// line after the one before it in the text. The lines fill the
    /// page's characters one after the other.
    pub fn from_lines(pages: Vec<Vec<Run>>) -> Self {
        Self::from_placed(
            pages
                .into_iter()
                .map(|runs| {
                    let mut offset = 0;
                    runs.into_iter()
                        .map(|run| {
                            let placed = (offset, run);
                            offset += run.chars;
                            placed
                        })
                        .collect()
                })
                .collect(),
        )
    }

    /// Each page's runs with their offsets among the page's characters,
    /// for pages with characters that have no source position (a
    /// newline between lines, an added hyphen). Offsets don't decrease
    /// and runs don't overlap; runs are in reading order.
    pub fn from_placed(pages: Vec<Vec<(usize, Run)>>) -> Self {
        let map = Self::placed(pages);
        debug_assert!(
            map.ordered == map.lines.len(),
            "lines must come in reading order, without overlap: {:?}",
            map.lines[map.ordered].run
        );
        map
    }

    /// [`from_placed`](Self::from_placed) of runs in any order, as a layout
    /// with a fault in it would give them.
    #[cfg(any(test, feature = "test-util"))]
    pub fn from_disordered(pages: Vec<Vec<(usize, Run)>>) -> Self {
        Self::placed(pages)
    }

    /// A page is in order if it comes after the last one that was. So if a
    /// page is too far ahead in the text, it is those after it that count as
    /// out of order, up to where the text has caught up with it: too many
    /// rather than too few, and the text between two places is still right.
    fn placed(pages: Vec<Vec<(usize, Run)>>) -> Self {
        let mut lines: Vec<Line> = Vec::new();
        let mut disordered = Vec::new();
        let mut ranges = Vec::with_capacity(pages.len());
        for (page, runs) in pages.into_iter().enumerate() {
            debug_assert!(
                runs.is_sorted_by(|(a, run), (b, _)| a + run.drawn.max(run.chars) <= *b),
                "offsets must not decrease or overlap on page {page}"
            );
            let mut end = lines.last().map(|line| line.run.end());
            let in_order = runs.iter().all(|(_, run)| {
                let before = end.replace(run.end());
                before.is_none_or(|before| before <= run.start)
            });
            let on = if in_order {
                &mut lines
            } else {
                &mut disordered
            };
            let first = on.len();
            on.extend((runs.into_iter()).map(|(offset, run)| Line { page, offset, run }));
            ranges.push((in_order, first..on.len()));
        }
        let ordered = lines.len();
        lines.append(&mut disordered);
        let place = |(in_order, on): (bool, Range<usize>)| {
            let after = if in_order { 0 } else { ordered };
            on.start + after..on.end + after
        };
        Self {
            lines,
            pages: ranges.into_iter().map(place).collect(),
            ordered,
        }
    }

    /// Whether the text on `page` isn't in the order of the source, within
    /// itself or after the pages before it. No layout has that; if one had,
    /// what lies between two places there couldn't be told.
    pub fn is_out_of_order(&self, page: usize) -> bool {
        (self.pages.get(page)).is_some_and(|on| on.start >= self.ordered && !on.is_empty())
    }

    /// Whether pages come from layout rather than the file.
    pub fn reflows(&self) -> bool {
        !self.pages.is_empty()
    }

    /// Where character `char` of `page` is; `char` may be the page's
    /// character count, for the end of its last line. A character in a
    /// gap (no source) is the next run's start; one after the last run
    /// is that run's end. So this is not the inverse of
    /// [`Self::page_char`] there: a gap character's location maps back
    /// to the next run's offset. When it reflows, None for a page without
    /// runs or that doesn't exist.
    pub fn location(&self, page: usize, char: usize) -> Option<Location> {
        if !self.reflows() {
            return Some(Location { part: page, char });
        }
        let lines = &self.lines[self.pages.get(page)?.clone()];
        let Some(line) = lines.iter().find(|l| char < l.offset + l.run.chars) else {
            // At or after the last run's end: unsourced characters
            // trailing it are its end.
            return lines.last().map(|l| l.run.end());
        };
        Some(Location {
            part: line.run.start.part,
            // A character before the run (in a gap) is the run's start.
            char: line.run.start.char + char.saturating_sub(line.offset),
        })
    }

    /// The runs on `page`, each with how many of the page's characters come
    /// before it: a character in none of them has no source. None for the
    /// identity, where every character is its own.
    pub fn runs_on(&self, page: usize) -> impl Iterator<Item = (usize, Run)> + '_ {
        let lines = self.pages.get(page).cloned().unwrap_or_default();
        self.lines[lines].iter().map(|l| (l.offset, l.run))
    }

    /// The page and character there that `at` is on: a location where
    /// one line ends and the next starts is on the later one.
    pub fn page_char(&self, at: Location) -> Option<(usize, usize)> {
        if !self.reflows() {
            return Some((at.part, at.char));
        }
        let (line, char) = self.find(at)?;
        Some((line.page, line.offset + char))
    }

    /// The page and character there where text that ends at `at` ends: right
    /// after the last character before `at`, and so before anything on the
    /// page that has no source, such as the next list item's bullet. None
    /// where [`Self::page_char`] has none.
    pub fn page_end(&self, at: Location) -> Option<(usize, usize)> {
        let next = self.page_char(at)?;
        if !self.reflows() {
            return Some(next);
        }
        let (lines, disordered) = self.lines.split_at(self.ordered);
        let ends_on = |l: &&Line| l.run.start < at && at <= l.run.end();
        let before = lines.partition_point(|l| l.run.start < at);
        let line = disordered.iter().find(ends_on);
        let Some(line) = line.or(lines[..before].last()) else {
            return Some(next);
        };
        let chars = if at < line.run.end() {
            at.char - line.run.start.char
        } else {
            line.run.drawn
        };
        Some((line.page, line.offset + chars))
    }

    /// The page `at` is on and the line holding it, as for
    /// [`Self::page_char`]. None for the identity, which has no lines.
    pub fn line(&self, at: Location) -> Option<(usize, Run)> {
        let (line, _) = self.find(at)?;
        Some((line.page, line.run))
    }

    /// The page and the last line of `part`; None when no line is of it
    /// (and for the identity).
    pub fn last_line_of(&self, part: usize) -> Option<(usize, Run)> {
        let lines = &self.lines[..self.ordered];
        let after = lines.partition_point(|l| l.run.start.part <= part);
        let line = &lines[after.checked_sub(1)?];
        (line.run.start.part == part).then_some((line.page, line.run))
    }

    /// How many characters of the source each part has, as far as its last
    /// line. Empty for the identity.
    pub fn part_sizes(&self) -> Vec<usize> {
        let mut sizes = Vec::new();
        for Line { run, .. } in &self.lines {
            let end = run.end();
            sizes.resize(sizes.len().max(end.part + 1), 0);
            sizes[end.part] = end.char.max(sizes[end.part]);
        }
        sizes
    }

    /// The first line on `page` whose bottom is below `y`: its start and
    /// its top. None for the identity.
    pub fn first_from(&self, page: usize, y: f32) -> Option<(Location, f32)> {
        self.lines[self.pages.get(page)?.clone()]
            .iter()
            .find(|l| l.run.bottom > y)
            .map(|l| (l.run.start, l.run.top))
    }

    /// The last line on `page` whose top is above `y`: its start and its
    /// top. None for the identity.
    pub fn last_before(&self, page: usize, y: f32) -> Option<(Location, f32)> {
        self.lines[self.pages.get(page)?.clone()]
            .iter()
            .rev()
            .find(|l| l.run.top < y)
            .map(|l| (l.run.start, l.run.top))
    }

    /// The first character on `page`; None for a page without text.
    pub fn page_start(&self, page: usize) -> Option<Location> {
        if !self.reflows() {
            return Some(Location {
                part: page,
                char: 0,
            });
        }
        let lines = self.pages.get(page)?;
        self.lines[lines.clone()].first().map(|l| l.run.start)
    }

    /// The line holding `at`, and how far into it `at` is. A location in
    /// a gap between lines (characters that aren't drawn) is the next
    /// line's start; the end of a part's last line, or of a line on a page out
    /// of order that no other line starts at, is that line's end.
    fn find(&self, at: Location) -> Option<(&Line, usize)> {
        let (lines, disordered) = self.lines.split_at(self.ordered);
        let on = |l: &&Line| l.run.start <= at && at < l.run.end();
        if let Some(line) = disordered.iter().find(on) {
            return Some((line, at.char - line.run.start.char));
        }
        // Lines of no characters (figures) stacked at `at` own that exact
        // place: the first of them, or when text starts there too (an
        // id on the paragraph after the figures), the last, just above
        // the text.
        let from = lines.partition_point(|l| l.run.start < at);
        let to = lines.partition_point(|l| l.run.start <= at);
        let stack = &lines[from..to];
        let figures = stack.iter().take_while(|l| l.run.chars == 0).count();
        if figures > 0 {
            let own = if figures < stack.len() {
                figures - 1
            } else {
                0
            };
            return Some((&stack[own], 0));
        }
        let after = lines.partition_point(|l| l.run.start <= at);
        if let Some(line) = after.checked_sub(1).map(|i| &lines[i])
            && line.run.start.part == at.part
            && at < line.run.end()
        {
            return Some((line, at.char - line.run.start.char));
        }
        // The next line in order may be on any page, also on one before it.
        if let Some(line) = disordered.iter().find(|l| l.run.end() == at) {
            return Some((line, line.run.chars));
        }
        if let Some(next) = lines.get(after)
            && next.run.start.part == at.part
        {
            return Some((next, 0));
        }
        let last = &lines[after.checked_sub(1)?];
        (last.run.end() == at).then_some((last, last.run.chars))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(part: usize, char: usize) -> Location {
        Location { part, char }
    }

    fn run(part: usize, char: usize, chars: usize, top: f32) -> Run {
        Run {
            start: at(part, char),
            chars,
            drawn: chars,
            top,
            bottom: top + 10.0,
        }
    }

    /// Part 0 over two pages: page 0 has lines of 40 and 80, page 1 one of
    /// 30 starting at char 120.
    fn two_pages() -> LocationMap {
        LocationMap::from_lines(vec![
            vec![run(0, 0, 40, 36.0), run(0, 40, 80, 46.0)],
            vec![run(0, 120, 30, 36.0)],
        ])
    }

    #[test]
    fn identity_is_page_and_char() {
        let map = LocationMap::identity();
        assert!(!map.reflows());
        assert_eq!(map.location(3, 17), Some(at(3, 17)));
        assert_eq!(map.page_char(at(3, 17)), Some((3, 17)));
        assert_eq!(map.page_start(3), Some(at(3, 0)));
        assert_eq!(map.line(at(3, 17)), None);
        assert_eq!(map.first_from(3, 0.0), None);
    }

    #[test]
    fn the_last_line_of_a_part() {
        let map = LocationMap::from_lines(vec![
            vec![run(0, 0, 40, 36.0), run(0, 40, 80, 46.0)],
            vec![run(0, 120, 30, 36.0), run(2, 0, 10, 46.0)],
        ]);
        assert_eq!(map.last_line_of(0), Some((1, run(0, 120, 30, 36.0))));
        assert_eq!(map.last_line_of(2), Some((1, run(2, 0, 10, 46.0))));
        assert_eq!(map.last_line_of(1), None);
        assert_eq!(map.last_line_of(3), None);
        assert_eq!(LocationMap::identity().last_line_of(0), None);
        assert_eq!(map.part_sizes(), [150, 0, 10]);
    }

    #[test]
    fn runs_map_both_ways() {
        let map = two_pages();
        assert!(map.reflows());
        assert_eq!(map.location(1, 5), Some(at(0, 125)));
        assert_eq!(map.page_char(at(0, 125)), Some((1, 5)));
        assert_eq!(map.location(0, 45), Some(at(0, 45)));
        assert_eq!(map.page_char(at(0, 45)), Some((0, 45)));
        assert_eq!(map.page_start(1), Some(at(0, 120)));
    }

    #[test]
    fn a_location_between_runs_is_on_the_later_one() {
        let map = two_pages();
        assert_eq!(map.line(at(0, 40)), Some((0, run(0, 40, 80, 46.0))));
        assert_eq!(map.page_char(at(0, 120)), Some((1, 0)));
        assert_eq!(map.line(at(0, 120)), Some((1, run(0, 120, 30, 36.0))));
    }

    #[test]
    fn the_end_of_the_text_is_on_the_last_page() {
        let map = two_pages();
        assert_eq!(map.page_char(at(0, 150)), Some((1, 30)));
        assert_eq!(map.location(1, 30), Some(at(0, 150)));
        assert_eq!(map.line(at(0, 150)), Some((1, run(0, 120, 30, 36.0))));
    }

    #[test]
    fn past_the_text_is_none_but_past_a_pages_runs_is_their_end() {
        let map = two_pages();
        assert_eq!(map.page_char(at(0, 151)), None);
        assert_eq!(map.page_char(at(1, 0)), None);
        assert_eq!(map.location(1, 31), Some(at(0, 150)));
        assert_eq!(map.location(2, 0), None);
        assert_eq!(map.page_start(2), None);
    }

    #[test]
    fn last_before_is_the_last_line_starting_above() {
        let map = two_pages();
        assert_eq!(map.last_before(0, 500.0), Some((at(0, 40), 46.0)));
        assert_eq!(map.last_before(0, 46.0), Some((at(0, 0), 36.0)));
        assert_eq!(map.last_before(0, 36.0), None);
        assert_eq!(LocationMap::identity().last_before(0, 500.0), None);
    }

    #[test]
    fn first_from_skips_lines_above() {
        let map = two_pages();
        assert_eq!(map.first_from(0, 0.0), Some((at(0, 0), 36.0)));
        // Inside line 1 (36..46): still line 1.
        assert_eq!(map.first_from(0, 40.0), Some((at(0, 0), 36.0)));
        // At line 1's bottom: line 2.
        assert_eq!(map.first_from(0, 46.0), Some((at(0, 40), 46.0)));
        assert_eq!(map.first_from(0, 56.0), None);
    }

    #[test]
    fn a_location_in_a_gap_is_the_next_line_start() {
        // Characters 10..12 aren't drawn (markup, say).
        let map = LocationMap::from_lines(vec![vec![run(0, 0, 10, 36.0), run(0, 12, 5, 46.0)]]);
        assert_eq!(map.page_char(at(0, 11)), Some((0, 10)));
        assert_eq!(map.location(0, 10), Some(at(0, 12)));
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "in reading order")]
    fn lines_out_of_order_are_refused() {
        LocationMap::from_lines(vec![vec![run(0, 40, 10, 36.0), run(0, 0, 10, 46.0)]]);
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "in reading order")]
    fn overlapping_lines_are_refused() {
        LocationMap::from_lines(vec![vec![run(0, 0, 10, 36.0)], vec![run(0, 5, 10, 36.0)]]);
    }

    #[test]
    fn pages_out_of_order_are_told_from_the_others() {
        let pages = vec![
            vec![(0, run(0, 0, 10, 36.0))],
            vec![(0, run(0, 15, 5, 36.0)), (5, run(0, 10, 5, 46.0))],
            vec![],
            vec![(0, run(0, 20, 10, 36.0))],
            vec![(0, run(0, 5, 3, 36.0))],
            vec![(0, run(1, 0, 10, 36.0))],
        ];
        let map = LocationMap::from_disordered(pages);
        let out: Vec<_> = (0..7).filter(|&page| map.is_out_of_order(page)).collect();
        assert_eq!(out, [1, 4]);
        for (at, on) in [
            (at(0, 3), (0, 3)),
            (at(0, 12), (1, 7)),
            (at(0, 16), (1, 1)),
            (at(0, 25), (3, 5)),
            (at(1, 9), (5, 9)),
        ] {
            assert_eq!(map.page_char(at), Some(on));
            assert_eq!(map.location(on.0, on.1), Some(at));
        }
        assert_eq!(map.last_line_of(0), Some((3, run(0, 20, 10, 36.0))));
        assert_eq!(map.part_sizes(), [30, 10]);
    }

    /// As one past the last character of a highlight is.
    #[test]
    fn where_a_line_ends_on_a_page_out_of_order_is_on_that_page() {
        let map = LocationMap::from_disordered(vec![
            vec![(0, run(0, 0, 10, 36.0))],
            vec![(0, run(0, 40, 10, 36.0))],
            vec![(0, run(0, 26, 5, 36.0)), (5, run(0, 20, 5, 46.0))],
            vec![(0, run(1, 5, 5, 36.0))],
            vec![(0, run(1, 0, 5, 36.0))],
        ]);
        let out: Vec<_> = (0..5).filter(|&page| map.is_out_of_order(page)).collect();
        assert_eq!(out, [2, 4]);
        assert_eq!(map.page_char(at(0, 31)), Some((2, 5)));
        assert_eq!(map.page_char(at(0, 25)), Some((2, 10)));
        // Other text begins there.
        assert_eq!(map.page_char(at(1, 5)), Some((3, 0)));
    }

    #[test]
    fn text_ends_after_its_last_character_beside_a_page_out_of_order() {
        let map = LocationMap::from_disordered(vec![
            vec![(0, run(0, 0, 10, 36.0))],
            vec![(0, run(0, 15, 5, 36.0)), (5, run(0, 10, 5, 46.0))],
            vec![(0, run(0, 20, 10, 36.0))],
            vec![(0, run(0, 30, 10, 36.0))],
            vec![(0, run(0, 40, 10, 36.0))],
        ]);
        assert!(map.is_out_of_order(1));
        // On that page, and at the end of each of its lines.
        assert_eq!(map.page_end(at(0, 17)), Some((1, 2)));
        assert_eq!(map.page_end(at(0, 20)), Some((1, 5)));
        assert_eq!(map.page_end(at(0, 15)), Some((1, 10)));
        // Before it and after it.
        assert_eq!(map.page_end(at(0, 10)), Some((0, 10)));
        assert_eq!(map.page_end(at(0, 30)), Some((2, 10)));
        assert_eq!(map.page_end(at(0, 45)), Some((4, 5)));
    }

    #[test]
    fn a_page_without_text_has_no_start() {
        let map = LocationMap::from_lines(vec![vec![], vec![run(0, 0, 10, 36.0)]]);
        assert_eq!(map.page_start(0), None);
        assert_eq!(map.page_char(at(0, 0)), Some((1, 0)));
        assert_eq!(map.location(0, 0), None);
    }

    /// Page 0: "ab\ncd": a run of 2 at offset 0 (chars 10..12), a run of 2
    /// at offset 3 (chars 12..14); the newline at 2 has no source.
    fn with_gap() -> LocationMap {
        LocationMap::from_placed(vec![vec![
            (0, run(0, 10, 2, 36.0)),
            (3, run(0, 12, 2, 50.0)),
        ]])
    }

    #[test]
    fn a_placed_run_keeps_its_offset() {
        assert_eq!(with_gap().location(0, 4), Some(at(0, 13)));
        assert_eq!(with_gap().page_char(at(0, 13)), Some((0, 4)));
    }

    #[test]
    fn the_runs_on_a_page_have_their_offsets() {
        let runs: Vec<_> = with_gap().runs_on(0).collect();
        assert_eq!(runs, [(0, run(0, 10, 2, 36.0)), (3, run(0, 12, 2, 50.0))]);
        assert_eq!(with_gap().runs_on(1).count(), 0);
        assert_eq!(LocationMap::identity().runs_on(0).count(), 0);
    }

    #[test]
    fn a_character_in_a_gap_is_the_next_runs_start() {
        assert_eq!(with_gap().location(0, 2), Some(at(0, 12)));
    }

    #[test]
    fn from_lines_sums_offsets_per_page() {
        let map = two_pages();
        let line = |page, offset, run| Line { page, offset, run };
        assert_eq!(
            map.lines,
            [
                line(0, 0, run(0, 0, 40, 36.0)),
                line(0, 40, run(0, 40, 80, 46.0)),
                line(1, 0, run(0, 120, 30, 36.0)),
            ]
        );
        assert_eq!(map.pages, [0..2, 2..3]);
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "offsets")]
    fn overlapping_offsets_are_refused() {
        LocationMap::from_placed(vec![vec![
            (0, run(0, 0, 10, 36.0)),
            (5, run(0, 10, 5, 46.0)),
        ]]);
    }

    #[test]
    fn a_character_after_the_last_run_is_its_end() {
        assert_eq!(with_gap().location(0, 5), Some(at(0, 14)));
        assert_eq!(with_gap().location(0, 6), Some(at(0, 14)));
    }

    #[test]
    fn a_gap_before_the_first_run_is_its_start() {
        let map = LocationMap::from_placed(vec![vec![(2, run(0, 10, 2, 36.0))]]);
        assert_eq!(map.location(0, 0), Some(at(0, 10)));
    }

    #[test]
    fn an_end_is_right_after_the_last_character_before_it() {
        // Page 0: a line, then one after a bullet; page 1 starts with a
        // bullet too. Characters 5..7 and 12..14 aren't drawn.
        let map = LocationMap::from_placed(vec![
            vec![(2, run(0, 0, 5, 36.0)), (10, run(0, 7, 5, 46.0))],
            vec![(2, run(0, 14, 5, 36.0))],
            vec![(3, run(1, 4, 5, 36.0))],
        ]);
        let ends =
            |chars: &[usize]| -> Vec<_> { chars.iter().map(|&c| map.page_end(at(0, c))).collect() };
        assert_eq!(ends(&[1, 4]), [Some((0, 3)), Some((0, 6))]);
        // Where the line ends, in the gap, and where the next line starts.
        assert_eq!(ends(&[5, 6, 7]), [Some((0, 7)); 3]);
        assert_eq!(ends(&[8]), [Some((0, 11))]);
        // The same where the next line is on another page, or in another part.
        assert_eq!(ends(&[12, 13, 14]), [Some((0, 15)); 3]);
        assert_eq!(ends(&[19]), [Some((1, 7))]);
        for char in [0, 3, 4] {
            assert_eq!(map.page_end(at(1, char)), Some((1, 7)), "{char}");
        }
        assert_eq!(map.page_end(at(1, 9)), Some((2, 8)));
        // Nothing is before the first character.
        assert_eq!(map.page_end(at(0, 0)), Some((0, 2)));
        // Off the text, as for the place itself.
        for off in [at(0, 20), at(1, 10), at(2, 0)] {
            assert_eq!(map.page_char(off), None);
            assert_eq!(map.page_end(off), None);
        }
        assert_eq!(LocationMap::identity().page_end(at(3, 17)), Some((3, 17)));
    }

    #[test]
    fn an_end_after_a_figure_is_after_all_that_is_drawn_for_it() {
        let figure = |char, drawn, top| Run {
            drawn,
            ..run(0, char, 0, top)
        };
        let map = LocationMap::from_placed(vec![
            vec![
                (0, run(0, 0, 10, 36.0)),
                (11, figure(10, 7, 46.0)),
                (19, run(0, 20, 5, 90.0)),
            ],
            vec![(0, figure(30, 3, 36.0))],
            vec![(2, run(0, 40, 5, 36.0))],
        ]);
        // Before it: the text ends.
        assert_eq!(map.page_end(at(0, 10)), Some((0, 10)));
        assert_eq!(map.page_end(at(0, 11)), Some((0, 18)));
        assert_eq!(map.page_end(at(0, 30)), Some((0, 24)));
        assert_eq!(map.page_end(at(0, 31)), Some((1, 3)));
        assert_eq!(map.page_end(at(0, 41)), Some((2, 3)));
    }

    #[test]
    fn a_place_at_a_figure_is_the_figure() {
        // Page 0: text 0..10, a figure at 10 (no characters), the next
        // text at 10 (nothing between) or at 11 (a newline between).
        for next in [10, 11] {
            let map = LocationMap::from_lines(vec![
                vec![
                    run(0, 0, 10, 36.0),
                    run(0, 10, 0, 46.0),
                    run(0, next, 5, 90.0),
                ],
                vec![run(0, next + 5, 5, 36.0)],
            ]);
            let figure = run(0, 10, 0, 46.0);
            assert_eq!(map.line(at(0, 10)), Some((0, figure)), "next {next}");
            assert_eq!(map.page_char(at(0, 10)), Some((0, 10)), "next {next}");
            assert_eq!(map.page_start(0), Some(at(0, 0)));
        }
    }

    #[test]
    fn a_figure_on_a_page_of_its_own_is_found_there() {
        for next in [10, 11] {
            let map = LocationMap::from_lines(vec![
                vec![run(0, 0, 10, 36.0)],
                vec![run(0, 10, 0, 36.0)],
                vec![run(0, next, 5, 36.0)],
            ]);
            assert_eq!(map.page_start(1), Some(at(0, 10)));
            assert_eq!(map.page_char(at(0, 10)), Some((1, 0)), "next {next}");
            assert_eq!(map.line(at(0, 10)), Some((1, run(0, 10, 0, 36.0))));
            if next > 10 {
                assert_eq!(map.page_char(at(0, next)), Some((2, 0)));
            }
        }
    }

    #[test]
    fn stacked_figures_with_text_at_them_resolve_to_the_last() {
        let map = LocationMap::from_lines(vec![vec![
            run(0, 5, 0, 36.0),
            run(0, 5, 0, 60.0),
            run(0, 5, 3, 90.0),
        ]]);
        assert_eq!(map.line(at(0, 5)), Some((0, run(0, 5, 0, 60.0))));
    }

    #[test]
    fn stacked_figures_resolve_to_the_first() {
        let map = LocationMap::from_lines(vec![vec![
            run(0, 5, 0, 36.0),
            run(0, 5, 0, 60.0),
            run(0, 6, 3, 90.0),
        ]]);
        assert_eq!(map.line(at(0, 5)), Some((0, run(0, 5, 0, 36.0))));
    }
}
