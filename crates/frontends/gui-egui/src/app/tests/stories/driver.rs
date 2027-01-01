//! Carries out the steps of a story in the desktop app.

use std::io;

use super::super::{Settings, SettingsFile};
use super::reader::{Step, fixture};
use super::window::{Outcome, Places, Window};

/// noido on a document of its own, with all that is kept of it in a temporary
/// folder.
pub(super) struct Noido {
    window: Window,
    places: Places,
    /// Outlives the app, which may still save as it goes.
    _folder: tempfile::TempDir,
}

impl Noido {
    /// Opens a copy of `document`, a file in `fixtures/`.
    pub(super) fn start(document: &str) -> Outcome<Noido> {
        let folder = tempfile::tempdir().map_err(wrong)?;
        let places = Places {
            document: folder.path().join("documents").join(document),
            state: folder.path().join("state"),
            settings: folder.path().join("settings"),
        };
        std::fs::create_dir(folder.path().join("documents")).map_err(wrong)?;
        std::fs::copy(fixture(document), &places.document).map_err(wrong)?;
        let mut settings = Settings::default();
        settings.new_documents.zoom = noido_core::StartZoom::Fixed;
        settings.new_documents.zoom_percent = 150;
        let saved = SettingsFile::at(&places.settings).save(&settings);
        saved.map_err(|e| format!("the settings: {e}"))?;
        let mut window = Window::start(&places, Vec::new())?;
        window.wait_open()?;
        Ok(Noido {
            window,
            places,
            _folder: folder,
        })
    }

    pub(super) fn carry_out(&mut self, step: &Step) -> Outcome {
        let texts: Vec<&str> = step.texts.iter().map(String::as_str).collect();
        let window = &mut self.window;
        if !step.shape.starts_with("expect") {
            window.changes();
        }
        match (step.shape.as_str(), &texts[..]) {
            ("highlight \"…\"", [words]) => window.highlight(words),
            ("write note on \"…\": \"…\"", [words, note]) => window.write_note_on(words, note),
            ("write note before \"…\": \"…\"", [words, note]) => {
                window.write_note_before(words, note)
            }
            ("finish note", []) => window.finish_note(),
            ("add paragraph at top: \"…\"", [words]) => self.add_paragraph(words, false),
            ("add paragraph at top in place: \"…\"", [words]) => self.add_paragraph(words, true),
            ("quit", []) => window.wait_saved().and_then(|()| window.quit()),
            ("quit at once", []) => window.quit(),
            ("close window", []) => window.close(),
            ("answer \"…\"", [button]) => window.answer(button),
            ("block saving", []) => self.block_saving(),
            ("allow saving", []) => self.allow_saving(),
            ("read on to \"…\"", [words]) => window.read_on_to(words),
            ("open again", []) => self.open_again(),
            ("see \"…\"", [words]) => window.see(words),
            ("expect highlights \"…\", …", words) if !words.is_empty() => {
                window.expect_highlights(&step.texts)
            }
            ("expect note \"…\" at \"…\"", [note, words]) => window.expect_note(note, words),
            ("expect question \"…\"", [heading]) => window.expect_question(heading),
            ("expect closed", []) => match window.has_closed() {
                true => Ok(()),
                false => Err("the window is still open".to_owned()),
            },
            ("expect reading at \"…\"", [words]) => window.expect_reading_at(words),
            _ => Err("the desktop driver can't do this step yet".to_owned()),
        }
    }

    /// All is new but the files; the app before it has gone with its window.
    fn open_again(&mut self) -> Outcome {
        if !self.window.has_closed() {
            return Err("noido is still open".to_owned());
        }
        let written = std::mem::take(&mut self.window.written);
        self.window = Window::start(&self.places, written)?;
        self.window.wait_open()
    }

    /// Puts a new file with `words` at the top in the place of the document,
    /// or writes it `in_place`.
    fn add_paragraph(&self, words: &str, in_place: bool) -> Outcome {
        let document = &self.places.document;
        let text = std::fs::read_to_string(document).map_err(wrong)?;
        let text = format!("{words}\n\n{text}");
        if in_place {
            return std::fs::write(document, text).map_err(wrong);
        }
        let new = document.with_extension("new");
        std::fs::write(&new, text).map_err(wrong)?;
        std::fs::rename(&new, document).map_err(wrong)
    }

    /// Has a file where the folder with what is kept belongs, which also
    /// stops a user who may write anywhere.
    fn block_saving(&self) -> Outcome {
        if !self.window.has_closed() {
            self.window.wait_written()?;
        }
        let (state, aside) = (&self.places.state, self.aside());
        if aside.exists() {
            return Err("saving is blocked already".to_owned());
        }
        std::fs::rename(state, aside).map_err(wrong)?;
        std::fs::write(state, "not a folder").map_err(wrong)
    }

    fn allow_saving(&self) -> Outcome {
        let (state, aside) = (&self.places.state, self.aside());
        if !aside.exists() {
            return Err("saving isn't blocked".to_owned());
        }
        std::fs::remove_file(state).map_err(wrong)?;
        std::fs::rename(aside, state).map_err(wrong)
    }

    fn aside(&self) -> std::path::PathBuf {
        self.places.state.with_extension("aside")
    }
}

fn wrong(error: io::Error) -> String {
    format!("the files of the story: {error}")
}

/// As if noido had made the first of them: all that shows of it is under the
/// icon of the second.
#[test]
fn a_note_of_no_step_under_another_is_noticed() {
    let mut noido = Noido::start("garden.md").unwrap();
    let window = &mut noido.window;
    for note in ["One", "Two"] {
        window.write_note_before("Broad beans", note).unwrap();
        window.finish_note().unwrap();
    }
    assert_eq!(window.expect_note("Two", "Broad beans"), Ok(()));
    window.written.remove(0);
    window.changes();
    let why = window.expect_note("Two", "Broad beans").unwrap_err();
    let expected = "a note on page 1 that no step has written there, before: Broad beans";
    assert!(why.starts_with(expected), "{why}");
}
