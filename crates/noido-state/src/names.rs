//! What a document's state file is called: `<document>-<id>.toml`. The id,
//! the start of the hash, says whose it is; the document's name before it
//! is for people, and may be an old one.

use std::cmp::Reverse;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::{DocKey, STATE_SUFFIX};

/// How much of the hash's hex is in the name: 64 bits.
const ID_LEN: usize = 16;
/// How many characters of the document's name are.
const NAME_LEN: usize = 40;

/// What stands for a document's state file, whatever that is called and
/// whether or not there is one. The path in it is not that of the file.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct StateId(PathBuf);

impl StateId {
    /// For the document `key`, whose file is in the directory `docs`.
    pub(crate) fn new(docs: &Path, key: &DocKey) -> Self {
        Self::named(docs, &key.hex()[..ID_LEN])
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
    fn docs(&self) -> &Path {
        self.0.parent().unwrap_or(&self.0)
    }

    /// Whether it stands for the file of the document with the hash `hex`.
    pub(crate) fn is_of(&self, hex: &str) -> bool {
        let name = self.0.file_name().and_then(|name| name.to_str());
        let own = name.and_then(|name| name.strip_suffix(STATE_SUFFIX));
        own.is_some() && own == hex.get(..ID_LEN)
    }
}

/// The file name for the state of the document `key`.
pub(crate) fn file_name(key: &DocKey) -> String {
    let document = key.path.file_stem().unwrap_or_default().to_string_lossy();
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
    match name.trim_end_matches('-') {
        "" => id_name(key),
        name => format!("{name}-{}", id_name(key)),
    }
}

/// The file name with the id only.
fn id_name(key: &DocKey) -> String {
    format!("{}{STATE_SUFFIX}", &key.hex()[..ID_LEN])
}

/// The id in the state file name `name`, and whether it is an old name: all
/// of the hash and nothing else. `None` for any other file.
fn parse(name: &str) -> Option<(&str, bool)> {
    let stem = name.strip_suffix(STATE_SUFFIX)?;
    let is_hex = |text: &str| text.bytes().all(|b| b.is_ascii_hexdigit());
    if stem.len() == blake3::OUT_LEN * 2 && is_hex(stem) {
        return Some((&stem[..ID_LEN], true));
    }
    let id = stem.rsplit('-').next()?;
    (id.len() == ID_LEN && is_hex(id)).then_some((id, false))
}

/// A state file.
pub(crate) struct Found {
    /// Its document's.
    pub(crate) id: StateId,
    pub(crate) file: PathBuf,
    /// Has a new name. Such a file goes before one with an old name: an
    /// older noido used alongside writes those, starting afresh, and they
    /// must not hide the notes in the new.
    pub(crate) new: bool,
    pub(crate) modified: SystemTime,
}

/// The state files in `docs`, the newest first; none if it can't be listed.
pub(crate) fn all(docs: &Path) -> Vec<Found> {
    let mut files = list(docs, |_| true).unwrap_or_default();
    files.sort_by_key(|found| Reverse(found.modified));
    files
}

/// The files of the document that `id` stands for, the one to use last. An
/// error means that there may be some.
pub(crate) fn of(id: &StateId) -> io::Result<Vec<Found>> {
    let mut files = list(id.docs(), |found| found == id)?;
    files.sort_by(|a, b| (a.new, a.modified, &a.file).cmp(&(b.new, b.modified, &b.file)));
    Ok(files)
}

/// The file to use of [`of`]'s, if there is one.
pub(crate) fn find(id: &StateId) -> io::Result<Option<Found>> {
    Ok(of(id)?.pop())
}

/// The file of the document that `id` stands for, unless there are several.
pub(crate) fn only(id: &StateId) -> io::Result<Option<PathBuf>> {
    Ok(match &of(id)?[..] {
        [only] => Some(only.file.clone()),
        _ => None,
    })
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
        let Some((id, old)) = name.to_str().and_then(parse) else {
            continue;
        };
        let id = StateId::named(docs, id);
        if wanted(&id) {
            let modified = entry.metadata().and_then(|file| file.modified());
            files.push(Found {
                id,
                file: entry.path(),
                new: !old,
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
