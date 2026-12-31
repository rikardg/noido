//! What is left of a document that was forgotten.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use noido_core::Pins;
use tempfile::TempDir;

use crate::{DocKey, DocState, Slot, Store, Unwritten};

/// A passing test never waits for it: it only stops a hang.
const HANG: Duration = Duration::from_secs(30);

/// The document `name` with these contents. There is no such file: each is
/// gone from its path.
fn key(name: &str, contents: &str) -> DocKey {
    DocKey::new(contents.as_bytes(), &path(name))
}

fn path(name: &str) -> PathBuf {
    Path::new("/papers").join(name)
}

fn pinned(page: usize) -> DocState {
    DocState {
        pins: Pins::from_sorted([page]),
        ..DocState::default()
    }
}

/// Saves `name` with a pin on `page`, and closes it.
fn save(store: &Store, name: &str, contents: &str, page: usize) -> Slot {
    let (slot, _) = store.load(key(name, contents));
    store.save(&slot, &pinned(page)).unwrap();
    store.flush();
    slot
}

fn pins(store: &Store, name: &str, contents: &str) -> Option<Pins> {
    store.load(key(name, contents)).1.map(|state| state.pins)
}

fn files(dir: &TempDir) -> Vec<String> {
    let files = fs::read_dir(dir.path().join("docs")).unwrap();
    let mut names: Vec<_> = files
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn store() -> (TempDir, Store) {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    (dir, store)
}

#[test]
fn a_forgotten_document_has_no_notes_when_it_is_added_again() {
    for again in ["a.pdf", "b.pdf"] {
        let (dir, store) = store();
        save(&store, "a.pdf", "one", 3);
        assert_eq!(store.forget(&path("a.pdf"), HANG), Ok(()));
        assert!(files(&dir).is_empty(), "{:?}", files(&dir));
        assert_eq!(pins(&store, again, "one"), None, "{again}");
        // Nor does another start know them.
        assert_eq!(pins(&Store::at(dir.path()), again, "one"), None, "{again}");
    }
}

#[test]
fn a_document_is_forgotten_after_the_saves_that_are_queued() {
    let (dir, store) = store();
    let (slot, _) = store.load(key("a.pdf", "one"));
    store.hold();
    store.save(&slot, &pinned(3)).unwrap();
    drop(slot);
    let forgets = store.clone();
    let forgotten = std::thread::spawn(move || forgets.forget(&path("a.pdf"), HANG));
    store.release();
    assert_eq!(forgotten.join().unwrap(), Ok(()));
    assert!(!dir.path().join("docs").exists() || files(&dir).is_empty());
    assert_eq!(pins(&store, "a.pdf", "one"), None);
}

#[test]
fn a_document_is_forgotten_though_its_entry_cannot_be_read() {
    let (dir, store) = store();
    let slot = save(&store, "a.pdf", "one", 3);
    fs::write(store.state_path(&slot), b"\xff not an entry").unwrap();
    assert_eq!(store.forget(&path("a.pdf"), HANG), Ok(()));
    assert!(files(&dir).is_empty(), "{:?}", files(&dir));
}

/// Another document was moved to the path, and the entry of the first was
/// put aside for when it is back.
#[test]
fn what_was_put_aside_for_its_path_is_forgotten_too() {
    let put_aside = || {
        let (dir, store) = store();
        save(&store, "draft", "one", 3);
        save(&store, "final", "two", 5);
        save(&store, "draft", "two", 5);
        (dir, store)
    };
    let (_dir, store) = put_aside();
    assert_eq!(
        pins(&store, "draft", "one"),
        Some(Pins::from_sorted([3])),
        "it was not put aside"
    );
    let (_dir, store) = put_aside();
    assert_eq!(store.forget(&path("draft"), HANG), Ok(()));
    assert_eq!(pins(&store, "draft", "one"), None);
}

#[test]
fn damaged_copies_of_its_entry_are_forgotten_too() {
    let (dir, store) = store();
    let copies = |slot: &Slot| {
        for end in ["damaged", "damaged.2"] {
            let mut copy = store.state_path(slot).into_os_string();
            copy.push(format!(".{end}"));
            fs::write(&copy, "notes").unwrap();
        }
    };
    copies(&save(&store, "a.pdf", "one", 3));
    copies(&save(&store, "b.pdf", "two", 5));
    assert_eq!(files(&dir).len(), 6);
    assert_eq!(store.forget(&path("a.pdf"), HANG), Ok(()));
    let left = files(&dir);
    assert_eq!(left.len(), 3, "{left:?}");
    assert!(left.iter().all(|name| name.starts_with("b-")), "{left:?}");
}

/// As an older noido left it: named by the contents, and not saying so.
#[test]
fn an_entry_under_an_older_name_is_forgotten_too() {
    let (dir, store) = store();
    let slot = save(&store, "a.pdf", "one", 3);
    let file = store.state_path(&slot);
    let hex = key("a.pdf", "one").hex();
    let text = fs::read_to_string(&file).unwrap();
    let old = text.replace(&format!("contents = \"{hex}\"\n"), "");
    assert_ne!(old, text);
    fs::write(dir.path().join(format!("docs/{hex}.toml")), old).unwrap();
    fs::remove_file(file).unwrap();
    assert_eq!(store.forget(&path("a.pdf"), HANG), Ok(()));
    assert!(files(&dir).is_empty(), "{:?}", files(&dir));
}

#[test]
fn other_documents_are_not_forgotten() {
    let (dir, store) = store();
    save(&store, "a.pdf", "one", 3);
    save(&store, "other/a.pdf", "one", 4);
    save(&store, "b.pdf", "two", 5);
    fs::write(dir.path().join("docs/c-0123456789abcdef.toml"), "torn").unwrap();
    assert_eq!(store.forget(&path("a.pdf"), HANG), Ok(()));
    assert_eq!(files(&dir).len(), 3, "{:?}", files(&dir));
    let pin = |page| Some(Pins::from_sorted([page]));
    assert_eq!(pins(&store, "other/a.pdf", "one"), pin(4));
    assert_eq!(pins(&store, "b.pdf", "two"), pin(5));
}

/// The path in an entry may read the same for both.
#[cfg(target_os = "linux")]
#[test]
fn a_document_whose_path_is_no_unicode_takes_no_other_along() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let (dir, store) = store();
    let [a, b] = [&b"/papers/\xff.pdf"[..], b"/papers/\xfe.pdf"].map(|path| {
        let path = Path::new(OsStr::from_bytes(path));
        let (slot, _) = store.load(DocKey::new(path.as_os_str().as_bytes(), path));
        store.save(&slot, &pinned(3)).unwrap();
        store.flush();
        (path.to_owned(), store.state_path(&slot))
    });
    assert_eq!(store.forget(&a.0, HANG), Ok(()));
    assert!(!a.1.exists() && b.1.exists(), "{:?}", files(&dir));
}

#[test]
fn forgetting_what_was_never_saved_succeeds() {
    let (dir, store) = store();
    assert_eq!(store.forget(&path("a.pdf"), HANG), Ok(()));
    assert!(!dir.path().join("docs").exists());
    save(&store, "b.pdf", "two", 5);
    assert_eq!(store.forget(&path("a.pdf"), HANG), Ok(()));
    assert_eq!(files(&dir).len(), 1);
}

#[test]
fn a_folder_that_cannot_be_listed_is_a_failure() {
    let (dir, store) = store();
    fs::write(dir.path().join("docs"), "not a directory").unwrap();
    let answer = store.forget(&path("a.pdf"), HANG);
    assert!(
        matches!(answer, Err(Unwritten::Failed { .. })),
        "{answer:?}"
    );
}

#[test]
fn forgetting_does_not_wait_past_its_limit() {
    let (dir, store) = store();
    save(&store, "a.pdf", "one", 3);
    store.hold();
    let answer = store.forget(&path("a.pdf"), Duration::ZERO);
    assert_eq!(answer, Err(Unwritten::NoAnswer));
    assert_eq!(files(&dir).len(), 1);
    store.release();
    store.flush();
    assert!(files(&dir).is_empty(), "{:?}", files(&dir));
}

#[test]
fn a_removal_that_was_cut_short_is_finished_by_the_next() {
    let mut cut = 0;
    loop {
        let (dir, store) = store();
        save(&store, "draft", "one", 3);
        save(&store, "final", "two", 5);
        let slot = save(&store, "draft", "two", 5);
        let mut copy = store.state_path(&slot).into_os_string();
        copy.push(".damaged");
        fs::write(copy, "notes").unwrap();
        store.fail_after(Some(cut));
        let first = store.forget(&path("draft"), HANG);
        // At the next start, as if noido had ended there.
        let store = Store::at(dir.path());
        assert_eq!(store.forget(&path("draft"), HANG), Ok(()), "after {cut}");
        let left = files(&dir);
        assert_eq!(left.len(), 1, "after {cut}: {left:?}");
        assert!(left[0].starts_with("final-"), "after {cut}: {left:?}");
        if first.is_ok() {
            break;
        }
        cut += 1;
    }
    // What was put aside, the copy and the entry.
    assert_eq!(cut, 3);
}
