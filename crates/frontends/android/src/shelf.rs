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
/// The small image for the list, which the app draws.
const COVER: &str = "cover.webp";

/// What the folders of copies that aren't complete start with, and of
/// documents that are being removed.
const BEGUN: &str = "new-";
const REMOVED: &str = "old-";

/// Keys in the file about a document.
const FROM_OTHER_APP: &str = "from-other-app";
const PASSED_OVER: &str = "passed-over";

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
    /// Whether another app sent it, and the reader hasn't kept it since.
    pub from_other_app: bool,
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
        let (hash, size) = contents(begun)?;

        let _changing = self.lock();
        if let Some(same) = self.with_hash(&hash) {
            self.give_up(begun);
            // The reader wants it now. It is there, whatever becomes of this.
            let _ = self.change(&same, |about| {
                about.insert("last-read".into(), whole(now));
                if !origin.from_other_app {
                    about.insert(FROM_OTHER_APP.into(), false.into());
                    set_origin(about, origin);
                }
            });
            return Ok(same);
        }
        let title = title.filter(|title| !title.trim().is_empty());
        let mut about = Table::new();
        for (key, value) in [("title", title), ("name", origin.name.clone())] {
            if let Some(value) = value {
                about.insert(key.into(), value.into());
            }
        }
        about.insert("hash".into(), hash.into());
        about.insert(FROM_OTHER_APP.into(), origin.from_other_app.into());
        for (key, value) in [("size", size), ("added", now), ("last-read", now)] {
            about.insert(key.into(), whole(value));
        }
        set_origin(&mut about, origin);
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
                let whole = |key| number_in(&about, key).unwrap_or(0);
                Entry {
                    title: text("title").or(text("name")).unwrap_or_default().into(),
                    bytes: whole("size"),
                    last_read: whole("last-read"),
                    progress: (about.get("progress").and_then(Value::as_float))
                        .filter(|progress| (0.0..=1.0).contains(progress))
                        .map(|progress| progress as f32),
                    from_other_app: (about.get(FROM_OTHER_APP))
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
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

    /// Changes what is known about a document.
    fn change(&self, id: &str, change: impl FnOnce(&mut Table)) -> Result<(), String> {
        let folder = self.folder(id)?;
        let mut about = read(&folder)?;
        change(&mut about);
        write(&folder, &about)
    }

    /// Remembers that the document was opened.
    pub fn read_now(&self, id: &str, now: u64) -> Result<(), String> {
        let _changing = self.lock();
        self.change(id, |about| {
            about.insert("last-read".into(), whole(now));
        })
    }

    /// Moves a document from another app to the others.
    pub fn keep(&self, id: &str) -> Result<(), String> {
        let _changing = self.lock();
        self.change(id, |about| {
            about.insert(FROM_OTHER_APP.into(), false.into());
        })
    }

    /// The link to the file that a document was copied from, and the date of
    /// the last version that is known: the copy, or one the reader passed
    /// over. `None` if either is missing.
    pub fn original(&self, id: &str) -> Option<(String, u64)> {
        let about = read(&self.folder(id).ok()?).ok()?;
        let changed = number_in(&about, "file-changed")?;
        let passed = number_in(&about, PASSED_OVER).unwrap_or(0);
        let link = about.get("link")?.as_str()?;
        Some((link.to_owned(), changed.max(passed)))
    }

    /// The reader doesn't want the version of the file from `changed`.
    pub fn pass_over(&self, id: &str, changed: u64) -> Result<(), String> {
        let _changing = self.lock();
        self.change(id, |about| {
            about.insert(PASSED_OVER.into(), whole(changed));
        })
    }

    /// Puts a complete copy, of the file as it is since `changed`, in the
    /// place of the one that `id` has. Gives whether that is another
    /// document. The place and all else the reader did stays.
    pub fn replace(&self, id: &str, begun: &Path, changed: u64) -> Result<bool, String> {
        self.begun_id(begun).ok_or("not a new copy")?;
        let (hash, size) = contents(begun)?;
        let _changing = self.lock();
        let folder = self.folder(id)?;
        let mut about = read(&folder)?;
        let new = about.get("hash").and_then(Value::as_str) != Some(&hash);
        about.insert("hash".into(), hash.into());
        about.insert("size".into(), whole(size));
        about.insert("file-changed".into(), whole(changed));
        // Before the rest, as there may be no room for it.
        let noted = prepare(&folder, &about)?;
        if new {
            // Cut short after this, the file is still newer than the date
            // that is known, and is offered again.
            fs::rename(begun.join(COPY), folder.join(COPY)).map_err(text)?;
            // The list does without one.
            let cover = folder.join(COVER);
            if fs::rename(begun.join(COVER), &cover).is_err() {
                let _ = fs::remove_file(cover);
            }
        }
        self.give_up(begun);
        fs::rename(noted, folder.join(ABOUT)).map_err(text)?;
        Ok(new)
    }

    /// Saves where the reader is, as text from
    /// [`Book::place_at`](crate::Book::place_at), and how far that is, from
    /// 0 to 1.
    pub fn set_place(&self, id: &str, place: &str, progress: f32) -> Result<(), String> {
        let _changing = self.lock();
        let progress = match progress.is_nan() {
            true => 0.0,
            false => f64::from(progress).clamp(0.0, 1.0),
        };
        self.change(id, |about| {
            about.insert("place".into(), place.into());
            about.insert("progress".into(), progress.into());
        })
    }

    /// The place that was saved last.
    pub fn place(&self, id: &str) -> Option<String> {
        let about = read(&self.folder(id).ok()?).ok()?;
        about.get("place")?.as_str().map(str::to_owned)
    }

    /// Saves whether the reader turns the pages or scrolls.
    pub fn set_turning(&self, id: &str, turning: bool) -> Result<(), String> {
        let _changing = self.lock();
        self.change(id, |about| {
            about.insert("turning".into(), turning.into());
        })
    }

    /// What the reader chose, if they did.
    pub fn turning(&self, id: &str) -> Option<bool> {
        let about = read(&self.folder(id).ok()?).ok()?;
        about.get("turning")?.as_bool()
    }

    /// Saves how the document is read on a screen on its side. The app has
    /// the words for it.
    pub fn set_on_its_side(&self, id: &str, way: &str) -> Result<(), String> {
        let _changing = self.lock();
        self.change(id, |about| {
            about.insert("on-its-side".into(), way.into());
        })
    }

    /// What the reader chose for a screen on its side, if they did.
    pub fn on_its_side(&self, id: &str) -> Option<String> {
        let about = read(&self.folder(id).ok()?).ok()?;
        about.get("on-its-side")?.as_str().map(str::to_owned)
    }

    /// Saves whether the first page has no other beside it.
    pub fn set_first_alone(&self, id: &str, alone: bool) -> Result<(), String> {
        let _changing = self.lock();
        self.change(id, |about| {
            about.insert("first-page-alone".into(), alone.into());
        })
    }

    /// What the reader chose, if they did.
    pub fn first_alone(&self, id: &str) -> Option<bool> {
        let about = read(&self.folder(id).ok()?).ok()?;
        about.get("first-page-alone")?.as_bool()
    }

    /// Saves the zoom on a screen that is upright, and on one on its side,
    /// for one page and for two.
    pub fn set_zooms(
        &self,
        id: &str,
        upright: f32,
        on_its_side: f32,
        two_pages: f32,
    ) -> Result<(), String> {
        let _changing = self.lock();
        self.change(id, |about| {
            about.insert("zoom-upright".into(), f64::from(upright).into());
            about.insert("zoom-on-its-side".into(), f64::from(on_its_side).into());
            about.insert("zoom-two-pages".into(), f64::from(two_pages).into());
        })
    }

    /// The zooms that were saved last. `None` if one is missing or damaged.
    /// Only that for two pages may be, and is 1 then: it came later.
    pub fn zooms(&self, id: &str) -> Option<[f32; 3]> {
        let about = read(&self.folder(id).ok()?).ok()?;
        let zoom = |name| {
            let zoom = about.get(name)?.as_float()? as f32;
            zoom.is_finite().then_some(zoom)
        };
        Some([
            zoom("zoom-upright")?,
            zoom("zoom-on-its-side")?,
            zoom("zoom-two-pages").unwrap_or(1.0),
        ])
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

/// The hash and the size of the copy in the folder `begun`.
fn contents(begun: &Path) -> Result<(String, u64), String> {
    let copy = begun.join(COPY);
    // Else a power cut could leave a listed document without its contents.
    File::open(&copy)
        .and_then(|file| file.sync_all())
        .map_err(text)?;
    let bytes = map(&copy)?;
    let hash = DocKey::new(bytes.as_ref(), &copy).hex();
    Ok((hash, bytes.as_ref().len() as u64))
}

/// Where the file is that the copy was made from, and its date.
fn set_origin(about: &mut Table, origin: Origin) {
    // That was about another file.
    about.remove(PASSED_OVER);
    let link = origin.link.map(Value::String);
    for (key, value) in [("link", link), ("file-changed", origin.changed.map(whole))] {
        match value {
            Some(value) => about.insert(key.into(), value),
            None => about.remove(key),
        };
    }
}

fn number_in(about: &Table, key: &str) -> Option<u64> {
    about.get(key)?.as_integer()?.try_into().ok()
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
    fs::rename(prepare(folder, about)?, folder.join(ABOUT)).map_err(text)
}

/// Puts the new file on disk, beside the old one.
fn prepare(folder: &Path, about: &Table) -> Result<PathBuf, String> {
    let new = folder.join("about.new");
    let mut file = File::create(&new).map_err(text)?;
    file.write_all(about.to_string().as_bytes()).map_err(text)?;
    file.sync_all().map_err(text)?;
    Ok(new)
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
            from_other_app: false,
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
    fn the_zoom_is_remembered_for_an_upright_screen_and_one_on_its_side() {
        let (_dir, shelf) = shelf();
        let first = add(&shelf, "first", 1);
        let second = add(&shelf, "second", 2);
        assert_eq!(shelf.zooms(&first), None);
        shelf.set_zooms(&first, 0.75, 0.0, 1.5).unwrap();
        shelf.set_place(&first, "4 0", 0.5).unwrap();
        let again = Shelf::at(&shelf.dir).unwrap();
        assert_eq!(again.zooms(&first), Some([0.75, 0.0, 1.5]));
        assert_eq!(again.zooms(&second), None);
        // The file may have been damaged since.
        let about = shelf.folder(&first).unwrap().join(ABOUT);
        let text = fs::read_to_string(&about).unwrap();
        fs::write(&about, text.replace("1.5", "nan")).unwrap();
        assert_eq!(shelf.zooms(&first), Some([0.75, 0.0, 1.0]));
        // From before there were two pages.
        fs::write(&about, text.replace("zoom-two-pages", "other")).unwrap();
        assert_eq!(shelf.zooms(&first), Some([0.75, 0.0, 1.0]));
        fs::write(&about, text.replace("0.75", "nan")).unwrap();
        assert_eq!(shelf.zooms(&first), None);
        shelf.remove(&first).unwrap();
        assert!(shelf.set_zooms(&first, 1.0, 1.0, 1.0).is_err());
    }

    #[test]
    fn how_a_document_is_read_on_its_side_is_remembered() {
        let (_dir, shelf) = shelf();
        let first = add(&shelf, "first", 1);
        let second = add(&shelf, "second", 2);
        assert_eq!(shelf.on_its_side(&first), None);
        assert_eq!(shelf.first_alone(&first), None);
        shelf.set_on_its_side(&first, "two-pages").unwrap();
        shelf.set_first_alone(&first, false).unwrap();
        let again = Shelf::at(&shelf.dir).unwrap();
        assert_eq!(again.on_its_side(&first).as_deref(), Some("two-pages"));
        assert_eq!(again.first_alone(&first), Some(false));
        assert_eq!(again.turning(&first), None);
        assert_eq!(again.on_its_side(&second), None);
        assert_eq!(again.first_alone(&second), None);
        shelf.remove(&first).unwrap();
        assert!(shelf.set_on_its_side(&first, "turn").is_err());
        assert!(shelf.set_first_alone(&first, true).is_err());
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
    fn from(link: &str, from_other_app: bool, changed: u64) -> Origin {
        Origin {
            name: Some("a.md".into()),
            link: Some(link.into()),
            changed: Some(changed),
            from_other_app,
        }
    }

    fn add_from(shelf: &Shelf, contents: &str, origin: Origin, now: u64) -> String {
        let begun = begin(shelf, contents, now);
        shelf.finish(&begun, None, origin, now).unwrap()
    }

    fn is_from_other_app(shelf: &Shelf) -> bool {
        shelf.entries()[0].from_other_app
    }

    #[test]
    fn a_document_from_another_app_can_be_moved_to_the_others() {
        let (_dir, shelf) = shelf();
        let id = add_from(&shelf, "a", from("mail", true, 1), 1);
        assert!(is_from_other_app(&shelf));
        shelf.keep(&id).unwrap();
        assert!(!is_from_other_app(&shelf));
        assert!(shelf.keep("7").is_err());
    }

    #[test]
    fn a_document_that_is_sent_again_stays_where_it_is() {
        let (_dir, shelf) = shelf();
        let id = add_from(&shelf, "a", from("picked", false, 1), 1);
        assert_eq!(add_from(&shelf, "a", from("mail", true, 2), 2), id);
        assert!(!is_from_other_app(&shelf));
        assert_eq!(shelf.original(&id), Some(("picked".into(), 1)));
    }

    #[test]
    fn a_document_that_the_reader_adds_leaves_the_group_of_other_apps() {
        let (_dir, shelf) = shelf();
        let id = add_from(&shelf, "a", from("mail", true, 1), 1);
        assert_eq!(add_from(&shelf, "a", from("picked", false, 2), 2), id);
        assert!(!is_from_other_app(&shelf));
        // This link is one that Android keeps.
        assert_eq!(shelf.original(&id), Some(("picked".into(), 2)));
    }

    #[test]
    fn a_document_without_a_link_or_a_date_has_no_original() {
        let (_dir, shelf) = shelf();
        let id = add(&shelf, "a", 1);
        assert_eq!(shelf.original(&id), None);
        let origin = Origin {
            changed: None,
            ..from("mail", true, 0)
        };
        let id = add_from(&shelf, "b", origin, 2);
        assert_eq!(shelf.original(&id), None);
        assert_eq!(shelf.original("7"), None);
    }

    #[test]
    fn a_new_version_takes_the_place_of_the_old_one() {
        let (_dir, shelf) = shelf();
        let id = add_from(&shelf, "old", from("picked", false, 1), 1);
        let folder = shelf.folder(&id).unwrap();
        fs::write(folder.join(COVER), "old").unwrap();
        shelf.set_place(&id, "3 4", 0.5).unwrap();
        shelf.set_turning(&id, true).unwrap();
        let begun = begin(&shelf, "the new one", 2);
        fs::write(begun.join(COVER), "new").unwrap();
        assert_eq!(shelf.replace(&id, &begun, 9), Ok(true));
        assert_eq!(shelf.folder(&id).unwrap(), folder);
        let text = |name| fs::read_to_string(folder.join(name)).unwrap();
        assert_eq!(
            (text(COPY), text(COVER)),
            ("the new one".into(), "new".into())
        );
        let entry = shelf.entries().remove(0);
        assert_eq!((entry.bytes, entry.last_read), (11, 1));
        assert_eq!(entry.progress, Some(0.5));
        assert_eq!(shelf.place(&id).as_deref(), Some("3 4"));
        assert_eq!(shelf.turning(&id), Some(true));
        assert_eq!(shelf.original(&id), Some(("picked".into(), 9)));
        assert_eq!(folders(&shelf), 1);
        // It is known by its new contents.
        assert_eq!(add(&shelf, "the new one", 3), id);
        assert_ne!(add(&shelf, "old", 4), id);
    }

    #[test]
    fn a_new_version_without_a_cover_has_none() {
        let (_dir, shelf) = shelf();
        let id = add_from(&shelf, "old", from("picked", false, 1), 1);
        let cover = shelf.folder(&id).unwrap().join(COVER);
        fs::write(&cover, "old").unwrap();
        let begun = begin(&shelf, "new", 2);
        shelf.replace(&id, &begun, 9).unwrap();
        assert!(!cover.exists());
    }

    #[test]
    fn a_file_that_only_has_a_new_date_is_no_new_version() {
        let (_dir, shelf) = shelf();
        let id = add_from(&shelf, "same", from("picked", false, 1), 1);
        let begun = begin(&shelf, "same", 2);
        assert_eq!(shelf.replace(&id, &begun, 9), Ok(false));
        assert_eq!(shelf.original(&id), Some(("picked".into(), 9)));
        assert_eq!(folders(&shelf), 1);
    }

    #[test]
    fn a_new_version_that_is_not_there_changes_nothing() {
        let (_dir, shelf) = shelf();
        let id = add_from(&shelf, "old", from("picked", false, 1), 1);
        let begun = shelf.begin(2).unwrap();
        assert!(shelf.replace(&id, &begun, 9).is_err());
        let copy = shelf.folder(&id).unwrap().join(COPY);
        assert_eq!(fs::read_to_string(copy).unwrap(), "old");
        assert_eq!(shelf.original(&id), Some(("picked".into(), 1)));
        // Nor does one for a document that was removed meanwhile.
        shelf.remove(&id).unwrap();
        let begun = begin(&shelf, "new", 3);
        assert!(shelf.replace(&id, &begun, 9).is_err());
        assert!(shelf.entries().is_empty());
    }

    #[test]
    fn a_new_version_is_not_put_in_place_if_it_cannot_be_noted() {
        let (_dir, shelf) = shelf();
        let id = add_from(&shelf, "old", from("picked", false, 1), 1);
        // As on a full device: the file about the document can't be written.
        let folder = shelf.folder(&id).unwrap();
        fs::create_dir(folder.join("about.new")).unwrap();
        let begun = begin(&shelf, "new", 2);
        assert!(shelf.replace(&id, &begun, 9).is_err());
        assert_eq!(fs::read_to_string(folder.join(COPY)).unwrap(), "old");
    }

    #[test]
    fn a_choice_about_one_file_does_not_count_for_another() {
        let (_dir, shelf) = shelf();
        let id = add_from(&shelf, "a", from("picked", false, 5), 1);
        shelf.pass_over(&id, 9).unwrap();
        assert_eq!(add_from(&shelf, "a", from("other", false, 6), 2), id);
        assert_eq!(shelf.original(&id), Some(("other".into(), 6)));
    }

    #[test]
    fn a_version_the_reader_passed_over_counts_as_known() {
        let (_dir, shelf) = shelf();
        let id = add_from(&shelf, "old", from("picked", false, 5), 1);
        shelf.pass_over(&id, 9).unwrap();
        assert_eq!(shelf.original(&id), Some(("picked".into(), 9)));
        let about = read(&shelf.folder(&id).unwrap()).unwrap();
        let date = about.get("file-changed").and_then(Value::as_integer);
        assert_eq!(date, Some(5), "the copy is still from then");
    }
}
