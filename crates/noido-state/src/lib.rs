//! Per-document view state, kept in the platform's directory for application
//! state: `<document>-<id>.toml` in `docs/` holds the document's [`DocState`],
//! including its window's [`Frame`].

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use directories::ProjectDirs;
use names::{Found, StateId};
use noido_core::{
    Annotation, AnnotationTarget, Annotations, DocPoint, HighlightColour, History, Location, Note,
    PageTransform, PageTransforms, Pins, Place, PresetId, Quote, Rotation, SIDEBAR_DEFAULT_WIDTH,
    SidebarState, SidebarTab, ViewAnchor, ViewState, ZoomMode,
};
use serde::{Deserialize, Serialize};
use unknown::{Unknown, Unread};
use writer::{DocId, ForDocument, Job, Writer};

mod names;
mod unknown;
mod writer;

const VERSION: u32 = 1;
const STATE_SUFFIX: &str = ".toml";
/// The key of an entry's mark, see [`Entry::anchored_in`].
const MARK: &str = "anchored_in";
/// The mark of places that aren't known to be for any contents: no hash.
const NOWHERE: &str = "";
const OPEN_FILE: &str = "open.toml";
const RECENT_FILE: &str = "recent.toml";
/// How many recently opened files the list keeps.
pub const RECENT_LIMIT: usize = 10;
/// Window files written by noido before the frame moved into the entry.
const LEGACY_WINDOW_SUFFIX: &str = ".window.ron";
const LEGACY_FRAME_SUFFIX: &str = ".frame.toml";
/// How long a temp file, or a legacy window file, must have sat untouched
/// before [`Store::prune`] sweeps it: long enough that no save, and no
/// older noido's window, can still be writing it.
const STALE_AFTER: Duration = Duration::from_secs(60 * 60);

/// Identifies a document: the hash of its content, and its canonical path for
/// finding the state of a file that was edited in place. The path is taken as
/// given: looking it up can take seconds on a busy share.
#[derive(Clone, Debug)]
pub struct DocKey {
    hash: blake3::Hash,
    path: PathBuf,
}

impl DocKey {
    /// A key from all of the bytes. From a mebibyte up they are hashed on
    /// every core, to the same hash: opening waits on this, and one core
    /// takes 300 ms and more to read and hash 140 MB. The mebibyte is a
    /// safe line, not a measured one: blake3 gains from about 128 KiB.
    pub fn new(bytes: &[u8], path: &Path) -> Self {
        const PARALLEL_FROM: usize = 1024 * 1024;
        let hash = if bytes.len() < PARALLEL_FROM {
            blake3::hash(bytes)
        } else {
            blake3::Hasher::new().update_rayon(bytes).finalize()
        };
        Self::from_hash(hash, path)
    }

    /// How much of the end [`DocKey::sampled`] reads: a few thousand entries
    /// of a ZIP archive's central directory.
    pub const SAMPLED_END: usize = 256 * 1024;

    /// A key from the bytes' length, their first four kilobytes and their last
    /// [`SAMPLED_END`](Self::SAMPLED_END). For a ZIP archive that is enough: its central directory
    /// at the end records every entry's CRC and size, so a changed page
    /// changes the key, while hashing the whole of a large book would read
    /// all of it. A PDF's edits nearly always reach its end too: an update is
    /// appended, a rewrite rebuilds the cross-reference table. Not for a
    /// format whose edits can leave both ends untouched.
    pub fn sampled(bytes: &[u8], path: &Path) -> Self {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes[..bytes.len().min(4096)]);
        hasher.update(&bytes[bytes.len().saturating_sub(Self::SAMPLED_END)..]);
        Self::from_hash(hasher.finalize(), path)
    }

    fn from_hash(hash: blake3::Hash, path: &Path) -> Self {
        Self {
            hash,
            path: path.to_path_buf(),
        }
    }

    /// What the document's state file is called when it is made.
    pub fn file_name(&self) -> String {
        names::file_name(self)
    }

    /// The hash as hex.
    pub fn hex(&self) -> String {
        self.hash.to_hex().to_string()
    }
}

/// Where an open document's state lives: its key, and which contents its
/// annotations' places are for.
#[derive(Clone, Debug)]
pub struct Slot {
    key: DocKey,
    /// The hash of the contents that the annotations were last looked for
    /// in, or [`NOWHERE`]; saved with them, so that a start after a move
    /// whose save never came still looks for them.
    anchored_in: String,
    /// The pages of those contents whose text could not be read then. Only
    /// while they are the ones at hand.
    unread_pages: Vec<usize>,
    /// The entry had no mark, so `anchored_in` goes by the file's name.
    by_name: bool,
    /// Tells it from the other open documents, also one with the same key.
    /// The writer forgets the document once the last of these is gone.
    id: Arc<DocId>,
    /// What a newer noido wrote into the entry it was given, to write back
    /// with each save.
    unknown: Unknown,
    /// The view's values in that entry that this build can't read, to write
    /// back until the reader sets others.
    unread: Arc<Mutex<Unread>>,
    /// Called when a save fails, see [`Store::wake_on_failure`]. The writer
    /// has it only as long as the document does.
    wake: Option<Wake>,
}

/// What wakes a document's window, from any thread.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
struct Wake(#[expect(dead_code, reason = "kept for the writer")] Waker);

impl std::fmt::Debug for Wake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Wake")
    }
}

impl Slot {
    pub fn key(&self) -> &DocKey {
        &self.key
    }

    /// Whether the file was edited since the annotations were looked for in
    /// it: their places are those in other contents, or may be.
    pub fn edited(&self) -> bool {
        self.anchored_in != self.key.hex() || !self.unread_pages.is_empty()
    }

    /// The annotations' places are now those in the file as it is; the next
    /// save says so.
    pub fn set_anchored(&mut self) {
        self.set_searched(Vec::new());
    }

    /// The text was searched for the annotations, but for the pages `unread`:
    /// with none, they are [anchored](Self::set_anchored). Otherwise the file
    /// stays [`edited`](Self::edited), and the next start knows which pages
    /// were missed. Whether that is something new to save.
    pub fn set_searched(&mut self, unread: Vec<usize>) -> bool {
        let hex = self.key.hex();
        if self.anchored_in == hex && self.unread_pages == unread {
            return false;
        }
        self.anchored_in = hex;
        self.unread_pages = unread;
        true
    }

    /// The pages that were missed when this very text was last searched for
    /// the annotations; none also when it wasn't searched.
    pub fn unread_pages(&self) -> &[usize] {
        &self.unread_pages
    }

    /// Some of the annotations have places that weren't looked for in the
    /// file as it is: they came back from before it changed.
    pub fn set_unanchored(&mut self) {
        self.anchored_in = NOWHERE.to_owned();
        self.unread_pages.clear();
    }

    /// For a document whose highlights an older noido didn't look for when
    /// its text was edited, as one whose text reflows: the file's name is no
    /// proof then of which contents their places are in, as that noido named
    /// it anew all the same. Where nothing else says so, it isn't known from
    /// here on, also in the next save. Whether that is so: those without a
    /// quote have an [`old_place`](noido_core::Annotation::old_place) then.
    pub fn distrust_name(&mut self) -> bool {
        let by_name = std::mem::take(&mut self.by_name);
        if by_name {
            self.set_unanchored();
            self.unknown.anchored_in = NOWHERE.to_owned();
        }
        by_name
    }
}

/// Where a document's window was, in points: its outer position and its
/// inner size. A frame that has no position (see [`Frame::has_position`])
/// only carries a size.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Frame {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f32>,
    #[serde(default)]
    pub width: f32,
    #[serde(default)]
    pub height: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub maximized: bool,
}

impl Frame {
    /// A size and no place: where a window opens is left to the system.
    pub fn sized(width: f32, height: f32) -> Self {
        Self {
            x: None,
            y: None,
            width,
            height,
            maximized: false,
        }
    }

    /// Whether the frame says where the window was, not only how big.
    pub fn has_position(&self) -> bool {
        matches!((self.x, self.y), (Some(x), Some(y)) if x.is_finite() && y.is_finite())
    }

    /// Whether the numbers can be used: a size that is positive and finite.
    pub fn has_size(&self) -> bool {
        self.width.is_finite() && self.height.is_finite() && self.width > 0.0 && self.height > 0.0
    }
}

/// Where the preview pagelet was, how wide its page was, and whether it
/// was open, on which page. Its height follows the page's aspect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pagelet {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    /// The page it shows: a page's top left, or a character on the page
    /// in text that reflows, its first or the one it was opened at.
    pub page: Option<Place>,
}

/// What is remembered about a document.
#[derive(Clone, Debug, PartialEq)]
pub struct DocState {
    pub view: ViewState,
    pub sidebar: SidebarState,
    pub history: History,
    pub annotations: Vec<Annotation>,
    pub pins: Pins,
    pub pagelet: Option<Pagelet>,
    /// Where the view was in text that reflows; `None` on fixed pages.
    pub anchor: Option<ViewAnchor>,
    /// How the reader turns pages.
    pub transforms: PageTransforms,
    /// Where the document's window was; absent from entries written before
    /// frames moved into the state.
    pub frame: Option<Frame>,
    /// The preset it is typeset by; `None` for a document that isn't
    /// typeset, and in entries from before there were presets.
    pub preset: Option<PresetId>,
}

/// What the reader put on a document: what they would miss if it were lost,
/// unlike the place they were at.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Work {
    annotations: Vec<Annotation>,
    pins: Pins,
    /// The turned pages. Their scales follow from the pages' sizes, and
    /// aren't saved either.
    turns: Vec<(usize, Rotation)>,
}

impl Work {
    fn of(state: &DocState) -> Self {
        Self {
            annotations: state
                .annotations
                .iter()
                .cloned()
                .map(|annotation| Annotation {
                    // Found out by noido, not made by the reader.
                    orphaned: false,
                    old_place: false,
                    ..annotation
                })
                .collect(),
            pins: state.pins.clone(),
            turns: state
                .transforms
                .iter()
                .map(|(page, transform)| (page, transform.rotation))
                .filter(|(_, rotation)| *rotation != Rotation::R0)
                .collect(),
        }
    }

    /// Whether `now` has no more or less of the reader's than this, which is
    /// on disk: the annotations in whatever order, and a quote that this one
    /// lacks no difference. noido fills those in when the document opens.
    pub(crate) fn is(&self, now: &Self) -> bool {
        let same = |disk: &Annotation, now: &Annotation| {
            disk == now
                || disk.quote.is_none()
                    && disk.target == now.target
                    && *disk
                        == Annotation {
                            quote: None,
                            ..now.clone()
                        }
        };
        let (disk, items) = (&self.annotations, &now.annotations);
        self.pins == now.pins
            && self.turns == now.turns
            && (disk == items
                || disk.len() == items.len()
                    && disk.iter().all(|a| items.iter().any(|b| same(a, b)))
                    && items.iter().all(|b| disk.iter().any(|a| same(a, b))))
    }
}

/// `noido` under the `XDG_STATE_HOME` value if it is an absolute path;
/// unset, empty or relative values (which the XDG spec says to ignore)
/// give whatever `fallback` does.
fn state_dir(
    xdg: Option<std::ffi::OsString>,
    fallback: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    match xdg.map(PathBuf::from) {
        Some(base) if base.is_absolute() => Some(base.join("noido")),
        _ => fallback(),
    }
}

/// The state directory and the documents' files in it.
///
/// Its files are written on a thread of its own, which the clones of a
/// store share: a write returns before it reaches the disk, and writes
/// land in the order they were made. A document's file with annotations
/// that what replaces it was made without is kept there first, under
/// another name. Reads see the writes: a list reads as its queued write,
/// and a document's entry is read once the queue is empty.
/// [`flush`](Self::flush) waits for the queue, and so does dropping the
/// last clone.
///
/// Make one store for a directory and clone it: two stores there would
/// write at the same time, through the same temp file names.
#[derive(Clone)]
pub struct Store {
    dir: PathBuf,
    docs: PathBuf,
    writer: Arc<Writer>,
}

impl Store {
    pub fn at(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            docs: dir.join("docs"),
            writer: Arc::default(),
        }
    }

    /// Waits until every write made so far has landed, or failed.
    pub fn flush(&self) {
        self.writer.flush();
    }

    /// [`flush`](Self::flush), but for no longer than `limit`: whether the
    /// writes are done.
    pub fn flush_within(&self, limit: Duration) -> bool {
        self.writer.flush_within(limit)
    }

    /// Waits no more for writes that aren't done, neither in
    /// [`flush`](Self::flush) nor when the last store goes: one that hangs
    /// would keep noido from ending.
    pub fn give_up(&self) {
        self.writer.give_up();
    }

    /// Why `slot`'s last write failed, for the reader; `None` once one has
    /// landed. Unlike [`take_failure`](Self::take_failure) it stays.
    pub fn save_error(&self, slot: &Slot) -> Option<String> {
        self.writer.error(*slot.id)
    }

    /// Whether ending now would lose the reader's work: whether the notes,
    /// highlights, pins or page turns in `state` differ from those last on
    /// disk for `slot`'s document. The reading place and how the document
    /// is shown, scale to fit among it, don't count.
    pub fn loses_work(&self, slot: &Slot, state: &DocState) -> bool {
        !self.writer.has_landed(*slot.id, &Work::of(state))
    }

    /// Whether `slot`'s state is to be saved again: its last write failed,
    /// or a [`rekey`](Self::rekey) found no file of its own to move. Told
    /// once, and only to the document whose save or move it was.
    pub fn take_failure(&self, slot: &Slot) -> bool {
        self.writer.take_failure(*slot.id)
    }

    /// Calls `wake` from the writer's thread each time there is something
    /// for [`take_failure`](Self::take_failure) to tell `slot`'s document,
    /// so that its window needn't look. `wake` must not wait for the store.
    pub fn wake_on_failure(&self, slot: &mut Slot, wake: Waker) {
        self.writer.wake_on_failure(*slot.id, &wake);
        slot.wake = Some(Wake(wake));
    }

    /// Whether a write or move of `slot`'s state is queued or under way.
    pub fn pending(&self, slot: &Slot) -> bool {
        self.writer.pending(&self.id(&slot.key))
    }

    /// Keeps the writer from taking jobs until [`release`](Self::release).
    #[cfg(test)]
    fn hold(&self) {
        self.writer.hold(true);
    }

    #[cfg(test)]
    fn release(&self) {
        self.writer.hold(false);
    }

    /// How many jobs the writer has done.
    #[cfg(test)]
    fn finished(&self) -> usize {
        self.writer.finished()
    }

    /// How many documents the writer remembers something of.
    #[cfg(test)]
    fn remembered(&self) -> usize {
        self.writer.remembered()
    }

    /// noido's state directory: `$XDG_STATE_HOME/noido` when that is set to
    /// an absolute path, on every platform; otherwise the platform's own
    /// (the local application data directory where there is no state one).
    pub fn open_default() -> Option<Self> {
        let dir = state_dir(std::env::var_os("XDG_STATE_HOME"), || {
            let dirs = ProjectDirs::from("", "", "noido")?;
            Some(
                dirs.state_dir()
                    .unwrap_or_else(|| dirs.data_local_dir())
                    .to_path_buf(),
            )
        })?;
        Some(Self::at(&dir))
    }

    /// The document's slot and saved state: by hash, else by path (a file
    /// edited in place), in which case its state file is re-filed under the
    /// new hash. Missing, unreadable or unknown entries give no state.
    pub fn load(&self, key: DocKey) -> (Slot, Option<DocState>) {
        self.flush();
        // Each opening is a document of its own, in every store.
        static OPENED: AtomicU64 = AtomicU64::new(0);
        let id = Arc::new(OPENED.fetch_add(1, Ordering::Relaxed));
        self.writer.opened(&id);
        let own = self.id(&key);
        let read = || {
            let found = names::find(&own).ok()??;
            let (entry, content) = self.read_for_document(&found)?;
            Some((found, entry, content))
        };
        // Twice: another process may rename the file before it is read.
        let by_hash = read().or_else(read);
        let by_path = by_hash.is_none();
        let Some((found, entry, content)) =
            by_hash.or_else(|| self.find_by_path(&key.path, |found| self.read_for_document(found)))
        else {
            let slot = Slot {
                anchored_in: key.hex(),
                unread_pages: Vec::new(),
                by_name: false,
                key,
                id,
                unknown: Unknown::default(),
                unread: Arc::default(),
                wake: None,
            };
            return (slot, None);
        };
        #[cfg(test)]
        writer_tests::after_read();
        if !entry.loses_annotations() {
            // By what was read: another document's save may have landed since.
            self.writer.own(&found.id, *id, content);
        }
        // An entry from before the mark is for the contents that name it. A
        // name with only the start of the hash doesn't tell: no noido that
        // gives such names leaves the mark out.
        let mut anchored_in = entry
            .mark()
            .or(hash_of_name(&found.file))
            .unwrap_or(NOWHERE)
            .to_owned();
        if by_path && anchored_in == key.hex() {
            // Whatever it says, as in `marked_to_move`.
            anchored_in = NOWHERE.to_owned();
        }
        let hex = key.hex();
        let state = entry.state_in(|mark| mark.unwrap_or(&anchored_in) == hex);
        // Before the job, which takes it back if there is nothing to move.
        self.writer.landed(*id, Work::of(&state));
        let named = self.docs.join(key.file_name());
        self.writer.push(if by_path {
            // Best effort: the state is returned even if re-filing fails.
            Job::Rename {
                from: found.id,
                file: Some(found.file),
                to: own,
                named,
                document: *id,
            }
        } else {
            Job::Name { id: own, named }
        });
        let by_name = entry.mark().is_none();
        let mut unknown = entry.unknown();
        unknown.anchored_in.clone_from(&anchored_in);
        if entry.has_row_for_other_than(&anchored_in) {
            // To be looked for, with all the others: saved without marks of
            // their own, the entry's has to do for them.
            anchored_in = NOWHERE.to_owned();
        }
        let mut unread_pages = Vec::new();
        if anchored_in == key.hex() {
            match entry.unread_pages() {
                Some(pages) => unread_pages = pages,
                None => anchored_in = NOWHERE.to_owned(),
            }
        }
        let slot = Slot {
            key,
            anchored_in,
            unread_pages,
            by_name,
            id,
            unknown,
            unread: Arc::new(Mutex::new(entry.unread())),
            wake: None,
        };
        (slot, Some(state))
    }

    /// The size of the most recently written frame that has one, with no
    /// place: a document with no frame of its own opens as big as the last.
    /// It waits for no write, as [`frame_for`](Self::frame_for).
    pub fn last_frame(&self) -> Option<Frame> {
        self.last_size(&self.queued_entries())
    }

    /// The frame a document at `path`, its canonical path, opens with
    /// before its content is known: the one saved for the path, else the
    /// last window's size. Only a lookup: no document is given what is
    /// read, so every file keeps its owner, also one that can't be read.
    /// It is for a UI thread, so it doesn't wait for the writes, which a
    /// disk that doesn't answer never ends: it looks among them too.
    pub fn frame_for(&self, path: &Path) -> Option<Frame> {
        // Before the files: a write that lands in between is seen twice,
        // not missed.
        let queued = self.queued_entries();
        let name = path.to_string_lossy();
        let saved = match queued.iter().find(|(_, entry)| entry.path == name) {
            Some((_, entry)) => entry.state().frame,
            None => self
                .find_by_path(path, |found| {
                    if is_queued(&queued, found) {
                        return None;
                    }
                    read_hashed(&fs::read_to_string(&found.file).ok()?)
                })
                .and_then(|(_, entry, _)| entry.state().frame),
        };
        saved.or_else(|| self.last_size(&queued))
    }

    /// What the writes still to land leave in the documents' files, with
    /// the ids of those, the newest first.
    fn queued_entries(&self) -> Vec<(StateId, Entry)> {
        self.writer
            .queued_documents()
            .into_iter()
            .filter_map(|(id, text)| Some((id, read_text(&text)?)))
            .collect()
    }

    /// [`last_frame`](Self::last_frame), with `queued` still to be written.
    fn last_size(&self, queued: &[(StateId, Entry)]) -> Option<Frame> {
        let size = |entry: &Entry| {
            let frame = entry.frame.filter(Frame::has_size)?;
            Some(Frame::sized(frame.width, frame.height))
        };
        queued
            .iter()
            .find_map(|(_, entry)| size(entry))
            .or_else(|| {
                names::all(&self.docs)
                    .into_iter()
                    .filter(|found| !is_queued(queued, found))
                    .find_map(|found| size(&read_entry(&found.file)?))
            })
    }

    /// Queues the document's state for writing; the file is replaced
    /// atomically, once the new copy is on disk. The error is only for a
    /// state that can't be written out; a write that fails is told by
    /// [`take_failure`](Self::take_failure).
    pub fn save(&self, slot: &Slot, state: &DocState) -> io::Result<()> {
        let key = &slot.key;
        let mut entry = Entry::new(&key.path, state);
        entry.anchored_in = Some(slot.anchored_in.clone().into());
        entry.mark_places(&state.annotations, &key.hex());
        if !slot.unread_pages.is_empty() {
            let pages = slot.unread_pages.iter().map(|&page| page as i64);
            entry.unread_pages = Some(pages.collect::<Vec<_>>().into());
        }
        let mut unread = slot.unread.lock().unwrap_or_else(PoisonError::into_inner);
        // Only an entry a newer build wrote to goes through a table, which
        // writes its keys in another order.
        let text = if slot.unknown.is_empty() && unread.is_empty() {
            toml::to_string(&entry)
        } else {
            let mut table = toml::Table::try_from(&entry).map_err(io::Error::other)?;
            slot.unknown.merge_into(&mut table);
            unread.merge_into(&mut table);
            toml::to_string(&table)
        }
        .map_err(io::Error::other)?;
        let temp = self
            .docs
            .join(format!("{}.tmp-{}", key.hex(), std::process::id()));
        self.writer.push(Job::Write {
            named: self.docs.join(key.file_name()),
            temp,
            text,
            document: Some(ForDocument {
                id: self.id(key),
                document: *slot.id,
                work: Arc::new(Work::of(state)),
            }),
        });
        Ok(())
    }

    /// Writes the documents that are open, in order, for the next start to
    /// reopen; the file is replaced atomically, once the new copy is on disk.
    /// An empty list clears it.
    pub fn save_open(&self, paths: &[PathBuf]) -> io::Result<()> {
        self.save_list(OPEN_FILE, paths)
    }

    /// The documents [`save_open`](Self::save_open) wrote; none when the
    /// file is missing or unreadable.
    pub fn load_open(&self) -> Vec<PathBuf> {
        self.read_list(OPEN_FILE)
    }

    /// Puts `path` at the front of the recently opened files, out of
    /// wherever it was, and drops the oldest beyond [`RECENT_LIMIT`]; the
    /// file is replaced atomically, once the new copy is on disk. Give the
    /// canonical path, so that a document reached two ways is one entry.
    pub fn note_recent(&self, path: &Path) -> io::Result<()> {
        let mut paths = self.read_list(RECENT_FILE);
        paths.retain(|known| known != path);
        paths.insert(0, path.to_path_buf());
        paths.truncate(RECENT_LIMIT);
        self.save_list(RECENT_FILE, &paths)
    }

    /// The recently opened files, newest first, also the ones that have
    /// gone from disk since; at most [`RECENT_LIMIT`], whatever the file
    /// says.
    pub fn recent(&self) -> Vec<PathBuf> {
        let mut recent = self.read_list(RECENT_FILE);
        recent.truncate(RECENT_LIMIT);
        recent
    }

    /// [`recent`](Self::recent) without the files that have gone. It looks
    /// for each, which can take seconds on a share: not for a UI thread.
    pub fn load_recent(&self) -> Vec<PathBuf> {
        let mut recent = self.recent();
        recent.retain(|path| path.exists());
        recent
    }

    /// Forgets every recently opened file.
    pub fn clear_recent(&self) -> io::Result<()> {
        self.save_list(RECENT_FILE, &[])
    }

    /// Writes `paths` to `name` in the state directory, one path a line
    /// of TOML; the file is replaced atomically, once the new copy is on
    /// disk. An empty list clears it.
    fn save_list(&self, name: &str, paths: &[PathBuf]) -> io::Result<()> {
        let list = PathList {
            version: VERSION,
            paths: paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
        };
        let text = toml::to_string(&list).map_err(io::Error::other)?;
        let temp = self.dir.join(format!("{name}.tmp-{}", std::process::id()));
        self.writer.push(Job::Write {
            named: self.dir.join(name),
            temp,
            text,
            document: None,
        });
        Ok(())
    }

    /// The paths [`save_list`](Self::save_list) wrote to `name`, or is
    /// still to write; none when the file is missing, unreadable or another
    /// version's.
    fn read_list(&self, name: &str) -> Vec<PathBuf> {
        let file = self.dir.join(name);
        let Some(text) = self
            .writer
            .queued_text(&file)
            .or_else(|| fs::read_to_string(&file).ok())
        else {
            return vec![];
        };
        match toml::from_str::<PathList>(&text) {
            Ok(list) if list.version == VERSION => {
                list.paths.into_iter().map(PathBuf::from).collect()
            }
            _ => vec![],
        }
    }

    /// Moves the slot's state to `key`, the document's new hash. Best
    /// effort: without a file of its own that can be moved, the state is to
    /// be saved under `key`, as [`take_failure`](Self::take_failure) tells.
    /// The document is [`edited`](Slot::edited) until it is said that its
    /// annotations were looked for in the new contents, also when it had
    /// those before.
    pub fn rekey(&self, slot: &mut Slot, key: DocKey) {
        if key.hash == slot.key.hash {
            slot.key = key;
            return;
        }
        slot.unread_pages.clear();
        // Back in the contents of its mark: as in `marked_to_move`.
        if slot.anchored_in == key.hex() {
            slot.anchored_in = NOWHERE.to_owned();
        }
        self.writer.push(Job::Rename {
            from: self.id(&slot.key),
            file: None,
            to: self.id(&key),
            named: self.docs.join(key.file_name()),
            document: *slot.id,
        });
        slot.key = key;
    }

    /// Deletes all but the `keep` most recently written documents' files,
    /// along with the temp files a failed or interrupted save left behind
    /// and the window and frame files an older noido wrote, once they are
    /// an hour old. An older entry stays while it holds highlights, notes or
    /// pins, or can't be read in full and so may hold some, or has a key or
    /// a value of a newer noido's, which may be some: the annotations
    /// cannot be recovered from the document, so age never drops them. Nor
    /// are the copies of damaged files removed.
    pub fn prune(&self, keep: usize) {
        self.flush();
        for found in names::all(&self.docs).iter().skip(keep) {
            // An entry that can't be read in full may hold annotations.
            let bare = read_entry(&found.file).is_some_and(|entry| {
                !entry.loses_annotations()
                    && !entry.has_annotations()
                    && entry.unread.is_empty()
                    && entry.unknown().is_empty()
            });
            if bare {
                let _ = fs::remove_file(&found.file);
            }
        }
        // Written by noido before the frame moved into the entry.
        self.remove_stale(&self.docs, is_legacy_window);
        self.remove_stale(&self.docs, is_temp);
        self.remove_stale(&self.dir, is_temp);
    }

    /// The names of the files in `dir` that `stale` accepts and that nothing
    /// has touched for [`STALE_AFTER`]; one whose time can't be read is left
    /// be.
    fn stale_files(&self, dir: &Path, stale: impl Fn(&str) -> bool) -> Vec<String> {
        let Ok(entries) = fs::read_dir(dir) else {
            return vec![];
        };
        entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                if !stale(&name) {
                    return None;
                }
                let modified = entry.metadata().and_then(|file| file.modified()).ok()?;
                let old = SystemTime::now()
                    .duration_since(modified)
                    .is_ok_and(|age| age > STALE_AFTER);
                old.then_some(name)
            })
            .collect()
    }

    /// Removes the files in `dir` that `stale` accepts and that nothing has
    /// touched for [`STALE_AFTER`].
    fn remove_stale(&self, dir: &Path, stale: impl Fn(&str) -> bool) {
        for name in self.stale_files(dir, stale) {
            let _ = fs::remove_file(dir.join(name));
        }
    }

    /// The file `slot`'s settings are saved in, whether or not it has been
    /// written yet.
    pub fn state_path(&self, slot: &Slot) -> PathBuf {
        names::find(&self.id(&slot.key))
            .ok()
            .flatten()
            .map(|found| found.file)
            .unwrap_or_else(|| self.docs.join(slot.key.file_name()))
    }

    /// What stands for the document's file, whatever that is called.
    fn id(&self, key: &DocKey) -> StateId {
        StateId::new(&self.docs, key)
    }

    /// The entry in the file `found`, read to open a document, and the hash
    /// of the text it was read from. One that is there and isn't given in
    /// full, whether damaged or out of reach just now, isn't the document's
    /// own: that is saved without those annotations, so the writer keeps the
    /// file before it is replaced, however well it reads by then. Nor does
    /// it stay one of a document that was closed, or it couldn't be moved.
    fn read_for_document(&self, found: &Found) -> Option<(Entry, blake3::Hash)> {
        #[cfg(test)]
        writer_tests::before_read();
        let entry = match fs::read_to_string(&found.file) {
            Ok(text) => read_hashed(&text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
            Err(_) => None,
        };
        if entry
            .as_ref()
            .is_none_or(|(entry, _)| entry.loses_annotations())
        {
            self.writer.disown(&found.id);
        }
        entry
    }

    /// The newest entry for `path`, with its file and the hash of its text,
    /// as `read` gives them: it is asked for every file there is. A file
    /// with a new name goes before one with an old name. Entries saved
    /// within the same second go by the file's finer modification time,
    /// then by the greater id, so the directory's order never decides.
    fn find_by_path(
        &self,
        path: &Path,
        read: impl Fn(&Found) -> Option<(Entry, blake3::Hash)>,
    ) -> Option<(Found, Entry, blake3::Hash)> {
        let path = path.to_string_lossy();
        names::all(&self.docs)
            .into_iter()
            .filter_map(|found| {
                let (entry, content) = read(&found)?;
                (entry.path == path).then_some((found, entry, content))
            })
            .max_by(|(a, a_entry, _), (b, b_entry, _)| {
                let a = (a.new, a_entry.saved, a.modified, &a.id);
                a.cmp(&(b.new, b_entry.saved, b.modified, &b.id))
            })
    }
}

/// Whether one of the `queued` writes is to replace the file `found`.
fn is_queued(queued: &[(StateId, Entry)], found: &Found) -> bool {
    queued.iter().any(|(id, _)| *id == found.id)
}

/// Whether a file name is a window or frame file an older noido wrote.
fn is_legacy_window(name: &str) -> bool {
    name.ends_with(LEGACY_WINDOW_SUFFIX) || name.ends_with(LEGACY_FRAME_SUFFIX)
}

/// Whether a file name is a save's temp file: `<name>.tmp-<pid>` for an
/// entry or a list, and `<name>.frame-tmp-<pid>` for a frame file an older
/// noido wrote.
fn is_temp(name: &str) -> bool {
    let Some((stem, pid)) = name.rsplit_once('-') else {
        return false;
    };
    !pid.is_empty()
        && pid.bytes().all(|b| b.is_ascii_digit())
        && (stem.ends_with(".tmp") || stem.ends_with(".frame-tmp"))
}

fn read_entry(path: &Path) -> Option<Entry> {
    read_text(&fs::read_to_string(path).ok()?)
}

/// The entry `text` holds, if it is one this build reads.
fn read_text(text: &str) -> Option<Entry> {
    parse_entry(text).filter(|entry| entry.version == VERSION)
}

/// The entry `text` holds, as [`read_text`] reads it, and the text's hash.
fn read_hashed(text: &str) -> Option<(Entry, blake3::Hash)> {
    read_text(text).map(|entry| (entry, blake3::hash(text.as_bytes())))
}

/// The document hash that names the entry `file`; `None` for another name.
fn hash_of_name(file: &Path) -> Option<&str> {
    let hex = file.file_name()?.to_str()?.strip_suffix(STATE_SUFFIX)?;
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hex)
}

/// Whether the entry in `bytes` says which contents its places are for.
fn is_marked(bytes: &[u8]) -> bool {
    let entry = std::str::from_utf8(bytes).ok().and_then(read_text);
    entry.is_some_and(|entry| entry.mark().is_some())
}

/// Whether nothing but its file's name says which contents the entry in
/// `bytes` has places for, and there is a highlight or note without a quote:
/// where nobody looked for it when the document was edited, the name is no
/// proof, and what doesn't trust it has to see that there is no mark. See
/// [`Slot::distrust_name`].
fn goes_by_name(bytes: &[u8]) -> bool {
    let entry = std::str::from_utf8(bytes).ok().and_then(read_text);
    entry.is_some_and(|entry| {
        entry.mark().is_none()
            && (entry.highlights.iter().any(|row| row.quote.is_none())
                || entry.notes.iter().any(|row| row.quote.is_none()))
    })
}

/// The entry in `bytes`, whose file is `from`, with a mark that says which
/// contents its places are for. It is to move to the id `to`, or without one
/// to get a new name for the same contents.
///
/// Where it has no mark, it gets the hash that an old name has, as a new name
/// has only a part of it; from a new name it moves with [`NOWHERE`], or an
/// old name that it comes under would speak for it. The mark of the very
/// contents it moves to is no proof that its places are for them: an older
/// noido leaves the mark as it is when it moves the highlights. Such a mark
/// becomes [`NOWHERE`] too. Nothing else in it is touched, or where the mark can't be put
/// in as a line, as next to a note with one like it, nothing but its form.
/// `None` when it can stay as it is, or isn't an entry that this build reads.
fn marked_to_move(from: &Path, to: Option<&StateId>, bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let entry = read_text(text)?;
    let mark = match entry.mark() {
        None => hash_of_name(from).or(to.map(|_| NOWHERE))?,
        Some(mark) if to.is_some_and(|to| to.is_of(mark)) => NOWHERE,
        Some(_) => return None,
    };
    let line = format!("{MARK} = \"{mark}\"\n");
    let is_mark = |line: &&str| {
        line.split_once('=')
            .is_some_and(|(key, _)| key.trim() == MARK)
    };
    let marked = match text.split_inclusive('\n').find(is_mark) {
        Some(other) => text.replacen(other, &line, 1),
        None => line + text,
    };
    // Not every entry that is read goes into a table: see `Entry::raw`.
    let Ok(mut table) = toml::from_str::<toml::Table>(text) else {
        return read_text(&marked)
            .is_some_and(|entry| entry.mark() == Some(mark))
            .then_some(marked);
    };
    table.insert(MARK.to_owned(), mark.into());
    if toml::from_str::<toml::Table>(&marked).is_ok_and(|marked| marked == table) {
        return Some(marked);
    }
    toml::to_string(&table).ok()
}

/// Why replacing a document's file that holds `bytes` with `new` may lose
/// annotations, said of the file; `None` if it can't. It may when not all
/// of its highlights, notes and pins can be read, and when `new` lacks some,
/// or something a newer noido wrote, and isn't by the file's `own`er, which
/// can have dropped them only on purpose. A value of the view that can't be
/// read counts too, unless `new` has it as it is. A lost page's turn or step
/// of Back doesn't.
fn at_risk(bytes: &[u8], own: bool, new: &[u8]) -> Option<&'static str> {
    let read = |bytes| std::str::from_utf8(bytes).ok().and_then(read_text);
    match read(bytes) {
        Some(entry)
            if !entry.loses_annotations()
                && (entry.unread.is_empty()
                    || read(new).is_some_and(|new| new.has_unread_of(&entry))) =>
        {
            (!own && !has_all_of(new, bytes))
                .then_some("holds annotations that the new entry lacks")
        }
        _ => Some("could not be read in full"),
    }
}

/// Whether the entry in `bytes` has all the highlights, notes and pins of
/// the one in `other`, row for row, and each key at the top that this build
/// doesn't know, or can't read, with its value: that may be a newer noido's
/// annotations.
/// Not if either can't be read, or `other` not in full.
fn has_all_of(bytes: &[u8], other: &[u8]) -> bool {
    let read = |bytes| std::str::from_utf8(bytes).ok().and_then(read_text);
    let rows = |entry: &Entry, list: &str| {
        let rows = entry.raw.as_ref().and_then(|raw| raw.get(list)?.as_array());
        rows.cloned().unwrap_or_default()
    };
    let Some(other) = read(other).filter(|other| !other.loses_annotations()) else {
        return false;
    };
    let unknown = other.unknown();
    if !other.has_annotations() && unknown.top().is_empty() && other.unread.is_empty() {
        return true;
    }
    read(bytes).is_some_and(|entry| {
        ["highlights", "notes", "pins"].iter().all(|list| {
            let had = rows(&entry, list);
            rows(&other, list).iter().all(|row| had.contains(row))
        }) && entry.has_unread_of(&other)
            && unknown
                .top()
                .iter()
                .all(|(key, value)| entry.raw.as_ref().and_then(|raw| raw.get(key)) == Some(value))
    })
}

/// The entry `text` holds: the entry as it stands, or else the entry with
/// the rows of its lists and the fields of its view that can't be read left
/// out. One hand edit gone wrong, or one new value from a newer noido, then
/// costs a highlight, a page's turn, a step of Back or the zoom, not the
/// document's other annotations and place.
fn parse_entry(text: &str) -> Option<Entry> {
    if let Ok(mut entry) = toml::from_str::<Entry>(text) {
        entry.raw = toml::from_str(text).ok();
        if entry.raw.is_none() || is_tab(&entry.sidebar_tab) {
            return Some(entry);
        }
    }
    let mut raw: toml::Table = toml::from_str(text).ok()?;
    // Not `||`: every list is mended, not just the first that needs it.
    let annotations = [
        drop_unreadable::<StoredHighlight>(&mut raw, "highlights"),
        drop_unreadable::<StoredNote>(&mut raw, "notes"),
        drop_unreadable::<StoredPin>(&mut raw, "pins"),
    ]
    .contains(&true);
    let others = [
        drop_unreadable::<StoredPage>(&mut raw, "pages"),
        drop_unreadable::<StoredPlace>(&mut raw, "back"),
        drop_unreadable::<StoredPlace>(&mut raw, "forward"),
    ]
    .contains(&true);
    let unread = take_unread(&mut raw);
    // Neither is what the entry tripped on.
    if !annotations && !others && unread.is_empty() {
        return None;
    }
    let mut entry: Entry = raw.clone().try_into().ok()?;
    entry.raw = Some(raw);
    entry.dropped = annotations;
    entry.unread = unread;
    Some(entry)
}

/// Takes the fields of the view that can't be read out of `entry`.
fn take_unread(entry: &mut toml::Table) -> toml::Table {
    fn reads<T: serde::de::DeserializeOwned>(value: &toml::Value) -> bool {
        value.clone().try_into::<T>().is_ok()
    }
    type Reads = fn(&toml::Value) -> bool;
    let fields: [(&str, Reads); 19] = [
        ("zoom", reads::<Zoom>),
        ("scale", reads::<f32>),
        ("continuous", reads::<bool>),
        ("dual", reads::<bool>),
        ("odd_left", reads::<bool>),
        ("gapless", reads::<bool>),
        ("page", reads::<usize>),
        ("x", reads::<f32>),
        ("y", reads::<f32>),
        ("anchor_part", reads::<usize>),
        ("anchor_char", reads::<usize>),
        ("layout", reads::<String>),
        ("sidebar_open", reads::<bool>),
        ("sidebar_width", reads::<f32>),
        ("sidebar_tab", |value| value.as_str().is_some_and(is_tab)),
        ("scale_to_fit", reads::<bool>),
        ("preset", reads::<String>),
        ("pagelet", reads::<StoredPagelet>),
        ("frame", reads::<Frame>),
    ];
    let mut unread = toml::Table::new();
    for (field, reads) in fields {
        if entry.get(field).is_some_and(|value| !reads(value))
            && let Some(value) = entry.remove(field)
        {
            unread.insert(field.to_owned(), value);
        }
    }
    unread
}

/// Whether `name` is a sidebar tab this build knows, or none was saved.
fn is_tab(name: &str) -> bool {
    matches!(name, "" | "thumbnails" | "outline" | "pins")
}

/// Drops the rows of the list `key` in `entry` that don't read as a `T`,
/// and the list itself if that leaves none; whether any were dropped.
fn drop_unreadable<T: serde::de::DeserializeOwned>(entry: &mut toml::Table, key: &str) -> bool {
    let Some(rows) = entry.get_mut(key).and_then(toml::Value::as_array_mut) else {
        return false;
    };
    let count = rows.len();
    rows.retain(|row| row.clone().try_into::<T>().is_ok());
    let (dropped, empty) = (rows.len() != count, rows.is_empty());
    if dropped && empty {
        entry.remove(key);
    }
    dropped
}

/// The TOML form of a list of paths: the open documents, or the recent
/// ones.
#[derive(Serialize, Deserialize)]
struct PathList {
    version: u32,
    paths: Vec<String>,
}

/// The TOML form of a document's state.
#[derive(Serialize, Deserialize)]
struct Entry {
    version: u32,
    path: String,
    /// Seconds since the Unix epoch.
    saved: u64,
    /// The hash of the contents that the annotations' places are for: not
    /// the one in the file's name when the document changed and they haven't
    /// been looked for since, and [`NOWHERE`] when it isn't known. Absent
    /// from files written before it existed; anything but a text counts as
    /// absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anchored_in: Option<toml::Value>,
    /// The pages of those contents whose text could not be read when it was
    /// searched, from 0: what wasn't found may be on them. Absent when all
    /// could.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unread_pages: Option<toml::Value>,
    #[serde(flatten)]
    place: StoredView,
    // Absent from files written before the sidebar existed.
    #[serde(default)]
    sidebar_open: bool,
    #[serde(default = "default_sidebar_width")]
    sidebar_width: f32,
    /// "outline", "pins" or "thumbnails"; absent or unknown means
    /// thumbnails.
    #[serde(default = "first_tab")]
    sidebar_tab: String,
    // Absent from files written before pages could be scaled to fit, and
    // when it is off. Before the tables, which end the file's scalars.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    scale_to_fit: bool,
    // The id of the document's typeset preset. Absent from files written
    // before presets, and for documents that aren't typeset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preset: Option<String>,
    // Absent from files written before history existed. Old entries carry
    // the view fields too; serde ignores them.
    #[serde(default)]
    back: Vec<StoredPlace>,
    #[serde(default)]
    forward: Vec<StoredPlace>,
    // Absent from files written before highlights existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    highlights: Vec<StoredHighlight>,
    // Absent from files written before notes existed, and without any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    notes: Vec<StoredNote>,
    // Absent from files written before pins existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pins: Vec<StoredPin>,
    // Absent from files written before the pagelet was remembered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pagelet: Option<StoredPagelet>,
    // Absent from entries written before the frame moved here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    frame: Option<Frame>,
    // Absent from files written before pages could be turned. Written
    // last: an array of tables ends the file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pages: Vec<StoredPage>,
    /// The entry as read, for what a newer build wrote into it; without
    /// the rows that were dropped, so its rows pair with the lists above
    /// and no damage is written back. `None` when a number in it is too
    /// big for a table.
    #[serde(skip)]
    raw: Option<toml::Table>,
    /// Whether rows of `highlights`, `notes` or `pins` were dropped.
    #[serde(skip)]
    dropped: bool,
    /// The view's fields that this build can't read, as they were; they are
    /// not in `raw`, and have their defaults here.
    #[serde(skip)]
    unread: toml::Table,
}

/// The TOML form of a page's transform: its rotation in degrees.
#[derive(Serialize, Deserialize, Clone, Copy)]
struct StoredPage {
    page: usize,
    /// The turn in degrees, read from a number, a float or a string of whole
    /// degrees; any other value is [`NO_ANGLE`], which the load drops as it
    /// drops an angle that isn't a quarter turn.
    #[serde(default = "no_angle", deserialize_with = "loose_degrees")]
    rotation: u16,
}

/// What an unreadable angle reads as: no angle, so its row is dropped on
/// load like an angle that isn't a quarter turn.
const NO_ANGLE: u16 = u16::MAX;

fn no_angle() -> u16 {
    NO_ANGLE
}

/// Reads a page's angle loosely: a number, a float or a string of whole
/// degrees reads as a turn, and any other value is [`NO_ANGLE`] rather than
/// an error, so a bad angle costs its page's turn and not the rest of the
/// entry.
fn loose_degrees<'de, D>(deserializer: D) -> Result<u16, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserializer.deserialize_any(Angle)
}

/// The visitor behind [`loose_degrees`]: the angle a TOML value reads as, or
/// [`NO_ANGLE`] for a value that isn't one.
struct Angle;

impl<'de> serde::de::Visitor<'de> for Angle {
    type Value = u16;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an angle in degrees")
    }

    fn visit_i64<E: serde::de::Error>(self, n: i64) -> Result<u16, E> {
        Ok(u16::try_from(n).unwrap_or(NO_ANGLE))
    }

    fn visit_u64<E: serde::de::Error>(self, n: u64) -> Result<u16, E> {
        Ok(u16::try_from(n).unwrap_or(NO_ANGLE))
    }

    // An integer too big for a `u16` to hold, as all `i128`/`u128` readings
    // are.
    fn visit_i128<E: serde::de::Error>(self, _: i128) -> Result<u16, E> {
        Ok(NO_ANGLE)
    }

    fn visit_u128<E: serde::de::Error>(self, _: u128) -> Result<u16, E> {
        Ok(NO_ANGLE)
    }

    fn visit_f64<E: serde::de::Error>(self, n: f64) -> Result<u16, E> {
        Ok(if n.fract() == 0.0 {
            u16::try_from(n as i64).unwrap_or(NO_ANGLE)
        } else {
            NO_ANGLE
        })
    }

    fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<u16, E> {
        Ok(text
            .trim()
            .parse::<i64>()
            .map_or(NO_ANGLE, |n| u16::try_from(n).unwrap_or(NO_ANGLE)))
    }

    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<u16, E> {
        Ok(NO_ANGLE)
    }

    // An array or a table, or a datetime on its way through a map: not an
    // angle, but read to the end all the same, so the entry goes on.
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<u16, A::Error> {
        while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
        Ok(NO_ANGLE)
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<u16, A::Error> {
        while map
            .next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?
            .is_some()
        {}
        Ok(NO_ANGLE)
    }
}

/// The TOML form of the pagelet's place.
#[derive(Serialize, Deserialize, Clone, Copy)]
struct StoredPagelet {
    x: f32,
    y: f32,
    width: f32,
    /// Absent when the pagelet was closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    page: Option<StoredPin>,
}

/// The TOML form of the document's own [`ViewState`]. A field that is absent,
/// or left out as it can't be read, is as in a new document.
#[derive(Serialize, Deserialize)]
struct StoredView {
    #[serde(default)]
    zoom: Zoom,
    #[serde(default = "full_size")]
    scale: f32,
    #[serde(default = "yes")]
    continuous: bool,
    #[serde(default)]
    dual: bool,
    // Absent from files written before the setting existed.
    #[serde(default = "yes")]
    odd_left: bool,
    #[serde(default)]
    gapless: bool,
    #[serde(default)]
    page: usize,
    #[serde(default)]
    x: f32,
    #[serde(default)]
    y: f32,
    // The view's anchor in text that reflows; absent on fixed pages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anchor_part: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anchor_char: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    layout: Option<String>,
}

fn yes() -> bool {
    true
}

fn first_tab() -> String {
    "thumbnails".to_owned()
}

fn full_size() -> f32 {
    1.0
}

fn default_sidebar_width() -> f32 {
    SIDEBAR_DEFAULT_WIDTH
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Zoom {
    #[default]
    FitWidth,
    FitPage,
    Custom,
}

impl StoredView {
    fn new(state: &ViewState, anchor: Option<&ViewAnchor>) -> Self {
        Self {
            zoom: match state.zoom {
                ZoomMode::FitWidth => Zoom::FitWidth,
                ZoomMode::FitPage => Zoom::FitPage,
                ZoomMode::Custom => Zoom::Custom,
            },
            scale: state.scale,
            continuous: state.continuous,
            dual: state.dual,
            odd_left: state.odd_left,
            gapless: state.gapless,
            page: state.centre.page,
            x: state.centre.x,
            y: state.centre.y,
            anchor_part: anchor.map(|a| a.at.part),
            anchor_char: anchor.map(|a| a.at.char),
            layout: anchor.and_then(|a| a.layout.clone()),
        }
    }

    fn anchor(&self) -> Option<ViewAnchor> {
        Some(ViewAnchor {
            at: Location {
                part: self.anchor_part?,
                char: self.anchor_char?,
            },
            layout: self.layout.clone(),
        })
    }

    fn state(&self) -> ViewState {
        ViewState {
            zoom: match self.zoom {
                Zoom::FitWidth => ZoomMode::FitWidth,
                Zoom::FitPage => ZoomMode::FitPage,
                Zoom::Custom => ZoomMode::Custom,
            },
            scale: self.scale,
            continuous: self.continuous,
            dual: self.dual,
            odd_left: self.odd_left,
            gapless: self.gapless,
            centre: DocPoint {
                page: self.page,
                x: self.x,
                y: self.y,
            },
        }
    }
}

/// The TOML form of a history entry: a point on a page, or a character in
/// text that reflows. Points first: an old entry with the view's fields
/// too still reads as one.
#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(untagged)]
enum StoredPlace {
    Point(Point),
    Text(StoredText),
}

impl StoredPlace {
    fn new(place: &Place) -> Self {
        match place {
            Place::Point(p) => Self::Point(Point::new(p)),
            Place::Text(at) => Self::Text(StoredText::new(at)),
        }
    }

    fn place(&self) -> Place {
        match self {
            Self::Point(p) => Place::Point(p.state()),
            Self::Text(t) => Place::Text(t.location()),
        }
    }
}

/// The TOML form of a pin or the pagelet's page: a page number, or a
/// character in text that reflows.
#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(untagged)]
enum StoredPin {
    Page(usize),
    Text(StoredText),
}

impl StoredPin {
    fn new(place: &Place) -> Self {
        match place {
            Place::Point(p) => Self::Page(p.page),
            Place::Text(at) => Self::Text(StoredText::new(at)),
        }
    }

    fn place(&self) -> Place {
        match self {
            Self::Page(page) => Place::Point(DocPoint {
                page: *page,
                x: 0.0,
                y: 0.0,
            }),
            Self::Text(t) => Place::Text(t.location()),
        }
    }
}

/// The TOML form of a character in text that reflows.
#[derive(Serialize, Deserialize, Clone, Copy)]
struct StoredText {
    part: usize,
    char: usize,
}

impl StoredText {
    fn new(at: &Location) -> Self {
        Self {
            part: at.part,
            char: at.char,
        }
    }

    fn location(&self) -> Location {
        Location {
            part: self.part,
            char: self.char,
        }
    }
}

/// The TOML form of a point on a page.
#[derive(Serialize, Deserialize, Clone, Copy)]
struct Point {
    page: usize,
    x: f32,
    y: f32,
}

impl Point {
    fn new(point: &DocPoint) -> Self {
        Self {
            page: point.page,
            x: point.x,
            y: point.y,
        }
    }

    fn state(&self) -> DocPoint {
        DocPoint {
            page: self.page,
            x: self.x,
            y: self.y,
        }
    }
}

impl Entry {
    fn new(path: &Path, doc: &DocState) -> Self {
        let places = |places: &[Place]| places.iter().map(StoredPlace::new).collect();
        Self {
            version: VERSION,
            path: path.to_string_lossy().into_owned(),
            saved: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            anchored_in: None,
            unread_pages: None,
            place: StoredView::new(&doc.view, doc.anchor.as_ref()),
            sidebar_open: doc.sidebar.open,
            sidebar_width: doc.sidebar.width,
            sidebar_tab: match doc.sidebar.last {
                SidebarTab::Outline => "outline",
                SidebarTab::Pins => "pins",
                _ => "thumbnails",
            }
            .to_owned(),
            scale_to_fit: doc.transforms.scale_to_fit(),
            preset: doc.preset.as_ref().map(|id| id.0.clone()),
            back: places(doc.history.back_entries()),
            forward: places(doc.history.forward_entries()),
            highlights: doc
                .annotations
                .iter()
                .filter(|a| a.is_highlight())
                .map(StoredHighlight::new)
                .collect(),
            notes: doc.annotations.iter().filter_map(StoredNote::new).collect(),
            pins: doc.pins.places().iter().map(StoredPin::new).collect(),
            pagelet: doc.pagelet.map(|pagelet| StoredPagelet {
                x: pagelet.x,
                y: pagelet.y,
                width: pagelet.width,
                page: pagelet.page.as_ref().map(StoredPin::new),
            }),
            frame: doc.frame,
            pages: doc
                .transforms
                .iter()
                // The scale is recomputed on load; only turned pages are kept.
                .filter(|(_, transform)| transform.rotation != Rotation::R0)
                .map(|(page, transform)| StoredPage {
                    page,
                    rotation: transform.rotation.degrees(),
                })
                .collect(),
            raw: None,
            dropped: false,
            unread: toml::Table::new(),
        }
    }

    /// The hash of the contents that its annotations' places are for, where
    /// it says.
    fn mark(&self) -> Option<&str> {
        self.anchored_in.as_ref()?.as_str()
    }

    /// The pages that a search missed; `None` when it says so and not which.
    fn unread_pages(&self) -> Option<Vec<usize>> {
        let Some(pages) = &self.unread_pages else {
            return Some(Vec::new());
        };
        pages.clone().try_into().ok()
    }

    /// Whether a highlight or note that this build reads has a place for
    /// other contents than `anchored_in`, the entry's: one that a noido
    /// didn't know wasn't looked for with the rest. One without a quote has
    /// nothing to be looked for by, wherever its place is from.
    fn has_row_for_other_than(&self, anchored_in: &str) -> bool {
        let quoted = |quote: &Option<String>| quote.is_some();
        let highlights = self
            .highlights
            .iter()
            .filter(|h| h.is_known() && quoted(&h.quote));
        let notes = self
            .notes
            .iter()
            .filter(|note| note.is_known() && quoted(&note.quote));
        highlights
            .map(|highlight| &highlight.anchored_in)
            .chain(notes.map(|note| &note.anchored_in))
            .filter_map(|mark| mark.as_ref()?.as_str())
            .any(|mark| mark != anchored_in)
    }

    /// Has the rows of `annotations`, which the entry was made of, say so
    /// where one without a quote has its place in other contents than the
    /// entry's mark tells: in those of the hash `contents`, or not in them.
    fn mark_places(&mut self, annotations: &[Annotation], contents: &str) {
        let anchored = self.mark() == Some(contents);
        let mark = |annotation: &Annotation| {
            let here = !annotation.old_place;
            (annotation.quote.is_none() && here != anchored)
                .then(|| if here { contents } else { NOWHERE }.into())
        };
        let (highlights, notes): (Vec<_>, Vec<_>) =
            annotations.iter().partition(|a| a.is_highlight());
        for (row, highlight) in self.highlights.iter_mut().zip(highlights) {
            row.anchored_in = mark(highlight);
        }
        for (row, note) in self.notes.iter_mut().zip(notes) {
            row.anchored_in = mark(note);
        }
    }

    /// Whether some of the entry's annotations are missing from its
    /// [`state`](Self::state). A note of a newer build's kind, or one or a
    /// highlight in its colour, isn't lost: the next save writes it back,
    /// unless there is no `raw` to take it from.
    fn loses_annotations(&self) -> bool {
        let highlights = self.highlights.iter().filter(|h| h.is_known()).count();
        let notes = self.notes.iter().filter(|note| note.is_known()).count();
        self.dropped || self.raw.is_none() || self.state().annotations.len() < highlights + notes
    }

    /// Whether the entry has highlights, notes or pins, those of a newer
    /// build's kinds and colours among them.
    fn has_annotations(&self) -> bool {
        !(self.highlights.is_empty() && self.notes.is_empty() && self.pins.is_empty())
    }

    /// Whether the entry has what `other` has in the view's fields that
    /// can't be read.
    fn has_unread_of(&self, other: &Self) -> bool {
        other
            .unread
            .iter()
            .all(|(field, value)| self.unread.get(field) == Some(value))
    }

    /// The view's values that can't be read, and what they were read as.
    fn unread(&self) -> Unread {
        if self.unread.is_empty() {
            return Unread::default();
        }
        toml::Table::try_from(self)
            .map(|read_as| Unread::new(self.unread.clone(), read_as))
            .unwrap_or_default()
    }

    /// What a newer noido wrote into the entry.
    fn unknown(&self) -> Unknown {
        self.raw
            .as_ref()
            .and_then(|raw| {
                let known = toml::Table::try_from(self).ok()?;
                Some(Unknown::between(raw, &known))
            })
            .unwrap_or_default()
    }

    /// What the entry says of the document, in the contents it is for.
    fn state(&self) -> DocState {
        self.state_in(|_| true)
    }

    /// [`state`](Self::state) in the contents at hand, `here` saying of the
    /// mark on a row whether its place is in those.
    fn state_in(&self, here: impl Fn(Option<&str>) -> bool) -> DocState {
        let here = |mark: &Option<toml::Value>| here(mark.as_ref().and_then(toml::Value::as_str));
        let states = |places: &[StoredPlace]| places.iter().map(StoredPlace::place).collect();
        let tab = match self.sidebar_tab.as_str() {
            "outline" => SidebarTab::Outline,
            "pins" => SidebarTab::Pins,
            _ => SidebarTab::Thumbnails,
        };
        DocState {
            view: self.place.state(),
            sidebar: SidebarState {
                open: self.sidebar_open,
                width: self.sidebar_width,
                tab,
                last: tab,
            },
            history: History::from_parts(states(&self.back), states(&self.forward)),
            // Loading through `Annotations` drops the rows whose end is not
            // after their start, which noido never writes.
            annotations: Annotations::from_items(
                self.highlights
                    .iter()
                    .filter_map(|row| row.highlight(here(&row.anchored_in)))
                    .chain(
                        self.notes
                            .iter()
                            .filter_map(|row| row.annotation(here(&row.anchored_in))),
                    )
                    .collect(),
            )
            .items()
            .to_vec(),
            pins: Pins::from_places(self.pins.iter().map(StoredPin::place)),
            pagelet: self.pagelet.map(|pagelet| Pagelet {
                x: pagelet.x,
                y: pagelet.y,
                width: pagelet.width,
                page: pagelet.page.as_ref().map(StoredPin::place),
            }),
            anchor: self.place.anchor(),
            // Angles other than a quarter turn are dropped.
            transforms: {
                let mut transforms =
                    PageTransforms::from_records(self.pages.iter().filter_map(|stored| {
                        let rotation = Rotation::from_degrees(stored.rotation)?;
                        Some((
                            stored.page,
                            PageTransform {
                                rotation,
                                ..PageTransform::default()
                            },
                        ))
                    }));
                transforms.set_scale_to_fit(self.scale_to_fit);
                transforms
            },
            frame: self.frame.filter(Frame::has_size),
            preset: self.preset.clone().map(PresetId),
        }
    }
}

/// The TOML form of a highlight.
#[derive(Serialize, Deserialize)]
struct StoredHighlight {
    // The aliases are the names before parts: read until TODO M5; the old
    // names went out with L2.
    #[serde(alias = "start_page")]
    start_part: usize,
    start_char: usize,
    #[serde(alias = "end_page")]
    end_part: usize,
    end_char: usize,
    colour: StoredColour,
    /// Which contents its place is for, where that isn't what the entry's
    /// own [`anchored_in`](Entry::anchored_in) says: on a row that the noido
    /// before didn't know, and so didn't look for, and on one without a
    /// quote, which can't be looked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anchored_in: Option<toml::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quote: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    suffix: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    orphaned: bool,
    #[serde(flatten)]
    note: StoredNoteText,
}

/// A note's text and card, as the fields of the row it is on; all absent
/// on a highlight without a note.
#[derive(Default, Serialize, Deserialize)]
struct StoredNoteText {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note_width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note_height: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note_dx: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note_dy: Option<f32>,
}

impl StoredNoteText {
    fn new(note: Option<&Note>) -> Self {
        let Some(note) = note else {
            return Self::default();
        };
        Self {
            note: Some(note.text.clone()),
            note_width: note.size.map(|s| s[0]),
            note_height: note.size.map(|s| s[1]),
            note_dx: note.offset.map(|o| o[0]),
            note_dy: note.offset.map(|o| o[1]),
        }
    }

    fn note(&self) -> Option<Note> {
        let pair = |a: Option<f32>, b: Option<f32>| Some([a?, b?]);
        Some(Note {
            text: self.note.clone()?,
            size: pair(self.note_width, self.note_height),
            offset: pair(self.note_dx, self.note_dy),
        })
    }
}

/// The TOML form of a note that isn't on a highlight. `kind` says what
/// it is on: "spot" for a gap in the text; a row of another kind (from a
/// newer build) is kept as it was, not read.
#[derive(Serialize, Deserialize)]
struct StoredNote {
    kind: String,
    #[serde(default)]
    part: usize,
    #[serde(default)]
    char: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    colour: Option<StoredColour>,
    /// As on a [`StoredHighlight`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anchored_in: Option<toml::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quote: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    suffix: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    orphaned: bool,
    #[serde(flatten)]
    note: StoredNoteText,
}

impl StoredNote {
    /// The row for `annotation`; `None` for a highlight, which is a
    /// highlights row.
    fn new(annotation: &Annotation) -> Option<Self> {
        let AnnotationTarget::Spot { at } = annotation.target else {
            return None;
        };
        let quote = annotation.quote.as_ref();
        Some(Self {
            kind: "spot".into(),
            part: at.part,
            char: at.char,
            colour: annotation.colour.as_ref().map(StoredColour::new),
            anchored_in: None,
            quote: quote.map(|q| q.exact.clone()),
            prefix: quote.map(|q| q.prefix.clone()).filter(|p| !p.is_empty()),
            suffix: quote.map(|q| q.suffix.clone()).filter(|p| !p.is_empty()),
            orphaned: annotation.orphaned,
            note: StoredNoteText::new(annotation.note.as_ref()),
        })
    }

    /// Whether the row is one this build reads: of a kind and in a colour
    /// that it knows.
    fn is_known(&self) -> bool {
        self.kind == "spot" && !matches!(self.colour, Some(StoredColour::Unknown(_)))
    }

    /// The note this row holds; `None` for a kind or a colour this build
    /// doesn't know, or a row without its text. `here` is whether its place
    /// is in the contents at hand.
    fn annotation(&self, here: bool) -> Option<Annotation> {
        if !self.is_known() {
            return None;
        }
        let at = Location {
            part: self.part,
            char: self.char,
        };
        Some(Annotation {
            colour: self.colour.as_ref().and_then(StoredColour::colour),
            quote: self.quote.as_ref().map(|exact| Quote {
                exact: exact.clone(),
                prefix: self.prefix.clone().unwrap_or_default(),
                suffix: self.suffix.clone().unwrap_or_default(),
            }),
            orphaned: self.orphaned,
            old_place: self.quote.is_none() && !here,
            ..Annotation::spot(at, self.note.note()?)
        })
    }
}

impl StoredHighlight {
    fn new(highlight: &Annotation) -> Self {
        let quote = highlight.quote.as_ref();
        let (start, end) = highlight.span();
        Self {
            start_part: start.part,
            start_char: start.char,
            end_part: end.part,
            end_char: end.char,
            colour: StoredColour::new(&highlight.colour.unwrap_or(HighlightColour::Yellow)),
            anchored_in: None,
            quote: quote.map(|q| q.exact.clone()),
            prefix: quote.map(|q| q.prefix.clone()).filter(|p| !p.is_empty()),
            suffix: quote.map(|q| q.suffix.clone()).filter(|p| !p.is_empty()),
            orphaned: highlight.orphaned,
            note: StoredNoteText::new(highlight.note.as_ref()),
        }
    }

    /// Whether the row is in a colour that this build knows.
    fn is_known(&self) -> bool {
        self.colour.colour().is_some()
    }

    /// The highlight this row holds; `None` for one in a colour that this
    /// build doesn't know. `here` is whether its place is in the contents at
    /// hand.
    fn highlight(&self, here: bool) -> Option<Annotation> {
        Some(Annotation {
            target: AnnotationTarget::Range {
                start: Location {
                    part: self.start_part,
                    char: self.start_char,
                },
                end: Location {
                    part: self.end_part,
                    char: self.end_char,
                },
            },
            colour: Some(self.colour.colour()?),
            note: self.note.note(),
            // A quote loads only with its exact text; a missing prefix
            // or suffix is empty.
            quote: self.quote.as_ref().map(|exact| Quote {
                exact: exact.clone(),
                prefix: self.prefix.clone().unwrap_or_default(),
                suffix: self.suffix.clone().unwrap_or_default(),
            }),
            orphaned: self.orphaned,
            old_place: self.quote.is_none() && !here,
        })
    }
}

/// A [`HighlightColour`] as TOML writes it, or the name of one that only a
/// newer noido has: a row in such a colour is kept as it was, not shown.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum StoredColour {
    Yellow,
    Green,
    Blue,
    Pink,
    Purple,
    #[serde(untagged)]
    Unknown(String),
}

impl StoredColour {
    fn new(colour: &HighlightColour) -> Self {
        match colour {
            HighlightColour::Yellow => Self::Yellow,
            HighlightColour::Green => Self::Green,
            HighlightColour::Blue => Self::Blue,
            HighlightColour::Pink => Self::Pink,
            HighlightColour::Purple => Self::Purple,
        }
    }

    /// The colour; `None` for one that this build doesn't know.
    fn colour(&self) -> Option<HighlightColour> {
        Some(match self {
            Self::Yellow => HighlightColour::Yellow,
            Self::Green => HighlightColour::Green,
            Self::Blue => HighlightColour::Blue,
            Self::Pink => HighlightColour::Pink,
            Self::Purple => HighlightColour::Purple,
            Self::Unknown(_) => return None,
        })
    }

    /// Whether `value`, a row's colour, is a name this build doesn't know.
    fn is_unknown(value: &toml::Value) -> bool {
        matches!(value.clone().try_into(), Ok(Self::Unknown(_)))
    }
}

#[cfg(test)]
mod writer_tests {
    use std::cell::{Cell, RefCell};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use noido_core::{DocPoint, History, PageTransforms, Pins, SidebarState, ViewState, ZoomMode};
    use tempfile::TempDir;

    use super::writer::tests::AT_ONCE;
    use super::{DocKey, DocState, Entry, Frame, Slot, Store, at_risk};

    thread_local! {
        /// What the next load on this thread is to do between reading its
        /// entry and owning the file: what another thread may do then.
        static AFTER_READ: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    }

    thread_local! {
        /// The state files that loads on this thread have asked for.
        static READS: Cell<usize> = const { Cell::new(0) };
        /// What the next load on this thread is to do between finding a file
        /// and reading it: what another process may do then.
        static BEFORE_READ: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    }

    pub(super) fn before_read() {
        READS.set(READS.get() + 1);
        if let Some(run) = BEFORE_READ.take() {
            run();
        }
    }

    /// Another process gives the file another name when this one has found
    /// it. It has the entry of a renamed document, so nothing but the hash
    /// leads to it.
    #[test]
    fn a_file_renamed_before_it_is_read_is_found_again() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let named = |name: &str| DocKey::new(b"a", &Path::new("/papers").join(name));
        let (slot, _) = store.load(named("draft.pdf"));
        store.save(&slot, &state(3)).unwrap();
        store.flush();
        let docs = dir.path().join("docs");
        BEFORE_READ.set(Some(Box::new(move || {
            let [from, to] = ["draft.pdf", "final.pdf"].map(|name| named(name).file_name());
            fs::rename(docs.join(from), docs.join(to)).unwrap();
        })));
        let (slot, found) = store.load(named("final.pdf"));
        assert_eq!(found, Some(state(3)));
        assert!(!slot.edited());
    }

    /// Looking for an entry by its path reads them all, and is for a
    /// document that changed.
    #[test]
    fn an_unchanged_document_reads_one_state_file() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let key = |contents: &str, name: &str| {
            DocKey::new(contents.as_bytes(), &Path::new("/papers").join(name))
        };
        for name in ["a", "b", "c", "d"] {
            store
                .save(&store.load(key(name, name)).0, &state(1))
                .unwrap();
        }
        READS.set(0);
        assert!(!store.load(key("a", "a")).0.edited());
        assert_eq!(READS.get(), 1);
        assert!(store.load(key("a, edited", "a")).0.edited());
        // Those there are: there is none for the new contents.
        assert_eq!(READS.get(), 1 + 4);
    }

    pub(super) fn after_read() {
        if let Some(run) = AFTER_READ.take() {
            run();
        }
    }

    fn state(page: usize) -> DocState {
        DocState {
            preset: None,
            view: ViewState {
                zoom: ZoomMode::Custom,
                scale: 1.5,
                continuous: false,
                dual: true,
                odd_left: true,
                gapless: false,
                centre: DocPoint {
                    page,
                    x: 10.0,
                    y: 20.5,
                },
            },
            sidebar: SidebarState::default(),
            history: History::default(),
            annotations: Vec::new(),
            pins: Pins::default(),
            pagelet: None,
            anchor: None,
            transforms: PageTransforms::default(),
            frame: None,
        }
    }

    fn key(name: &str) -> DocKey {
        DocKey::new(name.as_bytes(), Path::new("/papers/a.pdf"))
    }

    #[test]
    fn a_save_returns_before_its_write_lands() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (slot, _) = store.load(key("a"));
        store.hold();
        store.save(&slot, &state(3)).unwrap();
        assert_eq!(store.finished(), 0);
        assert!(
            !store.state_path(&slot).exists(),
            "written on the caller's thread"
        );
        store.release();
        store.flush();
        assert_eq!(store.finished(), 1);
        assert_eq!(store.load(key("a")).1, Some(state(3)));
    }

    /// The window that opens is waiting for it: a disk that doesn't answer
    /// must not hold it up.
    #[test]
    fn a_frame_is_given_without_waiting_for_the_writes() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let at = |name: &str| PathBuf::from(format!("/papers/{name}.pdf"));
        let save = |name: &str, width: f32| {
            let (slot, _) = store.load(DocKey::new(name.as_bytes(), &at(name)));
            let framed = DocState {
                frame: Some(Frame::sized(width, 800.0)),
                ..state(1)
            };
            (slot, framed)
        };
        let (a, old) = save("a", 500.0);
        let (_, new) = save("a", 600.0);
        let (b, other) = save("b", 700.0);
        store.save(&a, &old).unwrap();
        store.flush();
        store.hold();
        store.save(&a, &new).unwrap();
        store.save(&b, &other).unwrap();
        let (told, frames) = std::sync::mpsc::channel();
        let asked = store.clone();
        let asks = std::thread::spawn(move || {
            let frames = ["a", "b", "unknown"].map(|name| asked.frame_for(&at(name)));
            told.send(frames).unwrap();
        });
        let frames = frames.recv_timeout(Duration::from_secs(30));
        assert_eq!(store.finished(), 1, "written meanwhile");
        store.release();
        asks.join().unwrap();
        let sized = |width| Some(Frame::sized(width, 800.0));
        assert_eq!(
            frames.expect("waits for the writes"),
            [sized(600.0), sized(700.0), sized(700.0)]
        );
        store.flush();
        assert_eq!(store.frame_for(Path::new("/papers/a.pdf")), sized(600.0));
    }

    /// `state(1)` in a window as wide as `width`.
    fn in_window(width: f32) -> DocState {
        DocState {
            frame: Some(Frame::sized(width, 800.0)),
            ..state(1)
        }
    }

    /// The file is another document's once the write lands: one of the same
    /// contents, say a copy, whose window it then tells of.
    #[test]
    fn a_frame_that_a_queued_write_replaces_is_not_given() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let open = |path: &str| store.load(DocKey::new(b"a", Path::new(path))).0;
        store
            .save(&open("/papers/a.pdf"), &in_window(500.0))
            .unwrap();
        let copy = open("/papers/copy.pdf");
        store.hold();
        store.save(&copy, &in_window(600.0)).unwrap();
        // Only the last window's size, for want of a frame of its own.
        let frame = store.frame_for(Path::new("/papers/a.pdf"));
        assert_eq!(frame, Some(Frame::sized(600.0, 800.0)));
    }

    #[test]
    fn a_size_that_a_queued_write_takes_away_is_not_given() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (slot, _) = store.load(key("a"));
        store.save(&slot, &in_window(500.0)).unwrap();
        store.flush();
        assert!(store.last_frame().is_some());
        store.hold();
        store.save(&slot, &state(1)).unwrap();
        assert_eq!(store.last_frame(), None);
    }

    #[test]
    fn writes_and_renames_land_in_the_order_they_were_made() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (first, _) = store.load(key("a"));
        let mut moved = first.clone();
        let (again, _) = store.load(key("a"));
        store.hold();
        store.save(&first, &state(1)).unwrap();
        store.rekey(&mut moved, key("b"));
        store.save(&again, &state(2)).unwrap();
        store.save(&again, &state(3)).unwrap();
        store.release();
        assert_eq!(store.load(key("b")).1, Some(state(1)));
        assert_eq!(store.load(key("a")).1, Some(state(3)));
    }

    #[test]
    fn a_queued_write_of_another_document_is_not_replaced() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let pinned = |pin| DocState {
            pins: Pins::from_sorted([pin]),
            ..state(1)
        };
        let slots = [store.load(key("a")).0, store.load(key("a")).0];
        store.hold();
        for (slot, pin) in slots.iter().zip([4, 6]) {
            store.save(slot, &pinned(pin)).unwrap();
        }
        store.release();
        assert_eq!(store.load(key("a")).1, Some(pinned(6)));
        let copy = format!("{}.damaged", store.state_path(&slots[0]).display());
        let kept = fs::read_to_string(copy).unwrap();
        assert!(kept.contains("pins = [4]"), "{kept}");
    }

    /// While the disk is slow, a reader who goes on writing leaves one
    /// write to do, not one for each pause, and it has the newest work.
    #[test]
    fn a_queued_write_is_replaced_by_the_documents_next_one() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (slot, _) = store.load(key("a"));
        let noted = |text| changed(|s| s.annotations = vec![a_note(text)]);
        store.hold();
        store.save(&slot, &noted("one")).unwrap();
        store.save(&slot, &noted("two")).unwrap();
        store.release();
        store.flush();
        assert_eq!(store.finished(), 1);
        assert!(!store.loses_work(&slot, &noted("two")), "the older work");
        assert_eq!(store.load(key("a")).1, Some(noted("two")));
    }

    /// Another document's save lands as this one opens, by hash or by path
    /// after an edit: the entry it was given is no longer the one there.
    #[test]
    fn a_save_that_lands_while_a_document_is_read_is_not_lost() {
        let pinned = |pins: &[usize], page| DocState {
            pins: Pins::from_sorted(pins.iter().copied()),
            ..state(page)
        };
        for opened in ["a", "b"] {
            let dir = TempDir::new().unwrap();
            let store = Store::at(dir.path());
            let (first, _) = store.load(key("a"));
            store.save(&first, &pinned(&[4], 1)).unwrap();
            store.flush();
            let (other, file) = (store.clone(), store.state_path(&first));
            AFTER_READ.set(Some(Box::new(move || {
                other.save(&first, &pinned(&[4, 6], 1)).unwrap();
                other.flush();
            })));
            let (second, given) = store.load(key(opened));
            assert_eq!(given, Some(pinned(&[4], 1)), "{opened}");
            store.save(&second, &pinned(&[4], 2)).unwrap();
            store.flush();
            // Kept in a copy, or where the first document finds it.
            let kept = if opened == "a" {
                file.with_extension("toml.damaged")
            } else {
                file
            };
            let kept = fs::read_to_string(kept).unwrap_or_default();
            assert!(kept.contains("pins = [4, 6]"), "{opened}: {kept}");
            assert_eq!(store.load(key(opened)).1, Some(pinned(&[4], 2)));
        }
    }

    /// The move of an entry that was found by its path can be done, and
    /// have failed, before the load that asked for it goes on.
    #[test]
    fn work_whose_file_did_not_move_is_not_on_disk_however_soon_that_is_known() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let noted = changed(|s| s.annotations = vec![a_note("one")]);
        let (first, _) = store.load(key("a"));
        store.save(&first, &noted).unwrap();
        // Saved to while the other opens: no longer what that was given.
        let writing = store.clone();
        AFTER_READ.set(Some(Box::new(move || {
            writing.save(&first, &state(2)).unwrap();
            writing.flush();
        })));
        AT_ONCE.set(true);
        let (second, given) = store.load(key("a, rebuilt"));
        AT_ONCE.set(false);
        let given = given.unwrap();
        assert_eq!(given.annotations.len(), 1);
        assert!(store.take_failure(&second));
        assert!(store.loses_work(&second, &given), "taken for saved");
    }

    /// A load can be slow enough for a save by the document that is open to
    /// land between its read and its word on what it read.
    #[test]
    fn a_load_that_ends_late_costs_no_copy() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let noted = changed(|s| s.annotations = vec![a_note("one")]);
        let (first, _) = store.load(key("a"));
        store.save(&first, &noted).unwrap();
        let (writing, open) = (store.clone(), first.clone());
        let more = changed(|s| s.annotations = vec![a_note("one"), a_note("two")]);
        AFTER_READ.set(Some(Box::new(move || {
            writing.save(&open, &more).unwrap();
            writing.flush();
        })));
        drop(store.load(key("a")));
        store.save(&first, &noted).unwrap();
        store.flush();
        let copy = format!("{}.damaged", store.state_path(&first).display());
        assert!(!Path::new(&copy).exists(), "copied for nothing");
    }

    /// The line on stderr is all there is to say why a healthy file was
    /// copied, whoever wrote it.
    #[test]
    fn the_reason_for_a_copy_fits_a_file_that_was_read() {
        let entry = |pin| {
            let state = DocState {
                pins: Pins::from_sorted([pin]),
                ..state(1)
            };
            toml::to_string(&Entry::new(Path::new("/papers/a.pdf"), &state)).unwrap()
        };
        let why = |own| at_risk(entry(4).as_bytes(), own, entry(6).as_bytes());
        assert_eq!(why(true), None);
        assert_eq!(
            why(false),
            Some("holds annotations that the new entry lacks")
        );
    }

    #[test]
    fn the_recent_list_reads_a_write_still_queued() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (a, b) = (dir.path().join("a.pdf"), dir.path().join("b.pdf"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        store.hold();
        store.note_recent(&a).unwrap();
        store.note_recent(&b).unwrap();
        assert_eq!(store.finished(), 0);
        let recent = store.load_recent();
        store.release();
        assert_eq!(recent, vec![b, a]);
    }

    #[test]
    fn a_moved_damaged_file_is_copied_once_as_it_was() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (mut slot, _) = store.load(key("a"));
        let damaged = "not toml {{";
        fs::create_dir_all(dir.path().join("docs")).unwrap();
        fs::write(store.state_path(&slot), damaged).unwrap();
        store.hold();
        store.rekey(&mut slot, key("b"));
        store.save(&slot, &state(1)).unwrap();
        store.rekey(&mut slot, key("c"));
        store.save(&slot, &state(2)).unwrap();
        store.release();
        store.flush();
        let mut names: Vec<_> = fs::read_dir(dir.path().join("docs"))
            .unwrap()
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        let copy = format!("{}.damaged", key("b").file_name());
        let mut expected = vec![copy.clone(), key("c").file_name()];
        expected.sort();
        assert_eq!(names, expected);
        assert_eq!(
            fs::read_to_string(dir.path().join("docs").join(copy)).unwrap(),
            damaged
        );
        assert_eq!(store.load(key("c")).1, Some(state(2)));
    }

    /// The entry the load finds by path is on its way over the file when
    /// that can be read again.
    #[cfg(unix)]
    #[test]
    fn a_file_that_could_not_be_read_is_copied_before_the_load_moves_onto_it() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new().unwrap();
        let elsewhere = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let pinned = DocState {
            pins: Pins::from_sorted([4]),
            ..state(1)
        };
        for (at, name, state) in [
            (elsewhere.path(), "b", &pinned),
            (dir.path(), "a", &state(2)),
        ] {
            let store = Store::at(at);
            let (slot, _) = store.load(key(name));
            store.save(&slot, state).unwrap();
        }
        let in_docs = |dir: &TempDir| dir.path().join("docs").join(key("b").file_name());
        let file = in_docs(&dir);
        fs::copy(in_docs(&elsewhere), &file).unwrap();
        let original = fs::read(&file).unwrap();
        let allow = |mode| fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
        allow(0o000);
        if fs::read(&file).is_ok() {
            return; // Run as root, which reads anything.
        }
        store.hold();
        assert_eq!(store.load(key("b")).1, Some(state(2)));
        allow(0o600);
        store.release();
        store.flush();
        let copy = format!("{}.damaged", file.display());
        assert_eq!(fs::read(copy).unwrap(), original);
    }

    /// What a closed document knew of its file no longer counts once a load
    /// couldn't read it: the next document takes the file along when its
    /// contents change, and has it copied before replacing it.
    #[cfg(unix)]
    #[test]
    fn a_closed_documents_file_that_could_not_be_read_is_moved_and_copied() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (first, _) = store.load(key("a"));
        let noted = changed(|s| s.annotations = vec![a_note("one")]);
        store.save(&first, &noted).unwrap();
        store.flush();
        let file = store.state_path(&first);
        drop(first);
        let original = fs::read(&file).unwrap();
        let allow = |mode| fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
        allow(0o000);
        if fs::read(&file).is_ok() {
            return; // Run as root, which reads anything.
        }
        let (mut second, given) = store.load(key("a"));
        allow(0o600);
        assert_eq!(given, None);
        store.rekey(&mut second, key("b"));
        store.flush();
        assert!(!store.take_failure(&second), "the file was not moved");
        assert!(!file.exists());
        store.save(&second, &state(2)).unwrap();
        store.flush();
        let copy = format!("{}.damaged", store.state_path(&second).display());
        assert_eq!(fs::read(copy).unwrap(), original);
    }

    /// A sync may take the file away and put it back. It is still the closed
    /// document's then: the one that didn't find it leaves it where it is.
    #[test]
    fn a_file_that_was_gone_for_a_moment_stays_the_closed_documents() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (first, _) = store.load(key("a"));
        let noted = changed(|s| s.annotations = vec![a_note("one")]);
        store.save(&first, &noted).unwrap();
        store.flush();
        let file = store.state_path(&first);
        drop(first);
        let original = fs::read(&file).unwrap();
        let taken = file.clone();
        BEFORE_READ.set(Some(Box::new(move || fs::remove_file(taken).unwrap())));
        let (mut second, given) = store.load(key("a"));
        assert_eq!(given, None);
        fs::write(&file, &original).unwrap();
        store.rekey(&mut second, key("b"));
        store.flush();
        assert!(store.take_failure(&second), "moved");
        assert_eq!(fs::read(&file).unwrap(), original);
    }

    #[test]
    fn dropping_the_store_writes_what_was_queued() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (slot, _) = store.load(key("a"));
        let file = store.state_path(&slot);
        store.hold();
        store.save(&slot, &state(4)).unwrap();
        store.save_open(&[dir.path().join("a.pdf")]).unwrap();
        drop(store);
        assert!(file.exists(), "the entry was lost");
        assert_eq!(
            Store::at(dir.path()).load_open(),
            vec![dir.path().join("a.pdf")]
        );
    }

    #[test]
    fn a_failed_write_is_told_to_its_document_once() {
        let dir = TempDir::new().unwrap();
        // A file where the `docs` directory belongs.
        fs::write(dir.path().join("docs"), "not a directory").unwrap();
        let store = Store::at(dir.path());
        let (slot, _) = store.load(key("a"));
        let _ = store.save(&slot, &state(1));
        store.flush();
        assert!(store.take_failure(&slot));
        assert!(!store.take_failure(&slot));
    }

    /// A document whose failed saves count up, and the count.
    fn counting(store: &Store, name: &str) -> (Slot, Arc<AtomicUsize>) {
        let (mut slot, _) = store.load(key(name));
        let woken: Arc<AtomicUsize> = Arc::default();
        let count = woken.clone();
        store.wake_on_failure(
            &mut slot,
            Arc::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
            }),
        );
        (slot, woken)
    }

    #[test]
    fn why_a_save_failed_is_known_until_one_lands() {
        let dir = TempDir::new().unwrap();
        let docs = dir.path().join("docs");
        fs::write(&docs, "not a directory").unwrap();
        let store = Store::at(dir.path());
        let [(slot, _), (other, _)] = [store.load(key("a")), store.load(key("b"))];
        assert_eq!(store.save_error(&slot), None);
        store.save(&slot, &state(1)).unwrap();
        store.flush();
        let error = store.save_error(&slot).expect("no error");
        assert!(!error.is_empty());
        // Not used up by the failure being taken, nor by being read.
        assert!(store.take_failure(&slot));
        assert_eq!(store.save_error(&slot), Some(error));
        assert_eq!(store.save_error(&other), None);
        fs::remove_file(&docs).unwrap();
        store.save(&slot, &state(1)).unwrap();
        store.flush();
        assert_eq!(store.save_error(&slot), None);
    }

    /// `state(1)` with `change` made to it.
    fn changed(change: impl FnOnce(&mut DocState)) -> DocState {
        let mut state = state(1);
        change(&mut state);
        state
    }

    fn a_note(text: &str) -> noido_core::Annotation {
        let at = noido_core::Location { part: 0, char: 3 };
        noido_core::Annotation {
            target: noido_core::AnnotationTarget::Spot { at },
            colour: None,
            note: Some(noido_core::Note::new(text)),
            quote: None,
            orphaned: false,
            old_place: false,
        }
    }

    #[test]
    fn only_what_the_reader_put_on_the_document_counts_as_work() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (slot, _) = store.load(key("a"));
        let turned = noido_core::PageTransform {
            rotation: noido_core::Rotation::R90,
            scale: 0.5,
        };
        let turn = |state: &mut DocState| state.transforms.set(2, turned);
        let sized = |state: &mut DocState| {
            let mut note = a_note("n");
            note.note.as_mut().unwrap().size = Some([200.0, 90.0]);
            state.annotations = vec![note];
        };
        // Never saved: all there is would be lost.
        for (what, state, lost) in [
            ("a place", changed(|_| {}), false),
            (
                "scale to fit",
                changed(|s| s.transforms.set_scale_to_fit(true)),
                false,
            ),
            (
                "a scaled page",
                changed(|s| {
                    let scale = 0.5;
                    let transform = noido_core::PageTransform {
                        scale,
                        ..Default::default()
                    };
                    s.transforms.set(2, transform);
                }),
                false,
            ),
            ("a turn", changed(turn), true),
            ("a pin", changed(|s| s.pins = Pins::from_sorted([4])), true),
            (
                "a note",
                changed(|s| s.annotations = vec![a_note("n")]),
                true,
            ),
        ] {
            assert_eq!(store.loses_work(&slot, &state), lost, "{what}");
        }
        // Saved with a note: the note's size counts, the place doesn't.
        store
            .save(&slot, &changed(|s| s.annotations = vec![a_note("n")]))
            .unwrap();
        store.flush();
        let elsewhere = DocState {
            annotations: vec![a_note("n")],
            ..state(7)
        };
        assert!(!store.loses_work(&slot, &elsewhere));
        assert!(store.loses_work(&slot, &changed(sized)));
        // A note taken away is a change too.
        assert!(store.loses_work(&slot, &state(1)));
    }

    /// The store outlives the windows on macOS, and each opening is a
    /// document of its own: what is known of one goes with it.
    #[test]
    fn a_closed_documents_work_is_not_kept_in_memory() {
        let dir = TempDir::new().unwrap();
        let docs = dir.path().join("docs");
        let store = Store::at(dir.path());
        let noted = changed(|s| s.annotations = vec![a_note("n")]);
        let (slot, _) = store.load(key("a"));
        store.save(&slot, &noted).unwrap();
        store.flush();
        for _ in 0..3 {
            let (again, _) = store.load(key("a"));
            assert!(!store.loses_work(&again, &noted));
            // Its file's name is looked at after the load: what is known of
            // a closed document goes with the last job, too.
            store.flush();
        }
        // The one still open, and the last to close.
        assert_eq!(store.remembered(), 2);
        assert!(!store.loses_work(&slot, &noted), "forgotten while open");
        // Closed with a save to go: forgotten once that is done, whether it
        // lands or not. A window on its way out still hears why.
        let more = changed(|s| s.annotations = vec![a_note("m")]);
        let (closing, _) = store.load(key("b"));
        store.flush();
        fs::remove_dir_all(&docs).unwrap();
        fs::write(&docs, "not a directory").unwrap();
        store.hold();
        store.save(&slot, &noted).unwrap();
        store.save(&closing, &more).unwrap();
        drop(slot);
        store.release();
        store.flush();
        assert!(store.save_error(&closing).is_some());
        assert!(store.loses_work(&closing, &more));
        assert_eq!(store.remembered(), 1);
        store.hold();
        store.save(&closing, &more).unwrap();
        drop(closing);
        store.release();
        store.flush();
        assert_eq!(store.remembered(), 0);
    }

    /// What counts is what is on disk, not what was handed over for it.
    #[test]
    fn a_save_that_failed_or_waits_has_kept_no_work() {
        let dir = TempDir::new().unwrap();
        let docs = dir.path().join("docs");
        fs::write(&docs, "not a directory").unwrap();
        let store = Store::at(dir.path());
        let (slot, _) = store.load(key("a"));
        let noted = changed(|s| s.annotations = vec![a_note("n")]);
        store.save(&slot, &noted).unwrap();
        store.flush();
        assert!(store.loses_work(&slot, &noted), "the write failed");
        // Undone, there is nothing to lose.
        assert!(!store.loses_work(&slot, &state(1)));
        fs::remove_file(&docs).unwrap();
        store.hold();
        store.save(&slot, &noted).unwrap();
        assert!(store.loses_work(&slot, &noted), "not written yet");
        store.release();
        store.flush();
        assert!(!store.loses_work(&slot, &noted));
        // One that fails later leaves what landed before it.
        fs::remove_dir_all(&docs).unwrap();
        fs::write(&docs, "not a directory").unwrap();
        let more = changed(|s| s.annotations = vec![a_note("n"), a_note("m")]);
        store.save(&slot, &more).unwrap();
        store.flush();
        assert!(store.loses_work(&slot, &more));
        assert!(!store.loses_work(&slot, &noted));
    }

    /// noido fills the quote in when the document opens; the reader did
    /// nothing.
    #[test]
    fn a_quote_filled_in_is_no_work() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (slot, _) = store.load(key("a"));
        let quote = |exact: &str| {
            Some(noido_core::Quote {
                exact: exact.into(),
                prefix: String::new(),
                suffix: String::new(),
            })
        };
        let highlight = |end, quote| noido_core::Annotation {
            target: noido_core::AnnotationTarget::Range {
                start: noido_core::Location { part: 0, char: 3 },
                end: noido_core::Location { part: 0, char: end },
            },
            colour: Some(noido_core::HighlightColour::Yellow),
            note: None,
            quote,
            orphaned: false,
            old_place: false,
        };
        let having = |annotations| changed(|s| s.annotations = annotations);
        let old = highlight(6, None);
        let other = highlight(9, quote("other"));
        store
            .save(&slot, &having(vec![old.clone(), other.clone()]))
            .unwrap();
        store.flush();
        let lost = |annotations| store.loses_work(&slot, &having(annotations));
        let filled = highlight(6, quote("cat"));
        assert!(!lost(vec![filled.clone(), other.clone()]));
        assert!(!lost(vec![other.clone(), filled]), "in another order");
        // What the reader does counts, a quote with it or not.
        assert!(lost(vec![highlight(7, quote("cats")), other.clone()]));
        let noted = noido_core::Annotation {
            note: Some(noido_core::Note::new("n")),
            ..highlight(6, quote("cat"))
        };
        assert!(lost(vec![noted, other.clone()]));
        assert!(lost(vec![other.clone()]));
        assert!(lost(vec![old, highlight(9, quote("moved"))]));
    }

    #[test]
    fn work_read_from_disk_is_on_disk() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let noted = changed(|s| s.annotations = vec![a_note("n"), a_note("m")]);
        let (slot, _) = store.load(key("a"));
        store.save(&slot, &noted).unwrap();
        let (mut slot, read) = store.load(key("a"));
        let mut read = read.unwrap();
        assert!(!store.loses_work(&slot, &read));
        // In whatever order.
        read.annotations.reverse();
        assert!(!store.loses_work(&slot, &read));
        read.annotations.pop();
        assert!(store.loses_work(&slot, &read));
        // It goes along when the file moves. With no file to move, there is
        // nothing under the new name.
        store.rekey(&mut slot, key("b"));
        store.flush();
        assert!(!store.loses_work(&slot, &noted));
        fs::remove_file(store.state_path(&slot)).unwrap();
        store.rekey(&mut slot, key("c"));
        store.flush();
        assert!(store.loses_work(&slot, &noted));
    }

    #[test]
    fn a_wait_for_the_writes_can_have_an_end() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (slot, _) = store.load(key("a"));
        assert!(store.flush_within(Duration::ZERO), "nothing to wait for");
        store.hold();
        store.save(&slot, &state(1)).unwrap();
        assert!(!store.flush_within(Duration::ZERO), "landed while held");
        assert!(!store.flush_within(Duration::from_millis(1)));
        store.release();
        // Only a guard against a hang.
        assert!(store.flush_within(Duration::from_secs(30)));
        assert!(store.state_path(&slot).exists());
    }

    /// Lets go of whoever reads the pipe at `path`, or is about to, and takes
    /// it away: they find a file with nothing in it, gone when they look again.
    ///
    /// The text is more than a pipe holds, so a part of it has been read before
    /// this end closes. On macOS a reader whose `open` still waits doesn't
    /// notice an end that opened and closed again, and waits on.
    #[cfg(unix)]
    fn let_go(path: &Path) {
        use std::io::Write;

        let end = fs::OpenOptions::new().write(true).open(path);
        fs::remove_file(path).unwrap();
        end.unwrap().write_all(&[b'\n'; 1 << 20]).unwrap();
    }

    /// Puts a pipe where the file of `slot` belongs: a write waits for
    /// somebody at its other end, until [`let_go`].
    #[cfg(unix)]
    fn put_pipe(store: &Store, slot: &Slot) -> PathBuf {
        let pipe = store.state_path(slot);
        fs::create_dir_all(pipe.parent().unwrap()).unwrap();
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        pipe
    }

    /// The write that hangs is no longer in the queue.
    #[cfg(unix)]
    #[test]
    fn a_frame_is_given_while_its_write_is_under_way() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (slot, _) = store.load(key("a"));
        let pipe = put_pipe(&store, &slot);
        store.save(&slot, &in_window(600.0)).unwrap();
        let start = std::time::Instant::now();
        while !store.writer.is_under_way() {
            assert!(start.elapsed() < Duration::from_secs(30), "never taken");
            std::thread::yield_now();
        }
        let (told, frames) = std::sync::mpsc::channel();
        let asked = store.clone();
        let asks = std::thread::spawn(move || {
            let frames = ["a", "unknown"]
                .map(|name| asked.frame_for(&Path::new("/papers").join(format!("{name}.pdf"))));
            told.send(frames).unwrap();
        });
        let frames = frames.recv_timeout(Duration::from_secs(30));
        let under_way = store.writer.is_under_way();
        let_go(&pipe);
        assert!(under_way, "written meanwhile");
        // Before the join: one that waits at the pipe may do so for good.
        let frames = frames.expect("waits for the write");
        asks.join().unwrap();
        assert_eq!(frames, [Some(Frame::sized(600.0, 800.0)); 2]);
    }

    /// noido must be able to end while a write waits.
    #[cfg(unix)]
    #[test]
    fn a_write_that_never_ends_can_be_given_up() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (slot, _) = store.load(key("a"));
        let pipe = put_pipe(&store, &slot);
        store.save(&slot, &state(1)).unwrap();
        assert!(!store.flush_within(Duration::ZERO));
        store.give_up();
        let (done, gone) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            store.flush();
            // The last store: the writer goes with it.
            drop(store);
            done.send(()).unwrap();
        });
        let gone = gone.recv_timeout(Duration::from_secs(30));
        let_go(&pipe);
        assert!(gone.is_ok(), "waits for the write");
    }

    #[test]
    fn a_failed_write_wakes_its_document_and_no_other() {
        let dir = TempDir::new().unwrap();
        // A file where the `docs` directory belongs.
        let docs = dir.path().join("docs");
        fs::write(&docs, "not a directory").unwrap();
        let store = Store::at(dir.path());
        let (slot, woken) = counting(&store, "a");
        let (_other, other_woken) = counting(&store, "b");
        store.save(&slot, &state(1)).unwrap();
        store.flush();
        assert_eq!(woken.load(Ordering::SeqCst), 1);
        assert_eq!(other_woken.load(Ordering::SeqCst), 0);
        assert!(store.take_failure(&slot), "woken before it could be told");
        // One that lands leaves it asleep.
        fs::remove_file(&docs).unwrap();
        store.save(&slot, &state(1)).unwrap();
        store.flush();
        assert_eq!(woken.load(Ordering::SeqCst), 1);
    }

    /// It is to be saved again then, too.
    #[test]
    fn a_move_that_finds_no_file_wakes_its_document() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (mut slot, woken) = counting(&store, "a");
        store.rekey(&mut slot, key("b"));
        store.flush();
        assert_eq!(woken.load(Ordering::SeqCst), 1);
    }

    /// Two files with the same contents, both open on the one entry.
    #[test]
    fn a_failed_write_is_told_to_the_document_that_made_it() {
        let dir = TempDir::new().unwrap();
        // A file where the `docs` directory belongs.
        let docs = dir.path().join("docs");
        fs::write(&docs, "not a directory").unwrap();
        let store = Store::at(dir.path());
        let [(first, _), (second, _)] = [store.load(key("a")), store.load(key("a"))];
        store.save(&first, &state(1)).unwrap();
        store.flush();
        assert!(!store.take_failure(&second), "told to the other document");
        // Nor does the other's save make up for it.
        fs::remove_file(&docs).unwrap();
        store.save(&second, &state(2)).unwrap();
        store.flush();
        assert!(store.take_failure(&first), "forgotten");
        assert!(!store.take_failure(&second));
    }

    /// Its own later save does, also under another key.
    #[test]
    fn a_failed_write_is_forgotten_once_the_document_is_saved() {
        let dir = TempDir::new().unwrap();
        let docs = dir.path().join("docs");
        fs::write(&docs, "not a directory").unwrap();
        let store = Store::at(dir.path());
        let (mut slot, _) = store.load(key("a"));
        store.save(&slot, &state(1)).unwrap();
        store.flush();
        fs::remove_file(&docs).unwrap();
        store.rekey(&mut slot, key("b"));
        store.save(&slot, &state(1)).unwrap();
        store.flush();
        assert!(!store.take_failure(&slot));
    }

    #[test]
    fn a_failed_write_racing_a_rekey_is_told_under_the_new_key() {
        let dir = TempDir::new().unwrap();
        // A file where the `docs` directory belongs.
        fs::write(dir.path().join("docs"), "not a directory").unwrap();
        let store = Store::at(dir.path());
        let (mut slot, _) = store.load(key("a"));
        store.hold();
        let _ = store.save(&slot, &state(1));
        store.rekey(&mut slot, key("b"));
        store.release();
        store.flush();
        assert!(
            store.take_failure(&slot),
            "the failure stayed with the old key"
        );
        assert!(!store.take_failure(&slot));
    }

    #[test]
    fn a_failure_told_before_a_rekey_follows_it() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("docs"), "not a directory").unwrap();
        let store = Store::at(dir.path());
        let (mut slot, _) = store.load(key("a"));
        let _ = store.save(&slot, &state(1));
        store.flush();
        store.rekey(&mut slot, key("b"));
        store.flush();
        assert!(
            store.take_failure(&slot),
            "the failure stayed with the old key"
        );
    }

    #[test]
    fn a_write_still_queued_is_pending() {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (slot, _) = store.load(key("a"));
        store.hold();
        store.save(&slot, &state(1)).unwrap();
        assert!(store.pending(&slot));
        store.release();
        store.flush();
        assert!(!store.pending(&slot));
    }
}

#[cfg(test)]
mod path_tests {
    use std::path::{Path, PathBuf};

    use super::{DocKey, Store};

    #[test]
    fn a_slots_state_file_ends_in_the_start_of_its_hash() {
        let store = Store::at(Path::new("/state"));
        let (slot, _) = store.load(DocKey::new(b"x", Path::new("/docs/paper.pdf")));
        let hex = slot.key().hex();
        assert_eq!(hex.len(), 64, "{hex} is not a content hash");
        assert_eq!(
            store.state_path(&slot),
            PathBuf::from(format!("/state/docs/paper-{}.toml", &hex[..16]))
        );
    }
}

#[cfg(test)]
mod key_tests {
    use std::path::Path;

    use super::DocKey;

    #[test]
    fn a_large_document_keeps_its_plain_hash() {
        // Hashed on every core above a mebibyte, to the very hash one core
        // gives: saved state keeps its key. An uneven length and uneven
        // bytes, so no chunk is like another.
        let path = Path::new("/papers/a.pdf");
        let bytes: Vec<u8> = (0..3 * 1024 * 1024 + 7)
            .map(|i: u32| (i % 251) as u8)
            .collect();
        assert_eq!(
            DocKey::new(&bytes, path).hex(),
            blake3::hash(&bytes).to_hex().to_string()
        );
    }

    #[test]
    fn a_documents_key_never_changes() {
        // Saved state is found by these keys: a change of hash, a key or a
        // blake3 that hashed otherwise, would lose it all. The empty input
        // is blake3's published test vector; the large one, hashed on every
        // core, is pinned as this version hashes it.
        let path = Path::new("/papers/a.pdf");
        assert_eq!(
            DocKey::new(b"", path).hex(),
            "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
        );
        let bytes: Vec<u8> = (0..3 * 1024 * 1024 + 7)
            .map(|i: u32| (i % 251) as u8)
            .collect();
        assert_eq!(
            DocKey::new(&bytes, path).hex(),
            "8f3f67e881a256c8a2cc45cce1a0b500a1dd0500623fe5363fe7f77518267c5a"
        );
    }

    /// The ZIP trade: its central directory at the end changes with a page,
    /// so what lies before the end is not read.
    #[test]
    fn a_sampled_key_sees_the_ends_and_the_length_but_not_the_middle() {
        let path = Path::new("/papers/a.cbz");
        let bytes = vec![0u8; 1024 * 1024];
        let key = DocKey::sampled(&bytes, path).hex();
        let with = |at: usize| {
            let mut changed = bytes.clone();
            changed[at] = 1;
            DocKey::sampled(&changed, path).hex()
        };
        assert_ne!(with(4095), key);
        assert_eq!(with(4096), key);
        assert_eq!(with(768 * 1024 - 1), key);
        assert_ne!(with(768 * 1024), key);
        assert_ne!(with(1024 * 1024 - 1), key);
        let longer = [&bytes[..], &[0]].concat();
        assert_ne!(DocKey::sampled(&longer, path).hex(), key);
    }
}

#[cfg(test)]
mod dir_tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use super::state_dir;

    fn fallback() -> Option<PathBuf> {
        Some(PathBuf::from("/fallback"))
    }

    #[test]
    fn an_absolute_value_gives_noido_under_it() {
        let dir = state_dir(Some(OsString::from("/scratch/state")), fallback);
        assert_eq!(dir, Some(PathBuf::from("/scratch/state/noido")));
    }

    #[test]
    fn unset_empty_or_relative_values_use_the_fallback() {
        for value in [None, Some(""), Some("state"), Some("./state")] {
            let dir = state_dir(value.map(OsString::from), fallback);
            assert_eq!(dir, Some(PathBuf::from("/fallback")), "{value:?}");
        }
    }

    #[test]
    fn the_fallback_is_not_asked_for_when_the_value_is_used() {
        let dir = state_dir(Some(OsString::from("/s")), || panic!("asked"));
        assert_eq!(dir, Some(PathBuf::from("/s/noido")));
    }
}
