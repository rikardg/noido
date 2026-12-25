//! One document window: its worker threads and the app built on them.

use std::path::Path;
use std::sync::Arc;

use eframe::egui;
use engine_comic::ComicEngine;
use engine_hayro::HayroEngine;
use noido_core::{Target, TextKind, Typography, preset_of};
use noido_engine::{Document, EngineError, PdfBytes, PdfEngine};
use noido_render::{Linker, Renderer, TextSearcher, Thumbnailer};
use noido_settings::{PresetsFile, Settings, SettingsFile};
use noido_state::{DocKey, DocState, Slot, Store};
use noido_typeset::TypesetEngine;

use crate::app::NoidoApp;
use crate::feed::{Feeds, READ_WAIT};
use crate::info;
use crate::load::load_document;
use crate::presets::PresetsFeed;
use crate::relayout::Typesetting;
use crate::watch::{self, Watcher};

/// Documents whose state is kept; older ones are forgotten unless they
/// hold highlights or pins.
const REMEMBERED_DOCUMENTS: usize = 1000;

/// The engine for a file: hayro for a PDF, the typesetter for an EPUB, the
/// comic engine for another ZIP, the typesetter for text. Other bytes that hold a PDF header go to hayro,
/// whose error names them. One per window, its `Arc` cloned to every
/// thread, so that a text file is laid out once.
#[derive(Default)]
pub(crate) struct AnyEngine {
    typeset: TypesetEngine,
}

impl AnyEngine {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// The engine for the document whose real path is `real`, its new
    /// versions included: markdown finds its images from there. The path
    /// is taken as given, as for the watcher: a symbolic link is where it
    /// points.
    /// What it typesets, it typesets by `typography`.
    pub(crate) fn for_document(real: &Path, typography: &Typography) -> Self {
        let folder = real.parent().map(Path::to_owned);
        Self {
            typeset: TypesetEngine::new(folder, typography),
        }
    }
}

/// Which default preset a document gets if it is typeset: an EPUB's, or that
/// of anything else.
pub(crate) fn text_kind(bytes: &PdfBytes) -> TextKind {
    if bytes.starts_with(b"PK\x03\x04") && noido_epub::is_epub(bytes) {
        TextKind::Epub
    } else {
        TextKind::Markdown
    }
}

impl PdfEngine for AnyEngine {
    fn open(&self, bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        if bytes.starts_with(b"%PDF-") {
            HayroEngine.open(bytes)
        } else if bytes.starts_with(b"PK\x03\x04") {
            if noido_epub::is_epub(&bytes) {
                self.typeset.open(bytes)
            } else {
                ComicEngine.open(bytes)
            }
        } else if bytes[..bytes.len().min(1024)]
            .windows(5)
            .any(|window| window == b"%PDF-")
        {
            // A PDF may carry junk before its header; let hayro name it,
            // unless it is text that merely mentions a header.
            match HayroEngine.open(bytes.clone()) {
                Err(_) if std::str::from_utf8(&bytes).is_ok() => self.typeset.open(bytes),
                opened => opened,
            }
        } else {
            self.typeset.open(bytes)
        }
    }
}

/// What every document window shares: the settings and the store.
pub struct Shared {
    pub settings_file: Option<SettingsFile>,
    pub settings: Settings,
    pub store: Option<Store>,
    pub presets: Arc<PresetsFeed>,
}

impl Shared {
    pub fn load() -> Self {
        let store = Store::open_default();
        if let Some(store) = &store {
            store.prune(REMEMBERED_DOCUMENTS);
        }
        let settings_file = SettingsFile::open_default();
        let settings = settings_file
            .as_ref()
            .map_or_else(Settings::default, |file| {
                file.load().unwrap_or_else(|e| {
                    let path = file.path().display();
                    eprintln!("noido: cannot read settings ({path}): {e}; using the defaults");
                    Settings::default()
                })
            });
        let presets = PresetsFeed::load(PresetsFile::open_default());
        presets.watch();
        Self {
            settings_file,
            settings,
            store,
            presets,
        }
    }

    /// What quitting waits for.
    pub fn feeds(&self) -> Feeds {
        Feeds(vec![self.presets.clone()])
    }

    /// The settings as last saved, for a document opening now: a window
    /// may have saved them since the start. The ones read at the start if
    /// the file can't be read now.
    pub fn current_settings(&self) -> Settings {
        match self.settings_file.as_ref().map(SettingsFile::load) {
            Some(Ok(settings)) => settings,
            _ => self.settings,
        }
    }
}

/// Wakes `viewport` and no other, for a worker thread to call.
pub fn waker(ctx: &egui::Context, viewport: egui::ViewportId) -> Box<dyn Fn() + Send> {
    let ctx = ctx.clone();
    Box::new(move || ctx.request_repaint_of(viewport))
}

/// The same waker, shareable between threads.
pub fn shared_waker(ctx: &egui::Context, viewport: egui::ViewportId) -> watch::Waker {
    let ctx = ctx.clone();
    Arc::new(move || ctx.request_repaint_of(viewport))
}

/// Where the state of the document `key` is saved, and the one saved last.
/// `wake` wakes its window when a save fails: the next try is then timed
/// from the failure, not from whatever pass comes next.
fn session(store: &Store, key: DocKey, wake: watch::Waker) -> (Store, Slot, Option<DocState>) {
    let (mut slot, restored) = store.load(key);
    store.wake_on_failure(&mut slot, wake);
    (store.clone(), slot, restored)
}

/// Loads `path`, whose real path is `real`, starts its threads and watcher,
/// and builds its app.
pub fn open(
    path: &Path,
    real: &Path,
    target: Option<Target>,
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    shared: &Shared,
) -> Result<NoidoApp, String> {
    // Before the read: see `FileStamp`.
    let stamp = watch::FileStamp::of(path);
    let bytes = load_document(path)?;
    let key = crate::load::doc_key(&bytes, real);
    // Read before the app is built: `with_persistence` takes the state.
    let session = shared
        .store
        .as_ref()
        .map(|store| session(store, key.clone(), shared_waker(ctx, viewport)));

    // The reader's turns, from the start: the threads hand out pages turned.
    let transforms = noido_render::Transforms::new(
        session
            .as_ref()
            .and_then(|(_, _, restored)| restored.as_ref())
            .map(|state| state.transforms.clone())
            .unwrap_or_default(),
    );

    // Another noido may have saved presets since the start.
    shared.presets.refresh_within(READ_WAIT);
    let (_, presets) = shared.presets.latest();
    let kind = text_kind(&bytes);
    let restored = (session.as_ref()).and_then(|(_, _, restored)| restored.as_ref());
    let preset = preset_of(
        restored.and_then(|state| state.preset.clone()),
        restored.is_some(),
        kind,
        &presets,
    );
    let folder = real.to_owned();
    let typesetting = Typesetting::new(
        shared.presets.clone(),
        kind,
        preset,
        Box::new(move |typography| Arc::new(AnyEngine::for_document(&folder, typography))),
        shared_waker(ctx, viewport),
    );
    // One engine for every thread: a text file is laid out once.
    let engine = typesetting.engine();
    // Shares the document bytes with the renderer; opens it in the background.
    let thumbnailer = Thumbnailer::start(
        engine.clone(),
        bytes.clone(),
        transforms.clone(),
        waker(ctx, viewport),
    );
    let sidebar_renderer = Renderer::start_background(
        engine.clone(),
        bytes.clone(),
        transforms.clone(),
        waker(ctx, viewport),
    );
    let searcher = TextSearcher::start(
        engine.clone(),
        bytes.clone(),
        transforms.clone(),
        waker(ctx, viewport),
    );
    let linker = Linker::start(
        engine.clone(),
        bytes.clone(),
        transforms.clone(),
        waker(ctx, viewport),
    );
    let source = info::Source {
        engine: engine.clone(),
        bytes: bytes.clone(),
        // As it was given: the info page makes it absolute itself, so that
        // what it shows is decided in one place (and `..` folded there).
        path: path.to_owned(),
    };
    let (renderer, info) = Renderer::start(
        engine.clone(),
        bytes,
        transforms.clone(),
        waker(ctx, viewport),
    )
    .map_err(|e| format!("{}: {e}", path.display()))?;

    let watcher = Watcher::start(
        real,
        key,
        source.bytes.clone(),
        stamp,
        engine.clone(),
        transforms.clone(),
        shared_waker(ctx, viewport),
    )
    .inspect_err(|e| eprintln!("noido: cannot watch {}: {e}", path.display()))
    .ok();

    let app = NoidoApp::new(renderer, info)
        .with_transforms(transforms)
        .with_name(crate::shell::name_of(path))
        .with_link_path(real.to_owned())
        .with_thumbnails(thumbnailer)
        .with_sidebar_renderer(sidebar_renderer)
        .with_searcher(searcher)
        .with_linker(linker)
        .with_source(source)
        .with_typesetting(typesetting);
    let app = match watcher {
        Some(watcher) => app.with_watcher(watcher),
        None => app,
    };
    let app = app.with_settings(shared.settings_file.clone(), shared.current_settings());
    let app = match session {
        Some((store, slot, restored)) => app.with_persistence(store, slot, restored),
        None => app,
    };
    Ok(app.opening_at(target))
}

#[cfg(test)]
mod tests {
    use eframe::egui::{self, ViewportId};
    use noido_core::PresetId;
    use noido_settings::Change;

    use super::*;

    #[test]
    fn a_waker_repaints_its_own_viewport() {
        let ctx = egui::Context::default();
        let id = ViewportId::from_hash_of("doc");
        let _ = ctx.run_logic(&egui::RawInput::default(), |_| {});
        waker(&ctx, id)();
        assert!(ctx.has_requested_repaint_for(&id));
    }

    #[test]
    fn a_failed_save_wakes_the_documents_window() {
        let dir = tempfile::TempDir::new().unwrap();
        // A file where the store's `docs` directory belongs.
        std::fs::write(dir.path().join("docs"), "not a directory").unwrap();
        let ctx = egui::Context::default();
        let [id, other] = ["doc", "other"].map(ViewportId::from_hash_of);
        let _ = ctx.run_logic(&egui::RawInput::default(), |_| {});
        let key = DocKey::new(b"x", Path::new("/x.pdf"));
        let store = Store::at(dir.path());
        let (store, slot, _) = session(&store, key, shared_waker(&ctx, id));
        assert!(!ctx.has_requested_repaint_for(&id));
        let state = crate::app::tests::blank_state();
        store.save(&slot, &state).unwrap();
        store.flush();
        assert!(ctx.has_requested_repaint_for(&id), "not woken");
        assert!(!ctx.has_requested_repaint_for(&other), "woke another");
    }

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures")
            .join(name)
    }

    #[test]
    fn unknown_bytes_are_not_called_a_pdf() {
        let error = match AnyEngine::new().open(PdfBytes::from(vec![0xff, 0xfe, 0x00])) {
            Err(error) => error,
            Ok(_) => panic!("opened junk"),
        };
        assert_eq!(error.to_string(), "not a readable document");
    }

    #[test]
    fn a_truncated_pdf_says_it_is_not_readable() {
        // The reader-visible case: bytes that start with a PDF header are
        // hayro's, and its words are what the window shows after the path.
        let bytes = PdfBytes::from(std::fs::read(fixture("truncated.pdf")).unwrap());
        let error = match AnyEngine::new().open(bytes) {
            Err(error) => error,
            Ok(_) => panic!("opened a truncated PDF"),
        };
        assert_eq!(error.to_string(), "not a readable PDF");
    }

    #[test]
    fn a_cbz_open_error_names_the_cbz() {
        let bytes = PdfBytes::from(std::fs::read(fixture("comic-empty.cbz")).unwrap());
        let error = match AnyEngine::new().open(bytes) {
            Err(error) => error,
            Ok(_) => panic!("opened an archive without images"),
        };
        let message = error.to_string();
        assert!(message.contains("CBZ"), "{message}");
        assert!(!message.contains("PDF"), "{message}");
    }

    #[test]
    fn an_epub_opens_through_the_typesetter() {
        let bytes = PdfBytes::from(std::fs::read(fixture("book.epub")).unwrap());
        let document = AnyEngine::new().open(bytes).unwrap();
        assert_eq!(document.properties().format, noido_engine::Format::Epub);
    }

    #[test]
    fn a_cbz_still_opens_as_a_comic() {
        let bytes = PdfBytes::from(std::fs::read(fixture("comic.cbz")).unwrap());
        let document = AnyEngine::new().open(bytes).unwrap();
        assert_eq!(document.properties().format, noido_engine::Format::Comic);
    }

    #[test]
    fn utf8_text_opens_as_typeset_pages() {
        let document = AnyEngine::new()
            .open(PdfBytes::from(b"# Hi\n\nThere.\n".to_vec()))
            .unwrap();
        assert_eq!(document.page_count(), 1);
        assert_eq!(document.properties().format, noido_engine::Format::Markdown);
    }

    #[test]
    fn text_that_mentions_a_pdf_header_still_opens_as_text() {
        let document = AnyEngine::new()
            .open(PdfBytes::from(
                b"Notes on %PDF-1.7 files\n\nMore text.\n".to_vec(),
            ))
            .unwrap();
        assert_eq!(document.properties().format, noido_engine::Format::Markdown);
    }

    #[test]
    fn a_pdf_with_junk_before_its_header_opens_as_a_pdf() {
        let mut bytes = b"junk\r\n".to_vec();
        bytes.extend(std::fs::read(fixture("two-pages.pdf")).unwrap());
        let document = AnyEngine::new().open(PdfBytes::from(bytes)).unwrap();
        assert_eq!(document.properties().format, noido_engine::Format::Pdf);
        assert_eq!(document.page_count(), 2);
    }

    #[test]
    fn a_cbz_is_opened_by_the_comic_engine() {
        let bytes = PdfBytes::from(std::fs::read(fixture("comic.cbz")).unwrap());
        let document = AnyEngine::new().open(bytes).unwrap();
        assert_eq!(document.page_count(), 4);
    }

    /// The state of `name`, a fixture, as it would be saved once it is open,
    /// and the size of its first page.
    fn opened(name: &str, shared: &Shared) -> (DocState, (f32, f32)) {
        let ctx = egui::Context::default();
        let app = open_fixture(name, &ctx, shared).unwrap();
        crate::app::tests::state_and_page(&app)
    }

    fn near(page: (f32, f32), (width, height): (f32, f32)) {
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        assert!(near(page.0, width) && near(page.1, height), "{page:?}");
    }

    const A4: (f32, f32) = (595.28, 841.89);
    const POCKETBOOK: (f32, f32) = (365.67, 561.26);

    fn shared(state: &tempfile::TempDir) -> Shared {
        Shared {
            settings_file: None,
            settings: Settings::default(),
            presets: PresetsFeed::load(None),
            store: Some(Store::at(state.path())),
        }
    }

    /// Saves `state` for `name`, a fixture.
    fn saved(name: &str, shared: &Shared, state: &DocState) {
        let path = fixture(name);
        let bytes = PdfBytes::from(std::fs::read(&path).unwrap());
        let store = shared.store.as_ref().unwrap();
        let (slot, _) = store.load(crate::load::doc_key(&bytes, &path));
        store.save(&slot, state).unwrap();
        store.flush();
    }

    #[test]
    fn a_new_markdown_file_opens_in_a4_and_an_epub_in_pocketbook() {
        let dir = tempfile::tempdir().unwrap();
        let shared = shared(&dir);
        let (state, page) = opened("sample.md", &shared);
        near(page, A4);
        assert_eq!(state.preset, Some(PresetId::a4()));
        let (state, page) = opened("book.epub", &shared);
        near(page, POCKETBOOK);
        assert_eq!(state.preset, Some(PresetId::pocketbook()));
    }

    #[test]
    fn a_new_document_opens_in_the_readers_default() {
        let dir = tempfile::tempdir().unwrap();
        let shared = shared(&dir);
        (shared.presets).change(Change::Default(TextKind::Epub, PresetId::a4()));
        near(opened("book.epub", &shared).1, A4);
    }

    #[test]
    fn a_file_with_a_state_from_before_presets_opens_in_pocketbook() {
        let dir = tempfile::tempdir().unwrap();
        let shared = shared(&dir);
        saved("sample.md", &shared, &crate::app::tests::remembered(0));
        let (state, page) = opened("sample.md", &shared);
        near(page, POCKETBOOK);
        assert_eq!(state.preset, Some(PresetId::pocketbook()));
    }

    #[test]
    fn a_file_whose_preset_is_gone_opens_in_the_default_and_still_names_it() {
        let dir = tempfile::tempdir().unwrap();
        let shared = shared(&dir);
        let gone = Some(PresetId("gone".into()));
        let state = DocState {
            preset: gone.clone(),
            ..crate::app::tests::remembered(0)
        };
        saved("book.epub", &shared, &state);
        saved("sample.md", &shared, &state);
        let (state, page) = opened("sample.md", &shared);
        near(page, A4);
        assert_eq!(state.preset, gone);
        let (state, page) = opened("book.epub", &shared);
        near(page, POCKETBOOK);
        assert_eq!(state.preset, gone);
    }

    #[test]
    fn a_pdf_and_a_comic_name_no_preset() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["text.pdf", "comic.cbz"] {
            assert_eq!(opened(name, &shared(&dir)).0.preset, None, "{name}");
        }
    }

    fn open_fixture(name: &str, ctx: &egui::Context, shared: &Shared) -> Result<NoidoApp, String> {
        let path = fixture(name);
        open(&path, &path, None, ctx, ViewportId::ROOT, shared)
    }

    /// Looking the real path up can take seconds on a busy share: it is
    /// taken as given, here for a file that isn't there by that name.
    #[test]
    fn a_document_is_known_by_the_real_path_it_is_given() {
        let ctx = egui::Context::default();
        let state = tempfile::TempDir::new().unwrap();
        let store = Store::at(state.path());
        let shared = Shared {
            settings_file: None,
            settings: Settings::default(),
            presets: PresetsFeed::load(None),
            store: Some(store.clone()),
        };
        let dir = tempfile::TempDir::new().unwrap();
        let real = dir.path().join("real.pdf");
        // Saved before the file was edited, so only its path finds it.
        let (slot, _) = store.load(noido_state::DocKey::new(b"before", &real));
        store
            .save(&slot, &crate::app::tests::remembered(0))
            .unwrap();
        let path = fixture("text.pdf");
        let app = open(&path, &real, None, &ctx, ViewportId::ROOT, &shared).unwrap();
        assert_eq!(app.name(), "text.pdf");
        assert_eq!(
            crate::app::tests::known_by(&app),
            (Some(real.as_path()), Some(dir.path()), true)
        );
    }

    #[test]
    fn a_comic_opens_in_a_window() {
        let ctx = egui::Context::default();
        let shared = Shared {
            settings_file: None,
            settings: Settings::default(),
            presets: PresetsFeed::load(None),
            store: None,
        };
        let opened = open_fixture("comic.cbz", &ctx, &shared).unwrap();
        assert_eq!(opened.name(), "comic.cbz");
    }

    #[test]
    fn a_document_without_pages_is_an_open_failure() {
        // The reader-visible case: a page tree with no pages must not open
        // a window, and the reason names the path as the others do.
        let ctx = egui::Context::default();
        let shared = Shared {
            settings_file: None,
            settings: Settings::default(),
            presets: PresetsFeed::load(None),
            store: None,
        };
        let path = fixture("zero-pages.pdf");
        let error = match open(&path, &path, None, &ctx, ViewportId::ROOT, &shared) {
            Err(error) => error,
            Ok(_) => panic!("opened a document with no pages"),
        };
        assert_eq!(error, format!("{}: no pages", path.display()));
    }

    /// What a link in a PDF can name: only its name was looked at.
    #[test]
    fn a_pdf_by_name_only_says_what_is_wrong_with_it() {
        let dir = tempfile::TempDir::new().unwrap();
        let program = dir.path().join("program.pdf");
        std::fs::write(&program, b"\x7fELF\x02\x01\xff\xfe").unwrap();
        let folder = dir.path().join("folder.pdf");
        std::fs::create_dir(&folder).unwrap();
        let missing = dir.path().join("missing.pdf");
        let shared = Shared {
            settings_file: None,
            settings: Settings::default(),
            presets: PresetsFeed::load(None),
            store: None,
        };
        for (path, why) in [
            (program, "not a readable document"),
            (folder, "is a directory"),
            (missing, "no such file"),
        ] {
            let ctx = egui::Context::default();
            let place = Some(Target::Page(3));
            let opened = open(&path, &path, place, &ctx, ViewportId::ROOT, &shared);
            let error = opened.err().expect("opened");
            assert_eq!(error, format!("{}: {why}", path.display()));
        }
    }

    #[test]
    fn a_window_gives_every_thread_the_same_engine() {
        let ctx = egui::Context::default();
        let shared = Shared {
            settings_file: None,
            settings: Settings::default(),
            presets: PresetsFeed::load(None),
            store: None,
        };
        let opened = open_fixture("sample.md", &ctx, &shared).unwrap();
        let engine = opened.source_engine().unwrap();
        // This one, and at least the render and text threads' clones.
        assert!(
            Arc::strong_count(&engine) > 2,
            "{}",
            Arc::strong_count(&engine)
        );
    }

    /// Whether the document at `path`, opened in a window, draws the image
    /// whose alt text is "A plate": one glyph stands for it then.
    fn draws_the_plate(path: &Path) -> bool {
        let ctx = egui::Context::default();
        let shared = Shared {
            settings_file: None,
            settings: Settings::default(),
            presets: PresetsFeed::load(None),
            store: None,
        };
        let real = std::fs::canonicalize(path).unwrap();
        let opened = open(path, &real, None, &ctx, ViewportId::ROOT, &shared).unwrap();
        let bytes = PdfBytes::from(std::fs::read(path).unwrap());
        let document = opened.source_engine().unwrap().open(bytes).unwrap();
        (0..document.page_count())
            .flat_map(|page| document.text(page).unwrap())
            .any(|glyph| glyph.text == "A plate")
    }

    #[test]
    fn a_markdown_file_draws_the_images_beside_it() {
        assert!(draws_the_plate(&fixture("images.md")));
    }

    #[cfg(unix)]
    #[test]
    fn images_are_found_beside_the_file_a_link_points_to() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("link.md");
        let file = std::fs::canonicalize(fixture("images.md")).unwrap();
        std::os::unix::fs::symlink(file, &link).unwrap();
        assert!(draws_the_plate(&link));
    }

    #[test]
    fn a_new_document_takes_the_settings_saved_since_the_start() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = SettingsFile::at(dir.path());
        let shared = Shared {
            settings_file: Some(file.clone()),
            settings: Settings::default(),
            presets: PresetsFeed::load(None),
            store: None,
        };
        // Saved in a window after the shell loaded its settings.
        let mut saved = Settings {
            paper: noido_core::Paper::Sepia,
            ..Settings::default()
        };
        saved.new_documents.gapless = !saved.new_documents.gapless;
        file.save(&saved).unwrap();
        let ctx = egui::Context::default();
        let opened = open_fixture("text.pdf", &ctx, &shared).unwrap();
        assert_eq!(crate::app::tests::settings_of(&opened), saved);
    }
}
