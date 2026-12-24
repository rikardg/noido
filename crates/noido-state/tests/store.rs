use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use noido_core::{
    Annotation, Caret, DocPoint, HighlightColour, History, Location, Note, PageTransform,
    PageTransforms, Pins, Place, PresetId, Quote, Rotation, SidebarState, SidebarTab, ViewAnchor,
    ViewState, ZoomMode,
};
use noido_state::{DocKey, DocState, Frame, Pagelet, Slot, Store};
use tempfile::TempDir;

fn state(page: usize) -> DocState {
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
                page,
                x: 10.0,
                y: 20.5,
            },
        },
        sidebar: SidebarState::default(),
        history: History::default(),
        annotations: Vec::new(),
        pins: Pins::default(),
        pagelet: None,
        anchor: None,
        transforms: PageTransforms::default(),
        frame: None,
    }
}

/// A highlight from `start` to `end`, each a page and a char.
fn highlight(start: (usize, usize), end: (usize, usize), colour: HighlightColour) -> Annotation {
    Annotation::new(
        Caret {
            page: start.0,
            char: start.1,
        },
        Caret {
            page: end.0,
            char: end.1,
        },
        colour,
    )
}

/// A history entry: just a place on a page.
fn point(page: usize) -> Place {
    Place::Point(DocPoint {
        page,
        x: 10.0,
        y: 20.5,
    })
}

/// The state `store` has for `key`.
fn loaded(store: &Store, key: &DocKey) -> Option<DocState> {
    store.load(key.clone()).1
}

/// The slot `store` gives `key`.
fn slot(store: &Store, key: &DocKey) -> Slot {
    store.load(key.clone()).0
}

fn docs(dir: &TempDir) -> PathBuf {
    dir.path().join("docs")
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn set_age(path: &Path, seconds_ago: u64) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(seconds_ago))
        .unwrap();
}

#[test]
fn save_then_load() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    assert_eq!(loaded(&store, &key), Some(state(3)));
}

/// Looking it up asks the file system, which can take seconds on a share.
#[cfg(unix)]
#[test]
fn a_key_takes_its_path_as_given() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(&dir.path().join("state"));
    let link = dir.path().join("link.pdf");
    std::os::unix::fs::symlink(file(&dir, "real.pdf"), &link).unwrap();
    let mut state = state(3);
    // With a place: another document's window only lends its size.
    state.frame = Some(Frame {
        x: Some(10.0),
        y: Some(20.0),
        ..Frame::sized(700.0, 800.0)
    });
    let key = DocKey::new(b"pdf", &link);
    store.save(&slot(&store, &key), &state).unwrap();
    assert_eq!(store.frame_for(&link), state.frame);
}

#[test]
fn a_sized_frame_equals_itself() {
    let frame = Frame::sized(700.0, 800.0);
    assert_eq!(frame, Frame::sized(700.0, 800.0));
    assert!(!frame.has_position());
    assert!(frame.has_size());
}

#[test]
fn a_frame_round_trips_with_the_state() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        frame: Some(Frame {
            x: Some(40.0),
            y: Some(60.0),
            width: 700.0,
            height: 800.0,
            maximized: false,
        }),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key), Some(saved));
}

#[test]
fn a_maximized_frame_round_trips_with_the_state() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        frame: Some(Frame {
            x: Some(40.0),
            y: Some(60.0),
            width: 700.0,
            height: 800.0,
            maximized: true,
        }),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key), Some(saved));
    let text = fs::read_to_string(docs(&dir).join(key.file_name())).unwrap();
    let frame_table = text.split("[frame]").nth(1).unwrap();
    assert!(frame_table.contains("maximized = true"), "{text}");
}

#[test]
fn a_frame_without_a_place_round_trips() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        frame: Some(Frame::sized(700.0, 800.0)),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key), Some(saved));
    let text = fs::read_to_string(docs(&dir).join(key.file_name())).unwrap();
    assert!(text.contains("[frame]"), "{text}");
    // The top level also has the view's x/y; only the frame table must
    // have neither.
    let frame_table = text.split("[frame]").nth(1).unwrap();
    assert!(!frame_table.contains("x = "), "{text}");
    assert!(!frame_table.contains("y = "), "{text}");
    assert!(frame_table.contains("width = 700.0"), "{text}");
}

#[test]
fn entries_without_a_frame_load_none() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    assert_eq!(loaded(&store, &key).unwrap().frame, None);
    let text = fs::read_to_string(docs(&dir).join(key.file_name())).unwrap();
    assert!(!text.contains("[frame]"), "{text}");
}

#[test]
fn a_frame_without_a_size_is_dropped_on_load() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        frame: Some(Frame::sized(700.0, 800.0)),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();
    let file = docs(&dir).join(key.file_name());
    let text = fs::read_to_string(&file)
        .unwrap()
        .replace("width = 700.0", "width = 0.0");
    fs::write(&file, text).unwrap();
    assert_eq!(loaded(&store, &key).unwrap().frame, None);
}

#[test]
fn an_entry_with_a_damaged_frame_still_loads() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        frame: Some(Frame::sized(700.0, 800.0)),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();
    let file = docs(&dir).join(key.file_name());
    let text = fs::read_to_string(&file).unwrap();
    let text = text
        .lines()
        .filter(|line| !line.starts_with("width = "))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&file, text).unwrap();
    assert_eq!(loaded(&store, &key), Some(state(3)));
}

#[test]
fn a_frame_precedes_the_pages_table() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        frame: Some(Frame::sized(700.0, 800.0)),
        transforms: PageTransforms::from_records([(
            0,
            PageTransform {
                rotation: Rotation::R90,
                ..PageTransform::default()
            },
        )]),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();
    let text = fs::read_to_string(docs(&dir).join(key.file_name())).unwrap();
    let frame = text.find("[frame]").unwrap();
    let pages = text.find("[[pages]]").unwrap();
    assert!(frame < pages, "{text}");
    assert_eq!(loaded(&store, &key), Some(saved));
}

#[test]
fn an_entry_from_before_frames_still_loads() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    store.flush();
    let file = docs(&dir).join(key.file_name());
    let text = fs::read_to_string(&file).unwrap();
    // An old entry carried the name of its window file; serde ignores it.
    let text = format!("{text}\nwindow = \"{}\"\n", "a".repeat(64));
    fs::write(&file, text).unwrap();
    assert_eq!(loaded(&store, &key), Some(state(3)));
}

#[test]
fn rekey_moves_state_and_keeps_the_frame() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let before = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let mut slot = slot(&store, &before);
    let frame = Some(Frame::sized(700.0, 800.0));
    store.save(&slot, &DocState { frame, ..state(1) }).unwrap();
    store.flush();
    let after = DocKey::new(b"pdf a, recompiled", Path::new("/papers/a.pdf"));
    store.rekey(&mut slot, after.clone());
    assert_eq!(loaded(&store, &after).unwrap().frame, frame);
}

/// Saves a document of `bytes` at `path` with its window at `frame`.
fn save_at(store: &Store, bytes: &[u8], path: &Path, frame: Frame) {
    let key = DocKey::new(bytes, path);
    let saved = DocState {
        frame: Some(frame),
        ..state(0)
    };
    store.save(&slot(store, &key), &saved).unwrap();
}

#[test]
fn the_frame_for_a_path_is_the_one_saved_for_it() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(&dir.path().join("state"));
    let a = file(&dir, "a.pdf");
    let frame = Frame {
        x: Some(40.0),
        y: Some(60.0),
        width: 700.0,
        height: 800.0,
        maximized: false,
    };
    save_at(&store, b"pdf a", &a, frame);
    save_at(
        &store,
        b"pdf b",
        Path::new("/papers/b.pdf"),
        Frame::sized(500.0, 600.0),
    );
    assert_eq!(store.frame_for(&a), Some(frame));
}

#[test]
fn an_unknown_path_gets_the_last_windows_size() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let unknown = Path::new("/papers/new.pdf");
    assert_eq!(store.frame_for(unknown), None);
    let frame = Frame {
        x: Some(40.0),
        y: Some(60.0),
        width: 700.0,
        height: 800.0,
        maximized: true,
    };
    save_at(&store, b"pdf a", Path::new("/papers/a.pdf"), frame);
    assert_eq!(store.frame_for(unknown), Some(Frame::sized(700.0, 800.0)));
}

#[test]
fn last_frame_is_the_newest_usable_size() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let old = DocKey::new(b"pdf old", Path::new("/papers/old.pdf"));
    let new = DocKey::new(b"pdf new", Path::new("/papers/new.pdf"));
    let framed = |width: f32, height: f32| DocState {
        frame: Some(Frame::sized(width, height)),
        ..state(1)
    };
    store
        .save(&slot(&store, &old), &framed(700.0, 800.0))
        .unwrap();
    store
        .save(&slot(&store, &new), &framed(500.0, 600.0))
        .unwrap();
    store.flush();
    set_age(&docs(&dir).join(old.file_name()), 100);
    assert_eq!(store.last_frame(), Some(Frame::sized(500.0, 600.0)));
}

#[test]
fn last_frame_skips_entries_without_one() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let framed = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let bare = DocKey::new(b"pdf b", Path::new("/papers/b.pdf"));
    store
        .save(
            &slot(&store, &framed),
            &DocState {
                frame: Some(Frame::sized(700.0, 800.0)),
                ..state(1)
            },
        )
        .unwrap();
    store.save(&slot(&store, &bare), &state(2)).unwrap();
    store.flush();
    set_age(&docs(&dir).join(framed.file_name()), 100);
    assert_eq!(store.last_frame(), Some(Frame::sized(700.0, 800.0)));
}

#[test]
fn gapless_round_trips() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let mut doc = state(3);
    doc.view.gapless = true;
    store.save(&slot(&store, &key), &doc).unwrap();
    assert!(loaded(&store, &key).unwrap().view.gapless);
}

#[test]
fn entries_without_gapless_open_with_gaps() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(2)).unwrap();
    store.flush();
    let path = docs(&dir).join(key.file_name());
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("gapless = false"), "{text}");
    let text = text.replace("gapless = false\n", "");
    fs::write(&path, text).unwrap();
    assert!(!loaded(&store, &key).unwrap().view.gapless);
}

#[test]
fn missing_entry_loads_none() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    assert_eq!(loaded(&store, &key), None);
}

#[test]
fn moved_file_found_by_hash() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let old = DocKey::new(b"pdf a", Path::new("/old/a.pdf"));
    store.save(&slot(&store, &old), &state(2)).unwrap();
    let moved = DocKey::new(b"pdf a", Path::new("/new/a.pdf"));
    assert_eq!(loaded(&store, &moved), Some(state(2)));
}

#[test]
fn path_fallback_refiles_state_and_keeps_frame() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let before = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let slot_before = slot(&store, &before);
    let frame = Some(Frame::sized(700.0, 800.0));
    store
        .save(&slot_before, &DocState { frame, ..state(4) })
        .unwrap();

    let edited = DocKey::new(b"pdf a, edited", Path::new("/papers/a.pdf"));
    let (_, restored) = store.load(edited.clone());
    assert_eq!(restored.unwrap().frame, frame);
    store.flush();
    assert_eq!(names(&docs(&dir)), vec![edited.file_name()]);
}

#[test]
fn load_by_path_is_edited() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let before = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &before), &state(4)).unwrap();
    assert!(!slot(&store, &before).edited());
    let edited = DocKey::new(b"pdf a, edited", Path::new("/papers/a.pdf"));
    assert!(slot(&store, &edited).edited());
}

#[test]
fn garbage_and_unknown_version_ignored() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let a = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let b = DocKey::new(b"pdf b", Path::new("/papers/b.pdf"));
    fs::create_dir_all(docs(&dir)).unwrap();
    fs::write(docs(&dir).join(a.file_name()), "not toml {{").unwrap();
    store.save(&slot(&store, &b), &state(1)).unwrap();
    store.flush();
    let path = docs(&dir).join(b.file_name());
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("version = 1", "version = 2");
    fs::write(&path, text).unwrap();
    assert_eq!(loaded(&store, &a), None);
    assert_eq!(loaded(&store, &b), None);
}

#[test]
fn save_leaves_no_temp_file() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(0)).unwrap();
    store.save(&slot(&store, &key), &state(1)).unwrap();
    store.flush();
    assert_eq!(names(&docs(&dir)), vec![key.file_name()]);
}

#[test]
fn prune_removes_stale_temps() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(1)).unwrap();
    store.flush();
    // What a save that failed mid-write, or was killed, leaves behind: the
    // entry's temp, the frame's, and the two lists'.
    let temps = [
        docs(&dir).join(format!("{}.tmp-999", key.hex())),
        docs(&dir).join(format!("{}.frame-tmp-999", key.hex())),
        dir.path().join("open.toml.tmp-999"),
        dir.path().join("recent.toml.tmp-999"),
    ];
    for temp in &temps {
        fs::write(temp, "half a state").unwrap();
        set_age(temp, 2 * 60 * 60);
    }
    store.prune(10);
    assert_eq!(names(&docs(&dir)), vec![key.file_name()]);
    for temp in &temps {
        assert!(!temp.exists(), "{} left behind", temp.display());
    }
}

#[test]
fn prune_keeps_a_temp_a_save_is_using() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(1)).unwrap();
    store.flush();
    // Another instance may be writing this one now, so it is not swept.
    let temp = docs(&dir).join(format!("{}.tmp-999", key.hex()));
    fs::write(&temp, "half a state").unwrap();
    store.prune(10);
    assert!(temp.exists());
}

#[test]
fn prune_keeps_what_it_cannot_read_in_full() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let newer = DocKey::new(b"newer", Path::new("/papers/newer.pdf"));
    let lost = DocKey::new(b"lost", Path::new("/papers/lost.pdf"));
    store.save(&slot(&store, &newer), &state(1)).unwrap();
    store.save(&slot(&store, &lost), &state(1)).unwrap();
    store.flush();
    // One that isn't TOML, and one whose only highlight can't be read, so
    // that it looks like an entry without any.
    let broken = docs(&dir).join(format!("{}.toml", "a".repeat(64)));
    fs::write(&broken, "not toml {{").unwrap();
    append(&dir, &lost, "[[highlights]]\nstart_part = 1\n");
    let copy = docs(&dir).join(format!("{}.toml.damaged", "b".repeat(64)));
    fs::write(&copy, "not toml {{").unwrap();
    let before = names(&docs(&dir));
    for file in [&broken, &file_of(&dir, &lost), &copy] {
        set_age(file, 2 * 60 * 60);
    }
    store.prune(1);
    assert_eq!(names(&docs(&dir)), before);
}

#[test]
fn prune_keeps_an_old_entry_with_highlights() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let annotated = DocKey::new(b"annotated", Path::new("/papers/annotated.pdf"));
    let plain = DocKey::new(b"plain", Path::new("/papers/plain.pdf"));
    let newer = DocKey::new(b"newer", Path::new("/papers/newer.pdf"));
    let saved = DocState {
        annotations: vec![highlight((1, 3), (1, 9), HighlightColour::Yellow)],
        ..state(4)
    };
    store.save(&slot(&store, &annotated), &saved).unwrap();
    store.save(&slot(&store, &plain), &state(2)).unwrap();
    store.save(&slot(&store, &newer), &state(3)).unwrap();
    store.flush();
    set_age(&docs(&dir).join(annotated.file_name()), 300);
    set_age(&docs(&dir).join(plain.file_name()), 200);
    store.prune(1);
    assert_eq!(loaded(&store, &annotated), Some(saved));
    assert_eq!(loaded(&store, &plain), None, "kept an unannotated entry");
    assert!(loaded(&store, &newer).is_some(), "dropped the newest entry");
}

#[test]
fn prune_keeps_an_old_entry_with_pins() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let annotated = DocKey::new(b"annotated", Path::new("/papers/annotated.pdf"));
    let newer = DocKey::new(b"newer", Path::new("/papers/newer.pdf"));
    let saved = DocState {
        pins: Pins::from_sorted([2, 7]),
        ..state(4)
    };
    store.save(&slot(&store, &annotated), &saved).unwrap();
    store.save(&slot(&store, &newer), &state(3)).unwrap();
    store.flush();
    set_age(&docs(&dir).join(annotated.file_name()), 300);
    store.prune(1);
    assert_eq!(loaded(&store, &annotated), Some(saved));
    assert!(loaded(&store, &newer).is_some(), "dropped the newest entry");
}

#[test]
fn prune_removes_the_old_window_and_frame_files() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(1)).unwrap();
    store.flush();
    let window = docs(&dir).join(format!("{}.window.ron", key.hex()));
    let frame = docs(&dir).join(format!("{}.frame.toml", key.hex()));
    let entry = docs(&dir).join(key.file_name());
    for path in [&window, &frame] {
        fs::write(path, "old").unwrap();
        set_age(path, 2 * 60 * 60);
    }
    set_age(&entry, 2 * 60 * 60);
    store.prune(10);
    assert!(!window.exists(), "left the old window file");
    assert!(!frame.exists(), "left the old frame file");
    assert!(entry.exists(), "took the entry");
}

#[test]
fn prune_keeps_a_fresh_old_window_file() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(1)).unwrap();
    store.flush();
    let window = docs(&dir).join(format!("{}.window.ron", key.hex()));
    fs::write(&window, "being written by an old noido").unwrap();
    store.prune(10);
    assert!(window.exists(), "swept a file an old noido may be writing");
}

#[test]
fn a_failed_rename_takes_its_temp_file_with_it() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let slot = slot(&store, &key);
    // A directory where the entry belongs: the rename cannot land.
    fs::create_dir_all(docs(&dir).join(key.file_name())).unwrap();
    store.save(&slot, &state(1)).unwrap();
    store.flush();
    assert!(store.take_failure(&slot), "the failed save was not told");
    assert_eq!(names(&docs(&dir)), vec![key.file_name()]);
}

#[test]
fn prune_keeps_newest() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let keys: Vec<DocKey> = (0..5u8)
        .map(|i| DocKey::new(&[i], Path::new(&format!("/papers/{i}.pdf"))))
        .collect();
    for (i, key) in keys.iter().enumerate() {
        let slot = slot(&store, key);
        store.save(&slot, &state(i)).unwrap();
        store.flush();
        set_age(&docs(&dir).join(key.file_name()), 100 - i as u64 * 10);
    }
    store.prune(2);
    let mut expected = vec![];
    for key in &keys[3..] {
        expected.push(key.file_name());
    }
    expected.sort();
    assert_eq!(names(&docs(&dir)), expected);
}

#[test]
fn sidebar_round_trips() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        sidebar: SidebarState {
            open: true,
            width: 312.5,
            ..Default::default()
        },
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key), Some(saved));
}

#[test]
fn the_preset_round_trips() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"# a", Path::new("/papers/a.md"));
    let saved = DocState {
        preset: Some(PresetId::a4()),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key), Some(saved));
    assert!(written(&dir, &key).contains("preset = \"a4\""));
}

#[test]
fn no_preset_writes_no_key() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    assert_eq!(loaded(&store, &key).unwrap().preset, None);
    assert!(!written(&dir, &key).contains("preset"));
}

#[test]
fn a_preset_that_is_no_text_goes_once_another_is_chosen() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"# a", key_path());
    let (store, _) = damaged(&dir, &key, |text| {
        with_field(&text, "preset", "preset = 3").into_bytes()
    });
    let (slot, loaded) = store.load(key.clone());
    let chosen = DocState {
        preset: Some(PresetId::a4()),
        ..loaded.unwrap()
    };
    store.save(&slot, &chosen).unwrap();
    store.flush();
    let text = fs::read_to_string(file_of(&dir, &key)).unwrap();
    assert!(text.contains("preset = \"a4\""), "{text}");
    assert_eq!(copies(&dir).len(), 1);
}

#[test]
fn sidebar_tab_round_trips() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    // Results are never saved: the tab before them is.
    let saved = DocState {
        sidebar: SidebarState {
            tab: SidebarTab::Results,
            last: SidebarTab::Outline,
            ..Default::default()
        },
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    let sidebar = loaded(&store, &key).unwrap().sidebar;
    assert_eq!(sidebar.tab, SidebarTab::Outline);
    assert_eq!(sidebar.last, SidebarTab::Outline);
}

#[test]
fn old_files_and_unknown_tabs_give_thumbnails() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    fs::create_dir_all(docs(&dir)).unwrap();
    let file = docs(&dir).join(key.file_name());
    let head = "version = 1\npath = \"/papers/a.pdf\"\nsaved = 0\nzoom = \"custom\"\n\
         scale = 1.5\ncontinuous = false\ndual = true\npage = 3\nx = 10.0\ny = 20.5\n";
    for extra in [
        "",
        "sidebar_tab = \"bookmarks\"\n",
        "sidebar_tab = \"results\"\n",
    ] {
        fs::write(&file, format!("{head}{extra}")).unwrap();
        let sidebar = loaded(&store, &key).unwrap().sidebar;
        assert_eq!(sidebar.tab, SidebarTab::Thumbnails, "{extra:?}");
        assert_eq!(sidebar.last, SidebarTab::Thumbnails, "{extra:?}");
    }
}

#[test]
fn pins_round_trip_and_stay_sorted() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        pins: Pins::from_sorted([9, 2, 5]),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(
        loaded(&store, &key).unwrap().pins,
        Pins::from_sorted([2, 5, 9])
    );
}

#[test]
fn no_pins_write_no_key() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    store.flush();
    let text = fs::read_to_string(docs(&dir).join(key.file_name())).unwrap();
    assert!(!text.contains("pins"), "{text}");
}

#[test]
fn duplicate_pins_are_dropped_on_load() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let state = state(3);
    store.save(&slot(&store, &key), &state).unwrap();
    store.flush();
    let file = docs(&dir).join(key.file_name());
    fs::write(
        &file,
        format!("{}\npins = [7, 2, 7]\n", fs::read_to_string(&file).unwrap()),
    )
    .unwrap();
    assert_eq!(
        loaded(&store, &key).unwrap().pins,
        Pins::from_sorted([2, 7])
    );
}

fn turned(rotation: Rotation) -> PageTransform {
    PageTransform {
        rotation,
        ..PageTransform::default()
    }
}

#[test]
fn rotations_round_trip() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        transforms: PageTransforms::from_records([
            (3, turned(Rotation::R90)),
            (0, turned(Rotation::R270)),
            (8, turned(Rotation::R180)),
        ]),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key).unwrap().transforms, saved.transforms);
}

#[test]
fn rotations_are_written_as_a_pages_table() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        transforms: PageTransforms::from_records([(3, turned(Rotation::R90))]),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();
    let text = fs::read_to_string(docs(&dir).join(key.file_name())).unwrap();
    assert!(text.contains("[[pages]]"), "{text}");
    assert!(text.contains("page = 3"), "{text}");
    assert!(text.contains("rotation = 90"), "{text}");
}

#[test]
fn no_rotations_write_no_pages_table() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    store.flush();
    let text = fs::read_to_string(docs(&dir).join(key.file_name())).unwrap();
    assert!(!text.contains("[[pages]]"), "{text}");
}

fn scaling_on() -> PageTransforms {
    let mut transforms = PageTransforms::from_records([(2, turned(Rotation::R90))]);
    transforms.set_scale_to_fit(true);
    transforms
}

fn written(dir: &TempDir, key: &DocKey) -> String {
    fs::read_to_string(docs(dir).join(key.file_name())).unwrap()
}

#[test]
fn scale_to_fit_round_trips() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        transforms: scaling_on(),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();
    assert!(written(&dir, &key).contains("scale_to_fit = true"));
    let transforms = loaded(&store, &key).unwrap().transforms;
    assert!(transforms.scale_to_fit());
    assert_eq!(transforms, saved.transforms);
}

#[test]
fn scale_to_fit_without_rotations_round_trips() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let mut transforms = PageTransforms::default();
    transforms.set_scale_to_fit(true);
    let saved = DocState {
        transforms,
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();
    let text = written(&dir, &key);
    assert!(text.contains("scale_to_fit = true"), "{text}");
    assert!(!text.contains("[[pages]]"), "{text}");
    let transforms = loaded(&store, &key).unwrap().transforms;
    assert!(transforms.scale_to_fit());
    assert_eq!(transforms, saved.transforms);
}

#[test]
fn files_without_the_key_load_with_scale_to_fit_off() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    write_old_entry(&dir, &key);
    assert!(!loaded(&store, &key).unwrap().transforms.scale_to_fit());
}

#[test]
fn scale_to_fit_off_writes_no_key() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    store.flush();
    assert!(!written(&dir, &key).contains("scale_to_fit"));
}

#[test]
fn scales_are_not_written() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let scaled = |rotation| PageTransform {
        rotation,
        scale: 0.5,
    };
    let saved = DocState {
        transforms: PageTransforms::from_records([
            (1, scaled(Rotation::R0)),
            (4, scaled(Rotation::R90)),
        ]),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();
    let text = written(&dir, &key);
    assert_eq!(text.matches("[[pages]]").count(), 1, "{text}");
    assert!(text.contains("page = 4"), "{text}");
    assert!(!text.contains("scale = 0.5"), "{text}");
    assert_eq!(
        loaded(&store, &key).unwrap().transforms,
        PageTransforms::from_records([(4, turned(Rotation::R90))])
    );
}

#[test]
fn odd_angles_are_dropped_on_load() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    store.flush();
    let file = docs(&dir).join(key.file_name());
    fs::write(
        &file,
        format!(
            "{}\n[[pages]]\npage = 1\nrotation = 45\n\n[[pages]]\npage = 2\nrotation = 0\n\n[[pages]]\npage = 4\nrotation = 270\n",
            fs::read_to_string(&file).unwrap()
        ),
    )
    .unwrap();
    assert_eq!(
        loaded(&store, &key).unwrap().transforms,
        PageTransforms::from_records([(4, turned(Rotation::R270))])
    );
}

/// Adds `rows` where a hand edit appends to the pages table: at the end of
/// the entry, which is where TOML puts an array of tables.
fn append(dir: &TempDir, key: &DocKey, rows: &str) {
    let file = docs(dir).join(key.file_name());
    let mut text = fs::read_to_string(&file).unwrap();
    text.push('\n');
    text.push_str(rows);
    fs::write(&file, text).unwrap();
}

#[test]
fn an_angle_in_another_type_is_read() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    store.flush();
    append(
        &dir,
        &key,
        "[[pages]]\npage = 1\nrotation = 90.0\n\n[[pages]]\npage = 2\nrotation = \"180\"\n\n\n[[pages]]\npage = 3\nrotation = 270\n",
    );
    assert_eq!(
        loaded(&store, &key).unwrap().transforms,
        PageTransforms::from_records([
            (1, turned(Rotation::R90)),
            (2, turned(Rotation::R180)),
            (3, turned(Rotation::R270)),
        ])
    );
}

#[test]
fn an_unreadable_angle_keeps_the_rest_of_the_entry() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        annotations: vec![highlight((1, 3), (1, 9), HighlightColour::Yellow)],
        pins: Pins::from_sorted([2, 7]),
        history: History::from_parts(vec![point(1), point(7)], vec![point(9)]),
        pagelet: Some(Pagelet {
            x: 12.0,
            y: 34.0,
            width: 400.0,
            page: Some(point_on(4)),
        }),
        transforms: PageTransforms::from_records([(4, turned(Rotation::R270))]),
        ..state(5)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();
    append(
        &dir,
        &key,
        "[[pages]]\npage = 1\nrotation = \"east\"\n\n[[pages]]\npage = 2\nrotation = true\n\n[[pages]]\npage = 3\n\n[[pages]]\npage = 5\nrotation = 90.5\n",
    );
    assert_eq!(loaded(&store, &key), Some(saved));
}

#[test]
fn an_entry_without_a_readable_path_is_still_refused() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    store.flush();
    // A page row is bad, and so is the path: rows and the view's fields are
    // repairable, and another field that is still wrong ends the entry.
    let file = docs(&dir).join(key.file_name());
    let text = fs::read_to_string(&file)
        .unwrap()
        .replace("path = \"/papers/a.pdf\"", "path = 3");
    fs::write(
        &file,
        format!("{text}\n[[pages]]\npage = \"x\"\nrotation = 90\n"),
    )
    .unwrap();
    assert_eq!(loaded(&store, &key), None);
}

#[test]
fn a_row_whose_page_is_unreadable_drops_only_itself() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        annotations: vec![highlight((1, 3), (1, 9), HighlightColour::Yellow)],
        pins: Pins::from_sorted([2, 7]),
        transforms: PageTransforms::from_records([(6, turned(Rotation::R90))]),
        ..state(4)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();
    append(
        &dir,
        &key,
        "[[pages]]\npage = \"two\"\nrotation = 90\n\n[[pages]]\npage = -1\nrotation = 180\n",
    );
    assert_eq!(loaded(&store, &key), Some(saved));
}

#[test]
fn an_entry_whose_page_rows_all_fail_still_loads() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        annotations: vec![highlight((2, 4), (2, 8), HighlightColour::Pink)],
        transforms: PageTransforms::from_records([(4, turned(Rotation::R180))]),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();
    append(
        &dir,
        &key,
        "[[pages]]\npage = \"x\"\nrotation = 90\n\n[[pages]]\npage = 1\nrotation = \"east\"\n",
    );
    assert_eq!(loaded(&store, &key), Some(saved));
}

#[test]
fn a_negative_or_full_angle_is_dropped() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        annotations: vec![highlight((1, 3), (1, 9), HighlightColour::Blue)],
        transforms: PageTransforms::from_records([(3, turned(Rotation::R90))]),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();
    append(
        &dir,
        &key,
        "[[pages]]\npage = 1\nrotation = -90\n\n[[pages]]\npage = 2\nrotation = 360\n",
    );
    assert_eq!(loaded(&store, &key), Some(saved));
}

#[test]
fn an_angle_of_another_type_drops_only_its_row() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        annotations: vec![highlight((1, 3), (1, 9), HighlightColour::Green)],
        transforms: PageTransforms::from_records([
            (7, turned(Rotation::R90)),
            (8, turned(Rotation::R270)),
            (10, turned(Rotation::R90)),
            (11, turned(Rotation::R270)),
        ]),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();
    append(
        &dir,
        &key,
        "[[pages]]\npage = 1\nrotation = nan\n\n\
         [[pages]]\npage = 2\nrotation = inf\n\n\
         [[pages]]\npage = 3\nrotation = 65535\n\n\
         [[pages]]\npage = 4\nrotation = 1979-05-27T07:32:00Z\n\n\
         [[pages]]\npage = 5\nrotation = [90]\n\n\
         [[pages]]\npage = 6\nrotation = { degrees = 90 }\n\n\
         [[pages]]\npage = 9\nrotation = 99999999999999999999\n\n\
         [[pages]]\npage = 10\nrotation = \"+90\"\n\n\
         [[pages]]\npage = 11\nrotation = \" 270 \"\n",
    );
    assert_eq!(loaded(&store, &key), Some(saved));
}

#[test]
fn files_without_pages_load_without_transforms() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    write_old_entry(&dir, &key);
    assert_eq!(
        loaded(&store, &key).unwrap().transforms,
        PageTransforms::default()
    );
}

#[test]
fn the_pagelets_place_round_trips() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        pagelet: Some(Pagelet {
            x: 12.0,
            y: 34.0,
            width: 400.0,
            page: Some(point_on(4)),
        }),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(
        loaded(&store, &key).unwrap().pagelet,
        Some(Pagelet {
            x: 12.0,
            y: 34.0,
            width: 400.0,
            page: Some(point_on(4)),
        })
    );
}

#[test]
fn a_closed_pagelets_place_has_no_page() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        pagelet: Some(Pagelet {
            x: 1.0,
            y: 2.0,
            width: 3.0,
            page: None,
        }),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();
    let text = fs::read_to_string(docs(&dir).join(key.file_name())).unwrap();
    let pagelet = text.split("[pagelet]").nth(1).expect("a [pagelet] table");
    assert!(!pagelet.contains("page ="), "{pagelet}");
    assert_eq!(loaded(&store, &key).unwrap().pagelet.unwrap().page, None);
}

#[test]
fn no_pagelet_writes_no_key() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    store.flush();
    let text = fs::read_to_string(docs(&dir).join(key.file_name())).unwrap();
    assert!(!text.contains("pagelet"), "{text}");
}

#[test]
fn the_pins_tab_is_saved_and_restored() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let mut state = state(3);
    state.sidebar.choose(SidebarTab::Pins);
    store.save(&slot(&store, &key), &state).unwrap();
    let sidebar = loaded(&store, &key).unwrap().sidebar;
    assert_eq!(
        (sidebar.tab, sidebar.last),
        (SidebarTab::Pins, SidebarTab::Pins)
    );
}

#[test]
fn odd_pages_right_round_trips() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let mut saved = state(3);
    saved.view.odd_left = false;
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key), Some(saved));
}

#[test]
fn v1_file_without_sidebar_loads_defaults() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    fs::create_dir_all(docs(&dir)).unwrap();
    fs::write(
        docs(&dir).join(key.file_name()),
        "version = 1\npath = \"/papers/a.pdf\"\nsaved = 0\nzoom = \"custom\"\n\
         scale = 1.5\ncontinuous = false\ndual = true\npage = 3\nx = 10.0\ny = 20.5\n",
    )
    .unwrap();
    assert_eq!(loaded(&store, &key), Some(state(3)));
}

/// Writes a version 1 entry for `key` by hand, as noido wrote before
/// entries named their window file.
fn write_old_entry(dir: &TempDir, key: &DocKey) {
    fs::create_dir_all(docs(dir)).unwrap();
    fs::write(
        docs(dir).join(key.file_name()),
        "version = 1\npath = \"/papers/a.pdf\"\nsaved = 0\nzoom = \"custom\"\n\
         scale = 1.5\ncontinuous = false\ndual = true\npage = 3\nx = 10.0\ny = 20.5\n",
    )
    .unwrap();
}

#[test]
fn rekey_without_state_file_is_fine() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let a = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let b = DocKey::new(b"pdf b", Path::new("/papers/a.pdf"));
    let mut slot = slot(&store, &a);
    store.rekey(&mut slot, b.clone());
    store.save(&slot, &state(1)).unwrap();
    assert_eq!(loaded(&store, &b), Some(state(1)));
}

#[test]
fn history_is_saved_and_loaded() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        history: History::from_parts(vec![point(1), point(7)], vec![point(9)]),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key), Some(saved));
}

#[test]
fn an_old_history_entry_loads_as_its_point() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    fs::create_dir_all(docs(&dir)).unwrap();
    // A `[[back]]` written before history entries were just a point: the
    // extra view fields are ignored and only page/x/y are kept.
    fs::write(
        docs(&dir).join(key.file_name()),
        "version = 1\npath = \"/papers/a.pdf\"\nsaved = 0\nzoom = \"custom\"\n\
         scale = 1.5\ncontinuous = false\ndual = true\nodd_left = true\npage = 3\n\
         x = 10.0\ny = 20.5\nsidebar_open = true\nsidebar_width = 300.0\n\
         window = \"abc\"\n\
         [[back]]\nzoom = \"fit-page\"\nscale = 1.7843966\ncontinuous = true\n\
         dual = false\nodd_left = false\npage = 50\nx = 288.0\ny = 411.3435\n",
    )
    .unwrap();
    let expected = DocState {
        sidebar: SidebarState {
            open: true,
            width: 300.0,
            ..Default::default()
        },
        history: History::from_parts(
            vec![Place::Point(DocPoint {
                page: 50,
                x: 288.0,
                y: 411.3435,
            })],
            vec![],
        ),
        ..state(3)
    };
    assert_eq!(loaded(&store, &key), Some(expected));
}

#[test]
fn a_file_without_history_loads() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    fs::create_dir_all(docs(&dir)).unwrap();
    fs::write(
        docs(&dir).join(key.file_name()),
        "version = 1\npath = \"/papers/a.pdf\"\nsaved = 0\nzoom = \"custom\"\n\
         scale = 1.5\ncontinuous = false\ndual = true\nodd_left = true\npage = 3\n\
         x = 10.0\ny = 20.5\nsidebar_open = true\nsidebar_width = 300.0\n\
         window = \"abc\"\n",
    )
    .unwrap();
    let expected = DocState {
        sidebar: SidebarState {
            open: true,
            width: 300.0,
            ..Default::default()
        },
        ..state(3)
    };
    assert_eq!(loaded(&store, &key), Some(expected));
}

#[test]
fn highlights_round_trip() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        annotations: vec![
            highlight((0, 3), (0, 9), HighlightColour::Yellow),
            highlight((1, 0), (3, 5), HighlightColour::Green),
            highlight((2, 10), (2, 12), HighlightColour::Blue),
            highlight((4, 1), (4, 2), HighlightColour::Pink),
            highlight((5, 7), (6, 0), HighlightColour::Purple),
        ],
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key), Some(saved));

    let text = fs::read_to_string(docs(&dir).join(key.file_name())).unwrap();
    for colour in ["yellow", "green", "blue", "pink", "purple"] {
        assert!(text.contains(&format!("colour = \"{colour}\"")), "{text}");
    }
}

#[test]
fn entries_without_highlights_load_empty() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    store.flush();

    let text = fs::read_to_string(docs(&dir).join(key.file_name())).unwrap();
    assert!(!text.contains("[[highlights]]"), "{text}");
    let restored = loaded(&store, &key).unwrap();
    assert!(restored.annotations.is_empty());
}

#[test]
fn malformed_highlight_ranges_are_dropped_on_load() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        annotations: vec![highlight((1, 0), (2, 4), HighlightColour::Blue)],
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();

    let file = docs(&dir).join(key.file_name());
    let mut text = fs::read_to_string(&file).unwrap();
    text.push_str(
        "[[highlights]]\nstart_page = 2\nstart_char = 5\nend_page = 1\nend_char = 0\n\
         colour = \"yellow\"\n",
    );
    fs::write(&file, text).unwrap();

    assert_eq!(loaded(&store, &key), Some(saved));
}

#[test]
fn highlights_from_before_parts_still_load() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    store.flush();

    let file = docs(&dir).join(key.file_name());
    let mut text = fs::read_to_string(&file).unwrap();
    text.push_str(
        "[[highlights]]\nstart_page = 3\nstart_char = 120\nend_page = 3\nend_char = 164\n\
         colour = \"yellow\"\n",
    );
    fs::write(&file, text).unwrap();

    let restored = loaded(&store, &key).unwrap();
    assert_eq!(restored.annotations.len(), 1);
    let h = &restored.annotations[0];
    assert_eq!(h.span().0, Location { part: 3, char: 120 });
    assert_eq!(h.span().1, Location { part: 3, char: 164 });
    assert_eq!(h.quote, None);
    assert!(!h.orphaned);
}

#[test]
fn highlights_save_with_part_names() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let saved = DocState {
        annotations: vec![highlight((3, 120), (3, 164), HighlightColour::Yellow)],
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();

    let text = fs::read_to_string(docs(&dir).join(key.file_name())).unwrap();
    assert!(text.contains("start_part = 3"), "{text}");
    assert!(text.contains("end_part = 3"), "{text}");
    for absent in [
        "start_page",
        "end_page",
        "quote",
        "prefix",
        "suffix",
        "orphaned",
    ] {
        assert!(!text.contains(absent), "{absent} in {text}");
    }
}

#[test]
fn quote_and_orphan_round_trip() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let mut h = highlight((1, 4), (1, 14), HighlightColour::Green);
    h.quote = Some(Quote {
        exact: "the nature".into(),
        prefix: "Liberty: ".into(),
        suffix: " of power".into(),
    });
    h.orphaned = true;
    let saved = DocState {
        annotations: vec![h],
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    store.flush();

    let text = fs::read_to_string(docs(&dir).join(key.file_name())).unwrap();
    assert!(text.contains("quote = \"the nature\""), "{text}");
    assert!(text.contains("orphaned = true"), "{text}");
    assert_eq!(loaded(&store, &key), Some(saved));
}

#[test]
fn open_documents_round_trip() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(&dir.path().join("fresh"));
    let paths = vec![PathBuf::from("/b.pdf"), PathBuf::from("/a b/ä.pdf")];
    store.save_open(&paths).unwrap();
    assert_eq!(store.load_open(), paths);
    store.save_open(&[]).unwrap();
    assert_eq!(store.load_open(), Vec::<PathBuf>::new());
}

#[test]
fn no_open_list_is_empty() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    assert!(store.load_open().is_empty());
    fs::write(dir.path().join("open.toml"), "not [ toml").unwrap();
    assert!(store.load_open().is_empty());
}

/// A file on disk named `name`, by its canonical path, which is how the
/// recent list knows it.
fn file(dir: &TempDir, name: &str) -> PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, name).unwrap();
    fs::canonicalize(path).unwrap()
}

#[test]
fn recent_files_are_newest_first() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(&dir.path().join("fresh"));
    let a = file(&dir, "a.pdf");
    let b = file(&dir, "b.pdf");
    store.note_recent(&a).unwrap();
    store.note_recent(&b).unwrap();
    assert_eq!(store.load_recent(), vec![b, a]);
}

#[test]
fn noting_a_recent_file_again_moves_it_to_the_front() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let a = file(&dir, "a.pdf");
    let b = file(&dir, "b.pdf");
    let c = file(&dir, "c.pdf");
    for path in [&a, &b, &c, &a] {
        store.note_recent(path).unwrap();
    }
    assert_eq!(store.load_recent(), vec![a, c, b]);
}

#[test]
fn recent_files_stop_at_ten() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let files: Vec<PathBuf> = (0..12).map(|i| file(&dir, &format!("{i}.pdf"))).collect();
    for path in &files {
        store.note_recent(path).unwrap();
    }
    let recent = store.load_recent();
    assert_eq!(recent.len(), 10);
    assert_eq!(recent.first(), files.last());
    assert!(!recent.contains(&files[0]));
}

#[test]
fn a_recent_file_that_is_gone_is_dropped() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let a = file(&dir, "a.pdf");
    let b = file(&dir, "b.pdf");
    store.note_recent(&a).unwrap();
    store.note_recent(&b).unwrap();
    store.flush();
    fs::remove_file(&a).unwrap();
    assert_eq!(store.load_recent(), vec![b.clone()]);
    // Without looking for them.
    assert_eq!(store.recent(), vec![b, a]);
}

#[test]
fn clearing_recent_files_empties_the_list() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let a = file(&dir, "a.pdf");
    store.note_recent(&a).unwrap();
    store.clear_recent().unwrap();
    assert!(store.load_recent().is_empty());
    // Noting one again starts a new list.
    store.note_recent(&a).unwrap();
    assert_eq!(store.load_recent(), vec![a]);
}

#[test]
fn no_recent_list_is_empty() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    assert!(store.load_recent().is_empty());
    fs::write(dir.path().join("recent.toml"), "not [ toml").unwrap();
    assert!(store.load_recent().is_empty());
}

#[test]
fn a_recent_list_is_written_atomically_and_names_its_version() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    store.note_recent(&file(&dir, "a.pdf")).unwrap();
    store.flush();
    let text = fs::read_to_string(dir.path().join("recent.toml")).unwrap();
    assert!(text.contains("version = 1"), "{text}");
    assert_eq!(names(dir.path()), vec!["a.pdf", "recent.toml"]);
}

#[test]
fn a_hand_written_recent_list_stops_at_ten() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut list = String::from("version = 1\npaths = [\n");
    let files: Vec<PathBuf> = (0..12).map(|i| file(&dir, &format!("{i}.pdf"))).collect();
    for path in &files {
        list.push_str(&format!("  \"{}\",\n", path.display()));
    }
    list.push_str("]\n");
    fs::write(dir.path().join("recent.toml"), list).unwrap();
    let recent = store.load_recent();
    assert_eq!(recent.len(), 10);
    assert_eq!(recent, files[..10].to_vec());
}

/// A PDF's state with history, pins and an open pagelet, as saved.
fn pdf_state() -> DocState {
    DocState {
        history: History::from_parts(vec![point(1), point(7)], vec![point(9)]),
        pins: Pins::from_sorted([2, 7]),
        pagelet: Some(Pagelet {
            x: 300.0,
            y: 120.0,
            width: 360.0,
            page: Some(point_on(2)),
        }),
        ..state(3)
    }
}

/// A pin or the pagelet's page: a page's top left.
fn point_on(page: usize) -> Place {
    Place::Point(DocPoint {
        page,
        x: 0.0,
        y: 0.0,
    })
}

fn text(char: usize) -> Place {
    Place::Text(Location { part: 0, char })
}

/// The saved file's text without its `saved = …` time.
fn saved_text(store: &Store, key: &DocKey) -> String {
    fs::read_to_string(store.state_path(&slot(store, key)))
        .unwrap()
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with("saved = "))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_pdf_state_file_is_written_as_before() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    store.save(&slot(&store, &key), &pdf_state()).unwrap();
    store.flush();
    let expected = "version = 1
path = \"/papers/a.pdf\"
zoom = \"custom\"
scale = 1.5
continuous = false
dual = true
odd_left = true
gapless = false
page = 3
x = 10.0
y = 20.5
sidebar_open = false
sidebar_width = 260.0
sidebar_tab = \"thumbnails\"
pins = [2, 7]
[[back]]
page = 1
x = 10.0
y = 20.5
[[back]]
page = 7
x = 10.0
y = 20.5
[[forward]]
page = 9
x = 10.0
y = 20.5
[pagelet]
x = 300.0
y = 120.0
width = 360.0
page = 2";
    let expected = expected.replacen(
        "\nzoom",
        &format!("\nanchored_in = \"{}\"\nzoom", key.hex()),
        1,
    );
    assert_eq!(saved_text(&store, &key), expected);
    assert_eq!(loaded(&store, &key), Some(pdf_state()));
}

#[test]
fn text_places_round_trip() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"epub a", Path::new("/books/a.epub"));
    let saved = DocState {
        history: History::from_parts(vec![text(40), point(1)], vec![text(900)]),
        pins: Pins::from_places([text(1300), text(2600)]),
        pagelet: Some(Pagelet {
            x: 300.0,
            y: 120.0,
            width: 360.0,
            page: Some(text(1300)),
        }),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key), Some(saved));
    let file = saved_text(&store, &key);
    assert!(file.contains("part = 0\nchar = 40"), "{file}");
}

#[test]
fn a_view_anchor_round_trips() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"epub a", Path::new("/books/a.epub"));
    let saved = DocState {
        anchor: Some(ViewAnchor {
            at: Location { part: 2, char: 640 },
            layout: Some("paperback serif 11".into()),
        }),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key), Some(saved));
    let file = saved_text(&store, &key);
    assert!(
        file.contains("anchor_part = 2\nanchor_char = 640\nlayout = \"paperback serif 11\""),
        "{file}"
    );
}

#[test]
fn a_pin_list_of_pages_and_text_round_trips() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"md a", Path::new("/notes/a.md"));
    // A page without text (an image) pinned as a page, beside text pins.
    let saved = DocState {
        pins: Pins::from_places([point_on(0), text(0), text(1300)]),
        ..state(3)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key), Some(saved));
}

#[test]
fn a_damaged_history_entry_drops_only_itself() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    fs::create_dir_all(docs(&dir)).unwrap();
    // One `[[back]]` and one `[[forward]]` table a hand edit broke, beside
    // good ones; a page row is broken too.
    fs::write(
        docs(&dir).join(key.file_name()),
        "version = 1\npath = \"/papers/a.pdf\"\nsaved = 0\nzoom = \"custom\"\n\
         scale = 1.5\ncontinuous = false\ndual = true\nodd_left = true\npage = 3\n\
         x = 10.0\ny = 20.5\nsidebar_open = true\nsidebar_width = 300.0\n\
         sidebar_tab = \"pins\"\npins = [2, 7]\n\
         [[back]]\npage = 1\nx = 10.0\ny = 20.5\n\
         [[back]]\npage = \"two\"\nx = 10.0\ny = 20.5\n\
         [[back]]\npage = 7\nx = 10.0\ny = 20.5\n\
         [[forward]]\npage = 9\nx = 10.0\ny = 20.5\n\
         [[forward]]\nx = 10.0\n\
         [[pages]]\npage = 4\nrotation = 270\n\
         [[pages]]\npage = \"x\"\nrotation = 90\n",
    )
    .unwrap();
    let expected = DocState {
        sidebar: SidebarState {
            open: true,
            width: 300.0,
            tab: SidebarTab::Pins,
            last: SidebarTab::Pins,
        },
        pins: Pins::from_sorted([2, 7]),
        history: History::from_parts(vec![point(1), point(7)], vec![point(9)]),
        transforms: PageTransforms::from_records([(4, turned(Rotation::R270))]),
        ..state(3)
    };
    assert_eq!(loaded(&store, &key), Some(expected));
}

#[test]
fn an_entry_whose_history_entries_all_fail_still_loads() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    fs::create_dir_all(docs(&dir)).unwrap();
    fs::write(
        docs(&dir).join(key.file_name()),
        "version = 1\npath = \"/papers/a.pdf\"\nsaved = 0\nzoom = \"custom\"\n\
         scale = 1.5\ncontinuous = false\ndual = true\nodd_left = true\npage = 3\n\
         x = 10.0\ny = 20.5\nsidebar_open = true\nsidebar_width = 300.0\n\
         [[back]]\npage = -1\nx = 10.0\ny = 20.5\n",
    )
    .unwrap();
    let expected = DocState {
        sidebar: SidebarState {
            open: true,
            width: 300.0,
            ..Default::default()
        },
        ..state(3)
    };
    assert_eq!(loaded(&store, &key), Some(expected));
}

/// A store holding state `page_x` under `x` and `page_y` under `y`, two
/// keys for the same path, saved within the same second, `x`'s file
/// modified `x_age` and `y`'s `y_age` seconds before that second.
fn tied_entries(
    x: &DocKey,
    page_x: usize,
    x_age: u64,
    y: &DocKey,
    page_y: usize,
    y_age: u64,
) -> TempDir {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let x_file = docs(&dir).join(x.file_name());
    let aside = dir.path().join("aside");
    store.save(&slot(&store, x), &state(page_x)).unwrap();
    store.flush();
    // Set aside, or loading `y` would find it by path and re-file it.
    fs::rename(&x_file, &aside).unwrap();
    store.save(&slot(&store, y), &state(page_y)).unwrap();
    store.flush();
    fs::rename(&aside, &x_file).unwrap();
    for (key, age) in [(x, x_age), (y, y_age)] {
        let file = docs(&dir).join(key.file_name());
        let text: String = fs::read_to_string(&file)
            .unwrap()
            .lines()
            .map(|line| {
                if line.starts_with("saved = ") {
                    "saved = 1000000000\n".to_owned()
                } else {
                    format!("{line}\n")
                }
            })
            .collect();
        fs::write(&file, text).unwrap();
        // A fixed instant, so equal ages give equal times to the nanosecond.
        let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000 - age);
        let handle = fs::File::options().write(true).open(&file).unwrap();
        handle.set_modified(modified).unwrap();
    }
    dir
}

#[test]
fn a_path_fallback_tie_in_seconds_goes_to_the_newer_file() {
    let x = DocKey::new(b"pdf a, first", Path::new("/papers/a.pdf"));
    let y = DocKey::new(b"pdf a, second", Path::new("/papers/a.pdf"));
    let edited = DocKey::new(b"pdf a, edited", Path::new("/papers/a.pdf"));
    // Each way round, so the directory's order can't decide it.
    for (x_age, y_age, page) in [(200, 100, 2), (100, 200, 1)] {
        let dir = tied_entries(&x, 1, x_age, &y, 2, y_age);
        let store = Store::at(dir.path());
        let restored = loaded(&store, &edited).unwrap();
        assert_eq!(restored.view.centre.page, page, "ages {x_age}, {y_age}");
    }
}

#[test]
fn a_path_fallback_tie_in_time_goes_to_the_greater_hash() {
    let keys: Vec<DocKey> = (0..5)
        .map(|n| DocKey::new(format!("pdf a, {n}").as_bytes(), Path::new("/papers/a.pdf")))
        .collect();
    let edited = DocKey::new(b"pdf a, edited", Path::new("/papers/a.pdf"));
    // Every pair, written each way round. A directory listed in the order
    // written fails the listing's pick either way round; one listed by a
    // hash of the name fails it unless that order matches the hashes' own
    // on all five keys. Only a listing sorted by name can't tell.
    for (i, x) in keys.iter().enumerate() {
        for (j, y) in keys.iter().enumerate() {
            if i == j {
                continue;
            }
            let page = if x.hex() > y.hex() { i } else { j };
            let dir = tied_entries(x, i, 100, y, j, 100);
            let store = Store::at(dir.path());
            let restored = loaded(&store, &edited).unwrap();
            assert_eq!(restored.view.centre.page, page, "keys {i} then {j}");
        }
    }
}

/// A note at the gap before char `char` of part `part`.
fn spot(part: usize, char: usize, text: &str) -> Annotation {
    Annotation::spot(Location { part, char }, Note::new(text))
}

/// The text of `key`'s state file.
fn file_of(dir: &TempDir, key: &DocKey) -> PathBuf {
    docs(dir).join(key.file_name())
}

#[test]
fn notes_round_trip() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"notes", Path::new("/papers/notes.pdf"));
    let mut noted = highlight((1, 3), (1, 9), HighlightColour::Blue);
    noted.note = Some(Note {
        text: "why?\nbecause".into(),
        size: Some([300.0, 140.5]),
        offset: Some([-20.0, 35.25]),
    });
    let mut coloured = spot(2, 4, "a spot");
    coloured.colour = Some(HighlightColour::Pink);
    coloured.quote = Some(Quote {
        exact: String::new(),
        prefix: "before".into(),
        suffix: " after".into(),
    });
    let mut lost = spot(0, 0, "lost");
    lost.orphaned = true;
    let saved = DocState {
        annotations: vec![
            noted,
            highlight((0, 1), (0, 4), HighlightColour::Yellow),
            coloured,
            spot(3, 0, "plain"),
            lost,
        ],
        ..state(1)
    };
    store.save(&slot(&store, &key), &saved).unwrap();
    assert_eq!(loaded(&store, &key), Some(saved));
}

#[test]
fn old_files_load_without_notes() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"old", Path::new("/papers/old.pdf"));
    let with = DocState {
        annotations: vec![highlight((1, 3), (1, 9), HighlightColour::Yellow)],
        ..state(1)
    };
    store.save(&slot(&store, &key), &with).unwrap();
    store.flush();
    let text = fs::read_to_string(file_of(&dir, &key)).unwrap();
    assert!(!text.contains("note"), "{text}");
    let loaded = loaded(&store, &key).unwrap();
    assert_eq!(loaded.annotations[0].note, None);
}

#[test]
fn unknown_fields_survive_a_save() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"future", Path::new("/papers/future.pdf"));
    let with = DocState {
        annotations: vec![
            highlight((1, 3), (1, 9), HighlightColour::Yellow),
            spot(1, 2, "kept"),
        ],
        ..state(1)
    };
    store.save(&slot(&store, &key), &with).unwrap();
    store.flush();
    let file = file_of(&dir, &key);
    let text = fs::read_to_string(&file).unwrap();
    // A newer build's additions: a field at the top, one on a highlight,
    // a kind of note and a table of its own.
    let mut value: toml::Table = toml::from_str(&text).unwrap();
    value.insert("future".into(), toml::Value::Integer(1));
    let rows = value["highlights"].as_array_mut().unwrap();
    rows[0]
        .as_table_mut()
        .unwrap()
        .insert("future_row".into(), toml::Value::String("x".into()));
    let mut page_note = toml::Table::new();
    page_note.insert("kind".into(), toml::Value::String("page".into()));
    page_note.insert("page".into(), toml::Value::Integer(2));
    page_note.insert("note".into(), toml::Value::String("on a page".into()));
    value["notes"]
        .as_array_mut()
        .unwrap()
        .push(toml::Value::Table(page_note));
    let mut region = toml::Table::new();
    region.insert("page".into(), toml::Value::Integer(5));
    value.insert(
        "regions".into(),
        toml::Value::Array(vec![toml::Value::Table(region)]),
    );
    fs::write(&file, toml::to_string(&value).unwrap()).unwrap();

    let (slot, state) = store.load(key.clone());
    let state = state.unwrap();
    assert_eq!(state.annotations, with.annotations, "the known part loads");
    store.save(&slot, &state).unwrap();
    store.flush();
    let text = fs::read_to_string(&file).unwrap();
    let value: toml::Table = toml::from_str(&text).unwrap();
    assert_eq!(value["future"].as_integer(), Some(1), "{text}");
    assert_eq!(
        value["highlights"][0]["future_row"].as_str(),
        Some("x"),
        "{text}"
    );
    let notes = value["notes"].as_array().unwrap();
    assert!(
        notes.iter().any(|n| n["kind"].as_str() == Some("page")),
        "{text}"
    );
    assert_eq!(value["regions"][0]["page"].as_integer(), Some(5), "{text}");
    assert_eq!(loaded(&store, &key).unwrap().annotations, with.annotations);
}

#[test]
fn old_highlight_names_are_not_written_back_twice() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"aliases", Path::new("/papers/aliases.pdf"));
    let with = DocState {
        annotations: vec![highlight((1, 3), (1, 9), HighlightColour::Yellow)],
        ..state(1)
    };
    store.save(&slot(&store, &key), &with).unwrap();
    store.flush();
    let file = file_of(&dir, &key);
    let text = fs::read_to_string(&file)
        .unwrap()
        .replace("start_part", "start_page")
        .replace("end_part", "end_page")
        .replace("colour = ", "future_row = 7\ncolour = ");
    fs::write(&file, text).unwrap();
    let (slot, state) = store.load(key.clone());
    store.save(&slot, &state.unwrap()).unwrap();
    store.flush();
    let text = fs::read_to_string(&file).unwrap();
    assert!(!text.contains("start_page"), "{text}");
    assert!(!text.contains("end_page"), "{text}");
    assert!(text.contains("future_row = 7"), "{text}");
    assert_eq!(loaded(&store, &key).unwrap().annotations, with.annotations);
}

#[test]
fn prune_keeps_an_old_entry_with_notes() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let noted = DocKey::new(b"noted", Path::new("/papers/noted.pdf"));
    let newer = DocKey::new(b"newer", Path::new("/papers/newer.pdf"));
    let saved = DocState {
        annotations: vec![spot(1, 2, "only a note")],
        ..state(4)
    };
    store.save(&slot(&store, &noted), &saved).unwrap();
    store.save(&slot(&store, &newer), &state(3)).unwrap();
    store.flush();
    set_age(&file_of(&dir, &noted), 300);
    store.prune(1);
    assert_eq!(loaded(&store, &noted), Some(saved));
}

#[test]
fn unknown_fields_survive_a_rekey() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"before", Path::new("/papers/moved.pdf"));
    let with = DocState {
        annotations: vec![spot(1, 2, "kept")],
        ..state(1)
    };
    store.save(&slot(&store, &key), &with).unwrap();
    store.flush();
    let file = file_of(&dir, &key);
    let mut value: toml::Table = toml::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    value.insert("future".into(), toml::Value::Integer(1));
    fs::write(&file, toml::to_string(&value).unwrap()).unwrap();

    let (mut slot, state) = store.load(key.clone());
    // The file changed on disk: its state moves to the new key.
    let after = DocKey::new(b"after", Path::new("/papers/moved.pdf"));
    store.rekey(&mut slot, after.clone());
    store.save(&slot, &state.unwrap()).unwrap();
    store.flush();
    let text = fs::read_to_string(file_of(&dir, &after)).unwrap();
    let value: toml::Table = toml::from_str(&text).unwrap();
    assert_eq!(value["future"].as_integer(), Some(1), "{text}");
}

/// Saves `annotations`, lets `edit` change the file as a newer build
/// would, loads and saves it again, and gives the file as written.
fn resaved(annotations: Vec<Annotation>, edit: impl FnOnce(&mut toml::Table)) -> toml::Table {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"resaved", Path::new("/papers/resaved.pdf"));
    let with = DocState {
        annotations,
        ..state(1)
    };
    store.save(&slot(&store, &key), &with).unwrap();
    store.flush();
    let file = file_of(&dir, &key);
    let mut value: toml::Table = toml::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    edit(&mut value);
    fs::write(&file, toml::to_string(&value).unwrap()).unwrap();
    let (slot, state) = store.load(key);
    store.save(&slot, &state.unwrap()).unwrap();
    store.flush();
    toml::from_str(&fs::read_to_string(&file).unwrap()).unwrap()
}

/// Gives `row` a field `future_row` set to `mark`.
fn mark(row: &mut toml::Value, mark: &str) {
    row.as_table_mut()
        .unwrap()
        .insert("future_row".into(), toml::Value::String(mark.into()));
}

#[test]
fn unknown_fields_stay_with_each_of_two_notes_at_one_spot() {
    let value = resaved(vec![spot(1, 2, "one"), spot(1, 2, "two")], |value| {
        let notes = value["notes"].as_array_mut().unwrap();
        mark(&mut notes[0], "a");
        mark(&mut notes[1], "b");
    });
    let marks: Vec<_> = value["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["note"].as_str(),
                row.get("future_row").and_then(|v| v.as_str()),
            )
        })
        .collect();
    assert_eq!(marks, [(Some("one"), Some("a")), (Some("two"), Some("b"))]);
}

#[test]
fn unknown_fields_stay_with_each_of_two_highlights_on_one_range() {
    let value = resaved(
        vec![
            highlight((1, 3), (1, 9), HighlightColour::Yellow),
            highlight((1, 3), (1, 9), HighlightColour::Green),
        ],
        |value| {
            let rows = value["highlights"].as_array_mut().unwrap();
            mark(&mut rows[0], "a");
            mark(&mut rows[1], "b");
        },
    );
    let marks: Vec<_> = value["highlights"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row.get("future_row").and_then(|v| v.as_str()))
        .collect();
    assert_eq!(marks, [Some("a"), Some("b")]);
}

#[test]
fn unknown_fields_stay_on_a_note_after_a_newer_kind_of_note() {
    let value = resaved(vec![spot(1, 2, "known")], |value| {
        let notes = value["notes"].as_array_mut().unwrap();
        mark(&mut notes[0], "x");
        let mut page_note = toml::Table::new();
        page_note.insert("kind".into(), toml::Value::String("page".into()));
        page_note.insert("page".into(), toml::Value::Integer(2));
        notes.insert(0, toml::Value::Table(page_note));
    });
    let notes = value["notes"].as_array().unwrap();
    let known = notes
        .iter()
        .find(|n| n["kind"].as_str() == Some("spot"))
        .unwrap();
    assert_eq!(
        known.get("future_row").and_then(|v| v.as_str()),
        Some("x"),
        "{value}"
    );
    assert!(
        notes.iter().any(|n| n["kind"].as_str() == Some("page")),
        "{value}"
    );
}

/// The copy noido makes of `key`'s file when it is damaged.
fn copy_of(dir: &TempDir, key: &DocKey) -> PathBuf {
    docs(dir).join(format!("{}.damaged", key.file_name()))
}

/// The names of the copies of damaged files in `dir`.
fn copies(dir: &TempDir) -> Vec<String> {
    let mut names = names(&docs(dir));
    names.retain(|name| name.contains(".damaged"));
    names
}

/// A store with an entry for `key` that holds a highlight, a note and a
/// pin, its file then changed by `edit`; and the file's new contents.
fn damaged(dir: &TempDir, key: &DocKey, edit: impl FnOnce(String) -> Vec<u8>) -> (Store, Vec<u8>) {
    let store = Store::at(dir.path());
    let saved = DocState {
        annotations: vec![
            highlight((1, 3), (1, 9), HighlightColour::Yellow),
            spot(2, 4, "kept"),
        ],
        pins: Pins::from_sorted([2, 7]),
        ..state(3)
    };
    store.save(&slot(&store, key), &saved).unwrap();
    store.flush();
    let bytes = edit(fs::read_to_string(file_of(dir, key)).unwrap());
    fs::write(file_of(dir, key), &bytes).unwrap();
    (store, bytes)
}

/// `text`, an entry, made one that is refused: its path is no text.
fn refused(text: String) -> Vec<u8> {
    text.replace("path = \"/papers/a.pdf\"", "path = 3")
        .into_bytes()
}

#[test]
fn a_file_that_cannot_be_read_is_copied_before_a_save() {
    type Edit = fn(String) -> Vec<u8>;
    let not_utf8 = |text: String| [text.as_bytes(), b"\n# \xff\n"].concat();
    let edits: [(&str, Edit); 4] = [
        ("broken TOML", |text| {
            format!("{text}\n[[highl").into_bytes()
        }),
        ("not UTF-8", not_utf8),
        ("another version", |text| {
            text.replace("version = 1", "version = 2").into_bytes()
        }),
        ("a bad field", refused),
    ];
    for (what, edit) in edits {
        let dir = TempDir::new().unwrap();
        let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
        let (store, original) = damaged(&dir, &key, edit);
        let (slot, loaded) = store.load(key.clone());
        assert_eq!(loaded, None, "{what}");
        assert!(copies(&dir).is_empty(), "{what}: copied by a read");
        store.save(&slot, &state(5)).unwrap();
        store.save(&slot, &state(6)).unwrap();
        store.flush();
        store.save(&slot, &state(7)).unwrap();
        store.flush();
        assert_eq!(copies(&dir).len(), 1, "{what}: {:?}", copies(&dir));
        assert_eq!(fs::read(copy_of(&dir, &key)).unwrap(), original, "{what}");
        assert_eq!(store.load(key).1, Some(state(7)), "{what}");
    }
}

#[test]
fn an_annotation_left_out_after_reading_is_copied_before_a_save() {
    // Both read as rows, and are then no annotation: a range that ends
    // before it starts, and a spot without its text.
    for (from, to) in [("end_char = 9", "end_char = 1"), ("note = \"kept\"\n", "")] {
        let dir = TempDir::new().unwrap();
        let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
        let (store, original) = damaged(&dir, &key, |text| text.replace(from, to).into_bytes());
        let (slot, loaded) = store.load(key.clone());
        let loaded = loaded.unwrap();
        assert_eq!(loaded.annotations.len(), 1, "{from}");
        store.save(&slot, &loaded).unwrap();
        store.flush();
        store.save(&slot, &loaded).unwrap();
        store.flush();
        assert_eq!(copies(&dir).len(), 1, "{from}");
        assert_eq!(fs::read(copy_of(&dir, &key)).unwrap(), original, "{from}");
    }
}

#[test]
fn an_earlier_copy_is_kept_beside_a_new_one() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let (store, original) = damaged(&dir, &key, refused);
    let first = copy_of(&dir, &key);
    let second = docs(&dir).join(format!("{}.damaged.2", key.file_name()));
    let third = docs(&dir).join(format!("{}.damaged.3", key.file_name()));
    fs::write(&first, "an earlier one").unwrap();
    store.save(&slot(&store, &key), &state(5)).unwrap();
    store.flush();
    assert_eq!(fs::read_to_string(&first).unwrap(), "an earlier one");
    assert_eq!(fs::read(&second).unwrap(), original);

    // The same damage again needs no copy; other damage gets the next one.
    fs::write(file_of(&dir, &key), &original).unwrap();
    store.save(&slot(&store, &key), &state(5)).unwrap();
    store.flush();
    assert_eq!(copies(&dir).len(), 2);
    fs::write(file_of(&dir, &key), "not toml {{").unwrap();
    store.save(&slot(&store, &key), &state(5)).unwrap();
    store.flush();
    assert_eq!(fs::read_to_string(&first).unwrap(), "an earlier one");
    assert_eq!(fs::read(&second).unwrap(), original);
    assert_eq!(fs::read_to_string(&third).unwrap(), "not toml {{");
}

#[test]
fn a_file_read_in_full_or_short_of_a_step_is_not_copied() {
    for rows in [
        "",
        "[[pages]]\npage = \"two\"\nrotation = 90\n",
        "[[back]]\npage = \"two\"\nx = 1.0\ny = 1.0\n",
        // A newer noido's kind of note is kept, not lost.
        "[[notes]]\nkind = \"page\"\npage = 2\nnote = \"on a page\"\n",
    ] {
        let dir = TempDir::new().unwrap();
        let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
        let (store, _) = damaged(&dir, &key, |text| {
            // An empty `back` is written as a key, which a table can't extend.
            let text = text.replace("back = []\n", "");
            format!("{text}\n{rows}").into_bytes()
        });
        let (slot, loaded) = store.load(key.clone());
        store.save(&slot, &loaded.expect(rows)).unwrap();
        store.flush();
        assert!(copies(&dir).is_empty(), "{rows}");
    }
}

#[test]
fn a_damaged_file_a_move_would_replace_is_copied() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let (store, original) = damaged(&dir, &key, refused);
    // Another entry for the same document: it is found by path, and moved
    // over the one that can't be read.
    let other = DocKey::new(b"pdf a, before", Path::new("/papers/a.pdf"));
    let elsewhere = TempDir::new().unwrap();
    let source = Store::at(elsewhere.path());
    source.save(&slot(&source, &other), &state(8)).unwrap();
    source.flush();
    fs::copy(file_of(&elsewhere, &other), file_of(&dir, &other)).unwrap();

    assert_eq!(loaded(&store, &key), Some(state(8)));
    store.flush();
    assert_eq!(fs::read(copy_of(&dir, &key)).unwrap(), original);
    assert_eq!(loaded(&store, &key), Some(state(8)));
    assert!(!file_of(&dir, &other).exists(), "not moved");
}

/// Permissions that keep a file from being read, but not from being
/// moved, are a unix thing.
#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_is_moved_aside_before_a_save() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let (store, original) = damaged(&dir, &key, refused);
    fs::write(copy_of(&dir, &key), "an earlier one").unwrap();
    if !lock(&file_of(&dir, &key)) {
        return;
    }
    let (slot, loaded) = store.load(key.clone());
    assert_eq!(loaded, None, "it opens all the same");
    for page in [5, 6] {
        store.save(&slot, &annotated(page)).unwrap();
        store.flush();
        assert!(!store.take_failure(&slot), "the save failed");
    }
    let second = docs(&dir).join(format!("{}.damaged.2", key.file_name()));
    assert_eq!(copies(&dir).len(), 2, "{:?}", copies(&dir));
    set_mode(&second, 0o600);
    assert_eq!(fs::read(&second).unwrap(), original);
    assert_eq!(
        fs::read_to_string(copy_of(&dir, &key)).unwrap(),
        "an earlier one"
    );
    assert_eq!(store.load(key).1, Some(annotated(6)));
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_is_moved_aside_before_a_move() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let other = DocKey::new(b"pdf a, before", Path::new("/papers/a.pdf"));
    let original = plant(&dir, &key, &annotated(3));
    plant(&dir, &other, &annotated(5));
    if !lock(&file_of(&dir, &key)) {
        return;
    }
    let store = Store::at(dir.path());
    assert_eq!(loaded(&store, &key), Some(annotated(5)));
    store.flush();
    assert!(!file_of(&dir, &other).exists(), "not moved");
    set_mode(&copy_of(&dir, &key), 0o600);
    assert_eq!(fs::read(copy_of(&dir, &key)).unwrap(), original);
    assert_eq!(loaded(&store, &key), Some(annotated(5)));
}

/// Rows that can't be read, one for each list of annotations: `text`,
/// an entry [`damaged`] wrote, with one put first in each.
fn with_bad_rows(text: String) -> Vec<u8> {
    let highlight = "[[highlights]]\nstart_part = 0\nstart_char = 1\nend_part = 0\n\
         end_char = \"bad row\"\ncolour = \"green\"\n\n";
    let note = "[[notes]]\nkind = \"spot\"\npart = \"bad row\"\nnote = \"lost\"\n\n";
    let edited = text
        .replacen("[[highlights]]", &format!("{highlight}[[highlights]]"), 1)
        .replacen("[[notes]]", &format!("{note}[[notes]]"), 1)
        .replacen("pins = [", "pins = [\"bad row\", ", 1);
    assert_eq!(edited.matches("bad row").count(), 3, "{edited}");
    edited.into_bytes()
}

#[test]
fn a_damaged_annotation_drops_only_itself_and_is_copied() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let (store, original) = damaged(&dir, &key, with_bad_rows);
    let expected = DocState {
        annotations: vec![
            highlight((1, 3), (1, 9), HighlightColour::Yellow),
            spot(2, 4, "kept"),
        ],
        pins: Pins::from_sorted([2, 7]),
        ..state(3)
    };
    let (slot, loaded) = store.load(key.clone());
    assert_eq!(loaded, Some(expected.clone()));
    store.last_frame();
    assert!(copies(&dir).is_empty(), "copied by a read");

    store.save(&slot, &expected).unwrap();
    store.flush();
    store.save(&slot, &expected).unwrap();
    store.flush();
    assert_eq!(copies(&dir).len(), 1);
    assert_eq!(fs::read(copy_of(&dir, &key)).unwrap(), original);
    let text = fs::read_to_string(file_of(&dir, &key)).unwrap();
    assert!(!text.contains("bad row"), "{text}");
    assert_eq!(store.load(key).1, Some(expected));
}

#[test]
fn each_list_of_annotations_alone_is_enough_for_a_copy() {
    for bad in [
        "[[highlights]]\nstart_part = 1\n",
        "[[notes]]\nnote = \"of no kind\"\n",
        "[[pins]]\npart = 1\n",
    ] {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
        store.save(&slot(&store, &key), &state(3)).unwrap();
        store.flush();
        append(&dir, &key, bad);
        let original = fs::read(file_of(&dir, &key)).unwrap();
        // The list's only row is bad: it is left without any.
        let (slot, loaded) = store.load(key.clone());
        assert_eq!(loaded, Some(state(3)), "{bad}");
        store.save(&slot, &state(4)).unwrap();
        store.flush();
        store.save(&slot, &state(5)).unwrap();
        store.flush();
        assert_eq!(copies(&dir).len(), 1, "{bad}");
        assert_eq!(fs::read(copy_of(&dir, &key)).unwrap(), original, "{bad}");
        // Nor is the list written back, empty or damaged.
        let text = fs::read_to_string(file_of(&dir, &key)).unwrap();
        for list in ["highlights", "notes", "pins"] {
            assert!(!text.contains(list), "{text}");
        }
    }
}

#[test]
fn page_rows_that_all_fail_are_not_written_back() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let (store, _) = damaged(&dir, &key, |text| {
        format!("{text}\n[[pages]]\npage = \"two\"\nrotation = 90\n").into_bytes()
    });
    let (slot, loaded) = store.load(key.clone());
    store.save(&slot, &loaded.unwrap()).unwrap();
    store.flush();
    let text = fs::read_to_string(file_of(&dir, &key)).unwrap();
    assert!(!text.contains("[[pages]]"), "{text}");
}

#[test]
fn unknown_fields_stay_on_their_rows_when_a_damaged_one_is_dropped() {
    let value = resaved(
        vec![
            highlight((1, 3), (1, 9), HighlightColour::Yellow),
            highlight((2, 3), (2, 9), HighlightColour::Green),
            spot(1, 2, "one"),
            spot(1, 5, "two"),
        ],
        |value| {
            for list in ["highlights", "notes"] {
                let rows = value[list].as_array_mut().unwrap();
                mark(&mut rows[0], "a");
                mark(&mut rows[1], "b");
                let mut bad = rows[0].clone();
                mark(&mut bad, "bad");
                bad.as_table_mut()
                    .unwrap()
                    .insert("orphaned".into(), toml::Value::Integer(5));
                rows.insert(0, bad);
            }
        },
    );
    for list in ["highlights", "notes"] {
        let marks: Vec<_> = value[list]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row.get("future_row").and_then(|v| v.as_str()))
            .collect();
        assert_eq!(marks, [Some("a"), Some("b")], "{list}");
    }
}

#[test]
fn a_damaged_entry_found_by_path_moves_with_one_copy() {
    let dir = TempDir::new().unwrap();
    let before = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let (store, original) = damaged(&dir, &before, with_bad_rows);
    let after = DocKey::new(b"pdf a, edited", Path::new("/papers/a.pdf"));
    let (slot, loaded) = store.load(after.clone());
    let loaded = loaded.unwrap();
    assert!(slot.edited());
    assert_eq!(loaded.annotations.len(), 2);
    store.save(&slot, &loaded).unwrap();
    store.flush();
    let copy = copy_of(&dir, &after);
    assert_eq!(fs::read(&copy).unwrap(), original);
    assert_eq!(
        names(&docs(&dir)),
        [after.file_name(), format!("{}.damaged", after.file_name())]
    );
}

#[test]
fn a_newer_kind_of_note_that_cannot_be_kept_is_copied() {
    // A number too big for a TOML table: the entry reads, but what a newer
    // noido wrote can't be taken from it.
    let rows = "[[notes]]\nkind = \"page\"\npage = 2\nnote = \"on a page\"\n\n\
         [[pages]]\npage = 1\nrotation = 99999999999999999999\n";
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let (store, original) = damaged(&dir, &key, |text| format!("{text}\n{rows}").into_bytes());
    let (slot, loaded) = store.load(key.clone());
    store.save(&slot, &loaded.unwrap()).unwrap();
    store.flush();
    assert_eq!(copies(&dir).len(), 1);
    assert_eq!(fs::read(copy_of(&dir, &key)).unwrap(), original);
}

/// Sets `file`'s permissions, and says whether they keep it from being
/// read: root reads anything.
#[cfg(unix)]
fn lock(file: &Path) -> bool {
    set_mode(file, 0o000);
    fs::read(file).is_err()
}

#[cfg(unix)]
fn set_mode(file: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;

    fs::set_permissions(file, fs::Permissions::from_mode(mode)).unwrap();
}

/// Puts an entry for `key` in `dir` past any store of it: `state`, saved
/// by a store elsewhere.
fn plant(dir: &TempDir, key: &DocKey, state: &DocState) -> Vec<u8> {
    let elsewhere = TempDir::new().unwrap();
    let source = Store::at(elsewhere.path());
    source.save(&slot(&source, key), state).unwrap();
    source.flush();
    fs::create_dir_all(docs(dir)).unwrap();
    fs::copy(file_of(&elsewhere, key), file_of(dir, key)).unwrap();
    fs::read(file_of(dir, key)).unwrap()
}

/// A state with annotations to lose, to be found again by a quote.
fn annotated(page: usize) -> DocState {
    DocState {
        annotations: vec![Annotation {
            quote: Some(Quote {
                exact: String::new(),
                prefix: "before".into(),
                suffix: "after".into(),
            }),
            ..spot(page, 4, "kept")
        }],
        ..state(page)
    }
}

#[cfg(unix)]
#[test]
fn a_healthy_file_that_could_not_be_read_when_opened_is_copied_before_a_save() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let original = plant(&dir, &key, &annotated(3));
    let store = Store::at(dir.path());
    if !lock(&file_of(&dir, &key)) {
        return;
    }
    let (slot, loaded) = store.load(key.clone());
    assert_eq!(loaded, None);
    set_mode(&file_of(&dir, &key), 0o600);
    // Through a clone, as the app's windows save.
    let store = store.clone();
    for page in [5, 6] {
        store.save(&slot, &annotated(page)).unwrap();
        store.flush();
    }
    assert_eq!(copies(&dir).len(), 1, "{:?}", copies(&dir));
    assert_eq!(fs::read(copy_of(&dir, &key)).unwrap(), original);
    assert_eq!(store.load(key).1, Some(annotated(6)));
}

#[cfg(unix)]
#[test]
fn a_healthy_file_that_could_not_be_read_when_opened_is_copied_before_a_move() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let other = DocKey::new(b"pdf a, before", Path::new("/papers/a.pdf"));
    let third = DocKey::new(b"pdf a, after", Path::new("/papers/a.pdf"));
    let original = plant(&dir, &key, &annotated(3));
    let store = Store::at(dir.path());
    if !lock(&file_of(&dir, &key)) {
        return;
    }
    // Not found by path either, so the document is saved as a new one.
    let (mut slot, loaded) = store.load(other);
    assert_eq!(loaded, None);
    store.save(&slot, &annotated(5)).unwrap();
    store.flush();
    set_mode(&file_of(&dir, &key), 0o600);
    // Its file changes back to what the first entry is for.
    store.rekey(&mut slot, key.clone());
    store.flush();
    assert_eq!(fs::read(copy_of(&dir, &key)).unwrap(), original);
    // The next move replaces nothing, and takes no copy along.
    store.rekey(&mut slot, third.clone());
    store.save(&slot, &annotated(6)).unwrap();
    store.flush();
    assert_eq!(copies(&dir).len(), 1, "{:?}", copies(&dir));
    assert_eq!(store.load(third).1, Some(annotated(6)));
}

#[cfg(unix)]
#[test]
fn a_file_that_could_not_be_read_is_still_copied_after_it_moved() {
    let dir = TempDir::new().unwrap();
    let before = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let after = DocKey::new(b"pdf a, edited", Path::new("/papers/a.pdf"));
    let original = plant(&dir, &before, &annotated(3));
    let store = Store::at(dir.path());
    if !lock(&file_of(&dir, &before)) {
        return;
    }
    let (mut slot, _) = store.load(before.clone());
    set_mode(&file_of(&dir, &before), 0o600);
    store.rekey(&mut slot, after.clone());
    store.save(&slot, &annotated(5)).unwrap();
    store.flush();
    assert_eq!(copies(&dir).len(), 1, "{:?}", copies(&dir));
    assert_eq!(fs::read(copy_of(&dir, &after)).unwrap(), original);
}

#[test]
fn a_damaged_file_mended_while_its_document_is_open_is_copied() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let mended = plant(&dir, &key, &annotated(3));
    fs::write(file_of(&dir, &key), "not toml {{").unwrap();
    let store = Store::at(dir.path());
    let (slot, loaded) = store.load(key.clone());
    assert_eq!(loaded, None);
    fs::write(file_of(&dir, &key), &mended).unwrap();
    store.save(&slot, &annotated(5)).unwrap();
    store.flush();
    assert_eq!(fs::read(copy_of(&dir, &key)).unwrap(), mended);
}

/// A window's frame is looked up in every entry there is, those of open
/// documents too. No document is given what was read, so none has to be
/// kept from replacing it.
#[test]
fn looking_a_frame_up_while_a_file_cannot_be_read_makes_no_copy() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let slot = slot(&store, &key);
    store.save(&slot, &annotated(3)).unwrap();
    store.flush();
    let own = fs::read(file_of(&dir, &key)).unwrap();
    fs::write(file_of(&dir, &key), "not toml {{").unwrap();
    for path in ["/papers/a.pdf", "/papers/b.pdf"] {
        assert_eq!(store.frame_for(Path::new(path)), None, "{path}");
    }
    fs::write(file_of(&dir, &key), own).unwrap();
    // The reader takes the note away: nothing is lost that was theirs.
    store.save(&slot, &state(3)).unwrap();
    store.flush();
    assert!(copies(&dir).is_empty(), "{:?}", copies(&dir));
}

/// `cp final.pdf draft.pdf` while the draft is open: its state moves to
/// the hash that final.pdf's annotations are under.
#[test]
fn another_documents_entry_is_copied_before_a_move_replaces_it() {
    let draft = |bytes: &[u8]| DocKey::new(bytes, Path::new("/papers/draft.pdf"));
    // Without a save the draft has no file to move, and its first one lands
    // on the other's.
    for saved in [true, false] {
        let dir = TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let last = DocKey::new(b"final", Path::new("/papers/final.pdf"));
        store.save(&slot(&store, &last), &annotated(3)).unwrap();
        store.flush();
        let original = fs::read(file_of(&dir, &last)).unwrap();
        let mut slot = slot(&store, &draft(b"draft"));
        if saved {
            store.save(&slot, &annotated(5)).unwrap();
        }
        store.rekey(&mut slot, draft(b"final"));
        for page in [6, 7] {
            store.save(&slot, &annotated(page)).unwrap();
            store.flush();
        }
        assert_eq!(copies(&dir).len(), 1, "{saved}: {:?}", copies(&dir));
        assert_eq!(fs::read(copy_of(&dir, &last)).unwrap(), original, "{saved}");
        assert_eq!(loaded(&store, &last), Some(annotated(7)), "{saved}");
    }
}

/// Final.pdf was copied over draft.pdf while noido was closed, so the draft
/// opened with final's entry. Its old file put back, it moves onto its own
/// entry, which it has not seen.
#[test]
fn a_documents_own_entry_that_it_was_not_given_is_copied_before_a_move() {
    let draft = |bytes: &[u8]| DocKey::new(bytes, Path::new("/papers/draft.pdf"));
    let dir = TempDir::new().unwrap();
    let original = plant(&dir, &draft(b"draft"), &annotated(3));
    let last = DocKey::new(b"final", Path::new("/papers/final.pdf"));
    plant(&dir, &last, &annotated(5));
    let store = Store::at(dir.path());
    let (mut slot, loaded) = store.load(draft(b"final"));
    assert_eq!(loaded, Some(annotated(5)));
    store.rekey(&mut slot, draft(b"draft"));
    store.flush();
    assert_eq!(copies(&dir).len(), 1, "{:?}", copies(&dir));
    assert_eq!(fs::read(copy_of(&dir, &draft(b"draft"))).unwrap(), original);
    assert_eq!(store.load(draft(b"draft")).1, Some(annotated(5)));
}

#[test]
fn an_entry_without_annotations_is_replaced_without_a_copy() {
    let draft = |bytes: &[u8]| DocKey::new(bytes, Path::new("/papers/draft.pdf"));
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let mut slot = slot(&store, &draft(b"draft"));
    store.save(&slot, &annotated(5)).unwrap();
    store.flush();
    let last = DocKey::new(b"final", Path::new("/papers/final.pdf"));
    plant(&dir, &last, &state(3));
    store.rekey(&mut slot, draft(b"final"));
    store.save(&slot, &annotated(6)).unwrap();
    store.flush();
    assert!(copies(&dir).is_empty(), "{:?}", copies(&dir));
    assert_eq!(loaded(&store, &draft(b"final")), Some(annotated(6)));
}

/// LaTeX output built back and forth between the same contents.
#[test]
fn a_document_moving_between_the_same_contents_makes_no_copy() {
    let dir = TempDir::new().unwrap();
    let mut store = Store::at(dir.path());
    let built = |n: usize| DocKey::new(&[b'a' + (n % 3) as u8], Path::new("/papers/a.pdf"));
    let mut slot = slot(&store, &built(0));
    for n in 0..12 {
        store.save(&slot, &annotated(n)).unwrap();
        if n % 4 == 3 {
            // Built once more while noido is closed.
            drop(store);
            store = Store::at(dir.path());
            slot = store.load(built(n + 1)).0;
        } else {
            store.rekey(&mut slot, built(n + 1));
        }
    }
    store.flush();
    assert_eq!(names(&docs(&dir)), [built(12).file_name()]);
    assert_eq!(loaded(&store, &built(12)), Some(annotated(11)));
}

/// Found by its hash, an entry is the document's own, whatever its path.
#[test]
fn a_renamed_documents_entry_is_not_copied() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let before = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let after = DocKey::new(b"pdf a", Path::new("/papers/b.pdf"));
    store.save(&slot(&store, &before), &annotated(3)).unwrap();
    let (mut slot, loaded) = store.load(after.clone());
    assert_eq!(loaded, Some(annotated(3)));
    // Written anew with the same contents, it moves nowhere.
    store.rekey(&mut slot, after.clone());
    store.save(&slot, &annotated(4)).unwrap();
    store.flush();
    assert!(copies(&dir).is_empty(), "{:?}", copies(&dir));
    assert_eq!(store.load(after).1, Some(annotated(4)));
}

/// A move loses nothing of the file it moves: the next save copies it.
#[test]
fn opening_an_edited_document_with_a_damaged_entry_makes_no_copy() {
    let dir = TempDir::new().unwrap();
    let before = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let (store, original) = damaged(&dir, &before, with_bad_rows);
    let after = DocKey::new(b"pdf a, edited", Path::new("/papers/a.pdf"));
    assert!(slot(&store, &after).edited());
    store.flush();
    assert_eq!(names(&docs(&dir)), [after.file_name()]);
    assert_eq!(fs::read(file_of(&dir, &after)).unwrap(), original);
}

/// `cp final.pdf draft.pdf` with both open, noido holding annotations of
/// each: the draft's entry has taken the place of final's. Both slots, and
/// final's file as it was.
fn draft_over_final(dir: &TempDir, store: &Store) -> (Slot, Slot, Vec<u8>) {
    let last = DocKey::new(b"final", Path::new("/papers/final.pdf"));
    let mut slots = [
        slot(
            store,
            &DocKey::new(b"draft", Path::new("/papers/draft.pdf")),
        ),
        slot(store, &last),
    ];
    store.save(&slots[0], &annotated(5)).unwrap();
    store.save(&slots[1], &annotated(3)).unwrap();
    store.flush();
    let original = fs::read(file_of(dir, &last)).unwrap();
    let draft = DocKey::new(b"final", Path::new("/papers/draft.pdf"));
    store.rekey(&mut slots[0], draft);
    store.flush();
    let [draft, last] = slots;
    (draft, last, original)
}

#[test]
fn a_document_does_not_move_the_file_another_open_one_put_in_its_place() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let (draft, mut last, _) = draft_over_final(&dir, &store);
    // final.pdf is built anew. The draft has nothing left to save.
    let rebuilt = DocKey::new(b"final, rebuilt", Path::new("/papers/final.pdf"));
    store.rekey(&mut last, rebuilt.clone());
    store.flush();
    assert!(store.take_failure(&last), "not told to save under its key");
    store.save(&last, &annotated(3)).unwrap();
    store.flush();
    let store = Store::at(dir.path());
    assert_eq!(loaded(&store, draft.key()), Some(annotated(5)));
    assert_eq!(loaded(&store, &rebuilt), Some(annotated(3)));
}

#[test]
fn a_save_keeps_the_annotations_another_open_document_put_there() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let (draft, last, original) = draft_over_final(&dir, &store);
    let drafts = fs::read(store.state_path(&draft)).unwrap();
    // Each goes on being read, and saved in turn: the copies there are will
    // do for annotations that stay the same.
    for page in 0..5 {
        for (slot, held) in [(&last, 3), (&draft, 5)] {
            let mut state = annotated(held);
            state.view.centre.page = page;
            store.save(slot, &state).unwrap();
            store.flush();
        }
    }
    let kept: Vec<_> = copies(&dir)
        .iter()
        .map(|name| fs::read(docs(&dir).join(name)).unwrap())
        .collect();
    assert_eq!(kept.len(), 2, "{:?}", copies(&dir));
    assert!(kept == [original, drafts], "not the files as they were");
}

/// Two files with the same contents, both open on the one entry.
#[test]
fn two_documents_that_were_given_the_same_annotations_make_no_copy() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = |path: &str| DocKey::new(b"pdf a", Path::new(path));
    plant(&dir, &key("/papers/a.pdf"), &annotated(3));
    let slots = ["/papers/a.pdf", "/papers/b.pdf"].map(|path| slot(&store, &key(path)));
    for page in 0..5 {
        for slot in &slots {
            let mut state = annotated(3);
            state.view.centre.page = page;
            store.save(slot, &state).unwrap();
            store.flush();
        }
    }
    assert!(copies(&dir).is_empty(), "{:?}", copies(&dir));
}

/// What a newer noido wrote goes with each document that was given it.
#[test]
fn unknown_fields_stay_when_another_open_document_moves_away() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = |bytes: &[u8], path: &str| DocKey::new(bytes, Path::new(path));
    let shared = key(b"pdf a", "/papers/a.pdf");
    plant(&dir, &shared, &annotated(3));
    append(&dir, &shared, "[[notes]]\nkind = \"margin\"\npart = 1\n");
    let a = slot(&store, &shared);
    let mut b = slot(&store, &key(b"pdf a", "/papers/b.pdf"));
    store.rekey(&mut b, key(b"pdf b", "/papers/b.pdf"));
    for slot in [&a, &b] {
        store.save(slot, &annotated(4)).unwrap();
        store.flush();
        let text = fs::read_to_string(file_of(&dir, slot.key())).unwrap();
        assert!(text.contains("margin"), "{text}");
    }
}

/// What is in `dir`, copies too: every file under `docs`, end to end.
fn all_kept(dir: &TempDir) -> String {
    names(&docs(dir))
        .iter()
        .map(|name| fs::read_to_string(docs(dir).join(name)).unwrap())
        .collect()
}

/// `cp final.pdf draft.pdf` with each open in a noido of its own: a store
/// knows nothing of what the other wrote.
#[test]
fn a_save_keeps_the_annotations_another_process_put_there() {
    let dir = TempDir::new().unwrap();
    let (drafts, finals) = (Store::at(dir.path()), Store::at(dir.path()));
    let last_key = DocKey::new(b"final", Path::new("/papers/final.pdf"));
    let mut draft = slot(
        &drafts,
        &DocKey::new(b"draft", Path::new("/papers/draft.pdf")),
    );
    let last = slot(&finals, &last_key);
    drafts.save(&draft, &annotated(5)).unwrap();
    finals.save(&last, &annotated(3)).unwrap();
    drafts.flush();
    finals.flush();
    drafts.rekey(
        &mut draft,
        DocKey::new(b"final", Path::new("/papers/draft.pdf")),
    );
    drafts.flush();
    let moved = fs::read(file_of(&dir, &last_key)).unwrap();
    let mut scrolled = annotated(3);
    scrolled.view.centre.page = 9;
    finals.save(&last, &scrolled).unwrap();
    finals.flush();
    let kept: Vec<_> = copies(&dir)
        .iter()
        .map(|name| fs::read(docs(&dir).join(name)).unwrap())
        .collect();
    assert!(kept.contains(&moved), "{}", all_kept(&dir));
}

#[test]
fn a_file_changed_from_outside_is_copied_before_a_save() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    // Written by the document, and only read by it.
    for saved in [true, false] {
        let (store, _) = damaged(&dir, &key, String::into_bytes);
        let (slot, state) = store.load(key.clone());
        let mut state = state.unwrap();
        if saved {
            store.save(&slot, &state).unwrap();
            store.flush();
        }
        let text = fs::read_to_string(file_of(&dir, &key)).unwrap();
        let edited = text.replace("pins = [2, 7]", "pins = [2, 7, 77]");
        assert_ne!(edited, text);
        fs::write(file_of(&dir, &key), &edited).unwrap();
        for page in [5, 6] {
            state.view.centre.page = page;
            store.save(&slot, &state).unwrap();
            store.flush();
        }
        assert_eq!(copies(&dir).len(), 1, "{saved}: {:?}", copies(&dir));
        let copy = fs::read_to_string(copy_of(&dir, &key)).unwrap();
        assert_eq!(copy, edited, "{saved}");
        fs::remove_dir_all(docs(&dir)).unwrap();
    }
}

#[test]
fn a_document_does_not_move_the_file_another_process_put_in_its_place() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let rebuilt = DocKey::new(b"pdf a, rebuilt", Path::new("/papers/a.pdf"));
    let mut slot = slot(&store, &key);
    store.save(&slot, &annotated(3)).unwrap();
    store.flush();
    let others = plant(&dir, &key, &annotated(5));
    store.rekey(&mut slot, rebuilt.clone());
    store.flush();
    assert_eq!(fs::read(file_of(&dir, &key)).unwrap(), others);
    assert!(store.take_failure(&slot), "not told to save under its key");
    store.save(&slot, &annotated(3)).unwrap();
    store.flush();
    assert!(copies(&dir).is_empty(), "{:?}", copies(&dir));
    assert_eq!(loaded(&store, &rebuilt), Some(annotated(3)));
}

/// Puts `line` at the top of `key`'s file, before its tables.
fn prepend(dir: &TempDir, key: &DocKey, line: &str) -> Vec<u8> {
    let text = fs::read_to_string(file_of(dir, key)).unwrap();
    fs::write(file_of(dir, key), format!("{line}\n{text}")).unwrap();
    fs::read(file_of(dir, key)).unwrap()
}

/// Whatever a newer noido keeps at the top of an entry may be the user's.
#[test]
fn what_a_newer_noido_wrote_is_copied_before_a_move_replaces_it() {
    let draft = |bytes: &[u8]| DocKey::new(bytes, Path::new("/papers/draft.pdf"));
    let last = DocKey::new(b"final", Path::new("/papers/final.pdf"));
    // With all the annotations there are, none among them; and with the
    // same key, of another value.
    for (there, line) in [
        (state(3), ""),
        (annotated(5), ""),
        (annotated(5), "drawings = [\"draft's\"]"),
    ] {
        let dir = TempDir::new().unwrap();
        plant(&dir, &draft(b"draft"), &annotated(5));
        prepend(&dir, &draft(b"draft"), line);
        plant(&dir, &last, &there);
        let original = prepend(&dir, &last, "drawings = [\"final's\"]");
        let store = Store::at(dir.path());
        let mut slot = slot(&store, &draft(b"draft"));
        store.rekey(&mut slot, draft(b"final"));
        for page in [6, 7] {
            let mut state = annotated(5);
            state.view.centre.page = page;
            store.save(&slot, &state).unwrap();
            store.flush();
        }
        assert_eq!(copies(&dir).len(), 1, "{line}: {:?}", copies(&dir));
        assert_eq!(fs::read(copy_of(&dir, &last)).unwrap(), original, "{line}");
    }
}

#[test]
fn what_a_newer_noido_wrote_needs_no_copy_when_the_new_entry_has_it() {
    let dir = TempDir::new().unwrap();
    let key = |path: &str| DocKey::new(b"pdf a", Path::new(path));
    plant(&dir, &key("/papers/a.pdf"), &annotated(3));
    // The empty lists are this build's own, which it leaves out.
    prepend(
        &dir,
        &key("/papers/a.pdf"),
        "drawings = [\"mine\"]\npins = []\nhighlights = []\npages = []\nscale_to_fit = false",
    );
    let store = Store::at(dir.path());
    let slots = ["/papers/a.pdf", "/papers/b.pdf"].map(|path| slot(&store, &key(path)));
    for slot in &slots {
        let mut state = annotated(3);
        state.pins = Pins::from_sorted([2]);
        store.save(slot, &state).unwrap();
        store.flush();
    }
    assert!(copies(&dir).is_empty(), "{:?}", copies(&dir));
    let text = fs::read_to_string(store.state_path(&slots[0])).unwrap();
    assert!(text.contains("drawings"), "{text}");
}

/// A key of this build's own that it leaves out when empty is nothing to
/// lose.
#[test]
fn an_empty_list_in_a_file_is_replaced_without_a_copy() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    let slot = slot(&store, &key);
    plant(&dir, &key, &state(3));
    prepend(
        &dir,
        &key,
        "pins = []\nnotes = []\nhighlights = []\npages = []\nscale_to_fit = false",
    );
    store.save(&slot, &state(4)).unwrap();
    store.flush();
    assert!(copies(&dir).is_empty(), "{:?}", copies(&dir));
}

/// A highlight row in a colour that this build doesn't know.
const NEW_COLOUR: &str = "\n[[highlights]]\nstart_part = 1\nstart_char = 3\n\
     end_part = 1\nend_char = 9\ncolour = \"mauve\"\nquote = \"a word\"\n\
     note = \"on mauve\"\nfuture_row = \"m\"\n";

#[test]
fn a_highlight_in_an_unknown_colour_is_kept_as_it_was() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", Path::new("/papers/a.pdf"));
    // Before a known highlight on the same range, which has an unknown
    // field of its own.
    let (store, _) = damaged(&dir, &key, |text| {
        text.replacen(
            "[[highlights]]",
            &format!("{NEW_COLOUR}\n[[highlights]]\nfuture_row = \"known\""),
            1,
        )
        .into_bytes()
    });
    let row = toml::from_str::<toml::Table>(NEW_COLOUR).unwrap()["highlights"][0].clone();
    let (mut slot, state) = store.load(key.clone());
    let mut state = state.unwrap();
    assert_eq!(state.annotations.len(), 2, "shown: {:?}", state.annotations);
    store.save(&slot, &state).unwrap();
    store.rekey(&mut slot, DocKey::new(b"pdf b", key_path()));
    store.save(&slot, &state).unwrap();
    store.flush();
    let rows = |slot: &Slot| {
        let text = fs::read_to_string(store.state_path(slot)).unwrap();
        toml::from_str::<toml::Table>(&text).unwrap()["highlights"].clone()
    };
    let saved = rows(&slot);
    let saved = saved.as_array().unwrap();
    assert_eq!(saved.len(), 2);
    assert!(saved.contains(&row), "{saved:?}");
    let known = saved.iter().find(|r| **r != row).unwrap();
    assert_eq!(known["future_row"].as_str(), Some("known"));

    // Also when it is all there is.
    state.annotations.clear();
    store.save(&slot, &state).unwrap();
    store.flush();
    assert_eq!(rows(&slot).as_array(), Some(&vec![row]));
    assert!(copies(&dir).is_empty(), "{:?}", copies(&dir));
    set_age(&store.state_path(&slot), 60);
    store.prune(0);
    assert!(store.state_path(&slot).exists(), "pruned");
}

fn key_path() -> &'static Path {
    Path::new("/papers/a.pdf")
}

#[test]
fn a_note_in_an_unknown_colour_is_kept_as_it_was() {
    let row = "[[notes]]\nkind = \"spot\"\npart = 2\nchar = 4\ncolour = \"mauve\"\nnote = \"n\"\n";
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", key_path());
    let (store, _) = damaged(&dir, &key, |text| format!("{text}\n{row}").into_bytes());
    let (slot, state) = store.load(key.clone());
    let state = state.unwrap();
    assert_eq!(state.annotations.len(), 2);
    store.save(&slot, &state).unwrap();
    store.flush();
    let row = toml::from_str::<toml::Table>(row).unwrap()["notes"][0].clone();
    let text = fs::read_to_string(file_of(&dir, &key)).unwrap();
    let saved = toml::from_str::<toml::Table>(&text).unwrap();
    assert!(saved["notes"].as_array().unwrap().contains(&row), "{text}");
    assert!(copies(&dir).is_empty(), "{:?}", copies(&dir));
}

#[test]
fn a_colour_that_is_no_name_is_damage() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", key_path());
    let (store, _) = damaged(&dir, &key, |text| {
        let bad = NEW_COLOUR.replace("\"mauve\"", "3");
        format!("{text}{bad}").into_bytes()
    });
    let (slot, state) = store.load(key);
    store.save(&slot, &state.unwrap()).unwrap();
    store.flush();
    assert_eq!(copies(&dir).len(), 1);
}

/// [`damaged`]'s entry with the line of its key `field` made `line`.
fn with_field(text: &str, field: &str, line: &str) -> String {
    let old = text.lines().find(|l| l.starts_with(&format!("{field} = ")));
    match old {
        Some(old) => text.replacen(old, line, 1),
        // One that is only written when it is set.
        None => format!("{line}\n{text}"),
    }
}

/// Every field of the view, with a value that can't be read.
const UNREADABLE: [(&str, &str); 19] = [
    ("preset", "3"),
    ("zoom", "\"fit-height\""),
    ("scale", "\"big\""),
    ("continuous", "\"sideways\""),
    ("dual", "3"),
    ("odd_left", "\"auto\""),
    ("gapless", "0.5"),
    ("page", "\"iv\""),
    ("x", "\"left\""),
    ("y", "true"),
    ("anchor_part", "-1"),
    ("anchor_char", "\"a\""),
    ("layout", "7"),
    ("sidebar_open", "\"half\""),
    ("sidebar_width", "\"wide\""),
    ("sidebar_tab", "\"notes\""),
    ("scale_to_fit", "\"width\""),
    ("pagelet", "\"corner\""),
    ("frame", "\"left half\""),
];

#[test]
fn a_view_field_that_cannot_be_read_costs_only_itself() {
    for (field, value) in UNREADABLE {
        let dir = TempDir::new().unwrap();
        let key = DocKey::new(b"pdf a", key_path());
        let line = format!("{field} = {value}");
        let (store, original) = damaged(&dir, &key, |text| {
            with_field(&text, field, &line).into_bytes()
        });
        let (slot, loaded) = store.load(key.clone());
        let loaded = loaded.unwrap_or_else(|| panic!("refused for {line}"));
        assert_eq!(loaded.annotations.len(), 2, "{line}");
        assert_eq!(loaded.pins, Pins::from_sorted([2, 7]), "{line}");
        if field != "page" {
            assert_eq!(loaded.view.centre.page, 3, "{line}");
        }

        // Saved as it was given, with a new note: the value is still there.
        let mut state = loaded.clone();
        state.annotations.push(spot(3, 1, "new"));
        store.save(&slot, &state).unwrap();
        store.flush();
        let text = fs::read_to_string(file_of(&dir, &key)).unwrap();
        assert!(text.lines().any(|l| l == line), "{line} went:\n{text}");
        assert!(copies(&dir).is_empty(), "{line}: copied for nothing");
        assert_ne!(text.as_bytes(), original);
        assert_eq!(store.load(key).1, Some(state), "{line}");
    }
}

#[test]
fn a_view_field_that_is_missing_is_its_default() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", key_path());
    let (store, _) = damaged(&dir, &key, |text| {
        text.lines()
            .filter(|l| {
                !UNREADABLE
                    .iter()
                    .any(|(f, _)| l.starts_with(&format!("{f} = ")))
            })
            .collect::<Vec<_>>()
            .join("\n")
            .into_bytes()
    });
    let loaded = loaded(&store, &key).expect("refused");
    assert_eq!(loaded.annotations.len(), 2);
    assert_eq!(
        loaded.view,
        ViewState {
            zoom: ZoomMode::FitWidth,
            scale: 1.0,
            continuous: true,
            dual: false,
            odd_left: true,
            gapless: false,
            centre: DocPoint {
                page: 0,
                x: 0.0,
                y: 0.0
            },
        }
    );
}

#[test]
fn an_unread_value_goes_with_one_copy_once_the_reader_sets_another() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", key_path());
    let (store, _) = damaged(&dir, &key, |text| {
        with_field(&text, "zoom", "zoom = \"fit-height\"").into_bytes()
    });
    let (slot, loaded) = store.load(key.clone());
    let loaded = loaded.unwrap();
    assert_eq!(loaded.view.zoom, ZoomMode::FitWidth);
    let text = || fs::read_to_string(file_of(&dir, &key)).unwrap();
    store.save(&slot, &loaded).unwrap();
    store.flush();
    let newer = text();
    assert!(copies(&dir).is_empty());

    let mut state = loaded.clone();
    state.view.zoom = ZoomMode::FitPage;
    store.save(&slot, &state).unwrap();
    store.flush();
    assert!(text().contains("zoom = \"fit-page\""), "{}", text());
    assert_eq!(copies(&dir).len(), 1);
    assert_eq!(fs::read_to_string(copy_of(&dir, &key)).unwrap(), newer);

    // Fit width is now the reader's choice, not what was made of the other.
    state.annotations.push(spot(3, 1, "new"));
    state.view.zoom = ZoomMode::FitWidth;
    store.save(&slot, &state).unwrap();
    store.flush();
    assert!(text().contains("zoom = \"fit-width\""), "{}", text());
    assert_eq!(copies(&dir).len(), 1);
}

#[test]
fn an_unread_page_goes_with_its_place() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", key_path());
    let (store, _) = damaged(&dir, &key, |text| {
        with_field(&text, "page", "page = \"iv\"").into_bytes()
    });
    let (slot, loaded) = store.load(key.clone());
    let mut state = loaded.unwrap();
    // Read on, on the first page.
    state.view.centre.y += 50.0;
    store.save(&slot, &state).unwrap();
    store.flush();
    let text = fs::read_to_string(file_of(&dir, &key)).unwrap();
    assert!(text.contains("\npage = 0\n"), "{text}");
    assert_eq!(copies(&dir).len(), 1);
}

#[test]
fn an_unread_value_that_a_move_would_replace_is_copied() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", key_path());
    let (store, original) = damaged(&dir, &key, |text| {
        with_field(&text, "zoom", "zoom = \"fit-height\"").into_bytes()
    });
    let mut other = slot(&store, &DocKey::new(b"pdf b", Path::new("/papers/b.pdf")));
    // It has every annotation there, and not the zoom.
    let (_, state) = store.load(key.clone());
    store.save(&other, &state.unwrap()).unwrap();
    store.rekey(
        &mut other,
        DocKey::new(b"pdf a", Path::new("/papers/b.pdf")),
    );
    store.flush();
    assert_eq!(copies(&dir).len(), 1);
    assert_eq!(fs::read(copy_of(&dir, &key)).unwrap(), original);
}

#[test]
fn prune_keeps_an_old_entry_with_something_it_does_not_know() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let keys: Vec<_> = ["plain", "drawn", "zoomed", "windowed", "kept"]
        .iter()
        .map(|name| DocKey::new(name.as_bytes(), Path::new("/papers/a.pdf")))
        .collect();
    for key in &keys {
        plant(&dir, key, &state(1));
    }
    append(&dir, &keys[1], "[[drawings]]\npage = 2\n");
    let zoomed = fs::read_to_string(file_of(&dir, &keys[2])).unwrap();
    let zoomed = with_field(&zoomed, "zoom", "zoom = \"fit-height\"");
    fs::write(file_of(&dir, &keys[2]), zoomed).unwrap();
    // Older noidos wrote this one.
    prepend(&dir, &keys[3], "window = \"a.window.ron\"\n");
    for key in &keys[..4] {
        set_age(&file_of(&dir, key), 60);
    }
    store.prune(1);
    let there: Vec<_> = keys.iter().map(|k| file_of(&dir, k).exists()).collect();
    assert_eq!(there, [false, true, true, false, true]);
}

/// A store with [`annotated`]'s entry for `key`, given to the open document
/// whose slot this is.
fn given(dir: &TempDir, key: &DocKey) -> (Store, Slot) {
    plant(dir, key, &annotated(3));
    let store = Store::at(dir.path());
    let slot = slot(&store, key);
    (store, slot)
}

/// A window gives up on a load that is still running, and the document is
/// opened in another: the load reads the file all the same.
#[test]
fn a_load_that_was_given_up_costs_no_copy() {
    for given_up in [true, false] {
        let dir = TempDir::new().unwrap();
        let key = DocKey::new(b"pdf a", key_path());
        let (store, first) = given(&dir, &key);
        let late = slot(&store, &key);
        let late = (!given_up).then_some(late);
        // Without the annotations: the reader has deleted them.
        store.save(&first, &state(3)).unwrap();
        store.flush();
        assert!(copies(&dir).is_empty(), "given up: {given_up}");
        drop(late);
    }
}

#[cfg(unix)]
#[test]
fn a_load_that_could_not_read_the_file_costs_no_copy() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", key_path());
    let (store, first) = given(&dir, &key);
    if !lock(&file_of(&dir, &key)) {
        return;
    }
    let late = store.load(key.clone());
    assert_eq!(late.1, None);
    set_mode(&file_of(&dir, &key), 0o600);
    store.save(&first, &state(3)).unwrap();
    store.flush();
    assert!(copies(&dir).is_empty());
    // It is the other that was given nothing.
    store.save(&first, &annotated(4)).unwrap();
    store.save(&late.0, &state(5)).unwrap();
    store.flush();
    assert_eq!(copies(&dir).len(), 1);
}

#[test]
fn a_load_that_was_given_up_leaves_the_file_to_be_moved() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", key_path());
    let (store, mut first) = given(&dir, &key);
    drop(slot(&store, &key));
    let rebuilt = DocKey::new(b"pdf a, rebuilt", key_path());
    store.rekey(&mut first, rebuilt.clone());
    store.flush();
    assert!(!store.take_failure(&first), "not moved");
    assert!(!file_of(&dir, &key).exists());
    assert!(file_of(&dir, &rebuilt).exists());
    // What the document was given goes along.
    store.save(&first, &state(3)).unwrap();
    store.flush();
    assert!(copies(&dir).is_empty());
}

/// What `key`'s file says its annotations' places are for.
fn anchored_in(dir: &TempDir, key: &DocKey) -> Option<String> {
    let text = fs::read_to_string(file_of(dir, key)).unwrap();
    let entry = toml::from_str::<toml::Table>(&text).unwrap();
    Some(entry.get("anchored_in")?.as_str()?.to_owned())
}

#[test]
fn a_move_whose_save_never_came_is_still_an_edit_at_the_next_start() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", key_path());
    let rebuilt = DocKey::new(b"pdf a, rebuilt", key_path());
    let (store, mut first) = given(&dir, &key);
    assert!(!first.edited());
    store.rekey(&mut first, rebuilt.clone());
    assert!(first.edited(), "not looked for in the new text yet");
    store.flush();

    let (mut next, loaded) = Store::at(dir.path()).load(rebuilt.clone());
    assert_eq!(loaded, Some(annotated(3)));
    assert!(next.edited(), "taken for anchored");

    // Nor is a save before the text was looked at the end of it.
    store.save(&next, &annotated(4)).unwrap();
    store.flush();
    assert_eq!(anchored_in(&dir, &rebuilt), Some(key.hex()));
    assert!(slot(&store, &rebuilt).edited());

    next.set_anchored();
    assert!(!next.edited());
    store.save(&next, &annotated(4)).unwrap();
    store.flush();
    assert_eq!(anchored_in(&dir, &rebuilt), Some(rebuilt.hex()));
    assert!(!slot(&store, &rebuilt).edited());
}

/// An older noido, which leaves the mark as it is, may have moved the
/// highlights in between: nothing but a search says that they are back.
#[test]
fn a_document_that_changes_back_is_looked_through_again() {
    let a = DocKey::new(b"pdf a", key_path());
    let b = DocKey::new(b"pdf b", key_path());
    // Changed back while noido is closed, or while it is open.
    for open in [false, true] {
        let dir = TempDir::new().unwrap();
        plant(&dir, &a, &annotated(3));
        fs::rename(file_of(&dir, &a), file_of(&dir, &b)).unwrap();
        let store = Store::at(dir.path());
        let first = if open {
            let mut slot = slot(&store, &b);
            store.rekey(&mut slot, a.clone());
            slot
        } else {
            slot(&store, &a)
        };
        assert!(first.edited(), "b's places taken for a's, open: {open}");
        // Also where no save comes after the move.
        store.flush();
        let mut next = slot(&Store::at(dir.path()), &a);
        assert!(next.edited(), "after the move, open: {open}");
        // Nor is one before the search an end of it.
        store.save(&first, &annotated(3)).unwrap();
        assert!(slot(&store, &a).edited(), "after a save, open: {open}");
        next.set_anchored();
        store.save(&next, &annotated(3)).unwrap();
        assert!(!slot(&store, &a).edited(), "searched, open: {open}");
    }
}

/// The rows of the list `name` in `key`'s file.
fn rows_of(dir: &TempDir, key: &DocKey, name: &str) -> Vec<toml::Value> {
    let text = fs::read_to_string(file_of(dir, key)).unwrap();
    let entry = toml::from_str::<toml::Table>(&text).unwrap();
    entry[name].as_array().cloned().unwrap_or_default()
}

/// This build doesn't look for a row that it doesn't know. One that does is
/// told which contents its place is for, and looks for it there.
#[test]
fn a_row_that_was_not_looked_for_says_what_its_place_is_for() {
    let foreign = [
        ("highlights", NEW_COLOUR),
        (
            "notes",
            "\n[[notes]]\nkind = \"spot\"\npart = 2\nchar = 4\ncolour = \"mauve\"\nquote = \"\"\nnote = \"n\"\n",
        ),
        (
            "notes",
            "\n[[notes]]\nkind = \"margin\"\npart = 1\nchar = 2\nquote = \"\"\nnote = \"m\"\n",
        ),
    ];
    for (list, row) in foreign {
        let dir = TempDir::new().unwrap();
        let [a, b, c] = [b"a", b"b", b"c"].map(|bytes| DocKey::new(bytes, key_path()));
        let (store, _) = damaged(&dir, &a, |text| {
            let text = text
                .replace(
                    "colour = \"yellow\"",
                    "colour = \"yellow\"\nquote = \"a word\"",
                )
                .replace("note = \"kept\"", "note = \"kept\"\nquote = \"\"");
            format!("{text}{row}").into_bytes()
        });
        let is_foreign = |row: &toml::Value| {
            row.get("colour").and_then(toml::Value::as_str) == Some("mauve")
                || row.get("kind").and_then(toml::Value::as_str) == Some("margin")
        };
        let saved = |key: &DocKey| -> (toml::Value, Vec<toml::Value>) {
            let (foreign, known): (Vec<_>, Vec<_>) =
                rows_of(&dir, key, list).into_iter().partition(is_foreign);
            assert_eq!(foreign.len(), 1);
            (foreign[0].clone(), known)
        };
        let as_it_was = saved(&a).0;
        // Looked for in the contents of `b`, and again in those of `c`.
        for key in [&b, &c] {
            let (mut slot, state) = store.load(key.clone());
            store.save(&slot, state.as_ref().unwrap()).unwrap();
            store.flush();
            slot.set_anchored();
            store.save(&slot, &state.unwrap()).unwrap();
            store.flush();
            assert_eq!(anchored_in(&dir, key), Some(key.hex()));
            let (foreign, known) = saved(key);
            let mut expected = as_it_was.clone();
            let table = expected.as_table_mut().unwrap();
            table.insert("anchored_in".into(), a.hex().into());
            assert_eq!(foreign, expected);
            assert!(known.iter().all(|row| row.get("anchored_in").is_none()));
        }
        assert!(copies(&dir).is_empty(), "{:?}", copies(&dir));

        // To a noido that knows it, the document isn't done with.
        let text = fs::read_to_string(file_of(&dir, &c)).unwrap();
        let text = text.replace("mauve", "green").replace("margin", "spot");
        fs::write(file_of(&dir, &c), text).unwrap();
        drop(store);
        let store = Store::at(dir.path());
        let (mut slot, state) = store.load(c.clone());
        let state = state.unwrap();
        assert_eq!(state.annotations.len(), 3, "{row}");
        assert!(slot.edited(), "over the wrong text: {row}");
        store.save(&slot, &state).unwrap();
        assert!(store.load(c.clone()).0.edited(), "{row}");
        slot.set_anchored();
        store.save(&slot, &state).unwrap();
        store.flush();
        assert!(!store.load(c.clone()).0.edited(), "{row}");
        assert!(
            rows_of(&dir, &c, list)
                .iter()
                .all(|row| row.get("anchored_in").is_none())
        );
    }
}

/// Without a quote a row can't be looked for, so what its place is for is
/// said of it alone, and doesn't have the document searched.
#[test]
fn a_row_without_a_quote_says_which_contents_its_place_is_in() {
    let dir = TempDir::new().unwrap();
    let [a, b] = [b"a", b"b"].map(|bytes| DocKey::new(bytes, key_path()));
    let old = [
        highlight((1, 3), (1, 9), HighlightColour::Yellow),
        spot(2, 4, "old"),
    ];
    let new = [
        highlight((3, 3), (3, 9), HighlightColour::Yellow),
        spot(4, 4, "new"),
    ];
    let with = |annotations: Vec<Annotation>| DocState {
        annotations,
        ..state(3)
    };
    let marks = |list: &str| -> Vec<Option<String>> {
        let mark = |row: &toml::Value| Some(row.get("anchored_in")?.as_str()?.to_owned());
        rows_of(&dir, &b, list).iter().map(mark).collect()
    };
    let old_places = |state: &Option<DocState>| -> Vec<bool> {
        let rows = &state.as_ref().unwrap().annotations;
        rows.iter().map(|row| row.old_place).collect()
    };
    plant(&dir, &a, &with(old.to_vec()));
    let text = fs::read_to_string(file_of(&dir, &a)).unwrap();
    assert_eq!(text.matches("anchored_in").count(), 1, "{text}");

    let store = Store::at(dir.path());
    let (_, unchanged) = store.load(a.clone());
    assert_eq!(old_places(&unchanged), [false, false]);
    let (mut slot, rebuilt) = store.load(b.clone());
    assert_eq!(old_places(&rebuilt), [true, true]);

    // Two are made before the text is searched.
    let mut all = rebuilt.unwrap().annotations;
    all.extend(new);
    store.save(&slot, &with(all.clone())).unwrap();
    store.flush();
    for list in ["highlights", "notes"] {
        assert_eq!(marks(list), [None, Some(b.hex())], "{list}");
    }
    let (next, loaded) = store.load(b.clone());
    assert!(next.edited());
    assert_eq!(old_places(&loaded), [true, false, true, false]);

    // And after: the older ones still have their old places.
    slot.set_anchored();
    store.save(&slot, &with(all)).unwrap();
    store.flush();
    for list in ["highlights", "notes"] {
        assert_eq!(marks(list), [Some(String::new()), None], "{list}");
    }
    let (next, loaded) = store.load(b.clone());
    assert!(!next.edited(), "nothing to look for");
    assert_eq!(old_places(&loaded), [true, false, true, false]);
}

/// Pages that could not be read when the text was searched: it isn't done,
/// and the next start knows which to try. Only for those very contents.
#[test]
fn a_search_that_missed_pages_is_not_done() {
    let dir = TempDir::new().unwrap();
    let [a, b] = [b"a", b"b"].map(|bytes| DocKey::new(bytes, key_path()));
    let (store, mut first) = given(&dir, &a);
    store.rekey(&mut first, b.clone());
    assert!(first.set_searched(vec![2, 7]), "nothing new");
    assert!(!first.set_searched(vec![2, 7]), "something new");
    assert!(first.edited());
    store.save(&first, &annotated(3)).unwrap();
    let next = slot(&store, &b);
    assert!(next.edited());
    assert_eq!(next.unread_pages(), [2, 7]);
    // A row that wasn't looked for with the rest needs all of the text.
    let text = fs::read_to_string(file_of(&dir, &b)).unwrap();
    let row = "[[notes]]\nkind = \"spot\"\npart = 1\nchar = 2\nnote = \"m\"\nquote = \"\"\nanchored_in = \"x\"\n";
    let other = TempDir::new().unwrap();
    fs::create_dir_all(docs(&other)).unwrap();
    fs::write(file_of(&other, &b), format!("{text}\n{row}")).unwrap();
    let mixed = slot(&Store::at(other.path()), &b);
    assert!(mixed.edited() && mixed.unread_pages().is_empty());
    // Nor does it hold in other contents, or back in these.
    let mut moved = slot(&store, &a);
    assert!(moved.edited() && moved.unread_pages().is_empty());
    store.rekey(&mut moved, b.clone());
    assert!(moved.edited() && moved.unread_pages().is_empty());
    drop(moved);
    let mut last = slot(&store, &b);
    assert!(last.edited() && last.unread_pages().is_empty());
    assert!(last.set_searched(Vec::new()));
    assert!(!last.edited());
    store.save(&last, &annotated(3)).unwrap();
    store.flush();
    let text = fs::read_to_string(file_of(&dir, &b)).unwrap();
    assert!(!text.contains("unread_pages"), "{text}");
}

/// A list that can't be read says that some pages were missed, not which.
#[test]
fn a_list_of_missed_pages_that_cannot_be_read_is_no_list() {
    for list in ["3", "[1, \"two\"]", "[-1]"] {
        let dir = TempDir::new().unwrap();
        let key = DocKey::new(b"pdf a", key_path());
        plant(&dir, &key, &annotated(3));
        prepend(&dir, &key, &format!("unread_pages = {list}"));
        let (slot, state) = Store::at(dir.path()).load(key);
        assert_eq!(state, Some(annotated(3)), "{list}");
        assert!(slot.edited() && slot.unread_pages().is_empty(), "{list}");
    }
}

/// `file`, an entry, without its mark, as a noido from before it wrote it.
fn unmark(file: &Path) {
    let text = fs::read_to_string(file).unwrap();
    let old: String = text
        .lines()
        .filter(|line| !line.starts_with("anchored_in = "))
        .map(|line| format!("{line}\n"))
        .collect();
    fs::write(file, old).unwrap();
}

/// Gives `key`'s file the name an older noido gave it, all of the hash.
fn with_old_name(dir: &TempDir, key: &DocKey) -> PathBuf {
    let old = docs(dir).join(format!("{}.toml", key.hex()));
    fs::rename(file_of(dir, key), &old).unwrap();
    old
}

/// [`annotated`]'s entry for `key` as a noido from before the mark left it.
fn plant_old(dir: &TempDir, key: &DocKey) -> PathBuf {
    plant(dir, key, &annotated(3));
    unmark(&file_of(dir, key));
    with_old_name(dir, key)
}

/// Before the mark, or with one that is no hash, the file's name counts.
#[test]
fn an_entry_without_a_mark_goes_by_its_name() {
    for mark in ["", "anchored_in = 3"] {
        let dir = TempDir::new().unwrap();
        let key = DocKey::new(b"pdf a", key_path());
        plant(&dir, &key, &annotated(3));
        unmark(&file_of(&dir, &key));
        prepend(&dir, &key, mark);
        with_old_name(&dir, &key);
        let store = Store::at(dir.path());
        assert!(!slot(&store, &key).edited(), "{mark}");
        let rebuilt = DocKey::new(b"pdf a, rebuilt", key_path());
        let (moved, loaded) = store.load(rebuilt.clone());
        assert_eq!(loaded, Some(annotated(3)), "{mark}");
        assert!(moved.edited(), "{mark}");
        // The name is the new one from here on, so a save has to say.
        store.flush();
        store.save(&moved, &annotated(3)).unwrap();
        store.flush();
        assert_eq!(anchored_in(&dir, &rebuilt), Some(key.hex()), "{mark}");
        assert!(copies(&dir).is_empty(), "{mark}");
    }
}

/// An older noido gave the file the name of the contents it found, also when
/// they weren't those that the highlights were made in. Where nobody looked
/// for them then, the name is no proof of their places, now or later.
#[test]
fn a_name_that_is_not_to_be_trusted_says_nothing_of_the_places() {
    let old_places =
        |state: &DocState| -> Vec<bool> { state.annotations.iter().map(|a| a.old_place).collect() };
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"a text", key_path());
    let quoteless = DocState {
        annotations: vec![
            highlight((1, 3), (1, 9), HighlightColour::Yellow),
            spot(2, 4, "old"),
        ],
        ..state(3)
    };
    plant(&dir, &key, &quoteless);
    unmark(&file_of(&dir, &key));
    let old = with_old_name(&dir, &key);
    // The first opening saves nothing.
    for opening in 1..=2 {
        let store = Store::at(dir.path());
        let (mut slot, _) = store.load(key.clone());
        assert!(!slot.edited(), "{opening}");
        assert!(slot.distrust_name(), "{opening}");
        assert!(slot.edited(), "{opening}");
        assert!(!slot.distrust_name(), "told twice, {opening}");
        store.flush();
        assert!(old.exists(), "the name says more than the new one would");
    }

    // Saved, with one that is made now, it has a mark, which is none of these
    // contents, and needs its old name no more.
    let store = Store::at(dir.path());
    let (mut slot, state) = store.load(key.clone());
    slot.distrust_name();
    let mut state = state.unwrap();
    for annotation in &mut state.annotations {
        annotation.old_place = true;
    }
    state
        .annotations
        .push(highlight((7, 3), (7, 9), HighlightColour::Yellow));
    store.save(&slot, &state).unwrap();
    store.flush();
    assert!(!old.exists());
    let (mut slot, loaded) = store.load(key.clone());
    assert!(!slot.distrust_name(), "there is a mark");
    let mut places = old_places(&loaded.unwrap());
    places.sort_unstable();
    assert_eq!(places, [false, true, true]);
    // One that is new has nothing from before.
    let new = DocKey::new(b"new", Path::new("/papers/new.md"));
    assert!(!store.load(new).0.distrust_name());
}

/// The move itself says what the places are for: noido may end, or the disk
/// be full, before the save after it. Whatever else is in the file stays.
#[test]
fn an_entry_without_a_mark_gets_one_as_it_moves() {
    let rebuilt = DocKey::new(b"pdf a, rebuilt", key_path());
    for (mark, line) in [
        ("", "# by hand\nfuture = 7 # odd"),
        ("anchored_in = 3 # no hash", "future = 7"),
    ] {
        for open in [true, false] {
            let dir = TempDir::new().unwrap();
            let key = DocKey::new(b"pdf a", key_path());
            plant(&dir, &key, &annotated(3));
            unmark(&file_of(&dir, &key));
            let bare = prepend(&dir, &key, line);
            if !mark.is_empty() {
                prepend(&dir, &key, mark);
            }
            with_old_name(&dir, &key);
            let store = Store::at(dir.path());
            if open {
                let mut slot = slot(&store, &key);
                store.rekey(&mut slot, rebuilt.clone());
            } else {
                assert!(slot(&store, &rebuilt).edited());
            }
            drop(store);
            assert_eq!(names(&docs(&dir)), [rebuilt.file_name()]);
            let text = fs::read_to_string(file_of(&dir, &rebuilt)).unwrap();
            let expected = format!(
                "anchored_in = \"{}\"\n{}",
                key.hex(),
                String::from_utf8(bare).unwrap()
            );
            assert_eq!(text, expected, "open: {open}");
            let (next, loaded) = Store::at(dir.path()).load(rebuilt.clone());
            assert!(next.edited(), "taken for anchored, open: {open}");
            assert_eq!(loaded, Some(annotated(3)));
        }
    }
}

/// Where the mark can't be put in as a line of its own, the entry is written
/// anew with it: all that is in it stays, in another form.
#[test]
fn an_entry_that_takes_no_line_is_marked_too() {
    let [a, b] = [b"a", b"b"].map(|bytes| DocKey::new(bytes, key_path()));
    let mark = |key: &DocKey| format!("anchored_in = \"{}\"\n", key.hex());
    let line = "above\nanchored_in = \"y\"\nbelow";
    let edits: [(&str, &dyn Fn(String) -> String); 6] = [
        ("a line of a note", &|text| text.replace(&mark(&a), "")),
        (
            "the mark of the new contents, and a line of a note",
            &|text| text.replace(&mark(&a), &mark(&b)),
        ),
        ("a quoted key", &|text| {
            text.replace(&mark(&a), &format!("\"anchored_in\" = \"{}\"\n", b.hex()))
        }),
        ("an array", &|text| {
            text.replace(&mark(&a), "anchored_in = [\n1,\n]\n")
        }),
        ("a byte order mark", &|text| {
            format!("\u{feff}{}", text.replace(&mark(&a), ""))
        }),
        ("a row with a mark", &|text| {
            text.replace(&mark(&a), "") + "anchored_in = \"x\"\n"
        }),
    ];
    for (what, edit) in edits {
        for note in ["n", line] {
            let dir = TempDir::new().unwrap();
            let mut state = annotated(3);
            state.annotations[0].note = Some(Note::new(note));
            plant(&dir, &a, &state);
            let text = edit(fs::read_to_string(file_of(&dir, &a)).unwrap());
            let text = format!("{text}\n[[drawings]]\nat = 1979-05-27T07:32:00Z\n");
            fs::write(file_of(&dir, &a), &text).unwrap();
            let mut expected = toml::from_str::<toml::Table>(&text).unwrap();
            let is_b = expected.get("anchored_in").and_then(toml::Value::as_str) == Some(&b.hex());
            let marked = if is_b { String::new() } else { a.hex() };
            expected.insert("anchored_in".into(), marked.into());

            // Moved, and noido ends before a save.
            with_old_name(&dir, &a);
            let store = Store::at(dir.path());
            assert!(slot(&store, &b).edited(), "{what}: {note}");
            drop(store);
            assert_eq!(names(&docs(&dir)), [b.file_name()]);
            let moved = fs::read_to_string(file_of(&dir, &b)).unwrap();
            let moved = toml::from_str::<toml::Table>(&moved).unwrap();
            assert_eq!(moved, expected, "{what}: {note}");
            let (next, loaded) = Store::at(dir.path()).load(b.clone());
            assert!(next.edited(), "taken for anchored, {what}: {note}");
            assert_eq!(loaded.unwrap().annotations, state.annotations);
        }
    }
}

/// The document that marked the entry as it moved still knows all of it.
#[test]
fn an_entry_marked_as_it_moves_stays_the_documents_own() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", key_path());
    plant_old(&dir, &key);
    let store = Store::at(dir.path());
    let mut slot = slot(&store, &key);
    for contents in [b"two", b"tre"] {
        store.rekey(&mut slot, DocKey::new(contents, key_path()));
        store.flush();
        assert!(!store.take_failure(&slot), "not moved");
    }
    store.save(&slot, &state(3)).unwrap();
    store.flush();
    assert!(copies(&dir).is_empty(), "{:?}", copies(&dir));
}

/// Two files with the same contents, one of them built anew and then back:
/// what it dropped in between was its own, not the other's.
#[test]
fn a_document_back_on_an_entry_it_left_keeps_the_others_annotations() {
    let same = |path: &str| DocKey::new(b"same", Path::new(path));
    let (last, draft) = ("/papers/final.pdf", "/papers/draft.pdf");
    // The entry stays when the one that opened it last is the other, and
    // goes with the draft otherwise.
    for draft_first in [true, false] {
        let dir = TempDir::new().unwrap();
        plant(&dir, &same(last), &annotated(3));
        let store = Store::at(dir.path());
        let (mut drafts, others) = if draft_first {
            let drafts = slot(&store, &same(draft));
            (drafts, slot(&store, &same(last)))
        } else {
            let others = slot(&store, &same(last));
            (slot(&store, &same(draft)), others)
        };
        let rebuilt = DocKey::new(b"draft two", Path::new(draft));
        store.rekey(&mut drafts, rebuilt);
        store.flush();
        assert_eq!(store.take_failure(&drafts), draft_first);
        // The reader deletes the draft's annotations.
        store.save(&drafts, &state(3)).unwrap();
        if !draft_first {
            store.save(&others, &annotated(3)).unwrap();
        }
        store.rekey(&mut drafts, same(draft));
        store.flush();
        assert_eq!(copies(&dir).len(), 1, "draft first: {draft_first}");
        let kept = fs::read_to_string(copy_of(&dir, &same(last))).unwrap();
        assert!(kept.contains("kept"), "{kept}");
    }
}

/// The same the other way round: the document that stayed goes where the
/// other took the entry they shared.
#[test]
fn a_document_that_follows_a_shared_entry_keeps_the_others_annotations() {
    let same = |path: &str| DocKey::new(b"same", Path::new(path));
    let (last, draft) = ("/papers/final.pdf", "/papers/draft.pdf");
    let dir = TempDir::new().unwrap();
    plant(&dir, &same(last), &annotated(3));
    let store = Store::at(dir.path());
    let mut others = slot(&store, &same(last));
    let mut drafts = slot(&store, &same(draft));
    store.rekey(&mut drafts, DocKey::new(b"two", Path::new(draft)));
    store.save(&others, &state(3)).unwrap();
    store.rekey(&mut others, DocKey::new(b"two", Path::new(last)));
    store.flush();
    let kept = fs::read_to_string(copy_of(&dir, drafts.key())).unwrap_or_default();
    assert!(
        kept.contains("kept"),
        "the draft's are gone: {:?}",
        copies(&dir)
    );
}

/// What is in `docs` once a document at `path`, with contents of its own,
/// has been saved.
fn named_for(path: &str) -> String {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"x", Path::new(path));
    store.save(&slot(&store, &key), &state(3)).unwrap();
    store.flush();
    let [name] = &names(&docs(&dir))[..] else {
        panic!("not one file");
    };
    let rest = name.strip_suffix(".toml").unwrap();
    let (document, id) = rest.rsplit_once('-').unwrap_or(("", rest));
    assert_eq!(id, &key.hex()[..16]);
    document.to_owned()
}

#[test]
fn a_state_file_is_named_after_its_document() {
    assert_eq!(named_for("/x/Network analysis.pdf"), "Network-analysis");
    assert_eq!(named_for("/x/a (2nd) -- v1.2_b!.pdf"), "a-2nd-v1-2-b");
    assert_eq!(named_for("/x/B\u{f6}cker.pdf"), "B\u{f6}cker");
    assert_eq!(named_for("/x/Bo\u{308}cker.pdf"), "B\u{f6}cker");
    // A mark stays with its letter, as a virama does, or a stroke that isn't
    // composed with it. One that follows no letter goes.
    let hindi = "\u{939}\u{93f}\u{928}\u{94d}\u{926}\u{940}";
    assert_eq!(
        named_for(&format!("/x/{hindi} 2.pdf")),
        format!("{hindi}-2")
    );
    assert_eq!(named_for("/x/ax\u{336}\u{301}b.pdf"), "ax\u{336}\u{301}b");
    assert_eq!(named_for("/x/a-\u{336}1\u{336}.pdf"), "a-1");
    assert_eq!(named_for("/x/???.pdf"), "");
    let long = "\u{5b57}".repeat(100);
    assert_eq!(named_for(&format!("/x/{long}.pdf")), "\u{5b57}".repeat(40));
    let cut = format!("{} {}", "a".repeat(39), "b".repeat(9));
    assert_eq!(named_for(&format!("/x/{cut}.pdf")), "a".repeat(39));
}

/// Saves `state(page)` for `key`, and gives the file an old name.
fn save_with_old_name(dir: &TempDir, key: &DocKey, page: usize) -> PathBuf {
    let store = Store::at(dir.path());
    store.save(&slot(&store, key), &state(page)).unwrap();
    store.flush();
    with_old_name(dir, key)
}

#[test]
fn a_file_with_an_old_name_is_found_and_renamed() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"x", Path::new("/x/a.pdf"));
    save_with_old_name(&dir, &key, 3);
    let store = Store::at(dir.path());
    assert_eq!(store.load(key.clone()).1, Some(state(3)));
    store.flush();
    assert_eq!(names(&docs(&dir)), [key.file_name()]);
    assert_eq!(store.load(key).1, Some(state(3)));
}

#[test]
fn a_renamed_documents_file_is_renamed_when_it_is_opened() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let before = DocKey::new(b"x", Path::new("/x/draft.pdf"));
    let after = DocKey::new(b"x", Path::new("/x/final.pdf"));
    store.save(&slot(&store, &before), &state(3)).unwrap();
    let (slot, loaded) = store.load(after.clone());
    assert_eq!(loaded, Some(state(3)));
    store.flush();
    assert_eq!(names(&docs(&dir)), [after.file_name()]);
    assert!(!store.take_failure(&slot));
}

#[test]
fn copies_of_a_document_that_are_both_open_share_one_file() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let a = DocKey::new(b"x", Path::new("/x/a.pdf"));
    let b = DocKey::new(b"x", Path::new("/x/b.pdf"));
    let of_a = slot(&store, &a);
    store.save(&of_a, &state(1)).unwrap();
    let of_b = slot(&store, &b);
    store.save(&of_a, &state(2)).unwrap();
    store.save(&of_b, &state(3)).unwrap();
    store.save(&of_a, &state(4)).unwrap();
    store.flush();
    assert_eq!(names(&docs(&dir)), [b.file_name()]);
    assert_eq!(store.state_path(&of_a), docs(&dir).join(b.file_name()));
    assert_eq!(store.load(b).1, Some(state(4)));
}

#[test]
fn a_file_renamed_by_another_process_is_saved_to_where_it_is() {
    let dir = TempDir::new().unwrap();
    let (one, two) = (Store::at(dir.path()), Store::at(dir.path()));
    let a = DocKey::new(b"x", Path::new("/x/a.pdf"));
    let b = DocKey::new(b"x", Path::new("/x/b.pdf"));
    let of_a = slot(&one, &a);
    one.save(&of_a, &state(1)).unwrap();
    one.flush();
    two.load(b.clone());
    two.flush();
    one.save(&of_a, &state(2)).unwrap();
    one.flush();
    assert_eq!(names(&docs(&dir)), [b.file_name()]);
    assert_eq!(two.load(b).1, Some(state(2)));
}

#[test]
fn a_file_with_a_new_name_goes_before_a_newer_one_with_an_old_name() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"x", Path::new("/x/a.pdf"));
    let old = save_with_old_name(&dir, &key, 9);
    let text = fs::read_to_string(&old).unwrap();
    fs::remove_file(&old).unwrap();
    let store = Store::at(dir.path());
    store.save(&slot(&store, &key), &state(3)).unwrap();
    store.flush();
    set_age(&docs(&dir).join(key.file_name()), 100);
    fs::write(&old, text).unwrap();
    assert_eq!(store.load(key.clone()).1, Some(state(3)));
    // By path too, for a document that was edited.
    let edited = DocKey::new(b"y", Path::new("/x/a.pdf"));
    assert_eq!(store.load(edited).1, Some(state(3)));
    store.flush();
    assert!(old.exists());
}

/// An older noido doesn't find the new names: it starts the document
/// afresh, in a file with an old name.
#[test]
fn an_older_noidos_entry_does_not_hide_the_notes_of_an_edited_document() {
    let dir = TempDir::new().unwrap();
    let version = |bytes: &[u8]| DocKey::new(bytes, Path::new("/x/a.pdf"));
    save_with_old_name(&dir, &version(b"second"), 9);
    let store = Store::at(dir.path());
    let first = version(b"first");
    plant(&dir, &first, &annotated(3));
    let file = docs(&dir).join(first.file_name());
    let text = fs::read_to_string(&file).unwrap();
    let saved = text.lines().find(|line| line.starts_with("saved")).unwrap();
    fs::write(&file, text.replace(saved, "saved = 1")).unwrap();
    assert_eq!(store.load(version(b"third")).1, Some(annotated(3)));
}

#[test]
fn a_document_renamed_by_case_only_has_its_file_renamed() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = |path: &str| DocKey::new(b"x", Path::new(path));
    plant(&dir, &key("/x/paper.pdf"), &state(3));
    store.load(key("/x/Paper.pdf"));
    store.flush();
    assert_eq!(names(&docs(&dir)), [key("/x/Paper.pdf").file_name()]);
}

#[test]
fn a_file_is_not_renamed_over_another_of_the_same_document() {
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = |path: &str| DocKey::new(b"x", Path::new(path));
    let (a, b) = (key("/x/a.pdf"), key("/x/b.pdf"));
    plant(&dir, &a, &annotated(3));
    let (a_file, b_file) = (file_of(&dir, &a), file_of(&dir, &b));
    fs::write(&b_file, fs::read(&a_file).unwrap()).unwrap();
    set_age(&a_file, 100);
    store.load(a.clone());
    store.flush();
    assert!(a_file.exists() && b_file.exists());
}

/// A directory that can't be listed may hold the file, and in it what
/// another process saved.
#[cfg(unix)]
#[test]
fn a_save_is_held_while_the_directory_cannot_be_listed() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let key = DocKey::new(b"x", Path::new("/x/a.pdf"));
    store.save(&slot(&store, &key), &state(1)).unwrap();
    let (slot, _) = store.load(key.clone());
    store.flush();
    plant(&dir, &key, &annotated(3));
    let allow = |mode| fs::set_permissions(docs(&dir), fs::Permissions::from_mode(mode)).unwrap();
    allow(0o300);
    if fs::read_dir(docs(&dir)).is_ok() {
        allow(0o700);
        return; // Run as root, which lists anything.
    }
    store.save(&slot, &state(2)).unwrap();
    store.flush();
    allow(0o700);
    assert!(store.take_failure(&slot), "not told to save again");
    assert_eq!(loaded(&Store::at(dir.path()), &key), Some(annotated(3)));
}

/// The new name has only a part of the hash: what the old one said of the
/// places in the entry goes into it, and nothing is made of the renaming.
#[test]
fn an_old_entry_without_a_mark_gets_one_as_it_is_renamed() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", key_path());
    let old = plant_old(&dir, &key);
    let bare = fs::read_to_string(&old).unwrap();
    let store = Store::at(dir.path());
    // Two windows, and only the first finds the old name.
    let (first, given) = store.load(key.clone());
    let (second, _) = store.load(key.clone());
    assert_eq!(given, Some(annotated(3)));
    store.flush();
    assert_eq!(names(&docs(&dir)), [key.file_name()]);
    let text = fs::read_to_string(file_of(&dir, &key)).unwrap();
    assert_eq!(text, format!("anchored_in = \"{}\"\n{bare}", key.hex()));
    for slot in [&first, &second] {
        assert!(!slot.edited(), "searched for nothing");
        assert!(!store.take_failure(slot), "to be saved for nothing");
        assert!(!store.loses_work(slot, &annotated(3)));
    }
    // Both were given all that is in it.
    store.save(&first, &state(3)).unwrap();
    store.flush();
    assert!(copies(&dir).is_empty(), "{:?}", copies(&dir));

    // It is the mark that the next start goes by.
    plant_old(&dir, &key);
    let store = Store::at(dir.path());
    assert!(!slot(&store, &key).edited());
    assert!(!slot(&store, &key).edited());
    let rebuilt = DocKey::new(b"pdf a, rebuilt", key_path());
    assert!(slot(&store, &rebuilt).edited(), "taken for anchored");
    store.flush();
    assert_eq!(anchored_in(&dir, &rebuilt), Some(key.hex()));
}

/// As on a full disk: the old name still says what the entry is for, so it
/// is used under that, until it can be marked.
#[test]
fn an_old_entry_that_cannot_be_marked_keeps_its_name() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", key_path());
    let old = plant_old(&dir, &key);
    let bare = fs::read(&old).unwrap();
    let temp = old.with_extension(format!("tmp-{}", std::process::id()));
    fs::create_dir(&temp).unwrap();
    let store = Store::at(dir.path());
    let (first, state) = store.load(key.clone());
    store.flush();
    assert_eq!(state, Some(annotated(3)));
    assert_eq!(fs::read(&old).unwrap(), bare);
    assert!(!file_of(&dir, &key).exists(), "renamed without a mark");
    assert!(!first.edited() && !store.take_failure(&first));
    assert!(!store.loses_work(&first, &annotated(3)));
    assert_eq!(store.state_path(&first), old);
    // A save marks it, and gives it its name.
    fs::remove_dir(&temp).unwrap();
    store.save(&first, &annotated(4)).unwrap();
    store.flush();
    assert_eq!(names(&docs(&dir)), [key.file_name()]);
    let (next, state) = store.load(key.clone());
    assert_eq!(state, Some(annotated(4)));
    assert!(!next.edited());
}

/// noido ended when the mark was written and the file not yet renamed.
#[test]
fn an_old_entry_that_was_marked_and_not_renamed_loses_nothing() {
    let key = DocKey::new(b"pdf a", key_path());
    let rebuilt = DocKey::new(b"pdf a, rebuilt", key_path());
    for (opened, edited) in [(&key, false), (&rebuilt, true)] {
        let dir = TempDir::new().unwrap();
        plant(&dir, &key, &annotated(3));
        with_old_name(&dir, &key);
        let store = Store::at(dir.path());
        let (slot, state) = store.load(opened.clone());
        assert_eq!(state, Some(annotated(3)));
        assert_eq!(slot.edited(), edited);
        store.flush();
        assert_eq!(names(&docs(&dir)), [opened.file_name()]);
        assert_eq!(anchored_in(&dir, opened), Some(key.hex()));
    }
}

/// No noido leaves such a file, so where its places are from isn't known:
/// they are looked for, and nothing in it is given up.
#[test]
fn an_entry_without_a_mark_under_a_new_name_is_looked_through() {
    let [a, b] = [b"a", b"b"].map(|bytes| DocKey::new(bytes, key_path()));
    // Unchanged; moved; and moved to where an old name says that what has
    // it is for the contents of `b`.
    for (opened, over) in [(&a, false), (&b, false), (&b, true)] {
        let dir = TempDir::new().unwrap();
        plant(&dir, &a, &annotated(3));
        unmark(&file_of(&dir, &a));
        let store = Store::at(dir.path());
        let first = if over {
            let mut slot = slot(&store, &a);
            plant(&dir, &b, &state(1));
            with_old_name(&dir, &b);
            store.rekey(&mut slot, b.clone());
            slot
        } else {
            slot(&store, opened)
        };
        assert!(first.edited(), "over: {over}");
        drop((store, first));
        let (next, state) = Store::at(dir.path()).load(opened.clone());
        assert_eq!(state, Some(annotated(3)));
        assert!(next.edited(), "taken for anchored, over: {over}");
        assert!(copies(&dir).is_empty(), "{:?}", copies(&dir));
    }
}

/// An older noido's file beside the new one is neither marked nor renamed.
#[test]
fn an_old_entry_beside_a_new_one_is_left_alone() {
    let dir = TempDir::new().unwrap();
    let key = DocKey::new(b"pdf a", key_path());
    let old = plant_old(&dir, &key);
    let bare = fs::read(&old).unwrap();
    plant(&dir, &key, &annotated(5));
    let store = Store::at(dir.path());
    let rebuilt = DocKey::new(b"pdf a, rebuilt", key_path());
    for opened in [&key, &rebuilt] {
        assert_eq!(store.load(opened.clone()).1, Some(annotated(5)));
        store.flush();
        assert_eq!(fs::read(&old).unwrap(), bare);
        assert!(file_of(&dir, opened).exists());
    }
}

/// The file that goes first can't be read, and another of the same id can:
/// that one is shown, and the other kept before a save replaces it.
#[test]
fn an_entry_found_behind_a_damaged_one_of_its_id_is_no_edit_of_it() {
    // Whether that one can be read in full or not.
    for rest in [String::new(), NEW_COLOUR.replace("\"mauve\"", "3")] {
        let dir = TempDir::new().unwrap();
        let key = DocKey::new(b"pdf a", key_path());
        let old = plant_old(&dir, &key);
        let bare = fs::read_to_string(&old).unwrap() + &rest;
        fs::write(&old, &bare).unwrap();
        fs::write(file_of(&dir, &key), "not toml {{").unwrap();
        let store = Store::at(dir.path());
        let (slot, state) = store.load(key.clone());
        assert_eq!(state, Some(annotated(3)));
        store.flush();
        assert_eq!(fs::read_to_string(&old).unwrap(), bare);
        assert!(store.take_failure(&slot), "not saved where it is found");
        store.save(&slot, &annotated(3)).unwrap();
        store.flush();
        assert!(!store.loses_work(&slot, &annotated(3)));
        assert_eq!(copies(&dir).len(), 1);
        assert_eq!(loaded(&store, &key), Some(annotated(3)));
    }
}

/// Two files of one id: an older noido's for `/x/a.pdf`, and a new one for
/// `/x/b.pdf`, which had the same contents. The first is found by its path
/// once `a` was edited, and the second is the one that goes by the id.
#[test]
fn a_move_leaves_a_file_other_than_the_one_that_was_found() {
    // Whether the file of `a` can be read in full or not.
    for rest in [String::new(), NEW_COLOUR.replace("\"mauve\"", "3")] {
        let dir = TempDir::new().unwrap();
        let a = DocKey::new(b"x", Path::new("/x/a.pdf"));
        let b = DocKey::new(b"x", Path::new("/x/b.pdf"));
        plant(&dir, &a, &annotated(3));
        let old = with_old_name(&dir, &a);
        let bare = fs::read_to_string(&old).unwrap() + &rest;
        fs::remove_file(&old).unwrap();
        plant(&dir, &b, &annotated(5));
        fs::write(&old, &bare).unwrap();
        let of_b = fs::read(file_of(&dir, &b)).unwrap();

        let store = Store::at(dir.path());
        let edited = DocKey::new(b"x, edited", Path::new("/x/a.pdf"));
        let (slot, state) = store.load(edited.clone());
        assert_eq!(state.unwrap().view, annotated(3).view, "{rest}");
        store.flush();
        assert_eq!(fs::read(file_of(&dir, &b)).unwrap(), of_b, "{rest}");
        assert_eq!(fs::read_to_string(&old).unwrap(), bare, "{rest}");
        assert!(store.take_failure(&slot), "not told to save: {rest}");
        store.save(&slot, &annotated(3)).unwrap();
        store.flush();
        assert_eq!(loaded(&store, &edited), Some(annotated(3)), "{rest}");
        assert_eq!(loaded(&store, &b), Some(annotated(5)), "{rest}");
    }
}

/// Leaves `state` for the contents `bytes` of the document at `path` as an
/// older noido does, in a file with an old name, beside what is there.
fn older_noido_saves(dir: &TempDir, bytes: &[u8], path: &str, state: &DocState) -> PathBuf {
    let key = DocKey::new(bytes, Path::new(path));
    let apart = TempDir::new().unwrap();
    plant(&apart, &key, state);
    let file = with_old_name(&apart, &key);
    let to = docs(dir).join(file.file_name().unwrap());
    fs::create_dir_all(docs(dir)).unwrap();
    fs::copy(file, &to).unwrap();
    to
}

/// An older noido left an entry for each of `known`: the contents, where it
/// had them last, and what is in the entry. From then on only this one runs,
/// and each of `opened` is opened in turn, contents and path, by a process of
/// its own. It is to be given what its own entry has, also the next time
/// round, and whether it is saved again or only looked at.
fn each_is_given_its_own(known: &[(&str, &str, DocState)], opened: &[(&str, &str)]) {
    for save in [false, true] {
        let dir = TempDir::new().unwrap();
        for (contents, path, state) in known {
            older_noido_saves(&dir, contents.as_bytes(), path, state);
        }
        for (contents, path) in opened.iter().chain(opened) {
            let own = known.iter().find(|(known, ..)| known == contents).unwrap();
            let store = Store::at(dir.path());
            let key = DocKey::new(contents.as_bytes(), Path::new(path));
            let (slot, state) = store.load(key);
            let case = format!("{contents} at {path}, save: {save}");
            assert_eq!(state.as_ref(), Some(&own.2), "{case}");
            assert!(!slot.edited(), "{case}");
            if save {
                store.save(&slot, &own.2).unwrap();
            }
            store.flush();
            assert_eq!(names(&docs(&dir)).len(), known.len(), "{case}");
        }
    }
}

/// `A` was at `paper.pdf` until it was moved aside, and `B`, known as
/// `draft.pdf`, was put there: both entries say `paper.pdf`.
#[test]
fn a_document_moved_aside_for_a_known_one_keeps_its_notes() {
    each_is_given_its_own(
        &[
            ("A", "/x/paper.pdf", annotated(3)),
            ("B", "/x/paper.pdf", annotated(5)),
        ],
        &[("B", "/x/paper.pdf"), ("A", "/x/paper-v1.pdf")],
    );
}

/// Two worktrees with a version each, that were both at `/a` at some time.
#[test]
fn versions_in_two_worktrees_keep_their_own_notes() {
    each_is_given_its_own(
        &[
            ("v1", "/a/p.pdf", annotated(3)),
            ("v2", "/a/p.pdf", annotated(5)),
        ],
        &[
            ("v2", "/a/p.pdf"),
            ("v1", "/a/p.pdf"),
            ("v2", "/b/p.pdf"),
            ("v1", "/b/p.pdf"),
        ],
    );
}

#[test]
fn documents_that_take_turns_at_one_path_keep_their_own_notes() {
    each_is_given_its_own(
        &[
            ("one", "/x/current.pdf", annotated(3)),
            ("two", "/x/current.pdf", annotated(5)),
        ],
        &[
            ("one", "/x/current.pdf"),
            ("two", "/x/current.pdf"),
            ("one", "/x/one.pdf"),
            ("two", "/x/two.pdf"),
        ],
    );
}

/// That one has none is no sign that they are in the other's entry.
#[test]
fn a_document_without_notes_is_not_given_those_of_another() {
    each_is_given_its_own(
        &[
            ("one", "/x/current.pdf", annotated(3)),
            ("two", "/x/current.pdf", state(9)),
        ],
        &[
            ("one", "/x/current.pdf"),
            ("two", "/x/current.pdf"),
            ("one", "/x/one.pdf"),
        ],
    );
}

/// The document was rebuilt, and an older noido, which knows nothing of the
/// new names, started it afresh. That can't be told from a document that was
/// put in the place of another, so it is what is used. The notes stay on
/// disk, for the contents they were made in.
#[test]
fn a_fresh_start_by_an_older_noido_is_used_and_the_notes_are_left_alone() {
    let dir = TempDir::new().unwrap();
    let version = |bytes: &[u8]| DocKey::new(bytes, Path::new("/x/a.pdf"));
    let notes = plant(&dir, &version(b"first"), &annotated(3));
    older_noido_saves(&dir, b"second", "/x/a.pdf", &state(9));
    let store = Store::at(dir.path());
    let (slot, found) = store.load(version(b"second"));
    assert_eq!(found, Some(state(9)));
    store.save(&slot, &annotated(5)).unwrap();
    store.flush();
    let first = file_of(&dir, &version(b"first"));
    assert_eq!(fs::read(first).unwrap(), notes);
    assert_eq!(loaded(&store, &version(b"first")), Some(annotated(3)));
}

/// An older noido knew three versions of a document. The first was opened
/// since, so its file has a new name, and goes before one with an old name
/// when a fourth is looked for by the path. What was moved over the file of
/// the third is later than that, and mustn't go behind it for its name.
#[test]
fn a_file_moved_over_an_old_one_is_not_hidden_by_an_earlier_version() {
    let dir = TempDir::new().unwrap();
    let version = |bytes: &[u8]| DocKey::new(bytes, Path::new("/x/a.pdf"));
    for (bytes, page) in [(b"1", 1), (b"2", 2), (b"3", 3)] {
        older_noido_saves(&dir, bytes, "/x/a.pdf", &annotated(page));
    }
    let store = Store::at(dir.path());
    store.load(version(b"1"));
    let (mut slot, _) = store.load(version(b"2"));
    // Rebuilt while it is open.
    store.rekey(&mut slot, version(b"3"));
    store.flush();
    assert!(!store.take_failure(&slot));
    set_age(&file_of(&dir, &version(b"1")), 100);
    assert_eq!(loaded(&store, &version(b"4")), Some(annotated(2)));
}

/// As above, with a save: the old file couldn't be renamed when the document
/// was opened, as on a full disk.
#[test]
fn a_file_saved_over_an_old_one_is_not_hidden_by_an_earlier_version() {
    let dir = TempDir::new().unwrap();
    let version = |bytes: &[u8]| DocKey::new(bytes, Path::new("/x/a.pdf"));
    older_noido_saves(&dir, b"1", "/x/a.pdf", &annotated(1));
    let old = older_noido_saves(&dir, b"2", "/x/a.pdf", &annotated(2));
    unmark(&old);
    let temp = old.with_extension(format!("tmp-{}", std::process::id()));
    fs::create_dir(&temp).unwrap();
    let store = Store::at(dir.path());
    store.load(version(b"1"));
    let (slot, _) = store.load(version(b"2"));
    store.flush();
    assert!(old.exists());
    fs::remove_dir(&temp).unwrap();
    store.save(&slot, &annotated(5)).unwrap();
    store.flush();
    set_age(&file_of(&dir, &version(b"1")), 100);
    assert_eq!(loaded(&store, &version(b"3")), Some(annotated(5)));
}
