//! The documents that are kept in the app: a folder for each, with the copy
//! and what is known about it.

use std::cmp::Reverse;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use noido_state::DocKey;
use toml::{Table, Value};

use crate::book::map;

/// The copy of the document. Its path never changes: notes will be found by
/// it.
const COPY: &str = "document";
const ABOUT: &str = "about.toml";

/// What the folders of copies that aren't complete start with, and of
/// documents that are being removed.
const BEGUN: &str = "new-";
const REMOVED: &str = "old-";

/// Where a document came from.
#[derive(Clone, Debug, Default)]
pub struct Origin {
    pub name: Option<String>,
    pub link: Option<String>,
    /// When the file was last changed, in milliseconds since 1970.
    pub changed: Option<u64>,
    pub from_other_app: bool,
}

/// A document in the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub bytes: u64,
    /// In milliseconds since 1970. When it was added, until it is read.
    pub last_read: u64,
    /// How far the reader has come, from 0 to 1. `None` before the first
    /// place is saved.
    pub progress: Option<f32>,
}

pub struct Shelf {
    dir: PathBuf,
    /// The last id that was given out. Held during each change, so that the
    /// same contents can't be added twice at once.
    last: Mutex<u64>,
}

impl Shelf {
    /// The shelf in `dir`, without what is left of copies that were cut
    /// short. Only one may be in use for a folder.
    pub fn at(dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(dir).map_err(text)?;
        let mut last = 0;
        for name in names(dir) {
            if name.starts_with(BEGUN) || name.starts_with(REMOVED) {
                // It isn't listed, so it is tried again the next time.
                let _ = fs::remove_dir_all(dir.join(name));
            } else if let Some(id) = number(&name) {
                last = last.max(id);
            }
        }
        Ok(Self {
            dir: dir.into(),
            last: Mutex::new(last),
        })
    }

    fn lock(&self) -> MutexGuard<'_, u64> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A new folder for a copy, which goes in it as `document`. It isn't
    /// listed before [`finish`](Self::finish).
    pub fn begin(&self, now: u64) -> Result<PathBuf, String> {
        let mut last = self.lock();
        // The time, so that the id of a removed document doesn't come back.
        *last = now.max(*last + 1);
        let folder = self.dir.join(format!("{BEGUN}{last}"));
        fs::create_dir(&folder).map_err(text)?;
        Ok(folder)
    }

    /// Puts a complete copy on the shelf. If a document has the same
    /// contents already, that one is given, as if it was read, and the copy
    /// goes.
    pub fn finish(
        &self,
        begun: &Path,
        title: Option<String>,
        origin: Origin,
        now: u64,
    ) -> Result<String, String> {
        let id = self.begun_id(begun).ok_or("not a new copy")?;
        let copy = begun.join(COPY);
        // Else a power cut could leave a listed document without its contents.
        File::open(&copy)
            .and_then(|file| file.sync_all())
            .map_err(text)?;
        let bytes = map(&copy)?;
        let hash = DocKey::new(bytes.as_ref(), &copy).hex();
        let size = bytes.as_ref().len() as u64;
        drop(bytes);

        let _changing = self.lock();
        if let Some(same) = self.with_hash(&hash) {
            self.give_up(begun);
            // The reader wants it now. It is there, whatever becomes of this.
            let _ = self.set_read(&same, now);
            return Ok(same);
        }
        let title = title.filter(|title| !title.trim().is_empty());
        let mut about = Table::new();
        let texts = [
            ("title", title),
            ("name", origin.name),
            ("link", origin.link),
            ("hash", Some(hash)),
        ];
        for (key, value) in texts {
            if let Some(value) = value {
                about.insert(key.into(), Value::String(value));
            }
        }
        about.insert("from-other-app".into(), origin.from_other_app.into());
        let numbers = [
            ("size", Some(size)),
            ("file-changed", origin.changed),
            ("added", Some(now)),
            ("last-read", Some(now)),
        ];
        for (key, value) in numbers {
            if let Some(value) = value {
                about.insert(key.into(), whole(value));
            }
        }
        write(begun, &about)?;
        // With all that is in it, so the list never has half a document.
        fs::rename(begun, self.dir.join(&id)).map_err(text)?;
        Ok(id)
    }

    /// Drops a copy that isn't wanted any more.
    pub fn give_up(&self, begun: &Path) {
        if self.begun_id(begun).is_some() {
            // What is left goes when the app starts the next time.
            let _ = fs::remove_dir_all(begun);
        }
    }

    /// The id that the copy in the folder `begun` will have.
    fn begun_id(&self, begun: &Path) -> Option<String> {
        let id = begun.file_name()?.to_str()?.strip_prefix(BEGUN)?;
        (begun.parent() == Some(&self.dir) && number(id).is_some()).then(|| id.into())
    }

    fn with_hash(&self, hash: &str) -> Option<String> {
        self.abouts()
            .find(|(_, about)| about.get("hash").and_then(Value::as_str) == Some(hash))
            .map(|(id, _)| id)
    }

    /// What is known about each document. One that can't be read is left
    /// out, and left alone.
    fn abouts(&self) -> impl Iterator<Item = (String, Table)> {
        names(&self.dir)
            .into_iter()
            .filter(|name| number(name).is_some())
            .filter_map(|id| {
                let about = read(&self.dir.join(&id)).ok()?;
                Some((id, about))
            })
    }

    /// The last read first.
    pub fn entries(&self) -> Vec<Entry> {
        let mut entries: Vec<_> = self
            .abouts()
            .map(|(id, about)| {
                let text = |key| about.get(key).and_then(Value::as_str);
                let whole = |key| {
                    let value = about.get(key).and_then(Value::as_integer);
                    value.and_then(|value| value.try_into().ok()).unwrap_or(0)
                };
                Entry {
                    title: text("title").or(text("name")).unwrap_or_default().into(),
                    bytes: whole("size"),
                    last_read: whole("last-read"),
                    progress: (about.get("progress").and_then(Value::as_float))
                        .filter(|progress| (0.0..=1.0).contains(progress))
                        .map(|progress| progress as f32),
                    id,
                }
            })
            .collect();
        entries.sort_by_key(|entry| Reverse((entry.last_read, number(&entry.id))));
        entries
    }

    /// The folder of a document.
    pub fn folder(&self, id: &str) -> Result<PathBuf, String> {
        let folder = self.dir.join(id);
        match number(id).is_some() && folder.is_dir() {
            true => Ok(folder),
            false => Err("the document is not in noido any more".into()),
        }
    }

    /// Remembers that the document was opened.
    pub fn read_now(&self, id: &str, now: u64) -> Result<(), String> {
        let _changing = self.lock();
        self.set_read(id, now)
    }

    fn set_read(&self, id: &str, now: u64) -> Result<(), String> {
        let folder = self.folder(id)?;
        let mut about = read(&folder)?;
        about.insert("last-read".into(), whole(now));
        write(&folder, &about)
    }

    /// Saves where the reader is, as text from
    /// [`Book::place_at`](crate::Book::place_at), and how far that is, from
    /// 0 to 1.
    pub fn set_place(&self, id: &str, place: &str, progress: f32) -> Result<(), String> {
        let _changing = self.lock();
        let folder = self.folder(id)?;
        let mut about = read(&folder)?;
        let progress = match progress.is_nan() {
            true => 0.0,
            false => f64::from(progress).clamp(0.0, 1.0),
        };
        about.insert("place".into(), place.into());
        about.insert("progress".into(), progress.into());
        write(&folder, &about)
    }

    /// The place that was saved last.
    pub fn place(&self, id: &str) -> Option<String> {
        let about = read(&self.folder(id).ok()?).ok()?;
        about.get("place")?.as_str().map(str::to_owned)
    }

    /// Saves whether the reader turns the pages or scrolls.
    pub fn set_turning(&self, id: &str, turning: bool) -> Result<(), String> {
        let _changing = self.lock();
        let folder = self.folder(id)?;
        let mut about = read(&folder)?;
        about.insert("turning".into(), turning.into());
        write(&folder, &about)
    }

    /// What the reader chose, if they did.
    pub fn turning(&self, id: &str) -> Option<bool> {
        let about = read(&self.folder(id).ok()?).ok()?;
        about.get("turning")?.as_bool()
    }

    /// Removes the document with all that is known about it.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        let _changing = self.lock();
        let removed = self.dir.join(format!("{REMOVED}{id}"));
        // At once, so that half a document is never listed.
        fs::rename(self.folder(id)?, &removed).map_err(text)?;
        // What is left goes when the app starts the next time.
        let _ = fs::remove_dir_all(removed);
        Ok(())
    }
}

fn text(why: io::Error) -> String {
    match why.kind() {
        // The app says the same when the copy doesn't fit.
        ErrorKind::StorageFull => "there is not enough room on this device".into(),
        _ => why.to_string(),
    }
}

/// The number in an id. Anything else in the folder isn't a document, and
/// never becomes a path.
fn number(id: &str) -> Option<u64> {
    let digits = !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit());
    digits.then(|| id.parse().ok()).flatten()
}

fn whole(value: u64) -> Value {
    Value::Integer(value.try_into().unwrap_or(i64::MAX))
}

fn names(dir: &Path) -> Vec<String> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

fn read(folder: &Path) -> Result<Table, String> {
    let about = fs::read_to_string(folder.join(ABOUT)).map_err(text)?;
    about
        .parse()
        .map_err(|why: toml::de::Error| why.to_string())
}

/// Replaces the file once the new one is on disk.
fn write(folder: &Path, about: &Table) -> Result<(), String> {
    let new = folder.join("about.new");
    let mut file = File::create(&new).map_err(text)?;
    file.write_all(about.to_string().as_bytes()).map_err(text)?;
    file.sync_all().map_err(text)?;
    fs::rename(new, folder.join(ABOUT)).map_err(text)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;

    fn shelf() -> (TempDir, Shelf) {
        let dir = tempfile::tempdir().unwrap();
        let shelf = Shelf::at(&dir.path().join("documents")).unwrap();
        (dir, shelf)
    }

    fn named(name: &str) -> Origin {
        Origin {
            name: Some(name.into()),
            ..Origin::default()
        }
    }

    fn begin(shelf: &Shelf, contents: &str, now: u64) -> PathBuf {
        let begun = shelf.begin(now).unwrap();
        fs::write(begun.join(COPY), contents).unwrap();
        begun
    }

    fn add(shelf: &Shelf, contents: &str, now: u64) -> String {
        let begun = begin(shelf, contents, now);
        shelf.finish(&begun, None, named(contents), now).unwrap()
    }

    fn titles(shelf: &Shelf) -> Vec<String> {
        shelf
            .entries()
            .into_iter()
            .map(|entry| entry.title)
            .collect()
    }

    /// What is in the folder of the shelf, listed or not.
    fn folders(shelf: &Shelf) -> usize {
        fs::read_dir(&shelf.dir).unwrap().count()
    }

    #[test]
    fn a_document_stays_when_the_app_starts_again() {
        let (_dir, shelf) = shelf();
        let begun = begin(&shelf, "words", 5);
        fs::write(begun.join("cover.webp"), "picture").unwrap();
        let title = Some("A Title".to_owned());
        let id = shelf.finish(&begun, title, named("a.md"), 5).unwrap();
        let again = Shelf::at(&shelf.dir).unwrap();
        let entry = Entry {
            id: id.clone(),
            title: "A Title".into(),
            bytes: 5,
            last_read: 5,
            progress: None,
        };
        assert_eq!(again.entries(), [entry]);
        let folder = again.folder(&id).unwrap();
        assert_eq!(fs::read_to_string(folder.join(COPY)).unwrap(), "words");
        assert!(folder.join("cover.webp").exists());
    }

    #[test]
    fn a_document_without_a_title_goes_by_its_file_name() {
        let (_dir, shelf) = shelf();
        for (title, now) in [(None, 1), (Some(" \n".to_owned()), 2)] {
            let begun = begin(&shelf, &now.to_string(), now);
            shelf.finish(&begun, title, named("a.md"), now).unwrap();
        }
        assert_eq!(titles(&shelf), ["a.md", "a.md"]);
    }

    #[test]
    fn the_date_of_the_file_is_kept_if_it_is_known() {
        let (_dir, shelf) = shelf();
        for (changed, now) in [(Some(77), 1), (None, 2)] {
            let begun = begin(&shelf, &now.to_string(), now);
            let origin = Origin {
                changed,
                ..Origin::default()
            };
            let id = shelf.finish(&begun, None, origin, now).unwrap();
            let about = read(&shelf.folder(&id).unwrap()).unwrap();
            let kept = about.get("file-changed").and_then(Value::as_integer);
            assert_eq!(kept, changed.map(|changed| changed as i64));
        }
    }

    #[test]
    fn the_last_read_is_first() {
        let (_dir, shelf) = shelf();
        let first = add(&shelf, "first", 1);
        add(&shelf, "second", 2);
        assert_eq!(titles(&shelf), ["second", "first"]);
        shelf.read_now(&first, 3).unwrap();
        assert_eq!(titles(&shelf), ["first", "second"]);
        let again = Shelf::at(&shelf.dir).unwrap();
        assert_eq!(titles(&again), ["first", "second"]);
    }

    #[test]
    fn a_copy_that_was_cut_short_is_never_listed_and_goes() {
        let (_dir, shelf) = shelf();
        add(&shelf, "whole", 1);
        begin(&shelf, "half", 2);
        assert_eq!(titles(&shelf), ["whole"]);
        let again = Shelf::at(&shelf.dir).unwrap();
        assert_eq!(titles(&again), ["whole"]);
        assert_eq!(folders(&again), 1);
    }

    #[test]
    fn a_copy_that_is_given_up_leaves_nothing() {
        let (_dir, shelf) = shelf();
        let begun = begin(&shelf, "half", 1);
        assert!(begun.exists());
        shelf.give_up(&begun);
        assert_eq!(folders(&shelf), 0);
    }

    #[test]
    fn only_a_copy_that_was_begun_is_given_up() {
        let (_dir, shelf) = shelf();
        let id = add(&shelf, "whole", 1);
        shelf.give_up(&shelf.folder(&id).unwrap());
        assert_eq!(titles(&shelf), ["whole"]);
    }

    #[test]
    fn the_same_contents_are_one_document() {
        let (_dir, shelf) = shelf();
        let id = add(&shelf, "same", 1);
        let begun = begin(&shelf, "same", 2);
        let other = shelf.finish(&begun, None, named("other name"), 2);
        assert_eq!(other.unwrap(), id);
        assert_eq!(titles(&shelf), ["same"]);
        assert_eq!(folders(&shelf), 1);
    }

    #[test]
    fn a_document_that_is_added_again_is_first_in_the_list() {
        let (_dir, shelf) = shelf();
        add(&shelf, "old", 1);
        add(&shelf, "other", 2);
        add(&shelf, "old", 3);
        assert_eq!(titles(&shelf), ["old", "other"]);
    }

    #[test]
    fn a_full_device_is_named_as_such() {
        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
        assert_eq!(text(full), "there is not enough room on this device");
    }

    #[test]
    fn the_same_contents_added_at_once_are_one_document() {
        let (_dir, shelf) = shelf();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| add(&shelf, "same", 1));
            }
        });
        assert_eq!(folders(&shelf), 1);
    }

    #[test]
    fn a_damaged_file_hides_no_other_and_is_left_alone() {
        let (_dir, shelf) = shelf();
        let damaged = add(&shelf, "damaged", 1);
        add(&shelf, "whole", 2);
        let about = shelf.folder(&damaged).unwrap().join(ABOUT);
        fs::write(&about, "title = ").unwrap();
        let again = Shelf::at(&shelf.dir).unwrap();
        assert_eq!(titles(&again), ["whole"]);
        assert!(again.read_now(&damaged, 3).is_err());
        assert_eq!(fs::read_to_string(&about).unwrap(), "title = ");
    }

    #[test]
    fn what_a_later_noido_wrote_is_kept() {
        let (_dir, shelf) = shelf();
        let id = add(&shelf, "words", 1);
        let about = shelf.folder(&id).unwrap().join(ABOUT);
        let text = fs::read_to_string(&about).unwrap();
        fs::write(&about, format!("{text}later = \"new\"\n")).unwrap();
        shelf.read_now(&id, 2).unwrap();
        let text = fs::read_to_string(&about).unwrap();
        assert!(text.contains("later = \"new\""), "{text}");
        assert_eq!(shelf.entries()[0].last_read, 2);
    }

    #[test]
    fn the_place_stays_when_the_app_starts_again() {
        let (_dir, shelf) = shelf();
        let id = add(&shelf, "words", 1);
        assert_eq!(shelf.place(&id), None);
        assert_eq!(shelf.entries()[0].progress, None);
        shelf.set_place(&id, "3 12.5", 0.25).unwrap();
        shelf.set_place(&id, "4 0", 0.5).unwrap();
        let again = Shelf::at(&shelf.dir).unwrap();
        assert_eq!(again.place(&id).as_deref(), Some("4 0"));
        assert_eq!(again.entries()[0].progress, Some(0.5));
    }

    #[test]
    fn the_same_contents_added_again_keep_their_place() {
        let (_dir, shelf) = shelf();
        let id = add(&shelf, "words", 1);
        shelf.set_place(&id, "4 0", 0.5).unwrap();
        add(&shelf, "words", 2);
        assert_eq!(shelf.place(&id).as_deref(), Some("4 0"));
    }

    #[test]
    fn saving_the_place_moves_nothing_in_the_list() {
        let (_dir, shelf) = shelf();
        let first = add(&shelf, "first", 1);
        add(&shelf, "second", 2);
        shelf.set_place(&first, "4 0", 0.5).unwrap();
        assert_eq!(titles(&shelf), ["second", "first"]);
    }

    #[test]
    fn a_removed_document_has_no_place_and_gets_none() {
        let (_dir, shelf) = shelf();
        let id = add(&shelf, "words", 1);
        shelf.remove(&id).unwrap();
        assert!(shelf.set_place(&id, "4 0", 0.5).is_err());
        assert_eq!(shelf.place(&id), None);
        assert_eq!(folders(&shelf), 0);
    }

    #[test]
    fn progress_is_always_between_none_and_all() {
        let (_dir, shelf) = shelf();
        let id = add(&shelf, "words", 1);
        for (given, kept) in [(-1.0, 0.0), (7.0, 1.0), (f32::NAN, 0.0)] {
            shelf.set_place(&id, "4 0", given).unwrap();
            assert_eq!(shelf.entries()[0].progress, Some(kept), "{given}");
        }
        // The file may have been damaged since.
        let about = shelf.folder(&id).unwrap().join(ABOUT);
        let text = fs::read_to_string(&about).unwrap();
        fs::write(&about, text.replace("progress = 0.0", "progress = nan")).unwrap();
        assert_eq!(shelf.entries()[0].progress, None);
    }

    #[test]
    fn turning_or_scrolling_is_remembered_for_each_document() {
        let (_dir, shelf) = shelf();
        let first = add(&shelf, "first", 1);
        let second = add(&shelf, "second", 2);
        assert_eq!(shelf.turning(&first), None);
        shelf.set_turning(&first, true).unwrap();
        shelf.set_turning(&second, true).unwrap();
        shelf.set_turning(&second, false).unwrap();
        shelf.set_place(&first, "4 0", 0.5).unwrap();
        let again = Shelf::at(&shelf.dir).unwrap();
        assert_eq!(again.turning(&first), Some(true));
        assert_eq!(again.turning(&second), Some(false));
        shelf.remove(&first).unwrap();
        assert!(shelf.set_turning(&first, true).is_err());
        assert_eq!(shelf.turning(&first), None);
    }

    #[test]
    fn a_removed_document_is_gone_and_its_id_is_not_used_again() {
        let (_dir, shelf) = shelf();
        add(&shelf, "stays", 1);
        let id = add(&shelf, "goes", 2);
        shelf.remove(&id).unwrap();
        assert_eq!(titles(&shelf), ["stays"]);
        assert_eq!(folders(&shelf), 1);
        assert!(shelf.remove(&id).is_err());
        assert_ne!(add(&shelf, "goes", 3), id);
    }

    #[test]
    fn an_id_never_leads_out_of_the_shelf() {
        let (dir, shelf) = shelf();
        add(&shelf, "stays", 1);
        let outside = dir.path().join("7");
        fs::create_dir(&outside).unwrap();
        for id in ["", ".", "..", "../7", "/", "7/..", "+7", "new-1"] {
            assert!(shelf.folder(id).is_err(), "{id:?}");
            assert!(shelf.remove(id).is_err(), "{id:?}");
        }
        assert!(outside.exists());
        assert_eq!(titles(&shelf), ["stays"]);
    }
}
