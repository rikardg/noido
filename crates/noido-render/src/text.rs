//! The text thread: extracts page text on its own copy of the document,
//! keeps it, and searches it, so the window never waits for either.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::ops::RangeInclusive;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;

use noido_core::{
    AnchorCheck, Anchored, Annotation, AnnotationTarget, FlowCheck, LocationMap, PageTransform,
    Quote, Walk, check, check_in_flow, quote_in_flow, requote, stands,
};
use noido_engine::{Document, PdfBytes, PdfEngine};

use crate::{Transformed, Transforms, open_transformed};
use noido_text::{Joined, PageText, Query, TextHit};

/// The most hits a search finds; past that it stops. One letter on a long
/// book would otherwise give a million.
pub const MAX_HITS: usize = 5000;

/// What the text thread reports about a search.
#[derive(Debug)]
pub enum SearchUpdate {
    /// One page searched, with its hits (possibly none).
    Page {
        generation: u64,
        page: usize,
        hits: Vec<TextHit>,
    },
    /// Every page searched, or `cut_short` at [`MAX_HITS`]. `no_text`:
    /// every page was read, and none has a character but spaces.
    /// `unread`: the text of some page could not be read, so there may be
    /// more to find.
    Done {
        generation: u64,
        cut_short: bool,
        no_text: bool,
        unread: bool,
    },
    /// A page's text, as asked for with [`TextSearcher::request_text`],
    /// and the transform the page had when it was read.
    Text {
        page: usize,
        text: Arc<PageText>,
        transform: PageTransform,
    },
    /// The document's counts, once every page is counted.
    Counts(Counted),
    /// Annotations anchored against the document's text. `asked` is the
    /// list [`TextSearcher::anchor`] was given, to compare with the
    /// window's current list.
    Anchored {
        asked: Vec<Annotation>,
        answer: Anchored,
    },
}

/// What the text thread has counted: the pages that went into the totals,
/// and how many pages there are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counted {
    pub pages: usize,
    pub counted: usize,
    pub total: noido_text::Counts,
}

impl Counted {
    /// Whether every page has been counted.
    pub fn done(&self) -> bool {
        self.counted >= self.pages
    }
}

enum Command {
    Search {
        generation: u64,
        query: Query,
        from_page: usize,
    },
    Cancel,
    Text(usize),
    Forget(usize),
    Count,
    Anchor {
        highlights: Vec<Annotation>,
        steps: Vec<Annotation>,
        fill_missing: bool,
        relocate: bool,
        /// The pages that could not be read when these were last looked for
        /// in the same text; none if they weren't, or all were read.
        unread: Vec<usize>,
    },
}

/// Handle to the text thread. Dropping it stops the thread after its
/// current page.
pub struct TextSearcher {
    commands: Sender<Command>,
    results: Receiver<SearchUpdate>,
    /// The thread has ended, and all it sent has been received.
    gone: Cell<bool>,
    generation: u64,
}

impl TextSearcher {
    /// Starts the thread; returns at once. It opens the document only when
    /// first asked for something.
    pub fn start(
        engine: Arc<dyn PdfEngine>,
        bytes: PdfBytes,
        transforms: Transforms,
        waker: Box<dyn Fn() + Send>,
    ) -> TextSearcher {
        let (commands, command_rx) = mpsc::channel();
        let (result_tx, results) = mpsc::channel();
        // Without a thread nothing is found, as when opening fails.
        let _ = thread::Builder::new()
            .name("noido-text".into())
            .spawn(move || {
                // Nothing to do until the first command.
                let Ok(first) = command_rx.recv() else {
                    return;
                };
                match open_transformed(engine.as_ref(), bytes, &transforms) {
                    Ok(document) => {
                        Worker::new(&document, &result_tx, &*waker).run(first, &command_rx)
                    }
                    Err(e) => {
                        eprintln!("noido: text: {e}");
                        // Whoever waits for an answer sees that none comes.
                        drop(result_tx);
                        waker();
                    }
                }
            });
        TextSearcher {
            commands,
            results,
            gone: Cell::new(false),
            generation: 0,
        }
    }

    /// Searches every page for `query`, starting at `from_page` and
    /// wrapping around, replacing any running search. Returns the search's
    /// generation, which its updates carry. A blank query cancels and finds
    /// nothing.
    pub fn search(&mut self, query: &str, from_page: usize) -> u64 {
        self.generation += 1;
        let command = match Query::new(query) {
            Some(query) => Command::Search {
                generation: self.generation,
                query,
                from_page,
            },
            None => Command::Cancel,
        };
        let _ = self.commands.send(command);
        self.generation
    }

    /// Asks for `page`'s text, answered with [`SearchUpdate::Text`] ahead
    /// of any search or background extraction. Pages out of range are
    /// ignored.
    pub fn request_text(&self, page: usize) {
        let _ = self.commands.send(Command::Text(page));
    }

    /// Counts the document's words and characters, every page's text read
    /// for it if it is not read yet, answered with one
    /// [`SearchUpdate::Counts`] once every page is counted.
    pub fn count(&self) {
        let _ = self.commands.send(Command::Count);
    }

    /// Finds the highlights' text again in the document, a few pages at a
    /// time, replacing an anchoring under way; answered with one
    /// [`SearchUpdate::Anchored`]. With `fill_missing`, highlights without
    /// a quote take one from the text where they are, unless that is an old
    /// place. Only with `relocate` are those that moved searched for in the
    /// whole document; in text that reflows they are hidden where their text
    /// isn't.
    pub fn anchor(&self, highlights: Vec<Annotation>, fill_missing: bool, relocate: bool) {
        let _ = self.commands.send(Command::Anchor {
            highlights,
            steps: Vec::new(),
            fill_missing,
            relocate,
            unread: Vec::new(),
        });
    }

    /// [`anchor`](Self::anchor) with both, and with `steps`: the highlights
    /// that Undo and Redo may bring back. They are looked for along with the
    /// others, but have no say in where those are. Where the highlights were
    /// searched for in this very text when the pages `unread` could not be
    /// read, there is only anything new to find, and the whole document
    /// walked, if one of those can be read now.
    pub fn find_again(
        &self,
        highlights: Vec<Annotation>,
        steps: Vec<Annotation>,
        unread: Vec<usize>,
    ) {
        let _ = self.commands.send(Command::Anchor {
            highlights,
            steps,
            fill_missing: true,
            relocate: true,
            unread,
        });
    }

    /// Drops `page`'s text, so it is read again when next needed: after
    /// the page was turned.
    pub fn forget(&self, page: usize) {
        let _ = self.commands.send(Command::Forget(page));
    }

    pub fn try_recv(&self) -> Option<SearchUpdate> {
        let update = self.results.try_recv();
        let gone = matches!(update, Err(TryRecvError::Disconnected));
        self.gone.set(gone);
        update.ok()
    }

    /// Whether nothing more is answered, as [`try_recv`](Self::try_recv)
    /// found out: the document couldn't be opened.
    pub fn is_gone(&self) -> bool {
        self.gone.get()
    }
}

/// A search under way.
struct Job {
    generation: u64,
    query: Query,
    from_page: usize,
    /// How many pages are searched.
    searched: usize,
    found: usize,
}

/// Where an anchoring is.
enum Phase {
    /// Checking each highlight where it was, `next` being the one in hand.
    Check {
        next: usize,
        pending: Vec<(usize, Annotation)>,
    },
    /// Trying the pages that could not be read in the last walk, `next`
    /// being the one in hand: while none can, another finds no more.
    Retry {
        next: usize,
        pending: Vec<(usize, Annotation)>,
    },
    /// Walking every page for the highlights that need searching.
    Walk {
        walk: Walk,
        /// For those of the steps: apart, so that they take no place from
        /// the others.
        steps: Walk,
        page: usize,
        counts: Vec<usize>,
    },
    /// Giving the highlights found a quote of their new place.
    Requote { todo: Vec<usize>, next: usize },
}

impl Phase {
    /// A walk of all `n` pages for `pending`, of which those from `listed`
    /// on are of the steps.
    fn walk(pending: Vec<(usize, Annotation)>, listed: usize, n: usize) -> Phase {
        let (pending, steps) = pending.into_iter().partition(|(i, _)| *i < listed);
        Phase::Walk {
            walk: Walk::new(pending),
            steps: Walk::new(steps),
            page: 0,
            counts: vec![0; n],
        }
    }
}

/// An anchoring under way, holding only the pages its step needs.
struct AnchorJob {
    /// The highlights asked about, and after the first `listed` those of the
    /// steps to undo and redo.
    asked: Vec<Annotation>,
    listed: usize,
    items: Vec<Annotation>,
    fill_missing: bool,
    relocate: bool,
    /// How far it is in text that reflows, where the pages aren't the parts:
    /// there [`flow_step`](Worker::flow_step) does all of it.
    flow: Option<Flow>,
    /// The pages that could not be read in the last walk.
    retry: Vec<usize>,
    /// The pages that it needed and that could not be read.
    unread: BTreeSet<usize>,
    /// See [`Anchored::unsettled`].
    unsettled: bool,
    /// The pages of the window in hand.
    held: BTreeMap<usize, Arc<PageText>>,
    phase: Phase,
}

/// An anchoring in text that reflows: one pass over the highlights.
struct Flow {
    /// Where the pages' characters are.
    map: LocationMap,
    /// The highlights in the order of their places, and the next of them.
    order: Vec<usize>,
    next: usize,
    /// See [`Anchored::unsettled`].
    unsettled: bool,
}

impl Flow {
    fn new(map: LocationMap, highlights: &[Annotation]) -> Flow {
        let mut order: Vec<usize> = (0..highlights.len()).collect();
        order.sort_by_key(|&i| highlights[i].span());
        Flow {
            map,
            order,
            next: 0,
            unsettled: false,
        }
    }
}

struct Worker<'a> {
    document: &'a Transformed,
    results: &'a Sender<SearchUpdate>,
    waker: &'a dyn Fn(),
    /// Each page's text that is worth holding: the text of pages the app
    /// asked for, with the transform it was read with. A page read for a
    /// walk — a search, the counting pass — is dropped once the walk has
    /// used it.
    texts: Vec<Option<(PageTransform, Arc<PageText>)>>,
    /// Whether the app holds each page's text, and so whether it is kept.
    wanted: Vec<bool>,
    /// Pages whose text could not be read, remembered so a walk that drops
    /// the text does not read them — and fail — again.
    failed: Vec<bool>,
    /// Whether the pages come from layout, so their hyphens are marked.
    reflows: bool,
    /// Pages whose text was asked for, to answer first.
    requests: VecDeque<usize>,
    /// The next page the counting pass reads.
    idle: usize,
    /// Each page's counts, once counted.
    counts: Vec<Option<noido_text::Counts>>,
    /// Count every page's text.
    counting: bool,
    /// The walk's one report has gone out.
    reported: bool,
    job: Option<Job>,
    anchoring: Option<AnchorJob>,
    /// The places and quotes of highlights that a walk of all the pages, each
    /// of them read, didn't find: the next one wouldn't either.
    nowhere: HashSet<(AnnotationTarget, Option<Quote>)>,
}

impl<'a> Worker<'a> {
    fn new(
        document: &'a Transformed,
        results: &'a Sender<SearchUpdate>,
        waker: &'a dyn Fn(),
    ) -> Worker<'a> {
        Worker {
            document,
            results,
            waker,
            texts: (0..document.page_count()).map(|_| None).collect(),
            wanted: vec![false; document.page_count()],
            failed: vec![false; document.page_count()],
            reflows: document.locations().reflows(),
            requests: VecDeque::new(),
            idle: 0,
            counts: (0..document.page_count()).map(|_| None).collect(),
            counting: false,
            reported: false,
            job: None,
            anchoring: None,
            nowhere: HashSet::new(),
        }
    }

    fn run(mut self, first: Command, commands: &Receiver<Command>) {
        self.apply(first);
        loop {
            // Commands first: a newer search replaces the one under way.
            let command = if self.busy() {
                match commands.try_recv() {
                    Ok(command) => Some(command),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => return,
                }
            } else {
                match commands.recv() {
                    Ok(command) => Some(command),
                    Err(_) => return,
                }
            };
            if let Some(command) = command {
                self.apply(command);
                continue;
            }
            if !self.step() {
                return;
            }
        }
    }

    /// Whether there is work without a command.
    fn busy(&self) -> bool {
        !self.requests.is_empty()
            || self.job.is_some()
            || self.anchoring.is_some()
            || (self.counting && self.idle < self.idle_end())
    }

    /// Where the counting pass has to reach: every page.
    fn idle_end(&self) -> usize {
        self.texts.len()
    }

    fn apply(&mut self, command: Command) {
        match command {
            Command::Search {
                generation,
                query,
                from_page,
            } => {
                let count = self.texts.len();
                if count == 0 {
                    self.job = None;
                    self.send(SearchUpdate::Done {
                        generation,
                        cut_short: false,
                        no_text: self.no_text(),
                        unread: self.unread(),
                    });
                    return;
                }
                self.job = Some(Job {
                    generation,
                    query,
                    from_page: from_page.min(count - 1),
                    searched: 0,
                    found: 0,
                });
            }
            Command::Cancel => self.job = None,
            Command::Text(page) => {
                if page < self.texts.len() {
                    self.wanted[page] = true;
                    self.requests.push_back(page);
                }
            }
            Command::Forget(page) => {
                if page < self.texts.len() {
                    self.wanted[page] = false;
                }
                if let Some(text) = self.texts.get_mut(page) {
                    *text = None;
                }
                // The counts stay: the text is read again for a reshape,
                // which does not change what the page says.
            }
            Command::Anchor {
                mut highlights,
                mut steps,
                fill_missing,
                relocate,
                unread,
            } => {
                self.drop_anchoring();
                let listed = highlights.len();
                // Each once. Without a quote there is nothing to look for.
                let place = |h: &Annotation| (h.target, h.quote.clone());
                let mut seen: HashSet<_> = highlights.iter().map(place).collect();
                steps.retain(|h| h.quote.is_some() && seen.insert(place(h)));
                highlights.append(&mut steps);
                let flow =
                    (self.reflows).then(|| Flow::new(self.document.locations(), &highlights));
                self.anchoring = Some(AnchorJob {
                    items: highlights.clone(),
                    asked: highlights,
                    listed,
                    fill_missing,
                    relocate,
                    flow,
                    retry: unread,
                    unread: BTreeSet::new(),
                    unsettled: false,
                    held: BTreeMap::new(),
                    phase: Phase::Check {
                        next: 0,
                        pending: Vec::new(),
                    },
                });
            }
            Command::Count => {
                self.counting = true;
                self.idle = 0;
                self.reported = false;
                // Pages whose text is read already — every page for a reader
                // who searched first — are counted here, so the answer is
                // there the moment the page opens; the rest are counted as
                // they are read.
                let _ = self.finish_counts();
            }
        }
    }

    /// Searches or extracts one page; false once nobody listens.
    fn step(&mut self) -> bool {
        if let Some(page) = self.requests.pop_front() {
            let text = self.text(page).clone();
            let transform = self.texts[page]
                .as_ref()
                .map_or_else(PageTransform::default, |t| t.0);
            return self.send(SearchUpdate::Text {
                page,
                text,
                transform,
            });
        }
        let Some(mut job) = self.job.take() else {
            if self.anchoring.is_some() {
                return self.anchor_step();
            }
            // One page a step, so a command still cuts in; the text is
            // dropped as soon as it is counted, unless the app holds it.
            if self.counting && self.idle < self.idle_end() {
                let page = self.idle;
                self.idle += 1;
                if self.counts[page].is_none() {
                    self.text(page);
                    self.count_page(page);
                    self.release(page);
                }
            }
            return self.finish_counts();
        };
        let count = self.texts.len();
        let page = (job.from_page + job.searched) % count;
        let text = self.text(page).clone();
        let mut hits = text.find(&job.query);
        // Counted on the way: a walk reads every page, so Document info
        // costs no reads of its own afterwards.
        self.count_page(page);
        self.release(page);
        let room = MAX_HITS - job.found;
        let truncated = hits.len() > room;
        hits.truncate(room);
        job.found += hits.len();
        job.searched += 1;
        let generation = job.generation;
        if !self.send(SearchUpdate::Page {
            generation,
            page,
            hits,
        }) {
            return false;
        }
        let cut_short = truncated || (job.found == MAX_HITS && job.searched < count);
        if cut_short || job.searched == count {
            return self.send(SearchUpdate::Done {
                generation,
                cut_short,
                no_text: self.no_text(),
                unread: self.unread(),
            });
        }
        self.job = Some(job);
        true
    }

    /// Lets go of the pages an anchoring under way holds.
    fn drop_anchoring(&mut self) {
        if let Some(job) = self.anchoring.take() {
            for page in job.held.into_keys() {
                self.release(page);
            }
        }
    }

    /// Reads `page` into the window in hand.
    fn read_into(&mut self, job: &mut AnchorJob, page: usize) {
        let text = self.text(page).clone();
        if self.failed[page] {
            job.unread.insert(page);
        }
        job.held.insert(page, text);
    }

    /// Lets go of the held pages before `first`.
    fn release_before(&mut self, job: &mut AnchorJob, first: usize) {
        let gone: Vec<usize> = job.held.range(..first).map(|(&p, _)| p).collect();
        for page in gone {
            job.held.remove(&page);
            self.release(page);
        }
    }

    /// The first page of `window` not held yet.
    fn missing(job: &AnchorJob, window: &RangeInclusive<usize>) -> Option<usize> {
        window.clone().find(|p| !job.held.contains_key(p))
    }

    /// The held pages of `window`, joined.
    fn joined<'j>(
        held: &'j BTreeMap<usize, Arc<PageText>>,
        window: &RangeInclusive<usize>,
    ) -> Joined<'j> {
        let pages: Vec<&PageText> = window.clone().map(|p| &*held[&p]).collect();
        Joined::new(*window.start(), &pages)
    }

    /// One step of the anchoring, reading at most one page, so a command
    /// still cuts in. It mirrors `noido_core::anchor`, a few pages at a
    /// time; false once nobody listens.
    fn anchor_step(&mut self) -> bool {
        let Some(mut job) = self.anchoring.take() else {
            return true;
        };
        if let Some(flow) = job.flow.take() {
            return self.flow_step(job, flow);
        }
        let n = self.texts.len();
        loop {
            match &mut job.phase {
                Phase::Check { next, pending } => {
                    let i = *next;
                    if i >= job.asked.len() {
                        if pending.is_empty() || !job.relocate {
                            return self.answer(job);
                        }
                        let pending = std::mem::take(pending);
                        // Those of the steps have not been searched for.
                        let is_new = |(i, _): &(usize, _)| *i >= job.listed;
                        job.phase = if job.retry.is_empty() || pending.iter().any(is_new) {
                            Phase::walk(pending, job.listed, n)
                        } else {
                            Phase::Retry { next: 0, pending }
                        };
                        continue;
                    }
                    let h = job.asked[i].clone();
                    if job.relocate && self.is_nowhere(&h) {
                        job.items[i].orphaned = true;
                        *next += 1;
                        continue;
                    }
                    let Some(window) = h.window(n) else {
                        if h.quote.is_some() {
                            pending.push((i, h));
                        }
                        *next += 1;
                        continue;
                    };
                    if let Some(page) = Self::missing(&job, &window) {
                        self.read_into(&mut job, page);
                        break;
                    }
                    let joined = Self::joined(&job.held, &window);
                    let (start, end) = h.span();
                    let unread = |pages: RangeInclusive<usize>| {
                        job.unread.iter().any(|page| pages.contains(page))
                    };
                    let beside = (
                        unread(*window.start()..=start.part),
                        unread(end.part..=*window.end()),
                    );
                    if h.quote.is_some()
                        && !h.orphaned
                        && (unread(start.part..=end.part)
                            || beside != (false, false) && stands(&h, &joined, beside))
                    {
                        // Its text may be there still: it isn't looked for
                        // elsewhere, where the same words may be.
                        if let Phase::Check { next, .. } = &mut job.phase {
                            *next += 1;
                        }
                        self.release_before(&mut job, usize::MAX);
                        continue;
                    }
                    let checked = check(&h, &joined, job.fill_missing);
                    if let Phase::Check { next, pending } = &mut job.phase {
                        *next += 1;
                        if matches!(checked, AnchorCheck::Search) {
                            pending.push((i, h));
                        }
                    }
                    if let AnchorCheck::Keep(kept) = checked {
                        job.items[i] = kept;
                    }
                    self.release_before(&mut job, usize::MAX);
                }
                Phase::Retry { next, pending } => {
                    let (at, pending) = (*next, std::mem::take(pending));
                    let Some(&page) = job.retry.get(at) else {
                        return self.answer(job);
                    };
                    if page < n {
                        self.read_into(&mut job, page);
                        self.release_before(&mut job, usize::MAX);
                    }
                    job.phase = if job.unread.contains(&page) {
                        let next = at + 1;
                        Phase::Retry { next, pending }
                    } else {
                        Phase::walk(pending, job.listed, n)
                    };
                    break;
                }
                // A page that can't be read has nothing on it for the walk,
                // and is told with the answer.
                Phase::Walk {
                    walk, steps, page, ..
                } => {
                    let k = *page;
                    if k >= n {
                        let Phase::Walk {
                            walk,
                            steps,
                            counts,
                            ..
                        } = std::mem::replace(
                            &mut job.phase,
                            Phase::Requote {
                                todo: Vec::new(),
                                next: 0,
                            },
                        )
                        else {
                            unreachable!("the phase was just matched");
                        };
                        self.release_before(&mut job, usize::MAX);
                        let mut todo = Vec::new();
                        let missed = !job.unread.is_empty();
                        if !missed {
                            let key = |h: &Annotation| (h.target, h.quote.clone());
                            let nowhere = walk.nowhere().chain(steps.nowhere());
                            self.nowhere.extend(nowhere.map(key));
                        }
                        let (listed, _) = job.items.split_at_mut(job.listed);
                        let mut found = walk.finish(&counts, listed, missed);
                        for (i, h) in &found {
                            listed[*i] = h.clone();
                        }
                        found.extend(steps.finish_steps(&counts, listed, missed));
                        for (i, h) in found {
                            // Beside a page that could not be read it keeps
                            // the neighbours it had, to be found by.
                            let read = |mut window: RangeInclusive<usize>| {
                                window.all(|page| !job.unread.contains(&page))
                            };
                            if !h.orphaned && h.window(n).is_some_and(read) {
                                todo.push(i);
                            }
                            job.items[i] = h;
                        }
                        job.phase = Phase::Requote { todo, next: 0 };
                        continue;
                    }
                    // Both start a page before `k`; one may go on further.
                    let (window, beside) = (walk.window(k, n), steps.window(k, n));
                    let missing = Self::missing(&job, &window);
                    if let Some(p) = missing.or_else(|| Self::missing(&job, &beside)) {
                        self.read_into(&mut job, p);
                        let chars = job.held[&p].char_count();
                        if let Phase::Walk { counts, .. } = &mut job.phase {
                            counts[p] = chars;
                        }
                        break;
                    }
                    let joined = Self::joined(&job.held, &window);
                    let wider = (beside != window).then(|| Self::joined(&job.held, &beside));
                    if let Phase::Walk {
                        walk, steps, page, ..
                    } = &mut job.phase
                    {
                        walk.page(k, &joined);
                        steps.page(k, wider.as_ref().unwrap_or(&joined));
                        *page += 1;
                    }
                    // The next window starts a page before the next page.
                    self.release_before(&mut job, k);
                }
                Phase::Requote { todo, next } => {
                    let Some(&i) = todo.get(*next) else {
                        return self.answer(job);
                    };
                    let window = job.items[i]
                        .window(n)
                        .expect("only highlights with a window are listed");
                    if let Some(page) = Self::missing(&job, &window) {
                        self.read_into(&mut job, page);
                        break;
                    }
                    let joined = Self::joined(&job.held, &window);
                    requote(&mut job.items[i], &joined);
                    if let Phase::Requote { next, .. } = &mut job.phase {
                        *next += 1;
                    }
                    self.release_before(&mut job, usize::MAX);
                }
            }
        }
        self.anchoring = Some(job);
        true
    }

    /// One step of an anchoring in text that reflows, reading at most one
    /// page. Those without a quote take one. With `relocate` those with one
    /// are checked, and hidden where their text isn't: it is not looked for
    /// elsewhere yet.
    fn flow_step(&mut self, mut job: AnchorJob, mut flow: Flow) -> bool {
        let n = self.texts.len();
        while let Some(&i) = flow.order.get(flow.next) {
            let h = &job.asked[i];
            // The first page that the highlight in hand needs.
            let first = Cell::new(usize::MAX);
            let held = |page: usize| {
                first.set(first.get().min(page));
                job.held.get(&page).map(|text| &**text)
            };
            let unread = |page: usize| job.unread.contains(&page);
            let done = if h.quote.is_some() && job.relocate {
                check_in_flow(h, &flow.map, n, held, unread).map(|found| {
                    let item = &mut job.items[i];
                    match found {
                        FlowCheck::Stands(quote) => {
                            item.orphaned = false;
                            // With a page beside it unread, the old one says
                            // more; the next check is to give it a new one.
                            flow.unsettled |= quote.is_none();
                            item.quote = quote.or(item.quote.take());
                        }
                        FlowCheck::Gone => {
                            item.orphaned = true;
                            // Undo and Redo pass over one that is gone.
                            flow.unsettled |= i < job.listed;
                        }
                        FlowCheck::Unknown => flow.unsettled = true,
                    }
                })
            } else if h.quote.is_none() && job.fill_missing && !h.old_place {
                match quote_in_flow(h, &flow.map, n, held) {
                    Ok(quote) => {
                        job.items[i].quote = quote;
                        Ok(())
                    }
                    // None without all of its neighbours.
                    Err(page) if unread(page) => Ok(()),
                    Err(page) => Err(page),
                }
            } else {
                Ok(())
            };
            if let Err(page) = done {
                self.read_into(&mut job, page);
                if job.unread.contains(&page) {
                    job.held.remove(&page);
                }
                job.flow = Some(flow);
                self.anchoring = Some(job);
                return true;
            }
            flow.next += 1;
            // The next ones start no earlier, so they need none before it.
            if first.get() < usize::MAX {
                self.release_before(&mut job, first.get());
            }
        }
        job.unsettled = flow.unsettled;
        self.answer(job)
    }

    /// Whether an earlier walk found that `h` is not in the text.
    fn is_nowhere(&self, h: &Annotation) -> bool {
        !self.nowhere.is_empty() && self.nowhere.contains(&(h.target, h.quote.clone()))
    }

    /// Sends the anchoring's one answer.
    fn answer(&mut self, mut job: AnchorJob) -> bool {
        self.release_before(&mut job, usize::MAX);
        let asked_steps = job.asked.split_off(job.listed);
        let steps = (asked_steps.into_iter())
            .zip(job.items.split_off(job.listed))
            .collect();
        let relocated = job
            .items
            .iter()
            .zip(&job.asked)
            .any(|(a, b)| a.span() != b.span() || a.orphaned != b.orphaned);
        self.send(SearchUpdate::Anchored {
            asked: job.asked,
            answer: Anchored {
                items: job.items,
                relocated,
                unread: job.unread.into_iter().collect(),
                unsettled: job.unsettled,
                steps,
            },
        })
    }

    /// `page`'s text, read now if not held. A page whose text cannot be read
    /// is remembered as having none, so the counting pass and later searches
    /// do not ask for it again.
    fn text(&mut self, page: usize) -> &Arc<PageText> {
        if self.texts[page].is_none() {
            // Read before the text, so a turn under way stamps it old.
            let transform = self.document.transform(page);
            let text = if self.failed[page] {
                PageText::new(Vec::new())
            } else {
                match crate::glyphs_on_page(self.document, page) {
                    Ok(glyphs) if self.reflows => PageText::with_marked_hyphens(glyphs),
                    Ok(glyphs) => PageText::new(glyphs),
                    Err(e) => {
                        eprintln!("noido: text of page {}: {e}", page + 1);
                        self.failed[page] = true;
                        PageText::new(Vec::new())
                    }
                }
            };
            self.texts[page] = Some((transform, Arc::new(text)));
        }
        &self.texts[page].as_ref().expect("the page was just read").1
    }

    /// Counts `page`'s text, unless it is counted already.
    fn count_page(&mut self, page: usize) {
        if self.counts[page].is_some() {
            return;
        }
        // Only a page whose text is in hand: the rest are read for counting
        // by the pass, which counts each as it reads it.
        let Some((_, text)) = &self.texts[page] else {
            return;
        };
        self.counts[page] = Some(noido_text::Counts::of(text.text()));
    }

    /// Drops `page`'s text unless the app asked for it.
    fn release(&mut self, page: usize) {
        if !self.wanted[page] {
            self.texts[page] = None;
        }
    }

    /// Counts every page whose text is read but whose counts are not.
    fn count_missing(&mut self) {
        for page in 0..self.counts.len() {
            if self.texts[page].is_some() {
                self.count_page(page);
            }
        }
    }

    /// Counts every page whose text is read, and sends the document's counts
    /// once, when nothing is left to count. A page counted already keeps its
    /// counts: a reshape re-reads its text and changes nothing it says.
    fn finish_counts(&mut self) -> bool {
        if !self.counting {
            return true;
        }
        self.count_missing();
        if self.reported || !self.counted() {
            return true;
        }
        self.reported = true;
        self.report_counts()
    }

    /// Whether every page is counted.
    fn counted(&self) -> bool {
        self.counts.iter().all(Option::is_some)
    }

    /// Whether every page is read and none has text. A page that could not
    /// be read may have some.
    fn no_text(&self) -> bool {
        let blank = |counts: &Option<noido_text::Counts>| {
            counts.is_some_and(|counts| counts.chars_no_spaces == 0)
        };
        self.counts.iter().all(blank) && !self.unread()
    }

    /// Whether the text of some page could not be read. It counts as empty.
    fn unread(&self) -> bool {
        self.failed.contains(&true)
    }

    /// Sends the document's counts; false once nobody listens.
    fn report_counts(&self) -> bool {
        let counted = Counted {
            pages: self.counts.len(),
            counted: self.counts.iter().filter(|c| c.is_some()).count(),
            total: self.counts.iter().flatten().fold(
                noido_text::Counts::default(),
                |mut total, &counts| {
                    total += counts;
                    total
                },
            ),
        };
        self.send(SearchUpdate::Counts(counted))
    }

    fn send(&self, update: SearchUpdate) -> bool {
        let sent = self.results.send(update).is_ok();
        if sent {
            (self.waker)();
        }
        sent
    }
}
