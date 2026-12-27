//! Which entry is a document's: the one of its path, or else one of a
//! document that has the same contents, or had them.

use std::cmp::Reverse;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::names::{self, Found, ID_LEN, StateId};
use crate::{DocKey, Entry, read_text};

/// How long the disks may take to say which documents are gone.
const GONE_WITHIN: Duration = Duration::from_secs(1);

/// An entry as it was read.
pub(crate) struct Read {
    pub(crate) found: Found,
    pub(crate) entry: Entry,
    /// The hash of its text.
    pub(crate) content: blake3::Hash,
}

impl Read {
    /// Whether it is from before entries said what the contents were: its
    /// file's name does.
    pub(crate) fn is_old(&self) -> bool {
        self.entry.contents().is_none()
    }

    /// Whether its file is called by the contents though it says what they
    /// are: an older noido saved it since. That leaves the keys that it
    /// doesn't know as they were, so its name is what is right.
    fn is_saved_by_older(&self) -> bool {
        let path = &self.entry.path;
        !self.is_old()
            && !self.entry.is_replaced()
            // Else the path that its name goes by isn't known.
            && !path.contains(char::REPLACEMENT_CHARACTER)
            && StateId::new(self.found.id.docs(), Path::new(path)) != self.found.id
    }

    /// The hash of the contents it was saved for, or the start of it.
    pub(crate) fn contents(&self) -> &str {
        let name = self.found.hash.as_str();
        match self.entry.contents() {
            Some(contents) if contents.starts_with(name) || !self.is_saved_by_older() => contents,
            _ => name,
        }
    }

    fn is_now(&self, hex: &str) -> bool {
        is_contents(self.contents(), hex)
    }

    /// What its document contained before that, the latest first.
    pub(crate) fn before(&self) -> Vec<String> {
        let said = (self.entry.contents()).filter(|&said| said != self.contents());
        let before = self.entry.before.as_ref().and_then(toml::Value::as_array);
        let hashes = before.into_iter().flatten().filter_map(|b| b.as_str());
        said.into_iter().chain(hashes).map(str::to_owned).collect()
    }

    /// Whether its document contained `hex` before.
    fn was(&self, hex: &str) -> bool {
        self.before().iter().any(|b| is_contents(b, hex))
    }

    /// Whether all that the reader made in `other` is in it.
    fn has_all_of(&self, other: &Read) -> bool {
        self.entry.has_all_of(&other.entry) && self.entry.has_pages_of(&other.entry)
    }

    /// [`has_all_of`](Self::has_all_of), wherever in the text it is now.
    fn has_notes_of(&self, other: &Read) -> bool {
        self.entry.has_notes_of(&other.entry) && self.entry.has_pages_of(&other.entry)
    }

    /// Greater for the one saved later; the rest decides between those of
    /// the same second, so that the directory's order never does.
    fn latest(&self) -> impl Ord + use<> {
        let found = &self.found;
        (self.entry.saved, found.modified, found.file.clone())
    }
}

/// Whether `known`, a hash or the start of one, is that of the contents `hex`.
pub(crate) fn is_contents(known: &str, hex: &str) -> bool {
    known.len() >= ID_LEN && hex.starts_with(known)
}

/// Where an entry was found for a document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Origin {
    /// In the document's own file.
    Own,
    /// In one for the same path, from before files were named by it.
    OldName,
    /// In the file of another path, which is gone: the document moved here.
    Moved,
    /// In the file of another path: this is a copy of that document, or one
    /// that was moved aside.
    Copied,
}

/// An entry that makes way for that of another document.
#[derive(Clone, Debug)]
pub(crate) enum Replaced {
    /// The one in the document's own file.
    Own,
    /// One in a file from before, for contents that only its name says.
    Old { file: PathBuf, contents: String },
}

/// What a look for a document's entry came to.
pub(crate) struct Looked {
    pub(crate) entry: Option<(Read, Origin)>,
    /// The one of its path, when another document was moved there and
    /// brought its own: to be kept, but not as the document's.
    pub(crate) replaced: Option<Replaced>,
    /// The one of a document that is gone, which this may be as well as the
    /// copy that it counts as: one that is moved back is then known.
    pub(crate) gone: Option<Read>,
    /// [`Entry::moves`] of what was at the path until now, for one that was
    /// moved there.
    pub(crate) moves: u32,
    /// The document has a file that couldn't be read. It says nothing of
    /// what is in it, and is not to be replaced before there is a need.
    pub(crate) unread: bool,
    /// A file was gone when it was to be read: another process may just
    /// have given its entry another name.
    pub(crate) missed: bool,
}

/// Looks in `docs` for the entry of the document `key`. That is one listing
/// and one read for a path that is known, whose contents are as they were;
/// for any other, every entry is read.
pub(crate) fn look(docs: &Path, key: &DocKey) -> Looked {
    look_for(docs, key, false)
}

/// [`look`] for a document with notes that was moved to the path of `key`,
/// where another is open.
pub(crate) fn moved_here(docs: &Path, key: &DocKey) -> Option<Looked> {
    let looked = look_for(docs, key, true);
    let is_moved = matches!(looked.entry, Some((_, Origin::Moved)));
    is_moved.then_some(looked)
}

/// Whether an entry in `docs`, but for that of its own path, is for the
/// contents of `key`: without one, [`moved_here`] has nothing to find.
pub(crate) fn may_have_moved(docs: &Path, key: &DocKey) -> bool {
    let (others, _) = others(docs, &StateId::new(docs, &key.path));
    let hex = key.hex();
    others.iter().any(|other| other.is_now(&hex))
}

/// [`look`], or [`moved_here`] if the document is `open`.
fn look_for(docs: &Path, key: &DocKey, open: bool) -> Looked {
    let id = StateId::new(docs, &key.path);
    let mut looked = Looked {
        entry: None,
        replaced: None,
        gone: None,
        moves: 0,
        unread: false,
        missed: false,
    };
    match names::find(&id) {
        Ok(Some(found)) => match read(found) {
            Ok(read) => looked.entry = Some((read, Origin::Own)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => looked.missed = true,
            Err(_) => looked.unread = true,
        },
        Ok(None) => {}
        // There may be one.
        Err(_) => looked.unread = true,
    }
    let hex = key.hex();
    let settled = |own: &Read| own.is_now(&hex) && own.entry.followed().is_none();
    if matches!(&looked.entry, Some((own, _)) if settled(own)) {
        return looked;
    }
    let (mut others, missed) = others(docs, &id);
    looked.missed |= missed;
    if looked.entry.is_none() {
        let old = (others.iter().enumerate())
            .filter(|(_, other)| other.entry.is_for(&key.path))
            // The one with these contents, if the path had several in turn.
            // An older noido used alongside starts afresh, in a file with the
            // oldest kind of name: that is not to hide the notes.
            .max_by_key(|(at, other)| {
                let new = other.found.hash.len() == ID_LEN;
                (other.is_now(&hex), new, Reverse(*at))
            })
            .map(|(at, _)| at);
        looked.entry = old.map(|at| (others.remove(at), Origin::OldName));
    }
    if key.is_empty() {
        return looked;
    }
    let Some((own, origin)) = &looked.entry else {
        by_contents(&mut looked, others, &key.path, &hex, open);
        return looked;
    };
    if settled(own) {
        return looked;
    }
    looked.moves = own.entry.moves();
    let brings = |other: &Read| brings_its_notes(other, own, &others, key);
    if let Some(at) = moved_from(&others, &key.path, &hex, brings) {
        // What followed it, and has all that is in it, will do.
        let kept =
            own.entry.followed() == Some(&others[at].entry.path) && others[at].has_all_of(own);
        looked.replaced = (!kept).then(|| match origin {
            Origin::Own => Replaced::Own,
            _ => Replaced::Old {
                file: own.found.file.clone(),
                contents: own.contents().to_owned(),
            },
        });
        looked.entry = Some((others.swap_remove(at), Origin::Moved));
    }
    looked
}

/// Whether `other`, one of the `others`, with the contents of `key` and a
/// path that is gone, is brought along to the path of `key`, which has the
/// entry `own`: whether its document was moved there. Where the path had
/// these contents before, it may also be that an edit was taken back, and
/// that the other document was a copy that was deleted. Then the notes that
/// include the others win, or else the later ones.
fn brings_its_notes(other: &Read, own: &Read, others: &[Read], key: &DocKey) -> bool {
    // It did before, and what became of its notes since is elsewhere.
    if (other.entry.followed_move()).is_some_and(|nth| nth <= own.entry.moves()) {
        return false;
    }
    let hex = key.hex();
    let had = |read: &Read| read.is_now(&hex) || read.was(&hex);
    // What was put aside, or an older noido left, is of the path as well.
    let is_of_path = |other: &Read| names::is_path(&other.entry.path, &key.path);
    let path_had = had(own) || others.iter().any(|other| is_of_path(other) && had(other));
    let has_more_or_later = || other.has_notes_of(own) || other.entry.saved > own.entry.saved;
    if own.entry.followed() == Some(&other.entry.path) {
        // Unless the path was used again after that.
        return !had(own) || has_more_or_later() || other.entry.saved == own.entry.saved;
    }
    if !other.entry.has_work() || path_had && own.has_notes_of(other) {
        return false;
    }
    !had(own) || has_more_or_later()
}

/// The entries that can be read, the latest saved first, but for that of the
/// document `id`; and whether a file was gone when it was to be read.
fn others(docs: &Path, id: &StateId) -> (Vec<Read>, bool) {
    let mut others = vec![];
    let mut missed = false;
    for found in names::all(docs) {
        if found.id == *id {
            continue;
        }
        match read(found) {
            Ok(read) => others.push(read),
            Err(e) => missed |= e.kind() == io::ErrorKind::NotFound,
        }
    }
    others.sort_by_key(|other| Reverse(other.latest()));
    (others, missed)
}

/// The entry in the file `found`; an error of the kind `InvalidData` for one
/// that this build can't read.
fn read(found: Found) -> io::Result<Read> {
    #[cfg(test)]
    crate::writer_tests::before_read();
    let text = fs::read_to_string(&found.file)?;
    let entry = read_text(&text).ok_or(io::ErrorKind::InvalidData)?;
    let content = blake3::hash(text.as_bytes());
    Ok(Read {
        found,
        entry,
        content,
    })
}

/// Looks among `others`, the latest first, for the one that the document at
/// `path` with the contents `hex` starts from. If it is `open`, only one with
/// notes that was moved there counts as moved.
fn by_contents(looked: &mut Looked, mut others: Vec<Read>, path: &Path, hex: &str, open: bool) {
    let wanted = |other: &Read| !open || other.entry.has_work();
    if let Some(at) = moved_from(&others, path, hex, wanted) {
        let moved = others.remove(at);
        let copied = (!open).then(|| copied_from(&others, &moved, path, hex));
        looked.entry = Some(match copied.flatten() {
            Some(at) => {
                looked.gone = Some(moved);
                (others.remove(at), Origin::Copied)
            }
            None => (moved, Origin::Moved),
        });
        return;
    }
    let at = (others.iter().position(|other| other.is_now(hex)))
        .or_else(|| others.iter().position(|other| other.was(hex)));
    looked.entry = at.map(|at| (others.remove(at), Origin::Copied));
}

/// Which of `others` is the entry of the document that was moved to `path`:
/// one that is `wanted`, with the contents `hex`, whose own path is gone or
/// was taken by another, and that no other document followed before.
fn moved_from(
    others: &[Read],
    path: &Path,
    hex: &str,
    wanted: impl Fn(&Read) -> bool,
) -> Option<usize> {
    // Followed by this very one, whose own save never came.
    let is_free = |entry: &Entry| (entry.followed()).is_none_or(|by| names::is_path(by, path));
    let same: Vec<usize> = (0..others.len())
        .filter(|&at| others[at].is_now(hex) && is_free(&others[at].entry))
        .filter(|&at| wanted(&others[at]))
        .collect();
    let gone = are_gone(others, &same, path);
    same.into_iter()
        .zip(gone)
        .find(|(_, gone)| *gone)
        .map(|(at, _)| at)
}

/// Which of `others` the document at `path`, with the contents `hex`, may be a
/// copy of, though it is as likely the one that is `gone`: one that is there
/// still, has all the notes of that, and wasn't followed itself.
fn copied_from(others: &[Read], gone: &Read, path: &Path, hex: &str) -> Option<usize> {
    let same: Vec<usize> = (0..others.len())
        .filter(|&at| others[at].is_now(hex) && others[at].entry.followed().is_none())
        .filter(|&at| others[at].has_notes_of(gone))
        .collect();
    let is_gone = are_gone(others, &same, path);
    (same.into_iter().zip(is_gone)).find_map(|(at, is_gone)| (!is_gone).then_some(at))
}

/// Whether the path of each of `others` that are `at` is gone, or was taken by
/// another document, now that one is opened at `path`.
fn are_gone(others: &[Read], at: &[usize], path: &Path) -> Vec<bool> {
    let paths = at.iter().map(|&at| {
        let entry = &others[at].entry;
        // An older noido's for this path isn't that of what is there now.
        let taken = entry.is_replaced() || entry.is_for(path);
        (!taken).then(|| PathBuf::from(&entry.path))
    });
    let path = path.to_owned();
    gone(paths.collect(), GONE_WITHIN, move |old| is_gone(old, &path))
}

/// Whether there is no document at `old` any more: nothing at all, or only
/// another way to `path`, as after a rename from `a.pdf` to `A.pdf` on a disk
/// that takes the two for one.
fn is_gone(old: &Path, path: &Path) -> bool {
    match fs::canonicalize(old) {
        Ok(real) => real == path,
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

/// Which of `paths` are gone, as `is_gone` says of each; `None` is. It asks
/// for all of them at once, on threads of their own: a disk that doesn't
/// answer is left to it after `limit`, and its documents count as there.
fn gone(
    paths: Vec<Option<PathBuf>>,
    limit: Duration,
    is_gone: impl Fn(&Path) -> bool + Clone + Send + 'static,
) -> Vec<bool> {
    let mut gone: Vec<bool> = paths.iter().map(Option::is_none).collect();
    let (answer, answers) = mpsc::channel();
    for (at, path) in paths.into_iter().enumerate() {
        let Some(path) = path else { continue };
        // Not the very path, which had other bytes in it than Unicode.
        if path.to_string_lossy().contains(char::REPLACEMENT_CHARACTER) {
            continue;
        }
        let (answer, is_gone) = (answer.clone(), is_gone.clone());
        let _ = std::thread::Builder::new()
            .name("noido-gone".into())
            .spawn(move || answer.send((at, is_gone(&path))));
    }
    drop(answer);
    let deadline = Instant::now() + limit;
    while let Ok((at, is)) =
        answers.recv_timeout(deadline.saturating_duration_since(Instant::now()))
    {
        gone[at] = is;
    }
    gone
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    use super::{gone, is_gone};

    #[test]
    fn a_disk_that_does_not_answer_has_nothing_gone() {
        // Held for as long as the test goes on.
        let (hold, held) = mpsc::channel::<()>();
        let held = Arc::new(Mutex::new(held));
        let paths = ["/share/a.pdf", "/disk/b.pdf", "/disk/c.pdf"].map(|path| Some(path.into()));
        let answers = gone(paths.to_vec(), Duration::from_millis(200), move |path| {
            if path.starts_with("/share") {
                let _ = held.lock().unwrap().recv();
            }
            path != Path::new("/disk/c.pdf")
        });
        assert!(!answers[0], "taken for gone");
        assert!(!answers[2]);
        drop(hold);
    }

    /// A disk may give no more than an error for a document that is there.
    #[test]
    fn only_what_is_not_found_is_gone() {
        let path = Path::new("/papers/a.pdf");
        assert!(is_gone(Path::new("/papers/none/b.pdf"), path));
        let odd = Path::new("/papers/\0.pdf");
        let error = std::fs::canonicalize(odd).unwrap_err();
        assert_ne!(error.kind(), std::io::ErrorKind::NotFound);
        assert!(!is_gone(odd, path));
    }

    #[test]
    fn a_path_that_was_no_unicode_is_not_taken_for_gone() {
        let paths = ["/disk/\u{fffd}.pdf", "/disk/a.pdf"].map(|path| Some(path.into()));
        assert_eq!(
            gone(paths.to_vec(), Duration::from_secs(30), |_| true),
            [false, true]
        );
    }
}
