//! Which notes a document gets: those of its path, else those of the
//! contents. With real files, as noido looks whether one is gone.

use std::fs;
use std::path::{Path, PathBuf};

use noido_core::{
    Annotation, Caret, DocPoint, HighlightColour, History, PageTransform, PageTransforms, Pins,
    Quote, Rotation, SidebarState, SidebarTab, ViewState, ZoomMode,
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

    /// The state file of the document `name`.
    fn state_file(&self, name: &str) -> PathBuf {
        // The document itself may be gone.
        let papers = fs::canonicalize(self.dir.path().join("papers")).unwrap();
        let key = DocKey::new(b"", &papers.join(name));
        self.docs().join(key.file_name())
    }

    /// Has the entry of the document `name` say that it was saved `seconds`
    /// after the epoch.
    fn saved_at(&self, name: &str, seconds: u64) {
        let file = self.state_file(name);
        let text = fs::read_to_string(&file).unwrap();
        let line = text.lines().find(|line| line.starts_with("saved ="));
        let text = text.replace(line.unwrap(), &format!("saved = {seconds}"));
        fs::write(file, text).unwrap();
    }

    /// What an older noido does with the entry of the document `name` when it
    /// saves the pins `pages`: the file is called by the contents again, and
    /// the keys that this noido added stay as they are.
    fn save_as_older(&self, name: &str, from: &[usize], pages: &[usize]) {
        let file = self.state_file(name);
        let text = fs::read_to_string(&file).unwrap();
        let pins = |pages: &[usize]| format!("pins = {pages:?}");
        assert!(text.contains(&pins(from)), "{text}");
        let id = &self.key(name).hex()[..16];
        let renamed = self.docs().join(format!("paper-{id}.toml"));
        fs::write(renamed, text.replace(&pins(from), &pins(pages))).unwrap();
        fs::remove_file(file).unwrap();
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
    let (slot, _) = r.open("b.pdf");
    r.store.save(&slot, &pinned(vec![5])).unwrap();
    r.mv("b.pdf", "c.pdf");
    assert_eq!(r.pins("c.pdf"), [5]);
    r.mv("a.pdf", "d.pdf");
    assert_eq!(r.pins("d.pdf"), [3]);
}

/// A copy that was deleted had fewer notes: the new one is as likely to be of
/// the document that is there, and nothing is missing then.
#[test]
fn a_copy_starts_with_all_the_notes_though_an_older_copy_is_gone() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    r.pin("a.pdf", 3);
    r.cp("a.pdf", "old.pdf");
    r.open("old.pdf");
    r.mv("old.pdf", "new.pdf");
    r.pin("a.pdf", 5);
    assert_eq!(r.pins("new.pdf"), [3, 5]);
    // It may have been moved all the same.
    r.pin("new.pdf", 7);
    r.mv("new.pdf", "old.pdf");
    assert_eq!(r.pins("old.pdf"), [3, 5, 7]);
}

/// What is there at the old name again wasn't opened yet: its entry is from
/// before the rename.
#[test]
fn a_note_removed_after_a_rename_does_not_come_back_with_a_copy() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    r.pin("a.pdf", 3);
    r.mv("a.pdf", "b.pdf");
    let (slot, _) = r.open("b.pdf");
    r.store.save(&slot, &pinned(vec![])).unwrap();
    r.store.flush();
    r.cp("b.pdf", "a.pdf");
    r.mv("b.pdf", "c.pdf");
    assert_eq!(r.pins("c.pdf"), []);
}

/// In a window that is open on the path, and has nothing saved, there is only
/// the one that was moved.
#[test]
fn an_open_document_is_not_taken_for_a_copy() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    r.pin("a.pdf", 3);
    r.cp("a.pdf", "b.pdf");
    r.open("b.pdf");
    r.pin("a.pdf", 5);
    r.write("c.pdf", "two");
    let (slot, _) = r.open("c.pdf");
    r.mv("b.pdf", "c.pdf");
    let key = r.key("c.pdf");
    let moved = r.store.finder().moved_here(&key).expect("not found");
    assert_eq!(pins(&r.store.take(&slot, moved, key).1), [3]);
}

/// Notes that only the one that is gone had are not to be missed.
#[test]
fn a_moved_document_with_a_note_of_its_own_starts_with_that() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    r.pin("a.pdf", 3);
    r.cp("a.pdf", "b.pdf");
    r.pin("b.pdf", 5);
    r.mv("b.pdf", "c.pdf");
    r.pin("a.pdf", 7);
    assert_eq!(r.pins("c.pdf"), [3, 5]);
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

/// Two documents with notes, and what became of `final.pdf`.
fn drafts() -> Reader {
    let r = Reader::new();
    r.write("draft.pdf", "draft");
    r.write("final.pdf", "final");
    r.pin("draft.pdf", 3);
    r.pin("final.pdf", 5);
    r
}

#[test]
fn a_document_moved_over_another_brings_its_notes() {
    let r = drafts();
    r.mv("final.pdf", "draft.pdf");
    assert_eq!(r.pins("draft.pdf"), [5]);
    assert!(r.on_disk().contains("pins = [3]"), "the draft lost its own");
    assert!(r.files().iter().all(|file| !file.contains("damaged")));
    // They stay with it from then on.
    r.pin("draft.pdf", 7);
    r.write("draft.pdf", "edited");
    assert_eq!(r.pins("draft.pdf"), [5, 7]);
    // It is where it was before, too.
    r.write("final.pdf", "final");
    assert_eq!(r.pins("final.pdf"), [5]);
    assert_eq!(r.pins("draft.pdf"), [5, 7]);
}

#[test]
fn a_document_copied_over_another_brings_no_notes() {
    let r = drafts();
    r.cp("final.pdf", "draft.pdf");
    assert_eq!(r.pins("draft.pdf"), [3]);
    assert_eq!(r.pins("final.pdf"), [5]);
    assert_eq!(r.files().len(), 2, "{:?}", r.files());
}

/// Those of the one it replaces are worth more than a reading place.
#[test]
fn a_document_without_notes_moved_over_another_leaves_it_its_own() {
    let r = Reader::new();
    r.write("draft.pdf", "draft");
    r.write("final.pdf", "final");
    r.pin("draft.pdf", 3);
    let (slot, _) = r.open("final.pdf");
    r.store.save(&slot, &pinned(vec![])).unwrap();
    r.mv("final.pdf", "draft.pdf");
    assert_eq!(r.pins("draft.pdf"), [3]);
}

#[test]
fn a_document_that_was_replaced_is_found_under_its_other_name() {
    for first in ["draft.pdf", "old.pdf"] {
        let r = drafts();
        r.mv("draft.pdf", "old.pdf");
        r.mv("final.pdf", "draft.pdf");
        r.open(first);
        assert_eq!(r.pins("draft.pdf"), [5], "{first} opened first");
        assert_eq!(r.pins("old.pdf"), [3], "{first} opened first");
    }
}

#[test]
fn a_document_that_was_replaced_has_its_notes_when_it_is_back() {
    let r = drafts();
    r.mv("draft.pdf", "old.pdf");
    r.mv("final.pdf", "draft.pdf");
    r.open("draft.pdf");
    r.mv("draft.pdf", "final.pdf");
    r.mv("old.pdf", "draft.pdf");
    assert_eq!(r.pins("draft.pdf"), [3]);
    assert_eq!(r.pins("final.pdf"), [5]);
    // Replaced twice, with a note made in between.
    r.pin("draft.pdf", 4);
    r.mv("final.pdf", "draft.pdf");
    assert_eq!(r.pins("draft.pdf"), [5]);
    r.write("draft.pdf", "draft");
    assert_eq!(r.pins("draft.pdf"), [3, 4]);
}

#[test]
fn notes_made_under_another_name_come_back_with_the_document() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    r.pin("a.pdf", 3);
    for page in [5, 7] {
        r.mv("a.pdf", "b.pdf");
        r.pin("b.pdf", page);
        r.mv("b.pdf", "a.pdf");
        assert_eq!(*r.pins("a.pdf").last().unwrap(), page);
    }
    assert_eq!(r.pins("a.pdf"), [3, 5, 7]);
    assert_eq!(r.files().len(), 2, "nothing was lost: {:?}", r.files());
}

/// So does a place, and what was taken away there is only kept aside.
#[test]
fn what_was_removed_under_another_name_does_not_come_back() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    r.pin("a.pdf", 3);
    r.mv("a.pdf", "b.pdf");
    let (slot, _) = r.open("b.pdf");
    r.store.save(&slot, &pinned(vec![])).unwrap();
    r.mv("b.pdf", "a.pdf");
    assert_eq!(r.pins("a.pdf"), [0; 0]);
    assert!(r.on_disk().contains("pins = [3]"));
}

#[test]
fn an_entry_from_before_is_kept_when_another_document_takes_its_path() {
    let r = Reader::new();
    r.write("draft.pdf", "draft");
    let old = r.plant_old("draft.pdf", &pinned(vec![3]), false);
    r.write("final.pdf", "final");
    r.pin("final.pdf", 5);
    r.mv("draft.pdf", "old.pdf");
    r.mv("final.pdf", "draft.pdf");
    assert_eq!(r.pins("draft.pdf"), [5]);
    assert!(!old.exists(), "there twice");
    assert_eq!(r.pins("old.pdf"), [3]);
}

/// Rows that can't be read are in no save.
#[test]
fn a_damaged_entry_is_kept_whole_when_another_document_takes_its_path() {
    let r = drafts();
    let (slot, _) = r.open("draft.pdf");
    let file = r.store.state_path(&slot);
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, text.replace("pins = [3]", "pins = [3, \"four\"]")).unwrap();
    r.mv("final.pdf", "draft.pdf");
    assert_eq!(r.pins("draft.pdf"), [5]);
    assert!(r.on_disk().contains("pins = [3, \"four\"]"));
}

/// While it is open, a document takes over what was moved there on request.
#[test]
fn an_open_document_takes_over_the_notes_of_the_one_moved_over_it() {
    let r = drafts();
    let (mut slot, _) = r.open("draft.pdf");
    // An edit in place, or a copy, brings none.
    r.write("draft.pdf", "edited");
    assert!(r.store.finder().moved_here(&r.key("draft.pdf")).is_none());
    r.store.rekey(&mut slot, r.key("draft.pdf"));
    r.cp("final.pdf", "draft.pdf");
    assert!(r.store.finder().moved_here(&r.key("draft.pdf")).is_none());

    r.store.save(&slot, &pinned(vec![3, 4])).unwrap();
    r.mv("final.pdf", "draft.pdf");
    let key = r.key("draft.pdf");
    let moved = r.store.finder().moved_here(&key).expect("not found");
    let (slot, state) = r.store.take(&slot, moved, key);
    assert_eq!(pins(&state), [5]);
    r.store.flush();
    assert_eq!(r.pins("draft.pdf"), [5]);
    let files = r.files();
    assert!(files.iter().all(|file| !file.contains("damaged")));
    assert!(r.on_disk().contains("pins = [3, 4]"), "not kept aside");
    r.store.save(&slot, &pinned(vec![])).unwrap();
    r.store.flush();
    assert_eq!(r.files(), files, "its own notes were copied");
    // An edit back to the draft brings that back, and nothing twice.
    r.write("draft.pdf", "edited");
    assert_eq!(r.pins("draft.pdf"), [3, 4]);
}

/// It has all that the open one had.
#[test]
fn an_open_document_keeps_nothing_aside_when_nothing_would_be_lost() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    r.pin("a.pdf", 3);
    let (slot, _) = r.open("a.pdf");
    r.mv("a.pdf", "b.pdf");
    r.pin("b.pdf", 5);
    r.write("b.pdf", "two");
    r.open("b.pdf");
    r.mv("b.pdf", "a.pdf");
    let key = r.key("a.pdf");
    let moved = r.store.finder().moved_here(&key).expect("not found");
    let (_, state) = r.store.take(&slot, moved, key);
    assert_eq!(pins(&state), [3, 5]);
    r.store.flush();
    assert_eq!(r.files().len(), 2, "{:?}", r.files());
}

/// Undo, or `git checkout`: the document is what it was when it was copied,
/// and the copy is gone. Nothing was moved.
#[test]
fn an_edit_taken_back_keeps_the_notes_made_since() {
    for (copied_from, copy) in [("paper.pdf", "other.pdf"), ("other.pdf", "paper.pdf")] {
        let r = Reader::new();
        r.write(copied_from, "one");
        r.pin(copied_from, 3);
        r.cp(copied_from, copy);
        r.open(copy);
        fs::remove_file(r.path("other.pdf")).unwrap();
        r.write("paper.pdf", "two");
        r.pin("paper.pdf", 5);
        r.write("paper.pdf", "one");
        let moved = r.store.finder().moved_here(&r.key("paper.pdf"));
        assert!(moved.is_none(), "{copied_from}: in an open window");
        assert_eq!(r.pins("paper.pdf"), [3, 5], "{copied_from}");
        // Nor does it pile up state files.
        for page in 6..10 {
            r.write("paper.pdf", "two");
            r.pin("paper.pdf", page);
            r.write("paper.pdf", "one");
            assert_eq!(*r.pins("paper.pdf").last().unwrap(), page);
        }
        assert_eq!(r.files().len(), 2, "{:?}", r.files());
    }
}

/// Unlike an edit taken back: more notes were made in the other one, also if
/// the new build was opened, and so saved, after that.
#[test]
fn a_document_moved_back_over_a_new_build_brings_the_notes_made_since() {
    for built_last in [false, true] {
        let r = Reader::new();
        r.write("a.pdf", "one");
        r.pin("a.pdf", 3);
        r.mv("a.pdf", "b.pdf");
        r.open("b.pdf");
        if built_last {
            r.pin("b.pdf", 5);
        }
        r.write("a.pdf", "two");
        assert_eq!(r.pins("a.pdf"), [3]);
        if !built_last {
            r.pin("b.pdf", 5);
        }
        r.mv("b.pdf", "a.pdf");
        let moved = r.store.finder().moved_here(&r.key("a.pdf"));
        assert!(moved.is_some(), "in an open window: {built_last}");
        assert_eq!(r.pins("a.pdf"), [3, 5], "built last: {built_last}");
    }
}

/// Two branches with a document each: what was put aside for one comes back
/// with it, and is then in one place only.
#[test]
fn going_back_and_forth_between_two_documents_leaves_no_more_files() {
    let r = drafts();
    r.mv("final.pdf", "draft.pdf");
    r.pin("draft.pdf", 6);
    let files = r.files().len();
    let mut notes = [vec![3], vec![5, 6]];
    for turn in 0..6 {
        r.saved_at("draft.pdf", 1000 + turn as u64);
        r.write("draft.pdf", ["draft", "final"][turn % 2]);
        assert_eq!(r.pins("draft.pdf"), notes[turn % 2], "turn {turn}");
        r.pin("draft.pdf", 10 + turn);
        notes[turn % 2].push(10 + turn);
        assert_eq!(r.files().len(), files, "turn {turn}: {:?}", r.files());
    }
}

/// Nothing says which of the two is newer: the path keeps its own.
#[test]
fn notes_of_the_same_second_stay_where_a_move_looks_like_an_edit_taken_back() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    r.pin("a.pdf", 3);
    r.cp("a.pdf", "b.pdf");
    r.pin("b.pdf", 5);
    fs::remove_file(r.path("b.pdf")).unwrap();
    r.write("a.pdf", "two");
    r.pin("a.pdf", 7);
    r.saved_at("a.pdf", 1000);
    r.saved_at("b.pdf", 1000);
    r.write("a.pdf", "one");
    assert_eq!(r.pins("a.pdf"), [3, 7]);
}

/// The contents are those of what was put aside: the notes in that are among
/// those that the path has.
#[test]
fn a_new_build_put_back_keeps_the_notes_that_came_with_the_old_one() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    r.pin("a.pdf", 3);
    r.mv("a.pdf", "b.pdf");
    r.pin("b.pdf", 5);
    r.write("a.pdf", "two");
    r.open("a.pdf");
    r.mv("b.pdf", "a.pdf");
    assert_eq!(r.pins("a.pdf"), [3, 5]);
    r.write("a.pdf", "two");
    assert_eq!(r.pins("a.pdf"), [3, 5]);
}

/// Its old entry still has the note, and says that this document followed.
#[test]
fn a_note_removed_after_a_rename_does_not_come_back_with_an_edit_taken_back() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    r.pin("a.pdf", 3);
    r.mv("a.pdf", "b.pdf");
    r.open("b.pdf");
    r.write("b.pdf", "two");
    let (slot, _) = r.open("b.pdf");
    r.store.save(&slot, &pinned(vec![])).unwrap();
    r.write("b.pdf", "one");
    assert_eq!(r.pins("b.pdf"), [0; 0]);
}

/// After more edits than noido keeps of what a document was: a new name is
/// known to have brought the notes already.
#[test]
fn the_notes_from_before_a_rename_do_not_come_back_with_an_old_version() {
    // Also if the state file of the new name was lost after that.
    for lost in [false, true] {
        let r = Reader::new();
        r.write("b.md", "draft");
        r.pin("b.md", 1);
        for name in ["other.md", "a.md"] {
            r.write(name, name);
            r.pin(name, 3);
            r.mv(name, "b.md");
            assert_eq!(r.pins("b.md"), [3]);
        }
        if lost {
            fs::remove_file(r.state_file("b.md")).unwrap();
        }
        let (mut slot, _) = r.open("b.md");
        for edit in 0..=200 {
            r.write("b.md", &format!("edit {edit}"));
            r.store.rekey(&mut slot, r.key("b.md"));
        }
        r.store.save(&slot, &pinned(vec![3, 5])).unwrap();
        r.store.flush();
        r.write("b.md", "a.md");
        let moved = r.store.finder().moved_here(&r.key("b.md"));
        assert!(moved.is_none(), "in an open window; lost: {lost}");
        assert_eq!(r.pins("b.md"), [3, 5], "lost: {lost}");
    }
}

/// The new name was opened once, and is gone. The window with the old one was
/// open all the while, and a note was made there since.
#[test]
fn a_note_made_after_a_deleted_copy_was_opened_is_kept() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    r.pin("a.pdf", 3);
    let window = r.open("a.pdf").0;
    r.mv("a.pdf", "b.pdf");
    r.open("b.pdf");
    r.mv("b.pdf", "gone");
    r.write("a.pdf", "one");
    r.store.save(&window, &pinned(vec![4])).unwrap();
    r.store.flush();
    r.saved_at("b.pdf", 1000);
    assert_eq!(r.pins("a.pdf"), [4]);
}

/// The window that still has the old name can't know that it was moved.
#[test]
fn a_note_made_under_the_old_name_does_not_keep_a_document_from_coming_back() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    r.pin("a.pdf", 3);
    let window = r.open("a.pdf").0;
    r.mv("a.pdf", "b.pdf");
    r.pin("b.pdf", 5);
    r.write("b.pdf", "two");
    r.open("b.pdf");
    r.store.save(&window, &pinned(vec![3, 4])).unwrap();
    r.store.flush();
    r.saved_at("b.pdf", 1000);
    r.mv("b.pdf", "a.pdf");
    assert_eq!(r.pins("a.pdf"), [3, 5]);
    assert!(r.on_disk().contains("pins = [3, 4]"));
}

/// The old name leads to the document itself then, so it is gone too.
#[cfg(unix)]
#[test]
fn a_document_that_left_a_link_behind_was_moved() {
    let r = Reader::new();
    r.write("draft.pdf", "draft");
    r.pin("draft.pdf", 3);
    r.write("final.pdf", "final");
    r.pin("final.pdf", 5);
    r.mv("final.pdf", "draft.pdf");
    std::os::unix::fs::symlink(r.path("draft.pdf"), r.path("final.pdf")).unwrap();
    assert_eq!(r.pins("draft.pdf"), [5]);
}

/// Each has notes that the other lacks, and it can't be told whether a
/// document was moved back or an edit taken back.
#[test]
fn the_later_notes_win_where_a_move_looks_like_an_edit_taken_back() {
    for (path, other, expected) in [(2000, 1000, [3, 7]), (1000, 2000, [3, 5])] {
        let r = Reader::new();
        r.write("a.pdf", "one");
        r.pin("a.pdf", 3);
        r.cp("a.pdf", "b.pdf");
        r.pin("b.pdf", 5);
        r.write("a.pdf", "two");
        r.pin("a.pdf", 7);
        r.saved_at("a.pdf", path);
        r.saved_at("b.pdf", other);
        r.mv("b.pdf", "a.pdf");
        assert_eq!(r.pins("a.pdf"), expected);
        let on_disk = r.on_disk();
        assert!(on_disk.contains("pins = [3, 5]") && on_disk.contains("pins = [3, 7]"));
    }
}

/// A highlight has another place in each version of the text.
#[test]
fn a_highlight_found_again_after_an_edit_is_the_same() {
    let marked = |start: usize, more: Vec<usize>| {
        let at = |char| Caret { page: 0, char };
        let mut highlight = Annotation::new(at(start), at(start + 4), HighlightColour::Yellow);
        highlight.quote = Some(Quote {
            exact: "word".into(),
            prefix: String::new(),
            suffix: String::new(),
        });
        DocState {
            annotations: vec![highlight],
            ..pinned(more)
        }
    };
    let r = Reader::new();
    let save = |name: &str, state: DocState| {
        r.store.save(&r.open(name).0, &state).unwrap();
        r.store.flush();
    };
    r.write("a.pdf", "one");
    save("a.pdf", marked(10, vec![]));
    r.mv("a.pdf", "b.pdf");
    save("b.pdf", marked(10, vec![5]));
    r.write("a.pdf", "two");
    save("a.pdf", marked(20, vec![]));
    r.saved_at("b.pdf", 1000);
    r.mv("b.pdf", "a.pdf");
    assert_eq!(r.pins("a.pdf"), [5]);
}

/// The last look at the stick was before the copy was made.
#[test]
fn a_document_that_is_back_unchanged_does_not_take_the_notes_of_a_deleted_copy() {
    let r = Reader::new();
    r.write("stick.pdf", "one");
    r.pin("stick.pdf", 3);
    r.cp("stick.pdf", "other.pdf");
    r.open("other.pdf");
    r.pin("stick.pdf", 4);
    r.mv("stick.pdf", "unplugged");
    r.write("copy.pdf", "one");
    r.pin("copy.pdf", 5);
    fs::remove_file(r.path("other.pdf")).unwrap();
    r.mv("unplugged", "stick.pdf");
    assert_eq!(r.pins("stick.pdf"), [3, 4]);
}

/// It calls the file by the contents, and leaves what the entry says of them
/// as it was.
#[test]
fn an_entry_saved_by_an_older_noido_in_between_is_found_by_its_path() {
    for (saved_in, now) in [
        ("one", "one"),
        ("one", "two"),
        ("two", "two"),
        ("two", "six"),
    ] {
        let case = format!("saved in {saved_in}, now {now}");
        let r = Reader::new();
        r.write("paper.pdf", "one");
        r.pin("paper.pdf", 3);
        r.write("paper.pdf", saved_in);
        r.save_as_older("paper.pdf", &[3], &[3, 4]);
        r.write("paper.pdf", now);
        let (slot, state) = r.open("paper.pdf");
        assert_eq!(pins(&state.expect(&case)), [3, 4], "{case}");
        assert_eq!(slot.edited(), now != "one", "{case}");
        assert_eq!(r.files(), [r.key("paper.pdf").file_name()], "{case}");
        // It is still known what it was.
        r.write("other.pdf", saved_in);
        assert_eq!(r.pins("other.pdf"), [3, 4], "{case}");
    }
}

#[test]
fn a_document_saved_by_an_older_noido_opens_in_the_window_it_had() {
    let r = Reader::new();
    r.write("paper.pdf", "one");
    r.pin("paper.pdf", 3);
    r.save_as_older("paper.pdf", &[3], &[3, 4]);
    r.write("other.pdf", "two");
    let smaller = DocState {
        frame: Some(Frame::sized(500.0, 400.0)),
        ..pinned(vec![])
    };
    r.store.save(&r.open("other.pdf").0, &smaller).unwrap();
    r.store.flush();
    let path = fs::canonicalize(r.path("paper.pdf")).unwrap();
    let frame = r.store.frame_for(&path);
    assert_eq!(frame, Some(Frame::sized(800.0, 600.0)));
}

#[test]
fn an_entry_saved_by_an_older_noido_is_found_by_the_contents_in_its_name() {
    let r = Reader::new();
    r.write("paper.pdf", "one");
    r.pin("paper.pdf", 3);
    r.write("paper.pdf", "two");
    r.save_as_older("paper.pdf", &[3], &[3, 4]);
    r.mv("paper.pdf", "final.pdf");
    assert_eq!(r.pins("final.pdf"), [3, 4]);
}

#[test]
fn an_entry_saved_by_an_older_noido_is_kept_when_another_document_takes_its_path() {
    let r = drafts();
    r.write("draft.pdf", "draft 2");
    r.save_as_older("draft.pdf", &[3], &[3, 4]);
    r.mv("draft.pdf", "old.pdf");
    r.mv("final.pdf", "draft.pdf");
    assert_eq!(r.pins("draft.pdf"), [5]);
    assert!(r.files().iter().all(|file| !file.contains("damaged")));
    assert_eq!(r.pins("old.pdf"), [3, 4]);
}

/// Older noidos kept one for each version of a document, or left one behind.
#[test]
fn of_two_older_entries_for_one_path_the_one_for_the_contents_wins() {
    let r = Reader::new();
    r.write("draft.pdf", "draft");
    r.plant_old("draft.pdf", &pinned(vec![3]), false);
    r.write("draft.pdf", "final");
    r.plant_old("draft.pdf", &pinned(vec![5]), false);
    assert_eq!(r.pins("draft.pdf"), [5]);
    r.pin("draft.pdf", 6);
    r.write("draft.pdf", "draft");
    let moved = r.store.finder().moved_here(&r.key("draft.pdf"));
    assert!(moved.is_some(), "in an open window");
    assert_eq!(r.pins("draft.pdf"), [3]);
    r.write("draft.pdf", "final");
    assert_eq!(r.pins("draft.pdf"), [5, 6]);
}

/// Also if it has no notes, and the other does.
#[test]
fn an_older_entry_for_the_contents_wins_without_notes() {
    let r = Reader::new();
    r.write("draft.pdf", "draft");
    r.plant_old("draft.pdf", &pinned(vec![]), false);
    r.write("draft.pdf", "final");
    r.plant_old("draft.pdf", &pinned(vec![5]), false);
    r.write("draft.pdf", "draft");
    assert_eq!(r.pins("draft.pdf"), [0; 0]);
    r.write("draft.pdf", "final");
    assert_eq!(r.pins("draft.pdf"), [5]);
}

fn turned(state: DocState) -> DocState {
    let turned = PageTransform {
        rotation: Rotation::R90,
        ..PageTransform::default()
    };
    DocState {
        transforms: PageTransforms::from_records([(2, turned)]),
        ..state
    }
}

/// The copy that is gone had all the notes, and the turn.
#[test]
fn turned_pages_count_where_a_move_looks_like_an_edit_taken_back() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    r.pin("a.pdf", 3);
    r.cp("a.pdf", "b.pdf");
    let (slot, _) = r.open("b.pdf");
    r.store.save(&slot, &turned(pinned(vec![3]))).unwrap();
    r.write("a.pdf", "two");
    r.open("a.pdf");
    r.mv("b.pdf", "a.pdf");
    let state = r.open("a.pdf").1.unwrap();
    assert_eq!(state.transforms.get(2).rotation, Rotation::R90);
}

/// A turned page is the reader's work as well.
#[test]
fn turned_pages_are_kept_aside_when_the_document_is_back_without_them() {
    let r = Reader::new();
    r.write("a.pdf", "one");
    let (slot, _) = r.open("a.pdf");
    r.store.save(&slot, &turned(pinned(vec![3]))).unwrap();
    r.mv("a.pdf", "b.pdf");
    let (slot, _) = r.open("b.pdf");
    r.store.save(&slot, &pinned(vec![3])).unwrap();
    r.mv("b.pdf", "a.pdf");
    let state = r.open("a.pdf").1.unwrap();
    assert_eq!(state.transforms.get(2).rotation, Rotation::R0);
    assert!(r.on_disk().contains("rotation = 90"), "nowhere any more");
}
