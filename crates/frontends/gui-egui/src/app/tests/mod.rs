mod accessibility;
mod anchoring;
mod document_info;
mod fullscreen;
mod highlights;
mod history;
mod images;
mod link_clicks;
mod moved;
mod note_cards;
mod note_icons;
mod note_writing;
mod outline;
mod page_menu;
mod pagelet;
mod paging;
mod reload;
mod saving;
mod scale_to_fit;
mod selection;
mod settings_page;
mod sidebar_lists;
mod text_search;
mod theming;
mod typeset_presets;
mod window;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicUsize},
};

use egui::{Event, Modifiers, RawInput, pos2};
use noido_engine::{Document, EngineError, PdfBytes, PdfEngine, PixelRect, Rgba8Image, Size};

use crate::notes::CardId;
use noido_core::{Annotation, AnnotationId, Caret, HighlightColour, SidebarState, ViewState};
use noido_render::{TextSearcher, Thumbnailer};
use noido_settings::{Settings, SettingsFile};
use noido_state::{DocKey, DocState, Frame, Store};

use egui::MouseWheelSource;

use super::*;
use crate::image::paper_colour;
use crate::search;
use crate::settings::SettingsFeed;
use crate::titlebar::TITLE_BAR_HEIGHT;
use noido_core::MAX_RENDER_SIDE;

/// Ten Letter pages that render as a single white pixel.
struct BlankEngine;
struct BlankDocument;

impl PdfEngine for BlankEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(BlankDocument))
    }
}

impl Document for BlankDocument {
    fn page_count(&self) -> usize {
        10
    }
    fn page_size(&self, _page: usize) -> Result<Size, EngineError> {
        Ok(Size {
            width: 612.0,
            height: 792.0,
        })
    }
    fn render_tile(&self, _: usize, _: f32, _: PixelRect) -> Result<Rgba8Image, EngineError> {
        Ok(Rgba8Image::from_premultiplied(1, 1, vec![255; 4]).unwrap())
    }
}

/// Like [`BlankEngine`], its pages laid out text: part 0, 100
/// characters a page.
struct FlowEngine;
struct FlowDocument;

impl PdfEngine for FlowEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(FlowDocument))
    }
}

impl Document for FlowDocument {
    fn page_count(&self) -> usize {
        BlankDocument.page_count()
    }
    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        BlankDocument.page_size(page)
    }
    fn render_tile(&self, page: usize, s: f32, r: PixelRect) -> Result<Rgba8Image, EngineError> {
        BlankDocument.render_tile(page, s, r)
    }
    fn locations(&self) -> noido_engine::LocationMap {
        let line = |page: usize| noido_engine::Run {
            start: noido_engine::Location {
                part: 0,
                char: page * 100,
            },
            chars: 100,
            top: 72.0,
            bottom: 84.0,
        };
        noido_engine::LocationMap::from_lines((0..10).map(|page| vec![line(page)]).collect())
    }
}

/// [`FlowEngine`]'s pages, whose text can't be read.
struct UnreadableEngine;
struct UnreadableDocument;

impl PdfEngine for UnreadableEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(UnreadableDocument))
    }
}

impl Document for UnreadableDocument {
    fn page_count(&self) -> usize {
        FlowDocument.page_count()
    }
    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        FlowDocument.page_size(page)
    }
    fn render_tile(&self, page: usize, s: f32, r: PixelRect) -> Result<Rgba8Image, EngineError> {
        FlowDocument.render_tile(page, s, r)
    }
    fn locations(&self) -> noido_engine::LocationMap {
        FlowDocument.locations()
    }
    fn text(&self, _page: usize) -> Result<Vec<noido_engine::Glyph>, EngineError> {
        Err(EngineError::Render("broken text".into()))
    }
}

/// A view of [`FlowEngine`]'s document saved centred on a page it no
/// longer has, with an anchor at character 500.
fn flow_state_past_the_end() -> DocState {
    DocState {
        preset: None,
        frame: None,
        view: ViewState {
            zoom: noido_core::ZoomMode::FitWidth,
            scale: 1.0,
            continuous: true,
            dual: false,
            odd_left: true,
            gapless: false,
            centre: noido_core::DocPoint {
                page: 40,
                x: 306.0,
                y: 400.0,
            },
        },
        sidebar: SidebarState::default(),
        history: History::default(),
        annotations: Vec::new(),
        pins: Pins::default(),
        pagelet: None,
        anchor: Some(noido_core::ViewAnchor {
            at: noido_engine::Location { part: 0, char: 500 },
            layout: None,
        }),
        transforms: noido_core::PageTransforms::default(),
    }
}

/// [`FlowEngine`]'s document with a layout key and `chars` characters
/// a page.
struct KeyedFlowEngine {
    key: &'static str,
    chars: usize,
}
struct KeyedFlowDocument {
    key: &'static str,
    chars: usize,
}

impl PdfEngine for KeyedFlowEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(KeyedFlowDocument {
            key: self.key,
            chars: self.chars,
        }))
    }
}

impl Document for KeyedFlowDocument {
    fn page_count(&self) -> usize {
        BlankDocument.page_count()
    }
    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        BlankDocument.page_size(page)
    }
    fn render_tile(&self, page: usize, s: f32, r: PixelRect) -> Result<Rgba8Image, EngineError> {
        BlankDocument.render_tile(page, s, r)
    }
    fn layout_key(&self) -> Option<String> {
        Some(self.key.into())
    }
    fn locations(&self) -> noido_engine::LocationMap {
        let line = |page: usize| noido_engine::Run {
            start: noido_engine::Location {
                part: 0,
                char: page * self.chars,
            },
            chars: self.chars,
            top: 72.0,
            bottom: 84.0,
        };
        noido_engine::LocationMap::from_lines((0..10).map(|page| vec![line(page)]).collect())
    }
}

/// Saved under `paper-a` (100 characters a page): an anchor at
/// character 230, the view centred on page 7.
fn keyed_flow_state() -> DocState {
    let mut state = flow_state_past_the_end();
    state.view.centre.page = 7;
    state.anchor = Some(noido_core::ViewAnchor {
        at: noido_engine::Location { part: 0, char: 230 },
        layout: Some("paper-a".into()),
    });
    state
}

/// Like [`BlankEngine`], with 30 pages.
struct BlankEngine30;
struct BlankDocument30;

impl PdfEngine for BlankEngine30 {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(BlankDocument30))
    }
}

impl Document for BlankDocument30 {
    fn page_count(&self) -> usize {
        30
    }
    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        BlankDocument.page_size(page)
    }
    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        tile: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        BlankDocument.render_tile(page, scale, tile)
    }
}

/// Like [`BlankEngine`], but every render waits until the gate's sender
/// is dropped.
struct GatedEngine(Arc<std::sync::Mutex<std::sync::mpsc::Receiver<()>>>);
struct GatedDocument(Arc<std::sync::Mutex<std::sync::mpsc::Receiver<()>>>);

impl PdfEngine for GatedEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(GatedDocument(self.0.clone())))
    }
}

impl Document for GatedDocument {
    fn page_count(&self) -> usize {
        BlankDocument.page_count()
    }
    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        BlankDocument.page_size(page)
    }
    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        tile: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        let _ = self.0.lock().unwrap().recv();
        BlankDocument.render_tile(page, scale, tile)
    }
}

/// An app on [`BlankEngine`], for tests outside this module.
pub(crate) fn blank_app() -> NoidoApp {
    let (renderer, info) = Renderer::start(
        Arc::new(BlankEngine),
        PdfBytes::default(),
        noido_render::Transforms::default(),
        Box::new(|| {}),
    )
    .unwrap();
    NoidoApp::new(renderer, info)
}

/// The state of a blank document, for tests outside this module.
/// What would be saved of `app`, and the size of its first page.
pub(crate) fn state_and_page(app: &NoidoApp) -> (DocState, (f32, f32)) {
    let size = app.view.layout().page_size(0).expect("a page");
    (app.doc_state().expect("pages"), (size.width, size.height))
}

pub(crate) fn blank_state() -> DocState {
    blank_app().doc_state().expect("a blank document has pages")
}

/// Pins the first page of `app`: something to lose, for tests outside
/// this module.
pub(crate) fn pin_first_page(app: &mut NoidoApp) {
    assert!(app.pins.toggle(0, &app.locations), "pinned already");
}

/// Calls `then` when a save of `app` has failed.
pub(crate) fn on_failed_save(app: &mut NoidoApp, then: noido_state::Waker) {
    let persistence = app.persistence.as_mut().expect("no persistence");
    persistence
        .store
        .wake_on_failure(&mut persistence.slot, then);
}

/// Takes back [`pin_first_page`].
pub(crate) fn unpin_first_page(app: &mut NoidoApp) {
    assert!(!app.pins.toggle(0, &app.locations), "not pinned");
}

/// Lets go of whoever reads the pipe at `path`, or is about to, and takes
/// it away: they find a file with nothing in it, gone when they look again.
///
/// The text is more than a pipe holds, so a part of it has been read before
/// this end closes. On macOS a reader whose `open` still waits doesn't
/// notice an end that opened and closed again, and waits on.
#[cfg(unix)]
pub(crate) fn let_go(path: &std::path::Path) {
    use std::io::Write;

    let end = std::fs::OpenOptions::new().write(true).open(path);
    std::fs::remove_file(path).unwrap();
    end.unwrap().write_all(&[b'\n'; 1 << 20]).unwrap();
}

/// Answers the question `app` asks by going ahead, for tests outside
/// this module.
pub(crate) fn go_anyway(app: &mut NoidoApp) {
    app.question.take().expect("no question").go_anyway();
}

/// Where `app` is going once its window shows, for tests outside this
/// module.
pub(crate) fn arrival_of(app: &NoidoApp) -> Option<&Target> {
    app.arrival.as_ref().map(|(target, _)| target)
}

/// The settings `app` shows, for tests outside this module.
pub(crate) fn settings_of(app: &NoidoApp) -> Settings {
    app.settings
}

/// The path its links point at, the folder watched, and whether a saved
/// state was found for it.
pub fn known_by(app: &NoidoApp) -> (Option<&Path>, Option<&Path>, bool) {
    let found = app.persistence.as_ref().is_some_and(|p| p.saved.is_some());
    let watched = app.watcher.as_ref().map(|w| w.dir.as_path());
    (app.link_path.as_deref(), watched, found)
}

/// The recent files `app`'s menu offers, for tests outside this
/// module.
pub(crate) fn recent_of(app: &NoidoApp) -> &[PathBuf] {
    &app.recent
}

/// The colour a text shape is painted in: its first section's, else
/// the override, else the fallback.
fn text_shape_color(t: &egui::epaint::TextShape) -> Color32 {
    t.galley
        .job
        .sections
        .first()
        .map(|section| section.format.color)
        .filter(|colour| *colour != Color32::PLACEHOLDER)
        .or(t.override_text_color)
        .unwrap_or(t.fallback_color)
}

/// Runs the app headlessly in egui, one frame per call.
struct Harness {
    ctx: egui::Context,
    app: NoidoApp,
    size: Vec2,
    /// Where the window is, in points.
    position: egui::Pos2,
    time: f64,
    /// What the last frame painted.
    shapes: Vec<egui::epaint::ClippedShape>,
    /// Everything the app asked of the window so far.
    commands: Vec<egui::ViewportCommand>,
    /// The pointer's cursor after the last frame.
    cursor: egui::CursorIcon,
    /// Where text is typed, in the field with the focus.
    text_cursor: Option<Rect>,
    /// The URLs the app asked to open.
    opened: Vec<String>,
    /// The text the app put on the clipboard.
    copied: Vec<String>,
    /// Whether the window is reported as maximised.
    maximized: bool,
    /// Whether the window is reported as full screen.
    fullscreen: bool,
    /// The size of the screen the window is on, as egui reports it.
    monitor: Option<Vec2>,
    /// Hands the app new versions of the document, like the watcher.
    reloads: crate::watch::Newest,
    /// What is kept for the document that the next version is of, if that was
    /// moved here.
    moved: Option<noido_state::Moved>,
    /// When the last frame asked for the next one.
    repaint_delay: Duration,
    /// The modifiers held; a change is sent with the next frame.
    modifiers: Modifiers,
    /// The modifiers the app was last told of.
    sent_modifiers: Modifiers,
    /// The backend's texture limit, in pixels: egui-wgpu asks wgpu
    /// for 8192 and wgpu reports the limits the device was created
    /// with, which is what the real window sees today.
    max_texture_side: usize,
    /// Whether the window has the desktop's focus.
    focused: bool,
    /// Whether frames go on without waiting for the feeds.
    unsettled: bool,
    /// What a screen reader was told in the last frame, once
    /// [`Harness::nodes`] has turned that on.
    tree: Option<egui::accesskit::TreeUpdate>,
}

impl Harness {
    fn new() -> Self {
        Self::build(|app| app)
    }

    /// A harness whose app is first passed through `setup`.
    fn build(setup: impl FnOnce(NoidoApp) -> NoidoApp) -> Self {
        Self::build_with(Arc::new(BlankEngine), setup)
    }

    /// A harness whose full renders come from `engine`.
    fn build_with(engine: Arc<dyn PdfEngine>, setup: impl FnOnce(NoidoApp) -> NoidoApp) -> Self {
        Self::build_with_limit(engine, MAX_RENDER_SIDE as usize, setup)
    }

    /// A harness whose backend reports `max_texture_side` as its
    /// texture limit, in pixels.
    fn build_with_limit(
        engine: Arc<dyn PdfEngine>,
        max_texture_side: usize,
        setup: impl FnOnce(NoidoApp) -> NoidoApp,
    ) -> Self {
        Self::build_themed(engine, "adwaita", max_texture_side, setup)
    }

    /// A harness with the theme `preset` from its first frame.
    fn build_themed(
        engine: Arc<dyn PdfEngine>,
        preset: &str,
        max_texture_side: usize,
        setup: impl FnOnce(NoidoApp) -> NoidoApp,
    ) -> Self {
        Self::build_turned(
            engine,
            preset,
            noido_render::Transforms::default(),
            max_texture_side,
            setup,
        )
    }

    /// A harness whose threads start with `transforms` already set, as
    /// `document::open` starts them for a document with saved turns.
    fn build_turned(
        engine: Arc<dyn PdfEngine>,
        preset: &str,
        transforms: noido_render::Transforms,
        max_texture_side: usize,
        setup: impl FnOnce(NoidoApp) -> NoidoApp,
    ) -> Self {
        Self::build_over(
            engine,
            PdfBytes::default(),
            preset,
            transforms,
            max_texture_side,
            setup,
        )
    }

    /// A harness whose document is `bytes`, opened with `engine`.
    fn build_over(
        engine: Arc<dyn PdfEngine>,
        bytes: PdfBytes,
        preset: &str,
        transforms: noido_render::Transforms,
        max_texture_side: usize,
        setup: impl FnOnce(NoidoApp) -> NoidoApp,
    ) -> Self {
        let mut harness =
            Self::unshown_over(engine, bytes, preset, transforms, max_texture_side, setup);
        harness.frames(3, vec![]);
        harness
    }

    /// A harness whose app has run no frame yet, as one closed at
    /// once: its view has no size.
    fn build_unshown(engine: Arc<dyn PdfEngine>, setup: impl FnOnce(NoidoApp) -> NoidoApp) -> Self {
        Self::unshown_over(
            engine,
            PdfBytes::default(),
            "adwaita",
            noido_render::Transforms::default(),
            MAX_RENDER_SIDE as usize,
            setup,
        )
    }

    /// As [`Harness::build_over`], with no frame run yet.
    fn unshown_over(
        engine: Arc<dyn PdfEngine>,
        bytes: PdfBytes,
        preset: &str,
        transforms: noido_render::Transforms,
        max_texture_side: usize,
        setup: impl FnOnce(NoidoApp) -> NoidoApp,
    ) -> Self {
        let (renderer, info) =
            Renderer::start(engine, bytes, transforms.clone(), Box::new(|| {})).unwrap();
        Self::unshown(renderer, info, preset, transforms, max_texture_side, setup)
    }

    /// A harness on `info`'s pages, with `renderer`'s threads. Not always
    /// from an open: a document with no pages does not open, and
    /// [`harness_with_no_pages`] hands the app such a page list all the
    /// same.
    fn build_opened(
        renderer: Renderer,
        info: noido_render::DocumentInfo,
        preset: &str,
        transforms: noido_render::Transforms,
        max_texture_side: usize,
        setup: impl FnOnce(NoidoApp) -> NoidoApp,
    ) -> Self {
        let mut harness =
            Self::unshown(renderer, info, preset, transforms, max_texture_side, setup);
        harness.frames(3, vec![]);
        harness
    }

    /// As [`Harness::build_opened`], with no frame run yet.
    fn unshown(
        renderer: Renderer,
        info: noido_render::DocumentInfo,
        preset: &str,
        transforms: noido_render::Transforms,
        max_texture_side: usize,
        setup: impl FnOnce(NoidoApp) -> NoidoApp,
    ) -> Self {
        let ctx = egui::Context::default();
        crate::theme::install_preset(&ctx, preset);
        ctx.set_theme(egui::ThemePreference::Dark);
        // As in main: quitting goes through the keymap, and the wheel
        // zooms with Mod only.
        ctx.options_mut(|o| o.quit_shortcuts.clear());
        crate::configure_wheel_zoom(&ctx);
        let (reloads, watcher) = crate::watch::Watcher::fake();
        let mut app = NoidoApp::new(renderer, info).with_transforms(transforms);
        // Cards one at a time, as step 1 of notes left them; a test of
        // Show notes turns it on.
        app.settings.show_notes = false;
        Self {
            ctx,
            app: setup(app).with_watcher(watcher),
            size: vec2(900.0, 1000.0),
            position: pos2(0.0, 0.0),
            time: 0.0,
            shapes: vec![],
            commands: vec![],
            cursor: egui::CursorIcon::Default,
            text_cursor: None,
            opened: vec![],
            copied: vec![],
            maximized: false,
            fullscreen: false,
            monitor: None,
            reloads,
            moved: None,
            repaint_delay: Duration::MAX,
            modifiers: Modifiers::NONE,
            sent_modifiers: Modifiers::NONE,
            max_texture_side,
            focused: true,
            unsettled: false,
            tree: None,
        }
    }

    /// The harness with a theme whose scroll bars are solid
    /// (windows-11: a 17-point groove), as macOS with "Show scroll
    /// bars: Always".
    fn solid_bars(mut self) -> Self {
        crate::theme::install_preset(&self.ctx, "windows-11");
        self.ctx.set_theme(egui::ThemePreference::Dark);
        self.frames(3, vec![]);
        self
    }

    /// The harness with the OS asking for reduced motion.
    fn reduced_motion(mut self) -> Self {
        let theme = crate::theme::Theme::current(&self.ctx);
        (*theme).clone().with_reduce_motion(true).install(&self.ctx);
        self.frames(3, vec![]);
        self
    }

    /// The window gains or loses the desktop's focus, as when the
    /// reader switches windows, and a frame runs.
    fn focus(&mut self, focused: bool) {
        self.focused = focused;
        self.frames(1, vec![Event::WindowFocused(focused)]);
        // The one that what was read on coming back wakes the window for.
        self.frames(1, vec![]);
    }

    /// Takes what the feeds have read and written before each frame and
    /// after the last, but for one on hold.
    fn frames(&mut self, count: usize, mut events: Vec<Event>) {
        for _ in 0..count {
            self.settle();
            if self.modifiers != self.sent_modifiers {
                self.sent_modifiers = self.modifiers;
                events.insert(0, Event::ModifiersChanged(self.modifiers));
            }
            let size = if self.maximized {
                self.monitor.unwrap_or(self.size)
            } else {
                self.size
            };
            let rect = Rect::from_min_size(self.position, size);
            let mut viewports = egui::ViewportIdMap::default();
            viewports.insert(
                egui::ViewportId::ROOT,
                egui::ViewportInfo {
                    maximized: Some(self.maximized),
                    fullscreen: Some(self.fullscreen),
                    monitor_size: self.monitor,
                    inner_rect: Some(rect),
                    outer_rect: Some(rect),
                    ..Default::default()
                },
            );
            let input = RawInput {
                viewports,
                max_texture_side: Some(self.max_texture_side),
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), self.size)),
                time: Some(self.time),
                predicted_dt: 1.0 / 60.0,
                events: std::mem::take(&mut events),
                focused: self.focused,
                ..Default::default()
            };
            self.time += 1.0 / 60.0;
            let app = &mut self.app;
            let output = self.ctx.run_ui(input, |ui| {
                app.logic_pass(ui.ctx());
                app.show(ui, None)
            });
            self.shapes = output.shapes.clone();
            if let Some(viewport) = output.viewport_output.get(&egui::ViewportId::ROOT) {
                self.commands.extend(viewport.commands.iter().cloned());
                self.repaint_delay = viewport.repaint_delay;
                // What a window does with them, so a resize is measured
                // by the next frame.
                for command in &viewport.commands {
                    match command {
                        egui::ViewportCommand::InnerSize(size) => self.size = *size,
                        egui::ViewportCommand::Maximized(maximized) => {
                            self.maximized = *maximized;
                        }
                        egui::ViewportCommand::Fullscreen(fullscreen) => {
                            self.fullscreen = *fullscreen;
                        }
                        _ => {}
                    }
                }
            }
            self.cursor = output.platform_output.cursor_icon;
            self.text_cursor = output.platform_output.ime.map(|ime| ime.cursor_rect);
            for command in &output.platform_output.commands {
                match command {
                    egui::OutputCommand::OpenUrl(open) => self.opened.push(open.url.clone()),
                    egui::OutputCommand::CopyText(text) => self.copied.push(text.clone()),
                    _ => {}
                }
            }
            self.tree = output.platform_output.accesskit_update.clone();
            output.drop_without_applying_deltas();
        }
        self.settle();
    }

    /// Waits for the threads that have the settings and the presets.
    fn settle(&self) {
        if self.unsettled {
            return;
        }
        self.app.choices.feed().settle();
        if let Some(typesetting) = &self.app.typesetting {
            typesetting.feed().settle();
        }
    }

    fn put(&mut self, version: crate::watch::Version, key: DocKey) {
        let moved = self.moved.take();
        let reload = crate::watch::Reload {
            version,
            key,
            moved,
        };
        self.reloads.put(reload);
    }

    /// Hands the app a new version of the document, opened with `engine`
    /// and identified by `key`, and runs a frame.
    fn reload(&mut self, engine: Arc<dyn PdfEngine>, key: DocKey) {
        self.reload_as(engine, PdfBytes::from(b"new version".to_vec()), key);
    }

    /// [`Harness::reload`] with the new version's `bytes`.
    fn reload_as(&mut self, engine: Arc<dyn PdfEngine>, bytes: PdfBytes, key: DocKey) {
        self.bring(engine, bytes, key);
        self.frames(1, vec![]);
    }

    /// Hands the app a new version, which the next frame takes in.
    fn bring(&mut self, engine: Arc<dyn PdfEngine>, bytes: PdfBytes, key: DocKey) {
        let (renderer, info) = Renderer::start(
            engine.clone(),
            bytes.clone(),
            self.app.transforms.clone(),
            Box::new(|| {}),
        )
        .unwrap();
        let thumbnailer = Thumbnailer::start(
            engine.clone(),
            bytes.clone(),
            self.app.transforms.clone(),
            Box::new(|| {}),
        );
        let sidebar = Renderer::start_background(
            engine.clone(),
            bytes.clone(),
            self.app.transforms.clone(),
            Box::new(|| {}),
        );
        let linker = noido_render::Linker::start(
            engine.clone(),
            bytes.clone(),
            self.app.transforms.clone(),
            Box::new(|| {}),
        );
        let searcher = TextSearcher::start(
            engine.clone(),
            bytes.clone(),
            self.app.transforms.clone(),
            Box::new(|| {}),
        );
        self.put(
            crate::watch::Version {
                renderer,
                thumbnailer,
                sidebar,
                searcher,
                linker,
                info,
                engine,
                bytes,
            },
            key,
        );
    }

    /// Like [`Harness::reload`], with the sidebar's renders from `sidebar`.
    fn reload_with_sidebar(
        &mut self,
        engine: Arc<dyn PdfEngine>,
        sidebar: RecordingEngine,
        key: DocKey,
    ) {
        let bytes = PdfBytes::default();
        let (renderer, info) = Renderer::start(
            engine.clone(),
            bytes.clone(),
            self.app.transforms.clone(),
            Box::new(|| {}),
        )
        .unwrap();
        let thumbnailer = Thumbnailer::start(
            engine.clone(),
            bytes.clone(),
            self.app.transforms.clone(),
            Box::new(|| {}),
        );
        let sidebar = Renderer::start_background(
            Arc::new(sidebar),
            bytes.clone(),
            self.app.transforms.clone(),
            Box::new(|| {}),
        );
        let linker = noido_render::Linker::start(
            engine.clone(),
            bytes.clone(),
            self.app.transforms.clone(),
            Box::new(|| {}),
        );
        let searcher = TextSearcher::start(
            engine.clone(),
            bytes.clone(),
            self.app.transforms.clone(),
            Box::new(|| {}),
        );
        self.put(
            crate::watch::Version {
                renderer,
                thumbnailer,
                sidebar,
                searcher,
                linker,
                info,
                engine,
                bytes,
            },
            key,
        );
        self.frames(1, vec![]);
    }

    /// How long `until` gives a condition: the deadline only guards a
    /// hang, and running out of it is a failure.
    const UNTIL: std::time::Duration = std::time::Duration::from_secs(30);

    /// Runs frames until `done`, for at most [`UNTIL`]. Panics when the
    /// condition never holds: a wait that gave up in silence made nine
    /// tests spend half a minute each on a predicate that could not come
    /// true, and a test that waited for what it then asserted looked
    /// exactly like one whose condition held.
    #[track_caller]
    fn until(&mut self, done: impl Fn(&Harness) -> bool) {
        let deadline = std::time::Instant::now() + Self::UNTIL;
        while std::time::Instant::now() < deadline {
            if done(self) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            self.frames(1, vec![]);
        }
        panic!("the condition never held within {:?}", Self::UNTIL);
    }

    /// Presses `key` and lets go of it, in one frame, as a tap does:
    /// pressed again with no release between, egui takes it for a
    /// repeat.
    fn press(&mut self, key: egui::Key, modifiers: Modifiers) {
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        self.frames(1, vec![event(true), event(false)]);
    }

    /// Presses the primary button at `at`, moves it by `by`, releases.
    fn drag(&mut self, at: egui::Pos2, by: Vec2) {
        self.drag_with(egui::PointerButton::Primary, at, by);
    }

    /// Drags with `button` held, from `at` by `by`.
    fn drag_with(&mut self, button: egui::PointerButton, at: egui::Pos2, by: Vec2) {
        let modifiers = self.modifiers;
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        };
        self.frames(1, vec![Event::PointerMoved(at)]);
        self.frames(1, vec![button(at, true)]);
        for step in 1..=4 {
            let pos = at + by * (step as f32 / 4.0);
            self.frames(1, vec![Event::PointerMoved(pos)]);
        }
        self.frames(1, vec![button(at + by, false)]);
    }

    fn click(&mut self, at: egui::Pos2) {
        self.drag(at, Vec2::ZERO);
    }

    /// Presses and releases the primary button at `at` in one frame,
    /// as a tap on a touchpad does.
    fn tap(&mut self, at: egui::Pos2) {
        let modifiers = self.modifiers;
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        self.frames(1, vec![Event::PointerMoved(at)]);
        self.frames(1, vec![button(true), button(false)]);
    }

    fn started_move(&self) -> bool {
        self.commands.contains(&egui::ViewportCommand::StartDrag)
    }

    /// Every text drawn last frame, with where it was drawn.
    fn latest_texts(&self) -> Vec<(String, Rect)> {
        fn collect(shape: &egui::Shape, out: &mut Vec<(String, Rect)>) {
            match shape {
                egui::Shape::Text(t) => out.push((
                    t.galley.text().to_string(),
                    Rect::from_min_size(t.pos, t.galley.size()),
                )),
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect(shape, out);
                    }
                }
                _ => {}
            }
        }
        let mut texts = Vec::new();
        for shape in &self.shapes {
            collect(&shape.shape, &mut texts);
        }
        texts
    }

    /// Where text exactly equal to `text` was drawn last frame.
    fn text_rect(&self, text: &str) -> Option<Rect> {
        fn find(shape: &egui::Shape, text: &str) -> Option<Rect> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    Some(Rect::from_min_size(t.pos, t.galley.size()))
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, text)),
                _ => None,
            }
        }
        self.shapes.iter().find_map(|c| find(&c.shape, text))
    }

    /// The theme installed in the harness.
    fn theme(&self) -> Arc<crate::theme::Theme> {
        crate::theme::Theme::current(&self.ctx)
    }

    /// The colour of the last frame's text exactly equal to `text`.
    fn text_color(&self, text: &str) -> Option<Color32> {
        fn find(shape: &egui::Shape, text: &str) -> Option<Color32> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == text => Some(text_shape_color(t)),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, text)),
                _ => None,
            }
        }
        self.shapes.iter().find_map(|c| find(&c.shape, text))
    }

    /// Every piece of text the last frame painted.
    fn texts(&self) -> Vec<String> {
        fn collect(shape: &egui::Shape, into: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => into.push(t.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, into)),
                _ => {}
            }
        }
        let mut texts = Vec::new();
        self.shapes
            .iter()
            .for_each(|c| collect(&c.shape, &mut texts));
        texts
    }

    /// Clicks the middle of `text`.
    /// Where the widget with `id` was drawn last frame.
    fn widget_rect(&self, id: egui::Id) -> Rect {
        self.ctx
            .read_response(id)
            .unwrap_or_else(|| panic!("{id:?} not drawn"))
            .rect
    }

    /// Clicks the widget with `id`, following it while the page settles
    /// as the properties arrive, so the press lands on it.
    fn click_id(&mut self, id: egui::Id) {
        let mut rect = self.widget_rect(id);
        for _ in 0..10 {
            self.frames(1, vec![Event::PointerMoved(rect.center())]);
            let settled = self.widget_rect(id);
            if settled == rect {
                break;
            }
            rect = settled;
        }
        self.click(rect.center());
    }

    fn click_text(&mut self, text: &str) {
        let rect = self
            .text_rect(text)
            .unwrap_or_else(|| panic!("{text:?} not drawn"));
        self.click(rect.center());
    }

    /// Types `text` into the focused text field.
    fn typed(&mut self, text: &str) {
        self.frames(1, vec![Event::Text(text.into())]);
    }

    /// The document point at the viewport centre.
    fn centre(&self) -> noido_core::DocPoint {
        let view = &self.app.view;
        let (ox, oy) = view.offset();
        let (w, h) = view.viewport_size();
        view.layout().doc_point(ox + w / 2.0, oy + h / 2.0).unwrap()
    }

    /// Where document point `p` appears, relative to the viewport centre.
    fn distance_from_centre(&self, p: noido_core::DocPoint) -> f32 {
        let view = &self.app.view;
        let (cx, cy) = view.layout().content_point(p).unwrap();
        let (ox, oy) = view.offset();
        let (w, h) = view.viewport_size();
        (cx - ox - w / 2.0).abs().max((cy - oy - h / 2.0).abs())
    }
}

/// A harness on a document with no pages, which the open path refuses.
fn harness_with_no_pages(setup: impl FnOnce(NoidoApp) -> NoidoApp) -> Harness {
    let (renderer, _) = Renderer::start(
        Arc::new(BlankEngine),
        PdfBytes::default(),
        noido_render::Transforms::default(),
        Box::new(|| {}),
    )
    .unwrap();
    Harness::build_opened(
        renderer,
        noido_render::DocumentInfo {
            page_sizes: Vec::new(),
            engine_sizes: Vec::new(),
            transforms: Default::default(),
            locations: Default::default(),
            layout_key: None,
        },
        "adwaita",
        noido_render::Transforms::default(),
        MAX_RENDER_SIDE as usize,
        setup,
    )
}

fn key_event(key: egui::Key, pressed: bool, repeat: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat,
        modifiers: Modifiers::NONE,
    }
}

/// The page view's kinetic scrolling speed, as egui keeps it.
fn glide(h: &Harness) -> Vec2 {
    let id = h.app.last_scroll.unwrap().id;
    egui::scroll_area::State::load(&h.ctx, id).map_or(Vec2::ZERO, |s| s.velocity())
}

/// Flings the page view upwards from the window's centre, so it glides
/// on down the document.
fn fling(h: &mut Harness) {
    let at = h.app.last_scroll.unwrap().inner.center();
    fling_at(h, at);
    assert!(glide(h).y > 100.0, "no glide: {:?}", glide(h));
}

/// Drags upwards from `at` with the primary button and lets go while
/// moving, so what is under it glides on.
fn fling_at(h: &mut Harness, at: egui::Pos2) {
    fling_by(h, at, vec2(0.0, -40.0));
}

/// Drags from `at` with the primary button by `step` a frame and lets
/// go while moving, so what is under it glides on.
fn fling_by(h: &mut Harness, at: egui::Pos2, step: Vec2) {
    let modifiers = h.modifiers;
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    };
    h.frames(1, vec![Event::PointerMoved(at)]);
    h.frames(1, vec![button(at, true)]);
    let mut pos = at;
    for _ in 0..4 {
        pos += step;
        h.frames(1, vec![Event::PointerMoved(pos)]);
    }
    h.frames(1, vec![button(pos, false)]);
}

fn wheel(unit: egui::MouseWheelUnit, dy: f32, source: egui::MouseWheelSource) -> Event {
    Event::MouseWheel {
        unit,
        delta: vec2(0.0, dy),
        phase: egui::TouchPhase::Move,
        source,
        modifiers: Modifiers::NONE,
    }
}

/// Paged mode with the page fitted, so the wheel flips.
fn fitted_paged() -> Harness {
    let mut h = Harness::new();
    h.press(egui::Key::C, Modifiers::NONE);
    h.press(egui::Key::F, Modifiers::NONE);
    h.frames(2, vec![]);
    h
}

/// Thirty pages in fullscreen, one at a time, each fitting the window.
fn paged_fullscreen() -> Harness {
    let mut h = Harness::build_with(Arc::new(BlankEngine30), |app| app);
    h.press(egui::Key::C, Modifiers::NONE);
    h.press(egui::Key::F, Modifiers::NONE);
    h.fullscreen = true;
    h.frames(3, vec![]);
    h
}

/// The floating page number, if the last frame drew one.
fn floating_number(h: &Harness) -> Option<String> {
    h.texts().into_iter().find(|text| text.ends_with(" / 30"))
}

fn test_key() -> DocKey {
    DocKey::new(b"test document", std::path::Path::new("/test.pdf"))
}

/// The test document's slot in a store at `dir`.
fn test_slot(dir: &std::path::Path) -> noido_state::Slot {
    Store::at(dir).load(test_key()).0
}

fn with_new_documents(defaults: noido_core::Defaults) -> noido_settings::Settings {
    noido_settings::Settings {
        new_documents: defaults,
        ..noido_settings::Settings::default()
    }
}

/// Asks about leaving `a.pdf` behind; counts how often the reader goes
/// ahead.
fn asked(h: &mut Harness, leaving: crate::leave::Leaving) -> Arc<AtomicUsize> {
    let gone: Arc<AtomicUsize> = Arc::default();
    let count = gone.clone();
    let unsaved = vec![Unsaved {
        name: "a.pdf".to_owned(),
        why: "the disk is full".to_owned(),
        lost: true,
    }];
    h.app.ask(Question::new(leaving, unsaved, move || {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }));
    h.frames(3, vec![]);
    gone
}

fn times(count: &AtomicUsize) -> usize {
    count.load(std::sync::atomic::Ordering::SeqCst)
}

/// Whether the last frame painted a shape covering `rect` (within 1 point).
fn painted(h: &Harness, rect: Rect) -> bool {
    h.shapes.iter().any(|clipped| {
        let shape = clipped.shape.visual_bounding_rect();
        (shape.min - rect.min).length() < 1.0 && (shape.max - rect.max).length() < 1.0
    })
}

/// Filled rects the last frame painted with this x range (within half a
/// point), as (top, bottom).
fn strips(h: &Harness, left: f32, right: f32) -> Vec<(f32, f32)> {
    h.shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(rect) if rect.fill != Color32::TRANSPARENT => Some(rect.rect),
            _ => None,
        })
        .filter(|rect| (rect.min.x - left).abs() < 0.5 && (rect.max.x - right).abs() < 0.5)
        .map(|rect| (rect.min.y, rect.max.y))
        .collect()
}

/// A shell's end of a harness: what the windows asked, and how often
/// the shell was woken.
fn shell_end() -> (
    crate::shell::Requests,
    std::sync::mpsc::Receiver<crate::shell::Request>,
    Arc<std::sync::atomic::AtomicUsize>,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = woken.clone();
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    (crate::shell::Requests::new(tx, wake), rx, woken)
}

/// A harness whose menu offers `paths` as the recently opened files.
fn recent_harness(paths: &[&str]) -> Harness {
    let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    Harness::build(move |mut app| {
        app.set_recent(paths);
        app
    })
}

/// Opens the menu and runs the frames that draw it, with the pointer
/// away from the entries so none opens by itself.
fn open_menu(h: &mut Harness) {
    h.click(h.app.bar.menu.center());
    h.frames(2, vec![]);
    h.frames(1, vec![Event::PointerMoved(pos2(2.0, 2.0))]);
}

/// Opens the menu's "Open Recent" submenu and runs the frames that
/// draw it.
fn open_recent(h: &mut Harness) {
    let button = h.text_rect("Open Recent").expect("no Open Recent");
    h.click(button.center());
    h.frames(2, vec![]);
}

/// The press the keymap binds to Quit, on every platform Mod+Q.
fn press_quit(h: &mut Harness) {
    let quit = KeyPress {
        key: Key::Q,
        command: true,
        shift: false,
        alt: false,
    };
    assert_eq!(h.app.keymap.key_for(Action::Quit), Some(quit));
    h.press(egui::Key::Q, Modifiers::COMMAND);
}

/// Opens the settings page.
fn open_settings(h: &mut Harness) {
    h.press(egui::Key::Comma, Modifiers::COMMAND);
    h.frames(2, vec![]);
    assert!(h.app.settings_page.is_some(), "settings not open");
}

/// A harness whose settings are saved in `dir`.
fn settings_in(dir: &std::path::Path) -> Harness {
    Harness::build(|app| app.with_settings(choices_in(dir)))
}

/// The settings saved in `dir`, for a window.
fn choices_in(dir: &std::path::Path) -> settings::Choices {
    window_choices(&settings_feed(dir))
}

fn settings_feed(dir: &std::path::Path) -> Arc<SettingsFeed> {
    let feed = SettingsFeed::load(Some(SettingsFile::at(dir)));
    feed.settle();
    feed
}

fn window_choices(feed: &Arc<SettingsFeed>) -> settings::Choices {
    settings::Choices::new(feed.clone(), Arc::new(|| {}))
}

/// `settings`, saved nowhere.
fn only(settings: Settings) -> settings::Choices {
    window_choices(&SettingsFeed::with(None, settings))
}

/// The settings become `to` in another window of this process.
fn change_elsewhere(h: &Harness, to: Settings) {
    let feed = h.app.choices.feed();
    let from = *feed.latest().1;
    feed.change(settings::Change { from, to });
}

/// How many saves of the settings there were since the last call.
fn saves(h: &Harness) -> usize {
    h.settle();
    h.app.choices.feed().take_saves()
}

/// The reader goes to another window and comes back.
fn switch_away_and_back(h: &mut Harness) {
    h.focus(false);
    h.focus(true);
}

/// Makes `dir` take no new file until dropped, even on a panic, so
/// the `TempDir` can still be deleted.
struct ReadOnly<'a>(&'a std::path::Path);

impl<'a> ReadOnly<'a> {
    fn new(dir: &'a std::path::Path) -> Self {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        Self(dir)
    }
}

impl Drop for ReadOnly<'_> {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(0o755));
    }
}

/// Two windows of one process, as on macOS, with their settings in
/// `dir`.
fn two_windows(dir: &std::path::Path) -> [Harness; 2] {
    SettingsFile::at(dir).save(&Settings::default()).unwrap();
    let feed = settings_feed(dir);
    [(); 2].map(|()| {
        let choices = window_choices(&feed);
        Harness::build(|app| app.with_settings(choices))
    })
}

/// Has both windows take what was saved, and gives how many saves there
/// were.
fn hand_over(windows: &mut [Harness; 2]) -> usize {
    for h in windows.iter_mut() {
        h.frames(1, vec![]);
    }
    saves(&windows[0])
}

/// Shift+N in `h`, whose settings are in `dir`, that fails to save.
fn failed_show_notes(h: &mut Harness, dir: &std::path::Path) {
    let _read_only = ReadOnly::new(dir);
    h.press(egui::Key::N, Modifiers::SHIFT);
    h.frames(2, vec![]);
    assert!(h.app.choices.feed().has_unsaved(), "the save did not fail");
    close_notice(h);
}

/// Closes the word that something couldn't be saved.
fn close_notice(h: &mut Harness) {
    assert!(h.app.notice.is_some(), "not said");
    h.press(egui::Key::Escape, Modifiers::NONE);
    h.frames(2, vec![]);
    assert!(h.app.notice.is_none());
}

/// Puts the cursor in the search field.
fn focus_search(h: &mut Harness) {
    h.press(egui::Key::F, Modifiers::COMMAND);
    h.frames(2, vec![]);
    assert!(h.ctx.text_edit_focused(), "search field not focused");
}

/// A point in the middle of the page area.
fn page_point(h: &Harness) -> egui::Pos2 {
    h.app.last_scroll.unwrap().inner.center()
}

/// A point on the vertical scroll bar, at the page area's right edge.
fn scroll_bar_point(h: &Harness) -> egui::Pos2 {
    let inner = h.app.last_scroll.unwrap().inner;
    pos2(inner.right() - 3.0, inner.top() + 40.0)
}

/// Documents whose title is their bytes, as text.
struct PropsEngine;
struct PropsDocument(String);

impl PdfEngine for PropsEngine {
    fn open(&self, bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(PropsDocument(
            String::from_utf8_lossy(&bytes).into_owned(),
        )))
    }
}

impl Document for PropsDocument {
    fn page_count(&self) -> usize {
        BlankDocument.page_count()
    }
    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        BlankDocument.page_size(page)
    }
    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        rect: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        BlankDocument.render_tile(page, scale, rect)
    }
    fn properties(&self) -> noido_engine::Properties {
        let font = |name: &str, embedded| noido_engine::Font {
            name: name.into(),
            embedded,
        };
        noido_engine::Properties {
            format: noido_engine::Format::Pdf,
            title: Some(self.0.clone()),
            author: Some("Åsa Olson".into()),
            created: Some(noido_engine::Date {
                year: 2024,
                month: 3,
                day: 5,
                hour: 14,
                minute: 22,
                second: 1,
                utc_offset: Some(60),
                precision: noido_engine::DatePrecision::Time,
            }),
            version: Some("1.7".into()),
            tagged: true,
            fonts: vec![
                font("ABCDEF+MinionPro-It", true),
                font("ABCDEF+MinionPro-Regular", true),
                font("Helvetica", false),
            ],
            ..Default::default()
        }
    }
}

/// A one-page comic document, 2456 x 3375 px, with comic properties.
struct ComicPropsEngine;

impl PdfEngine for ComicPropsEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(ComicPropsDocument))
    }
}

struct ComicPropsDocument;

impl Document for ComicPropsDocument {
    fn page_count(&self) -> usize {
        1
    }
    fn page_size(&self, _page: usize) -> Result<Size, EngineError> {
        Ok(Size {
            width: 2456.0,
            height: 3375.0,
        })
    }
    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        rect: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        BlankDocument.render_tile(page, scale, rect)
    }
    fn properties(&self) -> noido_engine::Properties {
        noido_engine::Properties {
            format: noido_engine::Format::Comic,
            title: Some("The Test Comic".into()),
            series: Some("Harbour Lights".into()),
            volume: Some("2".into()),
            number: Some("5".into()),
            count: Some(12),
            publisher: Some("Small Press".into()),
            ..Default::default()
        }
    }
}

/// A harness whose document is /docs/comic.cbz, 2456 x 3375 px.
fn with_comic_info_source() -> Harness {
    let engine = Arc::new(ComicPropsEngine);
    let source = crate::info::Source {
        engine: engine.clone(),
        bytes: PdfBytes::from(b"Comic".to_vec()),
        path: "/docs/comic.cbz".into(),
    };
    Harness::build_with(engine, |app| app.with_source(source))
}

/// A harness whose document is /docs/paper.pdf, made of `bytes`.
fn with_info_source(bytes: &[u8]) -> Harness {
    let source = crate::info::Source {
        engine: Arc::new(PropsEngine),
        bytes: PdfBytes::from(bytes.to_vec()),
        path: "/docs/paper.pdf".into(),
    };
    Harness::build(|app| app.with_source(source))
}

fn show_info(h: &mut Harness) {
    h.press(egui::Key::I, Modifiers::COMMAND);
    assert!(h.app.info_page.is_some(), "document info not shown");
    // The page takes its new size as the properties arrive, and the
    // dialog then grows to it over a few frames. Settle on the
    // dialog's rect holding still with the properties drawn: a row
    // at the page's end would never settle in a window too short to
    // show it. Every call site's fixture is titled "Info Title"; its
    // row proves the reply landed. `until` gives up silently, so the
    // condition is asserted, not assumed.
    let last = std::cell::Cell::new(None);
    let settled = |h: &Harness| {
        let now = h
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("document-info")));
        let same = now.is_some() && now == last.get() && h.text_rect("Info Title").is_some();
        last.set(now);
        same
    };
    h.until(settled);
    // A give-up means one of two things, and the failing assert says
    // which: the reply never landed, or the dialog never stopped
    // growing.
    assert!(
        h.text_rect("Info Title").is_some(),
        "the properties never arrived"
    );
    assert!(settled(h), "the info dialog never settled");
}

/// A harness showing Document info for /docs/paper.pdf, with a store at
/// `dir` for its settings; `show_folder`'s calls are recorded in
/// `opened` instead of opening anything.
fn info_with_settings(
    dir: &std::path::Path,
    opened: Arc<std::sync::Mutex<Vec<PathBuf>>>,
) -> Harness {
    let source = crate::info::Source {
        engine: Arc::new(PropsEngine),
        bytes: PdfBytes::from(b"Info Title".to_vec()),
        path: "/docs/paper.pdf".into(),
    };
    let (store, slot) = (Store::at(dir), test_slot(dir));
    Harness::build(move |mut app| {
        app.show_folder = Arc::new(move |path: &std::path::Path| {
            opened.lock().unwrap().push(path.to_path_buf());
        });
        app.with_source(source).with_persistence(store, slot, None)
    })
}

fn blank_texture(ctx: &egui::Context, name: &str) -> PageImage {
    let image = Rgba8Image::from_premultiplied(1, 1, vec![255; 4]).unwrap();
    PageImage::load(ctx, name.into(), noido_render::color_image(image))
}

/// The textures the last frame drew, in order, within `area` if given.
fn drawn_textures(h: &Harness, area: Option<Rect>) -> Vec<egui::TextureId> {
    h.shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Mesh(mesh)
                if mesh.texture_id != egui::TextureId::default()
                    && area.is_none_or(|area| {
                        area.contains(clipped.shape.visual_bounding_rect().center())
                    }) =>
            {
                Some(mesh.texture_id)
            }
            _ => None,
        })
        .collect()
}

/// Long enough for any fade to finish.
const FADE_FRAMES: usize = (crate::image::FADE_SECONDS * 60.0) as usize + 2;

/// `self.0` pages of `self.1`, rendering as a white pixel.
#[derive(Clone, Copy)]
struct SizedEngine(usize, Size);

impl SizedEngine {
    /// `pages` Letter pages.
    fn letter(pages: usize) -> Self {
        Self(
            pages,
            Size {
                width: 612.0,
                height: 792.0,
            },
        )
    }
}

impl PdfEngine for SizedEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(*self))
    }
}

impl Document for SizedEngine {
    fn page_count(&self) -> usize {
        self.0
    }
    fn page_size(&self, _page: usize) -> Result<Size, EngineError> {
        Ok(self.1)
    }
    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        tile: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        BlankDocument.render_tile(page, scale, tile)
    }
}

fn recompiled_key() -> DocKey {
    DocKey::new(
        b"test document, recompiled",
        std::path::Path::new("/test.pdf"),
    )
}

/// Where the last frame drew page images (not white placeholders).
fn images(h: &Harness) -> Vec<Rect> {
    h.shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                Some(clipped.shape.visual_bounding_rect())
            }
            _ => None,
        })
        .collect()
}

/// Presses Page Down until the centre is on `page` or later.
fn go_to(h: &mut Harness, page: usize) {
    for _ in 0..100 {
        if h.centre().page >= page {
            return;
        }
        h.press(egui::Key::PageDown, Modifiers::NONE);
    }
    panic!("never reached page {page}");
}

/// Where the last frame painted `text`, if it did.
fn text_rect(h: &Harness, text: &str) -> Option<Rect> {
    fn find(shape: &egui::Shape, text: &str) -> Option<Rect> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == text => Some(shape.visual_bounding_rect()),
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, text)),
            _ => None,
        }
    }
    h.shapes.iter().find_map(|c| find(&c.shape, text))
}

/// Ten Letter pages; records the page and scale of every render.
#[derive(Clone, Default)]
struct RecordingEngine(Arc<std::sync::Mutex<Vec<(usize, f32)>>>);

impl RecordingEngine {
    fn recorded(&self) -> Vec<(usize, f32)> {
        self.0.lock().unwrap().clone()
    }

    fn pages(&self) -> std::collections::BTreeSet<usize> {
        self.recorded().into_iter().map(|(page, _)| page).collect()
    }
}

impl PdfEngine for RecordingEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(self.clone()))
    }
}

impl Document for RecordingEngine {
    fn page_count(&self) -> usize {
        BlankDocument.page_count()
    }
    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        BlankDocument.page_size(page)
    }
    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        tile: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        self.0.lock().unwrap().push((page, scale));
        BlankDocument.render_tile(page, scale, tile)
    }
}

/// A harness with the sidebar open, its sharp thumbnails from `engine`.
fn with_sidebar(engine: RecordingEngine) -> Harness {
    let mut h = Harness::build(|app| {
        let renderer = Renderer::start_background(
            Arc::new(engine),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        app.with_sidebar_renderer(renderer)
    });
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    h
}

/// The pages the sidebar drew last frame.
fn drawn_pages(h: &Harness) -> Vec<usize> {
    h.app
        .sidebar_view
        .drawn()
        .iter()
        .map(|(page, _)| *page)
        .collect()
}

/// Scrolls the sidebar by `dy` points with the wheel.
fn wheel_sidebar(h: &mut Harness, dy: f32) {
    h.frames(1, vec![Event::PointerMoved(pos2(100.0, 500.0))]);
    let step = wheel(
        egui::MouseWheelUnit::Point,
        dy,
        egui::MouseWheelSource::Wheel,
    );
    h.frames(1, vec![step]);
    h.frames(30, vec![]);
}

/// Waits until every page of the sidebar's kept range is sharp, and the
/// renders have gone quiet; returns the sharp pages.
fn sharp_settled(h: &mut Harness) -> Vec<usize> {
    let done = |h: &Harness| {
        let kept = h.app.sidebar_view.kept_pages();
        !kept.is_empty() && h.app.sidebar_view.sharp_pages() == kept.collect::<Vec<_>>()
    };
    h.until(done);
    assert!(done(h), "{:?}", h.app.sidebar_view.sharp_pages());
    h.frames(3, vec![]);
    h.app.sidebar_view.sharp_pages()
}

fn on_sepia() -> Settings {
    Settings {
        paper: noido_core::Paper::Sepia,
        ..Settings::default()
    }
}

/// The rectangles filled with `colour` last frame.
fn filled_with(h: &Harness, colour: Color32) -> Vec<Rect> {
    h.shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(r) if r.fill == colour => Some(r.rect),
            _ => None,
        })
        .collect()
}

/// The centre and radius of each circle stroked in `colour` last frame.
fn stroked_circles(h: &Harness, colour: Color32) -> Vec<(egui::Pos2, f32)> {
    h.shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Circle(c) if c.stroke.width > 0.0 && c.stroke.color == colour => {
                Some((c.center, c.radius))
            }
            _ => None,
        })
        .collect()
}

/// The rectangles filled with `colour`, including nested shapes and
/// their corner radii.
fn filled_rects_deep(h: &Harness, colour: Color32) -> Vec<egui::epaint::RectShape> {
    fn find(shape: &egui::Shape, colour: Color32, out: &mut Vec<egui::epaint::RectShape>) {
        match shape {
            egui::Shape::Rect(r) if r.fill == colour => out.push(r.clone()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| find(s, colour, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in &h.shapes {
        find(&clipped.shape, colour, &mut out);
    }
    out
}

/// The rectangles filled with `colour`, including shapes nested in a
/// `Shape::Vec` such as a popup's frame.
fn filled_deep(h: &Harness, colour: Color32) -> Vec<Rect> {
    filled_rects_deep(h, colour)
        .into_iter()
        .map(|r| r.rect)
        .collect()
}

/// Runs frames only while egui asks for one at once, as a window
/// does, so a change nothing asks a frame for is left undone.
fn settle(h: &mut Harness) {
    for _ in 0..120 {
        if h.repaint_delay != Duration::ZERO {
            return;
        }
        h.frames(1, vec![]);
    }
    panic!("frames asked for without end");
}

/// An engine that opens nothing.
struct UnopenableEngine;

impl PdfEngine for UnopenableEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Err(EngineError::Open("stub".into()))
    }
}

/// A harness on `engine`'s pages with the sidebar open, no sharp renders.
fn sidebar_on(engine: Arc<dyn PdfEngine>) -> Harness {
    let mut h = Harness::build_with(engine, |app| app);
    h.press(egui::Key::F9, Modifiers::NONE);
    h.frames(2, vec![]);
    h
}

fn click_thumbnail(h: &mut Harness, page: usize) {
    let (_, rect) = *h
        .app
        .sidebar_view
        .drawn()
        .iter()
        .find(|(p, _)| *p == page)
        .unwrap_or_else(|| panic!("page {page} not in view: {:?}", drawn_pages(h)));
    h.click(rect.center());
    h.frames(2, vec![]);
}

/// Page `page`'s thumbnail rect, which must be in view.
fn thumb_rect(h: &Harness, page: usize) -> Rect {
    h.app
        .sidebar_view
        .drawn()
        .iter()
        .find(|(p, _)| *p == page)
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("page {page} not drawn: {:?}", drawn_pages(h)))
}

/// Page `page`'s pin chip rect, which must be in view.
fn pin_rect(h: &Harness, page: usize) -> Rect {
    h.app
        .sidebar_view
        .pin_icons()
        .iter()
        .find(|(p, _, _)| *p == page)
        .map(|(_, rect, _)| *rect)
        .unwrap_or_else(|| panic!("page {page}'s pin not drawn"))
}

/// Page `page`'s arrow strip as drawn last frame, which must be under
/// the pointer.
fn arrow_rect(h: &Harness, page: usize) -> Rect {
    h.app
        .sidebar_view
        .arrow_icons()
        .iter()
        .find(|(p, _)| *p == page)
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("page {page}'s arrow not drawn"))
}

/// Hovers `page`'s card, presses its arrow and waits for the pagelet.
fn open_pagelet(h: &mut Harness, page: usize) {
    let card = thumb_rect(h, page);
    h.frames(1, vec![Event::PointerMoved(card.center())]);
    let arrow = arrow_rect(h, page);
    h.click(arrow.center());
    wait_for_pagelet(h, page);
}

/// The pinned pages the document has now.
fn pinned_pages(h: &Harness) -> Vec<usize> {
    let count = h.app.view.layout().page_count();
    h.app.pins.pages(&h.app.locations, count)
}

/// A harness with pins set, the sidebar open, on the Pins tab.
fn pinned_on(pins: &[usize]) -> Harness {
    let mut h = sidebar_on(Arc::new(BlankEngine));
    h.app.pins = Pins::from_sorted(pins.iter().copied());
    click_tab(&mut h, SidebarTab::Pins);
    h
}

/// A harness with a link engine, the sidebar open on the Pins tab with
/// `pins`, and the pagelet on `page` once its links are in.
fn pagelet_linking(pins: &[usize], page: usize) -> Harness {
    let engine = link_engine();
    let linker = engine.clone();
    let mut h = Harness::build_with(Arc::new(engine), move |mut app| {
        app.sidebar.open = true;
        app.with_linker(noido_render::Linker::start(
            Arc::new(linker),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        ))
    });
    h.app.pins = Pins::from_sorted(pins.iter().copied());
    click_tab(&mut h, SidebarTab::Pins);
    open_pagelet(&mut h, page);
    h.until(|h| h.app.links.at(page, 100.0, 96.0).is_some());
    h
}

/// Where page point (`x`, `y`) of the pagelet's page is on screen.
fn pagelet_pos(h: &Harness, x: f32, y: f32) -> egui::Pos2 {
    let page = h
        .app
        .view
        .layout()
        .page_size(h.app.pin_preview.as_ref().unwrap().page)
        .unwrap();
    let fitted = h.app.pagelet_page_rect().unwrap();
    let scale = fitted.width() / page.width;
    fitted.min + vec2(x * scale, y * scale)
}

/// The pagelet has opened on `page`.
fn pagelet_on(h: &Harness, page: usize) -> bool {
    h.app.pin_preview.as_ref().is_some_and(|p| p.page == page)
}

/// Runs frames until the pagelet opens, for at most a second.
fn wait_for_pagelet(h: &mut Harness, page: usize) {
    h.until(|h| pagelet_on(h, page));
    assert!(pagelet_on(h, page), "pagelet on {page} never opened");
    // The first drawn frame settles the panel's rect.
    h.frames(2, vec![]);
}

/// Zooms out until pages are much shorter than the window.
fn zoomed_out(h: &mut Harness) {
    for _ in 0..4 {
        h.press(egui::Key::Minus, Modifiers::COMMAND);
    }
    h.frames(2, vec![]);
}

/// Ten Letter pages; each render takes 150 ms. The renders started and
/// finished are counted, so a test can wait for one rather than for a
/// sleep long enough to have covered it.
#[derive(Clone, Default)]
struct SlowEngine {
    started: Arc<std::sync::atomic::AtomicUsize>,
    finished: Arc<std::sync::atomic::AtomicUsize>,
}

impl PdfEngine for SlowEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(self.clone()))
    }
}

impl Document for SlowEngine {
    fn page_count(&self) -> usize {
        BlankDocument.page_count()
    }
    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        BlankDocument.page_size(page)
    }
    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        tile: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        use std::sync::atomic::Ordering;
        self.started.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(150));
        let made = BlankDocument.render_tile(page, scale, tile);
        self.finished.fetch_add(1, Ordering::SeqCst);
        made
    }
}

fn thumbnails_offset(h: &Harness) -> f32 {
    h.app.sidebar_view.offset()
}

fn outline_list_offset(h: &Harness) -> f32 {
    h.app.sidebar_view.outline_offset()
}

/// A list's name, the window, the list's scroll offset, and a key.
type ListCase = (
    &'static str,
    Harness,
    fn(&Harness) -> f32,
    (egui::Key, Modifiers),
);

/// Each of the sidebar's lists, its current item scrolled
/// away from, with a key that makes one near its top current.
fn lists_scrolled_off() -> Vec<ListCase> {
    let home = (egui::Key::Home, Modifiers::NONE);
    let next = (egui::Key::G, Modifiers::COMMAND);
    let mut matches = searching(&TextEngine::new(&[&["the cat sat"] as &[&str]; 60]));
    search_for(&mut matches, "cat");
    let outline = outline_ready(&long_outline(200));
    let mut cases: Vec<ListCase> = vec![
        (
            "thumbnails",
            sidebar_on(Arc::new(BlankEngine30)),
            thumbnails_offset,
            home,
        ),
        ("pins", all_pinned(), pins_list_offset, home),
        ("outline", outline, outline_list_offset, home),
        ("matches", matches, results_list_offset, next),
    ];
    for (name, h, offset, key) in &mut cases {
        if *key == home {
            h.press(egui::Key::End, Modifiers::NONE);
            h.frames(3, vec![]);
            wheel_sidebar(h, 1200.0);
        } else {
            wheel_sidebar(h, -1200.0);
        }
        assert!(offset(h) > 300.0, "{name}: {}", offset(h));
    }
    cases
}

/// Thirty pages, all pinned, on the Pins tab.
fn all_pinned() -> Harness {
    let mut h = sidebar_on(Arc::new(BlankEngine30));
    h.app.pins = Pins::from_sorted(0..30);
    click_tab(&mut h, SidebarTab::Pins);
    h
}

fn pins_list_offset(h: &Harness) -> f32 {
    h.app.sidebar_view.pins_offset()
}

fn results_list_offset(h: &Harness) -> f32 {
    h.app.sidebar_view.results_offset()
}

/// Letter pages with text: each page's lines, 12 pt glyphs 6 pt wide,
/// lines 20 pt apart from y = 100, starting at x = 72. Counts `text`
/// calls; with a gate, each `text` call waits until the gate opens (or,
/// with `gate_pages`, each call for one of those pages).
#[derive(Clone)]
struct TextEngine {
    pages: Arc<Vec<Vec<String>>>,
    /// Where each line starts, by its index, when not down the page.
    place: Option<fn(usize) -> (f32, f32)>,
    /// Pages whose text can't be read.
    unreadable: Vec<usize>,
    calls: Arc<std::sync::atomic::AtomicUsize>,
    gate: Option<Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>>,
    /// The pages whose `text` waits for the gate; none means every page.
    gate_pages: Vec<usize>,
    /// The pages rendered, in order.
    rendered: Arc<std::sync::Mutex<Vec<usize>>>,
    /// Each page's links.
    links: Arc<Vec<Vec<noido_engine::Link>>>,
    /// With a link gate, each `links` and `named_destination` call waits
    /// until it opens.
    link_gate: Option<Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>>,
    /// The named places.
    named: Arc<Vec<(String, noido_engine::Destination)>>,
    /// How many `named_destination` calls have answered, so a test can
    /// wait for the answer rather than for a sleep that would have
    /// covered it.
    answered: Arc<std::sync::atomic::AtomicUsize>,
    /// Each page's label.
    labels: Arc<Vec<Option<String>>>,
    /// The outline.
    outline: Arc<Vec<noido_engine::OutlineEntry>>,
    /// Each page's size; Letter where none is given.
    sizes: Arc<Vec<Size>>,
}

impl TextEngine {
    fn new(pages: &[&[&str]]) -> TextEngine {
        TextEngine {
            pages: Arc::new(
                pages
                    .iter()
                    .map(|lines| lines.iter().map(|&l| l.to_owned()).collect())
                    .collect(),
            ),
            place: None,
            unreadable: Vec::new(),
            calls: Arc::default(),
            gate: None,
            gate_pages: Vec::new(),
            rendered: Arc::default(),
            links: Arc::new(vec![Vec::new(); pages.len()]),
            link_gate: None,
            answered: Arc::default(),
            named: Arc::default(),
            labels: Arc::default(),
            outline: Arc::default(),
            sizes: Arc::default(),
        }
    }

    /// With line `i` of each page starting at `place(i)`.
    fn placed(mut self, place: fn(usize) -> (f32, f32)) -> TextEngine {
        self.place = Some(place);
        self
    }

    fn unreadable(mut self, pages: &[usize]) -> TextEngine {
        self.unreadable = pages.to_vec();
        self
    }

    fn with_sizes(mut self, sizes: Vec<Size>) -> TextEngine {
        self.sizes = Arc::new(sizes);
        self
    }

    fn with_outline(mut self, outline: Vec<noido_engine::OutlineEntry>) -> TextEngine {
        self.outline = Arc::new(outline);
        self
    }

    fn with_labels(mut self, labels: &[Option<&str>]) -> TextEngine {
        self.labels = Arc::new(labels.iter().map(|l| l.map(str::to_owned)).collect());
        self
    }

    fn with_named(mut self, name: &str, page: usize) -> TextEngine {
        let target = noido_engine::Destination {
            page,
            x: None,
            y: None,
        };
        Arc::make_mut(&mut self.named).push((name.to_owned(), target));
        self
    }

    fn with_links(mut self, page: usize, links: Vec<noido_engine::Link>) -> TextEngine {
        Arc::make_mut(&mut self.links)[page] = links;
        self
    }

    fn gated_links(mut self) -> TextEngine {
        self.link_gate = Some(Arc::default());
        self
    }

    fn open_link_gate(&self) {
        if let Some(gate) = &self.link_gate {
            *gate.0.lock().unwrap() = true;
            gate.1.notify_all();
        }
    }

    /// Ten pages, "cat" on pages 2 and 7.
    fn cats() -> TextEngine {
        let mut pages: Vec<&[&str]> = vec![&["a dog"]; 10];
        pages[2] = &["a dog", "the cat sat"];
        pages[7] = &["one cat"];
        TextEngine::new(&pages)
    }

    fn gated(mut self) -> TextEngine {
        self.gate = Some(Arc::default());
        self
    }

    /// With only these pages' text gated: the rest comes as it is asked
    /// for, and these wait for the gate. Empty gates every page.
    fn gated_pages(mut self, pages: &[usize]) -> TextEngine {
        self.gate = Some(Arc::default());
        self.gate_pages = pages.to_vec();
        self
    }

    fn open_gate(&self) {
        if let Some(gate) = &self.gate {
            *gate.0.lock().unwrap() = true;
            gate.1.notify_all();
        }
    }

    fn close_gate(&self) {
        if let Some(gate) = &self.gate {
            *gate.0.lock().unwrap() = false;
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn answered(&self) -> usize {
        self.answered.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl PdfEngine for TextEngine {
    fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        Ok(Box::new(self.clone()))
    }
}

impl Document for TextEngine {
    fn page_count(&self) -> usize {
        self.pages.len()
    }
    fn page_size(&self, page: usize) -> Result<Size, EngineError> {
        match self.sizes.get(page) {
            Some(&size) => Ok(size),
            None => BlankDocument.page_size(page),
        }
    }
    fn render_tile(
        &self,
        page: usize,
        scale: f32,
        tile: PixelRect,
    ) -> Result<Rgba8Image, EngineError> {
        self.rendered.lock().unwrap().push(page);
        BlankDocument.render_tile(page, scale, tile)
    }
    fn text(&self, page: usize) -> Result<Vec<noido_engine::Glyph>, EngineError> {
        use noido_engine::{Glyph, Point, Quad};
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if let Some(gate) = &self.gate
            && (self.gate_pages.is_empty() || self.gate_pages.contains(&page))
        {
            let mut open = gate.0.lock().unwrap();
            while !*open {
                open = gate.1.wait(open).unwrap();
            }
        }
        if self.unreadable.contains(&page) {
            return Err(EngineError::Render("the share went away".into()));
        }
        let mut glyphs = Vec::new();
        for (line, text) in self.pages[page].iter().enumerate() {
            let down = (72.0, 100.0 + line as f32 * 20.0);
            let (left, y) = self.place.map_or(down, |place| place(line));
            for (i, c) in text.chars().enumerate() {
                let x = left + i as f32 * 6.0;
                let p = |x, y| Point { x, y };
                glyphs.push(Glyph {
                    text: c.to_string(),
                    origin: p(x, y),
                    size: 12.0,
                    quad: Quad {
                        corners: [
                            p(x, y + 2.4),
                            p(x + 6.0, y + 2.4),
                            p(x + 6.0, y - 9.6),
                            p(x, y - 9.6),
                        ],
                    },
                    invisible: false,
                    run: 0,
                });
            }
        }
        Ok(glyphs)
    }
    fn links(&self, page: usize) -> Result<Vec<noido_engine::Link>, EngineError> {
        if let Some(gate) = &self.link_gate {
            let mut open = gate.0.lock().unwrap();
            while !*open {
                open = gate.1.wait(open).unwrap();
            }
        }
        Ok(self.links[page].clone())
    }
    fn named_destination(&self, name: &str) -> Option<noido_engine::Destination> {
        if let Some(gate) = &self.link_gate {
            let mut open = gate.0.lock().unwrap();
            while !*open {
                open = gate.1.wait(open).unwrap();
            }
        }
        self.answered
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.named.iter().find(|(n, _)| n == name).map(|(_, t)| *t)
    }
    fn page_labels(&self) -> Vec<Option<String>> {
        if let Some(gate) = &self.link_gate {
            let mut open = gate.0.lock().unwrap();
            while !*open {
                open = gate.1.wait(open).unwrap();
            }
        }
        self.labels.to_vec()
    }
    fn outline(&self) -> Vec<noido_engine::OutlineEntry> {
        if let Some(gate) = &self.link_gate {
            let mut open = gate.0.lock().unwrap();
            while !*open {
                open = gate.1.wait(open).unwrap();
            }
        }
        self.outline.to_vec()
    }
}

/// A harness whose document and searcher are `engine`.
fn searching(engine: &TextEngine) -> Harness {
    let searcher = engine.clone();
    Harness::build_with(Arc::new(engine.clone()), move |app| {
        // The threads share the app's transforms, as they do in the
        // window: a page read after a turn is stamped with its new
        // shape, and one read before it with the old.
        let transforms = app.transforms.clone();
        app.with_searcher(TextSearcher::start(
            Arc::new(searcher),
            PdfBytes::default(),
            transforms,
            Box::new(|| {}),
        ))
    })
}

/// Types `text` into the search field and waits for the search to finish.
fn search_for(h: &mut Harness, text: &str) {
    focus_search(h);
    h.typed(text);
    let done =
        |h: &Harness| h.app.search_state.searched() == Some(text) && h.app.search_state.finished();
    h.until(done);
    assert!(done(h), "search never finished");
}

use noido_core::SidebarTab;

fn click_tab(h: &mut Harness, tab: SidebarTab) {
    let (_, rect) = *h
        .app
        .sidebar_view
        .tab_rects()
        .iter()
        .find(|(t, _)| *t == tab)
        .unwrap_or_else(|| panic!("no tab {tab:?}"));
    h.click(rect.center());
    h.frames(2, vec![]);
}

/// Ten pages, "cat" on pages 2 (twice), 5 and 7.
fn more_cats() -> TextEngine {
    let mut pages: Vec<&[&str]> = vec![&["a dog"]; 10];
    pages[2] = &["a cat", "the cat sat"];
    pages[5] = &["cat"];
    pages[7] = &["one cat"];
    TextEngine::new(&pages)
}

fn current(h: &Harness) -> Option<usize> {
    h.app.search_state.hits.current()
}

/// The page of the current hit.
fn current_hit_page(h: &Harness) -> Option<usize> {
    let hits = &h.app.search_state.hits;
    hits.current().and_then(|i| hits.get(i)).map(|hit| hit.page)
}

/// The rectangles filled with `colour` below the title bar.
fn filled(h: &Harness, colour: Color32) -> Vec<Rect> {
    h.shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(r) if r.fill == colour && r.rect.min.y >= TITLE_BAR_HEIGHT => {
                Some(r.rect)
            }
            _ => None,
        })
        .collect()
}

fn no_pages_with_text() -> TextEngine {
    TextEngine::new(&[&[], &[" "], &[]])
}

fn drawn(h: &Harness, text: &str) -> usize {
    h.texts().iter().filter(|t| *t == text).count()
}

fn next(h: &mut Harness) -> Option<usize> {
    h.press(egui::Key::G, Modifiers::COMMAND);
    h.frames(2, vec![]);
    current(h)
}

/// The pages the page view shows now.
fn pages_shown(h: &Harness) -> std::ops::Range<usize> {
    let (_, top) = h.app.view.offset();
    let (_, height) = h.app.view.viewport_size();
    h.app.view.layout().visible_pages(top, top + height)
}

fn area(x: f32, y: f32, width: f32, height: f32) -> noido_engine::Rect {
    noido_engine::Rect {
        x,
        y,
        width,
        height,
    }
}

fn web(uri: &str, areas: Vec<noido_engine::Rect>) -> noido_engine::Link {
    noido_engine::Link {
        areas,
        target: noido_engine::LinkTarget::Web(uri.into()),
    }
}

fn internal(areas: Vec<noido_engine::Rect>, page: usize, y: Option<f32>) -> noido_engine::Link {
    noido_engine::Link {
        areas,
        target: noido_engine::LinkTarget::Internal(noido_engine::Destination {
            page,
            x: Some(72.0),
            y,
        }),
    }
}

/// Ten pages with two lines of text; on page 0 an internal link at
/// (72, 90) to page 5, a web link at (72, 200), a link of two areas at
/// y 300 and 320, and two overlapping web links around (350, 430).
fn link_engine() -> TextEngine {
    TextEngine::new(&[&["first line", "second line"] as &[&str]; 10]).with_links(
        0,
        vec![
            internal(vec![area(72.0, 90.0, 60.0, 12.0)], 5, Some(300.0)),
            web("https://example.org/", vec![area(72.0, 200.0, 100.0, 12.0)]),
            web(
                "https://two.example/",
                vec![
                    area(72.0, 300.0, 100.0, 12.0),
                    area(72.0, 320.0, 50.0, 12.0),
                ],
            ),
            web("https://x.example/", vec![area(300.0, 400.0, 100.0, 40.0)]),
            web("https://y.example/", vec![area(300.0, 420.0, 100.0, 40.0)]),
        ],
    )
}

/// A harness whose document and links thread are `engine`.
fn linking(engine: &TextEngine) -> Harness {
    let linker = engine.clone();
    Harness::build_with(Arc::new(engine.clone()), move |app| {
        app.with_linker(noido_render::Linker::start(
            Arc::new(linker),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        ))
    })
}

/// Where page point (`x`, `y`) on `page` is on screen.
fn screen_pos(h: &Harness, page: usize, x: f32, y: f32) -> egui::Pos2 {
    let view = &h.app.view;
    let (cx, cy) = view
        .layout()
        .content_point(noido_core::DocPoint { page, x, y })
        .unwrap();
    let (ox, oy) = view.offset();
    h.app.last_scroll.unwrap().inner.min + vec2(cx - ox, cy - oy)
}

/// Moves the pointer to `at` and runs frames until the pointing hand
/// shows there.
fn hover_link(h: &mut Harness, at: egui::Pos2) {
    h.frames(1, vec![Event::PointerMoved(at)]);
    h.until(|h| h.cursor == egui::CursorIcon::PointingHand);
    assert_eq!(h.cursor, egui::CursorIcon::PointingHand);
}

/// The rectangles stroked in the hyperlink colour last frame.
fn link_outlines(h: &Harness) -> Vec<Rect> {
    let colour = h.ctx.global_style().visuals.hyperlink_color;
    fn find(shape: &egui::Shape, colour: Color32, out: &mut Vec<Rect>) {
        match shape {
            egui::Shape::Rect(r) if r.stroke.width > 0.0 && r.stroke.color == colour => {
                out.push(r.rect);
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| find(s, colour, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in &h.shapes {
        find(&clipped.shape, colour, &mut out);
    }
    out
}

/// The flash's outlines drawn last frame (wider than the hover outline).
fn flash_outlines(h: &Harness) -> Vec<Rect> {
    fn find(shape: &egui::Shape, out: &mut Vec<Rect>) {
        match shape {
            egui::Shape::Rect(r) if r.stroke.width == FLASH_OUTLINE_WIDTH => {
                out.push(r.rect);
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| find(s, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in &h.shapes {
        find(&clipped.shape, &mut out);
    }
    out
}

/// Hovers the link at page point (`x`, `y`) on `page`, then clicks it.
fn click_link(h: &mut Harness, page: usize, x: f32, y: f32) {
    let at = screen_pos(h, page, x, y);
    hover_link(h, at);
    h.click(at);
    h.frames(1, vec![]);
}

fn button(y: f32, step: noido_engine::PageStep) -> noido_engine::Link {
    noido_engine::Link {
        areas: vec![area(72.0, y, 100.0, 12.0)],
        target: noido_engine::LinkTarget::Step(step),
    }
}

fn file_target(file: &str, place: Option<Target>) -> noido_engine::LinkTarget {
    noido_engine::LinkTarget::File {
        file: file.into(),
        place,
    }
}

type Opened = Arc<Mutex<Vec<(PathBuf, Option<Target>)>>>;

/// A harness on [`file_engine`], or another, that is `/books/this.pdf`,
/// and what it opens.
fn in_books(engine: TextEngine, setup: impl FnOnce(NoidoApp) -> NoidoApp) -> (Harness, Opened) {
    let linker = engine.clone();
    let mut h = Harness::build_with(Arc::new(engine), move |app| {
        setup(app)
            .with_link_path("/books/this.pdf".into())
            .with_linker(noido_render::Linker::start(
                Arc::new(linker),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            ))
    });
    let opened = Opened::default();
    let into = opened.clone();
    h.app.open = Arc::new(move |path, target| {
        into.lock().unwrap().push((path.to_path_buf(), target));
    });
    (h, opened)
}

/// Ten pages, each one link to the same address over the whole page,
/// so one is under the pointer wherever a glide stops.
fn linked_everywhere() -> TextEngine {
    let mut engine = TextEngine::new(&[&["text"] as &[&str]; 10]);
    for page in 0..10 {
        engine = engine.with_links(
            page,
            vec![web(
                "https://example.org/",
                vec![area(0.0, 0.0, 612.0, 792.0)],
            )],
        );
    }
    engine
}

/// A harness on [`linked_everywhere`] that knows every page's links: a
/// wait for them later would let a glide run on.
fn linking_everywhere() -> Harness {
    let mut h = linking(&linked_everywhere());
    for page in 0..10 {
        h.app.links.want(page);
    }
    h.until(|h| (0..10).all(|page| h.app.links.at(page, 100.0, 96.0).is_some()));
    h
}

/// The speed, in points a second, egui keeps for the scroll area `id`.
fn glide_speed(h: &Harness, id: egui::Id) -> f32 {
    egui::scroll_area::State::load(&h.ctx, id).map_or(0.0, |s| s.velocity().length())
}

/// Lets the glide of the scroll area `id` slow until egui still keeps
/// a speed, but below [`GLIDE_CUTOFF`].
fn glide_until_slow(h: &mut Harness, id: impl Fn(&Harness) -> egui::Id) {
    let speed = |h: &Harness| glide_speed(h, id(h));
    for _ in 0..600 {
        if speed(h) < GLIDE_CUTOFF {
            break;
        }
        h.frames(1, vec![]);
    }
    let speed = speed(h);
    assert!(
        speed > 0.0 && speed < GLIDE_CUTOFF,
        "the glide is at {speed} pt/s"
    );
}

/// A screen edge's line, fading, as a page key leaves it.
fn fading_edge(h: &mut Harness) {
    let edge = noido_core::DocPoint {
        page: 0,
        x: 0.0,
        y: 500.0,
    };
    h.app.screen_edge = Some((edge, Some(h.time)));
}

/// Four pages, labelled i, ii, none and 4.
fn labelled() -> TextEngine {
    TextEngine::new(&[&["one"], &["two"], &["three"], &["four"]]).with_labels(&[
        Some("i"),
        Some("ii"),
        None,
        Some("4"),
    ])
}

fn numbers_known(h: &Harness) -> bool {
    h.app.links.numbers != noido_core::PageNumbers::default()
}

pub(crate) fn remembered(page: usize) -> DocState {
    DocState {
        preset: None,
        frame: None,
        view: ViewState {
            zoom: noido_core::ZoomMode::Custom,
            scale: 0.8,
            continuous: true,
            dual: false,
            odd_left: true,
            gapless: false,
            centre: noido_core::DocPoint {
                page,
                x: 306.0,
                y: 400.0,
            },
        },
        sidebar: SidebarState::default(),
        history: History::default(),
        annotations: Vec::new(),
        pins: Pins::default(),
        pagelet: None,
        anchor: None,
        transforms: noido_core::PageTransforms::default(),
    }
}

/// "the cat sat" / "on the mat" on page 0 (glyphs 6 pt wide from x 72,
/// baselines 100 and 120), "a dog" on page 1.
fn selecting() -> (Harness, TextEngine) {
    let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]);
    let mut h = searching(&engine);
    h.until(|h| matches!(h.app.texts.get(0), noido_core::PageTextState::Known(_)));
    (h, engine)
}

/// Drags from page point (`x`, `y`) to (`to_x`, `to_y`) on `page` with
/// `modifiers` held.
fn drag_text(
    h: &mut Harness,
    page: usize,
    (x, y): (f32, f32),
    (to_x, to_y): (f32, f32),
    modifiers: Modifiers,
) {
    let from = screen_pos(h, page, x, y);
    let to = screen_pos(h, page, to_x, to_y);
    h.modifiers = modifiers;
    h.drag(from, to - from);
    h.frames(1, vec![]);
    h.modifiers = Modifiers::NONE;
}

fn selected_on(h: &Harness, page: usize) -> Option<std::ops::Range<usize>> {
    let noido_core::PageTextState::Known(text) = h.app.texts.get(page) else {
        return None;
    };
    h.app.select.selection?.on_page(page, text.char_count())
}

/// Selects "the cat" on page 0 with Shift+drag.
fn select_the_cat(h: &mut Harness) {
    drag_text(h, 0, (73.0, 95.0), (112.0, 95.0), Modifiers::SHIFT);
    assert_eq!(selected_on(h, 0), Some(0..7));
}

/// Clicks `count` times at page point (`x`, `y`) on page 0 with
/// `modifiers` held.
fn click_times(h: &mut Harness, (x, y): (f32, f32), count: usize, modifiers: Modifiers) {
    let at = screen_pos(h, 0, x, y);
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    };
    h.modifiers = modifiers;
    h.frames(1, vec![Event::PointerMoved(at)]);
    for _ in 0..count {
        h.frames(1, vec![button(true)]);
        h.frames(1, vec![button(false)]);
    }
    h.frames(1, vec![]);
    h.modifiers = Modifiers::NONE;
}

/// Runs egui's click window (0.3 s) out, so the next click is a single
/// one rather than part of a double click.
fn past_double_click(h: &mut Harness) {
    h.frames(25, vec![]);
}

/// A harness on `link_engine()` with its links and its text.
fn linking_text() -> Harness {
    linking_text_with(link_engine())
}

/// The app on `engine`, with links and text, once page 0's text is in.
fn linking_text_with(engine: TextEngine) -> Harness {
    let (linker, searcher) = (engine.clone(), engine.clone());
    let mut h = Harness::build_with(Arc::new(engine), move |app| {
        app.with_linker(noido_render::Linker::start(
            Arc::new(linker),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        ))
        .with_searcher(TextSearcher::start(
            Arc::new(searcher),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        ))
    });
    h.until(|h| matches!(h.app.texts.get(0), noido_core::PageTextState::Known(_)));
    h
}

/// Selects "the cat" on page 0 and makes it a yellow highlight.
fn highlight_the_cat(h: &mut Harness) {
    highlight_the_cat_in(h, HighlightColour::Yellow);
}

/// Selects "the cat" on page 0 and makes it a highlight in `colour`
/// with the bar's swatch.
fn highlight_the_cat_in(h: &mut Harness, colour: HighlightColour) {
    select_the_cat(h);
    h.frames(1, vec![]);
    let index = HighlightColour::ALL
        .iter()
        .position(|c| *c == colour)
        .expect("the colour is offered");
    let swatch = h.app.select.swatches[index].expect("the bar offers the colours");
    h.click(swatch.center());
    h.frames(1, vec![]);
}

fn quotes(h: &Harness) -> Vec<Option<String>> {
    h.app
        .annotations
        .items()
        .iter()
        .map(|i| i.quote.as_ref().map(|q| q.exact.clone()))
        .collect()
}

/// A gated `selecting()`: the text thread reads page 0 again behind a
/// closed gate, so anchoring waits until it opens. So does the text of
/// page 1, without which the window can give no quote on page 0.
fn selecting_gated() -> (Harness, TextEngine) {
    let engine =
        TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated();
    engine.open_gate();
    let mut h = searching(&engine);
    h.until(|h| matches!(h.app.texts.get(0), noido_core::PageTextState::Known(_)));
    h.app.search_state.forget(0);
    engine.close_gate();
    (h, engine)
}

fn markdown_bytes(source: &str) -> PdfBytes {
    PdfBytes::from(source.as_bytes().to_vec())
}

/// A harness for the markdown `bytes` as `document::open` starts one:
/// one `AnyEngine` for the renderer and the text thread, with the
/// state in the store at `dir` restored if there is any.
fn markdown_harness(bytes: &PdfBytes, dir: &std::path::Path) -> Harness {
    markdown_harness_for(bytes, dir, test_key())
}

/// [`markdown_harness`] for the document `key`.
fn markdown_harness_for(bytes: &PdfBytes, dir: &std::path::Path, key: DocKey) -> Harness {
    let engine = Arc::new(crate::document::AnyEngine::new());
    let searcher = engine.clone();
    let text = bytes.clone();
    let store = Store::at(dir);
    let (slot, restored) = store.load(key);
    let mut h = Harness::build_over(
        engine,
        bytes.clone(),
        "adwaita",
        noido_render::Transforms::default(),
        MAX_RENDER_SIDE as usize,
        move |app| {
            app.with_searcher(TextSearcher::start(
                searcher,
                text,
                noido_render::Transforms::default(),
                Box::new(|| {}),
            ))
            .with_persistence(store, slot, restored)
        },
    );
    h.until(|h| matches!(h.app.texts.get(0), noido_core::PageTextState::Known(_)));
    h
}

/// The engines an app has asked for, and whether they may lay out.
#[derive(Clone, Default)]
struct Engines {
    made: Arc<std::sync::Mutex<Vec<noido_core::Typography>>>,
    shut: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
}

struct GatedAny(crate::document::AnyEngine, Engines);

impl PdfEngine for GatedAny {
    fn open(&self, bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
        let (shut, changed) = &*self.1.shut;
        let shut = shut.lock().unwrap();
        drop(changed.wait_while(shut, |shut| *shut).unwrap());
        self.0.open(bytes)
    }
}

impl Engines {
    fn shut(&self, shut: bool) {
        *self.shut.0.lock().unwrap() = shut;
        self.shut.1.notify_all();
    }

    fn count(&self) -> usize {
        self.made.lock().unwrap().len()
    }

    fn maker(&self) -> crate::relayout::EngineFor {
        let engines = self.clone();
        Box::new(move |typography| {
            engines.made.lock().unwrap().push(typography.clone());
            let path = std::path::Path::new("/nowhere/text.md");
            let any = crate::document::AnyEngine::for_document(path, typography);
            Arc::new(GatedAny(any, engines.clone()))
        })
    }
}

/// Forty pages or so of Pocketbook, each sentence with its number.
fn numbered_markdown(sentences: usize) -> PdfBytes {
    let text: String = (0..sentences)
        .map(|n| {
            let end = if n % 5 == 4 { "\n\n" } else { " " };
            format!("Sentence number{n} says a little about nothing much at all.{end}")
        })
        .collect();
    markdown_bytes(&text)
}

fn typeset_harness(
    bytes: &PdfBytes,
    feed: &Arc<crate::presets::PresetsFeed>,
    preset: PresetId,
    dir: &std::path::Path,
) -> (Harness, Engines) {
    let engines = Engines::default();
    let typesetting = Typesetting::new(
        feed.clone(),
        noido_core::TextKind::Markdown,
        preset,
        engines.maker(),
        Arc::new(|| {}),
    );
    let engine = typesetting.engine();
    let source = info::Source {
        engine: engine.clone(),
        bytes: bytes.clone(),
        path: "/nowhere/text.md".into(),
    };
    let (searcher, text) = (engine.clone(), bytes.clone());
    let store = Store::at(dir);
    let (slot, restored) = store.load(test_key());
    let mut h = Harness::build_over(
        engine,
        bytes.clone(),
        "adwaita",
        noido_render::Transforms::default(),
        MAX_RENDER_SIDE as usize,
        move |app| {
            app.with_searcher(TextSearcher::start(
                searcher,
                text,
                noido_render::Transforms::default(),
                Box::new(|| {}),
            ))
            .with_source(source)
            .with_typesetting(typesetting)
            .with_persistence(store, slot, restored)
        },
    );
    h.until(|h| matches!(h.app.texts.get(0), noido_core::PageTextState::Known(_)));
    (h, engines)
}

fn page_width(h: &Harness) -> f32 {
    h.app.view.layout().page_size(0).unwrap().width
}

fn is_a4(h: &Harness) -> bool {
    (page_width(h) - 595.28).abs() < 0.01
}

fn feed() -> Arc<crate::presets::PresetsFeed> {
    crate::presets::PresetsFeed::load(None)
}

/// Where on screen the top of the line with the character `at` is.
fn line_top(h: &Harness, at: noido_engine::Location) -> f32 {
    let (page, line) = h.app.locations.line(at).unwrap();
    screen_pos(h, page, 0.0, line.top).y
}

/// The page the character `at` is on.
fn page_with(h: &Harness, at: noido_engine::Location) -> usize {
    h.app.locations.page_char(at).unwrap().0
}

/// Mine, with text of `size`.
fn my_preset(size: f64) -> noido_core::Preset {
    noido_core::Preset {
        id: PresetId("mine".into()),
        name: "Mine".into(),
        typography: noido_core::Typography {
            size,
            ..noido_core::Typography::a4()
        },
    }
}

/// Whether the line holding `at` is on screen.
fn shows(h: &Harness, at: noido_engine::Location) -> bool {
    let (page, run) = h.app.locations.line(at).unwrap();
    let point = noido_core::DocPoint {
        page,
        x: 0.0,
        y: run.top,
    };
    // None for a page of a spread that isn't shown.
    h.app.view.layout().page_rect(page).is_some()
        && h.app.view.layout().content_point(point).is_some_and(|p| {
            let y = p.1 - h.app.view.offset().1;
            (-0.5..h.app.view.viewport_size().1).contains(&y)
        })
}

/// Opens the right-click menu of the page in the middle of the window.
fn open_typeset_page_menu(h: &mut Harness) {
    h.right_click(pos2(450.0, 500.0));
    h.frames(3, vec![]);
}

/// A markdown harness with the Typesetting page open, its presets in
/// `presets.toml` in `dir`.
fn typesetting_page(
    dir: &std::path::Path,
    preset: PresetId,
    mine: Option<noido_core::Preset>,
) -> (Harness, Engines, Arc<crate::presets::PresetsFeed>) {
    let file = noido_settings::PresetsFile::at(dir);
    let feed = crate::presets::PresetsFeed::load(Some(file));
    if let Some(mine) = mine {
        feed.change(noido_settings::Change::Add(mine));
    }
    let bytes = numbered_markdown(300);
    let (mut h, engines) = typeset_harness(&bytes, &feed, preset, dir);
    h.app.queued.push(Action::EditPresets);
    h.frames(4, vec![]);
    assert!(h.app.typesetting_page.is_some());
    (h, engines, feed)
}

fn mine() -> PresetId {
    PresetId("mine".into())
}

fn pdf_typesetting() -> Typesetting {
    Typesetting::new(
        feed(),
        noido_core::TextKind::Epub,
        PresetId::a4(),
        Engines::default().maker(),
        Arc::new(|| {}),
    )
}

/// A highlight on `words` of the one-paragraph markdown `source`, which
/// is in ASCII, with no quote yet.
fn highlight_on(source: &PdfBytes, words: &str) -> Annotation {
    let source = std::str::from_utf8(source.as_ref()).unwrap();
    let char = source.find(words).unwrap();
    let at = |char| noido_engine::Location { part: 0, char };
    Annotation::range(at(char), at(char + words.len()), HighlightColour::Yellow)
}

const PARAGRAPHS: &str = "The first line is here.\n\nA fox jumps over the lazy dog \
        today.\n\nThe last words are said.\n";

/// `bytes` opened with a quoted highlight on each of `words`.
fn quoted_in(bytes: &PdfBytes, words: &[&str], dir: &std::path::Path) -> Harness {
    let mut h = markdown_harness(bytes, dir);
    for words in words {
        h.app.annotations.add(highlight_on(bytes, words));
    }
    h.app.anchor(false);
    h.until(|h| quotes(h).iter().all(Option::is_some));
    h
}

/// Where a document with `bytes` is kept: always under the same path.
fn markdown_key(bytes: &PdfBytes) -> DocKey {
    DocKey::new(bytes.as_ref(), std::path::Path::new("/test.pdf"))
}

/// The file under the open window gets the text `source`.
fn edit(h: &mut Harness, source: &str) {
    let bytes = markdown_bytes(source);
    let key = markdown_key(&bytes);
    h.reload_as(Arc::new(crate::document::AnyEngine::new()), bytes, key);
    h.until(|h| h.app.anchoring.sent.is_none());
}

/// Which of the highlights and notes are hidden.
fn hidden(h: &Harness) -> Vec<bool> {
    let items = h.app.annotations.items();
    items.iter().map(|a| a.orphaned).collect()
}

fn close(mut h: Harness) {
    h.app.save_now();
    h.app.flush_saves();
}

/// Carries out `actions` before the text can answer the first of them.
fn at_once(h: &mut Harness, actions: &[Action]) {
    let ctx = h.ctx.clone();
    for action in actions {
        h.app.apply(&ctx, None, *action);
    }
}

fn answered(h: &mut Harness) {
    h.until(|h| h.app.anchoring.sent.is_none());
}

/// Presses `key` with nothing held, and says whether it reached the
/// shortcuts: D shows two pages side by side.
fn d_is_a_shortcut(h: &mut Harness) -> bool {
    let dual = h.app.view.dual();
    let event = |pressed| Event::Key {
        key: egui::Key::D,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    let typed = Event::Text("d".into());
    h.frames(1, vec![event(true), typed, event(false)]);
    h.app.view.dual() != dual
}

fn edited(h: &Harness) -> bool {
    h.app.persistence.as_ref().expect("a store").slot.edited()
}

/// Whether the entry on disk says that its highlights were not looked
/// for since the last change.
fn edited_on_disk(h: &mut Harness, dir: &tempfile::TempDir) -> bool {
    h.app.save_now();
    h.app.persistence.as_ref().expect("a store").store.flush();
    let key = h.app.persistence.as_ref().unwrap().slot.key().clone();
    Store::at(dir.path()).load(key).0.edited()
}

/// Where each highlight is, and whether it is orphaned.
fn places(h: &Harness) -> Vec<((usize, usize), bool)> {
    let place = |a: &Annotation| ((a.span().0.part, a.span().0.char), a.orphaned);
    h.app.annotations.items().iter().map(place).collect()
}

/// Presses each of `keys`, and waits for the highlights after the last.
fn step(h: &mut Harness, keys: &[(egui::Key, Modifiers)]) {
    for &(key, modifiers) in keys {
        h.press(key, modifiers);
    }
    h.until(|h| h.app.anchoring.sent.is_none());
}

/// Clicks the yellow highlight on "the cat", selecting it for editing.
fn click_the_highlight(h: &mut Harness) {
    let at = screen_pos(h, 0, 85.0, 95.0);
    h.click(at);
    h.frames(1, vec![]);
    assert_eq!(h.app.select.editing, Some(h.id(0)));
}

/// Makes the yellow highlight on "the cat" and selects it for editing.
fn select_the_highlight(h: &mut Harness) {
    highlight_the_cat(h);
    click_the_highlight(h);
}

fn entry(title: &str, target: Option<noido_engine::LinkTarget>) -> noido_engine::OutlineEntry {
    noido_engine::OutlineEntry {
        title: title.into(),
        target,
        open: false,
        children: Vec::new(),
    }
}

/// An entry going to page `page`, `y` points down.
fn heading_at(title: &str, page: usize, y: f32) -> noido_engine::OutlineEntry {
    entry(
        title,
        Some(noido_engine::LinkTarget::Internal(
            noido_engine::Destination {
                page,
                x: None,
                y: Some(y),
            },
        )),
    )
}

fn heading(title: &str, page: usize) -> noido_engine::OutlineEntry {
    heading_at(title, page, 100.0)
}

fn untargeted(title: &str) -> noido_engine::OutlineEntry {
    entry(title, None)
}

fn address(title: &str, uri: &str) -> noido_engine::OutlineEntry {
    entry(title, Some(noido_engine::LinkTarget::Web(uri.into())))
}

fn branch(
    mut parent: noido_engine::OutlineEntry,
    open: bool,
    children: Vec<noido_engine::OutlineEntry>,
) -> noido_engine::OutlineEntry {
    parent.open = open;
    parent.children = children;
    parent
}

/// Ten pages, page 5 labelled "61", the rest not. The outline, entries
/// 0 to 7 in tree order: Preface, Part One (no target, open), Chapter 1
/// (folded), Section 1.1, Chapter 2, Web, Script, Void (no target).
fn outline_engine() -> TextEngine {
    let mut labels = [None; 10];
    labels[5] = Some("61");
    TextEngine::new(&[&["x"] as &[&str]; 10])
        .with_labels(&labels)
        .with_outline(vec![
            heading("Preface", 0),
            branch(
                untargeted("Part One"),
                true,
                vec![
                    branch(
                        heading("Chapter 1", 2),
                        false,
                        vec![heading("Section 1.1", 3)],
                    ),
                    heading("Chapter 2", 5),
                ],
            ),
            address("Web", "https://example.org/"),
            address("Script", "javascript:alert(1)"),
            untargeted("Void"),
        ])
}

/// `count` pages, one heading on each.
fn long_outline(count: usize) -> TextEngine {
    let headings = (0..count)
        .map(|i| heading(&format!("Heading {i}"), i))
        .collect();
    TextEngine::new(&vec![&["x"] as &[&str]; count]).with_outline(headings)
}

/// A harness on the outline tab, its document and links thread `engine`.
fn outline_harness(engine: &TextEngine) -> Harness {
    outline_harness_at(engine, None)
}

/// Like [`outline_harness`], the sidebar `width` wide from its first
/// frame (later changes to the saved width don't reach the panel).
fn outline_harness_at(engine: &TextEngine, width: Option<f32>) -> Harness {
    let linker = engine.clone();
    Harness::build_with(Arc::new(engine.clone()), move |mut app| {
        app.sidebar.open = true;
        if let Some(width) = width {
            app.sidebar.width = width;
        }
        app.sidebar.choose(SidebarTab::Outline);
        app.with_linker(noido_render::Linker::start(
            Arc::new(linker),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        ))
    })
}

/// Like [`outline_harness`], once the outline has come and been drawn.
fn outline_ready(engine: &TextEngine) -> Harness {
    let mut h = outline_harness(engine);
    h.until(|h| h.app.links.outline.is_some());
    h.frames(3, vec![]);
    h
}

fn outline_rows(h: &Harness) -> Vec<crate::sidebar::OutlineRowRects> {
    h.app.sidebar_view.outline_rows().to_vec()
}

fn row_titles(h: &Harness) -> Vec<String> {
    outline_rows(h).into_iter().map(|r| r.title).collect()
}

fn row_of(h: &Harness, title: &str) -> crate::sidebar::OutlineRowRects {
    outline_rows(h)
        .into_iter()
        .find(|r| r.title == title)
        .unwrap_or_else(|| panic!("no row {title:?}: {:?}", row_titles(h)))
}

fn click_row(h: &mut Harness, title: &str) {
    let row = row_of(h, title);
    h.click(row.row.center());
    h.frames(2, vec![]);
}

use noido_core::{PageTransform, PageTransforms, Rotation, ViewMode};

/// Opens the document `key`, of `pages` Letter pages, with what
/// `store` has for it.
fn opened_from(store: &Store, key: DocKey, pages: usize) -> Harness {
    let (slot, restored) = store.load(key);
    let mut h = Harness::build_with(Arc::new(SizedEngine::letter(pages)), |app| {
        app.with_persistence(store.clone(), slot, restored)
    });
    h.frames(2, vec![]);
    h
}

impl Harness {
    /// Presses and releases the secondary button at `at`.
    fn right_click(&mut self, at: egui::Pos2) {
        let modifiers = self.modifiers;
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers,
        };
        self.frames(1, vec![Event::PointerMoved(at)]);
        self.frames(1, vec![button(true)]);
        self.frames(1, vec![button(false)]);
        self.frames(1, vec![]);
    }
}

const ANGLES: [&str; 4] = ["0°", "90°", "180°", "270°"];

/// The label of the page menu's turn entry, if it is open.
fn turn_label(h: &Harness) -> Option<String> {
    h.texts()
        .into_iter()
        .find(|text| text == "Rotate page" || text.starts_with("Rotate page ("))
}

/// The page menu's entry that opens the angles, whatever angle it names.
fn turn_entry(h: &Harness) -> Option<Rect> {
    turn_label(h).and_then(|text| h.text_rect(&text))
}

/// Opens the Rotate page submenu of the page's right-click menu.
fn open_rotation(h: &mut Harness) {
    let entry = turn_entry(h).expect("no Rotate page entry");
    h.click(entry.center());
    h.frames(2, vec![]);
}

/// Every check mark drawn, with the rect it was drawn in and its colour.
fn marks(h: &Harness) -> Vec<(Rect, Color32)> {
    fn collect(shape: &egui::Shape, out: &mut Vec<(Rect, Color32)>) {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == crate::titlebar::MARK => {
                let rect = Rect::from_min_size(t.pos, t.galley.size());
                out.push((rect, text_shape_color(t)));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    let mut all = Vec::new();
    h.shapes.iter().for_each(|c| collect(&c.shape, &mut all));
    all
}

/// The check mark immediately left of `label` on its row, if one was
/// drawn.
fn mark_beside(h: &Harness, label: Rect) -> Option<(Rect, Color32)> {
    marks(h)
        .into_iter()
        .filter(|(mark, _)| {
            (mark.center().y - label.center().y).abs() < label.height() / 2.0
                && mark.max.x <= label.min.x + 0.5
        })
        .max_by(|(a, _), (b, _)| a.max.x.total_cmp(&b.max.x))
}

/// Whether the check mark beside `label` is drawn in a visible colour.
fn checked(h: &Harness, label: &str) -> bool {
    let label = h.text_rect(label).unwrap();
    mark_beside(h, label).is_some_and(|(_, colour)| colour.a() > 0)
}

/// A menu row's colours as they show: the fill laid over what is under
/// it, and the ink of everything on the row over that.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Row {
    fill: Color32,
    label: Color32,
    /// `None` for a mark that is there but transparent.
    mark: Option<Color32>,
    shortcut: Option<Color32>,
}

impl Row {
    fn contrast(&self, ink: Color32) -> f32 {
        crate::theme::contrast(ink, self.fill)
    }

    /// The least contrast of anything the row shows.
    fn least(&self) -> f32 {
        [Some(self.label), self.mark, self.shortcut]
            .into_iter()
            .flatten()
            .map(|ink| self.contrast(ink))
            .fold(f32::INFINITY, f32::min)
    }
}

/// What the last frame's rectangles come to at `at`, without shadows.
fn fill_at(h: &Harness, at: egui::Pos2) -> Color32 {
    fn lay(shape: &egui::Shape, at: egui::Pos2, under: &mut Color32) {
        match shape {
            egui::Shape::Rect(r) if r.rect.contains(at) && r.blur_width == 0.0 => {
                *under = under.blend(r.fill);
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| lay(s, at, under)),
            _ => {}
        }
    }
    let mut fill = Color32::BLACK;
    for clipped in h.shapes.iter().filter(|c| c.clip_rect.contains(at)) {
        lay(&clipped.shape, at, &mut fill);
    }
    fill
}

/// The row with `label`, which has `shortcut` unless that is empty.
fn row(h: &Harness, label: &str, shortcut: &str) -> Row {
    let rect = h.text_rect(label).unwrap_or_else(|| panic!("no {label}"));
    let fill = fill_at(h, rect.center());
    let (_, mark) = mark_beside(h, rect).unwrap_or_else(|| panic!("no mark by {label}"));
    let ink = |text| fill.blend(h.text_color(text).unwrap_or_else(|| panic!("no {text}")));
    Row {
        fill,
        label: ink(label),
        mark: (mark.a() > 0).then(|| fill.blend(mark)),
        shortcut: (!shortcut.is_empty()).then(|| ink(shortcut)),
    }
}

/// Runs the frames a menu just opened fades in over: until then every
/// colour in it is mixed with the page's.
fn faded_in(h: &mut Harness) {
    h.frames(30, vec![]);
}

fn open_page_menu(h: &mut Harness) {
    h.right_click(screen_pos(h, 0, 306.0, 400.0));
    faded_in(h);
}

fn drawn_card(h: &Harness, page: usize) -> Rect {
    h.app
        .sidebar_view
        .drawn()
        .iter()
        .find(|(p, _)| *p == page)
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("page {page} not drawn in the sidebar"))
}

fn page_of(width: f32, height: f32) -> Size {
    Size { width, height }
}

/// A harness on `engine` whose text thread shares the app's transforms.
fn fitting(engine: &TextEngine) -> Harness {
    let searcher = engine.clone();
    let mut h = Harness::build_with(Arc::new(engine.clone()), move |app| {
        let transforms = app.transforms.clone();
        app.with_searcher(TextSearcher::start(
            Arc::new(searcher),
            PdfBytes::default(),
            transforms,
            Box::new(|| {}),
        ))
    });
    h.frames(2, vec![]);
    h
}

fn toggle_scale_to_fit(h: &mut Harness) {
    h.app.queued.push(Action::ToggleScaleToFit);
    h.frames(3, vec![]);
}

fn shown(h: &Harness, page: usize) -> Size {
    h.app.view.layout().page_size(page).unwrap()
}

/// Three pages, the last of size `last`.
fn trio_engine(last: Size) -> TextEngine {
    TextEngine::new(&[&["the cat sat"] as &[&str]; 3]).with_sizes(vec![
        page_of(595.0, 842.0),
        page_of(595.0, 842.0),
        last,
    ])
}

fn new_version() -> DocKey {
    DocKey::new(b"new version", std::path::Path::new("/test.pdf"))
}

/// Ten pages with text, page 5 of A4 and the others of `usual`; the
/// first `pages` of them.
fn usual_engine(usual: Size, pages: usize) -> TextEngine {
    let mut sizes = vec![usual; 10];
    sizes[5] = page_of(595.0, 842.0);
    sizes.truncate(pages);
    TextEngine::new(&vec![&["the cat sat"] as &[&str]; pages]).with_sizes(sizes)
}

/// A note at the gap before char `char` of page `page` (fixed pages:
/// the part is the page).
fn add_spot(h: &mut Harness, page: usize, char: usize, text: &str) -> AnnotationId {
    let at = noido_core::Location { part: page, char };
    let index = h
        .app
        .annotations
        .add(Annotation::spot(at, noido_core::Note::new(text)))
        .expect("a spot with a note is kept");
    h.frames(1, vec![]);
    index
}

/// Makes "the cat" a highlight carrying the note `text`.
fn noted_cat(h: &mut Harness, text: &str) {
    highlight_the_cat(h);
    h.app.select.clear();
    assert!(
        h.app
            .annotations
            .set_note_text(h.app.annotations.ids()[0], text)
    );
    h.frames(1, vec![]);
}

/// Where the caret before char `char` of page `page` stands on screen.
fn caret_on_screen(h: &Harness, page: usize, char: usize) -> Rect {
    let noido_core::PageTextState::Known(text) = h.app.texts.get(page) else {
        panic!("page {page}'s text is not known");
    };
    let r = text.caret_rect(char).expect("a caret on the text");
    let top = screen_pos(h, page, r.x, r.y);
    let bottom = screen_pos(h, page, r.x, r.y + r.height);
    Rect::from_min_max(top, bottom)
}

/// Which note a test means: by its id, or by its place among the notes and
/// highlights there are now.
trait Which: Copy {
    fn card(self, h: &Harness) -> CardId;
}

impl PartialEq<AnnotationId> for CardId {
    fn eq(&self, id: &AnnotationId) -> bool {
        *self == CardId::Note(*id)
    }
}

impl Which for CardId {
    fn card(self, _: &Harness) -> CardId {
        self
    }
}

impl Which for AnnotationId {
    fn card(self, _: &Harness) -> CardId {
        self.into()
    }
}

impl Which for usize {
    fn card(self, h: &Harness) -> CardId {
        h.id(self).into()
    }
}

impl Harness {
    /// The id of the note or highlight at `place` among those there are now.
    fn id(&self, place: usize) -> AnnotationId {
        self.app.annotations.ids()[place]
    }
}

fn icon_of(h: &Harness, index: impl Which) -> Rect {
    let id = index.card(h);
    h.app
        .note_icons
        .iter()
        .find(|(i, _)| *i == id)
        .map(|(_, rect)| *rect)
        .expect("the note has an icon")
}

/// The notes whose cards are drawn, in order.
fn notes_drawn(h: &Harness) -> Vec<CardId> {
    let mut drawn: Vec<CardId> = cards_drawn(h).iter().map(|(i, _)| *i).collect();
    drawn.sort_unstable();
    drawn
}

fn hover(h: &mut Harness, at: egui::Pos2) {
    h.frames(1, vec![Event::PointerMoved(at)]);
}

/// Somewhere on the first page away from its text and notes.
fn away(h: &Harness) -> egui::Pos2 {
    screen_pos(h, 0, 400.0, 600.0)
}

fn controls_of(h: &Harness, index: impl Which) -> crate::notes::Controls {
    let id = index.card(h);
    h.app
        .cards
        .controls
        .iter()
        .find(|(i, _)| *i == id)
        .map(|(_, c)| *c)
        .expect("the card is drawn")
}

fn note_text(h: &Harness, index: impl Which) -> Option<String> {
    h.app
        .annotations
        .get(index.card(h).note()?)
        .and_then(|a| a.note.as_ref())
        .map(|n| n.text.clone())
}

/// Opens `index`'s card with a click on its icon.
fn open_card(h: &mut Harness, index: impl Which) {
    // Where it shows: the title bar can be over the rest.
    let view = h.app.last_scroll.unwrap().inner;
    let icon = icon_of(h, index).intersect(view);
    assert!(icon.is_positive(), "the icon is out of view");
    h.click(icon.center());
    h.frames(1, vec![]);
    let id = index.card(h).note().unwrap();
    assert!(h.app.cards.open.contains(&id), "not opened");
}

/// Clicks into `index`'s text field and types `text`.
fn type_in(h: &mut Harness, index: impl Which, text: &str) {
    let field = controls_of(h, index).text;
    h.click(field.center());
    h.frames(1, vec![]);
    h.typed(text);
    h.frames(1, vec![]);
}

/// The buttons and colours of `index`'s card.
fn buttons_of(h: &Harness, index: impl Which) -> Vec<Rect> {
    let c = controls_of(h, index);
    let auto = c.auto.map(|(rect, _)| rect);
    (c.swatches.into_iter().chain([c.delete, c.close]))
        .chain(auto)
        .collect()
}

/// Scrolls the pages by `by` points, the pointer away from any card.
fn scroll_by(h: &mut Harness, by: f32) {
    let at = away(h);
    h.frames(
        1,
        vec![
            Event::PointerMoved(at),
            wheel(
                egui::MouseWheelUnit::Point,
                -by,
                egui::MouseWheelSource::Trackpad,
            ),
        ],
    );
    h.frames(30, vec![]);
}

/// A point on `index`'s card header between the colours and Delete.
fn header_of(h: &Harness, index: impl Which) -> egui::Pos2 {
    let c = controls_of(h, index);
    let buttons = c.auto.map_or(c.delete.min.x, |(a, _)| a.min.x);
    pos2(
        (c.swatches[4].max.x + buttons) / 2.0,
        c.swatches[4].center().y,
    )
}

/// Whether a line was drawn with an end at `at`.
fn line_from(h: &Harness, at: egui::Pos2) -> bool {
    fn find(shape: &egui::Shape, at: egui::Pos2) -> bool {
        match shape {
            egui::Shape::LineSegment { points, .. } => points.iter().any(|p| p.distance(at) < 1.0),
            egui::Shape::Vec(shapes) => shapes.iter().any(|s| find(s, at)),
            _ => false,
        }
    }
    h.shapes.iter().any(|c| find(&c.shape, at))
}

/// Where `index`'s card is from its icon.
fn from_icon(h: &Harness, index: impl Which) -> Vec2 {
    controls_of(h, index).card.min - icon_of(h, index).min
}

/// Starts a note before "cat" with N, with nothing selected, and types
/// `text`. Its quote is there then.
fn begin_note_at_the_cat(h: &mut Harness, text: &str) {
    begin_note_unread(h, text);
    answered(h);
}

/// [`begin_note_at_the_cat`], not waiting for the quote.
fn begin_note_unread(h: &mut Harness, text: &str) {
    h.press(egui::Key::N, Modifiers::NONE);
    let at = screen_pos(h, 0, 95.0, 95.0);
    h.click(at);
    h.frames(1, vec![]);
    if !text.is_empty() {
        h.typed(text);
    }
    h.frames(1, vec![]);
    assert!(h.app.cards.draft_is(CardId::New));
}

fn drafted_at(h: &Harness) -> noido_core::Location {
    let draft = h.app.cards.draft.as_ref().expect("no draft");
    let crate::notes::DraftTarget::NewSpot(at) = draft.target else {
        panic!("{:?}", draft.target);
    };
    at
}

/// Has `card`'s field written in, D by D, a frame for each, and says that
/// none of them was a shortcut and that the card was always drawn.
#[track_caller]
fn keep_typing(h: &mut Harness, card: impl Which, presses: usize) {
    let id = card.card(h);
    for _ in 0..presses {
        let before = h.app.cards.draft.as_ref().unwrap().text.len();
        assert!(!d_is_a_shortcut(h), "D reached the shortcuts");
        let draft = h.app.cards.draft.as_ref().expect("the card closed");
        assert_eq!(draft.text.len(), before + 1, "a letter is lost");
        assert!(cards_drawn(h).iter().any(|(i, _)| *i == id), "not drawn");
    }
}

fn card_rect_of(h: &Harness, card: impl Which) -> Rect {
    controls_of(h, card).card
}

type Change = fn(&mut Harness);

fn primary(at: egui::Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

/// Numbers that a seed gives, the same ones each time.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % n as u64) as usize
    }

    fn between(&mut self, from: f32, to: f32) -> f32 {
        from + (to - from) * self.below(1000) as f32 / 999.0
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

/// The pages of the document in its `version`th version: the text of each
/// stays, moves down or is gone, and the last pages may be missing.
fn pages_of(dice: &mut Dice, version: usize) -> TextEngine {
    const WORDS: [&str; 5] = ["alpha", "beta", "gamma", "delta", "epsilon"];
    const SIZES: [(f32, f32); 5] = [
        (612.0, 792.0),
        (300.0, 300.0),
        (900.0, 1400.0),
        (612.0, 300.0),
        (612.0, 792.0),
    ];
    let count = if version == 0 { 5 } else { 3 + dice.below(3) };
    let mut pages: Vec<Vec<String>> = Vec::new();
    for word in &WORDS[..count] {
        let mut lines = Vec::new();
        let above = if version == 0 { 0 } else { dice.below(3) * 4 };
        for line in 0..above {
            lines.push(format!("{word} more {line} of version {version}"));
        }
        if version == 0 || !dice.one_in(4) {
            lines.push(format!("the {word} sat on the mat"));
            lines.push(format!("and the {word} slept"));
        }
        lines.push(format!("{word} ends"));
        pages.push(lines);
    }
    let pages: Vec<Vec<&str>> = pages
        .iter()
        .map(|lines| lines.iter().map(String::as_str).collect())
        .collect();
    let pages: Vec<&[&str]> = pages.iter().map(Vec::as_slice).collect();
    let sizes = SIZES[..count].iter();
    let sizes = sizes.map(|&(width, height)| Size { width, height });
    TextEngine::new(&pages).with_sizes(sizes.collect())
}

fn press_note(h: &mut Harness) {
    let note = h.app.select.note_rect.expect("the bar offers Note");
    h.click(note.center());
    h.frames(1, vec![]);
}

fn focused_on(h: &Harness, index: impl Which) -> bool {
    let field = crate::notes::field_id(index.card(h));
    h.ctx.memory(|m| m.has_focus(field))
}

/// Types `text` into the focused field and clicks away to end writing.
fn write_and_leave(h: &mut Harness, text: &str) {
    h.typed(text);
    h.frames(1, vec![]);
    let at = away(h);
    h.click(at);
    h.frames(1, vec![]);
}

/// A harness on one page with no text, its text known.
fn textless() -> Harness {
    let engine = TextEngine::new(&[&[]]);
    let mut h = searching(&engine);
    h.until(|h| matches!(h.app.texts.get(0), noido_core::PageTextState::Known(_)));
    h
}

/// Turns Show notes on, as Shift+N would without saving it.
fn showing(h: &mut Harness) {
    h.app.settings.show_notes = true;
    h.frames(2, vec![]);
}

/// The cards drawn last frame, by note.
fn cards_drawn(h: &Harness) -> Vec<(CardId, Rect)> {
    h.app
        .cards
        .controls
        .iter()
        .map(|(i, c)| (*i, c.card))
        .collect()
}

/// Page `page`'s rectangle on screen.
fn page_on_screen(h: &Harness, page: usize) -> Rect {
    let size = h.app.view.layout().page_size(page).unwrap();
    Rect::from_min_max(
        screen_pos(h, page, 0.0, 0.0),
        screen_pos(h, page, size.width, size.height),
    )
}

/// Three notes on page 0's first line, in a window `size` wide, fitted
/// by `fit` (`W` or `F`).
fn three_notes(size: Vec2, fit: egui::Key) -> Harness {
    let (mut h, _) = selecting();
    h.size = size;
    h.press(fit, Modifiers::NONE);
    h.frames(2, vec![]);
    for (char, text) in [(2, "one"), (5, "two"), (7, "three")] {
        add_spot(&mut h, 0, char, text);
    }
    h
}

/// One wheel step down, with the pointer at `at`.
fn wheel_at(h: &mut Harness, at: egui::Pos2) {
    hover(h, at);
    let step = wheel(
        egui::MouseWheelUnit::Line,
        -1.0,
        egui::MouseWheelSource::Wheel,
    );
    h.frames(10, vec![step]);
}

/// The interface's text at `size` points: 11 is what the test theme
/// gives on macOS, 14.67 what it gives on Linux.
fn text_size(h: &mut Harness, size: f32) {
    h.ctx.all_styles_mut(|style| {
        for text in [egui::TextStyle::Button, egui::TextStyle::Body] {
            style
                .text_styles
                .insert(text, egui::FontId::proportional(size));
        }
    });
    h.frames(2, vec![]);
}

/// Whether `index`'s card was drawn in a margin beside the first page.
fn in_the_margin(h: &Harness, index: impl Which) -> bool {
    let page = page_on_screen(h, 0);
    let card = controls_of(h, index).card;
    card.min.x >= page.max.x || card.max.x <= page.min.x
}

/// "the cat" three characters on, and five more in the version after it.
/// The first is given with its gate shut.
fn two_versions() -> (TextEngine, TextEngine) {
    let first = TextEngine::new(&[&["so the cat sat", "on the mat"], &["a dog"]]).gated();
    let second = TextEngine::new(&[&["and so the cat sat", "on the mat"], &["a dog"]]);
    (first, second)
}

/// Has both versions come, with `between` while the first is unread.
fn change_twice(h: &mut Harness, between: impl FnOnce(&mut Harness)) {
    let (first, second) = two_versions();
    h.reload(Arc::new(first.clone()), recompiled_key());
    h.frames(2, vec![]);
    between(h);
    h.reload(Arc::new(second), new_version());
    first.open_gate();
    h.until(|h| h.app.anchoring.sent.is_none());
    h.until(|h| matches!(h.app.texts.get(0), PageTextState::Known(_)));
    h.frames(5, vec![]);
}

/// Clicks at the end of `index`'s text and takes one character away.
fn backspace_in(h: &mut Harness, index: impl Which) {
    let field = controls_of(h, index).text;
    h.click(field.right_center() - vec2(4.0, 0.0));
    h.frames(1, vec![]);
    h.press(egui::Key::End, Modifiers::NONE);
    h.press(egui::Key::Backspace, Modifiers::NONE);
    h.frames(1, vec![]);
}

use egui::accesskit::{Action as Request, Node, NodeId, Toggled};

impl Harness {
    /// The nodes a screen reader is given, in a frame of their own.
    fn nodes(&mut self) -> Vec<(NodeId, Node)> {
        self.ctx.enable_accesskit();
        self.frames(1, vec![]);
        self.tree.take().expect("no accessibility tree").nodes
    }

    /// The one node with `role` that is called `name`.
    fn node(&mut self, role: egui::Role, name: &str) -> Node {
        let nodes = self.nodes();
        let mut found = nodes
            .iter()
            .filter(|(_, n)| n.role() == role && spoken(&nodes, n) == name);
        let Some((_, node)) = found.next() else {
            let names: Vec<_> = nodes.iter().map(|(_, n)| spoken(&nodes, n)).collect();
            panic!("no {role:?} {name:?} in {names:?}");
        };
        assert!(found.next().is_none(), "more than one {role:?} {name:?}");
        node.clone()
    }

    /// Whether the toggle, or one of a set, called `name` is on.
    fn is_on(&mut self, role: egui::Role, name: &str) -> bool {
        match self.node(role, name).toggled() {
            Some(Toggled::True) => true,
            Some(Toggled::False) => false,
            other => panic!("{name:?} says neither on nor off: {other:?}"),
        }
    }
}

/// What `node` is called: its own name, or the text of what labels it.
fn spoken(nodes: &[(NodeId, Node)], node: &Node) -> String {
    // Plain text is its own name.
    let own = |node: &Node| match node.role() {
        egui::Role::Label => node.value().map(str::to_owned),
        _ => node.label().map(str::to_owned),
    };
    own(node).unwrap_or_else(|| {
        let labels = node.labelled_by().iter();
        labels
            .filter_map(|id| own(&nodes.iter().find(|(other, _)| other == id)?.1))
            .collect::<Vec<_>>()
            .join(" ")
    })
}

/// The controls among `nodes`. All but the scroll bars: those are
/// egui's own, with a role that says what they are and no name.
fn controls(nodes: &[(NodeId, Node)]) -> Vec<&Node> {
    nodes
        .iter()
        .map(|(_, n)| n)
        .filter(|n| n.supports_action(Request::Click) || n.supports_action(Request::Focus))
        .filter(|n| n.role() != egui::Role::ScrollBar)
        .collect()
}

/// The names of the radio buttons in the radio group called `name`,
/// with whether each is chosen.
fn choices(h: &mut Harness, name: &str) -> Vec<(String, Option<Toggled>)> {
    fn collect<'a>(nodes: &'a [(NodeId, Node)], node: &Node, out: &mut Vec<&'a Node>) {
        for (_, child) in nodes.iter().filter(|(id, _)| node.children().contains(id)) {
            if child.role() == egui::Role::RadioButton {
                out.push(child);
            }
            collect(nodes, child, out);
        }
    }
    let group = h.node(egui::Role::RadioGroup, name);
    let nodes = h.nodes();
    let mut found = Vec::new();
    collect(&nodes, &group, &mut found);
    let mut choices: Vec<_> = found
        .into_iter()
        .map(|n| (spoken(&nodes, n), n.toggled()))
        .collect();
    choices.sort_by(|(a, _), (b, _)| a.cmp(b));
    choices
}
