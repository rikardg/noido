//! Another document is moved over the open one, or the open one is renamed.

use super::*;

use noido_core::{AnnotationTarget, Place};
use noido_state::Moved;

/// A window on a draft with a pin on its first page, and what is kept for the
/// final version, whose file is moved over the draft.
struct Draft {
    h: Harness,
    store: Store,
    dir: tempfile::TempDir,
}

fn final_state() -> DocState {
    DocState {
        pins: Pins::from_sorted([4, 6]),
        annotations: vec![note(7, "done")],
        ..remembered(6)
    }
}

fn note(page: usize, text: &str) -> Annotation {
    let at = noido_core::Location {
        part: page,
        char: 3,
    };
    Annotation {
        target: AnnotationTarget::Spot { at },
        colour: None,
        note: Some(noido_core::Note::new(text)),
        quote: None,
        orphaned: false,
        old_place: false,
        record: noido_core::Record::default(),
    }
}

/// The test document as it was moved to `path`.
fn at(path: &str, contents: &[u8]) -> DocKey {
    DocKey::new(contents, std::path::Path::new(path))
}

const DRAFT: &[u8] = b"test document";
const FINAL: &[u8] = b"test document, recompiled";

impl Draft {
    fn new() -> Self {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (slot, _) = store.load(at("/final.pdf", FINAL));
        store.save(&slot, &final_state()).unwrap();
        store.flush();
        let (slot, _) = store.load(test_key());
        let mut h = Harness::build(|app| app.with_persistence(store.clone(), slot, None));
        pin_first_page(&mut h.app);
        Self { h, store, dir }
    }

    /// What the watcher finds for the file that was moved over the draft.
    fn find(&self) -> Moved {
        let moved = self.store.finder().moved_here(&recompiled_key());
        moved.expect("nothing is kept for it")
    }

    fn bring(&mut self, moved: Moved) {
        self.h.moved = Some(moved);
        self.h
            .reload(Arc::new(SizedEngine::letter(12)), recompiled_key());
    }

    /// [`bring`](Self::bring), and it is shown.
    fn arrive(&mut self, moved: Moved) {
        self.bring(moved);
        self.h.until(|h| h.app.view.layout().page_count() == 12);
    }

    /// Has the next save of the draft hang; until [`let_go`] of the pipe.
    #[cfg(unix)]
    fn hang(&self) -> std::path::PathBuf {
        let pipe = self.store.state_path(&test_slot(self.dir.path()));
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        pipe
    }

    fn is_new(&self) -> bool {
        self.h.app.view.layout().page_count() == 12
    }

    /// The pages with a pin of what a document opens with.
    fn kept(&self, key: DocKey) -> Vec<usize> {
        self.store.flush();
        let state = Store::at(self.dir.path()).load(key).1;
        pins(&state.expect("nothing is kept").pins)
    }
}

fn pins(pins: &Pins) -> Vec<usize> {
    let page = |place: &Place| match place {
        Place::Point(point) => point.page,
        Place::Text(at) => at.part,
    };
    pins.places().iter().map(page).collect()
}

#[test]
fn a_document_moved_over_the_open_one_brings_its_notes_and_place() {
    let mut d = Draft::new();
    d.h.app.session.annotations_mut().replace(Vec::new());
    d.h.app.session.annotations_mut().add(note(1, "a draft"));
    d.h.frames(5, vec![]);
    let frame = d.h.app.window_frame();
    let moved = d.find();
    d.arrive(moved);
    d.h.frames(5, vec![]);
    assert_eq!(pins(&d.h.app.pins), [4, 6]);
    let texts = |h: &Harness| -> Vec<String> {
        let notes = h.app.session.annotations().items().iter();
        notes
            .map(|a| a.note.as_ref().unwrap().text.clone())
            .collect()
    };
    assert_eq!(texts(&d.h), ["done"]);
    assert_eq!(d.h.app.view.state().unwrap().centre.page, 6);
    assert_eq!(d.h.app.window_frame(), frame, "the window stays");
    // Undo is for what is done here from now on.
    d.h.press(egui::Key::Z, Modifiers::COMMAND);
    d.h.frames(1, vec![]);
    assert_eq!(texts(&d.h), ["done"]);

    unpin_page(&mut d.h, 4);
    d.h.app.save_now();
    assert_eq!(d.kept(recompiled_key()), [6]);
    assert_eq!(d.kept(at("/draft-old.pdf", DRAFT)), [0]);
}

fn unpin_page(h: &mut Harness, page: usize) {
    let app = &mut h.app;
    assert!(!app.pins.toggle(page, &app.locations), "not pinned");
}

/// It is kept with the notes of the document that it was for.
#[test]
fn a_note_being_written_is_kept_when_another_document_is_moved_there() {
    let mut d = Draft::new();
    let spot = noido_core::Location { part: 1, char: 3 };
    d.h.app.session.begin_note_at(spot);
    d.h.app.session.write_text("half a");
    let moved = d.find();
    d.arrive(moved);
    assert_eq!(d.h.app.session.draft(), None);
    assert_eq!(d.h.app.session.annotations().items().len(), 1);
    d.store.flush();
    let old = d.store.load(at("/draft-old.pdf", DRAFT)).1.unwrap();
    assert_eq!(old.annotations[0].note.as_ref().unwrap().text, "half a");
}

/// The path keeps its notes then, as they are nowhere else.
#[cfg(unix)]
#[test]
fn notes_that_cannot_be_saved_are_not_given_up_for_those_of_another_document() {
    use std::os::unix::fs::PermissionsExt;

    let mut d = Draft::new();
    d.h.frames(1, vec![]);
    let moved = d.find();
    let docs = d.dir.path().join("docs");
    let allow = |mode| {
        fs::set_permissions(&docs, fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o555);
    if fs::write(docs.join("x"), "").is_ok() {
        return; // Run as root, which writes anywhere.
    }
    d.bring(moved);
    d.h.frames(60, vec![]);
    let waits = !d.is_new();
    d.h.frames(300, vec![]);
    allow(0o755);
    assert!(waits, "shown before the notes were safe");
    assert!(d.is_new(), "never shown");
    assert_eq!(pins(&d.h.app.pins), [0]);
    d.h.app.save_now();
    assert_eq!(d.kept(recompiled_key()), [0]);
    assert_eq!(d.kept(at("/final.pdf", FINAL)), [4, 6]);
}

/// A deleted copy had a note that the document lacks, which is no reason to
/// take over its notes once there is one that is only in the window.
#[test]
fn a_note_not_saved_yet_stays_when_an_edit_is_taken_back() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let save = |key: DocKey, pins: Pins| {
        let (slot, _) = store.load(key);
        let state = DocState {
            pins,
            ..remembered(0)
        };
        store.save(&slot, &state).unwrap();
        store.flush();
    };
    save(recompiled_key(), Pins::default());
    save(at("/copy.pdf", FINAL), Pins::from_sorted([4]));
    let (slot, state) = store.load(test_key());
    let mut h = Harness::build(|app| app.with_persistence(store.clone(), slot, state));
    h.frames(1, vec![]);
    let moved = store.finder().moved_here(&recompiled_key());
    assert!(moved.is_some(), "no more notes than in the copy");
    pin_first_page(&mut h.app);
    h.moved = moved;
    h.reload(Arc::new(SizedEngine::letter(12)), recompiled_key());
    h.until(|h| h.app.view.layout().page_count() == 12);
    assert_eq!(pins(&h.app.pins), [0]);
}

/// A write that never ends doesn't keep the new version from the reader.
#[cfg(unix)]
#[test]
fn a_document_moved_over_the_open_one_is_shown_while_a_save_hangs() {
    let mut d = Draft::new();
    let moved = d.find();
    let pipe = d.hang();
    d.bring(moved);
    d.h.frames(60, vec![]);
    let waits = !d.is_new();
    d.h.frames(300, vec![]);
    let shown = d.is_new();
    // Before the test can fail: a write that hangs would hold it up.
    let_go(&pipe);
    assert!(waits, "shown before the notes were safe");
    assert!(shown, "never shown");
    assert_eq!(pins(&d.h.app.pins), [0]);
    d.h.app.save_now();
    assert_eq!(d.kept(recompiled_key()), [0]);
}

/// The save lands, but the window draws no frame for longer than it would wait
/// for one, as when the computer sleeps.
#[cfg(unix)]
#[test]
fn a_document_moved_over_the_open_one_brings_its_notes_after_a_long_pause() {
    let mut d = Draft::new();
    let moved = d.find();
    let pipe = d.hang();
    d.bring(moved);
    d.h.frames(1, vec![]);
    let waits = !d.is_new();
    let_go(&pipe);
    d.store.flush();
    d.h.time += 60.0;
    d.h.until(|h| h.app.view.layout().page_count() == 12);
    assert!(waits, "shown before the notes were safe");
    assert_eq!(pins(&d.h.app.pins), [4, 6]);
    d.h.app.save_now();
    assert_eq!(d.kept(recompiled_key()), [4, 6]);
}

/// While the notes of the draft are being saved: the file is written again as
/// it is, edited, or the draft once more.
#[cfg(unix)]
#[test]
fn a_document_written_again_before_it_is_shown_has_the_notes_that_it_brought() {
    let edited = at("/test.pdf", b"test document, recompiled and edited");
    for (key, expected) in [
        (recompiled_key(), vec![4, 6]),
        (edited, vec![4, 6]),
        (test_key(), vec![0]),
    ] {
        let mut d = Draft::new();
        d.h.frames(1, vec![]);
        let moved = d.find();
        let pipe = d.hang();
        d.bring(moved);
        let waits = !d.is_new();
        d.h.reload(Arc::new(SizedEngine::letter(13)), key.clone());
        let_go(&pipe);
        d.h.until(|h| h.app.view.layout().page_count() == 13);
        assert!(waits, "shown before the notes were safe");
        assert_eq!(pins(&d.h.app.pins), expected);
        d.h.app.save_now();
        assert_eq!(d.kept(key), expected);
    }
}

/// One saved before there were presets doesn't take that of the document it
/// was moved over.
#[test]
fn a_typeset_document_moved_over_the_open_one_has_its_own_preset() {
    let draft = numbered_markdown(1500);
    let new = numbered_markdown(1400);
    for (own, of_draft) in [
        (Some(PresetId::a4()), PresetId::pocketbook()),
        (None, PresetId::a4()),
    ] {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (slot, _) = store.load(at("/final.md", &new));
        let state = DocState {
            preset: own.clone(),
            pins: Pins::from_sorted([0]),
            ..remembered(0)
        };
        store.save(&slot, &state).unwrap();
        store.flush();
        let (mut h, _) = typeset_harness(&draft, &feed(), of_draft, dir.path());
        let key = at("/test.pdf", &new);
        h.moved = store.finder().moved_here(&key);
        assert!(h.moved.is_some());
        let engine = h.app.source_engine().unwrap();
        h.reload_as(engine, new.clone(), key);
        h.until(|h| is_a4(h) == own.is_some());
        let preset = h.app.doc_state().unwrap().preset;
        assert_eq!(preset, Some(own.unwrap_or(PresetId::pocketbook())));
    }
}

/// The first opening under the new name is all it takes.
#[test]
fn a_renamed_document_opened_and_closed_has_its_notes_after_an_edit() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let open = |key: DocKey| {
        let (slot, restored) = store.load(key);
        Harness::build(|app| app.with_persistence(store.clone(), slot, restored))
    };
    let mut h = open(at("/a.pdf", b"one"));
    pin_first_page(&mut h.app);
    h.app.save_now();
    drop(h);
    let mut h = open(at("/b.pdf", b"one"));
    h.frames(1, vec![]);
    drop(h);
    let h = open(at("/b.pdf", b"two"));
    assert_eq!(pins(&h.app.pins), [0]);
}
