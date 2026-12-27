//! Random sequences of what may happen to documents and their notes, in two
//! noidos at once. What a document opens with is held against a small model
//! of the rules, and against what is known here of the files and noido can't
//! tell: whether one was moved, or only written to. With saves that fail and
//! noidos that crash the model says nothing, and the rest has to do.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use noido_core::{
    DocPoint, History, PageTransforms, Pins, Place, SidebarState, ViewState, ZoomMode,
};
use tempfile::TempDir;

use crate::{DocKey, DocState, Moved, Slot, Store};

thread_local! {
    /// The time that entries are saved at, for a test that goes faster than
    /// a second a save.
    pub(crate) static CLOCK: Cell<Option<u64>> = const { Cell::new(None) };
    /// How many versions of a document are kept, for one that goes past it.
    pub(crate) static VERSIONS: Cell<Option<usize>> = const { Cell::new(None) };
}

const SEQUENCES: u64 = 32;
const STEPS: usize = 30;
const PATHS: [&str; 3] = ["a.pdf", "b.pdf", "c.pdf"];
/// Few, so that documents often have the same.
const CONTENTS: [&str; 3] = ["one", "two", "three"];
const NOIDOS: usize = 2;
/// How often an editor saves before an edit is taken back.
const EDITS: usize = 30;

/// SplitMix64.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % n as u64) as usize
    }

    fn of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len())]
    }
}

type Name = &'static str;
type Contents = &'static str;
type Notes = BTreeSet<usize>;

/// What the rules say is kept for a document.
#[derive(Clone, Debug)]
struct Kept {
    path: Name,
    contents: Contents,
    before: Vec<Contents>,
    notes: Notes,
    /// By the document at a path, and which of the moves to that it was.
    followed: Option<(Name, u32)>,
    /// How many were moved to its path.
    moves: u32,
    /// Another document took its path.
    replaced: bool,
    saved: u64,
}

struct Window {
    noido: usize,
    slot: Slot,
    path: Name,
    contents: Contents,
    before: Vec<Contents>,
    moves: u32,
    notes: Notes,
    /// What it knows that the file contained.
    versions: BTreeSet<Contents>,
}

/// What is known of a document that a noido had open.
#[derive(Clone)]
struct Seen {
    contents: Contents,
    notes: Notes,
    at: u64,
}

/// A document that was moved to a path, and not opened there yet.
#[derive(Clone)]
struct MovedIn {
    from: Name,
    seen: Seen,
    /// Where it was before that, see [`World::came_from`].
    before: Option<(Name, u64)>,
    /// The notes of the document that it took the place of, if that was one
    /// with other contents: else noido can't see that it is another.
    over: Option<Notes>,
}

/// How a save ends.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    /// The disk is full from some step on.
    Fails,
    /// The noido is gone after some step.
    Crashes,
}

struct World {
    dir: TempDir,
    stores: Vec<Store>,
    windows: Vec<Window>,
    files: BTreeMap<Name, Contents>,
    /// What leads to another name.
    links: BTreeMap<Name, Name>,
    kept: Vec<Kept>,
    /// What each document had when it was last shown or saved, as long as it
    /// is the same file, edited or not.
    last: BTreeMap<Name, Seen>,
    /// The same of the document that was moved to a path, until it is opened.
    moved_in: BTreeMap<Name, MovedIn>,
    /// The path that the document at another was moved from, and when it was
    /// first opened there.
    came_from: BTreeMap<Name, (Name, u64)>,
    /// All that a path contained while a noido had it open, or that the
    /// document there may have contained before, elsewhere.
    had: BTreeMap<Name, BTreeSet<Contents>>,
    /// What the file that is there now did, as far as whoever saved last
    /// knows.
    versions: BTreeMap<Name, BTreeSet<Contents>>,
    /// When a document with these contents was last open at each path.
    opened: BTreeMap<(Contents, Name), u64>,
    faults: bool,
    /// Which documents each noido knows to have been followed.
    followed: Vec<BTreeMap<Name, (Name, u32)>>,
    /// The notes that were saved and that nobody took away.
    saved: Notes,
    clock: u64,
    log: Vec<String>,
}

fn state(notes: &Notes) -> DocState {
    DocState {
        preset: None,
        view: ViewState {
            zoom: ZoomMode::FitWidth,
            scale: 1.0,
            continuous: true,
            dual: false,
            odd_left: true,
            gapless: false,
            centre: DocPoint {
                page: 0,
                x: 0.0,
                y: 0.0,
            },
        },
        sidebar: SidebarState::default(),
        history: History::default(),
        annotations: vec![],
        pins: Pins::from_sorted(notes.iter().copied()),
        pagelet: None,
        anchor: None,
        transforms: PageTransforms::default(),
        frame: None,
    }
}

fn notes(state: &DocState) -> Notes {
    let page = |place: &Place| match place {
        Place::Point(point) => point.page,
        Place::Text(_) => unreachable!("a pin in text"),
    };
    state.pins.places().iter().map(page).collect()
}

/// What an editor makes of a document.
fn edits() -> impl Iterator<Item = Contents> {
    static EDITED: LazyLock<String> = LazyLock::new(|| "x".repeat(EDITS));
    (1..=EDITS).map(|n| &EDITED[..n])
}

/// `before`, and `last` before that, for a document that has `now`.
fn and_before(before: &[Contents], last: Contents, now: Contents) -> Vec<Contents> {
    let all = [last].into_iter().chain(before.iter().copied());
    let all = all.filter(|&contents| contents != now);
    all.take(crate::before_limit()).collect()
}

impl World {
    fn new(faults: bool) -> Self {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join("papers")).unwrap();
        let mut world = Self {
            stores: vec![],
            windows: vec![],
            files: BTreeMap::new(),
            links: BTreeMap::new(),
            kept: vec![],
            last: BTreeMap::new(),
            moved_in: BTreeMap::new(),
            came_from: BTreeMap::new(),
            had: BTreeMap::new(),
            versions: BTreeMap::new(),
            opened: BTreeMap::new(),
            faults,
            followed: vec![BTreeMap::new(); NOIDOS],
            saved: Notes::new(),
            clock: 0,
            log: vec![],
            dir,
        };
        world.stores = (0..NOIDOS).map(|_| world.noido()).collect();
        world
    }

    fn noido(&self) -> Store {
        Store::at(&self.dir.path().join("state"))
    }

    fn path(&self, name: Name) -> PathBuf {
        let papers = fs::canonicalize(self.dir.path().join("papers")).unwrap();
        papers.join(name)
    }

    fn key(&self, name: Name) -> DocKey {
        DocKey::new(self.files[name].as_bytes(), &self.path(name))
    }

    /// A new second for whatever is saved next.
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        CLOCK.set(Some(self.clock));
        self.clock
    }

    fn own(&self, path: Name) -> Option<usize> {
        let is_own = |kept: &Kept| kept.path == path && !kept.replaced;
        self.kept.iter().position(is_own)
    }

    /// The last saved of those that are `wanted`.
    fn latest(&self, wanted: impl Fn(&Kept) -> bool) -> Option<usize> {
        (0..self.kept.len())
            .filter(|&at| wanted(&self.kept[at]))
            .max_by_key(|&at| self.kept[at].saved)
    }

    /// Where `name` leads; `None` if there is nothing.
    fn resolve(&self, name: Name) -> Option<Name> {
        match self.links.get(name) {
            Some(to) => self.resolve(to),
            None => self.files.contains_key(name).then_some(name),
        }
    }

    /// Whether what is kept is of a document that isn't where it was, now
    /// that one is opened at `path`.
    fn is_gone(&self, kept: &Kept, path: Name) -> bool {
        kept.replaced || self.resolve(kept.path).is_none_or(|real| real == path)
    }

    /// The document with notes that was moved over that of `path`, which had
    /// other contents when it was last saved, if it ever was: the exception
    /// to the first rule.
    fn moved(&self, path: Name, contents: Contents) -> Option<usize> {
        let own = self.own(path).map(|at| &self.kept[at]);
        let knows = |kept: &Kept| kept.contents == contents || kept.before.contains(&contents);
        if own.is_some_and(|own| own.contents == contents && own.followed.is_none()) {
            // It was saved as it is now, by another window.
            return None;
        }
        let taken_back = own.is_some_and(knows);
        let was_there = self
            .kept
            .iter()
            .any(|kept| kept.path == path && knows(kept));
        self.latest(|kept| {
            let is_own = kept.path == path && !kept.replaced;
            // This very path may have followed it, and have lost all sign of
            // that to a window that knew nothing of it.
            let moves = own.map_or(0, |own| own.moves);
            let is_free = (kept.followed).is_none_or(|(by, nth)| by == path && nth > moves);
            if is_own || kept.contents != contents || !is_free || !self.is_gone(kept, path) {
                return false;
            }
            let Some(own) = own else {
                return !kept.notes.is_empty();
            };
            if own.followed.is_some_and(|(by, _)| by == kept.path) {
                let is_newer = kept.saved >= own.saved;
                return !taken_back || own.notes.is_subset(&kept.notes) || is_newer;
            }
            let has_none_new = kept.notes.is_subset(&own.notes);
            let has_more = own.notes.is_subset(&kept.notes) && !has_none_new;
            let in_doubt =
                was_there && has_none_new || taken_back && !has_more && own.saved > kept.saved;
            !kept.notes.is_empty() && !in_doubt
        })
    }

    /// Puts what the document at `kept.path` has in the place of what it had.
    fn put(&mut self, kept: Kept) {
        self.saved.extend(&kept.notes);
        match self.own(kept.path) {
            Some(at) => self.kept[at] = kept,
            None => self.kept.push(kept),
        }
    }

    /// The document at `path` goes on with what is kept at `at`; what it had
    /// itself is put aside, unless it followed that and all of it is there.
    fn follow(&mut self, noido: usize, path: Name, at: usize) -> Kept {
        let now = self.clock;
        let own = self.own(path);
        let aside = own.map(|own| &self.kept[own]).is_some_and(|own| {
            let followed = own.followed.map(|(by, _)| by);
            followed != Some(self.kept[at].path) || !own.notes.is_subset(&self.kept[at].notes)
        });
        let moves = match self.kept[at].followed {
            Some((_, nth)) => nth,
            None => own.map_or(0, |own| self.kept[own].moves) + 1,
        };
        let new = Kept {
            path,
            followed: None,
            moves,
            replaced: false,
            saved: now,
            ..self.kept[at].clone()
        };
        self.kept[at].followed = Some((path, moves));
        if !self.kept[at].replaced {
            let from = self.kept[at].path;
            self.followed[noido].insert(from, (path, moves));
        }
        if let Some(own) = own.filter(|_| aside) {
            self.kept[own].replaced = true;
        }
        if self.kept[at].replaced && self.kept[at].path == path {
            // All of it is at the path again.
            self.kept.remove(at);
        }
        self.put(new.clone());
        new
    }

    /// What the rules give the document at `path` when it is opened.
    fn open_by_the_rules(&mut self, noido: usize, path: Name) -> Option<Kept> {
        let contents = self.files[path];
        self.followed[noido].remove(path);
        let now = self.clock;
        if let Some(own) = self.own(path).map(|at| self.kept[at].clone()) {
            if own.contents == contents && own.followed.is_none() {
                return Some(own);
            }
            // The exception: another document was moved here.
            if let Some(at) = self.moved(path, contents) {
                return Some(self.follow(noido, path, at));
            }
            // Rule 1.
            let before = match own.contents == contents {
                true => own.before,
                false => and_before(&own.before, own.contents, contents),
            };
            let kept = Kept {
                contents,
                before,
                followed: None,
                saved: now,
                ..own
            };
            self.put(kept.clone());
            return Some(kept);
        }
        // Rule 2.
        let moved = self.latest(|kept| {
            kept.contents == contents && kept.followed.is_none() && self.is_gone(kept, path)
        });
        if let Some(at) = moved {
            // Or a copy of one that is there, and has all the notes of that.
            let copy = self.latest(|kept| {
                let has_all = self.kept[at].notes.is_subset(&kept.notes);
                let is_there = kept.followed.is_none() && !self.is_gone(kept, path);
                kept.contents == contents && has_all && is_there
            });
            let copy = copy.map(|copy| self.kept[copy].clone());
            let mut new = self.follow(noido, path, at);
            if let Some(Kept { before, notes, .. }) = copy {
                (new.before, new.notes) = (before, notes);
                self.put(new.clone());
            }
            return Some(new);
        }
        let at = self
            .latest(|kept| kept.contents == contents)
            .or_else(|| self.latest(|kept| kept.before.contains(&contents)))?;
        let from = self.kept[at].clone();
        let since = from.before.iter().position(|&before| before == contents);
        let kept = Kept {
            path,
            contents,
            before: from.before[since.map_or(0, |at| at + 1)..].to_vec(),
            notes: from.notes,
            followed: None,
            moves: 0,
            replaced: false,
            saved: now,
        };
        self.put(kept.clone());
        Some(kept)
    }

    /// Has the next save of `noido` end in some way.
    fn fault(&mut self, random: &mut Random, noido: usize) -> Fault {
        let fault = match random.below(6) {
            0 if self.faults => Fault::Fails,
            1 if self.faults => Fault::Crashes,
            _ => return Fault::None,
        };
        let steps = random.below(4);
        let how = if fault == Fault::Fails {
            "a full disk"
        } else {
            "a crash"
        };
        self.log.push(format!("  {how} after {steps} steps"));
        self.stores[noido].fail_after(Some(steps));
        fault
    }

    /// The store works again, or is that of a new noido.
    fn recover(&mut self, noido: usize, fault: Fault) {
        self.stores[noido].fail_after(None);
        if fault == Fault::Crashes {
            self.quit(noido);
        }
    }

    fn quit(&mut self, noido: usize) {
        self.log.push(format!("{noido} quits"));
        self.windows.retain(|w| w.noido != noido);
        self.stores[noido] = self.noido();
        self.followed[noido].clear();
    }

    /// Whether noido can tell that the document at `path` had its contents
    /// before. With few versions kept, it can only tell that no other had them
    /// but one that was moved there, by the mark of that.
    fn knows(&self, path: Name) -> bool {
        if VERSIONS.get().is_none() {
            return true;
        }
        let contents = self.files[path];
        let is_other = |(&(what, at), &when): (&(Contents, Name), &u64)| {
            let came = self.came_from.get(path);
            let is_marked = came.is_some_and(|&(from, since)| at == from && when <= since);
            what == contents && at != path && !is_marked
        };
        let key = self.key(path);
        let is_aside = |file: PathBuf| {
            let entry = crate::read_text(&fs::read_to_string(file).unwrap()).unwrap();
            entry.is_replaced()
                && Path::new(&entry.path) == key.path
                && entry.contents() == Some(&key.hex())
        };
        !self.opened.iter().any(is_other) && !self.state_files().into_iter().any(is_aside)
    }

    /// Whether noido may give the document at `path` the `shown` notes, going
    /// by what became of the files. It says nothing where two documents that
    /// had the same contents can't be told apart; `is_known` is what
    /// [`World::knows`] said before.
    fn check_shown(&mut self, path: Name, shown: &Notes, is_known: bool) {
        let contents = self.files[path];
        let is_in = |all: &BTreeMap<Name, BTreeSet<Contents>>| {
            all.get(path).is_some_and(|had| had.contains(contents))
        };
        let elsewhere = |but: &[Name], since: u64| {
            let mut opened = self.opened.iter();
            opened
                .any(|((what, at), &when)| *what == contents && !but.contains(at) && when >= since)
        };
        if let Some(last) = self.last.get(path) {
            if is_in(&self.versions) && is_known && !elsewhere(&[path], last.at) {
                let missing: Vec<_> = last.notes.difference(shown).collect();
                assert!(missing.is_empty(), "{path} was only edited: {missing:?}");
            } else if !is_in(&self.had) && !elsewhere(&[], 0) {
                assert_eq!(shown, &last.notes, "{path} was edited to something new");
            }
        }
        if let Some(MovedIn {
            from,
            seen,
            before,
            over,
        }) = self.moved_in.get(path)
            && seen.contents == contents
            && !elsewhere(&[from, path], 0)
            && self.resolve(from).is_none()
            // Nor saved since by a window that has the old name still.
            && self.last_opened(from) == Some(seen.at)
        {
            let is_back = before.is_some_and(|(at, when)| {
                // And the first name wasn't used again, or for nothing new.
                let is_free = self.last_opened(path) < Some(when);
                let has_all = (over.as_ref()).is_some_and(|over| over.is_subset(&seen.notes));
                at == path && (is_free || has_all)
            });
            if is_back || !is_in(&self.had) {
                let missing: Vec<_> = seen.notes.difference(shown).collect();
                assert!(
                    missing.is_empty(),
                    "{path} was moved there from {from}: {missing:?}"
                );
            }
        }
    }

    /// When a document at `path` was last opened or saved, whatever was in it.
    fn last_opened(&self, path: Name) -> Option<u64> {
        let all = self.opened.iter().filter(|((_, at), _)| *at == path);
        all.map(|(_, &when)| when).max()
    }

    /// The document at `path` is open with `notes`. Unless they `landed`, what
    /// was there before is still what the next start is to show at least.
    fn see(&mut self, path: Name, contents: Contents, notes: &Notes, landed: bool) {
        let at = self.clock;
        self.opened.insert((contents, path), at);
        // A crash may have come right after it.
        if !landed && !self.is_on_disk(path, contents, notes) {
            return;
        }
        // It goes on with all that the one contained that it started from.
        let same = |name: &Name| self.opened.contains_key(&(contents, *name));
        let had = PATHS
            .into_iter()
            .filter(same)
            .filter_map(|name| self.had.get(name));
        let had: BTreeSet<_> = had.flatten().copied().chain([contents]).collect();
        self.had.entry(path).or_default().extend(had);
        self.moved_in.remove(path);
        self.last.remove(path);
        // Else it was by a window that doesn't know yet what is there.
        if self.files.get(path) == Some(&contents) {
            let notes = notes.clone();
            let seen = Seen {
                contents,
                notes,
                at,
            };
            self.last.insert(path, seen);
        }
    }

    /// The file at `path` is another, or gone.
    fn forget(&mut self, path: Name) {
        self.last.remove(path);
        self.versions.remove(path);
        self.moved_in.remove(path);
        self.came_from.remove(path);
        self.files.remove(path);
        self.links.remove(path);
    }

    fn open(&mut self, random: &mut Random, noido: usize, name: Name) {
        let Some(path) = self.resolve(name) else {
            return;
        };
        self.log.push(format!("{noido} opens {name}"));
        self.tick();
        let copies = self.copies();
        let key = self.key(path);
        let fault = self.fault(random, noido);
        let is_known = self.knows(path);
        let (slot, state) = self.stores[noido].load(key);
        self.stores[noido].flush();
        self.recover(noido, fault);
        let shown = state.as_ref().map(notes);
        self.check_shown(path, shown.as_ref().unwrap_or(&Notes::new()), is_known);
        assert_eq!(self.copies(), copies, "only a save makes one");
        let (mut before, mut moves) = (vec![], 0);
        if !self.faults {
            let kept = self.open_by_the_rules(noido, path);
            let expected = kept.as_ref().map(|kept| kept.notes.clone());
            assert_eq!(shown, expected, "of {path}");
            if let Some(kept) = kept {
                (before, moves) = (kept.before, kept.moves);
            }
        }
        let (contents, notes) = (self.files[path], shown.unwrap_or_default());
        if self.last.get(path).is_none_or(|last| last.notes != notes) {
            // Taken for another that was moved there, so it is one from now on.
            self.versions.remove(path);
        }
        if state.is_some() {
            if let Some(MovedIn { from, seen, .. }) = self.moved_in.get(path)
                && self.resolve(from).is_none()
                && seen.notes == notes
                // Edited as well, it can't be told from any other.
                && seen.contents == contents
                // Else the path keeps its own, whatever file it is.
                && !self.had.get(path).is_some_and(|had| had.contains(contents))
                // Nor does noido know it after a crash.
                && (fault == Fault::None || self.is_on_disk(path, contents, &notes))
            {
                self.came_from.insert(path, (from, self.clock));
            }
            self.see(path, contents, &notes, fault == Fault::None);
            if fault == Fault::None {
                self.versions.entry(path).or_default().insert(contents);
            }
        }
        if fault != Fault::Crashes {
            let mut versions = self.versions.get(path).cloned().unwrap_or_default();
            versions.insert(contents);
            self.windows.push(Window {
                noido,
                slot,
                path,
                contents,
                before,
                moves,
                notes,
                versions,
            });
        }
    }

    /// Whether the noido of the `window` is still there afterwards.
    fn save(&mut self, random: &mut Random, window: usize) -> bool {
        let saved = self.tick();
        let noido = self.windows[window].noido;
        let fault = self.fault(random, noido);
        let w = &self.windows[window];
        let store = &self.stores[noido];
        store.save(&w.slot, &state(&w.notes)).unwrap();
        store.flush();
        // With the notes that were saved before, a failure loses nothing.
        let landed = !store.take_failure(&w.slot);
        let is_lost = store.loses_work(&w.slot, &state(&w.notes));
        assert!(!(landed && is_lost), "neither saved nor told");
        assert!(landed || fault != Fault::None, "not saved");
        let (path, contents, notes) = (w.path, w.contents, w.notes.clone());
        let kept = Kept {
            path,
            contents,
            before: w.before.clone(),
            notes: notes.clone(),
            followed: self.followed[noido].get(path).copied(),
            moves: w.moves,
            replaced: false,
            saved,
        };
        if landed {
            self.saved.extend(&notes);
            self.versions.insert(path, w.versions.clone());
        }
        self.see(path, contents, &notes, landed);
        if !self.faults {
            self.put(kept);
        }
        self.recover(noido, fault);
        fault != Fault::Crashes
    }

    /// What the window of `noido` that has `path` open finds for the document
    /// that is there now, and what it is by the rules.
    fn look(&self, noido: usize, path: Name) -> (Option<Moved>, Option<usize>) {
        let found = self.stores[noido].finder().moved_here(&self.key(path));
        if self.faults {
            return (found, None);
        }
        let by_the_rules = self.moved(path, self.files[path]);
        assert_eq!(found.is_some(), by_the_rules.is_some(), "moved to {path}");
        (found, by_the_rules)
    }

    /// The window finds that its document has changed.
    fn reload(&mut self, random: &mut Random, window: usize) {
        let w = &self.windows[window];
        let (noido, path) = (w.noido, w.path);
        let Some(&contents) = self.files.get(path).filter(|&&now| now != w.contents) else {
            return;
        };
        self.log.push(format!("{noido} reloads {path}"));
        let key = self.key(path);
        let is_moved = self.look(noido, path).0.is_some();
        // Which the window doesn't know, or not that it is another file.
        let moved_in = self.moved_in.remove(path);
        if !self.save(random, window) {
            return;
        }
        self.last.remove(path);
        if let Some(mut moved_in) = moved_in {
            // It takes the place of what the window just saved, too.
            if let Some(over) = &mut moved_in.over {
                over.extend(&self.windows[window].notes);
            }
            self.moved_in.insert(path, moved_in);
        }
        self.tick();
        let w = &self.windows[window];
        // As the window does with notes that it can't save.
        let is_saved = !self.stores[noido].loses_work(&w.slot, &state(&w.notes));
        // Again, as what it saved may be more.
        let (moved, by_the_rules) = match is_moved && is_saved {
            true => self.look(noido, path),
            false => (None, None),
        };
        self.followed[noido].remove(path);
        if let Some(moved) = moved {
            let copies = self.copies();
            let fault = self.fault(random, noido);
            let is_known = self.knows(path);
            let store = &self.stores[noido];
            let (slot, state) = store.take(&self.windows[window].slot, moved, key);
            store.flush();
            assert_eq!(self.copies(), copies, "kept twice");
            let shown = notes(&state);
            self.check_shown(path, &shown, is_known);
            let w = &mut self.windows[window];
            (w.slot, w.contents, w.notes) = (slot, contents, shown.clone());
            w.versions = BTreeSet::from([contents]);
            self.versions.insert(path, w.versions.clone());
            if let Some(at) = by_the_rules {
                let kept = self.follow(noido, path, at);
                assert_eq!(shown, kept.notes, "taken by {path}");
                let w = &mut self.windows[window];
                (w.before, w.moves) = (kept.before, kept.moves);
            }
            self.see(path, contents, &shown, fault == Fault::None);
            self.recover(noido, fault);
        } else {
            let w = &mut self.windows[window];
            self.stores[noido].rekey(&mut w.slot, key);
            w.before = and_before(&w.before, w.contents, contents);
            w.contents = contents;
            w.versions.insert(contents);
            let shown = w.notes.clone();
            if is_saved {
                self.check_shown(path, &shown, self.knows(path));
            }
            self.save(random, window);
        }
    }

    /// Writes `contents` to the file `path`, in place.
    fn write(&mut self, path: Name, contents: Contents) {
        if self.links.contains_key(path) {
            return;
        }
        self.log.push(format!("{path} contains {contents}"));
        fs::write(self.path(path), contents).unwrap();
        self.files.insert(path, contents);
    }

    /// Opens the document at `path`, or has a window of it take it in.
    fn look_at(&mut self, random: &mut Random, path: Name) {
        let open = self.windows.iter().position(|w| w.path == path);
        match open.filter(|_| random.below(2) == 0) {
            Some(at) => self.reload(random, at),
            None => {
                let noido = random.below(NOIDOS);
                self.open(random, noido, path)
            }
        }
    }

    /// An editor saves the document at `path` many times, with a window open.
    fn edit(&mut self, random: &mut Random, path: Name) {
        self.look_at(random, path);
        let now = self.files.get(path).copied();
        let open = |w: &Window| w.path == path && Some(w.contents) == now;
        let Some(at) = self.windows.iter().position(open) else {
            return;
        };
        for edit in edits() {
            self.write(path, edit);
            let key = self.key(path);
            let w = &mut self.windows[at];
            self.stores[w.noido].rekey(&mut w.slot, key);
            self.followed[w.noido].remove(path);
            w.before = and_before(&w.before, w.contents, edit);
            w.contents = edit;
            w.versions.insert(edit);
        }
        self.save(random, at);
    }

    /// Moves the file at `path` over what is at `to`, or copies it there.
    fn bring(&mut self, path: Name, to: Name, copy: bool) {
        let Some(&contents) = self.files.get(path).filter(|_| to != path) else {
            return;
        };
        let (from, there) = (self.path(path), self.path(to));
        // Not through a link.
        let _ = fs::remove_file(&there);
        let over = self.last.get(to).filter(|last| last.contents != contents);
        let over = over.map(|last| last.notes.clone());
        self.forget(to);
        if copy {
            self.log.push(format!("cp {path} {to}"));
            fs::copy(from, there).unwrap();
        } else {
            self.log.push(format!("mv {path} {to}"));
            fs::rename(from, there).unwrap();
            let last = self.last.get(path).cloned();
            let before = self.came_from.get(path).copied();
            self.forget(path);
            if let Some(seen) = last.filter(|last| !last.notes.is_empty()) {
                let moved = MovedIn {
                    from: path,
                    seen,
                    before,
                    over,
                };
                self.moved_in.insert(to, moved);
            }
        }
        self.files.insert(to, contents);
    }

    fn remove(&mut self, path: Name) {
        self.log.push(format!("rm {path}"));
        fs::remove_file(self.path(path)).unwrap();
        self.forget(path);
    }

    /// Makes the note `note` in some window.
    fn note(&mut self, random: &mut Random, note: usize) {
        if self.windows.is_empty() {
            return;
        }
        // Often in the one opened last.
        let any = random.below(self.windows.len());
        let at = if random.below(2) == 0 {
            self.windows.len() - 1
        } else {
            any
        };
        let w = &mut self.windows[at];
        (self.log).push(format!("{} notes {note} in {}", w.noido, w.path));
        w.notes.insert(note);
        self.save(random, at);
    }

    /// One thing that a reader, or something else, does.
    fn step(&mut self, random: &mut Random, note: usize) {
        let path = random.of(&PATHS);
        let window = |random: &mut Random, world: &Self| {
            (!world.windows.is_empty()).then(|| random.below(world.windows.len()))
        };
        match random.below(19) {
            0 | 1 => self.write(path, random.of(&CONTENTS)),
            // An edit, and undo or a checkout.
            2 | 3 => {
                let Some(&contents) = self.files.get(path) else {
                    return;
                };
                self.write(path, random.of(&CONTENTS));
                self.look_at(random, path);
                self.note(random, note);
                self.write(path, contents);
                self.look_at(random, path);
            }
            4 | 5 => {
                let to = random.of(&PATHS);
                let copy = random.below(3) == 0;
                self.bring(path, to, copy);
                if random.below(2) == 0 {
                    self.look_at(random, to);
                }
            }
            // There and back.
            6 => {
                let to = random.of(&PATHS);
                self.bring(path, to, false);
                self.look_at(random, to);
                self.note(random, note);
                if random.below(2) == 0 {
                    // Built anew in between.
                    self.write(path, random.of(&CONTENTS));
                    self.look_at(random, path);
                }
                self.bring(to, path, false);
                self.look_at(random, path);
                self.look_at(random, path);
            }
            // A new name, more versions than are kept, and the first one again.
            17 => {
                let to = random.of(&PATHS);
                let Some(&contents) = self.files.get(path).filter(|_| to != path) else {
                    return;
                };
                self.look_at(random, path);
                self.bring(path, to, false);
                self.look_at(random, to);
                for other in CONTENTS.into_iter().filter(|&other| other != contents) {
                    self.write(to, other);
                    self.look_at(random, to);
                }
                self.note(random, note);
                self.write(to, contents);
                self.look_at(random, to);
            }
            7 => {
                if self.resolve(path).is_some() || self.links.contains_key(path) {
                    self.remove(path);
                }
            }
            8 => {
                let to = random.of(&PATHS);
                if cfg!(unix) && to != path && self.files.contains_key(to) {
                    self.log.push(format!("ln -s {to} {path}"));
                    let _ = fs::remove_file(self.path(path));
                    self.forget(path);
                    #[cfg(unix)]
                    std::os::unix::fs::symlink(self.path(to), self.path(path)).unwrap();
                    self.links.insert(path, to);
                }
            }
            9..=11 => {
                let noido = random.below(NOIDOS);
                self.open(random, noido, path)
            }
            12 | 13 => self.note(random, note),
            14 => {
                let Some(at) = window(random, self) else {
                    return;
                };
                let w = &mut self.windows[at];
                let Some(old) = w.notes.pop_first() else {
                    return;
                };
                self.log
                    .push(format!("{} drops {old} in {}", w.noido, w.path));
                self.save(random, at);
                self.saved.remove(&old);
            }
            15 => {
                let Some(at) = window(random, self) else {
                    return;
                };
                self.reload(random, at);
            }
            // A copy that is deleted, then many edits, and the first version.
            18 => {
                let to = random.of(&PATHS);
                let Some(&contents) = self.files.get(path).filter(|_| to != path) else {
                    return;
                };
                self.bring(path, to, true);
                self.look_at(random, to);
                self.remove(to);
                self.edit(random, path);
                self.note(random, note);
                self.write(path, contents);
                self.look_at(random, path);
            }
            _ => {
                if random.below(3) == 0 {
                    self.quit(random.below(NOIDOS));
                } else if let Some(at) = window(random, self) {
                    let w = self.windows.swap_remove(at);
                    self.log.push(format!("{} closes {}", w.noido, w.path));
                }
            }
        }
    }

    /// The state files say what the rules do, and whatever became of the
    /// documents, each note is in one of them or in a copy.
    fn check(&self) {
        let (mut there, mut entries) = (Notes::new(), vec![]);
        for file in self.state_files() {
            let entry = crate::read_text(&fs::read_to_string(&file).unwrap()).unwrap();
            let notes = notes(&entry.state());
            there.extend(&notes);
            if file.extension().unwrap() == "toml" {
                let contents = entry.contents().unwrap().to_owned();
                let followed = entry.followed().map(str::to_owned);
                let followed = followed.zip(entry.followed_move());
                let before = entry
                    .before
                    .as_ref()
                    .map_or(String::new(), |b| b.to_string());
                let moves = entry.moves();
                let what = (entry.path.clone(), contents, before, notes, followed, moves);
                entries.push((entry.saved, entry.is_replaced(), what));
            }
        }
        let lost: Vec<_> = self.saved.difference(&there).collect();
        assert!(lost.is_empty(), "lost: {lost:?}");
        if self.faults {
            return;
        }

        let path = |name| self.path(name).to_string_lossy().into_owned();
        let kept = self.kept.iter().map(|kept| {
            let hash = |contents: Contents| blake3::hash(contents.as_bytes()).to_hex().to_string();
            let before: Vec<_> = kept
                .before
                .iter()
                .map(|&b| crate::short(&hash(b)).to_owned())
                .collect();
            let before = match before.is_empty() {
                true => String::new(),
                false => toml::Value::from(before).to_string(),
            };
            let followed = kept.followed.map(|(by, nth)| (path(by), nth));
            let what = (
                path(kept.path),
                hash(kept.contents),
                before,
                kept.notes.clone(),
                followed,
                kept.moves,
            );
            (kept.saved, kept.replaced, what)
        });
        let mut kept: Vec<_> = kept.collect();
        kept.sort();
        entries.sort();
        assert_eq!(entries, kept, "on disk, and by the rules");
    }

    fn is_on_disk(&self, path: Name, contents: Contents, notes: &Notes) -> bool {
        let key = DocKey::new(contents.as_bytes(), &self.path(path));
        let file = self.dir.path().join("state/docs").join(key.file_name());
        let text = fs::read_to_string(file).unwrap_or_default();
        crate::read_text(&text).is_some_and(|entry| {
            entry.contents() == Some(&key.hex()) && self::notes(&entry.state()) == *notes
        })
    }

    fn state_files(&self) -> Vec<PathBuf> {
        let files = fs::read_dir(self.dir.path().join("state/docs"));
        let files = files.into_iter().flatten();
        files.map(|file| file.unwrap().path()).collect()
    }

    /// The copies of what a save would have lost.
    fn copies(&self) -> usize {
        let files = self.state_files().into_iter();
        (files.filter(|file| file.extension().unwrap() != "toml")).count()
    }
}

fn run(seed: u64, faults: bool) {
    // Those that one version is too few for, and all that there are.
    VERSIONS.set(seed.is_multiple_of(2).then_some(1));
    let mut random = Random(seed);
    let mut world = World::new(faults);
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for note in 1..=STEPS {
            world.step(&mut random, note);
            world.check();
        }
        // At the next start, of whatever is there.
        for path in PATHS {
            world.open(&mut random, 0, path);
            world.check();
        }
    }));
    CLOCK.set(None);
    VERSIONS.set(None);
    if let Err(panic) = done {
        eprintln!(
            "seed {seed}, faults: {faults}:\n  {}",
            world.log.join("\n  ")
        );
        std::panic::resume_unwind(panic);
    }
}

fn run_all(faults: bool) {
    // More of them to look for something by hand.
    let more = std::env::var("NOIDO_SEQUENCES").ok();
    let sequences = more.map_or(SEQUENCES, |n| n.parse().expect("a number"));
    for seed in 0..sequences {
        run(seed, faults);
    }
}

#[test]
fn notes_go_by_the_rules_whatever_happens() {
    run_all(false);
}

#[test]
fn notes_go_with_their_documents_though_saves_fail_and_noidos_crash() {
    run_all(true);
}
