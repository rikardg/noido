//! Knuth–Plass line breaking: choose every break in a paragraph together,
//! minimising the total demerits of its lines.

pub(crate) const INFINITY: i32 = 10_000;

/// The widest finite tolerance. A stretch of the measure's share of one in
/// this many takes any short line within it.
pub(crate) const LOOSEST: f32 = 20.0;
/// How far a line that is left short counts as stretched: about as far as
/// one with the widest gaps that a line is stretched to.
pub(crate) const SHORT: f32 = 9.5;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Item {
    /// Something that is set as is: `cluster` indexes the caller's clusters
    /// (`None` for the paragraph indent).
    Box { width: f32, cluster: Option<usize> },
    /// A space that may stretch or shrink; a break may follow a box here.
    Glue {
        width: f32,
        stretch: f32,
        shrink: f32,
        cluster: Option<usize>,
    },
    /// A possible break that costs `penalty`; `width` is set only when the
    /// break is taken (the hyphen). Flagged breaks are hyphens: two in a row
    /// cost extra.
    Penalty {
        width: f32,
        penalty: i32,
        flagged: bool,
    },
}

#[derive(Clone, Copy)]
struct Node {
    position: usize,
    fitness: u8,
    width: f32,
    stretch: f32,
    shrink: f32,
    demerits: f64,
    previous: Option<usize>,
}

pub(crate) struct Params {
    /// The largest adjustment ratio allowed: 1 is all of the stretch.
    pub(crate) tolerance: f32,
    pub(crate) line_penalty: f64,
    pub(crate) flagged_demerits: f64,
    pub(crate) fitness_demerits: f64,
    /// Ragged text's stretch at the end of each line, as TeX's
    /// `\rightskip` (0 for justified text). Used only when the lines
    /// cannot be set within tolerance by their own spaces.
    pub(crate) right_stretch: f32,
    /// Whether a line of justified text may be short where its neighbours
    /// are too wide to share it, rather than one too long being taken.
    pub(crate) short_lines: bool,
    /// The largest tolerance that is tried before lines may be short, by
    /// their `right_stretch`.
    pub(crate) own_stretch: f32,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            tolerance: 2.0,
            line_penalty: 10.0,
            flagged_demerits: 3000.0,
            fitness_demerits: 100.0,
            right_stretch: 0.0,
            short_lines: false,
            own_stretch: LOOSEST,
        }
    }
}

/// The chosen breaks (item indices) and each line's adjustment ratio. The
/// last break is the paragraph's end, so `items` must end with a forced
/// break (a penalty of `-INFINITY`).
///
/// A paragraph with no good breaks is still set: the tolerance is relaxed
/// step by step, and the last pass accepts any line, overfull ones too,
/// taking the least bad. Ragged text gets its lines' right stretch before
/// that last pass. Justified text gets enough of one for any short line
/// there, if `short_lines` says so: a line of one word is then a short line
/// and not an impossible one.
///
/// The ratios are of the lines' own spaces, the right stretch left out.
/// A ratio is never below -1: a line that cannot shrink enough overflows
/// the measure instead, and the glue is not squeezed past its shrink. Large
/// positive ratios are returned as they are; only the demerits cap them.
pub(crate) fn breaks(items: &[Item], line_width: f32, params: &Params) -> Vec<(usize, f32)> {
    #[cfg(test)]
    RUNS.set(RUNS.get() + 1);
    if items.is_empty() {
        return Vec::new();
    }
    debug_assert!(
        matches!(items[items.len() - 1], Item::Penalty { penalty, .. } if penalty == -INFINITY),
        "a paragraph ends with a forced break"
    );
    let tolerances = [params.tolerance, 4.0, LOOSEST];
    let right = params.right_stretch;
    let own = (tolerances.into_iter())
        .filter(|&t| t <= params.own_stretch)
        .map(|t| (t, 0.0));
    let ragged = tolerances.map(|t| (t, right));
    let passes = own
        .chain(ragged.into_iter().filter(|_| right > 0.0))
        // Justified: a line may be short, as a word alone on it is when
        // its neighbours are too wide to share it.
        .chain(
            [(LOOSEST, line_width / LOOSEST)]
                .into_iter()
                .filter(|_| params.short_lines && right == 0.0),
        )
        .chain([(f32::INFINITY, right)]);
    for (tolerance, right) in passes {
        if let Some(b) = try_breaks(items, line_width, params, tolerance, right) {
            return b;
        }
    }
    // Even the last pass found nothing: the paragraph has no forced end.
    let end = items.len() - 1;
    vec![(end, ratio_of(items, 0, end, line_width))]
}

#[cfg(test)]
thread_local! {
    /// How many lines were weighed, and paragraphs broken.
    pub(crate) static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn try_breaks(
    items: &[Item],
    line_width: f32,
    params: &Params,
    tolerance: f32,
    right_stretch: f32,
) -> Option<Vec<(usize, f32)>> {
    // The last pass takes any line, overfull ones too.
    let anything = tolerance.is_infinite();
    let mut nodes = vec![Node {
        position: 0,
        fitness: 1,
        width: 0.0,
        stretch: 0.0,
        shrink: 0.0,
        demerits: 0.0,
        previous: None,
    }];
    let mut active = vec![0usize];
    let (mut w, mut y, mut z) = (0.0f32, 0.0f32, 0.0f32);

    for (i, item) in items.iter().enumerate() {
        let candidate = match *item {
            Item::Box { .. } => None,
            Item::Glue { .. } => matches!(items.get(i.wrapping_sub(1)), Some(Item::Box { .. }))
                .then_some((0, 0.0, false)),
            Item::Penalty {
                width,
                penalty,
                flagged,
            } => (penalty < INFINITY).then_some((penalty, width, flagged)),
        };
        if let Some((penalty, pwidth, flagged)) = candidate {
            let mut best: [Option<(f64, usize)>; 4] = [None; 4];
            let mut keep = Vec::with_capacity(active.len());
            for &a in &active {
                #[cfg(test)]
                STEPS.set(STEPS.get() + 1);
                let node = nodes[a];
                let length = w - node.width + pwidth;
                let ratio = if length < line_width {
                    let s = y - node.stretch + right_stretch;
                    if s > 0.0 {
                        (line_width - length) / s
                    } else {
                        f32::INFINITY
                    }
                } else if length > line_width {
                    let s = z - node.shrink;
                    if s > 0.0 {
                        (line_width - length) / s
                    } else {
                        f32::NEG_INFINITY
                    }
                } else {
                    0.0
                };
                if !((ratio < -1.0 && !anything) || penalty == -INFINITY) {
                    keep.push(a);
                }
                if (ratio >= -1.0 || anything) && ratio <= tolerance {
                    // An overfull line is judged by what is left over once
                    // all its glue has shrunk, so that the last pass can tell
                    // bad from worse; a loose one is capped.
                    let judged = if ratio < -1.0 {
                        let left = length - line_width - (z - node.shrink);
                        1.0 + left.max(0.0) / line_width.max(1.0) * 1000.0
                    } else {
                        ratio.min(1000.0)
                    };
                    let badness = 100.0 * (judged.abs() as f64).powi(3);
                    let mut d = (params.line_penalty + badness).powi(2);
                    if penalty >= 0 {
                        d += (penalty as f64).powi(2);
                    } else if penalty > -INFINITY {
                        d -= (penalty as f64).powi(2);
                    }
                    if flagged && was_flagged(items, node.position) {
                        d += params.flagged_demerits;
                    }
                    let fitness = if ratio < -0.5 {
                        0
                    } else if ratio <= 0.5 {
                        1
                    } else if ratio <= 1.0 {
                        2
                    } else {
                        3
                    };
                    if (fitness as i32 - node.fitness as i32).abs() > 1 {
                        d += params.fitness_demerits;
                    }
                    let total = node.demerits + d;
                    let slot = &mut best[fitness as usize];
                    if slot.is_none_or(|(t, _)| total < t) {
                        *slot = Some((total, a));
                    }
                }
            }
            active = keep;
            // What the next line starts with: the glue after the break is
            // dropped from it, so it is counted here to be taken off.
            let (mut tw, mut ty, mut tz) = (w, y, z);
            for item in &items[i..] {
                match *item {
                    Item::Box { .. } => break,
                    Item::Glue {
                        width,
                        stretch,
                        shrink,
                        ..
                    } => {
                        tw += width;
                        ty += stretch;
                        tz += shrink;
                    }
                    Item::Penalty { .. } => {}
                }
            }
            for (fitness, slot) in best.iter().enumerate() {
                if let Some((demerits, previous)) = *slot {
                    nodes.push(Node {
                        position: i,
                        fitness: fitness as u8,
                        width: tw,
                        stretch: ty,
                        shrink: tz,
                        demerits,
                        previous: Some(previous),
                    });
                    active.push(nodes.len() - 1);
                }
            }
            if active.is_empty() {
                return None;
            }
        }
        match *item {
            Item::Box { width, .. } => w += width,
            Item::Glue {
                width,
                stretch,
                shrink,
                ..
            } => {
                w += width;
                y += stretch;
                z += shrink;
            }
            Item::Penalty { .. } => {}
        }
    }

    let last = items.len() - 1;
    let end = active
        .iter()
        .copied()
        .filter(|&a| nodes[a].position == last)
        .min_by(|&a, &b| nodes[a].demerits.total_cmp(&nodes[b].demerits))?;
    let mut out = Vec::new();
    let mut at = Some(end);
    while let Some(n) = at {
        let node = nodes[n];
        if let Some(p) = node.previous {
            out.push((
                node.position,
                ratio_of(items, nodes[p].position, node.position, line_width),
            ));
        }
        at = node.previous;
    }
    out.reverse();
    Some(out)
}

/// How bad the lines are that end at `breaks`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Flaws {
    /// How far the lines go past the measure, their spaces shrunk, in all.
    pub(crate) over: f32,
    /// How far they are stretched past the first tolerance, in all.
    pub(crate) loose: f32,
}

/// A line is past the measure if it is by more than this: widths are added
/// up along the whole paragraph, and lose some of their precision.
pub(crate) const PAST: f32 = 0.1;

/// The flaws of the lines that end at `breaks`, as [`breaks`] gives them. One
/// that is left `short` counts as one stretched to [`SHORT`] at least, and
/// where lines may be short, by an `own_stretch` below the usual, none counts
/// for more; nor does one with no space.
pub(crate) fn flaws(
    items: &[Item],
    breaks: &[(usize, f32)],
    line_width: f32,
    params: &Params,
    short: &[bool],
) -> Flaws {
    let tolerance = params.tolerance;
    let most = if params.own_stretch < LOOSEST {
        SHORT
    } else {
        f32::INFINITY
    };
    let mut flaws = Flaws::default();
    let mut from = 0;
    for (&(to, ratio), &is_short) in breaks.iter().zip(short) {
        let start = line_start(items, from).min(to);
        let (width, _, shrink) = measured(&items[start..to], items[to]);
        let over = width - shrink - line_width;
        let space = |i: &Item| {
            matches!(
                i,
                Item::Glue {
                    cluster: Some(_),
                    ..
                }
            )
        };
        if over > PAST {
            flaws.over += over;
        } else if !items[start..to].iter().any(space) {
            let left = (line_width - width) / (line_width / LOOSEST);
            // The last line's end stretches.
            if to + 1 < items.len() {
                flaws.loose += (left.min(SHORT) - tolerance).max(0.0);
            }
        } else {
            let ratio = if is_short { ratio.max(SHORT) } else { ratio };
            flaws.loose += (ratio.min(most) - tolerance).max(0.0);
        }
        from = to;
    }
    flaws
}

/// The width of a line of `items` that ends at the break `end`, and how far
/// it may stretch and shrink.
fn measured(items: &[Item], end: Item) -> (f32, f32, f32) {
    let (mut w, mut y, mut z) = (0.0, 0.0, 0.0);
    for item in items {
        match *item {
            Item::Box { width, .. } => w += width,
            Item::Glue {
                width,
                stretch,
                shrink,
                ..
            } => {
                w += width;
                y += stretch;
                z += shrink;
            }
            Item::Penalty { .. } => {}
        }
    }
    if let Item::Penalty { width, .. } = end {
        w += width;
    }
    (w, y, z)
}

fn was_flagged(items: &[Item], position: usize) -> bool {
    matches!(
        items.get(position),
        Some(Item::Penalty { flagged: true, .. })
    ) && position > 0
}

/// The first item of a line that follows a break at `position`.
pub(crate) fn line_start(items: &[Item], position: usize) -> usize {
    if position == 0 {
        return 0;
    }
    let mut i = position;
    while i < items.len() && !matches!(items[i], Item::Box { .. }) {
        i += 1;
    }
    i
}

/// The adjustment ratio of the line from a break at `from` to one at `to`.
fn ratio_of(items: &[Item], from: usize, to: usize, line_width: f32) -> f32 {
    // A break just before the end can leave nothing for the line.
    let start = line_start(items, from).min(to);
    let (w, y, z) = measured(&items[start..to], items[to]);
    if w < line_width {
        if y > 0.0 { (line_width - w) / y } else { 0.0 }
    } else if z > 0.0 {
        ((line_width - w) / z).max(-1.0)
    } else {
        0.0
    }
}

/// The ratio at which only the spaces that are set stretch a short `line`,
/// which ends at the break `end`, to `line_width`; the glue with no cluster
/// has no part in it. `None` if no space could.
pub(crate) fn ratio_of_set(line: &[Item], end: Item, line_width: f32) -> Option<f32> {
    let (width, ..) = measured(line, end);
    let stretches = line.iter().map(|item| match *item {
        Item::Glue {
            stretch,
            cluster: Some(_),
            ..
        } => stretch,
        _ => 0.0,
    });
    let stretch: f32 = stretches.sum();
    (stretch > 0.0).then(|| (line_width - width) / stretch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(width: f32) -> Item {
        Item::Box {
            width,
            cluster: None,
        }
    }

    /// A space of 4: stretch half of it, shrink a third.
    fn g() -> Item {
        Item::Glue {
            width: 4.0,
            stretch: 2.0,
            shrink: 4.0 / 3.0,
            cluster: None,
        }
    }

    fn pen(width: f32, penalty: i32, flagged: bool) -> Item {
        Item::Penalty {
            width,
            penalty,
            flagged,
        }
    }

    /// The finishing glue and the forced break.
    fn end(items: &mut Vec<Item>) {
        items.push(Item::Glue {
            width: 0.0,
            stretch: 1000.0,
            shrink: 0.0,
            cluster: None,
        });
        items.push(pen(0.0, -INFINITY, false));
    }

    fn words(widths: &[f32]) -> Vec<Item> {
        let mut items = Vec::new();
        for (n, &w) in widths.iter().enumerate() {
            if n > 0 {
                items.push(g());
            }
            items.push(b(w));
        }
        end(&mut items);
        items
    }

    #[test]
    fn one_line_when_it_fits() {
        let items = words(&[10.0, 10.0, 10.0]);
        let got = breaks(&items, 100.0, &Params::default());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, items.len() - 1);
    }

    #[test]
    fn breaks_balance_lines() {
        let items = words(&[
            10.0, 11.0, 9.0, 10.0, 12.0, 8.0, 10.0, 11.0, 9.0, 10.0, 10.0, 11.0, 9.0, 10.0, 12.0,
            8.0, 10.0, 11.0,
        ]);
        let got = breaks(&items, 52.0, &Params::default());
        assert!(got.len() > 2);
        for &(_, ratio) in &got[..got.len() - 1] {
            assert!((-1.0..=1.0).contains(&ratio), "ratio {ratio}");
        }
    }

    #[test]
    fn a_hyphen_is_taken_when_it_lowers_demerits() {
        // Without the hyphen the first line would have to stretch to 3.
        let mut items = vec![
            b(30.0),
            g(),
            b(20.0),
            pen(3.0, 50, true),
            b(25.0),
            g(),
            b(10.0),
        ];
        end(&mut items);
        let got = breaks(&items, 60.0, &Params::default());
        assert_eq!(got[0].0, 3);
    }

    #[test]
    fn two_hyphens_in_a_row_cost_more() {
        // Each break can be a flagged or an unflagged penalty at the same
        // place; the lines are equal, so only the flags tell them apart.
        let mut items = vec![b(20.0), b(20.0), pen(0.0, 0, true), pen(0.0, 0, false)];
        items.extend([b(20.0), b(20.0), pen(0.0, 0, true), pen(0.0, 0, false)]);
        items.extend([b(20.0), b(20.0)]);
        end(&mut items);
        let got = breaks(&items, 40.0, &Params::default());
        assert_eq!(got.len(), 3);
        let flagged = |at: usize| matches!(items[at], Item::Penalty { flagged: true, .. });
        assert!(!(flagged(got[0].0) && flagged(got[1].0)));
    }

    #[test]
    fn an_impossible_paragraph_is_still_set() {
        let items = words(&[30.0, 200.0, 30.0, 20.0]);
        let got = breaks(&items, 100.0, &Params::default());
        assert_sane(&items, &got);
        // The wide box is on a line of its own.
        assert!(got.len() >= 2, "{got:?}");
    }

    #[test]
    fn words_too_wide_to_share_a_line_have_one_each() {
        for widths in [&[60.0, 60.0, 60.0][..], &[90.0, 30.0, 90.0, 90.0]] {
            let items = words(widths);
            let params = Params {
                short_lines: true,
                ..Params::default()
            };
            let got = breaks(&items, 100.0, &params);
            assert_eq!(got.len(), widths.len(), "{got:?}");
        }
    }

    #[test]
    fn a_loose_line_is_accepted_as_a_last_resort() {
        // A forced break after two short words: far beyond any tolerance.
        let mut items = vec![b(10.0), g(), b(10.0), pen(0.0, -INFINITY, false)];
        items.extend([b(10.0), g(), b(10.0)]);
        end(&mut items);
        let got = breaks(&items, 100.0, &Params::default());
        assert_eq!(got.iter().map(|b| b.0).collect::<Vec<_>>(), [3, 8]);
    }

    fn assert_sane(items: &[Item], got: &[(usize, f32)]) {
        assert_eq!(got.last().map(|b| b.0), Some(items.len() - 1), "{items:?}");
        assert!(got.windows(2).all(|p| p[0].0 < p[1].0), "{got:?}");
        for &(_, ratio) in got {
            assert!(ratio >= -1.0, "ratio {ratio} in {got:?}");
        }
    }

    #[test]
    fn an_overfull_line_never_squeezes_glue_past_its_shrink() {
        for widths in [
            &[30.0, 200.0, 30.0, 20.0][..],
            &[30.0, 130.0, 30.0, 20.0],
            &[90.0, 90.0, 90.0],
        ] {
            let items = words(widths);
            let got = breaks(&items, 100.0, &Params::default());
            assert_sane(&items, &got);
        }
    }

    #[test]
    fn trailing_glue_after_an_overfull_box_is_set() {
        let mut items = vec![b(18.0), b(101.0), g()];
        end(&mut items);
        let got = breaks(&items, 50.0, &Params::default());
        assert_sane(&items, &got);
    }

    #[test]
    fn random_paragraphs_are_always_set() {
        let mut seed = 12345u64;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        for _ in 0..3000 {
            let mut items = Vec::new();
            for _ in 0..next(14) + 1 {
                items.push(match next(5) {
                    0 | 1 => b(next(120) as f32 + 1.0),
                    2 => Item::Glue {
                        width: next(8) as f32,
                        stretch: next(5) as f32,
                        shrink: next(3) as f32,
                        cluster: None,
                    },
                    3 => pen(
                        next(4) as f32,
                        [-50, 0, 50, INFINITY][next(4) as usize],
                        next(2) == 0,
                    ),
                    _ => b(next(20) as f32 + 1.0),
                });
            }
            end(&mut items);
            let width = 20.0 + next(80) as f32;
            let got = breaks(&items, width, &Params::default());
            assert_sane(&items, &got);
        }
    }

    /// First-fit: each line takes as many words as fit within its shrink.
    fn greedy(items: &[Item], line_width: f32) -> Vec<(usize, f32)> {
        let last = items.len() - 1;
        let mut out = Vec::new();
        let mut from = 0;
        while from < last {
            let mut chosen = None;
            for at in from + 1..=last {
                let candidate = match items[at] {
                    Item::Glue { .. } => matches!(items[at - 1], Item::Box { .. }),
                    Item::Penalty { penalty, .. } => penalty < INFINITY,
                    Item::Box { .. } => false,
                };
                if !candidate {
                    continue;
                }
                let ratio = ratio_of(items, from, at, line_width);
                if ratio > -1.0 || chosen.is_none() {
                    chosen = Some((at, ratio));
                }
                if ratio <= -1.0 {
                    break;
                }
            }
            let (at, ratio) = chosen.unwrap();
            out.push((at, ratio));
            from = at;
        }
        out
    }

    #[test]
    fn the_whole_paragraph_is_weighed_not_each_line_in_turn() {
        // Filling the first line (to ratio -0.6) leaves a line of ratio 4.5;
        // breaking earlier keeps every line within 1.
        let items = words(&[10.0, 8.0, 9.0, 11.0, 8.0, 8.0, 12.0, 20.0, 12.0, 19.0]);
        let max = |v: &[(usize, f32)]| v.iter().fold(0.0f32, |m, r| m.max(r.1.abs()));
        let first_fit = greedy(&items, 70.0);
        let got = breaks(&items, 70.0, &Params::default());
        assert_ne!(
            got.iter().map(|b| b.0).collect::<Vec<_>>(),
            first_fit.iter().map(|b| b.0).collect::<Vec<_>>()
        );
        assert!(max(&first_fit) > 4.0, "{first_fit:?}");
        assert!(max(&got) <= 1.0, "{got:?}");
    }

    #[test]
    fn ragged_text_its_own_spaces_can_set_does_not_use_the_right_stretch() {
        // The first line ends in a hyphen (item 5) or, much shorter, at the
        // space before that word (item 3). Its own spaces reach only the
        // hyphen, each case at the next tolerance: ratios 0.25, 3 and 10.
        // With right stretch the short line is good, and has no hyphen.
        // The rest is too wide for all of it to fit on one line.
        for [first, second, part] in [[26.0, 20.0, 2.0], [20.0, 15.0, 2.0], [4.0, 4.0, 1.0]] {
            let mut items = vec![b(first), g(), b(second), g(), b(part), pen(3.0, 50, true)];
            items.push(b(50.0));
            end(&mut items);
            let ragged = Params {
                right_stretch: 60.0,
                ..Params::default()
            };
            let got = breaks(&items, 60.0, &ragged);
            assert_eq!(got, breaks(&items, 60.0, &Params::default()));
            assert_eq!(got[0].0, 5, "{got:?}");
            let stretched = try_breaks(&items, 60.0, &ragged, 2.0, 60.0).unwrap();
            assert_eq!(stretched[0].0, 3, "{stretched:?}");
        }
    }

    #[test]
    fn a_short_ragged_line_is_preferred_to_one_slightly_too_long() {
        // On one line the words are 0.07 too long with the space shrunk;
        // broken, the first line is at ratio 3 of the right stretch. The
        // last pass weighs the two and takes the long line; a pass that
        // allows no overflow has to come before it.
        let items = words(&[30.0, 27.4]);
        let ragged = Params {
            right_stretch: 10.0,
            ..Params::default()
        };
        let at = |got: Vec<(usize, f32)>| got.iter().map(|b| b.0).collect::<Vec<_>>();
        let last = try_breaks(&items, 60.0, &ragged, f32::INFINITY, 10.0).unwrap();
        assert_eq!(at(last), [4]);
        assert_eq!(at(breaks(&items, 60.0, &ragged)), [1, 4]);
    }

    #[test]
    fn a_line_with_no_space_is_as_bad_as_it_is_short() {
        let params = Params::default();
        let loose = |first: f32| {
            let mut items = vec![b(first), pen(0.0, 100, false), b(10.0)];
            end(&mut items);
            let last = items.len() - 1;
            let breaks = [(1, 0.0), (last, 0.0)];
            let flaws = flaws(&items, &breaks, 100.0, &params, &[false; 2]);
            assert_eq!(flaws.over, 0.0);
            flaws.loose
        };
        // The tolerance is of stretches of a twentieth of the measure.
        assert_eq!(loose(100.0), 0.0);
        assert_eq!(loose(100.0 - 5.0 * params.tolerance), 0.0);
        assert!((loose(85.0) - (3.0 - params.tolerance)).abs() < 1e-4);
        // It counts for no more than one with a space that is left short.
        assert_eq!(loose(20.0), SHORT - params.tolerance);
    }
}
