//! The text thread: extracts page text with a document of its own,
//! keeps it, and searches it, so the window never waits for either.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;

use noido_core::{
    AnchorCheck, Anchored, Annotation, AnnotationTarget, LocationMap, PageTransform, Pages, Quote,
    Walk, check, is_checked, requote,
};
use noido_engine::{Document, EngineError, PdfBytes, PdfEngine};

use crate::{Transformed, Transforms, caught, open_transformed};
use noido_text::{PageText, Query, TextHit};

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
    Release,
}

impl Command {
    /// Whether the document has to be open for it.
    fn reads(&self) -> bool {
        match self {
            Command::Search { .. } | Command::Text(_) | Command::Count | Command::Anchor { .. } => {
                true
            }
            Command::Cancel | Command::Forget(_) | Command::Release => false,
        }
    }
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
    /// first asked for something in it.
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
                // Nothing to do until there is something to read.
                let Some(first) = command_rx.iter().find(Command::reads) else {
                    return;
                };
                // A panic too: without a wake, the app would wait for ever.
                let open =
                    || caught(|| open_transformed(engine.as_ref(), bytes.clone(), &transforms));
                let ended = open().and_then(|document| {
                    Worker::new(document, &open, &result_tx, &*waker).run(first, &command_rx)
                });
                if let Err(e) = ended {
                    eprintln!("noido: text: {e}");
                    // Whoever waits for an answer sees that none comes.
                    drop(result_tx);
                    waker();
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
    /// whole document.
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

    /// Closes the document, and lets go of its text, once all that was asked
    /// for is answered. The next request that needs the document opens it
    /// again. What was counted stays, and which pages couldn't be read.
    pub fn release(&self) {
        let _ = self.commands.send(Command::Release);
    }

    pub fn try_recv(&self) -> Option<SearchUpdate> {
        let update = self.results.try_recv();
        let gone = matches!(update, Err(TryRecvError::Disconnected));
        self.gone.set(gone);
        update.ok()
    }

    /// Whether nothing more is answered, as [`try_recv`](Self::try_recv)
    /// found out: the document couldn't be opened, at first or after a
    /// [`release`](Self::release).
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
        /// The highlights in the order of their places.
        order: Vec<usize>,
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
    Walk(Walk),
    /// Giving the highlights found a quote of their new place.
    Requote { todo: Vec<usize>, next: usize },
}

/// How a step of an anchoring ended.
enum Advanced {
    /// There is more to do, and no page before this one is needed for it.
    On(Option<usize>),
    /// It has its answer.
    Done,
}

/// The pages that an anchoring has in hand.
struct Held {
    locations: LocationMap,
    /// How many the document has.
    count: usize,
    texts: BTreeMap<usize, Arc<PageText>>,
    /// Those that it needed and that could not be read.
    unread: BTreeSet<usize>,
    /// The first that was asked for since this was reset.
    used: Cell<Option<usize>>,
}

impl Pages for Held {
    fn count(&self) -> usize {
        self.count
    }

    fn locations(&self) -> &LocationMap {
        &self.locations
    }

    fn text(&self, page: usize) -> Option<&PageText> {
        let first = self.used.get().map_or(page, |used| used.min(page));
        self.used.set(Some(first));
        self.texts.get(&page).map(|text| &**text)
    }

    fn is_unread(&self, page: usize) -> bool {
        self.unread.contains(&page)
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
    /// The pages that could not be read in the last walk.
    retry: Vec<usize>,
    /// Whether any but those of the steps weren't in place.
    searched: bool,
    /// See [`Anchored::unsettled`].
    unsettled: bool,
    held: Held,
    phase: Phase,
}

/// The highlights in the order of their places: so each page is read once
/// for all of them.
fn by_place(highlights: &[Annotation]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..highlights.len()).collect();
    order.sort_by_key(|&i| highlights[i].span());
    order
}

type Open<'a> = &'a dyn Fn() -> Result<Transformed, EngineError>;

struct Worker<'a> {
    /// `None` after a release, until something is to be read.
    document: Option<Transformed>,
    open: Open<'a>,
    /// Close the document once there is nothing to do.
    releasing: bool,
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
        document: Transformed,
        open: Open<'a>,
        results: &'a Sender<SearchUpdate>,
        waker: &'a dyn Fn(),
    ) -> Worker<'a> {
        Worker {
            open,
            releasing: false,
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
            document: Some(document),
        }
    }

    /// Works until nobody listens; an error is that the document couldn't be
    /// opened again.
    fn run(mut self, first: Command, commands: &Receiver<Command>) -> Result<(), EngineError> {
        self.apply(first);
        loop {
            if self.releasing && !self.busy() {
                self.close();
            }
            // Commands first: a newer search replaces the one under way.
            let command = if self.busy() {
                match commands.try_recv() {
                    Ok(command) => Some(command),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => return Ok(()),
                }
            } else {
                match commands.recv() {
                    Ok(command) => Some(command),
                    Err(_) => return Ok(()),
                }
            };
            if let Some(command) = command {
                let counted = matches!(command, Command::Count) && self.counted();
                if self.document.is_none() && command.reads() && !counted {
                    self.document = Some((self.open)()?);
                }
                self.apply(command);
                continue;
            }
            if !self.step() {
                return Ok(());
            }
        }
    }

    /// Lets go of the document and its text.
    fn close(&mut self) {
        self.releasing = false;
        self.document = None;
        self.texts.fill(None);
        self.wanted.fill(false);
    }

    /// The document, which is open while there is something to read.
    fn document(&self) -> &Transformed {
        self.document.as_ref().expect("opened for the command")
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
            Command::Release => self.releasing = true,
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
                let order = by_place(&highlights);
                self.anchoring = Some(AnchorJob {
                    items: highlights.clone(),
                    asked: highlights,
                    listed,
                    fill_missing,
                    relocate,
                    // Where pages have no numbers to go by there are none.
                    retry: if self.reflows { Vec::new() } else { unread },
                    searched: false,
                    unsettled: false,
                    held: Held {
                        locations: self.document().locations(),
                        count: self.texts.len(),
                        texts: BTreeMap::new(),
                        unread: BTreeSet::new(),
                        used: Cell::new(None),
                    },
                    phase: Phase::Check {
                        order,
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
            for page in job.held.texts.into_keys() {
                self.release(page);
            }
        }
    }

    /// Reads `page` for an anchoring.
    fn read_into(&mut self, held: &mut Held, page: usize) {
        let text = self.text(page).clone();
        if self.failed[page] {
            held.unread.insert(page);
            self.release(page);
        } else {
            held.texts.insert(page, text);
        }
    }

    /// Lets go of the held pages before `first`.
    fn release_before(&mut self, held: &mut Held, first: usize) {
        let kept = held.texts.split_off(&first);
        for page in std::mem::replace(&mut held.texts, kept).into_keys() {
            self.release(page);
        }
    }

    /// One step of the anchoring, reading at most one page, so a command
    /// still cuts in. It mirrors `noido_core::anchor`, with a few pages at
    /// hand; false once nobody listens.
    fn anchor_step(&mut self) -> bool {
        let Some(mut job) = self.anchoring.take() else {
            return true;
        };
        loop {
            job.held.used.set(None);
            match self.advance(&mut job) {
                Ok(Advanced::On(Some(first))) => self.release_before(&mut job.held, first),
                Ok(Advanced::On(None)) => {}
                Ok(Advanced::Done) => return self.answer(job),
                Err(page) => {
                    self.read_into(&mut job.held, page);
                    self.anchoring = Some(job);
                    return true;
                }
            }
        }
    }

    /// Takes the anchoring on as far as the next highlight or page; `Err` is
    /// a page that it needs for that.
    fn advance(&mut self, job: &mut AnchorJob) -> Result<Advanced, usize> {
        match &mut job.phase {
            Phase::Check {
                order,
                next,
                pending,
            } => {
                let Some(&i) = order.get(*next) else {
                    if pending.is_empty() || !job.relocate {
                        return Ok(Advanced::Done);
                    }
                    let pending = std::mem::take(pending);
                    job.searched = pending.iter().any(|(i, _)| *i < job.listed);
                    // Those of the steps have not been searched for.
                    let is_new = |(i, _): &(usize, _)| *i >= job.listed;
                    job.phase = if job.retry.is_empty() || pending.iter().any(is_new) {
                        Phase::Walk(Walk::new(pending, job.listed))
                    } else {
                        Phase::Retry { next: 0, pending }
                    };
                    return Ok(Advanced::On(Some(usize::MAX)));
                };
                let h = &job.asked[i];
                if job.relocate && self.is_nowhere(h) {
                    job.items[i].orphaned = true;
                } else if is_checked(h, &job.held, job.relocate) {
                    match check(h, &job.held, job.fill_missing)? {
                        AnchorCheck::Keep(kept) => job.items[i] = kept,
                        AnchorCheck::Unsure(kept) => {
                            job.items[i] = kept;
                            // The steps are gone at the next opening.
                            job.unsettled |= i < job.listed;
                        }
                        AnchorCheck::Search => pending.push((i, h.clone())),
                    }
                }
                *next += 1;
            }
            Phase::Retry { next, pending } => {
                let Some(&page) = job.retry.get(*next) else {
                    return Ok(Advanced::Done);
                };
                if job.held.is_unread(page) {
                    *next += 1;
                } else {
                    if page < job.held.count {
                        job.held.text(page).ok_or(page)?;
                    }
                    job.phase = Phase::Walk(Walk::new(std::mem::take(pending), job.listed));
                }
                return Ok(Advanced::On(None));
            }
            Phase::Walk(walk) => {
                if !walk.is_done(&job.held) {
                    return walk.page(&job.held).map(|first| Advanced::On(Some(first)));
                }
                let pages: &dyn Pages = &job.held;
                if pages.any_missing() {
                    // Undo and Redo pass over one that is gone.
                    job.unsettled |= job.searched;
                } else {
                    let key = |h: &Annotation| (h.target, h.quote.clone());
                    self.nowhere.extend(walk.nowhere().map(key));
                }
                let done = Phase::Requote {
                    todo: Vec::new(),
                    next: 0,
                };
                let Phase::Walk(walk) = std::mem::replace(&mut job.phase, done) else {
                    unreachable!("the phase was just matched");
                };
                let mut todo = walk.finish(&mut job.items, &job.held);
                todo.sort_by_key(|&i| job.items[i].span());
                job.phase = Phase::Requote { todo, next: 0 };
                return Ok(Advanced::On(Some(usize::MAX)));
            }
            Phase::Requote { todo, next } => {
                let Some(&i) = todo.get(*next) else {
                    return Ok(Advanced::Done);
                };
                requote(&mut job.items[i], &job.held)?;
                *next += 1;
            }
        }
        // The next ones start no earlier.
        Ok(Advanced::On(job.held.used.get()))
    }

    /// Whether an earlier walk found that `h` is not in the text.
    fn is_nowhere(&self, h: &Annotation) -> bool {
        !self.nowhere.is_empty() && self.nowhere.contains(&(h.target, h.quote.clone()))
    }

    /// Sends the anchoring's one answer.
    fn answer(&mut self, mut job: AnchorJob) -> bool {
        self.release_before(&mut job.held, usize::MAX);
        let asked_steps = job.asked.split_off(job.listed);
        let steps = (asked_steps.into_iter())
            .zip(job.items.split_off(job.listed))
            .collect();
        let relocated = job
            .items
            .iter()
            .zip(&job.asked)
            .any(|(a, b)| a.span() != b.span() || a.orphaned != b.orphaned);
        // At another text size they are other pages.
        let unread = if self.reflows {
            Vec::new()
        } else {
            job.held.unread.into_iter().collect()
        };
        self.send(SearchUpdate::Anchored {
            asked: job.asked,
            answer: Anchored {
                items: job.items,
                relocated,
                unread,
                unsettled: job.unsettled && self.reflows,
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
            let transform = self.document().transform(page);
            let text = if self.failed[page] {
                PageText::new(Vec::new())
            } else {
                match crate::glyphs_on_page(self.document(), page) {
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
