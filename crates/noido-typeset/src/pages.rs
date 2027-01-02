//! Page breaking: places the lines of a sequence of flows onto pages.
//! Pure; knows nothing of fonts. Heights are in points.
//!
//! Rules, in the order they apply:
//! - a paragraph never leaves exactly one line at the foot of a page,
//!   nor exactly one line (its last) at the head of the next;
//!   a paragraph of three lines or fewer therefore never splits (on a
//!   fresh page it may, when nothing else fits);
//! - a heading is not split unless it is taller than a page (`tall`), and
//!   keeps (chaining through any headings that follow it) at least the
//!   first two lines of what follows (all of it if shorter) on its page,
//!   else it moves on; any flow may be marked so (`split`, `keep`): a
//!   figure keeps its caption, a caption its figure, and a flow that is
//!   not split is kept whole;
//! - a `new_page` flow starts a page unless it is already first on one;
//! - space before is dropped at a page's top; space after is not carried
//!   over a page break;
//! - flows without lines are skipped;
//! - a table's lines are its units (its header, its rows): it breaks
//!   between them, never leaves one row alone at either side of a break,
//!   needs its header and two rows to start on a page (`min_start`), and
//!   repeats its header at the top of each page it goes on to (`head`);
//! - a flow that is split and keeps what follows (a table with its caption
//!   under it) gives up its last two lines to it (one, if only one can, or
//!   if a table's last two have no room with it under the header) when
//!   there is no room for it after them; a tall heading gives up two or
//!   none: none where what follows has no room with those two either;
//! - on a page that so far holds only flows that keep what follows, moving
//!   on would leave them there alone: what fits of a table is placed (at
//!   least its header or top rule and one row), and a flow that is not
//!   split goes on only where what it keeps then has room;
//! - a run of turned flows (a table set sideways) has pages of its own,
//!   placed in a frame `turned_height` tall from y = 0;
//! - after a `grid_after` flow, y goes on to the next whole leading from
//!   the top, at least half a leading below it.
//!
//! When a rule cannot be met because the page is already empty (a line
//! taller than the page, a page holding a single line), the page is filled
//! instead: at least one line (of a flow that is not split: all of it,
//! overflowing) is placed, so the loop always advances.

pub(crate) struct Flow {
    /// Height of each line.
    pub lines: Vec<f32>,
    pub before: f32,
    pub after: f32,
    /// May break across pages (a paragraph); else all or nothing.
    pub split: bool,
    /// Keeps what follows on its page: a heading, a figure with its
    /// caption after it, a caption with its figure or more caption after.
    pub keep: bool,
    pub new_page: bool,
    /// Its first line is a header, this tall, repeated at the top of
    /// each page it goes on to.
    pub head: Option<f32>,
    /// Lines that must open it on a page: 2 for a paragraph, 3 for a
    /// table with a header.
    pub min_start: usize,
    /// What follows starts on the grid.
    pub grid_after: bool,
    /// Set sideways, on pages of its own.
    pub turned: bool,
    /// Split only because it is taller than a page: a heading. It gives
    /// up lines to what it keeps only if that then has room with them.
    pub tall: bool,
}

impl Flow {
    /// A flow with nothing of a table's: no header, two lines to start a
    /// page, not on the grid, upright.
    pub(crate) fn plain(lines: Vec<f32>, split: bool, keep: bool, new_page: bool) -> Flow {
        Flow {
            lines,
            before: 0.0,
            after: 0.0,
            split,
            keep,
            new_page,
            head: None,
            min_start: OPENING,
            grid_after: false,
            turned: false,
            tall: false,
        }
    }

    /// Its first line is a table's header or top rule.
    fn is_table(&self) -> bool {
        self.min_start > 2
    }

    /// The fewest lines that open it where it can't start with
    /// `min_start`: never a header or a table's top rule alone.
    fn least(&self) -> usize {
        self.min_start - 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placed {
    pub flow: usize,
    pub line: usize,
    pub page: usize,
    /// Top of the line on its page; in a turned page's frame for a
    /// turned flow.
    pub y: f32,
    /// A table's header drawn again on a page it goes on to.
    pub repeat: bool,
}

const EPS: f32 = 1e-3;

/// How many lines of a paragraph must open it on a page.
pub(crate) const OPENING: usize = 2;

/// How many of its last lines a flow that is split gives up to what it keeps.
pub(crate) const GIVEN: usize = 2;

/// How far past the page's end its lines may come to be from adding up their
/// heights: more on a page of more lines.
fn slack(height: f32, leading: f32) -> f32 {
    EPS.max(height / leading * height * f32::EPSILON / 2.0)
}

#[cfg(test)]
thread_local! {
    /// How many line heights were read, to bound the work in tests.
    static READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The height of `lines` together.
fn height_of(lines: &[f32]) -> f32 {
    #[cfg(test)]
    READ.set(READ.get() + lines.len());
    lines.iter().sum()
}

/// How many of `lines`, starting at `start`, go on this page.
/// `splittable` false: all or nothing. `fresh`: the page is empty, so
/// rules that cannot be met give way to filling the page.
/// `min_start`: fewer lines than this don't start it on a page.
fn take(
    lines: &[f32],
    start: f32,
    limit: f32,
    splittable: bool,
    fresh: bool,
    min_start: usize,
) -> usize {
    let n = lines.len();
    let mut y = start;
    let mut fit = 0;
    for h in lines {
        if y + h > limit {
            break;
        }
        y += h;
        fit += 1;
    }
    #[cfg(test)]
    READ.set(READ.get() + n.min(fit + 1));
    if fit == n {
        return n;
    }
    if !splittable {
        return if fresh { n } else { 0 };
    }
    let mut k = fit;
    if n - k == 1 {
        k = k.saturating_sub(1);
    }
    if k < min_start {
        k = 0;
    }
    if k == 0 && fresh {
        k = fit.max(1);
    }
    k
}

/// Where the flow after `f` starts, `f` ending at `y` on a page whose text
/// starts at `frame_top`.
fn y_after(f: &Flow, y: f32, frame_top: f32, leading: f32) -> f32 {
    let y = y + f.after;
    if f.grid_after {
        let lines = ((y + leading / 2.0 - frame_top) / leading - EPS).ceil();
        frame_top + lines * leading
    } else {
        y
    }
}

/// The most space that [`y_after`] leaves between a `grid_after` flow and the
/// next: half a leading, and up to a whole one to the next line of the grid.
pub(crate) fn most_after(leading: f32) -> f32 {
    1.5 * leading
}

/// The room that `heads` take over what they keep, where the first of them
/// counted opens a page: the nearest first, and each keeps the one before it.
/// `under` is the space before what is under the nearest. Those that would
/// make it more than `most` stay on a page before, with all over them, as do
/// those over a heading that starts a page or is taller than one.
///
/// What is kept is made to fit this room before [`paginate`] sees it, so the
/// two have to agree.
pub(crate) fn room_over(heads: impl Iterator<Item = Flow>, under: f32, most: f32) -> f32 {
    let mut room = 0.0;
    let mut under = under;
    for f in heads {
        // A tall one gives up its last lines, but never leaves one alone
        // before them: that one counts too.
        let there = if f.tall {
            f.lines.len().saturating_sub(GIVEN + 1)
        } else {
            0
        };
        let from_here = f.lines[there..].iter().sum::<f32>() + f.after + under;
        if from_here > most {
            break;
        }
        room = from_here;
        if f.tall || f.new_page {
            break;
        }
        under = f.before + from_here;
    }
    room
}

/// Whether what `f` keeps with it fits after it, `f` ending at `end`:
/// `rest`, the flows after it, through those that are not split and keep,
/// all of one that is not split, or the lines that must open one that is.
/// One that is split but too short to give any lines up counts as one that
/// is not. `led`: nothing but flows that keep is over them on the page,
/// where a table may start with fewer rows.
fn kept_fits(
    f: &Flow,
    rest: &[Flow],
    end: f32,
    (frame_top, limit): (f32, f32),
    leading: f32,
    led: bool,
) -> bool {
    let mut end = y_after(f, end, frame_top, leading);
    for next in rest.iter().filter(|n| !n.lines.is_empty()) {
        if next.new_page || next.turned != f.turned {
            return true;
        }
        let at = end + next.before;
        let opens = led && next.is_table();
        let got = take(&next.lines, at, limit, next.split, opens, next.min_start);
        let n = next.lines.len();
        let least = if opens { next.least() } else { next.min_start };
        let needed = if next.split { n.min(least) } else { n };
        if got < needed {
            return false;
        }
        // One that is split leaves lines behind when what it keeps has no
        // room; too short for that, it moves on whole.
        let gives = if opens { n > least } else { n >= least + GIVEN };
        if !next.keep || got < n || (next.split && gives) {
            return true;
        }
        end = y_after(next, at + height_of(&next.lines), frame_top, leading);
    }
    true
}

pub(crate) fn paginate(
    flows: &[Flow],
    top: f32,
    height: f32,
    turned_height: f32,
    leading: f32,
) -> (Vec<Placed>, usize) {
    let end_of = |top: f32, height: f32| top + height + slack(height, leading);
    let mut out = Vec::new();
    let mut page = 0;
    let mut turned = false;
    let (mut frame_top, mut limit) = (top, end_of(top, height));
    let mut y = top;
    let mut fresh = true;
    // The page holds only flows that keep what comes after them.
    let mut led = false;

    for (i, f) in flows.iter().enumerate() {
        let n = f.lines.len();
        if n == 0 {
            continue;
        }
        if f.turned != turned {
            // Into or out of a run of turned flows: a page of its own.
            if !fresh {
                page += 1;
                fresh = true;
            }
            turned = f.turned;
            (frame_top, limit) = if turned {
                (0.0, end_of(0.0, turned_height))
            } else {
                (top, end_of(top, height))
            };
            y = frame_top;
        }
        if f.new_page && !fresh {
            page += 1;
            y = frame_top;
            fresh = true;
        }
        let mut done = 0;
        while done < n {
            if done > 0
                && fresh
                && let Some(head) = f.head
            {
                out.push(Placed {
                    flow: i,
                    line: 0,
                    page,
                    y,
                    repeat: true,
                });
                y += head;
            }
            let before = if done == 0 && !fresh { f.before } else { 0.0 };
            let start = y + before;
            let rest = &f.lines[done..];
            let min_start = if done == 0 { f.min_start } else { 2 };
            let led_here = led && !fresh && f.is_table() && start + rest[0] <= limit;
            let opens = fresh || led_here;
            let mut k = take(rest, start, limit, f.split, opens, min_start);
            if led_here && k < n.min(f.least()) {
                k = 0;
            }
            let fits = |end: f32, led: bool| {
                kept_fits(f, &flows[i + 1..], end, (frame_top, limit), leading, led)
            };
            // Where `f` opens the page, all on it keeps what follows.
            let led_after = fresh || led;
            // Keep only binds the flow's end: a flow broken over the page
            // has its end on a later one.
            if k > 0 && k == rest.len() && f.keep && !fits(start + height_of(rest), led_after) {
                if f.split {
                    // Its last lines go on with what follows. Where it
                    // opens the page, any line may stay behind.
                    let least = match (opens, done) {
                        (true, 0) => f.least(),
                        (true, _) => 1,
                        _ => min_start,
                    };
                    // Whether two of them have room on the page they go to.
                    let two_fit = || {
                        let head = f.head.unwrap_or(0.0);
                        let two = height_of(&rest[rest.len() - GIVEN..]);
                        fits(frame_top + head + two, true)
                    };
                    k = match rest.len() {
                        n if f.tall => {
                            n - if n >= 2 + GIVEN && two_fit() {
                                GIVEN
                            } else {
                                0
                            }
                        }
                        n if n >= least + GIVEN && f.is_table() && !two_fit() => n - 1,
                        n if n >= least + GIVEN => n - GIVEN,
                        n if opens && n > least => n - 1,
                        n if opens => n,
                        _ => 0,
                    };
                } else if !fresh && (!led || fits(frame_top + height_of(rest), true)) {
                    k = 0;
                }
            }
            if k == 0 {
                page += 1;
                y = frame_top;
                fresh = true;
                continue;
            }
            y = start;
            for (j, h) in rest[..k].iter().enumerate() {
                out.push(Placed {
                    flow: i,
                    line: done + j,
                    page,
                    y,
                    repeat: false,
                });
                y += h;
            }
            led = (fresh || led) && f.keep;
            fresh = false;
            done += k;
            if done < n {
                page += 1;
                y = frame_top;
                fresh = true;
            } else {
                y = y_after(f, y, frame_top, leading);
            }
        }
    }
    (out, page + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chance::{Lcg, seeds};
    use crate::house::LEADING;

    fn paginate(flows: &[Flow], top: f32, height: f32, turned: f32) -> (Vec<Placed>, usize) {
        super::paginate(flows, top, height, turned, LEADING)
    }

    const L: f32 = 14.0;

    fn para(n: usize) -> Flow {
        Flow::plain(vec![L; n], true, false, false)
    }

    fn heading(new_page: bool) -> Flow {
        Flow::plain(vec![L], false, true, new_page)
    }

    /// A figure `lines` leadings tall; `keep`: its caption follows.
    fn figure(lines: f32, keep: bool) -> Flow {
        Flow {
            lines: vec![lines * L],
            split: false,
            keep,
            ..para(0)
        }
    }

    /// A caption of `n` lines; `keep`: its figure (or more of the
    /// caption) follows.
    fn caption(n: usize, keep: bool) -> Flow {
        Flow {
            split: false,
            keep,
            ..para(n)
        }
    }

    /// A table of `units` (heights); `head`: the first is a header.
    fn table(units: &[f32], head: bool) -> Flow {
        Flow {
            lines: units.to_vec(),
            head: head.then(|| units[0]),
            min_start: if head { 3 } else { 2 },
            ..para(0)
        }
    }

    fn rows(head: f32, n: usize) -> Vec<f32> {
        std::iter::once(head)
            .chain(std::iter::repeat_n(19.0, n))
            .collect()
    }

    fn pages_of(placed: &[Placed], flow: usize) -> Vec<usize> {
        placed
            .iter()
            .filter(|p| p.flow == flow && !p.repeat)
            .map(|p| p.page)
            .collect()
    }

    #[test]
    fn a_tall_page_is_filled_whatever_its_lines_are() {
        for n in 0..400 {
            let leading = 7.2 + n as f32 * 0.09;
            let lines = (1417.0 / leading).floor();
            let height = lines * leading;
            let flows = [Flow::plain(vec![leading; 300], true, false, false)];
            let (placed, _) = super::paginate(&flows, 56.7, height, 400.0, leading);
            let first = placed.iter().filter(|p| p.page == 0).count();
            assert_eq!(first, lines as usize, "{leading}");
        }
    }

    #[test]
    fn a_table_breaks_between_rows_and_repeats_its_header() {
        let (placed, pages) = run(&[table(&rows(26.0, 40), true)]);
        assert!(pages > 1);
        let repeats: Vec<&Placed> = placed.iter().filter(|p| p.repeat).collect();
        assert_eq!(repeats.len(), pages - 1);
        assert!(repeats.iter().all(|r| r.line == 0 && r.y == 0.0));
        let first_on_two = placed.iter().find(|p| p.page == 1 && !p.repeat).unwrap();
        assert_eq!(first_on_two.y, 26.0);
        // Every unit placed once.
        assert_eq!(placed.iter().filter(|p| !p.repeat).count(), 41);
    }

    #[test]
    fn a_table_leaves_no_single_row_at_a_page_head() {
        // 70 points left: header and two of three rows would fit.
        let (placed, _) = run(&[para(5), table(&rows(26.0, 3), true)]);
        assert_eq!(pages_of(&placed, 1), [1, 1, 1, 1]);
    }

    #[test]
    fn a_table_needs_its_header_and_two_rows_to_start_a_page() {
        // 56 points left: the header and one row would fit.
        let (placed, _) = run(&[para(6), table(&rows(26.0, 5), true)]);
        assert!(pages_of(&placed, 1).iter().all(|&p| p == 1));
    }

    #[test]
    fn a_caption_keeping_a_table_moves_with_its_header_and_two_rows() {
        let (placed, _) = run(&[para(4), caption(2, true), table(&rows(26.0, 4), true)]);
        assert_eq!(pages_of(&placed, 0), [0, 0, 0, 0]);
        assert_eq!(pages_of(&placed, 1), [1, 1]);
    }

    #[test]
    fn a_caption_moves_on_with_a_short_table_whose_caption_after_has_no_room() {
        // Over at line 5, the table on 6 to 9, no line left for under.
        let short = Flow {
            keep: true,
            ..table(&[L; 4], true)
        };
        let (placed, _) = run(&[para(5), caption(1, true), short, caption(1, false)]);
        assert_eq!(pages_of(&placed, 1), [1]);
        assert_eq!(pages_of(&placed, 2), [1; 4]);
        assert_eq!(pages_of(&placed, 3), [1]);
    }

    #[test]
    fn a_table_gives_its_last_two_rows_to_the_caption_under_it() {
        // 26 + 6 · 19 = 140 fills the page: the caption takes two with it.
        let over = Flow {
            keep: true,
            ..table(&rows(26.0, 6), true)
        };
        let (placed, _) = run(&[over, caption(1, false)]);
        assert_eq!(pages_of(&placed, 0), [0, 0, 0, 0, 0, 1, 1]);
        assert_eq!(pages_of(&placed, 1), [1]);
    }

    #[test]
    fn a_table_gives_one_row_where_two_have_no_room_with_the_caption() {
        let over = |units: &[f32]| Flow {
            keep: true,
            ..table(units, true)
        };
        // The header, the last two rows and the caption are 11 lines.
        let units = [L, L, 4.0 * L, 4.0 * L];
        let (placed, _) = run(&[over(&units), caption(2, false)]);
        assert_eq!(pages_of(&placed, 0), [0, 0, 0, 1]);
        assert_eq!(pages_of(&placed, 1), [1, 1]);
        // The same on a page the table goes on to.
        let units = [L, 9.0 * L, L, 4.0 * L, 4.0 * L];
        let (placed, _) = run(&[over(&units), caption(2, false)]);
        assert_eq!(pages_of(&placed, 0), [0, 0, 1, 1, 2]);
        assert_eq!(pages_of(&placed, 1), [2, 2]);
        // And on a page it shares with text.
        let units = [L, L, L, 3.0 * L, 3.0 * L];
        let (placed, _) = run(&[para(1), over(&units), caption(4, false)]);
        assert_eq!(pages_of(&placed, 1), [0, 0, 0, 0, 1]);
        assert_eq!(pages_of(&placed, 2), [1; 4]);
    }

    #[test]
    fn a_long_paragraph_gives_two_lines_to_what_it_keeps() {
        // Also where the two have no room with it: only a table gives one.
        let text = Flow {
            lines: vec![L, L, 4.0 * L, 4.0 * L],
            keep: true,
            ..para(0)
        };
        let (placed, _) = run(&[text, caption(3, false)]);
        assert_eq!(pages_of(&placed, 0), [0, 0, 1, 2]);
    }

    #[test]
    fn a_table_opening_a_page_never_leaves_its_top_rule_alone_there() {
        // The rule and two rows fill the page, no room for the caption.
        let tall = Flow {
            min_start: 3,
            keep: true,
            ..table(&[7.0, 60.0, 60.0], false)
        };
        let (placed, _) = run(&[tall, caption(2, false)]);
        assert_eq!(pages_of(&placed, 0), [0, 0, 1]);
        assert_eq!(pages_of(&placed, 1), [1, 1]);
    }

    #[test]
    fn the_last_lines_of_a_long_caption_stay_together_over_a_table() {
        // They open a page with room for the header and one row under them,
        // not two.
        let long = Flow {
            keep: true,
            ..para(7)
        };
        let units = [L, 4.0 * L, 4.0 * L];
        let (placed, _) = run(&[long, table(&units, true)]);
        assert_eq!(pages_of(&placed, 0), [0, 0, 0, 0, 0, 1, 1]);
        assert_eq!(pages_of(&placed, 1), [1, 1, 2]);
    }

    #[test]
    fn a_table_too_tall_for_the_rest_of_its_captions_page_starts_there() {
        // Under the caption the header and one row fit: with no text above
        // them, moving on would leave the caption alone.
        let units = [26.0, 60.0, 60.0, 60.0];
        let (placed, _) = run(&[para(1), caption(1, true), table(&units, true)]);
        assert_eq!(pages_of(&placed, 0), [0]);
        assert_eq!(pages_of(&placed, 1), [1]);
        assert_eq!(pages_of(&placed, 2), [1, 1, 2, 3]);
    }

    #[test]
    fn a_table_leaves_no_header_without_a_row_under_a_heading() {
        // The header fits under the heading, the first row does not.
        let tall = table(&[26.0, 110.0, 19.0, 19.0], true);
        let (placed, _) = run(&[heading(true), tall]);
        assert_eq!(pages_of(&placed, 1), [1, 1, 2, 2]);
    }

    #[test]
    fn text_after_a_table_returns_to_the_grid() {
        let grid = Flow {
            grid_after: true,
            ..table(&[19.0, 19.0, 19.0], false)
        };
        let (placed, _) = run(&[para(2), grid, para(2)]);
        let next = placed.iter().find(|p| p.flow == 2).unwrap();
        // The table ends at 28 + 57 = 85: half a leading on, the next grid
        // line is 98.
        assert_eq!(next.y, 98.0);
    }

    #[test]
    fn a_turned_table_has_pages_of_its_own() {
        let turned = Flow {
            turned: true,
            ..table(&rows(26.0, 6), true)
        };
        let (placed, pages) = paginate(&[para(2), turned, para(2)], 0.0, 10.0 * L, 100.0);
        assert_eq!(pages_of(&placed, 0), [0, 0]);
        let table: Vec<&Placed> = placed.iter().filter(|p| p.flow == 1).collect();
        assert_eq!(table[0].page, 1);
        assert_eq!(table[0].y, 0.0);
        // 26 + 3 · 19 fits the turned frame of 100: the rest goes on, its
        // header repeated.
        assert!(table.iter().any(|p| p.repeat && p.page == 2));
        assert!(
            table
                .iter()
                .all(|p| p.y + 19.0 <= 100.0 + 1e-3 || p.line == 0)
        );
        let after = pages_of(&placed, 2);
        assert_eq!(after[0], pages - 1);
        assert!(after[0] > table.last().unwrap().page);
        assert_eq!(placed.iter().find(|p| p.flow == 2).unwrap().y, 0.0);
    }

    #[test]
    fn a_unit_taller_than_the_page_still_advances() {
        let (placed, _) = run(&[para(3), table(&[26.0, 200.0, 19.0, 19.0], true)]);
        assert_eq!(
            placed.iter().filter(|p| p.flow == 1 && !p.repeat).count(),
            4
        );
    }

    #[test]
    fn a_figure_moves_on_with_the_caption_after_it() {
        // The figure fits at lines 5–9, its caption would not.
        let (placed, pages) = run(&[para(4), figure(5.0, true), caption(2, false)]);
        assert_eq!(per_page(&placed, pages), [4, 3]);
    }

    #[test]
    fn a_caption_moves_on_with_the_figure_after_it() {
        let (placed, pages) = run(&[para(4), caption(2, true), figure(5.0, false)]);
        assert_eq!(per_page(&placed, pages), [4, 3]);
    }

    #[test]
    fn a_caption_is_not_split() {
        let (placed, pages) = run(&[para(4), figure(3.0, true), caption(4, false)]);
        assert_eq!(per_page(&placed, pages), [4, 5]);
    }

    #[test]
    fn a_heading_keeps_a_figure_and_its_caption() {
        let (placed, pages) = run(&[
            para(2),
            heading(false),
            figure(5.0, true),
            caption(1, true),
            caption(2, false),
        ]);
        assert_eq!(per_page(&placed, pages), [2, 5]);
    }

    #[test]
    fn the_keeping_ends_with_the_caption() {
        // Figure and caption fill lines 5–9; the paragraph after them
        // owes them nothing and moves on alone.
        let (placed, pages) = run(&[para(4), figure(4.0, true), caption(1, false), para(5)]);
        assert_eq!(per_page(&placed, pages), [6, 5]);
    }

    #[test]
    fn a_figure_without_a_caption_still_lets_text_follow_on() {
        let (placed, pages) = run(&[para(4), figure(5.0, false), para(3)]);
        assert_eq!(per_page(&placed, pages), [5, 3]);
    }

    fn run(flows: &[Flow]) -> (Vec<Placed>, usize) {
        paginate(flows, 0.0, 10.0 * L, 10.0 * L)
    }

    fn per_page(placed: &[Placed], pages: usize) -> Vec<usize> {
        (0..pages)
            .map(|p| placed.iter().filter(|l| l.page == p).count())
            .collect()
    }

    fn of_flow(placed: &[Placed], flow: usize) -> Vec<usize> {
        let mut v = vec![0; placed.iter().map(|l| l.page).max().map_or(1, |m| m + 1)];
        for l in placed.iter().filter(|l| l.flow == flow) {
            v[l.page] += 1;
        }
        v
    }

    #[test]
    fn no_paragraph_leaves_one_line_at_the_foot() {
        let (placed, pages) = run(&[para(9), para(3)]);
        assert_eq!(per_page(&placed, pages), [9, 3]);
    }

    #[test]
    fn no_paragraph_leaves_one_line_at_the_head() {
        // 7 + 4: three fit, which would leave one behind; two go.
        let (placed, pages) = run(&[para(7), para(4)]);
        assert_eq!(per_page(&placed, pages), [9, 2]);
        assert_eq!(of_flow(&placed, 1), [2, 2]);
    }

    #[test]
    fn a_short_paragraph_that_would_split_moves_whole() {
        let (placed, pages) = run(&[para(8), para(3)]);
        assert_eq!(per_page(&placed, pages), [8, 3]);
        let (placed, pages) = run(&[para(9), para(2)]);
        assert_eq!(per_page(&placed, pages), [9, 2]);
    }

    #[test]
    fn a_single_line_that_does_not_fit_moves() {
        let (placed, pages) = run(&[para(10), para(1)]);
        assert_eq!(per_page(&placed, pages), [10, 1]);
    }

    #[test]
    fn a_heading_takes_two_lines_with_it() {
        // Heading on line 9 with room for one more line: it moves.
        let (placed, pages) = run(&[para(8), heading(false), para(3)]);
        assert_eq!(per_page(&placed, pages), [8, 4]);
        assert_eq!(placed[8].page, 1);
        assert_eq!(placed[8].flow, 1);
    }

    #[test]
    fn a_heading_stays_when_two_lines_follow_it() {
        let (placed, pages) = run(&[para(6), heading(false), para(5)]);
        assert_eq!(per_page(&placed, pages), [10, 2]);
        assert_eq!(placed[6].page, 0);
    }

    #[test]
    fn a_heading_before_a_short_paragraph_needs_all_of_it() {
        let (placed, pages) = run(&[para(8), heading(false), para(1)]);
        assert_eq!(per_page(&placed, pages), [10]);
        let (placed, pages) = run(&[para(9), heading(false), para(1)]);
        assert_eq!(per_page(&placed, pages), [9, 2]);
    }

    #[test]
    fn a_level_one_heading_starts_a_page() {
        let (placed, pages) = run(&[para(2), heading(true), para(2)]);
        assert_eq!(per_page(&placed, pages), [2, 3]);
        assert_eq!(placed[2].page, 1);
        assert_eq!(placed[2].y, 0.0);
    }

    #[test]
    fn a_level_one_heading_first_on_its_page_adds_no_page() {
        let (placed, pages) = run(&[heading(true), para(2)]);
        assert_eq!(pages, 1);
        assert_eq!(per_page(&placed, pages), [3]);
        // And after a page break caused by a full page.
        let (_, pages) = run(&[para(10), heading(true), para(2)]);
        assert_eq!(pages, 2);
    }

    #[test]
    fn a_paragraph_longer_than_a_page_splits() {
        let (placed, pages) = run(&[para(25)]);
        assert_eq!(per_page(&placed, pages), [10, 10, 5]);
        assert!(placed.windows(2).all(|w| w[0].line + 1 == w[1].line));
        let (placed, pages) = run(&[para(21)]);
        assert_eq!(per_page(&placed, pages), [10, 9, 2]);
    }

    #[test]
    fn a_long_flow_is_not_read_again_for_every_page() {
        for keep in [false, true] {
            let n = 20_000;
            let long = Flow { keep, ..para(n) };
            READ.set(0);
            let (placed, pages) = run(&[long, para(3)]);
            assert_eq!((placed.len(), pages), (n + 3, 2001));
            assert!(READ.get() <= 3 * n, "keep {keep}: {} read", READ.get());
        }
    }

    #[test]
    fn nothing_gives_one_blank_page() {
        let (placed, pages) = run(&[]);
        assert!(placed.is_empty());
        assert_eq!(pages, 1);
    }

    #[test]
    fn lines_without_content_are_skipped() {
        let (placed, pages) = run(&[heading(true), para(0), para(1)]);
        assert_eq!((placed.len(), pages), (2, 1));
    }

    #[test]
    fn space_before_is_dropped_at_the_top_and_kept_elsewhere() {
        let mut spaced = para(2);
        spaced.before = 7.0;
        spaced.after = 3.0;
        let mut second = para(2);
        second.before = 7.0;
        let (placed, _) = run(&[spaced, second]);
        assert_eq!(placed[0].y, 0.0);
        assert_eq!(placed[2].y, 2.0 * L + 3.0 + 7.0);
    }

    #[test]
    fn space_before_is_dropped_after_a_page_break() {
        let mut second = para(3);
        second.before = 7.0;
        let (placed, _) = run(&[para(9), second]);
        assert_eq!(placed[9].page, 1);
        assert_eq!(placed[9].y, 0.0);
    }

    #[test]
    fn a_top_offset_shifts_every_line() {
        let (placed, _) = paginate(&[para(2)], 56.0, 10.0 * L, 10.0 * L);
        assert_eq!(placed[0].y, 56.0);
        assert_eq!(placed[1].y, 56.0 + L);
    }

    #[test]
    fn a_line_taller_than_the_page_is_placed_alone_not_looped_on() {
        let flows = [Flow {
            lines: vec![200.0, 200.0, 200.0],
            ..para(0)
        }];
        let (placed, pages) = run(&flows);
        assert_eq!(placed.len(), 3);
        assert_eq!(pages, 3);
    }

    /// A heading of `n` lines, taller than the page.
    fn tall_heading(n: usize) -> Flow {
        Flow {
            tall: true,
            keep: true,
            ..para(n)
        }
    }

    #[test]
    fn a_heading_taller_than_the_page_goes_on_over_the_next() {
        let (placed, _) = run(&[para(3), tall_heading(24), para(3)]);
        let expected: Vec<usize> = [[0; 7].as_slice(), &[1; 10], &[2; 7]].concat();
        assert_eq!(pages_of(&placed, 1), expected);
        assert_eq!(pages_of(&placed, 2), [2; 3]);
        // Two of its lines open it, and no line of it is alone.
        let (placed, _) = run(&[para(9), tall_heading(21), para(3)]);
        let expected: Vec<usize> = [[1; 10].as_slice(), &[2; 9], &[3; 2]].concat();
        assert_eq!(pages_of(&placed, 1), expected);
        // A heading over it stays with its first lines.
        let (placed, _) = run(&[para(6), heading(false), tall_heading(12), para(3)]);
        assert_eq!(pages_of(&placed, 1), [0]);
        assert_eq!(pages_of(&placed, 2)[..4], [0, 0, 0, 1]);
    }

    #[test]
    fn a_tall_headings_last_lines_go_on_with_what_follows_it() {
        // One line is left under it, and what follows needs two.
        let (placed, _) = run(&[tall_heading(19), para(3)]);
        let expected: Vec<usize> = [[0; 10].as_slice(), &[1; 7], &[2; 2]].concat();
        assert_eq!(pages_of(&placed, 0), expected);
        assert_eq!(pages_of(&placed, 1), [2; 3]);
        // A figure that has room with two of them.
        let (placed, _) = run(&[tall_heading(15), figure(8.0, false)]);
        assert_eq!(pages_of(&placed, 0)[10..], [1, 1, 1, 2, 2]);
        assert_eq!(pages_of(&placed, 1), [2]);
        // One that has not: they stay, as do three, two of which would
        // leave one alone.
        for (lines, height) in [(15, 9.0), (12, 9.0), (13, 8.0)] {
            let (placed, _) = run(&[tall_heading(lines), figure(height, false)]);
            assert!(pages_of(&placed, 0)[10..].iter().all(|&p| p == 1));
            assert_eq!(pages_of(&placed, 1), [2], "{lines}");
        }
    }

    #[test]
    fn a_tall_heading_is_not_read_again_for_every_page() {
        let n = 20_000;
        READ.set(0);
        let (placed, pages) = run(&[heading(true), tall_heading(n), para(3)]);
        assert_eq!((placed.len(), pages), (n + 4, 2001));
        assert!(READ.get() <= 3 * n, "{} read", READ.get());
    }

    #[test]
    fn what_is_not_split_overflows_a_page_it_is_taller_than() {
        let flows = [
            para(1),
            Flow {
                lines: vec![100.0, 100.0],
                split: false,
                keep: true,
                ..para(0)
            },
            para(2),
        ];
        let (placed, pages) = run(&flows);
        assert_eq!(placed.len(), 5);
        assert_eq!(pages, 3);
        assert_eq!(placed[1].page, 1);
        assert_eq!(placed[2].page, 1);
    }

    #[test]
    fn a_table_kept_with_its_caption_after_starts_where_it_fits() {
        // A caption over it, the table (split, kept with the caption
        // under it), that caption: the table breaks over the page, so
        // only its end need keep with the caption after.
        let over = Flow {
            split: false,
            keep: true,
            ..para(1)
        };
        let table = Flow {
            keep: true,
            min_start: 3,
            ..para(12)
        };
        let after = Flow {
            split: false,
            ..para(1)
        };
        let (placed, _) = run(&[para(2), over, table, after]);
        assert_eq!(placed[2].page, 0, "the caption over it");
        assert_eq!(placed[3].page, 0, "the table's first unit");
        assert_eq!(placed.last().unwrap().page, 1);
    }

    #[test]
    fn chained_headings_move_together_with_the_paragraph() {
        // h2 at line 9, h3 at line 10, paragraph does not fit.
        let (placed, pages) = run(&[para(8), heading(false), heading(false), para(3)]);
        assert_eq!(per_page(&placed, pages), [8, 5]);
        assert_eq!(placed[8].page, 1);
    }

    #[test]
    fn the_last_of_a_page_of_headings_goes_with_its_text() {
        // Sixteen `<h3>`, their space around them, fill 31 lines.
        let h3 = || Flow {
            before: L / 2.0,
            after: L / 2.0,
            ..heading(false)
        };
        for headings in 14..20 {
            let mut flows: Vec<Flow> = (0..headings).map(|_| h3()).collect();
            flows.push(para(5));
            let (placed, _) = paginate(&flows, 0.0, 31.0 * L, 31.0 * L);
            let text = pages_of(&placed, headings);
            assert_eq!(pages_of(&placed, headings - 1)[0], text[0], "{headings}");
            assert_eq!(text[0], text[1], "{headings}: two lines of it at least");
        }
    }

    #[test]
    fn a_figure_under_a_heading_moves_on_with_a_caption_that_has_no_room() {
        let (placed, _) = run(&[heading(true), figure(8.0, true), caption(2, false)]);
        assert_eq!(pages_of(&placed, 1), [1]);
        assert_eq!(pages_of(&placed, 2), [1, 1]);
        // Nowhere is there room for both: the figure stays.
        let (placed, _) = run(&[heading(true), figure(9.0, true), caption(2, false)]);
        assert_eq!(pages_of(&placed, 1), [0]);
    }

    #[test]
    fn a_heading_looks_past_an_empty_flow() {
        let (placed, pages) = run(&[para(9), heading(false), para(0), para(3)]);
        assert_eq!(per_page(&placed, pages), [9, 4]);
    }

    #[test]
    fn invariants_hold_over_many_shapes() {
        let heights = [14.0, 14.0, 14.0, 30.0, 200.0];
        let (top, height) = (20.0, 140.0);
        let mut rng = Lcg(7);
        for case in 0..400 {
            let count = 1 + rng.below(7);
            let flows: Vec<Flow> = (0..count)
                .map(|_| {
                    let heading = rng.below(3) == 0;
                    let whole = heading || rng.below(4) == 0;
                    let n = rng.below(13);
                    Flow {
                        lines: (0..if whole { n.min(2) } else { n })
                            .map(|_| heights[rng.below(heights.len())])
                            .collect(),
                        before: [0.0, 7.0, 14.0][rng.below(3)],
                        after: [0.0, 7.0][rng.below(2)],
                        split: !whole,
                        keep: heading || (whole && rng.below(2) == 0),
                        new_page: rng.below(5) == 0,
                        ..Flow::plain(Vec::new(), false, false, false)
                    }
                })
                .collect();
            let (placed, pages) = paginate(&flows, top, height, height);
            let expect: Vec<(usize, usize)> = flows
                .iter()
                .enumerate()
                .flat_map(|(i, f)| (0..f.lines.len()).map(move |l| (i, l)))
                .collect();
            let got: Vec<(usize, usize)> = placed.iter().map(|p| (p.flow, p.line)).collect();
            assert_eq!(got, expect, "case {case}: every line once, in order");
            assert!(
                placed.windows(2).all(|w| w[0].page <= w[1].page),
                "case {case}"
            );
            assert!(placed.iter().all(|p| p.page < pages), "case {case}");
            for (idx, p) in placed.iter().enumerate() {
                let h = flows[p.flow].lines[p.line];
                if p.y + h > top + height + 1e-3 {
                    // Only a first line on a page (or a heading starting
                    // one) may overflow.
                    let first = placed
                        .iter()
                        .position(|q| q.page == p.page)
                        .expect("page has a line");
                    let ok = first == idx || (!flows[p.flow].split && placed[first].flow == p.flow);
                    assert!(ok, "case {case}: overflow of line {idx}");
                }
            }
            // A kept flow is never last on its page when its next flow
            // starts on the following page, but where flows that keep fill
            // the page from its top and what it keeps has no room there.
            for (i, f) in flows.iter().enumerate() {
                if !f.keep || f.lines.is_empty() {
                    continue;
                }
                let last = placed.iter().rev().find(|p| p.flow == i).unwrap();
                let first = placed.iter().find(|p| p.flow == i).unwrap();
                let Some(nj) = (i + 1..flows.len()).find(|&j| !flows[j].lines.is_empty()) else {
                    continue;
                };
                if flows[nj].new_page {
                    continue;
                }
                let next = placed.iter().find(|p| p.flow == nj).unwrap();
                if next.page > last.page {
                    let alone = (0..=i).all(|j| {
                        flows[j].keep || !placed.iter().any(|p| p.flow == j && p.page == last.page)
                    });
                    // Through all it keeps, to the lines that must open
                    // what is split.
                    let mut end = last.y + f.lines[last.line] + f.after;
                    for next in flows[nj..].iter().filter(|n| !n.lines.is_empty()) {
                        let need = match (next.split, next.lines.len()) {
                            (true, n) if n > 3 => 2,
                            (_, n) => n,
                        };
                        end += next.before + next.lines[..need].iter().sum::<f32>();
                        if next.split || !next.keep || end > top + height {
                            break;
                        }
                        end += next.after;
                    }
                    assert!(
                        alone && first.page == last.page && end > top + height,
                        "case {case}: heading {i} stranded"
                    );
                }
            }
        }
    }

    /// Paragraphs, headings (some taller than a page), captions and tables,
    /// upright and sideways.
    fn any_flows(rng: &mut Lcg) -> Vec<Flow> {
        let mut flows = Vec::new();
        for _ in 0..1 + rng.below(8) {
            let mut flow = match rng.below(6) {
                0 | 1 => para(rng.below(25)),
                2 => Flow {
                    after: 7.0,
                    ..heading(rng.one_in(6))
                },
                3 => Flow {
                    tall: true,
                    split: true,
                    keep: true,
                    ..para(11 + rng.below(12))
                },
                4 => caption(1 + rng.below(3), rng.one_in(2)),
                _ => {
                    let head = rng.one_in(2);
                    let mut units = vec![if head { 26.0 } else { 2.0 }];
                    for _ in 0..1 + rng.below(20) {
                        units.push(rng.pick(&[19.0, 19.0, 19.0, 33.0, 47.0]));
                    }
                    Flow {
                        min_start: 3,
                        keep: rng.one_in(3),
                        grid_after: true,
                        turned: rng.one_in(3),
                        ..table(&units, head)
                    }
                }
            };
            flow.before = rng.pick(&[0.0, 7.0, 14.0]);
            flows.push(flow);
        }
        flows
    }

    /// Whether it can go on without its last two lines, to leave them with
    /// what it keeps.
    fn gives_lines(f: &Flow) -> bool {
        f.split && f.lines.len() >= f.min_start + 2
    }

    /// What must be on the page where `flows` start, at most: the lines that
    /// open one that is split, all of another, and what it then keeps.
    fn opening(flows: &[Flow]) -> f32 {
        let Some(f) = flows.first() else { return 0.0 };
        let n = f.lines.len();
        let (lines, all) = if gives_lines(f) {
            (f.min_start, false)
        } else {
            (n, true)
        };
        let own = f.before + f.lines[..lines].iter().sum::<f32>();
        let rest = if all && f.keep {
            f.after + L + opening(&flows[1..])
        } else {
            0.0
        };
        own + rest
    }

    #[test]
    fn the_space_after_a_table_is_at_most_what_was_calculated() {
        let after = Flow {
            grid_after: true,
            ..para(1)
        };
        let spaces = (0..1400).map(|n| {
            let y = 20.0 + n as f32 / 10.0;
            y_after(&after, y, 20.0, L) - y
        });
        let most = spaces.fold(0.0, f32::max);
        let calculated = most_after(L);
        assert!(most <= calculated + 0.01, "{most}");
        assert!(most > calculated - 0.2, "{most}");
    }

    /// What is under headings that open the document starts where
    /// [`room_over`] says, on the page of those it counts.
    #[test]
    fn headings_take_the_room_that_was_calculated() {
        let (top, height) = (20.0, 10.0 * L);
        let (mut counted, mut left, mut talls) = (0, 0, 0);
        for seed in seeds(0..3000) {
            let rng = &mut Lcg::of_seed(seed);
            let mut flows: Vec<Flow> = (0..1 + rng.below(4))
                .map(|n| Flow {
                    lines: vec![rng.pick(&[L, 20.0, 31.0]); rng.pick(&[1, 1, 2, 3])],
                    before: rng.pick(&[0.0, 7.0, 14.0]),
                    after: 7.0,
                    new_page: n > 0 && rng.one_in(8),
                    ..heading(false)
                })
                .collect();
            if rng.one_in(3) {
                let tall = flows.last_mut().unwrap();
                tall.lines = vec![L; 11 + rng.below(12)];
                (tall.tall, tall.split) = (true, true);
            }
            let heads = flows.len();
            // As a figure is: made less tall for the headings, to a point.
            let (least, wanted) = (
                rng.pick(&[2.0, 3.0, 5.0]) * L,
                rng.pick(&[1.0, 6.0, 10.0]) * L,
            );
            let most = height - wanted.min(least);
            let copies = flows.iter().rev().map(|f| Flow {
                lines: f.lines.clone(),
                ..*f
            });
            let room = room_over(copies, 7.0, most);
            let full = wanted >= height - room;
            flows.push(Flow {
                before: 7.0,
                ..figure(wanted.min(height - room) / L, false)
            });
            let (placed, _) = paginate(&flows, top, height, height);
            let at = placed.iter().find(|p| p.flow == heads).unwrap();
            let case = || {
                let lines = flows.iter().map(|f| (&f.lines, f.before, f.new_page));
                format!("seed {seed}: {:?}", lines.collect::<Vec<_>>())
            };
            let over: Vec<&Placed> = (placed.iter())
                .filter(|p| p.page == at.page && p.flow < heads)
                .collect();
            let real = at.y - top;
            let foot = at.y + flows[heads].lines[0];
            assert!(foot <= top + height + 0.01, "too low, {}", case());
            if over.iter().any(|p| flows[p.flow].tall) {
                // More of its lines may be there if there is room to spare.
                talls += usize::from(full);
                assert!(!full || real <= room + 0.01, "{real} of {room}, {}", case());
            } else {
                assert!((real - room).abs() < 0.01, "{real} not {room}, {}", case());
            }
            counted += usize::from(room > 0.0);
            left += usize::from(room > 0.0 && placed[0].page < at.page);
        }
        let all = std::env::var("NOIDO_SEEDS").is_err();
        assert!(!all || counted > 0 && left > 0 && talls > 0);
    }

    /// As [`any_flows`] has them, on pages of ten lines, sideways of eight.
    #[test]
    fn tables_and_tall_headings_break_by_the_rules() {
        let (top, height, turned_height) = (20.0, 10.0 * L, 8.0 * L);
        let (mut broken, mut kept) = (0, 0);
        let seeds = seeds(0..3000);
        for seed in seeds.clone() {
            let flows: Vec<Flow> = any_flows(&mut Lcg::of_seed(seed))
                .into_iter()
                .filter(|f| !f.lines.is_empty())
                .collect();
            if flows.is_empty() {
                continue;
            }
            let (placed, pages) = paginate(&flows, top, height, turned_height);
            let case = || {
                let flows = flows.iter().enumerate().map(|(i, f)| {
                    format!(
                        "{i}: {:?}{}{}{}{}{} before {}: pages {:?}\n",
                        f.lines,
                        if f.is_table() { " table" } else { "" },
                        if f.head.is_some() { " head" } else { "" },
                        if f.keep { " keep" } else { "" },
                        if f.turned { " turned" } else { "" },
                        if f.new_page { " new page" } else { "" },
                        f.before,
                        pages_of(&placed, i),
                    )
                });
                format!("seed {seed}\n{}", flows.collect::<String>())
            };

            let lines = placed.iter().filter(|p| !p.repeat);
            let lines: Vec<(usize, usize)> = lines.map(|p| (p.flow, p.line)).collect();
            let each = (flows.iter().enumerate())
                .flat_map(|(i, f)| (0..f.lines.len()).map(move |line| (i, line)));
            assert_eq!(lines, each.collect::<Vec<_>>(), "once each, {}", case());
            assert!(placed.is_sorted_by_key(|p| p.page), "in order, {}", case());

            for page in 0..pages {
                let on: Vec<&Placed> = placed.iter().filter(|p| p.page == page).collect();
                assert!(!on.is_empty(), "page {page} is empty, {}", case());
                let turned = flows[on[0].flow].turned;
                let (start, end) = if turned {
                    (0.0, turned_height)
                } else {
                    (top, top + height)
                };
                assert_eq!(on[0].y, start, "page {page}, {}", case());
                for p in &on {
                    assert_eq!(flows[p.flow].turned, turned, "page {page}, {}", case());
                    let foot = p.y + flows[p.flow].lines[p.line];
                    assert!(foot <= end + 0.01, "page {page} is too full, {}", case());
                }
                for two in on.windows(2) {
                    let foot = two[0].y + flows[two[0].flow].lines[two[0].line];
                    assert!(foot <= two[1].y + 0.01, "over each other, {}", case());
                }
                // A header again, only where its table goes on.
                let goes_on = on.iter().find(|p| !p.repeat).unwrap();
                let again = flows[goes_on.flow].head.is_some() && goes_on.line > 0;
                let repeats: Vec<bool> = on.iter().map(|p| p.repeat).collect();
                assert_eq!(repeats[0], again, "page {page}'s header, {}", case());
                assert!(!repeats[1..].contains(&true), "page {page}, {}", case());
            }

            for (i, f) in flows.iter().enumerate() {
                let at = pages_of(&placed, i);
                let (first, last) = (at[0], *at.last().unwrap());
                let on = |page| at.iter().filter(|&&p| p == page).count();
                if first < last {
                    broken += 1;
                    let opens = placed.iter().find(|p| p.page == first).unwrap().flow;
                    let led = flows[opens..i].iter().all(|f| f.keep);
                    let least = if led { f.least() } else { f.min_start };
                    // Its two tallest rows have room under its header.
                    let mut rows = f.lines[1..].to_vec();
                    rows.sort_by(|a, b| b.total_cmp(a));
                    let full = if f.turned { turned_height } else { height };
                    let roomy =
                        !f.is_table() || f.lines[0] + rows.iter().take(2).sum::<f32>() <= full;
                    if roomy {
                        assert!(on(first) >= least, "{i} opens short, {}", case());
                    }
                    // One goes on alone only if the page before had none to
                    // give it: of three rows, two have room there.
                    let whole = if last - 1 == first { f.min_start } else { 2 };
                    let to_spare = on(last - 1) > whole;
                    if roomy && !f.keep && to_spare {
                        assert!(on(last) >= 2, "{i} ends short, {}", case());
                    }
                }
                let Some(next) = flows.get(i + 1) else {
                    continue;
                };
                if !f.keep || next.new_page || next.turned != f.turned {
                    continue;
                }
                // All that goes to the next page if this does.
                let mut together = opening(&flows[i + 1..]) + f.after + L;
                let mut from = i;
                while !gives_lines(&flows[from])
                    && !flows[from].new_page
                    && from > 0
                    && flows[from - 1].keep
                    && flows[from - 1].turned == f.turned
                {
                    from -= 1;
                }
                for f in &flows[from..=i] {
                    together += if gives_lines(f) {
                        // Not two of the last three lines of a heading.
                        let ends = if f.tall { 3 } else { 2 };
                        let ends = &f.lines[f.lines.len() - ends..];
                        f.head.unwrap_or(0.0) + ends.iter().sum::<f32>() + f.after
                    } else {
                        f.before + f.lines.iter().sum::<f32>() + f.after
                    };
                }
                if together <= if f.turned { turned_height } else { height } {
                    kept += 1;
                    let next = pages_of(&placed, i + 1)[0];
                    assert_eq!(next, last, "{i} is left behind, {}", case());
                }
            }
        }
        let few = seeds.end - seeds.start < 3000;
        assert!(
            few || broken > 0 && kept > 0,
            "{broken} broken, {kept} kept"
        );
    }
}
