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

    /// The hash of the contents it was saved for, or the start of it.
    pub(crate) fn contents(&self) -> &str {
        self.entry.contents().unwrap_or(&self.found.hash)
    }

    fn is_now(&self, hex: &str) -> bool {
        is_contents(self.contents(), hex)
    }

    /// What its document contained before that, the latest first.
    pub(crate) fn before(&self) -> Vec<String> {
        let before = self.entry.before.as_ref().and_then(toml::Value::as_array);
        let hashes = before.into_iter().flatten().filter_map(|b| b.as_str());
        hashes.map(str::to_owned).collect()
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

/// What a look for a document's entry came to.
pub(crate) struct Looked {
    pub(crate) entry: Option<(Read, Origin)>,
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
    let id = StateId::new(docs, &key.path);
    let mut looked = Looked {
        entry: None,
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
    if matches!(&looked.entry, Some((own, _)) if own.is_now(&hex)) {
        return looked;
    }
    let mut others = vec![];
    for found in names::all(docs) {
        if found.id == id {
            continue;
        }
        match read(found) {
            Ok(read) => others.push(read),
            Err(e) => looked.missed |= e.kind() == io::ErrorKind::NotFound,
        }
    }
    others.sort_by_key(|other| Reverse(other.latest()));
    if looked.entry.is_none() {
        let old = (others.iter().enumerate())
            .filter(|(_, other)| other.is_old() && names::is_path(&other.entry.path, &key.path))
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
    if looked.entry.is_none() && !key.is_empty() {
        looked.entry = by_contents(others, &key.path, &hex);
    }
    looked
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

/// The one of `others`, the latest first, that the document at `path` with
/// the contents `hex` starts from.
fn by_contents(mut others: Vec<Read>, path: &Path, hex: &str) -> Option<(Read, Origin)> {
    if let Some(at) = moved_from(&others, path, hex) {
        return Some((others.remove(at), Origin::Moved));
    }
    let had = |other: &Read| other.before().iter().any(|b| is_contents(b, hex));
    let at = (others.iter().position(|other| other.is_now(hex)))
        .or_else(|| others.iter().position(had))?;
    Some((others.remove(at), Origin::Copied))
}

/// Which of `others` is the entry of the document that was moved to `path`:
/// one with the contents `hex`, whose own path is gone, and that no other
/// document followed before.
fn moved_from(others: &[Read], path: &Path, hex: &str) -> Option<usize> {
    let same: Vec<usize> = (0..others.len())
        .filter(|&at| others[at].is_now(hex) && others[at].entry.followed().is_none())
        .collect();
    let paths = same.iter().map(|&at| PathBuf::from(&others[at].entry.path));
    let gone = gone(paths.collect(), GONE_WITHIN, {
        let path = path.to_owned();
        move |old| is_gone(old, &path)
    });
    same.into_iter()
        .zip(gone)
        .find(|(_, gone)| *gone)
        .map(|(at, _)| at)
}

/// Whether there is no document at `old` any more: nothing at all, or only
/// another way to `path`, as after a rename from `a.pdf` to `A.pdf` on a disk
/// that takes the two for one.
fn is_gone(old: &Path, path: &Path) -> bool {
    match fs::canonicalize(old) {
        Ok(real) => real == path && old != path,
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

/// Which of `paths` are gone, as `is_gone` says of each. It asks for all of
/// them at once, on threads of their own: a disk that doesn't answer is left
/// to it after `limit`, and its documents count as there.
fn gone(
    paths: Vec<PathBuf>,
    limit: Duration,
    is_gone: impl Fn(&Path) -> bool + Clone + Send + 'static,
) -> Vec<bool> {
    let mut gone = vec![false; paths.len()];
    let (answer, answers) = mpsc::channel();
    for (at, path) in paths.into_iter().enumerate() {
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
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    use super::gone;

    #[test]
    fn a_disk_that_does_not_answer_has_nothing_gone() {
        // Held for as long as the test goes on.
        let (hold, held) = mpsc::channel::<()>();
        let held = Arc::new(Mutex::new(held));
        let paths = ["/share/a.pdf", "/disk/b.pdf", "/disk/c.pdf"].map(PathBuf::from);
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

    #[test]
    fn a_path_that_was_no_unicode_is_not_taken_for_gone() {
        let paths = vec![PathBuf::from("/disk/\u{fffd}.pdf"), "/disk/a.pdf".into()];
        assert_eq!(
            gone(paths, Duration::from_secs(30), |_| true),
            [false, true]
        );
    }
}
