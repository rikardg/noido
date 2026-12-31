//! What a document's state file is called: `<document>-<id>.toml`. The id,
//! the start of the hash of its path, says whose it is; the document's name
//! before it is for people.
//!
//! Files from before #462 have an id of the contents, or all of their hash
//! and nothing else. They are found by what is in them.

use std::cmp::Reverse;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::STATE_SUFFIX;

/// How much of the hash's hex is in the name: 64 bits.
pub(crate) const ID_LEN: usize = 16;
/// What the name of a state file that is kept as it was goes on with.
pub(crate) const DAMAGED: &str = ".damaged";
/// How many characters of the document's name are.
const NAME_LEN: usize = 40;

/// What stands for a document's state file, whatever that is called and
/// whether or not there is one. The path in it is not that of the file.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct StateId(PathBuf);

impl StateId {
    /// For the document at `path`, whose file is in the directory `docs`.
    pub(crate) fn new(docs: &Path, path: &Path) -> Self {
        Self::named(docs, &id_of(path))
    }

    fn named(docs: &Path, id: &str) -> Self {
        Self(docs.join(format!("{id}{STATE_SUFFIX}")))
    }

    /// The one in `path`, a file name with an id only and its directory.
    #[cfg(test)]
    pub(crate) fn at(path: PathBuf) -> Self {
        Self(path)
    }

    /// The directory its file is in.
    pub(crate) fn docs(&self) -> &Path {
        self.0.parent().unwrap_or(&self.0)
    }
}

/// The hex that begins the hash of `path`, a canonical one. Of all its
/// bytes: names that aren't Unicode are told apart. macOS may give the same
/// name composed or not, so there it is composed first.
fn id_of(path: &Path) -> String {
    let composed = (cfg!(target_os = "macos").then(|| path.to_str()).flatten())
        .map(|path| path.nfc().collect::<String>());
    let bytes = match &composed {
        Some(path) => path.as_bytes(),
        None => path.as_os_str().as_encoded_bytes(),
    };
    blake3::hash(bytes).to_hex()[..ID_LEN].to_owned()
}

/// Whether `stored`, the path in an entry, is `path`.
pub(crate) fn is_path(stored: &str, path: &Path) -> bool {
    let path = path.to_string_lossy();
    stored == path || cfg!(target_os = "macos") && stored.nfc().eq(path.nfc())
}

/// The file name for the state of the document at `path`.
pub(crate) fn file_name(path: &Path) -> String {
    let document = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut name = String::new();
    // Whether a mark that comes next is that of a letter.
    let mut in_letter = false;
    // Composed first: macOS may give an "ö" as an "o" and a mark.
    for c in document.nfc() {
        in_letter = c.is_alphabetic() || in_letter && is_combining_mark(c);
        if in_letter || c.is_alphanumeric() {
            name.push(c);
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    let name: String = name.chars().take(NAME_LEN).collect();
    with_id(name.trim_end_matches('-'), &id_of(path))
}

fn with_id(document: &str, id: &str) -> String {
    match document {
        "" => format!("{id}{STATE_SUFFIX}"),
        document => format!("{document}-{id}{STATE_SUFFIX}"),
    }
}

/// The name that what is in `file`, `bytes`, is kept under when another
/// document takes its path: with an id of its own.
pub(crate) fn aside(file: &Path, bytes: &[u8]) -> PathBuf {
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let document = stem.rsplit_once('-').map_or("", |(document, _)| document);
    file.with_file_name(with_id(document, &blake3::hash(bytes).to_hex()[..ID_LEN]))
}

/// The hash in the state file name `name`: its start, or all of it in the
/// oldest names. `None` for any other file.
fn parse(name: &str) -> Option<&str> {
    let stem = name.strip_suffix(STATE_SUFFIX)?;
    let is_hex = |text: &str| text.bytes().all(|b| b.is_ascii_hexdigit());
    if stem.len() == blake3::OUT_LEN * 2 && is_hex(stem) {
        return Some(stem);
    }
    let id = stem.rsplit('-').next()?;
    (id.len() == ID_LEN && is_hex(id)).then_some(id)
}

/// A state file.
pub(crate) struct Found {
    /// Its document's.
    pub(crate) id: StateId,
    pub(crate) file: PathBuf,
    /// The hash in its name, as far as it is there: that of the path, or of
    /// the contents in a name from before.
    pub(crate) hash: String,
    pub(crate) modified: SystemTime,
}

/// The state files in `docs`, the newest first; none if it can't be listed.
pub(crate) fn all(docs: &Path) -> Vec<Found> {
    let mut files = list(docs, |_| true).unwrap_or_default();
    files.sort_by_key(|found| Reverse(found.modified));
    files
}

/// [`all`] in no order, or why they can't be listed.
pub(crate) fn listed(docs: &Path) -> io::Result<Vec<Found>> {
    list(docs, |_| true)
}

/// The copies of the file of `id` that were kept because it was damaged:
/// `<file>.damaged`, `<file>.damaged.2` and on.
pub(crate) fn damaged(id: &StateId) -> io::Result<Vec<PathBuf>> {
    let mut copies = vec![];
    for entry in fs::read_dir(id.docs())? {
        let entry = entry?;
        let name = entry.file_name();
        let of = (name.to_str())
            .and_then(|name| name.split_once(DAMAGED))
            .and_then(|(file, _)| parse(file));
        if of.is_some_and(|hash| StateId::named(id.docs(), &hash[..ID_LEN]) == *id) {
            copies.push(entry.path());
        }
    }
    Ok(copies)
}

/// The file of the document that `id` stands for: the newest, should
/// something else than noido have put several there. An error means that
/// there may be one.
pub(crate) fn find(id: &StateId) -> io::Result<Option<Found>> {
    let files = list(id.docs(), |found| found == id)?;
    Ok(files
        .into_iter()
        .max_by(|a, b| (a.modified, &a.file).cmp(&(b.modified, &b.file))))
}

fn list(docs: &Path, wanted: impl Fn(&StateId) -> bool) -> io::Result<Vec<Found>> {
    let dir = match fs::read_dir(docs) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        dir => dir?,
    };
    of_entries(docs, dir, wanted)
}

/// The state files that are `wanted` of the `entries` in `docs`. An error for
/// one is one for all: it may be of the file that is looked for.
fn of_entries(
    docs: &Path,
    entries: impl Iterator<Item = io::Result<fs::DirEntry>>,
    wanted: impl Fn(&StateId) -> bool,
) -> io::Result<Vec<Found>> {
    let mut files = vec![];
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(hash) = name.to_str().and_then(parse) else {
            continue;
        };
        let id = StateId::named(docs, &hash[..ID_LEN]);
        if wanted(&id) {
            let modified = entry.metadata().and_then(|file| file.modified());
            files.push(Found {
                id,
                file: entry.path(),
                hash: hash.to_owned(),
                modified: modified.unwrap_or(SystemTime::UNIX_EPOCH),
            });
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io;

    use tempfile::TempDir;

    use super::of_entries;

    /// The one that can't be read may be the document's, and to go by the
    /// others would replace it unkept, or start the document afresh.
    #[test]
    fn an_entry_that_cannot_be_read_is_not_passed_over() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("a-0123456789abcdef.toml"), "").unwrap();
        let entries = || fs::read_dir(dir.path()).unwrap();
        let found = of_entries(dir.path(), entries(), |_| true);
        assert_eq!(found.unwrap().len(), 1);
        let failing = entries().chain([Err(io::Error::other("a bad sector"))]);
        assert!(of_entries(dir.path(), failing, |_| true).is_err());
    }
}
