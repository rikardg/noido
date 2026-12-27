//! Which notes a document gets: those of its path, else those of the
//! contents. With real files, as noido looks whether one is gone.

use std::fs;
use std::path::{Path, PathBuf};

use noido_core::{
    DocPoint, History, PageTransforms, Pins, SidebarState, SidebarTab, ViewState, ZoomMode,
};
use noido_state::{DocKey, DocState, Frame, Slot, Store};
use tempfile::TempDir;

/// Some documents, and the state noido keeps of them.
struct Reader {
    dir: TempDir,
    store: Store,
}

impl Reader {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join("papers")).unwrap();
        let store = Store::at(&dir.path().join("state"));
        Self { dir, store }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join("papers").join(name)
    }

    /// Writes `contents` to the document `name`.
    fn write(&self, name: &str, contents: &str) {
        fs::write(self.path(name), contents).unwrap();
    }

    fn mv(&self, from: &str, to: &str) {
        fs::rename(self.path(from), self.path(to)).unwrap();
    }

    fn cp(&self, from: &str, to: &str) {
        fs::copy(self.path(from), self.path(to)).unwrap();
    }

    fn key(&self, name: &str) -> DocKey {
        let path = fs::canonicalize(self.path(name)).unwrap();
        DocKey::new(&fs::read(&path).unwrap(), &path)
    }

    /// Opens the document `name`, and closes it without a change.
    fn open(&self, name: &str) -> (Slot, Option<DocState>) {
        let opened = self.store.load(self.key(name));
        self.store.flush();
        opened
    }

    /// Opens the document `name`, puts the pin `page` on it and closes it.
    fn pin(&self, name: &str, page: usize) {
        let (slot, state) = self.open(name);
        let mut pages = state.map_or(vec![], |state| pins(&state));
        pages.push(page);
        self.store.save(&slot, &pinned(pages)).unwrap();
        self.store.flush();
    }

    /// The pins that the document `name` opens with.
    fn pins(&self, name: &str) -> Vec<usize> {
        self.open(name).1.map_or(vec![], |state| pins(&state))
    }

    fn docs(&self) -> PathBuf {
        self.dir.path().join("state").join("docs")
    }

    /// All that is in the state files, copies of damaged ones included.
    fn on_disk(&self) -> String {
        let files = fs::read_dir(self.docs()).unwrap();
        files
            .map(|file| fs::read_to_string(file.unwrap().path()).unwrap())
            .collect()
    }

    /// The names of the state files.
    fn files(&self) -> Vec<String> {
        let files = fs::read_dir(self.docs()).unwrap();
        let name = |file: fs::DirEntry| file.file_name().into_string().unwrap();
        let mut names: Vec<_> = files.map(|file| name(file.unwrap())).collect();
        names.sort();
        names
    }

    /// Writes the entry of `state` for the document `name` as a noido from
    /// before #462 did: with an id of the contents, all of their hash if
    /// `oldest`, and without saying what they are.
    fn plant_old(&self, name: &str, state: &DocState, oldest: bool) -> PathBuf {
        let key = self.key(name);
        let elsewhere = Store::at(&self.dir.path().join("elsewhere"));
        let (slot, _) = elsewhere.load(key.clone());
        elsewhere.save(&slot, state).unwrap();
        elsewhere.flush();
        let file = elsewhere.state_path(&slot);
        let text = fs::read_to_string(&file).unwrap();
        fs::remove_file(file).unwrap();
        let old: String = (text.split_inclusive('\n'))
            .filter(|line| !line.starts_with("contents =") && !line.starts_with("before ="))
            .collect();
        let name = match oldest {
            true => format!("{}.toml", key.hex()),
            false => format!("old-name-{}.toml", &key.hex()[..16]),
        };
        fs::create_dir_all(self.docs()).unwrap();
        fs::write(self.docs().join(&name), old).unwrap();
        self.docs().join(name)
    }
}

fn pins(state: &DocState) -> Vec<usize> {
    let points = state.pins.places().iter().filter_map(|place| match place {
        noido_core::Place::Point(point) => Some(point.page),
        noido_core::Place::Text(_) => None,
    });
    points.collect()
}

fn pinned(pages: Vec<usize>) -> DocState {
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
                page: 1,
                x: 10.0,
                y: 20.5,
            },
        },
        sidebar: SidebarState {
            open: true,
            width: 240.0,
            tab: SidebarTab::Outline,
            last: SidebarTab::Outline,
        },
        history: History::default(),
        annotations: vec![],
        pins: Pins::from_sorted(pages),
        pagelet: None,
        anchor: None,
        transforms: PageTransforms::default(),
        frame: Some(Frame::sized(800.0, 600.0)),
    }
}

#[test]
fn notes_follow_a_renamed_document() {
    let r = Reader::new();
    r.write("draft.pdf", "one");
    r.pin("draft.pdf", 3);
    r.mv("draft.pdf", "final.pdf");
    assert_eq!(r.pins("final.pdf"), [3]);
}

#[test]
fn notes_follow_an_edited_document() {
    let r = Reader::new();
    r.write("paper.pdf", "one");
    r.pin("paper.pdf", 3);
    r.write("paper.pdf", "two");
    let (slot, state) = r.open("paper.pdf");
    assert_eq!(pins(&state.unwrap()), [3]);
    assert!(slot.edited(), "the highlights are not looked for");
}

#[test]
fn a_copy_starts_with_the_notes_and_goes_its_own_way() {
    let r = Reader::new();
    r.write("paper.pdf", "one");
    r.pin("paper.pdf", 3);
    r.cp("paper.pdf", "copy.pdf");
    r.pin("copy.pdf", 5);
    r.pin("paper.pdf", 7);
    assert_eq!(r.pins("copy.pdf"), [3, 5]);
    assert_eq!(r.pins("paper.pdf"), [3, 7]);
}

/// Issue #461.
#[test]
fn both_copies_keep_their_notes_when_one_changes() {
    let r = Reader::new();
    r.write("paper.pdf", "one");
    r.cp("paper.pdf", "paper-old.pdf");
    r.pin("paper.pdf", 3);
    assert_eq!(r.pins("paper-old.pdf"), [3]);
    r.write("paper.pdf", "two");
    assert_eq!(r.pins("paper.pdf"), [3]);
    assert_eq!(r.pins("paper-old.pdf"), [3]);
}

#[test]
fn a_document_moved_aside_for_a_new_build_shares_its_notes_with_it() {
    for new_first in [true, false] {
        let r = Reader::new();
        r.write("paper.pdf", "one");
        r.pin("paper.pdf", 3);
        r.mv("paper.pdf", "paper-old.pdf");
        r.write("paper.pdf", "two");
        let mut names = ["paper.pdf", "paper-old.pdf"];
        if !new_first {
            names.reverse();
        }
        for name in names {
            assert_eq!(r.pins(name), [3], "{name}, new first: {new_first}");
        }
    }
}

/// Built several times since: it is still known what it was.
#[test]
fn a_document_is_found_by_what_another_was_some_builds_ago() {
    let r = Reader::new();
    r.write("paper.pdf", "build 0");
    r.cp("paper.pdf", "kept.pdf");
    r.pin("paper.pdf", 3);
    for build in 1..=20 {
        r.write("paper.pdf", &format!("build {build}"));
        assert_eq!(r.pins("paper.pdf"), [3]);
    }
    let (slot, state) = r.open("kept.pdf");
    assert_eq!(pins(&state.unwrap()), [3]);
    assert!(slot.edited(), "its places are those of the last build");
}

/// Many saves later, as an editor makes them. The versions are kept short.
#[test]
fn a_document_is_found_by_what_another_was_many_edits_ago() {
    let r = Reader::new();
    r.write("paper.md", "one");
    r.cp("paper.md", "kept.md");
    r.pin("paper.md", 3);
    let (mut slot, _) = r.open("paper.md");
    for edit in 1..=200 {
        r.write("paper.md", &format!("edit {edit}"));
        r.store.rekey(&mut slot, r.key("paper.md"));
    }
    r.store.save(&slot, &pinned(vec![3])).unwrap();
    assert_eq!(r.pins("kept.md"), [3]);
    let size = fs::metadata(r.store.state_path(&slot)).unwrap().len();
    assert!(size < 5000, "{size} bytes");
}

/// As they were written at first.
#[test]
fn a_document_is_found_by_a_version_with_all_of_its_hash() {
    let r = Reader::new();
    r.write("paper.md", "one");
    r.pin("paper.md", 3);
    let hex = r.key("paper.md").hex();
    r.write("paper.md", "two");
    let (slot, _) = r.open("paper.md");
    let file = r.store.state_path(&slot);
    let text = fs::read_to_string(&file).unwrap();
    let short = format!("before = [\"{}\"]", &hex[..16]);
    assert!(text.contains(&short), "{text}");
    fs::write(
        &file,
        text.replace(&short, &format!("before = [\"{hex}\"]")),
    )
    .unwrap();
    r.write("paper.md", "three");
    r.open("paper.md");
    r.write("one.md", "one");
    assert_eq!(r.pins("one.md"), [3]);
}

#[test]
fn notes_follow_a_document_renamed_opened_and_then_edited() {
    let r = Reader::new();
    r.write("draft.pdf", "one");
    r.pin("draft.pdf", 3);
    r.mv("draft.pdf", "final.pdf");
    r.open("final.pdf");
    r.write("final.pdf", "two");
    assert_eq!(r.pins("final.pdf"), [3]);
}

/// It can't be told from an edit.
#[test]
fn another_document_under_an_old_name_has_its_notes() {
    let r = Reader::new();
    r.write("paper.pdf", "one");
    r.pin("paper.pdf", 3);
    r.write("paper.pdf", "something else");
    assert_eq!(r.pins("paper.pdf"), [3]);
}

#[test]
fn a_document_renamed_and_edited_before_it_is_opened_is_new() {
    let r = Reader::new();
    r.write("draft.pdf", "one");
    r.pin("draft.pdf", 3);
    r.mv("draft.pdf", "final.pdf");
    r.write("final.pdf", "two");
    assert!(r.open("final.pdf").1.is_none());
    assert!(r.on_disk().contains("pins = [3]"));
}

#[test]
fn documents_of_one_name_in_two_folders_have_a_state_file_each() {
    let r = Reader::new();
    for folder in ["a", "b"] {
        fs::create_dir(r.path(folder)).unwrap();
        r.write(&format!("{folder}/paper.pdf"), "one");
    }
    r.pin("a/paper.pdf", 3);
    r.pin("b/paper.pdf", 5);
    assert_eq!(r.pins("a/paper.pdf"), [3]);
    assert_eq!(r.pins("b/paper.pdf"), [3, 5]);
    assert_eq!(r.files().len(), 2, "{:?}", r.files());
}

/// It may only have been on a disk that isn't mounted.
#[test]
fn a_document_that_was_followed_has_its_notes_when_it_is_back() {
    let r = Reader::new();
    r.write("stick.pdf", "one");
    r.pin("stick.pdf", 3);
    r.mv("stick.pdf", "unplugged");
    r.write("copy.pdf", "one");
    r.pin("copy.pdf", 5);
    r.mv("unplugged", "stick.pdf");
    assert_eq!(r.pins("stick.pdf"), [3]);
    assert_eq!(r.pins("copy.pdf"), [3, 5]);
}

/// Of two that had the same contents and are gone, it is the one that no
/// other document followed yet, though the other was saved later.
#[test]
fn a_document_that_was_followed_is_not_the_first_to_be_followed_again() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    r.pin("a.pdf", 3);
    r.cp("a.pdf", "b.pdf");
    r.pin("b.pdf", 5);
    r.mv("b.pdf", "c.pdf");
    assert_eq!(r.pins("c.pdf"), [3, 5]);
    r.mv("a.pdf", "d.pdf");
    assert_eq!(r.pins("d.pdf"), [3]);
}

#[test]
fn what_a_document_was_goes_along_with_its_notes() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    r.pin("a.pdf", 3);
    r.write("a.pdf", "two");
    r.open("a.pdf");
    r.mv("a.pdf", "b.pdf");
    r.pin("b.pdf", 5);
    r.write("one.pdf", "one");
    assert_eq!(r.pins("one.pdf"), [3, 5]);
}

#[test]
fn an_empty_document_is_not_looked_for_by_its_contents() {
    let r = Reader::new();
    r.write("a.txt", "");
    r.pin("a.txt", 3);
    r.write("b.txt", "");
    assert!(r.open("b.txt").1.is_none());
    assert_eq!(r.pins("a.txt"), [3]);
}

#[test]
fn an_entry_from_before_is_found_by_its_path_and_gets_the_new_name() {
    for (oldest, edited) in [(true, false), (true, true), (false, false), (false, true)] {
        let case = format!("oldest: {oldest}, edited: {edited}");
        let r = Reader::new();
        r.write("paper.pdf", "one");
        r.plant_old("paper.pdf", &pinned(vec![3]), oldest);
        if edited {
            r.write("paper.pdf", "two");
        }
        let (slot, state) = r.open("paper.pdf");
        assert_eq!(state, Some(pinned(vec![3])), "{case}");
        assert_eq!(slot.edited(), edited, "{case}");
        assert_eq!(r.files(), [r.key("paper.pdf").file_name()], "{case}");
        assert_eq!(r.pins("paper.pdf"), [3], "{case}");
    }
}

#[test]
fn an_entry_from_before_is_found_by_its_contents() {
    for oldest in [true, false] {
        let r = Reader::new();
        r.write("draft.pdf", "one");
        r.plant_old("draft.pdf", &pinned(vec![3]), oldest);
        r.mv("draft.pdf", "final.pdf");
        let (slot, state) = r.open("final.pdf");
        assert_eq!(state, Some(pinned(vec![3])), "oldest: {oldest}");
        assert!(!slot.edited(), "oldest: {oldest}");
        // The path it had is not forgotten either.
        r.write("draft.pdf", "two");
        assert_eq!(r.pins("draft.pdf"), [3], "oldest: {oldest}");
        assert_eq!(r.pins("final.pdf"), [3], "oldest: {oldest}");
    }
}

/// On a disk that takes the two names for one, the old one still leads to
/// the document.
#[test]
fn notes_follow_a_document_renamed_by_case_only() {
    let r = Reader::new();
    r.write("paper.pdf", "one");
    r.pin("paper.pdf", 3);
    r.mv("paper.pdf", "Paper.pdf");
    r.pin("Paper.pdf", 5);
    r.write("Paper.pdf", "two");
    assert_eq!(r.pins("Paper.pdf"), [3, 5]);
}

/// Noido used to keep an entry for each version that a path had.
#[test]
fn of_the_entries_from_before_for_one_path_the_contents_decide() {
    let r = Reader::new();
    r.write("paper.pdf", "one");
    r.plant_old("paper.pdf", &pinned(vec![3]), true);
    r.write("paper.pdf", "two");
    r.plant_old("paper.pdf", &pinned(vec![5]), true);
    r.write("paper.pdf", "one");
    assert_eq!(r.pins("paper.pdf"), [3]);
    r.write("second.pdf", "two");
    assert_eq!(r.pins("second.pdf"), [5]);
}

/// Rows that can't be read are in no save.
#[test]
fn an_entry_from_before_that_is_damaged_in_part_is_not_lost() {
    let r = Reader::new();
    r.write("paper.pdf", "one");
    let file = r.plant_old("paper.pdf", &pinned(vec![3]), true);
    let text = fs::read_to_string(&file).unwrap();
    let text = text.replace("pins = [3]", "pins = [3, \"four\"]");
    fs::write(&file, text).unwrap();
    assert_eq!(r.pins("paper.pdf"), [3]);
    r.pin("paper.pdf", 5);
    assert_eq!(r.pins("paper.pdf"), [3, 5]);
    assert!(r.on_disk().contains("\"four\""));
}

#[cfg(unix)]
#[test]
fn a_document_reached_two_ways_is_one() {
    let r = Reader::new();
    fs::create_dir(r.path("sub")).unwrap();
    r.write("paper.pdf", "one");
    r.pin("paper.pdf", 3);
    std::os::unix::fs::symlink(r.path("paper.pdf"), r.path("link.pdf")).unwrap();
    r.pin("link.pdf", 5);
    r.pin("sub/../paper.pdf", 7);
    assert_eq!(r.pins("paper.pdf"), [3, 5, 7]);
    assert_eq!(r.files().len(), 1);
}

/// Where the disk takes no notice of case.
#[test]
fn a_document_opened_in_another_case_is_the_same() {
    let r = Reader::new();
    r.write("paper.pdf", "one");
    if !Path::new(&r.path("PAPER.pdf")).exists() {
        return;
    }
    r.pin("paper.pdf", 3);
    r.pin("PAPER.pdf", 5);
    assert_eq!(r.pins("paper.pdf"), [3, 5]);
    assert_eq!(r.files().len(), 1);
}

/// Disks that take the two for one name may give either.
#[test]
fn a_name_is_the_same_however_its_letters_are_composed() {
    let [composed, decomposed] =
        ["/papers/\u{e9}t\u{e9}.pdf", "/papers/e\u{301}te\u{301}.pdf"].map(Path::new);
    let name = |path| DocKey::new(b"one", path).file_name();
    let same = name(composed) == name(decomposed);
    assert_eq!(same, cfg!(target_os = "macos"));
}

/// Neither gets the notes of the other, though both paths read the same.
#[cfg(target_os = "linux")]
#[test]
fn names_that_are_no_unicode_are_told_apart() {
    use std::os::unix::ffi::OsStrExt;

    let r = Reader::new();
    let path = |name: &[u8]| {
        let path = r
            .path("x")
            .with_file_name(std::ffi::OsStr::from_bytes(name));
        fs::write(&path, name).unwrap();
        DocKey::new(name, &path)
    };
    let (a, b) = (path(b"\xfe.pdf"), path(b"\xff.pdf"));
    let slot = r.store.load(a.clone()).0;
    r.store.save(&slot, &pinned(vec![3])).unwrap();
    assert!(r.store.load(b).1.is_none());
    assert_eq!(r.store.load(a).1, Some(pinned(vec![3])));
}
