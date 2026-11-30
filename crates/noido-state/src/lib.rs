//! Per-document view state, kept in the platform's directory for application
//! state. Each document has up to three files in `docs/`: `<hash>.toml` with
//! its [`DocState`], eframe's saved window geometry in `<name>.window.ron`,
//! and (on macOS, where noido keeps the windows itself) its [`Frame`] in
//! `<name>.frame.toml`.
//! The entry names its window file: eframe keeps writing to the file it was
//! given at launch, so the window file stays put when the document's hash
//! changes (a file edited in place, or reloaded while open).

use std::collections::HashSet;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use directories::ProjectDirs;
use noido_core::{
    DocPoint, Highlight, HighlightColour, Highlights, History, Location, PageTransform,
    PageTransforms, Pins, Place, Quote, Rotation, SIDEBAR_DEFAULT_WIDTH, SidebarState, SidebarTab,
    ViewAnchor, ViewState, ZoomMode,
};
use serde::{Deserialize, Serialize};

const VERSION: u32 = 1;
const STATE_SUFFIX: &str = ".toml";
const OPEN_FILE: &str = "open.toml";
const RECENT_FILE: &str = "recent.toml";
/// How many recently opened files the list keeps.
pub const RECENT_LIMIT: usize = 10;
const WINDOW_SUFFIX: &str = ".window.ron";
const FRAME_SUFFIX: &str = ".frame.toml";
/// How long a temp file, or a window or frame file no entry uses, must
/// have sat untouched before [`Store::prune`] sweeps it: long enough that
/// no save, and no window, of another instance can still be writing it.
const STALE_AFTER: Duration = Duration::from_secs(60 * 60);

/// Identifies a document: the hash of its content, and its canonical path for
/// finding the state of a file that was edited in place.
#[derive(Clone, Debug)]
pub struct DocKey {
    hash: blake3::Hash,
    path: PathBuf,
}

impl DocKey {
    pub fn new(bytes: &[u8], path: &Path) -> Self {
        Self::from_hash(blake3::hash(bytes), path)
    }

    /// A key from the bytes' length, their first four kilobytes and their last
    /// four mebibytes. For a ZIP archive that is enough: its central directory at the end records
    /// every entry's CRC and size, so a changed page changes the key, while
    /// hashing the whole of a large book would read all of it. Not for a
    /// format whose edits can leave both ends untouched.
    pub fn sampled(bytes: &[u8], path: &Path) -> Self {
        const END: usize = 4 * 1024 * 1024;
        let mut hasher = blake3::Hasher::new();
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes[..bytes.len().min(4096)]);
        hasher.update(&bytes[bytes.len().saturating_sub(END)..]);
        Self::from_hash(hasher.finalize(), path)
    }

    fn from_hash(hash: blake3::Hash, path: &Path) -> Self {
        Self {
            hash,
            path: fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()),
        }
    }

    /// The hash as hex, which names the document's files.
    pub fn hex(&self) -> String {
        self.hash.to_hex().to_string()
    }
}

/// Where a document's state lives: its key, and the window file its entry
/// names (the hash the document had when the window file was made).
#[derive(Clone, Debug)]
pub struct Slot {
    key: DocKey,
    window: String,
    edited: bool,
}

impl Slot {
    pub fn key(&self) -> &DocKey {
        &self.key
    }

    /// Whether the state was found by the document's path under another
    /// hash: the file was edited since the state was saved.
    pub fn edited(&self) -> bool {
        self.edited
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
    pub width: f32,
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
    /// The page it shows: a page's top left, or the first character of
    /// the page in text that reflows.
    pub page: Option<Place>,
}

/// What is remembered about a document.
#[derive(Clone, Debug, PartialEq)]
pub struct DocState {
    pub view: ViewState,
    pub sidebar: SidebarState,
    pub history: History,
    pub highlights: Vec<Highlight>,
    pub pins: Pins,
    pub pagelet: Option<Pagelet>,
    /// Where the view was in text that reflows; `None` on fixed pages.
    pub anchor: Option<ViewAnchor>,
    /// How the reader turns pages.
    pub transforms: PageTransforms,
    /// Where the document's window was; absent from entries written before
    /// frames moved into the state.
    pub frame: Option<Frame>,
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
#[derive(Clone)]
pub struct Store {
    dir: PathBuf,
    docs: PathBuf,
}

impl Store {
    pub fn at(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            docs: dir.join("docs"),
        }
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
        let mut by_path = false;
        let found = match read_entry(&self.state_file(&key)) {
            Some(entry) => Some((key.hex(), entry)),
            None => self.find_by_path(&key.path).inspect(|(old_hex, _)| {
                by_path = true;
                // Best effort: the state is returned even if re-filing fails.
                let _ = fs::rename(
                    self.docs.join(format!("{old_hex}{STATE_SUFFIX}")),
                    self.state_file(&key),
                );
            }),
        };
        match found {
            Some((hex, entry)) => {
                let window = entry.window.clone().unwrap_or(hex);
                (
                    Slot {
                        key,
                        window,
                        edited: by_path,
                    },
                    Some(entry.state()),
                )
            }
            None => {
                let window = key.hex();
                (
                    Slot {
                        key,
                        window,
                        edited: false,
                    },
                    None,
                )
            }
        }
    }

    /// The size of the most recently written frame that has one, with no
    /// place: a document with no frame of its own opens as big as the last.
    pub fn last_frame(&self) -> Option<Frame> {
        let mut entries = self.files_with(STATE_SUFFIX);
        entries.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
        entries.into_iter().find_map(|(hex, _)| {
            let entry = read_entry(&self.docs.join(format!("{hex}{STATE_SUFFIX}")))?;
            let frame = entry.frame?;
            frame
                .has_size()
                .then_some(Frame::sized(frame.width, frame.height))
        })
    }

    /// Writes the document's state; the file is replaced atomically, once
    /// the new copy is on disk.
    pub fn save(&self, slot: &Slot, state: &DocState) -> io::Result<()> {
        fs::create_dir_all(&self.docs)?;
        let key = &slot.key;
        let entry = Entry::new(&key.path, &slot.window, state);
        let text = toml::to_string(&entry).map_err(io::Error::other)?;
        let target = self.state_file(key);
        let temp = self
            .docs
            .join(format!("{}.tmp-{}", key.hex(), std::process::id()));
        write_atomically(&target, &temp, &text)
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
    /// file is replaced atomically, once the new copy is on disk. It is
    /// remembered by its canonical path, so a document reached two ways is
    /// one entry.
    pub fn note_recent(&self, path: &Path) -> io::Result<()> {
        let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mut paths = self.read_list(RECENT_FILE);
        paths.retain(|known| known != &path);
        paths.insert(0, path);
        paths.truncate(RECENT_LIMIT);
        self.save_list(RECENT_FILE, &paths)
    }

    /// The recently opened files, newest first, without the ones that have
    /// gone from disk; at most [`RECENT_LIMIT`], whatever the file says.
    /// The file itself catches up at the next write.
    pub fn load_recent(&self) -> Vec<PathBuf> {
        let mut recent: Vec<PathBuf> = self
            .read_list(RECENT_FILE)
            .into_iter()
            .filter(|path| path.exists())
            .collect();
        recent.truncate(RECENT_LIMIT);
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
        fs::create_dir_all(&self.dir)?;
        let list = PathList {
            version: VERSION,
            paths: paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
        };
        let text = toml::to_string(&list).map_err(io::Error::other)?;
        let target = self.dir.join(name);
        let temp = self.dir.join(format!("{name}.tmp-{}", std::process::id()));
        write_atomically(&target, &temp, &text)
    }

    /// The paths [`save_list`](Self::save_list) wrote to `name`; none when
    /// the file is missing, unreadable or another version's.
    fn read_list(&self, name: &str) -> Vec<PathBuf> {
        let Ok(text) = fs::read_to_string(self.dir.join(name)) else {
            return vec![];
        };
        match toml::from_str::<PathList>(&text) {
            Ok(list) if list.version == VERSION => {
                list.paths.into_iter().map(PathBuf::from).collect()
            }
            _ => vec![],
        }
    }

    /// Moves the slot's state to `key`, the document's new hash; the window
    /// file stays where it is. Best effort: a state file that can't be moved
    /// is written anew under `key` at the next save.
    pub fn rekey(&self, slot: &mut Slot, key: DocKey) {
        let _ = fs::rename(self.state_file(&slot.key), self.state_file(&key));
        slot.key = key;
    }

    /// Deletes all but the `keep` most recently written documents' files,
    /// leaving a window or frame file that a kept entry uses, along with the
    /// temp files a failed or interrupted save left behind and the window
    /// and frame files no entry uses, once they are an hour old.
    pub fn prune(&self, keep: usize) {
        let mut entries = self.files_with(STATE_SUFFIX);
        entries.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
        let kept: HashSet<String> = entries
            .iter()
            .take(keep)
            .map(|(hex, _)| hex.clone())
            .collect();
        // A window or frame file that a kept entry uses is left alone. An
        // entry uses the window its line names or, naming none, the file
        // held under its own hash. A failed rekey leaves two entries for one
        // document, the stale one and the kept one, and both use the same
        // window, so a dropped entry's files may be a kept document's. The
        // window names are read on first need: a dropped entry with a window
        // or frame file to judge, under a name that is not a kept hash. That
        // first need reads every kept entry; a prune with no such file reads
        // none.
        let mut named: Option<HashSet<String>> = None;
        for (hex, _) in entries.iter().skip(keep) {
            let state = self.docs.join(format!("{hex}{STATE_SUFFIX}"));
            let window = read_entry(&state).and_then(|entry| entry.window);
            let _ = fs::remove_file(&state);
            let window = window.as_deref().unwrap_or(hex);
            if kept.contains(window) {
                continue;
            }
            let window_file = self.window_path(window);
            let frame_file = self.frame_path(window);
            if !window_file.exists() && !frame_file.exists() {
                continue;
            }
            let named = named.get_or_insert_with(|| {
                self.window_names(entries.iter().take(keep).map(|(hex, _)| hex))
            });
            if named.contains(window) {
                continue;
            }
            let _ = fs::remove_file(&window_file);
            let _ = fs::remove_file(&frame_file);
        }
        self.remove_stale(&self.docs, is_temp);
        self.remove_stale(&self.dir, is_temp);
        // A window or frame file is kept with the entry of the same hash. One
        // may also outlive its doc: a file edited in place keeps its window
        // where it is, under the old hash, which the entry names. Reading a
        // kept entry is not cheap, so they are read only until every old file
        // is accounted for, and not at all when there is none.
        let mut unnamed: HashSet<String> = self
            .stale_files(&self.docs, |name| {
                window_stem(name).is_some_and(|hex| !kept.contains(hex))
            })
            .into_iter()
            .collect();
        for hex in entries.iter().take(keep).map(|(hex, _)| hex) {
            if unnamed.is_empty() {
                break;
            }
            // The name is read from the line the entry's TOML form writes for
            // it, not by parsing the entry: parsing a full entry costs more
            // than the whole sweep is worth, and the sweep wants nothing else
            // from the file.
            let Ok(text) = fs::read_to_string(self.docs.join(format!("{hex}{STATE_SUFFIX}")))
            else {
                continue;
            };
            if let Some(window) = window_name(&text) {
                unnamed.remove(&format!("{window}{WINDOW_SUFFIX}"));
                unnamed.remove(&format!("{window}{FRAME_SUFFIX}"));
            }
        }
        for name in unnamed {
            // No kept entry names it: a document killed before its first save.
            let _ = fs::remove_file(self.docs.join(name));
        }
    }

    /// The window names the entries `kept` name; an entry that names none
    /// is left out.
    fn window_names<'a>(&self, kept: impl Iterator<Item = &'a String>) -> HashSet<String> {
        kept.filter_map(|hex| {
            let text = fs::read_to_string(self.docs.join(format!("{hex}{STATE_SUFFIX}"))).ok()?;
            Some(window_name(&text)?.to_owned())
        })
        .collect()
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

    /// Writes the document's window frame; the file is replaced atomically,
    /// once the new copy is on disk.
    pub fn save_frame(&self, slot: &Slot, frame: Frame) -> io::Result<()> {
        fs::create_dir_all(&self.docs)?;
        let text = toml::to_string(&frame).map_err(io::Error::other)?;
        let target = self.frame_path(&slot.window);
        let temp = self
            .docs
            .join(format!("{}.frame-tmp-{}", slot.window, std::process::id()));
        write_atomically(&target, &temp, &text)
    }

    /// The document's window frame. A document without one takes the size
    /// of the most recently written frame, with no position, so a new
    /// document opens as big as the last but not on top of it. None when
    /// there is no frame at all or it is unreadable.
    pub fn load_frame(&self, slot: &Slot) -> Option<Frame> {
        let read = |path: PathBuf| -> Option<Frame> {
            let frame: Frame = toml::from_str(&fs::read_to_string(path).ok()?).ok()?;
            frame.has_size().then_some(frame)
        };
        if let Some(frame) = read(self.frame_path(&slot.window)) {
            return Some(frame);
        }
        let mut frames = self.files_with(FRAME_SUFFIX);
        frames.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
        frames
            .into_iter()
            .find_map(|(window, _)| read(self.frame_path(&window)))
            .map(|f| Frame::sized(f.width, f.height))
    }

    /// The window file for eframe that the slot names. A document without
    /// one starts from a copy of the most recently written one, so a new
    /// document opens where noido was last.
    pub fn window_file(&self, slot: &Slot) -> PathBuf {
        let path = self.window_path(&slot.window);
        if !path.exists() {
            let _ = fs::create_dir_all(&self.docs);
            let newest = self
                .files_with(WINDOW_SUFFIX)
                .into_iter()
                .max_by_key(|(_, modified)| *modified);
            if let Some((newest, _)) = newest {
                let _ = fs::copy(self.window_path(&newest), &path);
            }
        }
        path
    }

    /// The file `slot`'s settings are saved in, whether or not it has been
    /// written yet.
    pub fn state_path(&self, slot: &Slot) -> PathBuf {
        self.state_file(&slot.key)
    }

    fn state_file(&self, key: &DocKey) -> PathBuf {
        self.docs.join(format!("{}{STATE_SUFFIX}", key.hex()))
    }

    fn frame_path(&self, window: &str) -> PathBuf {
        self.docs.join(format!("{window}{FRAME_SUFFIX}"))
    }

    fn window_path(&self, hex: &str) -> PathBuf {
        self.docs.join(format!("{hex}{WINDOW_SUFFIX}"))
    }

    /// The newest readable entry for `path`, with its hash.
    fn find_by_path(&self, path: &Path) -> Option<(String, Entry)> {
        let path = path.to_string_lossy();
        self.files_with(STATE_SUFFIX)
            .into_iter()
            .filter_map(|(hex, _)| {
                let entry = read_entry(&self.docs.join(format!("{hex}{STATE_SUFFIX}")))?;
                (entry.path == path).then_some((hex, entry))
            })
            .max_by_key(|(_, entry)| entry.saved)
    }

    /// Hashes and modification times of the files in `docs/` ending in `suffix`.
    fn files_with(&self, suffix: &str) -> Vec<(String, SystemTime)> {
        let Ok(dir) = fs::read_dir(&self.docs) else {
            return vec![];
        };
        dir.filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            let hex = name.strip_suffix(suffix)?;
            // Skips stray files.
            if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((hex.to_owned(), modified))
        })
        .collect()
    }
}

/// Writes `text` to `target` by way of `temp`, so a reader sees the old
/// file or the new one and never a half-written one. The new copy is
/// flushed before the rename: without that, a crash can record the rename
/// before the data, leaving an empty file where the entry was. A failure
/// on any step takes the temp file with it.
fn write_atomically(target: &Path, temp: &Path, text: &str) -> io::Result<()> {
    fs::File::create(temp)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_data()
        })
        .and_then(|()| fs::rename(temp, target))
        .inspect_err(|_| {
            let _ = fs::remove_file(temp);
        })
}

/// The window name an entry's text records, read from the line it is written
/// on: parsing the whole entry costs more than the name is worth.
fn window_name(text: &str) -> Option<&str> {
    text.lines().find_map(|line| {
        let window = line.strip_prefix("window = \"")?;
        window.strip_suffix('"')
    })
}

/// The hash a window or frame file is held under.
fn window_stem(name: &str) -> Option<&str> {
    name.strip_suffix(WINDOW_SUFFIX)
        .or_else(|| name.strip_suffix(FRAME_SUFFIX))
}

/// Whether a file name is a save's temp file: `<name>.tmp-<pid>` for an
/// entry or a list, `<name>.frame-tmp-<pid>` for a frame.
fn is_temp(name: &str) -> bool {
    let Some((stem, pid)) = name.rsplit_once('-') else {
        return false;
    };
    !pid.is_empty()
        && pid.bytes().all(|b| b.is_ascii_digit())
        && (stem.ends_with(".tmp") || stem.ends_with(".frame-tmp"))
}

fn read_entry(path: &Path) -> Option<Entry> {
    let text = fs::read_to_string(path).ok()?;
    let entry = parse_entry(&text)?;
    (entry.version == VERSION).then_some(entry)
}

/// The entry `text` holds: the entry as it stands, or else the entry with
/// the page rows that can't be read dropped. One hand edit gone wrong then
/// costs a page's turn, not the document's highlights and place.
fn parse_entry(text: &str) -> Option<Entry> {
    if let Ok(entry) = toml::from_str::<Entry>(text) {
        return Some(entry);
    }
    let mut value: toml::Value = toml::from_str(text).ok()?;
    let pages = value.get_mut("pages")?.as_array_mut()?;
    let rows = pages.len();
    pages.retain(|row| row.clone().try_into::<StoredPage>().is_ok());
    // The pages table is not what the entry tripped on.
    if pages.len() == rows {
        return None;
    }
    value.try_into().ok()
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
    #[serde(flatten)]
    place: StoredView,
    // Absent from files written before the sidebar existed.
    #[serde(default)]
    sidebar_open: bool,
    #[serde(default = "default_sidebar_width")]
    sidebar_width: f32,
    /// "outline", "pins" or "thumbnails"; absent or unknown means
    /// thumbnails.
    #[serde(default)]
    sidebar_tab: String,
    // Absent from files written before pages could be scaled to fit, and
    // when it is off. Before the tables, which end the file's scalars.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    scale_to_fit: bool,
    /// The name of the document's window file; absent from files written
    /// before entries named it, which use their own hash.
    #[serde(default)]
    window: Option<String>,
    // Absent from files written before history existed. Old entries carry
    // the view fields too; serde ignores them.
    #[serde(default)]
    back: Vec<StoredPlace>,
    #[serde(default)]
    forward: Vec<StoredPlace>,
    // Absent from files written before highlights existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    highlights: Vec<StoredHighlight>,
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

/// The TOML form of the document's own [`ViewState`].
#[derive(Serialize, Deserialize)]
struct StoredView {
    zoom: Zoom,
    scale: f32,
    continuous: bool,
    dual: bool,
    // Absent from files written before the setting existed.
    #[serde(default = "yes")]
    odd_left: bool,
    #[serde(default)]
    gapless: bool,
    page: usize,
    x: f32,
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

fn default_sidebar_width() -> f32 {
    SIDEBAR_DEFAULT_WIDTH
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Zoom {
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
    fn new(path: &Path, window: &str, doc: &DocState) -> Self {
        let places = |places: &[Place]| places.iter().map(StoredPlace::new).collect();
        Self {
            version: VERSION,
            path: path.to_string_lossy().into_owned(),
            saved: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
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
            window: Some(window.to_owned()),
            back: places(doc.history.back_entries()),
            forward: places(doc.history.forward_entries()),
            highlights: doc.highlights.iter().map(StoredHighlight::new).collect(),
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
        }
    }

    fn state(&self) -> DocState {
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
            // Loading through `Highlights` drops the rows whose end is not
            // after their start, which noido never writes.
            highlights: Highlights::from_items(
                self.highlights
                    .iter()
                    .map(StoredHighlight::highlight)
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quote: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    suffix: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    orphaned: bool,
}

impl StoredHighlight {
    fn new(highlight: &Highlight) -> Self {
        let quote = highlight.quote.as_ref();
        Self {
            start_part: highlight.start.part,
            start_char: highlight.start.char,
            end_part: highlight.end.part,
            end_char: highlight.end.char,
            colour: StoredColour::new(&highlight.colour),
            quote: quote.map(|q| q.exact.clone()),
            prefix: quote.map(|q| q.prefix.clone()).filter(|p| !p.is_empty()),
            suffix: quote.map(|q| q.suffix.clone()).filter(|p| !p.is_empty()),
            orphaned: highlight.orphaned,
        }
    }

    fn highlight(&self) -> Highlight {
        Highlight {
            start: Location {
                part: self.start_part,
                char: self.start_char,
            },
            end: Location {
                part: self.end_part,
                char: self.end_char,
            },
            colour: self.colour.colour(),
            // A quote loads only with its exact text; a missing prefix
            // or suffix is empty.
            quote: self.quote.as_ref().map(|exact| Quote {
                exact: exact.clone(),
                prefix: self.prefix.clone().unwrap_or_default(),
                suffix: self.suffix.clone().unwrap_or_default(),
            }),
            orphaned: self.orphaned,
        }
    }
}

/// A [`HighlightColour`] as TOML writes it.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum StoredColour {
    Yellow,
    Green,
    Blue,
    Pink,
    Purple,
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

    fn colour(&self) -> HighlightColour {
        match self {
            Self::Yellow => HighlightColour::Yellow,
            Self::Green => HighlightColour::Green,
            Self::Blue => HighlightColour::Blue,
            Self::Pink => HighlightColour::Pink,
            Self::Purple => HighlightColour::Purple,
        }
    }
}

#[cfg(test)]
mod path_tests {
    use std::path::{Path, PathBuf};

    use super::{DocKey, Store};

    #[test]
    fn a_slots_state_file_is_named_by_its_hash() {
        let store = Store::at(Path::new("/state"));
        let (slot, _) = store.load(DocKey::new(b"x", Path::new("/docs/paper.pdf")));
        let hex = slot.key().hex();
        assert_eq!(hex.len(), 64, "{hex} is not a content hash");
        assert_eq!(
            store.state_path(&slot),
            PathBuf::from(format!("/state/docs/{hex}.toml"))
        );
    }
}

#[cfg(test)]
mod key_tests {
    use std::path::Path;

    use super::DocKey;

    #[test]
    fn a_sampled_key_sees_the_ends_and_the_length() {
        let path = Path::new("/papers/a.cbz");
        let bytes = vec![0u8; 3 * 1024 * 1024];
        let key = DocKey::sampled(&bytes, path).hex();
        let mut changed = bytes.clone();
        changed[2 * 1024 * 1024 + 10] = 1;
        assert_ne!(DocKey::sampled(&changed, path).hex(), key);
        assert_ne!(DocKey::sampled(&[bytes, vec![0]].concat(), path).hex(), key);
    }

    #[test]
    fn a_sampled_key_sees_a_wide_tail_but_not_the_middle() {
        // The ZIP trade: its central directory at the end changes with a
        // page, so the middle is not read. The first four mebibytes of the
        // tail are read; a page inside the last one is not enough.
        let path = Path::new("/papers/a.cbz");
        let bytes = vec![0u8; 8 * 1024 * 1024];
        let key = DocKey::sampled(&bytes, path).hex();

        let mut middle = bytes.clone();
        middle[2 * 1024 * 1024] = 1;
        assert_eq!(DocKey::sampled(&middle, path).hex(), key);

        let mut wide = bytes.clone();
        wide[5 * 1024 * 1024] = 1;
        assert_ne!(DocKey::sampled(&wide, path).hex(), key);

        let mut tail = bytes.clone();
        tail[7 * 1024 * 1024] = 1;
        assert_ne!(DocKey::sampled(&tail, path).hex(), key);

        assert_ne!(DocKey::sampled(&[bytes, vec![0]].concat(), path).hex(), key);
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
