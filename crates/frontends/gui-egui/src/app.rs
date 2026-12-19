use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::scroll_area::{DragScroll, ScrollSource};
use eframe::egui::{self, Color32, Rect, ScrollArea, Sense, Stroke, Vec2, pos2, vec2};
use noido_core::{
    Action, Annotation, Annotations, Defaults, Direction, DragKind, HighlightColour, History, Keep,
    Key, KeyPress, Keymap, PageRect, PageTextState, Pins, RenderTracker, SidebarState, Spot,
    THUMBNAIL_BUDGET, Target, View, ViewMode, ViewState, drag_kind, fit_page, page_point,
    render_bytes, render_scale, render_side_limit, window_keep, window_order,
};
use noido_render::{DocumentInfo, RenderRequest, Renderer, TextSearcher, Thumbnailer};
use noido_settings::{LoadError, Settings, SettingsFile};
use noido_state::{DocState, Frame, Pagelet, Slot, Store};

use crate::frame;
use crate::image::{Fades, PageImage, paint_failure, paint_page};
use crate::info;
use crate::instance::Activation;
use crate::links::{FLASH_SECONDS, Links, Named};
use crate::notes;
use crate::open;
use crate::search::{self, Search};
use crate::select;
use crate::settings;
use crate::shrink::{self, Shrink};
use crate::sidebar::{self, SidebarView};
use crate::texts::Texts;
use crate::titlebar::{self, TITLE_BAR_HEIGHT};
use crate::watch::{Reload, Watcher};

/// Spreads (pages in single mode) rendered at full resolution around the
/// current one, after the visible ones: the current spread, then six ahead
/// and three behind in the direction of travel (see [`window_order`]).
const PREFETCH_BUDGET: usize = 10;
/// Spreads on each side of the current one whose full renders are kept, as
/// far as [`PAGE_TEXTURE_BUDGET`] allows.
const KEEP: usize = 8;
/// The fewest spreads kept whatever the budget: the one on screen and the two
/// beside it, since a turn can go either way. A floor, not a promise: at a
/// zoom where a page is 124 MB the three of them are over the budget, and the
/// budget caps only what is kept beyond them.
const KEEP_MIN_SPREADS: usize = 1;
/// The shortest frame to credit, in seconds: egui 0.37 integrations leave
/// `predicted_dt` at 1/60, and a 120 Hz display is not a reason to keep a
/// hundred megabytes more.
const DEFAULT_FRAME_SECONDS: f32 = 1.0 / 60.0;
/// How many bytes of page renders are kept around the reader. A page costs its
/// size at the display scale, so a window's worth is 14-18 MB a page at a
/// default window and 41-51 MB at 1512 wide with a Retina backing store.
const PAGE_TEXTURE_BUDGET: u64 = 256 * 1024 * 1024;
/// How many places on each side of the history are kept rendered: the next
/// Back and the next Forward target.
const HISTORY_KEEP: usize = 1;
/// Trackpad scroll distance, in UI points, that flips one page in paged mode
/// (about one mouse wheel step).
const TRACKPAD_FLIP_DISTANCE: f32 = 125.0;
/// Offset difference, in UI points, below which egui's scroll position is left alone.
const OFFSET_EPSILON: f32 = 0.5;

/// Seconds the view must stay unchanged before its state is saved.
const SAVE_DELAY: f64 = 2.0;
/// The outline around the link under the pointer, in points.
const LINK_OUTLINE_WIDTH: f32 = 1.5;
/// The outline flashed at a link's target, in points.
const FLASH_OUTLINE_WIDTH: f32 = 2.5;
/// How strongly selected text is tinted with the selection colour.
const SELECTION_OPACITY: f32 = 0.35;
/// The gap between the selection's end and its bar, in points.
const SELECTION_BAR_GAP: f32 = 8.0;
/// How tall the selection's bar is laid out to be, with its frame's margins;
/// it measures a little more.
const SELECTION_BAR_HEIGHT: f32 = 48.0;
/// The bar's size before it has been drawn and measured.
const SELECTION_BAR_ESTIMATE: Vec2 = vec2(355.0, 50.0);
/// Space inside the pagelet's frame, in points.
const PAGELET_PADDING: f32 = 6.0;
/// The pagelet's width and height as fractions of the page view when it
/// first opens.
const PAGELET_WIDTH_SHARE: f32 = 0.8;
const PAGELET_HEIGHT_SHARE: f32 = 0.6;
/// The smallest the pagelet gets.
const PAGELET_MIN: Vec2 = vec2(160.0, 200.0);
/// Side of the pagelet's close chip, in points.
const PAGELET_CLOSE: f32 = 20.0;
/// Side of the pagelet's resize grip, in points.
const PAGELET_GRIP: f32 = 16.0;
/// How long the pagelet takes to fade to half, in seconds.
const PAGELET_FADE: f32 = 0.12;

/// The pagelet: a pinned page floating over the pages.
struct PinPreview {
    page: usize,
    /// The panel's rect, in screen points.
    rect: Rect,
    /// The page's rect inside the panel, as last drawn.
    page_rect: Rect,
    /// The page's size: the panel keeps the page's aspect.
    page_size: Vec2,
    /// How opaque it is drawn: 1 on the pointer, 0.5 off it.
    opacity: f32,
    /// Whether a resize handle is being dragged.
    resizing: bool,
}

/// What egui's scroll area reported at the end of the last frame.
#[derive(Clone, Copy)]
struct ScrollState {
    /// The scroll area's id.
    id: egui::Id,
    /// The visible area, in screen coordinates.
    inner: Rect,
    offset: Vec2,
}

/// Documents that arrive while the app runs, from outside its windows (on
/// macOS, Finder's opens, including those that started the app), for the
/// shell to open. Tests use fakes.
pub struct Incoming {
    /// Drains what has arrived: links or paths, in arrival order.
    pub take: Box<dyn FnMut() -> Vec<std::ffi::OsString> + Send>,
}

/// The speed, in points a second, below which a scroll area counts as
/// still, though egui still moves it: a press there is a plain click,
/// not one that stops a glide. egui's glide decays by e every half
/// second and ends at 1 pt/s, so it creeps on for about 1.5 s more under
/// this: at 20 pt/s it has 10 points left to go and moves a third of a
/// point a frame at 60 Hz, which reads as still. A first guess, to tune
/// by hand.
pub(crate) const GLIDE_CUTOFF: f32 = 20.0;

/// How the scroll area `id` stands to a glide: whether egui keeps a
/// speed for it at all, and whether it glides fast enough that a press on
/// it only stops it (see [`GLIDE_CUTOFF`]). Called once a frame for each
/// area, before it is shown.
///
/// An axis whose offset didn't change since the last call doesn't count
/// towards the glide: with overlay scroll bars, egui keeps the speed of a
/// fling along an axis with nothing to scroll, such as across pages that
/// fit the width, though nothing moves until it decays.
pub(crate) fn glide_of(ctx: &egui::Context, id: Option<egui::Id>) -> (bool, bool) {
    let Some(id) = id else { return (false, false) };
    let Some(state) = egui::scroll_area::State::load(ctx, id) else {
        return (false, false);
    };
    let offset = state.unclamped_offset();
    let key = id.with("noido glide offset");
    let last = ctx.data_mut(|d| {
        let last = d.get_temp::<Vec2>(key);
        d.insert_temp(key, offset);
        last
    });
    let velocity = state.velocity();
    let moved = |d: usize| last.is_none_or(|last| last[d] != offset[d]);
    let speed = vec2(
        if moved(0) { velocity.x } else { 0.0 },
        if moved(1) { velocity.y } else { 0.0 },
    )
    .length();
    (velocity != Vec2::ZERO, speed >= GLIDE_CUTOFF)
}

/// Asking the text thread to find the highlights again, and what is
/// owed from it.
#[derive(Default)]
struct Anchoring {
    /// The list last sent; an answer to any other is out of date.
    sent: Option<Vec<Annotation>>,
    /// Whether the request under way lets highlights without a quote take
    /// one.
    fill: bool,
    /// Whether it lets moved highlights be searched for in the document.
    relocate: bool,
}

pub struct NoidoApp {
    renderer: Renderer,
    /// How the reader turns pages, shared with every thread's document.
    transforms: noido_render::Transforms,
    /// Each page as the engine has it: unturned and unscaled.
    engine_sizes: Vec<noido_engine::Size>,
    /// The transforms the document opened with, fitted, until the shared
    /// ones take them in [`NoidoApp::with_transforms`].
    opened_with: Option<noido_core::PageTransforms>,
    view: View,
    tracker: RenderTracker,
    textures: HashMap<usize, PageImage>,
    /// How many bytes of page renders to keep; [`PAGE_TEXTURE_BUDGET`] unless a
    /// test says otherwise.
    texture_budget: u64,
    /// What a page costs a megapixel of render, when a test says so: see
    /// [`App::render_cost_per_megapixel`].
    #[cfg(test)]
    render_cost: Option<f32>,
    /// Full renders fading in over their thumbnails.
    fades: Fades,
    keymap: Keymap,
    last_scroll: Option<ScrollState>,
    /// When egui last moved the pages itself (wheel, flick, drag, bar),
    /// in egui's time, rather than noido setting where they are.
    pages_scrolled_at: Option<f64>,
    /// Trackpad distance scrolled towards the next flip, positive downwards.
    flip_distance: f32,
    persistence: Option<Persistence>,
    /// Where the window was, as last seen; `None` until it has one.
    frame: Option<Frame>,
    /// Whether a restored maximized window still has to be maximized on
    /// the first pass it shows.
    maximized_pending: bool,
    /// Where Back and Forward go.
    history: History,
    /// Where each page's characters sit in the document's parts.
    locations: noido_engine::LocationMap,
    /// The settings the text was laid out under: the key of its anchors.
    layout_key: Option<String>,
    /// The document's highlights.
    annotations: Annotations,
    /// The pages the reader pinned.
    pins: Pins,
    /// The pagelet, while it is open.
    pin_preview: Option<PinPreview>,
    /// Where the preview pagelet was, kept while it is closed.
    pagelet: Option<Pagelet>,
    /// A pagelet to open once the view has a rect, restored with the
    /// document.
    pending_pagelet: Option<usize>,
    /// A link clicked in the pagelet, followed at the start of the next
    /// frame so the view's scroll takes the jump.
    clicked_target: Option<noido_engine::LinkTarget>,
    /// The page a right-click on the pages opened the turn menu for.
    menu_page: Option<usize>,
    /// Pages to turn, and how, in order: turned at the start of the next
    /// frame, after egui's scrolling is taken in, which would undo the
    /// view keeping its place.
    pending_rotations: Vec<(usize, noido_core::Rotation)>,
    /// A view mode chosen from a menu, applied at the start of the next
    /// frame for the same reason: the scrolling egui reports for the frame
    /// it was chosen in belongs to the old arrangement.
    pending_view_mode: Option<ViewMode>,
    /// A hit was jumped to since the reader last moved: later hits, of this
    /// search or a new one, add no history entry.
    searched_away: bool,
    thumbnails: Option<Thumbnails>,
    /// The page at the window centre.
    focus: Option<usize>,
    /// The direction the focus last moved in.
    direction: Direction,
    sidebar: SidebarState,
    /// The sidebar's thumbnails.
    sidebar_view: SidebarView,
    /// A page clicked in the sidebar: it stays the current page until the
    /// reader moves the page view, since the page at the centre may be
    /// another one (short pages, the last pages).
    chosen: Option<usize>,
    /// The outline entry clicked, while `chosen` stands.
    clicked_entry: Option<usize>,
    /// The page at the middle of the sidebar after the reader scrolled it;
    /// the low-res thumbnails follow it until the current page changes.
    browse: Option<usize>,
    /// The scroll offset noido gave egui last frame, and the page view's
    /// size the frame before: a different offset at the same size means
    /// the reader scrolled.
    told: Option<(Vec2, Vec2)>,
    /// The document's file name, shown in the title bar.
    name: String,
    /// The search field's text.
    search: String,
    /// Mod+F was pressed: the search field takes focus next frame.
    search_focus_requested: bool,
    /// Enter in the search field opened the sidebar, so Esc closes it again.
    sidebar_opened_by_search: bool,
    /// The text thread, and the current query's hits.
    search_state: Search,
    /// The text thread's work on finding the highlights again.
    anchoring: Anchoring,
    /// Where the title bar's parts were drawn last frame.
    bar: titlebar::Rects,
    /// Esc is down, by noido's count; see `fresh_escape`.
    escape_down: bool,
    /// Whether the window was fullscreen when `escape_down` was last
    /// looked at.
    escape_fullscreen: Option<bool>,
    /// Whether the window had the desktop's focus last pass; see
    /// `reread_settings_on_focus`.
    window_focused: bool,
    /// Whether this run holds a settings change the file lacks, a save
    /// having failed: coming back to the window doesn't reread over it.
    settings_unsaved: bool,
    /// Brings new versions of the document when its file changes.
    watcher: Option<Watcher>,
    /// Re-reads the OS theme while the app runs.
    theme_live: Option<crate::theme::Live>,
    /// Set when a later launch on the same file asks the window forward.
    activation: Option<Activation>,
    /// The document's canonical path, for links to it.
    link_path: Option<std::path::PathBuf>,
    /// Where a link asked to go, and whether to leave the place shown for
    /// Back first; taken at the start of the next frame.
    arrival: Option<(Target, bool)>,
    /// Whether to leave the place shown for Back when the named place
    /// asked for is found.
    named_leaves: bool,
    /// Where the reader was before a reload to fewer pages moved them, and
    /// where that left them: a version cut short mid-write mustn't cost
    /// them their place, so the next reload returns there unless they moved.
    clamped: Option<(ViewState, ViewState)>,
    settings: Settings,
    /// Where settings changes are saved; `None` without a config directory.
    settings_file: Option<SettingsFile>,
    /// The settings page, while it is open.
    settings_page: Option<settings::Page>,
    /// The document's file, for the info page; `None` in tests without one.
    source: Option<info::Source>,
    /// The document info page, while it is open.
    info_page: Option<info::Page>,
    /// Actions asked of the window from outside it (the native menu),
    /// carried out in its next frame.
    queued: Vec<Action>,
    /// The pages' links.
    links: Links,
    /// The pages' text, for selecting.
    texts: Texts,
    /// The text selection and the select tool.
    select: select::State,
    /// The link under the pointer this frame.
    hovered_link: Option<noido_engine::Link>,
    /// The link clicked last frame, followed at the start of the next:
    /// the view takes egui's offset first.
    clicked_link: Option<noido_engine::Link>,
    /// The last primary press came while a menu was open: the click it
    /// ends closes the menu and follows no link. Taken at the start of
    /// the frame, before any popup is shown: a popup that sees the press
    /// and the release in one frame closes before the pages are drawn.
    press_in_menu: bool,
    /// Whether the last press on the pages landed while they glided: it
    /// stops the glide and clicks nothing.
    press_stopped_glide: bool,
    /// Whether the clicks counting toward a double or triple click began
    /// with one that stopped a glide: that one counts for none.
    clicks_after_glide: bool,
    /// The note icons drawn this frame, in drawing order, with the index
    /// of their note: what a press on the pages hits first.
    note_icons: Vec<(usize, Rect)>,
    /// The page of each of `note_icons`, in the same order.
    note_icon_pages: Vec<usize>,
    /// The pages drawn this frame, on screen, and whether each is the left
    /// page of a spread: where notes' cards go round.
    drawn_pages: Vec<(usize, Rect, bool)>,
    /// The content's horizontal extent on screen this frame: the
    /// document's width, which cards on a page stay within.
    content_x: (f32, f32),
    /// Add note was asked for: the next click on a page's text places one.
    placing_note: bool,
    /// The pass Add note was asked in: a click in it (on the menu entry)
    /// isn't one off the pages.
    placing_from: u64,
    /// The colour last picked in the bar: what a highlight made by its
    /// Note button takes.
    last_colour: HighlightColour,
    /// Where on its page the page menu was opened.
    menu_point: Option<noido_core::DocPoint>,
    /// The note cards: peeked, open, and the text being written.
    cards: notes::Cards,
    /// Picks a PDF when asked, in the desktop's own dialog, handing it to
    /// [`NoidoApp::open`] with the window as the dialog's parent and the
    /// open document's directory as the dialog's starting point: the real
    /// dialog never blocks, so the window keeps painting while it is up.
    /// Fakes in tests.
    pick: open::Pick,
    /// Opens a picked document in a new window; `Arc` so the picker's
    /// thread can call it. Fakes in tests.
    open: open::OnPicked,
    /// Shows a file's folder in the desktop's file manager, as the info
    /// page asks. Fakes in tests.
    show_folder: open::ShowFolder,
    /// The old view's edge after PageUp/PageDown and when its flash
    /// started: `None` while the key is still held.
    screen_edge: Option<(noido_core::DocPoint, Option<f64>)>,
    /// Whether PageUp or PageDown repeated while held: no flash then.
    page_key_repeated: bool,
    /// Where to ask the shell to open and quit, when there is one.
    requests: Option<crate::shell::Requests>,
    /// The recently opened files, newest first, as the menu offers them.
    recent: Vec<PathBuf>,
    /// The desktop's own recent list, where this window notes what it opens
    /// and what it forgets; none for a window without one.
    desktop_recents: Option<crate::desktop_recents::Recents>,
    /// A window size asked for by fitting the window to the page, and the
    /// corrections left, until the window has it.
    shrink: Option<Shrink>,
}

/// Low-res images shown for pages whose full render hasn't arrived.
struct Thumbnails {
    thumbnailer: Thumbnailer,
    textures: HashMap<usize, PageImage>,
    /// The page the thumbnailer was last pointed at.
    sent: Option<usize>,
}

/// Saves the state of the open document.
struct Persistence {
    store: Store,
    slot: Slot,
    saved: Option<DocState>,
    /// A state not saved yet, and the time it was first seen.
    changed: Option<(DocState, f64)>,
    /// Whether a failed save was already reported.
    warned: bool,
}

impl Persistence {
    /// Saves `state` once it has been unchanged for [`SAVE_DELAY`] at `now`;
    /// otherwise returns how long until then. The store writes on a thread
    /// of its own: while a write is under way the delay is reported too, so
    /// the app wakes to hear whether it failed. A failed one is saved again
    /// once the state has settled again: nothing else would wake the app.
    fn update(&mut self, state: DocState, now: f64) -> Option<f64> {
        if self.store.take_failure(&self.slot) {
            // Not on disk after all.
            self.saved = None;
        }
        if self.saved.as_ref() == Some(&state) {
            self.changed = None;
            return self.store.pending(&self.slot).then_some(SAVE_DELAY);
        }
        let since = match &self.changed {
            Some((changed, since)) if *changed == state => *since,
            _ => {
                self.changed = Some((state.clone(), now));
                now
            }
        };
        let left = SAVE_DELAY - (now - since);
        if left > 0.0 {
            return Some(left);
        }
        // Either way the app wakes again: to hear how the write went, or
        // to try again.
        let _ = self.save(state);
        Some(SAVE_DELAY)
    }

    /// Queues `state` for writing, and says whether it was queued.
    fn save(&mut self, state: DocState) -> bool {
        match self.store.save(&self.slot, &state) {
            Ok(()) => {
                self.saved = Some(state);
                self.changed = None;
                true
            }
            Err(e) => {
                if !self.warned {
                    eprintln!("noido: cannot save view state: {e}");
                    self.warned = true;
                }
                // Not left marked saved, so the state is written once it has
                // settled again; with the clock started again it is not tried
                // every frame.
                self.changed = None;
                false
            }
        }
    }
}

impl NoidoApp {
    pub fn new(renderer: Renderer, info: DocumentInfo) -> Self {
        let page_count = info.page_sizes.len();
        Self {
            renderer,
            transforms: noido_render::Transforms::default(),
            engine_sizes: info.engine_sizes,
            opened_with: Some(info.transforms),
            view: View::new(info.page_sizes),
            tracker: RenderTracker::new(page_count),
            textures: HashMap::new(),
            texture_budget: PAGE_TEXTURE_BUDGET,
            #[cfg(test)]
            render_cost: None,
            fades: Fades::default(),
            keymap: Keymap::native(),
            last_scroll: None,
            pages_scrolled_at: None,
            flip_distance: 0.0,
            persistence: None,
            frame: None,
            maximized_pending: false,
            history: History::default(),
            locations: info.locations,
            layout_key: info.layout_key,
            annotations: Annotations::default(),
            pins: Pins::default(),
            pagelet: None,
            pending_pagelet: None,
            clicked_target: None,
            menu_page: None,
            pending_rotations: Vec::new(),
            pending_view_mode: None,
            pin_preview: None,
            searched_away: false,
            thumbnails: None,
            focus: None,
            direction: Direction::Forward,
            sidebar: SidebarState::default(),
            sidebar_view: SidebarView::new(page_count),
            chosen: None,
            clicked_entry: None,
            browse: None,
            told: None,
            search_focus_requested: false,
            name: String::new(),
            search: String::new(),
            sidebar_opened_by_search: false,
            search_state: Search::new(),
            anchoring: Anchoring::default(),
            bar: titlebar::Rects::default(),
            escape_down: false,
            escape_fullscreen: None,
            window_focused: true,
            settings_unsaved: false,
            watcher: None,
            theme_live: None,
            activation: None,
            link_path: None,
            arrival: None,
            named_leaves: false,
            clamped: None,
            settings: Settings::default(),
            settings_file: None,
            settings_page: None,
            source: None,
            info_page: None,
            queued: Vec::new(),
            links: Links::new(page_count),
            texts: Texts::new(page_count),
            select: select::State::default(),
            hovered_link: None,
            clicked_link: None,
            press_in_menu: false,
            press_stopped_glide: false,
            clicks_after_glide: false,
            note_icons: Vec::new(),
            note_icon_pages: Vec::new(),
            drawn_pages: Vec::new(),
            content_x: (0.0, 0.0),
            placing_note: false,
            placing_from: 0,
            last_colour: HighlightColour::Yellow,
            menu_point: None,
            cards: notes::Cards::default(),
            pick: Box::new(open::pick_document),
            requests: None,
            open: Arc::new(open::open),
            show_folder: Arc::new(open::show_folder),
            screen_edge: None,
            page_key_repeated: false,
            recent: Vec::new(),
            desktop_recents: None,
            shrink: None,
        }
    }

    /// Shows `name` in the title bar.
    pub fn with_name(mut self, name: String) -> Self {
        self.name = name;
        self
    }

    /// The document's file name, as the title bar shows it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Arrives at `target` once the window shows: a link's page or place.
    /// Back returns to the remembered place, if there is one: call after
    /// [`NoidoApp::with_persistence`].
    pub fn opening_at(mut self, target: Option<Target>) -> Self {
        let remembered = self.persistence.as_ref().is_some_and(|p| p.saved.is_some());
        self.arrival = target.map(|target| (target, remembered));
        self
    }

    /// Links copied from the window point at `canonical`.
    pub fn with_link_path(mut self, canonical: std::path::PathBuf) -> Self {
        self.link_path = Some(canonical);
        self
    }

    /// Shows pages with `transforms`, the ones its threads were started
    /// with. Writes the opened document's fit into them, so it must be
    /// called before anything is asked of the threads.
    pub fn with_transforms(mut self, transforms: noido_render::Transforms) -> Self {
        // Opening leaves the shared transforms alone; they take the fit
        // here, before any thread is asked for anything.
        if let Some(opened_with) = self.opened_with.take() {
            transforms.replace(opened_with);
        }
        self.transforms = transforms;
        self
    }

    /// The engine the info page opens the file with.
    #[cfg(test)]
    pub(crate) fn source_engine(&self) -> Option<Arc<dyn noido_engine::PdfEngine>> {
        self.source.as_ref().map(|source| source.engine.clone())
    }

    /// Reads the document's info from `source` when asked.
    pub fn with_source(mut self, source: info::Source) -> Self {
        self.source = Some(source);
        self
    }

    /// Renders the sidebar's visible thumbnails sharp with `renderer`.
    pub fn with_sidebar_renderer(mut self, renderer: Renderer) -> Self {
        self.sidebar_view = self.sidebar_view.with_renderer(renderer);
        self
    }

    /// Searches the document's text with `searcher`.
    pub fn with_searcher(mut self, searcher: TextSearcher) -> Self {
        self.search_state.set_searcher(searcher);
        self.anchor_opened();
        self
    }

    /// Reads the pages' links with `linker`.
    pub fn with_linker(mut self, linker: noido_render::Linker) -> Self {
        let page_count = self.view.layout().page_count();
        self.links.set_linker(linker, page_count);
        self
    }

    /// Shows thumbnails from `thumbnailer` until pages render.
    pub fn with_thumbnails(mut self, thumbnailer: Thumbnailer) -> Self {
        self.thumbnails = Some(Thumbnails {
            thumbnailer,
            textures: HashMap::new(),
            sent: None,
        });
        self
    }

    /// Follows the page at the window centre and the direction it moves in.
    fn update_focus(&mut self) {
        let Some(page) = self.current_page() else {
            return;
        };
        if let Some(old) = self.focus
            && old != page
        {
            self.browse = None;
            self.direction = if page > old {
                Direction::Forward
            } else {
                Direction::Backward
            };
        }
        self.focus = Some(page);
    }

    /// Points the thumbnailer at the current page and takes in its thumbnails.
    fn update_thumbnails(&mut self, ctx: &egui::Context) {
        let Some(thumbnails) = &mut self.thumbnails else {
            return;
        };
        let page_count = self.view.layout().page_count();
        if let Some(page) = self.browse.or(self.focus)
            && thumbnails.sent != Some(page)
        {
            thumbnails.sent = Some(page);
            thumbnails.thumbnailer.set_focus(page, self.direction);
            let keep = window_keep(page_count, page, THUMBNAIL_BUDGET);
            thumbnails.textures.retain(|page, _| keep.contains(page));
        }
        let keep = window_keep(page_count, thumbnails.sent.unwrap_or(0), THUMBNAIL_BUDGET);
        while let Some(thumbnail) = thumbnails.thumbnailer.try_recv() {
            // Made before the page last turned.
            if thumbnail.transform != self.transforms.get(thumbnail.page) {
                continue;
            }
            match thumbnail.result {
                Ok(image) if keep.contains(&thumbnail.page) => {
                    let name = format!("thumbnail-{}", thumbnail.page);
                    let image = crate::image::soften(&image);
                    let texture = PageImage::load(ctx, name, noido_render::color_image(image));
                    thumbnails.textures.insert(thumbnail.page, texture);
                }
                Ok(_) => {}
                // A failed thumbnail leaves the page white, not showing an
                // earlier version; its full render reports errors.
                Err(_) => {
                    thumbnails.textures.remove(&thumbnail.page);
                }
            }
        }
    }

    /// Makes `page` the current page, as after a jump: it stands until the
    /// reader moves the page view. Any outline entry clicked is forgotten.
    fn choose_page(&mut self, page: usize) {
        self.chosen = Some(page);
        self.clicked_entry = None;
    }

    /// The outline entry the reader is in: the one just clicked while its
    /// page stands, else the one at the reader's position.
    fn current_entry(&self) -> Option<usize> {
        let tree = self.links.outline.as_ref()?;
        if self.chosen.is_some()
            && let Some(entry) = self.clicked_entry
        {
            return Some(entry);
        }
        tree.current(self.view.reading_point(self.chosen)?)
    }

    /// The page the reader is at: the one clicked in the sidebar, else the
    /// page at the centre of the page view.
    fn current_page(&self) -> Option<usize> {
        self.chosen.or_else(|| self.view.centre_page())
    }

    /// The pages shown as current in the sidebar: the current page, or in
    /// dual mode its spread.
    fn highlighted(&self) -> std::ops::Range<usize> {
        let Some(page) = self.current_page() else {
            return 0..0;
        };
        let layout = self.view.layout();
        if self.view.dual() {
            layout.spread_pages(layout.spread_of(page))
        } else {
            page..page + 1
        }
    }

    /// The reader moved the page view: its centre is the current page again.
    fn reader_moved(&mut self) {
        // A named place found later would pull the reader away.
        self.links.cancel_named();
        self.chosen = None;
        self.clicked_entry = None;
        self.search_state.reader_moved();
        self.searched_away = false;
    }

    /// Puts a link to the page the title bar shows on the clipboard: bare,
    /// or as a Markdown link labelled with the document's name.
    fn copy_link(&self, ctx: &egui::Context, markdown: bool) {
        if let Some(page) = self.view.centre_page() {
            self.copy_page_link(ctx, page, markdown);
        }
    }

    /// Copies the link to `page`, as a plain noido link or a Markdown one.
    fn copy_page_link(&self, ctx: &egui::Context, page: usize, markdown: bool) {
        let Some(path) = &self.link_path else {
            return;
        };
        let link = if markdown {
            noido_core::markdown_page_link(path, &self.name, page)
        } else {
            noido_core::page_link(path, page)
        };
        if let Some(link) = link {
            ctx.copy_text(link);
        }
    }

    /// Remembers the current place before a jump, for Back.
    fn leave_here(&mut self) {
        self.links.cancel_named();
        self.drop_flashes();
        if let Some(here) = self.here() {
            self.history.leave(here);
        }
    }

    /// Forgets the screen edge and the link flash, showing or to come:
    /// after a jump or a reload they would mark a place left behind.
    fn drop_flashes(&mut self) {
        self.screen_edge = None;
        self.links.stop_flash();
    }

    /// Where the reader is, for Back and Forward.
    fn here(&self) -> Option<noido_core::Place> {
        self.view.here(&self.locations)
    }

    fn go_back(&mut self) {
        if let Some(here) = self.here()
            && let Some(to) = self.history.back(here)
        {
            self.view.go_to_place(&to, &self.locations);
            self.drop_flashes();
            self.reader_moved();
        }
    }

    fn go_forward(&mut self) {
        if let Some(here) = self.here()
            && let Some(to) = self.history.forward(here)
        {
            self.view.go_to_place(&to, &self.locations);
            self.drop_flashes();
            self.reader_moved();
        }
    }

    /// The nearest places Back and Forward would go to, as many each way as
    /// [`HISTORY_KEEP`] keeps.
    fn nearest_history_targets(&self) -> Vec<noido_core::DocPoint> {
        self.history
            .back_entries()
            .iter()
            .rev()
            .take(HISTORY_KEEP)
            .chain(
                self.history
                    .forward_entries()
                    .iter()
                    .rev()
                    .take(HISTORY_KEEP),
            )
            .filter_map(|place| place.point(&self.locations))
            .collect()
    }

    /// Searches the field's text once it has rested, and takes in hits.
    fn update_search(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if let Some(left) = self.search_edited(now) {
            if left <= 0.0 {
                self.search_typed(search::First::Jump);
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(left));
            }
        }
        if self.search_state.receive() == Some(search::Arrived::Jump)
            && let Some(current) = self.search_state.hits.current()
        {
            self.go_to_hit(current);
        }
    }

    /// Anchors the highlights a document opened with, once both the saved
    /// state and the text thread are in place. A document whose file was
    /// edited since the state was saved takes no new quotes: its quotes
    /// come from text that is no longer there.
    fn anchor_opened(&mut self) {
        if let Some(persistence) = &self.persistence {
            // A file edited since the state was saved takes no new quotes,
            // and its highlights may have moved.
            let edited = persistence.slot.edited();
            self.anchor(!edited, edited);
        }
    }

    /// Asks the text thread to find the highlights again. A request still
    /// under way is replaced, and wants what either asked for: a quote
    /// filled in is the same now as later, and a walk is only skipped if
    /// nobody needed it.
    fn anchor(&mut self, fill_missing: bool, relocate: bool) {
        // The text thread reads parts as pages: highlights in text that
        // reflows are left as they are until it reads them as parts
        // (with the first reflowable engine).
        if self.annotations.items().is_empty() || self.locations.reflows() {
            return;
        }
        let pending = self.anchoring.sent.is_some();
        let fill = fill_missing || (pending && self.anchoring.fill);
        let relocate = relocate || (pending && self.anchoring.relocate);
        let items = self.annotations.items().to_vec();
        if self.search_state.anchor(items.clone(), fill, relocate) {
            self.anchoring = Anchoring {
                sent: Some(items),
                fill,
                relocate,
            };
        }
    }

    /// Asks for anchoring after a highlight was resized, and takes in the
    /// answers.
    fn update_anchoring(&mut self) {
        if self.select.take_resized() {
            self.anchor(true, false);
        }
        for (asked, answer) in self.search_state.take_anchored() {
            if self.anchoring.sent.as_ref() != Some(&asked) {
                // A newer answer is coming.
                continue;
            }
            if asked == self.annotations.items() {
                self.annotations.anchored(answer.items, answer.relocated);
                if answer.relocated {
                    // The selection and the edited highlight are at the old place.
                    self.select.clear();
                }
                self.anchoring = Anchoring::default();
            } else {
                // Changed in a way that sent nothing, a colour or a removal.
                let (fill, relocate) = (self.anchoring.fill, self.anchoring.relocate);
                self.anchoring.sent = None;
                self.anchor(fill, relocate);
            }
        }
    }

    /// Takes in the field's text at time `now`, as
    /// [`search::Search::edited`] does, and returns the seconds until it
    /// is due to be searched. The first letter typed opens the sidebar;
    /// later ones leave it be. Deciding that here, where the text is
    /// taken in, keeps it right whichever comes first in a frame: a step
    /// or [`Self::update_search`].
    fn search_edited(&mut self, now: f64) -> Option<f64> {
        let was_empty = self.search_state.text().is_empty();
        let left = self.search_state.edited(&self.search, now);
        if was_empty && !self.search.is_empty() && !self.sidebar.open {
            self.sidebar.open = true;
            self.sidebar_opened_by_search = true;
        }
        left
    }

    /// Searches the field's text from the current page, `first` saying
    /// where to go, or clears the search if the field is empty.
    fn search_typed(&mut self, first: search::First) {
        let from = self.current_page().unwrap_or(0);
        self.search_state.start(from, first);
        self.search_query_changed();
    }

    /// A new query was started: its results show. Or the search was
    /// cleared: the tab before them returns.
    fn search_query_changed(&mut self) {
        if self.search_state.searched().is_some() {
            self.sidebar.search_started();
        } else {
            self.sidebar.search_cleared();
        }
    }

    /// Goes to the next hit (`forward`) or the previous one. Text typed
    /// but not yet searched, `now` being within the typing delay, is
    /// searched at once instead: forward goes to its first hit, where the
    /// search would have jumped, back to the hit before that, once the
    /// search is done; not through the old query's hits.
    fn step_hit(&mut self, forward: bool, now: f64) {
        // Also takes in the field's text, which `search_typed` searches.
        if self.search_edited(now).is_some() {
            self.search_typed(if forward {
                search::First::Jump
            } else {
                search::First::Back
            });
            return;
        }
        if let Some(index) = self.hit_target(forward) {
            self.go_to_hit(index);
        }
    }

    /// The hit next (`forward`) or previous would go to: from the current
    /// hit if the view is still where it put it, else from the view.
    fn hit_target(&self, forward: bool) -> Option<usize> {
        let hits = &self.search_state.hits;
        if self.search_state.at_hit && hits.current().is_some() {
            if forward {
                hits.next()
            } else {
                hits.previous()
            }
        } else {
            // Each hit's top in content points; in paged mode, pages before
            // the shown spread lie above the view and pages after it below.
            let layout = self.view.layout();
            let shown = self
                .view
                .current_spread()
                .map(|spread| layout.spread_pages(spread));
            let top_of = |hit: &noido_core::Hit| match layout.page_rect(hit.page) {
                Some(page) => {
                    let y = hit.text.rects.first().map_or(0.0, |r| r.y);
                    page.y + y * layout.scale()
                }
                None if shown.as_ref().is_some_and(|s| hit.page < s.start) => f32::NEG_INFINITY,
                None => f32::INFINITY,
            };
            let (_, y) = self.view.offset();
            let (_, height) = self.view.viewport_size();
            if forward {
                hits.first_where(|hit| top_of(hit) >= y)
            } else {
                hits.last_where(|hit| top_of(hit) < y + height)
            }
        }
    }
    /// Makes hit `index` current and brings it into view.
    fn go_to_hit(&mut self, index: usize) {
        self.search_state.hit_picked();
        self.search_state.hits.set_current(Some(index));
        let Some(hit) = self.search_state.hits.get(index) else {
            return;
        };
        // A search is one jump: stepping from hit to hit, or searching
        // again from a hit, adds nothing.
        let before = self.here();
        if !std::mem::replace(&mut self.searched_away, true)
            && let Some(here) = before
        {
            self.history.leave(here);
        }
        self.view.reveal(hit.page, &hit.text.rects);
        // A hit already in view moves nothing: the line and the flash
        // still mark the place shown.
        if self.here() != before {
            self.drop_flashes();
        }
        self.chosen = None;
        self.search_state.at_hit = true;
    }

    /// The best image of `page`: its full render, else its thumbnail.
    #[cfg(test)]
    fn page_image(&self, page: usize) -> Option<&PageImage> {
        self.textures.get(&page).or_else(|| self.thumbnail(page))
    }

    /// The thumbnail shown in place of `page` until it renders.
    fn thumbnail(&self, page: usize) -> Option<&PageImage> {
        self.thumbnails
            .as_ref()
            .and_then(|thumbnails| thumbnails.textures.get(&page))
    }

    /// Keeps at most `bytes` of page renders, for a test that wants a budget
    /// small enough to see.
    #[cfg(test)]
    fn with_texture_budget(mut self, bytes: u64) -> Self {
        self.texture_budget = bytes;
        self
    }

    /// Keeps at most `bytes` of page text, for a test that wants a budget
    /// small enough to see.
    #[cfg(test)]
    fn with_text_budget(mut self, bytes: usize) -> Self {
        self.texts = self.texts.with_budget(bytes);
        self
    }

    /// What a page costs a megapixel, for a test whose timing would otherwise
    /// be the machine's load rather than the page.
    #[cfg(test)]
    fn with_render_cost(mut self, per_megapixel: f32) -> Self {
        self.render_cost = Some(per_megapixel);
        self
    }

    /// What a page costs a megapixel of render, in milliseconds: the render
    /// thread's measurement, or what a test told it, because a test's timing
    /// is mostly how loaded the machine is.
    fn render_cost_per_megapixel(&self) -> Option<f32> {
        #[cfg(test)]
        if let Some(cost) = self.render_cost {
            return Some(cost);
        }
        self.renderer.render_cost_per_megapixel()
    }

    /// Follows the OS theme while the app runs.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn with_theme(mut self, live: crate::theme::Live) -> Self {
        self.theme_live = Some(live);
        self
    }

    /// Shows the new versions of the document that `watcher` brings.
    pub fn with_watcher(mut self, watcher: Watcher) -> Self {
        self.watcher = Some(watcher);
        self
    }

    /// Asks the shell, not the window, to quit and to open documents, and
    /// tells it about saved settings.
    pub fn with_requests(mut self, requests: crate::shell::Requests) -> Self {
        let to_open = requests.clone();
        self.open = Arc::new(move |path| {
            to_open.send(crate::shell::Request::Open {
                path: path.to_path_buf(),
                target: None,
                reply: None,
            });
        });
        self.requests = Some(requests);
        self
    }

    /// Takes settings saved in another window.
    pub fn set_settings(&mut self, settings: Settings) {
        // Shift+N in another window: here too, every card shown or none.
        if settings.show_notes != self.settings.show_notes {
            self.cards_afresh();
        }
        self.settings = settings;
        self.settings_unsaved = false;
    }

    /// The recently opened files the menu offers, newest first.
    pub fn set_recent(&mut self, paths: Vec<PathBuf>) {
        self.recent = paths;
    }

    /// Gives the window the desktop's recent list, so that "Clear recent"
    /// also removes noido's entries from it. The opens themselves are noted
    /// at launch, in `with_recent`.
    pub fn set_desktop_recents(&mut self, recents: crate::desktop_recents::Recents) {
        self.desktop_recents = Some(recents);
    }

    /// Puts `path` at the front of the menu's recent files, in the store
    /// when the window has one. A window with a shell leaves the list to
    /// the shell, which notes the document as its window comes up.
    fn note_recent(&mut self, path: &Path) {
        let Some(persistence) = &self.persistence else {
            return;
        };
        if let Err(e) = persistence.store.note_recent(path) {
            eprintln!("noido: cannot save the recent files: {e}");
        }
        self.recent = persistence.store.load_recent();
    }

    /// The frame the window opens at: the saved one, or the last window's
    /// size.
    pub(crate) fn window_frame(&self) -> Option<Frame> {
        self.frame
    }

    /// Remembers the window's frame; a maximized one keeps the size and
    /// place it had before, so un-maximizing returns to them. A frame with
    /// no place keeps the place the window had, but takes the new size and
    /// maximized state, so a platform that never reports a position still
    /// records a resize or an un-maximize.
    pub(crate) fn capture_frame(&mut self, frame: Frame) {
        if frame.maximized
            && let Some(last) = &mut self.frame
        {
            last.maximized = true;
            return;
        }
        if !frame.has_position()
            && let Some(last) = &mut self.frame
            && last.has_position()
        {
            *last = Frame {
                x: last.x,
                y: last.y,
                ..frame
            };
            return;
        }
        self.frame = Some(frame);
    }

    /// Saves the document's state now, unsettled or not, and a settings
    /// change still being typed.
    pub fn save_now(&mut self) {
        if self.settings_page.as_ref().is_some_and(|page| page.unsaved) {
            self.save_settings(false);
        }
        if let Some(persistence) = &mut self.persistence
            && persistence.store.take_failure(&persistence.slot)
        {
            // A write that failed since the last frame: not saved after all.
            persistence.saved = None;
        }
        if let (Some(state), Some(persistence)) = (self.doc_state(), &mut self.persistence)
            && persistence.saved.as_ref() != Some(&state)
        {
            let _ = persistence.save(state);
        }
    }

    /// Waits until the saves made so far have landed: for a quit.
    pub fn flush_saves(&self) {
        if let Some(persistence) = &self.persistence {
            persistence.store.flush();
        }
    }

    /// Comes forward when `activation` is set.
    pub fn with_activation(mut self, activation: Activation) -> Self {
        self.activation = Some(activation);
        self
    }

    /// Brings the window forward if a later launch asked. On Wayland,
    /// where an app can't raise itself, the request for attention is what
    /// shows (on GNOME, a "noido is ready" notice).
    fn come_forward(&mut self, ctx: &egui::Context) {
        let Some(request) = self.activation.as_ref().and_then(Activation::take) else {
            return;
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
            egui::UserAttentionType::Informational,
        ));
        if let Some(target) = request.target {
            self.arrival = Some((target, true));
        }
    }

    /// Goes where a link asked: to a page at once, like a thumbnail click;
    /// to a named place once the links thread has found it.
    fn arrive(&mut self) {
        // Until the first frame has measured the window, the layout is a
        // placeholder that a jump would be lost in.
        let (width, height) = self.view.viewport_size();
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let Some((target, leave)) = self.arrival.take() else {
            return;
        };
        self.links.cancel_named();
        match target {
            Target::Page(page) => {
                let Some(last) = self.view.layout().page_count().checked_sub(1) else {
                    return;
                };
                if leave {
                    self.leave_here();
                }
                let page = page.min(last);
                self.view.go_to_page(page);
                self.choose_page(page);
                self.search_state.reader_moved();
            }
            Target::Named(name) => {
                self.named_leaves = leave;
                self.links.resolve(name);
            }
        }
    }

    /// Goes to the named place asked for, now that it is known.
    fn arrive_at_named(&mut self, named: Named) {
        match named {
            Named::Found(target) => {
                if self.named_leaves {
                    self.leave_here();
                }
                self.view.go_to_target(&target);
                let last = self.view.layout().page_count().saturating_sub(1);
                self.choose_page(target.page.min(last));
                self.search_state.reader_moved();
            }
            Named::Unknown(name) => {
                eprintln!("noido: no place named {name:?} in the document");
            }
        }
    }

    /// Takes in the newest version of the document the watcher brought, if
    /// any. Called after the view has caught up with egui's scrolling, so
    /// the place it keeps is the current one.
    fn receive_reload(&mut self, ctx: &egui::Context) {
        let Some(watcher) = &self.watcher else {
            return;
        };
        if let Some(reload) = watcher.try_recv() {
            self.reload(reload, ctx);
        }
    }

    /// Turns `page` to `rotation`, from the page as the PDF shows it, at
    /// the start of the next frame.
    pub(crate) fn set_rotation(&mut self, page: usize, rotation: noido_core::Rotation) {
        self.pending_rotations.push((page, rotation));
    }

    /// Lays the pages out the new way, keeping the reader's place.
    fn choose_view_mode(&mut self, mode: ViewMode) {
        let place = |view: &View| (view.offset(), view.current_spread(), view.scale());
        let before = place(&self.view);
        self.view.set_view_mode(mode);
        if place(&self.view) != before {
            self.reader_moved();
        }
    }

    /// Turns `page` to `rotation` now. The view keeps its place; what was
    /// read or drawn from the page's old shape is read and drawn again.
    /// With scale to fit on, every page is fitted again.
    fn turn_page(&mut self, page: usize, rotation: noido_core::Rotation) {
        if self.transforms.get(page).rotation == rotation {
            return;
        }
        let engine_sizes = self.engine_sizes();
        let mut new = self.transforms.snapshot();
        let mut transform = new.get(page);
        transform.rotation = rotation;
        new.set(page, transform);
        new.refit(&engine_sizes);
        self.reshape(new, &engine_sizes);
    }

    /// Turns scale to fit on or off, and fits every page (or restores
    /// their sizes).
    fn toggle_scale_to_fit(&mut self) {
        let engine_sizes = self.engine_sizes();
        let mut new = self.transforms.snapshot();
        new.set_scale_to_fit(!new.scale_to_fit());
        new.refit(&engine_sizes);
        self.reshape(new, &engine_sizes);
    }

    /// Each page's size as the engine has it: unturned and unscaled.
    fn engine_sizes(&self) -> Vec<noido_engine::Size> {
        self.engine_sizes.clone()
    }

    /// Moves the pages from the transforms they have to `new`, whose
    /// pages' `engine_sizes` are given. The view keeps its place and is
    /// arranged once; what was read or drawn from a changed page's old
    /// shape is read and drawn again.
    fn reshape(&mut self, new: noido_core::PageTransforms, engine_sizes: &[noido_engine::Size]) {
        let old = self.transforms.snapshot();
        let changed: Vec<usize> = (0..engine_sizes.len())
            .filter(|&page| old.get(page) != new.get(page))
            .collect();
        self.transforms.set_scale_to_fit(new.scale_to_fit());
        if changed.is_empty() {
            return;
        }
        for &page in &changed {
            self.transforms.set(page, new.get(page));
        }
        let remap = |page: usize, p: noido_core::DocPoint| {
            let q = noido_core::PageTransform::remap(
                noido_engine::Point { x: p.x, y: p.y },
                old.get(page),
                new.get(page),
                engine_sizes[page],
            );
            noido_core::DocPoint {
                x: q.x,
                y: q.y,
                ..p
            }
        };
        let sizes: Vec<_> = changed
            .iter()
            .map(|&page| (page, new.get(page).size(engine_sizes[page])))
            .collect();
        self.view.set_page_sizes(&sizes, remap);
        for &page in &changed {
            self.history.map_points(page, |p| remap(page, p));
            // An end waiting for the page's text, or the bar hanging from
            // the page, is a point on the page as it was.
            self.select.remap(page, |p| remap(page, p));
        }
        let page_count = self.view.layout().page_count();
        // Every page is asked for anew: a fit's scale may have changed.
        self.tracker = RenderTracker::new(page_count);
        let mut hits_moved = false;
        for &page in &changed {
            self.textures.remove(&page);
            if let Some(thumbnails) = &mut self.thumbnails {
                thumbnails.textures.remove(&page);
                thumbnails.thumbnailer.refresh(page);
            }
            self.sidebar_view.page_turned(page, page_count);
            self.texts.forget(page);
            self.search_state.forget(page);
            hits_moved |= !self.search_state.hits.on_page(page).is_empty();
        }
        // Only the changed pages' hits moved; the search runs again only
        // for them, and keeps the reader's current hit.
        if hits_moved {
            let from = self.view.centre_page().unwrap_or(0);
            self.search_state.rerun_keeping(from);
        }
        self.links.forget_pages();
        // The pagelet on a changed page opens again in the page's new
        // shape, at its place and width.
        if let Some(page) = self
            .pin_preview
            .as_ref()
            .map(|preview| preview.page)
            .filter(|page| changed.contains(page))
        {
            self.close_pagelet();
            self.pending_pagelet = Some(page);
        }
    }

    /// Shows `reload`, a new version of the document, at the same place.
    fn reload(&mut self, reload: Reload, ctx: &egui::Context) {
        // Text being written goes in before the text it hangs on moves.
        self.cards.commit(&mut self.annotations);
        let current = self.view.state();
        let state = match (self.clamped, current) {
            (Some((wanted, left)), Some(current)) if same_place(&current, &left) => Some(wanted),
            _ => current,
        };
        // A place restored before the window had a size still waits for
        // one: it is restored again from what it was restored from, so
        // the new version makes the same choice the open did.
        let waiting = self.view.waits_to_restore().then(|| {
            self.view
                .anchor(&self.locations, self.layout_key.as_deref())
        });
        let (width, height) = self.view.viewport_size();
        // The shared transforms take the new version's fit now that it is
        // the shown one, and not before.
        let page_count = reload.info.engine_sizes.len();
        let mut fitted = self.transforms.snapshot();
        fitted.retain_below(page_count);
        fitted.refit(&reload.info.engine_sizes);
        let page_sizes = reload
            .info
            .engine_sizes
            .iter()
            .enumerate()
            .map(|(page, &size)| fitted.get(page).size(size))
            .collect();
        self.transforms.replace(fitted);
        self.engine_sizes = reload.info.engine_sizes;
        self.locations = reload.info.locations;
        self.layout_key = reload.info.layout_key;
        let old_sizes = self.view.layout().page_sizes().to_vec();
        let mut view = View::new(page_sizes);
        view.set_viewport_size(width, height);
        match (&state, waiting) {
            (Some(state), Some(anchor)) => view.restore_in(
                state,
                anchor.as_ref(),
                self.layout_key.as_deref(),
                &self.locations,
            ),
            // Clamps to the last page when pages were lost.
            (Some(state), None) => view.restore(state),
            (None, _) => {}
        }
        self.pins.retain_below(page_count, &self.locations);
        if self
            .pin_preview
            .as_ref()
            .is_some_and(|preview| preview.page >= page_count)
        {
            self.close_pagelet();
        }
        self.clamped = match (state, view.state()) {
            (Some(wanted), Some(left)) if left.centre.page != wanted.centre.page => {
                Some((wanted, left))
            }
            _ => None,
        };
        self.view = view;
        self.tracker = RenderTracker::new(page_count);
        // Dropping the old renderer drops renders still on their way.
        self.renderer = reload.renderer;
        // The old images stay in the new layout until new renders replace
        // them, so the page doesn't flash white.
        self.textures.retain(|&page, _| page < page_count);
        if let Some(thumbnails) = &mut self.thumbnails {
            thumbnails.thumbnailer = reload.thumbnailer;
            thumbnails.sent = None;
            // A thumbnail of a page whose size changed would be drawn
            // stretched over its new shape.
            let new_sizes = self.view.layout().page_sizes();
            thumbnails.textures.retain(|&page, _| {
                new_sizes
                    .get(page)
                    .is_some_and(|size| old_sizes.get(page) == Some(size))
            });
        }
        self.sidebar_view
            .replace(reload.sidebar, &old_sizes, self.view.layout().page_sizes());
        self.search_state.set_searcher(reload.searcher);
        self.anchoring = Anchoring::default();
        self.anchor(false, true);
        self.links.set_linker(reload.linker, page_count);
        self.texts.reset(page_count);
        self.select.clear();
        let from = self.view.centre_page().unwrap_or(0);
        if self.search_state.rerun(from) {
            // Text typed during the delay: a new query, or a cleared one,
            // shown as the delay would have shown it.
            self.search_query_changed();
        }
        self.focus = None;
        self.chosen = None;
        self.clicked_entry = None;
        self.browse = None;
        // A click or a flash from the old version means nothing in this one.
        self.clicked_link = None;
        self.clicked_target = None;
        self.hovered_link = None;
        self.drop_flashes();
        if let Some(persistence) = &mut self.persistence {
            persistence.store.rekey(&mut persistence.slot, reload.key);
        }
        if let Some(source) = &mut self.source {
            source.bytes = reload.bytes;
            // An open info page reads the new version.
            if let Some(page) = &mut self.info_page {
                *page = info::Page::open(source, ctx);
            }
        }
    }

    /// Opens the document as `settings` say a new one opens; a state restored
    /// afterwards by [`Self::with_persistence`] takes over.
    pub fn with_settings(mut self, file: Option<SettingsFile>, settings: Settings) -> Self {
        let layout = self.view.layout();
        let sizes = (0..layout.page_count())
            .filter_map(|page| layout.page_size(page))
            .collect();
        let (width, height) = self.view.viewport_size();
        self.view = View::with_defaults(sizes, &settings.new_documents);
        self.view.set_viewport_size(width, height);
        self.sidebar.open = settings.new_documents.sidebar;
        self.settings = settings;
        self.settings_file = file;
        self
    }

    /// Restores `restored` and saves the document's state from now on.
    pub fn with_persistence(
        mut self,
        store: Store,
        slot: Slot,
        restored: Option<DocState>,
    ) -> Self {
        if let Some(state) = &restored {
            // Before the view: its saved place is on the pages as turned.
            let page_count = self.view.layout().page_count();
            let mut saved = state.transforms.clone();
            saved.retain_below(page_count);
            // The file keeps the turns and the toggle, not the scales.
            let engine_sizes = self.engine_sizes();
            saved.refit(&engine_sizes);
            self.reshape(saved, &engine_sizes);
            self.transforms.retain_below(page_count);
            self.view.restore_in(
                &state.view,
                state.anchor.as_ref(),
                self.layout_key.as_deref(),
                &self.locations,
            );
            self.sidebar = state.sidebar;
            self.history = state.history.clone();
            self.annotations = Annotations::from_items(state.annotations.clone());
            self.pins = state.pins.clone();
            self.pins
                .retain_below(self.view.layout().page_count(), &self.locations);
            self.pagelet = state.pagelet.map(|pagelet| Pagelet {
                page: None,
                ..pagelet
            });
            self.pending_pagelet = state
                .pagelet
                .and_then(|pagelet| pagelet.page)
                .and_then(|place| place.page(&self.locations));
        }
        let frame = restored
            .as_ref()
            .and_then(|state| state.frame)
            .or_else(|| store.last_frame());
        self.frame = frame;
        self.maximized_pending =
            crate::frame::LIVE_MAXIMIZED && frame.is_some_and(|frame| frame.maximized);
        self.persistence = Some(Persistence {
            store,
            slot,
            saved: restored,
            changed: None,
            warned: false,
        });
        self.anchor_opened();
        self
    }

    /// What is remembered about the document now; `None` without pages.
    fn doc_state(&self) -> Option<DocState> {
        Some(DocState {
            frame: self.frame,
            view: self.view.state()?,
            sidebar: self.sidebar,
            history: self.history.clone(),
            annotations: self.cards.written(self.annotations.items()),
            pins: self.pins.clone(),
            pagelet: self.pagelet.map(|pagelet| Pagelet {
                page: self
                    .pin_preview
                    .as_ref()
                    .map(|preview| noido_core::Place::of_page(preview.page, &self.locations)),
                ..pagelet
            }),
            anchor: self
                .view
                .anchor(&self.locations, self.layout_key.as_deref()),
            transforms: self.transforms.snapshot(),
        })
    }

    /// Saves the document's state once it has settled.
    fn persist(&mut self, ctx: &egui::Context) {
        let (Some(state), Some(persistence)) = (self.doc_state(), &mut self.persistence) else {
            return;
        };
        let now = ctx.input(|i| i.time);
        if let Some(left) = persistence.update(state, now) {
            ctx.request_repaint_after(Duration::from_secs_f64(left));
        }
    }

    /// Brings the view up to date with what egui did last frame: window size
    /// and any scrolling by wheel, drag or scrollbar.
    fn sync_from_egui(&mut self) {
        if let Some(last) = self.last_scroll {
            if let Some((told, size)) = self.told
                && size == last.inner.size()
                && (last.offset - told).abs().max_elem() > OFFSET_EPSILON
            {
                self.reader_moved();
            }
            // egui's offset belongs to the old size: record it before resizing,
            // so the resize can re-anchor from it.
            self.view.scrolled_to(last.offset.x, last.offset.y);
            self.view
                .set_viewport_size(last.inner.width(), last.inner.height());
        }
    }

    /// Asks the window for the size fitting the page to it asked for: the page
    /// area wanted plus the chrome the window measures. Runs after the page
    /// area is laid out, so the window's size and the room it gives come from
    /// the same frame; a bar coming or going costs one more frame.
    fn settle_shrink(&mut self, ctx: &egui::Context) {
        let Some(shrink) = self.shrink else {
            return;
        };
        let area = self.view.viewport_size();
        if area.0 <= 0.0 || area.1 <= 0.0 {
            // No layout yet: the next frame has one.
            return;
        }
        let (maximized, fullscreen, screen) = ctx.input(|i| {
            let viewport = i.viewport();
            (
                viewport.maximized.unwrap_or(false),
                viewport.fullscreen.unwrap_or(false),
                viewport.monitor_size,
            )
        });
        if maximized || fullscreen {
            if shrink.restored() {
                // The window manager kept it maximized: asking again would
                // keep the window from ever being maximized.
                self.shrink = None;
                return;
            }
            // A maximized window takes no size; it is sized once it has a
            // frame of its own again.
            if maximized {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            }
            if fullscreen {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
            if let Some(shrink) = &mut self.shrink {
                shrink.asked_restore();
            }
            return;
        }
        let size = ctx.content_rect().size();
        let target = shrink::target(
            shrink,
            &shrink::Room {
                size,
                area,
                sidebar: self.sidebar.open.then_some(self.sidebar.width),
                min: Vec2::from(crate::MIN_WINDOW_SIZE),
                screen,
            },
        );
        if (target - size).abs().max_elem() <= 0.5 {
            self.shrink = None;
            return;
        }
        self.shrink = shrink.spend();
        if self.shrink.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(target));
        }
    }

    /// Whether the settings or document info page is open: it covers the
    /// document, so the document's highlights must not change behind it.
    /// Presses (all but Quit and Close window) and the selection's bar wait
    /// for it to close, and Undo, Redo and the delete keys are held back;
    /// view actions still reach the document, from the menu and the title
    /// bar.
    fn page_open(&self) -> bool {
        self.settings_page.is_some() || self.info_page.is_some()
    }

    /// Whether a plain Esc went down this frame from up, by noido's own
    /// count of it: egui keeps a key down until its release, and the Esc
    /// that leaves fullscreen loses its release on the way out, so egui
    /// would take the next one for a repeat. Entering or leaving
    /// fullscreen, or the window losing focus, lets go of it.
    fn fresh_escape(&mut self, ctx: &egui::Context) -> bool {
        ctx.input(|i| {
            let fullscreen = i.viewport().fullscreen;
            if fullscreen != self.escape_fullscreen || !i.focused {
                self.escape_fullscreen = fullscreen;
                self.escape_down = false;
            }
            let mut fresh = false;
            for event in &i.events {
                if let egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed,
                    modifiers,
                    ..
                } = event
                {
                    if *pressed {
                        fresh |= !self.escape_down && modifiers.is_none();
                    }
                    self.escape_down = *pressed;
                }
            }
            fresh
        })
    }

    fn handle_input(&mut self, ctx: &egui::Context, parent: Option<&eframe::Frame>) {
        // Counted whatever has the keys, so no release goes unseen.
        let fresh = self.fresh_escape(ctx);
        let editing = ctx.text_edit_focused();
        let presses = key_presses(ctx);
        // The settings and info pages are modal: the document doesn't move
        // behind them. Quit and Close window still work, as the window's
        // close button does; the settings page has saved each change as it
        // was made.
        if self.page_open() {
            let ending = presses.iter().find_map(|(press, _)| {
                self.keymap
                    .action(*press, editing)
                    .filter(|action| matches!(action, Action::Quit | Action::CloseWindow))
            });
            if let Some(action) = ending {
                self.apply(ctx, parent, action);
            }
            return;
        }
        let (wheel, zoom, pointer, repeated) = ctx.input(|i| {
            let wheel: Vec<WheelStep> = i
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::MouseWheel {
                        unit,
                        delta,
                        phase,
                        source,
                        modifiers,
                    } => Some(WheelStep {
                        unit: *unit,
                        down: -delta.y,
                        phase: *phase,
                        source: *source,
                        modifiers: *modifiers,
                    }),
                    _ => None,
                })
                .collect();
            let repeated = i.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::PageUp | egui::Key::PageDown,
                        pressed: true,
                        repeat: true,
                        ..
                    }
                )
            });
            (wheel, i.zoom_delta(), i.pointer.hover_pos(), repeated)
        });
        self.page_key_repeated |= repeated;

        // egui moves focus with the arrows, and menus take them too. A
        // focused button or checkbox uses only plain arrows (a Slider
        // would take modified ones too): Alt+arrows go back and forward
        // there. A text field keeps them all, Cmd/Ctrl+arrows included.
        let focused = ctx.memory(|m| m.focused().is_some());
        let popup = egui::Popup::is_any_open(ctx);
        for (press, repeat) in presses {
            let plain = !press.command && !press.shift && !press.alt;
            let egui_arrows = popup || (focused && (editing || plain));
            if egui_arrows && press.key.is_arrow() {
                continue;
            }
            if let Some(action) = self.keymap.action(press, editing) {
                // A held F11 repeats at the keyboard's rate: the window
                // would flip in and out. One press, one toggle, as Esc.
                if !(repeat && action == Action::ToggleFullScreen) {
                    self.apply(ctx, parent, action);
                }
            }
        }
        // Esc on the pages clears the selection or, with nothing selected,
        // leaves fullscreen; in a field it's the field's. egui drops focus on Esc before this, so it's the last
        // frame's focus that tells. Backspace and Delete remove the
        // highlight being edited.
        if !editing && !self.select.widget_focused && !egui::Popup::is_any_open(ctx) {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && self.placing_note {
                self.placing_note = false;
            } else if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                // With nothing else for it to do, it leaves fullscreen. A
                // dialog takes Esc itself: this isn't reached while one is
                // open. Only a plain Esc, pressed afresh (a held one clears
                // the selection and stops there), and not mid-drag, where
                // the window would shrink under the pointer.
                let selected = self.select.selection.is_some() || self.select.editing.is_some();
                let (fullscreen, pressing) = ctx.input(|i| {
                    let fullscreen = i.viewport().fullscreen.unwrap_or(false);
                    (fullscreen, i.pointer.any_down())
                });
                let dragging = pressing || self.select.drag.is_some();
                if fullscreen && fresh && !selected && !dragging {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                }
                self.select.clear();
            }
            let delete = ctx
                .input(|i| i.key_pressed(egui::Key::Backspace) || i.key_pressed(egui::Key::Delete));
            if delete && let Some(index) = self.select.editing {
                self.annotations.remove(index);
                self.cards.removed(index);
                self.select.clear();
            }
        }
        // Mod+C reaches egui as a copy event, not a key; a field copies
        // its own text.
        if !editing
            && !self.select.widget_focused
            && ctx.input(|i| i.events.contains(&egui::Event::Copy))
        {
            self.copy_selection(ctx);
        }
        // The mouse's back and forward buttons, also while typing.
        let buttons: Vec<Action> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Extra1,
                        pressed: true,
                        ..
                    } => Some(Action::Back),
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Extra2,
                        pressed: true,
                        ..
                    } => Some(Action::Forward),
                    _ => None,
                })
                .collect()
        });
        for action in buttons {
            self.apply(ctx, parent, action);
        }
        // Not elsewhere, such as over the sidebar: there the wheel scrolls
        // what is under it. Nor over a popup: the menu and the dialogs
        // scroll their own content, and the pages stay put behind them.
        let elsewhere = self
            .last_scroll
            .is_some_and(|last| pointer.is_some_and(|p| !last.inner.contains(p)));
        // A note's card whose text all shows passes the wheel to the pages
        // under it; one whose text scrolls keeps it, as a popup does.
        let through_card = pointer.is_some_and(|p| {
            let top = ctx.layer_id_at(p);
            self.cards
                .controls
                .iter()
                .any(|(_, c)| !c.scrolls && c.card.contains(p) && top == Some(c.layer))
        });
        let over_popup = !through_card
            && pointer.is_some_and(|p| {
                ctx.layer_id_at(p).is_some_and(|layer| {
                    matches!(layer.order, egui::Order::Foreground | egui::Order::Tooltip)
                })
            });
        let over_pages = !elsewhere && !over_popup;
        if over_pages && through_card && !self.view.wheel_flips() {
            // egui scrolls only the area under the pointer, which here is
            // the card: scroll the pages as egui would have.
            let by = ctx.input(|i| i.smooth_scroll_delta);
            if by != Vec2::ZERO {
                let (x, y) = self.view.offset();
                self.view.scrolled_to(x - by.x, y - by.y);
            }
        }
        if over_pages {
            let spread = self.view.current_spread();
            for step in wheel {
                self.wheel_flip(step);
            }
            if self.view.current_spread() != spread {
                self.reader_moved();
            }
        }
        if zoom != 1.0 {
            self.reader_moved();
            let anchor = self.last_scroll.and_then(|last| {
                pointer
                    .filter(|p| last.inner.contains(*p))
                    .map(|p| (p.x - last.inner.min.x, p.y - last.inner.min.y))
            });
            self.view.zoom_by(zoom, anchor);
        }
    }

    /// Draws the title bar and acts on what the reader did in it.
    fn title_bar(&mut self, ui: &mut egui::Ui, parent: Option<&eframe::Frame>) {
        let status = match self.view.centre_page() {
            Some(page) => {
                let count = self.view.layout().page_count();
                titlebar::status_text(&self.links.numbers, page, count, self.view.scale())
            }
            None => String::new(),
        };
        let bar = titlebar::Bar {
            name: &self.name,
            status,
            sidebar: self.sidebar,
            continuous: self.view.continuous(),
            dual: self.view.dual(),
            odd_left: self.view.odd_left(),
            gapless: self.view.gapless(),
            scale_to_fit: self.transforms.scale_to_fit(),
            notes: self.settings.show_notes,
            select_tool: self.select.tool,
            keymap: &self.keymap,
            counter: self.search_state.counter(),
            recent: &self.recent,
        };
        let focus = std::mem::take(&mut self.search_focus_requested);
        let frame = crate::theme::Theme::current(ui.ctx()).frame(
            ui.ctx().theme(),
            crate::theme::Surface::TitleBar,
            ui.style(),
        );
        let output = egui::Panel::top("titlebar")
            .exact_size(TITLE_BAR_HEIGHT)
            .frame(frame)
            .show(ui, |ui| titlebar::show(ui, &bar, &mut self.search, focus))
            .inner;
        self.bar = output.rects;
        if let Some(forward) = output.step {
            self.step_hit(forward, ui.ctx().input(|i| i.time));
        }
        if output.cancelled {
            if self.search.is_empty() {
                if std::mem::take(&mut self.sidebar_opened_by_search) {
                    self.sidebar.open = false;
                }
            } else {
                // The first Esc clears the search; the field keeps focus.
                self.search.clear();
                self.search_state.clear();
                self.sidebar.search_cleared();
                self.search_focus_requested = true;
            }
        }
        // Opening the settings page takes the cursor out of the field; that
        // is not moving on.
        if output.left && self.settings_page.is_none() {
            // The reader moved on; the sidebar is theirs now.
            self.sidebar_opened_by_search = false;
        }
        if let Some(path) = output.recent {
            self.note_recent(&path);
            (self.open)(&path);
        }
        let ctx = ui.ctx().clone();
        for action in output.actions {
            self.apply(&ctx, parent, action);
        }
    }

    /// Carries out `action`, from a key or the menu. `parent` is the
    /// window, for dialogs that ask for it.
    fn apply(&mut self, ctx: &egui::Context, parent: Option<&eframe::Frame>, action: Action) {
        match action {
            Action::ToggleScaleToFit => self.toggle_scale_to_fit(),
            Action::ToggleFullScreen => {
                let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                if !fullscreen && !cfg!(target_os = "macos") {
                    // A window being sized to a spread can't be fullscreen.
                    // Its request held the zoom at the scale it had; the
                    // hold stays, so the pages keep that scale as the
                    // window grows.
                    self.shrink = None;
                    // The menu is the bar's, and the bar is about to go:
                    // left in egui's memory, it would swallow the next Esc.
                    egui::Popup::close_all(ctx);
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
            }
            Action::ToggleSidebar => {
                self.sidebar.open = !self.sidebar.open;
                self.sidebar_opened_by_search = false;
            }
            // The window, not the view: the zoom is held at the scale it has,
            // so the resize doesn't refit the pages. Held only when there is a
            // spread to fit to; with no pages the view has nothing to keep.
            Action::FitWindowWidth | Action::FitWindowPage => {
                let (area_width, area_height) = self.view.viewport_size();
                // Before the first layout there is no page area to fit to.
                if area_width > 0.0
                    && area_height > 0.0
                    && let Some((width, height)) = self.view.spread_viewport_size()
                {
                    self.view.hold_zoom();
                    self.shrink = Some(match action {
                        Action::FitWindowPage => Shrink::new(width, height),
                        _ => Shrink::new(width, area_height),
                    });
                }
            }
            Action::FocusSearch => {
                // The field is in the bar, which fullscreen hides: leave it
                // first, so the field can come back with the cursor in it.
                if !cfg!(target_os = "macos")
                    && ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
                {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                }
                self.search_focus_requested = true;
            }
            Action::ToggleSelectTool => self.select.tool = !self.select.tool,
            // Behind the settings or info page, where it can't be seen.
            Action::Undo | Action::Redo if self.page_open() => {}
            Action::Undo => {
                self.cards.commit(&mut self.annotations);
                if self.annotations.undo() {
                    self.select.clear();
                    self.cards.reset();
                    self.anchor(true, false);
                }
            }
            Action::Redo => {
                self.cards.commit(&mut self.annotations);
                if self.annotations.redo() {
                    self.select.clear();
                    self.cards.reset();
                    self.anchor(true, false);
                }
            }
            Action::Copy => self.copy_selection(ctx),
            // Not view moves: going to a hit isn't the reader moving away.
            Action::NextHit => self.step_hit(true, ctx.input(|i| i.time)),
            Action::PreviousHit => self.step_hit(false, ctx.input(|i| i.time)),
            Action::Back => self.go_back(),
            Action::Forward => self.go_forward(),
            Action::CopyLink => self.copy_link(ctx, false),
            Action::CopyMarkdownLink => self.copy_link(ctx, true),
            Action::Quit if self.requests.is_some() => {
                if let Some(requests) = &self.requests {
                    requests.send(crate::shell::Request::Quit);
                }
            }
            Action::CloseWindow | Action::Quit => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close)
            }
            Action::ClearRecent => {
                if let Some(requests) = &self.requests {
                    requests.send(crate::shell::Request::ClearRecent);
                } else {
                    // A window of its own, with no shell: the store is
                    // the window's.
                    if let Some(persistence) = &self.persistence
                        && let Err(e) = persistence.store.clear_recent()
                    {
                        eprintln!("noido: cannot clear the recent files: {e}");
                    }
                    if let Some(recents) = &self.desktop_recents
                        && let Err(e) = recents.clear()
                    {
                        eprintln!("noido: cannot clear the desktop's recent files: {e}");
                    }
                    self.recent.clear();
                }
            }
            Action::OpenDocument => {
                // The dialog opens where the open document lives, if its
                // path is known; otherwise the desktop's default.
                let directory = self
                    .link_path
                    .as_deref()
                    .and_then(std::path::Path::parent)
                    .map(std::path::Path::to_path_buf);
                (self.pick)(parent, directory, self.open.clone());
            }
            Action::OpenSettings => {
                // With the page already open (Cmd+, from the macOS menu),
                // it closes as Esc closes it: a change still being typed
                // is saved, and kept for this run if that fails.
                if let Some(page) = &self.settings_page {
                    if page.unsaved {
                        self.save_settings(false);
                    }
                    self.settings_page = None;
                    // As the page's own close: the reader has moved on.
                    self.sidebar_opened_by_search = false;
                    return;
                }
                // Another noido may have saved changes since: start from
                // them, so saving here doesn't undo them. A file from a
                // newer noido is not ours to drop: its fields are unknown,
                // so it is shown as unreadable and never saved over.
                let mut page = settings::Page::default();
                if let Some(file) = &self.settings_file {
                    match file.load() {
                        Ok(settings) => {
                            self.settings = settings;
                            self.settings_unsaved = false;
                        }
                        Err(error @ LoadError::Version(_)) => {
                            page.blocked = true;
                            page.error = Some(format!(
                                "{error}. Its values are not used, and a change here does \
                                 not save over it unless you press Replace."
                            ));
                        }
                        // The defaults stand, and the file is written afresh
                        // when a setting changes, as it always has been.
                        Err(LoadError::Io(_) | LoadError::Syntax(_)) => {}
                    }
                }
                // So Esc closes the page, not the search behind it.
                ctx.memory_mut(|m| m.stop_text_input());
                self.settings_page = Some(page);
            }
            // Jumps, like a thumbnail click: Back returns to where the reader
            // was; a press that moves nothing leaves no entry.
            Action::FirstPage | Action::LastPage => {
                let before = self.here();
                self.view.apply(action);
                if self.here() != before {
                    if let Some(here) = before {
                        self.history.leave(here);
                    }
                    self.drop_flashes();
                    self.reader_moved();
                }
            }
            Action::ToggleNotes => self.toggle_notes(),
            Action::AddNote => {
                // Behind a settings or info page there are no pages to
                // place it on.
                if !self.page_open() {
                    self.placing_note = true;
                    self.placing_from = ctx.cumulative_pass_nr();
                }
            }
            Action::ShowDocumentInfo => {
                if let Some(source) = &self.source {
                    // So Esc closes the page, not the search behind it.
                    ctx.memory_mut(|m| m.stop_text_input());
                    self.info_page = Some(info::Page::open(source, ctx));
                    // The counts are what the reader came for; the walk
                    // starts here rather than at open.
                    self.search_state.count();
                }
            }
            _ => {
                let place = |view: &View| (view.offset(), view.current_spread(), view.scale());
                let before = place(&self.view);
                self.view.apply(action);
                // A press that moves nothing leaves the last line fading.
                if matches!(action, Action::ScrollScreenUp | Action::ScrollScreenDown)
                    && let Some(edge) = self.view.take_screen_edge()
                {
                    self.screen_edge = Some((edge, None));
                }
                // An arrow at an edge moves nothing; the place stays.
                if place(&self.view) != before {
                    self.reader_moved();
                }
            }
        }
    }

    /// In paged mode with the page fitting the window, vertical wheel input
    /// flips pages: each mouse wheel step flips once, trackpad scrolling flips
    /// once per [`TRACKPAD_FLIP_DISTANCE`]. Momentum, zoom (Mod) and sideways
    /// (Shift, or horizontal movement) never flip.
    fn wheel_flip(&mut self, step: WheelStep) {
        use egui::{MouseWheelSource, MouseWheelUnit, TouchPhase};
        let ignored = step.modifiers.command
            || step.modifiers.shift
            || step.source == MouseWheelSource::Momentum
            || !self.view.wheel_flips();
        if ignored || step.phase == TouchPhase::Start {
            self.flip_distance = 0.0;
        }
        if ignored || step.down == 0.0 {
            return;
        }
        match step.unit {
            MouseWheelUnit::Line | MouseWheelUnit::Page => self.view.wheel_flip(step.down > 0.0),
            MouseWheelUnit::Point => {
                self.flip_distance += step.down;
                if self.flip_distance.abs() >= TRACKPAD_FLIP_DISTANCE {
                    self.view.wheel_flip(self.flip_distance > 0.0);
                    self.flip_distance = 0.0;
                }
            }
        }
        if matches!(step.phase, TouchPhase::End | TouchPhase::Cancel) {
            self.flip_distance = 0.0;
        }
    }

    fn receive_renders(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.fades.forget_finished(now);
        while let Some(rendered) = self.renderer.try_recv() {
            // Made before the page last turned.
            if rendered.transform != self.transforms.get(rendered.page) {
                continue;
            }
            match rendered.result {
                Ok(image) => {
                    let name = format!("page-{}", rendered.page);
                    let texture = PageImage::load(ctx, name, image);
                    // The first render over the thumbnail fades in; one
                    // over an older render (a zoom), or with no thumbnail
                    // to fade from, shows at once.
                    let stand_in = self.thumbnail(rendered.page).is_some();
                    if self.textures.insert(rendered.page, texture).is_none() && stand_in {
                        self.fades.start(rendered.page, now);
                    }
                    self.tracker.mark_ready(rendered.page, rendered.scale);
                }
                Err(e) => {
                    eprintln!("noido: page {}: {e}", rendered.page + 1);
                    // Not an image of an earlier version in its place.
                    self.textures.remove(&rendered.page);
                    self.tracker.mark_failed(rendered.page, rendered.scale);
                }
            }
        }
    }

    fn pages(&mut self, ui: &mut egui::Ui, viewport: Rect) {
        // The pages next and previous would go to, rendered ahead so a far
        // hit is sharp at once, and so is the one left behind.
        let hit_pages: Vec<usize> = [true, false]
            .into_iter()
            .filter_map(|forward| self.hit_target(forward))
            .filter_map(|index| self.search_state.hits.get(index).map(|hit| hit.page))
            .collect();
        self.hovered_link = None;
        let layout = self.view.layout();
        // Clicks follow links; drags still pan, as they don't click. Not
        // focusable (`Sense::click()` is): a focused page area would take
        // the arrow keys from scrolling.
        let (content, response) = ui.allocate_exact_size(
            vec2(layout.content_width(), layout.content_height()),
            Sense::CLICK,
        );
        // A right-click on a page (not the desk or a gap) opens its menu;
        // the page is kept while the menu is open.
        if response.secondary_clicked() {
            self.menu_point = response.interact_pointer_pos().and_then(|pos| {
                let (x, y) = (pos.x - content.min.x, pos.y - content.min.y);
                let p = layout.doc_point(x, y)?;
                let size = layout.page_size(p.page)?;
                ((0.0..=size.width).contains(&p.x) && (0.0..=size.height).contains(&p.y))
                    .then_some(p)
            });
            self.menu_page = self.menu_point.map(|p| p.page);
        }
        // Placing a note: a click on a page's text starts it there; one on
        // a page without text is ignored, one off the pages gives up, and
        // one on a note's icon opens that note instead. A link under the
        // click isn't followed.
        let placing = self.placing_note;
        if placing {
            let on_note = response
                .interact_pointer_pos()
                .and_then(|pos| self.note_at(pos))
                .is_some_and(|i| i != notes::NEW);
            if response.clicked() && on_note {
                self.placing_note = false;
            } else if response.clicked() {
                let at = response.interact_pointer_pos().and_then(|pos| {
                    let p = layout.doc_point(pos.x - content.min.x, pos.y - content.min.y)?;
                    self.note_location(layout, p)
                });
                if let Some(at) = at {
                    // Inline: `layout` holds the view.
                    self.placing_note = false;
                    self.select.clear();
                    self.cards.write_new(at, &mut self.annotations);
                }
            } else if ui.input(|i| i.pointer.primary_clicked())
                && !response.hovered()
                && ui.ctx().cumulative_pass_nr() > self.placing_from
            {
                self.placing_note = false;
            }
        }
        let mut turn = None;
        let mut view_mode = None;
        if let Some(page) = self.menu_page {
            let state = crate::rotation_menu::State {
                rotation: self.transforms.get(page).rotation,
                mode: self.view.view_mode(),
                odd_left: self.view.odd_left(),
                gapless: self.view.gapless(),
                scale_to_fit: self.transforms.scale_to_fit(),
                notes: self.settings.show_notes,
                select_tool: Some(self.select.tool),
                note_here: Some(
                    self.menu_point
                        .and_then(|p| self.note_location(layout, p))
                        .is_some(),
                ),
            };
            match crate::rotation_menu::on(&response, state, &self.keymap) {
                None => self.menu_page = None,
                Some(Some(crate::rotation_menu::Choice::Rotation(rotation))) => {
                    turn = Some((page, rotation));
                }
                Some(Some(crate::rotation_menu::Choice::ViewMode(mode))) => {
                    view_mode = Some(mode);
                }
                Some(Some(crate::rotation_menu::Choice::Action(action))) => {
                    self.queued.push(action);
                    ui.ctx().request_repaint();
                }
                Some(Some(crate::rotation_menu::Choice::CopyLink { markdown })) => {
                    self.copy_page_link(ui.ctx(), page, markdown);
                }
                Some(Some(crate::rotation_menu::Choice::AddNoteHere)) => {
                    if let Some(at) = self.menu_point.and_then(|p| self.note_location(layout, p)) {
                        // Inline: `layout` holds the view.
                        self.placing_note = false;
                        self.select.clear();
                        self.cards.write_new(at, &mut self.annotations);
                    }
                }
                Some(None) => {}
            }
        }
        // Not over a scroll bar, the sidebar or a popup.
        self.select.pages_hovered = response.hovered();

        // Until the first frame has measured the window, the layout is a placeholder.
        let (width, height) = self.view.viewport_size();
        if width <= 0.0 || height <= 0.0 {
            ui.ctx().request_repaint();
            return;
        }

        let max_side = render_side_limit(ui.ctx().input(|i| i.max_texture_side));
        let visible = layout.visible_pages(viewport.min.y, viewport.max.y);
        let spread_count = layout.spread_count();
        // Pages of the spreads `first..=last`, so a spread is never half rendered.
        let spread_pages = |first: usize, last: usize| {
            layout.spread_pages(first).start..layout.spread_pages(last).end
        };
        let visible = if visible.is_empty() {
            visible
        } else {
            spread_pages(
                layout.spread_of(visible.start),
                layout.spread_of(visible.end - 1),
            )
        };

        let focus = layout.spread_of(self.focus.unwrap_or(visible.start));
        let display_scale = self.view.scale() * ui.ctx().pixels_per_point();
        // What is kept is bounded by bytes as much as by spreads: a page costs
        // its size at the display scale. A document whose pages are ready
        // within a frame makes them again for less than a turn would wait, so
        // it keeps only what is on screen. The renderer reports its cost per
        // megapixel, which is what makes the answer hold when a zoom changes
        // how many pixels a page is.
        let frame_ms = ui
            .ctx()
            .input(|i| i.predicted_dt.max(DEFAULT_FRAME_SECONDS))
            * 1000.0;
        let spread_megapixels: f32 = layout
            .spread_pages(focus)
            .map(|page| {
                let size = layout.page_size(page).expect("page in range");
                render_bytes(size, display_scale, max_side) as f32 / 4.0 / 1e6
            })
            .sum();
        let cheap = self
            .render_cost_per_megapixel()
            .is_none_or(|per_megapixel| per_megapixel * spread_megapixels < frame_ms);
        let kept = if cheap {
            KEEP_MIN_SPREADS
        } else {
            kept_spreads(
                self.texture_budget,
                spread_count,
                focus,
                layout,
                display_scale,
                max_side,
            )
        };
        let window = window_keep(spread_count, focus, kept);
        let window = if window.is_empty() {
            visible.clone()
        } else {
            let window = spread_pages(window.start, window.end - 1);
            window.start.min(visible.start)..window.end.max(visible.end)
        };
        // The neighbouring hits' spreads: rendered wherever they are (the
        // window renders only a few spreads ahead and behind), and kept where
        // outside the window.
        let mut ahead: Vec<usize> = Vec::new();
        for page in hit_pages {
            for page in layout.spread_pages(layout.spread_of(page)) {
                if !visible.contains(&page) && !ahead.contains(&page) {
                    ahead.push(page);
                }
            }
        }
        // The places Back and Forward would go to: kept sharp so a jump there
        // is never a thumbnail. The stacks change only on a jump, so
        // recomputing them each frame refreshes the targets then and leaves
        // them be while reading on.
        for point in self.nearest_history_targets() {
            // A saved history entry may be past the end of a shorter version.
            // Layout clamping already keeps out-of-range pages out; this also
            // skips a stale entry whose spread would otherwise keep an
            // in-range neighbour in dual mode.
            if point.page >= layout.page_count() {
                continue;
            }
            for page in layout.spread_pages(layout.spread_of(point.page)) {
                if !visible.contains(&page) && !ahead.contains(&page) {
                    ahead.push(page);
                }
            }
        }
        // The pagelet's page is kept sharp even when it is far from the
        // reader, at the scale the panel draws it.
        let preview = self.pin_preview.as_ref().and_then(|preview| {
            let size = layout.page_size(preview.page)?;
            Some((
                preview.page,
                preview.page_rect.width() / size.width * ui.ctx().pixels_per_point(),
            ))
        });
        // A pagelet whose page is gone (a shorter version arrived) is
        // closed by `pagelet`, later in the same frame.
        if let Some((page, _)) = preview
            && !visible.contains(&page)
            && !ahead.contains(&page)
        {
            ahead.push(page);
        }
        let mut extra: Vec<usize> = ahead
            .iter()
            .copied()
            .filter(|page| !window.contains(page))
            .collect();
        // The pages on screen at the nearest Back and Forward targets: kept so
        // a return is sharp, but not requested, so a jump renders nothing it
        // does not show.
        for point in self.nearest_history_targets() {
            for page in self.view.band_around(&point) {
                if !window.contains(&page) && !extra.contains(&page) {
                    extra.push(page);
                }
            }
        }

        // Visible pages first, then the pagelet's page, then the
        // neighbouring hits' (stepping to one is likely while searching),
        // then the window around the current spread, nearest first and
        // mostly ahead.
        let mut order: Vec<usize> = visible.clone().collect();
        if let Some((page, _)) = preview
            && !visible.contains(&page)
        {
            order.push(page);
        }
        for page in &ahead {
            if !order.contains(page) {
                order.push(*page);
            }
        }
        let keep = Keep { window, extra };
        // Only what would be kept is worth asking for: a page the budget would
        // drop on arrival is a page rendered for nothing.
        for spread in window_order(spread_count, focus, self.direction, PREFETCH_BUDGET) {
            order.extend(
                layout
                    .spread_pages(spread)
                    .filter(|page| !visible.contains(page) && keep.contains(*page)),
            );
        }

        // Set before requesting: the render thread skips pages outside this
        // set, and the tracker forgets them below, so none stays pending.
        self.renderer.set_keep(keep.clone());
        // Pages requested earlier, while scrolling past, wait behind these.
        self.renderer.set_priority(order.clone());

        if display_scale > 0.0 {
            for page in order {
                // A page both on screen and in the pagelet is rendered once,
                // at whichever scale needs more pixels.
                let scale = match preview {
                    Some((previewed, panel_scale)) if previewed == page => {
                        panel_scale.max(if visible.contains(&page) {
                            display_scale
                        } else {
                            0.0
                        })
                    }
                    _ => display_scale,
                };
                let wanted = self.tracker.wanted(page..page + 1, |page| {
                    let size = layout.page_size(page).expect("page in range");
                    render_scale(size, scale, max_side)
                });
                for (page, scale) in wanted {
                    self.renderer.request(RenderRequest { page, scale });
                }
            }
        }
        self.tracker.forget_outside(keep.clone());
        // Also images kept from an earlier version, which the tracker never knew.
        self.textures.retain(|&page, _| keep.contains(page));

        for page in visible.clone() {
            self.links.want(page);
            let search = &self.search_state;
            self.texts.want(page, |page| search.request_text(page));
        }
        // The pages of the highlight being edited: its ends, and a copy
        // across them, wait for their text.
        if let Some(highlight) = self
            .select
            .editing
            .and_then(|index| self.annotations.get(index))
        {
            let search = &self.search_state;
            for page in highlight.pages(&self.locations) {
                self.texts.want(page, |page| search.request_text(page));
            }
        }
        // An end of the selection waiting for its page's text: a drag let go
        // past the pages' edge can leave it on a page out of view.
        if let Some(selection) = self.select.selection {
            let search = &self.search_state;
            for spot in [selection.anchor, selection.focus] {
                if let noido_core::Spot::Waiting(p) = spot {
                    self.texts.want(p.page, |page| search.request_text(page));
                }
            }
        }
        // The pages the reader can reach keep their text; what was wanted
        // longest ago goes when the budget is over, and the text thread
        // forgets it too. What is needed whole stays: a copy's pages, a
        // highlight being edited, a selection's ends.
        let selection = self.select.selection;
        let copying = self.select.copy_pending.and_then(|s| s.pages());
        let editing = self
            .select
            .editing
            .and_then(|index| self.annotations.get(index))
            .map(|highlight| highlight.pages(&self.locations));
        let needed = |page: usize| {
            let ends = selection.is_some_and(|s| {
                [s.anchor, s.focus].iter().any(|spot| match *spot {
                    Spot::At(caret) => caret.page == page,
                    Spot::Waiting(p) => p.page == page,
                })
            });
            ends || copying.as_ref().is_some_and(|pages| pages.contains(&page))
                || editing.as_ref().is_some_and(|pages| pages.contains(&page))
        };
        for page in self.texts.evict(visible.clone(), needed) {
            self.search_state.forget(page);
        }
        // A press that took a handle is not a click on a link under it.
        let on_handle = self
            .select
            .drag
            .is_some_and(|drag| drag.kind == DragKind::Handle);
        // A press on a link is a click on the link, not on a highlight under
        // it; Shift asks for the highlight.
        let on_link = self.select.drag.is_some_and(|drag| {
            layout
                .doc_point(drag.origin.x - content.min.x, drag.origin.y - content.min.y)
                .is_some_and(|p| self.links.at(p.page, p.x, p.y).is_some())
        });
        let shown = select::Pages {
            texts: &self.texts,
            layout,
            locations: &self.locations,
            content,
            viewport: viewport.translate(content.min.to_vec2()),
        };
        let glide = if self.press_stopped_glide {
            select::Glide::Stopped
        } else if self.clicks_after_glide {
            select::Glide::Earlier
        } else {
            select::Glide::None
        };
        self.select
            .update(&shown, ui, &mut self.annotations, on_link, glide);
        self.select.place(&shown);
        let visible_pages = visible.clone();
        // Not over a scroll bar, the sidebar or a popup: the response
        // isn't hovered there. Nor while a menu is open, or during the
        // click that closes one: the hand and the outline would promise a
        // click the menu takes.
        let closing = self.press_in_menu
            && ui.input(|i| i.pointer.primary_down() || i.pointer.primary_released());
        let in_menu = closing || egui::Popup::is_any_open(ui.ctx());
        let hovered = response.hover_pos().filter(|_| !in_menu).and_then(|pos| {
            let p = layout.doc_point(pos.x - content.min.x, pos.y - content.min.y)?;
            visible.contains(&p.page).then_some(())?;
            Some((p.page, self.links.at(p.page, p.x, p.y)?.clone()))
        });

        let painter = ui.painter();
        let hits = &self.search_state.hits;
        let paper = self.paper_tint(ui.ctx());
        let dark = ui.visuals().dark_mode;
        let now = ui.input(|i| i.time);
        let mut fading = false;
        self.note_icons.clear();
        self.note_icon_pages.clear();
        self.drawn_pages.clear();
        self.content_x = (content.min.x, content.min.x + layout.content_width());
        let drafted = self.drafted();
        for page in visible {
            let Some(r) = layout.page_rect(page) else {
                continue;
            };
            let rect = Rect::from_min_size(content.min + vec2(r.x, r.y), vec2(r.width, r.height));
            let spread = layout.spread_pages(layout.spread_of(page));
            let left = spread.len() > 1 && page == spread.start;
            self.drawn_pages.push((page, rect, left));
            fading |= paint_page(
                painter,
                rect,
                self.textures.get(&page),
                self.thumbnail(page),
                self.fades.alpha(page, now),
                paper,
            );
            if self.tracker.failed(page) {
                let stand_in = self.thumbnail(page).is_some();
                paint_failure(painter, rect, stand_in, ui.visuals());
            }
            // The document's highlights, under the selection and the
            // matches. The one being edited follows the selection, so a
            // handle resizes it on screen; while an end of the selection
            // waits for its page's text, it shows the range it has.
            if let PageTextState::Known(text) = self.texts.get(page) {
                for (index, highlight) in self.annotations.items().iter().enumerate() {
                    let editing = self.select.editing == Some(index);
                    let placed = self.select.selection.is_some_and(|s| s.carets().is_some());
                    let range = if editing && placed {
                        self.select
                            .selection
                            .and_then(|s| s.on_page(page, text.char_count()))
                    } else {
                        highlight.on_page(page, text.char_count(), &self.locations)
                    };
                    let (Some(range), Some(colour)) = (range, highlight.colour) else {
                        continue;
                    };
                    let fill = select::highlight_fill(colour, dark);
                    for area in text.rects(range) {
                        let min = rect.min + vec2(area.x, area.y) * layout.scale();
                        let size = vec2(area.width, area.height) * layout.scale();
                        painter.rect_filled(Rect::from_min_size(min, size), 0.0, fill);
                    }
                }
            }
            // Notes' icons, over the highlights they belong to; and the
            // icon of one being written, not yet in the list.
            if let PageTextState::Known(text) = self.texts.get(page) {
                for (index, annotation) in self.annotations.notes().chain(
                    drafted
                        .iter()
                        .map(|(index, annotation)| (*index, annotation)),
                ) {
                    let Some(at) = notes::icon_anchor(annotation, page, text, &self.locations)
                    else {
                        continue;
                    };
                    let anchor = Rect::from_min_size(
                        rect.min + vec2(at.x, at.y) * layout.scale(),
                        vec2(0.0, at.height * layout.scale()),
                    );
                    let icon = notes::icon_rect(anchor);
                    let colour = annotation
                        .colour
                        .map_or(ui.visuals().window_fill, select::swatch_colour);
                    let ink = ui.visuals().text_color();
                    let alpha = if self.cards.lit == Some(index) {
                        1.0
                    } else {
                        notes::ICON_ALPHA
                    };
                    notes::paint_icon(painter, icon, colour, ink, alpha);
                    self.note_icons.push((index, icon));
                    self.note_icon_pages.push(page);
                }
            }
            // The selection, under the matches; a highlight being edited
            // already shows it in its own colour.
            if self.select.editing.is_none()
                && let Some(selection) = &self.select.selection
                && let PageTextState::Known(text) = self.texts.get(page)
                && let Some(range) = selection.on_page(page, text.char_count())
            {
                let fill = ui
                    .visuals()
                    .selection
                    .bg_fill
                    .gamma_multiply(SELECTION_OPACITY);
                for area in text.rects(range) {
                    let min = rect.min + vec2(area.x, area.y) * layout.scale();
                    let size = vec2(area.width, area.height) * layout.scale();
                    painter.rect_filled(Rect::from_min_size(min, size), 0.0, fill);
                }
            }
            // Matches over the page, the current one stronger.
            let first = hits.first_on(page).unwrap_or(0);
            let warning = ui.visuals().warn_fg_color;
            for (i, hit) in hits.on_page(page).iter().enumerate() {
                let fill = if hits.current() == Some(first + i) {
                    search::current_fill(warning)
                } else {
                    search::highlight_fill(warning)
                };
                for area in &hit.text.rects {
                    let min = rect.min + vec2(area.x, area.y) * layout.scale();
                    let size = vec2(area.width, area.height) * layout.scale();
                    painter.rect_filled(Rect::from_min_size(min, size), 0.0, fill);
                }
            }
        }

        if fading {
            ui.ctx().request_repaint();
        }

        // The selection's handles: a stem along each end's caret and a
        // knob below it.
        let colour = ui.visuals().selection.bg_fill;
        for (line, knob) in self.select.caret_lines.iter().zip(self.select.handles) {
            if let (Some((top, bottom)), Some(knob)) = (line, knob) {
                painter.line_segment([*top, *bottom], egui::Stroke::new(2.0, colour));
                painter.circle_filled(knob, select::HANDLE_RADIUS, colour);
            }
        }

        if let Some((page, link)) = hovered
            && let Some(r) = layout.page_rect(page)
        {
            let origin = content.min + vec2(r.x, r.y);
            let stroke = egui::Stroke::new(LINK_OUTLINE_WIDTH, ui.visuals().hyperlink_color);
            for area in &link.areas {
                let min = origin + vec2(area.x, area.y) * layout.scale();
                let size = vec2(area.width, area.height) * layout.scale();
                painter.rect_stroke(
                    Rect::from_min_size(min, size),
                    2.0,
                    stroke,
                    egui::StrokeKind::Outside,
                );
            }
            // Shift+click with a selection extends it instead.
            let extends = ui.input(|i| i.modifiers.shift) && self.select.selection.is_some();
            let on_note = response
                .interact_pointer_pos()
                .is_some_and(|pos| self.note_at(pos).is_some());
            if response.clicked()
                && !extends
                && !on_handle
                && !on_note
                && !placing
                && !self.press_stopped_glide
            {
                self.clicked_link = Some(link.clone());
            }
            if let noido_engine::LinkTarget::Web(uri) = &link.target {
                crate::theme::hover_text_at_pointer(response, crate::links::shown(uri));
            }
            self.hovered_link = Some(link);
        }

        if let Some((page, area, opacity)) = self.links.flash(ui.input(|i| i.time))
            && visible_pages.contains(&page)
            && let Some(r) = layout.page_rect(page)
        {
            let origin = content.min + vec2(r.x, r.y);
            let colour = ui.visuals().hyperlink_color.gamma_multiply(opacity);
            let min = origin + vec2(area.x, area.y) * layout.scale();
            let size = vec2(area.width, area.height) * layout.scale();
            painter.rect_stroke(
                Rect::from_min_size(min, size),
                2.0,
                egui::Stroke::new(FLASH_OUTLINE_WIDTH, colour),
                egui::StrokeKind::Outside,
            );
            ui.ctx().request_repaint();
        }

        // Timed out whether or not its page is shown.
        if let Some((edge, Some(start))) = self.screen_edge {
            let elapsed = ui.input(|i| i.time) - start;
            if elapsed >= FLASH_SECONDS {
                self.screen_edge = None;
            } else if let Some(r) = layout.page_rect(edge.page) {
                let opacity = (1.0 - elapsed / FLASH_SECONDS) as f32;
                let colour = ui.visuals().hyperlink_color.gamma_multiply(opacity);
                let y = content.min.y + r.y + edge.y * layout.scale();
                let row = layout.spread_pages(layout.spread_of(edge.page));
                for page in row.filter_map(|page| layout.page_rect(page)) {
                    let left = content.min.x + page.x;
                    painter.line_segment(
                        [pos2(left, y), pos2(left + page.width, y)],
                        egui::Stroke::new(FLASH_OUTLINE_WIDTH, colour),
                    );
                }
                ui.ctx().request_repaint();
            }
        }
        if let Some(mode) = view_mode {
            self.pending_view_mode = Some(mode);
            ui.ctx().request_repaint();
        }
        if let Some((page, rotation)) = turn {
            self.set_rotation(page, rotation);
        }
    }

    /// The note whose icon is at `pos`, as last drawn; the newest of
    /// several.
    fn note_at(&self, pos: egui::Pos2) -> Option<usize> {
        notes::note_at(&self.note_icons, pos)
    }

    /// Takes a press on the pages: what its drag will do is decided now,
    /// before the pages' scroll area decides whether to pan.
    fn start_drag(&mut self, ctx: &egui::Context) {
        if self.page_open() {
            return;
        }
        let (pressed, origin, shift) = ctx.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.press_origin(),
                i.modifiers.shift,
            )
        });
        let Some(origin) = origin.filter(|_| pressed) else {
            return;
        };
        // Hovered as of last frame: the scroll bars and the sidebar's edge
        // lie over the pages' rect.
        let on_pages = self.select.pages_hovered
            && self
                .last_scroll
                .is_some_and(|last| last.inner.contains(origin))
            && !egui::Popup::is_any_open(ctx)
            && !self.select.bar_rect.is_some_and(|bar| bar.contains(origin));
        // A press on a note's icon is the note's, not the text's; one on
        // a card is the card's.
        let note = self.note_at(origin).filter(|_| on_pages);
        self.cards.pressed = note.filter(|&i| i != notes::NEW);
        if on_pages && !self.placing_note && note.is_none() && self.cards.card_at(origin).is_none()
        {
            let handle = self.select.handle_at(origin);
            self.select.drag = Some(select::Drag {
                kind: drag_kind(self.select.tool, shift, handle.is_some()),
                origin,
                moved: false,
                started: false,
                handle,
                shift,
            });
        }
    }

    /// While a selection drag is near or past the pages' edge, scrolls
    /// toward it: faster the nearer the edge, and faster the longer held.
    fn edge_scroll(&mut self, ctx: &egui::Context) {
        let speed = self.edge_speed(ctx);
        if speed == (0.0, 0.0) {
            self.select.edge_since = None;
            return;
        }
        let (vx, vy) = speed;
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        let (x, y) = self.view.offset();
        self.view.scrolled_to(x + vx * dt, y + vy * dt);
        ctx.request_repaint();
    }

    /// How fast a selection drag scrolls the pages now, per axis; starts
    /// timing the hold when the pointer reaches the band.
    fn edge_speed(&mut self, ctx: &egui::Context) -> (f32, f32) {
        let Some(drag) = self.select.drag else {
            return (0.0, 0.0);
        };
        if drag.kind == DragKind::Pan || !drag.moved {
            return (0.0, 0.0);
        }
        let (Some(last), Some(pos)) = (self.last_scroll, ctx.input(|i| i.pointer.latest_pos()))
        else {
            return (0.0, 0.0);
        };
        let r = last.inner;
        let viewport = (r.min.x, r.min.y, r.max.x, r.max.y);
        if noido_core::edge_scroll((pos.x, pos.y), viewport, 0.0) == (0.0, 0.0) {
            return (0.0, 0.0);
        }
        let now = ctx.input(|i| i.time);
        let since = *self.select.edge_since.get_or_insert(now);
        noido_core::edge_scroll((pos.x, pos.y), viewport, (now - since) as f32)
    }

    /// Puts the selected text on the clipboard; if a page's text in it is
    /// still to come, asks for it and copies once it's there.
    fn copy_selection(&mut self, ctx: &egui::Context) {
        let Some(selection) = self.select.selection else {
            self.select.copy_pending = None;
            return;
        };
        let texts = &self.texts;
        match selection.text(|page| texts.get(page)) {
            Some(text) => {
                self.select.copy_pending = None;
                if !text.is_empty() {
                    ctx.copy_text(text);
                }
            }
            None => {
                self.select.copy_pending = Some(selection);
                if let Some(pages) = selection.pages() {
                    let search = &self.search_state;
                    for page in pages {
                        self.texts.want(page, |page| search.request_text(page));
                    }
                }
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
    }

    /// The small bar by where the mouse let go, once the drag is over.
    fn selection_bar(&mut self, ctx: &egui::Context, parent: Option<&eframe::Frame>) {
        self.select.bar_rect = None;
        self.select.swatches = [None; select::SWATCH_COUNT];
        self.select.delete_rect = None;
        self.select.note_rect = None;
        if self.select.drag.is_some() || self.page_open() {
            return;
        }
        let Some(last) = self.last_scroll else {
            return;
        };
        // The bar hangs from where the mouse let go, or failing that from
        // the selection's end.
        let (top, bottom) = match self.select.bar_at {
            Some(at) => {
                if !last.inner.contains(at) {
                    return;
                }
                (at, at)
            }
            None => {
                let Some((top, bottom)) = self.select.caret_lines[1] else {
                    return;
                };
                if !last.inner.contains(top.lerp(bottom, 0.5)) {
                    return;
                }
                (top, bottom)
            }
        };
        let (pos, pivot) = select::bar_place(
            (top, bottom),
            self.select.caret_lines,
            last.inner,
            ctx.content_rect(),
            self.select.bar_size.unwrap_or(SELECTION_BAR_ESTIMATE),
            SELECTION_BAR_GAP,
            self.select.bar_end(),
        );
        let mut copy = false;
        let mut clicked = None;
        let mut delete = false;
        let mut note = false;
        // The colour of the highlight being edited, ringed in the bar.
        let selected = self
            .select
            .editing
            .and_then(|index| self.annotations.get(index));
        let shown = egui::Area::new(egui::Id::unique("selection-bar"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .pivot(pivot)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    // The bar stands about SELECTION_BAR_HEIGHT tall, its
                    // frame's margins and all: the colour buttons set the row's
                    // height and the text buttons centre in it.
                    let margins = ui.spacing().menu_margin;
                    let row =
                        (SELECTION_BAR_HEIGHT - f32::from(margins.top) - f32::from(margins.bottom))
                            .max(select::SWATCH_SIZE);
                    ui.horizontal(|ui| {
                        ui.set_min_height(row);
                        copy = ui.button("Copy").clicked();
                        for (i, colour) in HighlightColour::ALL.into_iter().enumerate() {
                            let (rect, response) = ui.allocate_exact_size(
                                Vec2::splat(select::SWATCH_SIZE),
                                Sense::click(),
                            );
                            // Above the bar, not just above the swatch: the
                            // swatch sits centred in the bar's taller row, so
                            // the tooltip lifts by the frame's padding and the
                            // row's slack, and by the bar's own gap.
                            let name = select::colour_name(colour);
                            let slack = (row - select::SWATCH_SIZE) / 2.0;
                            let gap = f32::from(margins.top) + slack + SELECTION_BAR_GAP;
                            let mut tip = egui::Tooltip::for_enabled(&response);
                            tip.popup = tip.popup.align(egui::RectAlign::TOP).gap(gap);
                            tip.show(|ui| ui.label(name));
                            let centre = rect.center();
                            let stroke = ui.visuals().widgets.hovered.fg_stroke;
                            ui.painter().circle_filled(
                                centre,
                                select::SWATCH_RADIUS,
                                select::swatch_colour(colour),
                            );
                            if response.hovered() {
                                ui.painter()
                                    .circle_stroke(centre, select::SWATCH_RADIUS, stroke);
                            }
                            if selected.is_some_and(|h| h.colour == Some(colour)) {
                                let ring = ui.visuals().selection.stroke;
                                ui.painter().circle_stroke(
                                    centre,
                                    select::SWATCH_RADIUS + 2.0,
                                    ring,
                                );
                            }
                            if response.clicked() {
                                clicked = Some(colour);
                            }
                            self.select.swatches[i] = Some(rect);
                        }
                        let response = ui.button("Note");
                        note = response.clicked();
                        self.select.note_rect = Some(response.rect);
                        // Always there, so the bar keeps its width as
                        // a highlight is made or selected; it acts only
                        // on a highlight being edited.
                        let response =
                            ui.add_enabled(selected.is_some(), egui::Button::new("Delete"));
                        delete = response.clicked();
                        self.select.delete_rect = Some(response.rect);
                    });
                });
            });
        self.select.bar_rect = Some(shown.response.rect);
        // Placed with a size that was out, so place it again.
        let size = shown.response.rect.size();
        if self.select.bar_size != Some(size) {
            self.select.bar_size = Some(size);
            ctx.request_repaint();
        }
        if copy {
            self.apply(ctx, parent, Action::Copy);
        }
        if let Some(colour) = clicked {
            self.last_colour = colour;
            // A swatch recolours the highlight being edited, or makes one
            // of the selection and keeps it selected, so the bar stays
            // open on it.
            if let Some(index) = self.select.editing {
                self.annotations.set_colour(index, colour);
            } else {
                self.select.editing = self.highlight_selection(colour);
            }
        }
        if note {
            // The note of the highlight being edited, or of one made of the
            // selection in the colour last picked: the bar gives way to
            // its card.
            let index = match self.select.editing {
                Some(index) => Some(index),
                None => self.highlight_selection(self.last_colour),
            };
            if let Some(index) = index {
                self.select.clear();
                if let Some(index) = self.cards.write(index, &mut self.annotations) {
                    self.cards.focus = Some(index);
                }
            }
        }
        if delete && let Some(index) = self.select.editing {
            self.annotations.remove(index);
            self.cards.removed(index);
            self.select.clear();
        }
    }

    /// Makes the selection a highlight in `colour`, and anchors it; its
    /// index, or `None` with nothing selected.
    fn highlight_selection(&mut self, colour: HighlightColour) -> Option<usize> {
        let (start, end) = self.select.selection.and_then(|s| s.carets())?;
        if start >= end {
            return None;
        }
        let highlight = Annotation::from_carets(start, end, colour, &self.locations)?;
        let index = self.annotations.add(highlight)?;
        self.anchor(true, false);
        Some(index)
    }

    /// Where a note placed at `p` goes: the caret there, on a page whose
    /// text is known and has some; `None` elsewhere.
    fn note_location(
        &self,
        layout: &noido_core::Layout,
        p: noido_core::DocPoint,
    ) -> Option<noido_core::Location> {
        let size = layout.page_size(p.page)?;
        let inside = (0.0..=size.width).contains(&p.x) && (0.0..=size.height).contains(&p.y);
        let PageTextState::Known(text) = self.texts.get(p.page) else {
            return None;
        };
        if !inside || text.char_count() == 0 {
            return None;
        }
        let char = text.caret_at(p.x, p.y)?;
        self.locations.location(p.page, char)
    }

    /// The note being written that has no icon of its own yet: a new
    /// note's, or a highlight's first; keyed as its card is.
    fn drafted(&self) -> Option<(usize, Annotation)> {
        let draft = self.cards.draft.as_ref()?;
        match draft.target {
            notes::DraftTarget::Note(index) => self
                .annotations
                .get(index)
                .filter(|a| a.note.is_none())
                .map(|a| (index, a.clone())),
            notes::DraftTarget::NewSpot(at) => Some((
                notes::NEW,
                Annotation {
                    colour: draft.colour,
                    ..Annotation::spot(at, noido_core::Note::new(""))
                },
            )),
        }
    }

    /// The note cards: a click on an icon opens or closes its card,
    /// hovering one peeks at it; then each card shown, with its colours,
    /// Delete, close and text.
    fn note_cards(&mut self, ctx: &egui::Context) {
        let (pointer, released, origin, now) = ctx.input(|i| {
            (
                i.pointer.hover_pos(),
                i.pointer.primary_released(),
                i.pointer.press_origin(),
                i.time,
            )
        });
        if released && let Some(index) = self.cards.pressed.take() {
            let threshold = ctx.options(|o| o.input_options.max_click_dist);
            let click = match (origin, pointer) {
                (Some(origin), Some(at)) => (at - origin).length() <= threshold,
                _ => true,
            };
            if click && pointer.and_then(|at| self.note_at(at)) == Some(index) {
                if self.settings.show_notes {
                    self.hide_or_show(index);
                } else {
                    self.cards.toggle(index, &mut self.annotations);
                }
            }
        }
        // Peeking: the icon under the pointer, kept while the pointer is
        // on its card, and for a moment after it leaves both.
        // A note being made has its card already, and no note to open.
        let on_icon = pointer
            .and_then(|at| self.note_at(at))
            .filter(|&i| i != notes::NEW);
        // A card is cut off at the edge of the pages: beyond it the
        // pointer is on the bars, not the card.
        let in_view = |at: &egui::Pos2| self.last_scroll.is_some_and(|l| l.inner.contains(*at));
        let on_card = pointer
            .filter(in_view)
            .and_then(|at| self.cards.card_at(at));
        self.cards.lit = on_card.or(on_icon);
        match on_icon {
            Some(index)
                if !self.cards.open.contains(&index)
                    && !self.laid_out(index)
                    && !self.page_open() =>
            {
                self.cards.peek = Some(index);
                self.cards.peek_left = None;
            }
            _ => {
                if let Some(peek) = self.cards.peek {
                    let held = self.cards.dragging.is_some_and(|(i, ..)| i == peek);
                    if held || on_card == Some(peek) || on_icon == Some(peek) {
                        self.cards.peek_left = None;
                    } else {
                        let left = *self.cards.peek_left.get_or_insert(now);
                        if now - left > notes::PEEK_GRACE {
                            self.cards.peek = None;
                            self.cards.peek_left = None;
                        } else {
                            ctx.request_repaint();
                        }
                    }
                }
            }
        }
        self.cards.controls.clear();
        if self.page_open() {
            return;
        }
        let Some(view) = self.last_scroll.map(|last| last.inner) else {
            return;
        };
        self.settle_cards();
        if self
            .cards
            .pinned
            .is_some_and(|(i, _)| !self.cards.draft_is(i))
        {
            self.cards.pinned = None;
        }
        // With every card shown, the layout places them; a peek at a hidden
        // one, and a note being made, are drawn by their icons as before.
        let places = if self.settings.show_notes {
            self.card_places(ctx, view)
        } else {
            Vec::new()
        };
        let mut shown: Vec<usize> = places.iter().map(|(i, ..)| *i).collect();
        for index in self.cards.shown() {
            let extra = !self.settings.show_notes
                || index == notes::NEW
                || self.cards.peek == Some(index)
                || self.cards.draft_is(index);
            if extra && !shown.contains(&index) {
                shown.push(index);
            }
        }
        for index in shown {
            let place = places.iter().find(|(i, ..)| *i == index);
            // A peek at a hidden card beside a margin keeps the margin's
            // rule too: no place of its own, and no A.
            let in_margin = match place {
                Some((.., margin)) => *margin,
                None => self.settings.show_notes && self.beside_a_margin(index, view),
            };
            self.note_card(ctx, index, view, place.map(|(_, r, _)| *r), in_margin);
            // The indices after a removed spot have moved: the rest are
            // drawn next frame, where they are then.
            if !self.cards.gone.is_empty() {
                self.settle_cards();
                ctx.request_repaint();
                break;
            }
        }
        if std::mem::take(&mut self.cards.commit_later) {
            self.cards.commit(&mut self.annotations);
        }
        self.settle_cards();
    }

    /// What the cards' commits did, carried to the rest of the window: a
    /// spot taken away moves the selection with the indices after it; a
    /// note made is anchored.
    fn settle_cards(&mut self) {
        for index in std::mem::take(&mut self.cards.gone) {
            self.select.removed(index);
        }
        if std::mem::take(&mut self.cards.added) {
            self.anchor(true, false);
        }
    }

    /// Whether `index`'s card is placed by the layout: every card shown,
    /// and this one not hidden.
    fn laid_out(&self, index: usize) -> bool {
        self.settings.show_notes && index != notes::NEW && !self.cards.hidden.contains(&index)
    }

    /// With every card shown, a click on `index`'s icon: hides its card,
    /// writing it first, or shows it again.
    fn hide_or_show(&mut self, index: usize) {
        if let Some(at) = self.cards.hidden.iter().position(|&i| i == index) {
            self.cards.hidden.remove(at);
            if self.cards.peek == Some(index) {
                self.cards.peek = None;
            }
        } else {
            let before = self.annotations.items().len();
            self.cards.close(index, &mut self.annotations);
            // Writing it may have taken an emptied spot away, and `index`
            // with it: then there is nothing to hide. What was taken is left
            // for the caller to settle.
            if self.annotations.items().len() == before {
                self.cards.hidden.push(index);
            }
        }
    }

    /// The cards opened by hand and hidden one by one, forgotten, what is
    /// being written written first: Show notes was switched.
    fn cards_afresh(&mut self) {
        self.cards.commit(&mut self.annotations);
        self.settle_cards();
        self.cards.open.clear();
        self.cards.hidden.clear();
        self.cards.peek = None;
    }

    /// Shift+N: every card shown, or none. Either way the cards open by
    /// hand and hidden one by one start afresh. Remembered in the settings,
    /// unless the file is a newer noido's.
    fn toggle_notes(&mut self) {
        self.cards_afresh();
        let on = !self.settings.show_notes;
        self.settings.show_notes = on;
        let Some(file) = &self.settings_file else {
            return;
        };
        // Another window may have saved since: keep what it saved.
        let mut saved = match file.load() {
            Ok(settings) => settings,
            Err(LoadError::Version(_)) => return,
            Err(LoadError::Io(_) | LoadError::Syntax(_)) => self.settings,
        };
        saved.show_notes = on;
        if file.save(&saved).is_ok()
            && let Some(requests) = &self.requests
        {
            requests.send(crate::shell::Request::SettingsSaved(saved));
        }
    }

    /// Whether `index`'s icon is on a page drawn with margin room beside it.
    fn beside_a_margin(&self, index: usize, view: Rect) -> bool {
        let Some(page) = self
            .note_icons
            .iter()
            .zip(&self.note_icon_pages)
            .find(|((i, _), _)| *i == index)
            .map(|(_, &page)| page)
        else {
            return false;
        };
        self.drawn_pages.iter().any(|&(p, rect, left)| {
            p == page
                && noido_core::note_layout::has_margin(
                    &laid_page(p, rect, left),
                    (view.min.x, view.max.x),
                )
        })
    }

    /// Where every laid-out card goes this frame, from the icons and pages
    /// just drawn, and whether it is in a margin.
    fn card_places(&self, ctx: &egui::Context, view: Rect) -> Vec<(usize, Rect, bool)> {
        use noido_core::note_layout::{Area, LaidCard, LaidPage, has_margin, lay_out};
        let area = |r: Rect| Area {
            x: r.min.x,
            y: r.min.y,
            width: r.width(),
            height: r.height(),
        };
        let pages: Vec<LaidPage> = self
            .drawn_pages
            .iter()
            .map(|&(page, rect, left)| laid_page(page, rect, left))
            .collect();
        let view_x = (view.min.x, view.max.x);
        let margin = |page: usize| {
            pages
                .iter()
                .any(|p| p.page == page && has_margin(p, view_x))
        };
        let height = |index: usize, width: f32| {
            let note = self.annotations.get(index).and_then(|a| a.note.as_ref());
            if let Some([_, h]) = note.and_then(|n| n.size) {
                return h;
            }
            let text = match &self.cards.draft {
                Some(draft) if self.cards.draft_is(index) => draft.text.as_str(),
                _ => note.map_or("", |n| n.text.as_str()),
            };
            // A card in a margin has no A.
            let page = self
                .note_icons
                .iter()
                .zip(&self.note_icon_pages)
                .find(|((i, _), _)| *i == index)
                .map(|(_, &page)| page);
            notes::card_height(ctx, text, width, !page.is_some_and(margin))
        };
        // Kept where they are: a card moved by hand on a page without a
        // margin (in a margin, cards are always placed for it), the one
        // being written, and a note being made, hanging from its icon.
        let making = self
            .cards
            .draft
            .as_ref()
            .is_some_and(|d| matches!(d.target, notes::DraftTarget::NewSpot(_)));
        let cards: Vec<LaidCard> = self
            .note_icons
            .iter()
            .zip(&self.note_icon_pages)
            .filter(|((index, _), _)| self.laid_out(*index) || (*index == notes::NEW && making))
            .map(|(&(index, icon), &page)| {
                let note = self.annotations.get(index).and_then(|a| a.note.as_ref());
                let width = note
                    .and_then(|n| n.size)
                    .map_or(notes::CARD_SIZE.x, |[w, _]| w);
                let from = match self.cards.pinned {
                    Some((i, at)) if i == index => Some(at),
                    _ if index == notes::NEW => {
                        let size = vec2(width, height(index, width));
                        Some(notes::card_rect(icon, size, None, view).min - icon.min)
                    }
                    _ if margin(page) => None,
                    _ => note.and_then(|n| n.offset).map(|[x, y]| vec2(x, y)),
                };
                let fixed = from.map(|from| Area {
                    x: icon.min.x + from.x,
                    y: icon.min.y + from.y,
                    width,
                    height: height(index, width),
                });
                LaidCard {
                    key: index,
                    page,
                    icon: area(icon),
                    width,
                    fixed,
                }
            })
            .collect();
        let page_of = |index: usize| cards.iter().find(|c| c.key == index).map(|c| c.page);
        lay_out(&pages, &cards, view_x, self.content_x, height)
            .into_iter()
            .map(|(index, a)| {
                let rect = Rect::from_min_size(pos2(a.x, a.y), vec2(a.width, a.height));
                (index, rect, page_of(index).is_some_and(margin))
            })
            .collect()
    }

    /// One note's card, by its icon, inside `view`; at `place` when the
    /// layout put it there, which is `in_margin` beside its page.
    fn note_card(
        &mut self,
        ctx: &egui::Context,
        index: usize,
        view: Rect,
        place: Option<Rect>,
        in_margin: bool,
    ) {
        let Some(icon) = self
            .note_icons
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, r)| *r)
        else {
            return;
        };
        // A note being made has no annotation yet: its draft stands in.
        let new = index == notes::NEW;
        let (note, colour) = if new {
            let Some(draft) = &self.cards.draft else {
                return;
            };
            (None, draft.colour)
        } else {
            let Some(annotation) = self.annotations.get(index) else {
                return;
            };
            (annotation.note.clone(), annotation.colour)
        };
        let size = note
            .as_ref()
            .and_then(|n| n.size)
            .map_or(notes::CARD_SIZE, |[w, h]| vec2(w, h));
        // Beside a margin a card has no place of its own.
        let offset = note
            .as_ref()
            .and_then(|n| n.offset)
            .filter(|_| !in_margin)
            .map(|[x, y]| vec2(x, y));
        let text_id = self.cards.field_id(index);
        let key = self.cards.key(index);
        // Writing starts when the field takes focus: the draft holds the
        // text until it lets go.
        if !new && ctx.memory(|m| m.has_focus(text_id)) && !self.cards.draft_is(index) {
            if self.cards.draft.is_some() {
                // Another note's draft is written once every card is drawn
                // (it may take a spot away and move this index); this one
                // starts next frame. Drawn meanwhile, the field keeps focus.
                self.cards.commit_later = true;
            } else if self.cards.write(index, &mut self.annotations) != Some(index) {
                return;
            }
        }
        let mut text = match &self.cards.draft {
            Some(draft) if self.cards.draft_is(index) => draft.text.clone(),
            _ => note.as_ref().map(|n| n.text.clone()).unwrap_or_default(),
        };
        // A drag under way shows where the card goes; it is written to the
        // note, as one change, when the button comes up.
        let (moved, grown) = match self.cards.dragging {
            Some((i, notes::Drag::Move, by)) if i == index => (by, Vec2::ZERO),
            Some((i, notes::Drag::Resize, by)) if i == index => (Vec2::ZERO, by),
            _ => (Vec2::ZERO, Vec2::ZERO),
        };
        let resizing = self
            .cards
            .dragging
            .is_some_and(|(i, d, _)| i == index && d == notes::Drag::Resize);
        // A card given a size is that size, and so is one the layout
        // placed; until then it fits its text, up to the default.
        let exact = resizing || place.is_some() || note.as_ref().is_some_and(|n| n.size.is_some());
        let size = if resizing {
            (self.cards.resize_from + grown).max(notes::CARD_MIN)
        } else if let Some(place) = place {
            place.size()
        } else {
            size
        };
        // Out of view with its icon, rather than held at the edge; a laid
        // out card shows while it is in view itself.
        if !view.intersects(place.unwrap_or(icon)) {
            return;
        }
        // Moved from where it stands, and kept in view while moving; a laid
        // out card scrolls with its page, so it isn't held in view.
        let at = if let Some(place) = place {
            Rect::from_min_size(place.min + moved, size)
        } else {
            let placed = notes::card_rect(icon, size, offset, view);
            if moved == Vec2::ZERO {
                placed
            } else {
                notes::card_rect(icon, size, Some(placed.min - icon.min + moved), view)
            }
        };
        // In a margin the layout places it, wherever it is dragged.
        let movable = !new && !in_margin && (self.cards.open.contains(&index) || place.is_some());
        // Lit while the card is where it would go by itself, at its own
        // size; a click puts it back there.
        let auto_lit = note
            .as_ref()
            .is_some_and(|n| n.offset.is_none() && n.size.is_none());
        let with_auto = !new && !in_margin;
        let mut auto = None;
        let mut header = None;
        let mut grip = None;
        let stroke = match colour {
            Some(colour) => egui::Stroke::new(2.0, select::swatch_colour(colour)),
            None => ctx.global_style().visuals.window_stroke,
        };
        let mut chosen = None;
        let (mut delete, mut close, mut to_auto) = (false, false, false);
        let mut parts = None;
        let mut field = None;
        let mut scrolls = false;
        let one_row = notes::header_fits(ctx, size.x, with_auto);
        // Cut off at the edges of the pages, as the pages are, rather than
        // drawn over the bars: a laid-out card scrolls with its page. Its
        // presses are cut there too. Not pushed back in view.
        let shown = egui::Area::new(egui::Id::unique("note-card").with(key))
            .order(egui::Order::Foreground)
            .constrain_to(view)
            .constrain(false)
            .fixed_pos(at.min)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .stroke(stroke)
                    .show(ui, |ui| {
                        // The frame's margin and stroke are inside the size.
                        let extra =
                            ui.spacing().menu_margin.sum() + Vec2::splat(2.0 * stroke.width);
                        let inner = size.x - extra.x;
                        ui.set_width(inner);
                        if exact {
                            ui.set_min_height(size.y - extra.y);
                        }
                        // The minimum height stretches the min rect: the
                        // header is measured by the cursor instead.
                        let top = ui.cursor().min.y;
                        // Under the colours and buttons, which take their
                        // own clicks: a drag anywhere else on it moves it.
                        if movable {
                            let row = Rect::from_min_size(ui.cursor().min, vec2(inner, 20.0));
                            header = Some(ui.interact(
                                row,
                                ui.scope_id().with("note-header"),
                                Sense::drag(),
                            ));
                        }
                        let mut swatches = [Rect::NOTHING; 5];
                        let (mut delete_rect, mut close_rect) = (Rect::NOTHING, Rect::NOTHING);
                        let mut buttons = |ui: &mut egui::Ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let response = ui.button("×");
                                    close = response.clicked();
                                    close_rect = response.rect;
                                    let response = ui.button("Delete");
                                    delete = response.clicked();
                                    delete_rect = response.rect;
                                    if with_auto {
                                        let response = ui
                                            .add(egui::Button::new("A").selected(auto_lit))
                                            .on_hover_text("Place automatically");
                                        to_auto = response.clicked();
                                        auto = Some((response.rect, auto_lit));
                                    }
                                },
                            );
                        };
                        ui.horizontal(|ui| {
                            for (i, swatch) in HighlightColour::ALL.into_iter().enumerate() {
                                let (rect, response) =
                                    ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                                ui.painter().circle_filled(
                                    rect.center(),
                                    6.0,
                                    select::swatch_colour(swatch),
                                );
                                if colour == Some(swatch) {
                                    let ring = ui.visuals().selection.stroke;
                                    ui.painter().circle_stroke(rect.center(), 8.0, ring);
                                }
                                if response.clicked() {
                                    chosen = Some(swatch);
                                }
                                swatches[i] = rect;
                            }
                            if one_row {
                                buttons(ui);
                            }
                        });
                        // Too narrow for both: the buttons below the colours.
                        if !one_row {
                            ui.horizontal(|ui| buttons(ui));
                        }
                        // A laid-out card is exactly its place, so it
                        // overlaps no other: its text gets what is left.
                        let room = if place.is_some() {
                            let used = ui.cursor().min.y - top;
                            (size.y - extra.y - used).max(0.0)
                        } else {
                            (size.y - extra.y - ui.min_rect().height()).max(40.0)
                        };
                        let text_area = egui::ScrollArea::vertical()
                            .max_height(room)
                            .min_scrolled_height(room.min(64.0))
                            .auto_shrink([false, !exact])
                            .show(ui, |ui| {
                                let response = ui.add(
                                    egui::TextEdit::multiline(&mut text)
                                        .id(text_id)
                                        .frame(egui::Frame::NONE)
                                        .desired_rows(2)
                                        .desired_width(f32::INFINITY),
                                );
                                field = Some(response);
                            });
                        scrolls = text_area.content_size.y > text_area.inner_rect.height() + 0.5;
                        parts = Some((swatches, delete_rect, close_rect));
                    });
                // A note not yet made has nowhere to keep a size.
                if new {
                    return;
                }
                let corner = ui.min_rect().max;
                let rect = Rect::from_min_max(corner - Vec2::splat(notes::GRIP_SIZE), corner);
                let response = ui.interact(rect, ui.scope_id().with("note-grip"), Sense::drag());
                let ink = ui.visuals().weak_text_color();
                for k in [4.0, 8.0] {
                    ui.painter().line_segment(
                        [
                            pos2(corner.x - k, corner.y - 2.0),
                            pos2(corner.x - 2.0, corner.y - k),
                        ],
                        egui::Stroke::new(1.0, ink),
                    );
                }
                grip = Some(response);
            });
        let card = shown.response.rect;
        let grip_rect = grip.as_ref().map_or(Rect::NOTHING, |g| g.rect);
        // A moved or laid-out card is tied to its icon by a line; a note
        // being made hangs from it.
        if (place.is_some() && !new) || offset.is_some() || moved != Vec2::ZERO {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Middle,
                egui::Id::unique("note-lines"),
            ));
            // Over the pages only, never the bars around them.
            let painter = painter.with_clip_rect(painter.clip_rect().intersect(view));
            let from = icon.center();
            painter.line_segment(
                [from, card.clamp(from)],
                egui::Stroke::new(1.0, stroke.color),
            );
        }
        for (response, drag) in [(header, notes::Drag::Move), (grip, notes::Drag::Resize)] {
            let Some(response) = response else { continue };
            if response.drag_started() && drag == notes::Drag::Resize {
                self.cards.resize_from = card.size();
            }
            if response.dragged() {
                let by = match self.cards.dragging {
                    Some((i, d, by)) if i == index && d == drag => by,
                    _ => Vec2::ZERO,
                };
                self.cards.dragging = Some((index, drag, by + response.drag_delta()));
            }
            if response.drag_stopped() && self.cards.dragging.is_some_and(|(i, ..)| i == index) {
                self.cards.dragging = None;
                let stored_size = note.as_ref().and_then(|n| n.size);
                let stored_offset = note.as_ref().and_then(|n| n.offset);
                match drag {
                    notes::Drag::Move => {
                        let offset = at.min - icon.min;
                        self.annotations
                            .set_card(index, stored_size, Some([offset.x, offset.y]));
                    }
                    notes::Drag::Resize => {
                        self.annotations
                            .set_card(index, Some([size.x, size.y]), stored_offset);
                    }
                }
            }
        }
        if let (Some((swatches, delete_rect, close_rect)), Some(field)) = (parts, &field) {
            self.cards.controls.push((
                index,
                notes::Controls {
                    card,
                    text: field.rect,
                    delete: delete_rect,
                    close: close_rect,
                    swatches,
                    grip: grip_rect,
                    scrolls,
                    auto,
                    layer: shown.response.layer_id,
                },
            ));
        }
        if let Some(field) = &field
            && place.is_some()
            && field.has_focus()
            && self.cards.draft_is(index)
            && self.cards.pinned.is_none_or(|(i, _)| i != index)
        {
            // Writing began: the layout keeps the card where it is.
            self.cards.pinned = Some((index, card.min - icon.min));
        }
        if let Some(field) = field {
            if self.cards.focus == Some(index) {
                self.cards.focus = None;
                field.request_focus();
            }
            if field.changed() {
                // Typed before its draft started: start it now, keeping
                // the keys; a moved index is drawn where it is next frame.
                let at = if self.cards.draft_is(index) {
                    Some(index)
                } else if new {
                    None
                } else {
                    self.cards.write(index, &mut self.annotations)
                };
                if let Some(draft) = self.cards.draft.as_mut().filter(|_| at.is_some()) {
                    draft.text = text;
                }
                if at != Some(index) {
                    return;
                }
            }
            if field.lost_focus() && self.cards.draft_is(index) {
                // Esc closes the card, which writes it.
                if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close = true;
                } else {
                    self.cards.commit_later = true;
                }
            }
        }
        if new {
            // Its colour waits in the draft; Delete drops it, × writes it.
            if let Some(colour) = chosen
                && let Some(draft) = &mut self.cards.draft
            {
                draft.colour = Some(colour);
            }
            if delete {
                self.cards.draft = None;
            } else if close {
                self.cards.commit(&mut self.annotations);
            }
            return;
        }
        if let Some(colour) = chosen {
            self.annotations.set_colour(index, colour);
        }
        if to_auto {
            self.annotations.set_card(index, None, None);
            if self.cards.pinned.is_some_and(|(i, _)| i == index) {
                self.cards.pinned = None;
            }
        }
        if delete {
            if self.cards.draft_on() == Some(index) {
                self.cards.draft = None;
            }
            let before = self.annotations.items().len();
            self.annotations.set_note(index, None);
            if self.annotations.items().len() < before {
                self.cards.removed(index);
            } else {
                self.cards.close(index, &mut self.annotations);
            }
        } else if close {
            if place.is_some() {
                self.hide_or_show(index);
            } else {
                self.cards.close(index, &mut self.annotations);
            }
        }
    }

    /// Starts the screen edge's flash once PageUp and PageDown are let go,
    /// unless one was held down long enough to repeat.
    fn start_screen_edge(&mut self, ctx: &egui::Context) {
        // A settings or info page covers the view and takes its keys, so a
        // page key's repeats behind it go unseen, and its edge would flash
        // under the page: drop it there.
        if self.page_open() {
            self.screen_edge = None;
        }
        let (held, now) = ctx.input(|i| {
            let held = i.key_down(egui::Key::PageUp) || i.key_down(egui::Key::PageDown);
            (held, i.time)
        });
        if held {
            return;
        }
        if std::mem::take(&mut self.page_key_repeated) {
            self.screen_edge = None;
        } else if let Some((_, start @ None)) = &mut self.screen_edge {
            *start = Some(now);
        }
    }

    /// Follows `link`: jumps to an internal target and flashes it, or
    /// opens a web or mail address.
    fn follow(&mut self, ctx: &egui::Context, link: noido_engine::Link) {
        self.follow_target(ctx, link.target);
    }

    /// Goes to `target` and flashes it if it is in the document, or opens
    /// it if it is a web or mail address: for a link and an outline entry.
    fn follow_target(&mut self, ctx: &egui::Context, target: noido_engine::LinkTarget) {
        match target {
            noido_engine::LinkTarget::Internal(target) => {
                self.leave_here();
                self.view.go_to_target(&target);
                let last = self.view.layout().page_count().saturating_sub(1);
                self.choose_page(target.page.min(last));
                self.search_state.reader_moved();
                self.links.start_flash(target);
            }
            noido_engine::LinkTarget::Web(uri) => {
                if let Some(uri) = crate::links::opened(&uri) {
                    ctx.open_url(egui::OpenUrl::new_tab(uri));
                }
            }
        }
    }

    /// The size a pagelet first takes on `page`: the page fitted into a
    /// share of the document view.
    /// The page's width a pagelet first gets: a share of the document view.
    fn default_page_width(&self, page: usize, view: Rect) -> f32 {
        let Some(size) = self.view.layout().page_size(page) else {
            return PAGELET_MIN.x - 2.0 * PAGELET_PADDING;
        };
        let room = vec2(
            (view.width() * PAGELET_WIDTH_SHARE - 2.0 * PAGELET_PADDING).max(1.0),
            (view.height() * PAGELET_HEIGHT_SHARE - 2.0 * PAGELET_PADDING).max(1.0),
        );
        fit_page(
            size,
            PageRect {
                x: 0.0,
                y: 0.0,
                width: room.x,
                height: room.y,
            },
        )
        .width
    }

    /// The page's size at `page`: `width` wide, the page's aspect, within
    /// what the panel may take.
    fn page_size_at(&self, page: usize, view: Rect, width: f32) -> Vec2 {
        let Some(size) = self.view.layout().page_size(page) else {
            return PAGELET_MIN - Vec2::splat(2.0 * PAGELET_PADDING);
        };
        let aspect = size.width / size.height;
        let min = (PAGELET_MIN.x - 2.0 * PAGELET_PADDING)
            .max((PAGELET_MIN.y - 2.0 * PAGELET_PADDING) * aspect);
        let max = (view.width() - 2.0 * PAGELET_PADDING).max(min);
        let width = width.clamp(min, max);
        vec2(width, width / aspect)
    }

    /// Opens the pagelet on `page`, or swaps its page, keeping the place
    /// and size it last had.
    fn open_pagelet(&mut self, ctx: &egui::Context, page: usize) {
        if self.view.layout().page_size(page).is_none() {
            return;
        }
        let view = self
            .last_scroll
            .map_or_else(|| ctx.content_rect(), |last| last.inner);
        let bounds = self.pagelet_area(ctx);
        let pointer = ctx.input(|i| i.pointer.hover_pos());
        // One pagelet: it keeps its place while its page changes.
        let width = self
            .pagelet
            .map_or_else(|| self.default_page_width(page, view), |p| p.width);
        let page_size = self.page_size_at(page, view, width);
        // Its first place is the document view's corner (a gap in, as
        // `bounds` has it); once placed, the reader's place stands, even
        // over the sidebar.
        let pos = self.pagelet.map_or(view.min, |p| pos2(p.x, p.y));
        let rect = clamp_into(
            Rect::from_min_size(pos, page_size + Vec2::splat(2.0 * PAGELET_PADDING)),
            bounds,
        );
        let opacity = if pointer.is_some_and(|at| rect.contains(at)) {
            1.0
        } else {
            0.5
        };
        self.pin_preview = Some(PinPreview {
            page,
            rect,
            page_rect: Rect::from_min_size(rect.min + Vec2::splat(PAGELET_PADDING), page_size),
            page_size,
            opacity,
            resizing: false,
        });
    }

    /// Where the pagelet may be: the window below the title bar, the
    /// sidebar included, a small gap in from every side.
    fn pagelet_area(&self, ctx: &egui::Context) -> Rect {
        let content = ctx.content_rect();
        let top = self
            .last_scroll
            .map_or(content.min.y, |last| last.inner.min.y);
        Rect::from_min_max(pos2(content.min.x, top), content.max).shrink(PAGELET_PADDING)
    }

    /// Closes the pagelet, remembering where it was for the next one.
    fn close_pagelet(&mut self) {
        if let Some(preview) = self.pin_preview.take() {
            self.pagelet = Some(Pagelet {
                x: preview.rect.min.x,
                y: preview.rect.min.y,
                width: preview.page_size.x,
                page: None,
            });
        }
    }

    /// Draws the pagelet over the pages while it is open.
    fn pagelet(&mut self, ctx: &egui::Context) {
        let Some(preview) = &self.pin_preview else {
            return;
        };
        let page = preview.page;
        let Some(size) = self.view.layout().page_size(page) else {
            self.close_pagelet();
            return;
        };
        let rect = preview.rect;
        // The pagelet's links are live: they take the main view.
        self.links.want(page);
        let links = &self.links;
        let paper = self.paper_tint(ctx);
        let now = ctx.input(|i| i.time);
        // Opaque under the pointer and while the pointer is in the sidebar,
        // where the pins are read; half over the rest of the pages.
        let pointer = ctx.input(|i| i.pointer.hover_pos());
        let in_sidebar = self.sidebar.open
            && pointer.is_some_and(|at| {
                let view = self
                    .last_scroll
                    .map_or_else(|| ctx.content_rect(), |last| last.inner);
                at.x < view.min.x && at.y >= view.min.y
            });
        let target =
            if preview.resizing || pointer.is_some_and(|at| rect.contains(at)) || in_sidebar {
                1.0
            } else {
                0.5
            };
        let reduce = crate::theme::Theme::current(ctx).reduce_motion();
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        let opacity = if reduce {
            target
        } else {
            ease_towards(preview.opacity, target, dt / PAGELET_FADE)
        };
        if (opacity - target).abs() > 0.001 {
            ctx.request_repaint();
        }
        let sharp = self.textures.get(&page);
        let stand_in = self.thumbnail(page);
        let fade = self.fades.alpha(page, now);
        let failed = self.tracker.failed(page);
        let theme = crate::theme::Theme::current(ctx);
        let mut frame = theme
            .frame(
                ctx.theme(),
                crate::theme::Surface::Dialog,
                &ctx.global_style(),
            )
            .inner_margin(PAGELET_PADDING);
        // The surface fades with its contents, so the page behind the panel
        // shows through.
        frame.fill = frame.fill.gamma_multiply(opacity);
        let page_size = preview.page_size;
        let mut close = false;
        let mut fitted = preview.page_rect;
        let mut follow = None;
        let mut resized = None;
        let mut resizing = false;
        // The page's size is the panel's: a drag keeps its aspect.
        let aspect = size.width / size.height;
        let min = (PAGELET_MIN.x - 2.0 * PAGELET_PADDING)
            .max((PAGELET_MIN.y - 2.0 * PAGELET_PADDING) * aspect);
        let bounds = self.pagelet_area(ctx);
        let window = egui::Window::new("pagelet")
            .title_bar(false)
            .resizable(false)
            .movable(true)
            .current_pos(rect.min)
            .default_size(rect.size())
            .constrain_to(bounds)
            .frame(frame)
            .show(ctx, |ui| {
                // The content is the page's size; the area takes that plus
                // its own margins.
                let page_rect = Rect::from_min_size(ui.max_rect().min, page_size);
                ui.set_min_size(page_size);
                let fit = fit_page(
                    size,
                    PageRect {
                        x: page_rect.min.x,
                        y: page_rect.min.y,
                        width: page_size.x,
                        height: page_size.y,
                    },
                );
                let page_rect =
                    Rect::from_min_size(pos2(fit.x, fit.y), vec2(fit.width, fit.height));
                fitted = page_rect;
                let fading = paint_page(
                    ui.painter(),
                    page_rect,
                    sharp,
                    stand_in,
                    fade,
                    paper.gamma_multiply(opacity),
                );
                if failed {
                    let mut painter = ui.painter().clone();
                    painter.multiply_opacity(opacity);
                    paint_failure(&painter, page_rect, stand_in.is_some(), ui.visuals());
                }
                if fading {
                    // The fade finishes only if something asks for the
                    // frames: the pointer may not move at all.
                    ui.ctx().request_repaint();
                }
                // A resize handle on every side and corner; the page's
                // aspect stands, with the opposite side or corner fixed.
                let inset = (rect.size() - page_rect.size()) / 2.0;
                for (index, (direction, hit, cursor)) in
                    resize_handles(page_rect).into_iter().enumerate()
                {
                    // Not focusable (`Sense::drag()` is): a focused,
                    // invisible handle would take the arrow keys from
                    // scrolling.
                    let response = ui.interact(
                        hit,
                        ui.scope_id().with(("pagelet-resize", index)),
                        Sense::DRAG,
                    );
                    if response.hovered() || response.dragged() {
                        ui.set_cursor_icon(cursor);
                    }
                    resizing |= response.dragged();
                    if response.dragged()
                        && response.drag_delta() != Vec2::ZERO
                        && let Some(pointer) = ui.ctx().input(|i| i.pointer.interact_pos())
                    {
                        // The frame around the page stays in the area too.
                        let room = Rect::from_min_max(bounds.min + inset, bounds.max - inset);
                        let page = resized_page(page_rect, aspect, direction, pointer, room, min);
                        let outer =
                            Rect::from_min_size(page.min - inset, page.size() + inset * 2.0);
                        resized = Some((outer, page.size()));
                    }
                }
                // The close chip, after the handles so a click on it wins.
                let chip = Rect::from_min_size(
                    pos2(page_rect.max.x - PAGELET_CLOSE, page_rect.min.y),
                    Vec2::splat(PAGELET_CLOSE),
                );
                let response =
                    ui.interact(chip, ui.scope_id().with("pagelet-close"), Sense::click());
                close = response.clicked();
                if response.hovered() {
                    ui.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                paint_close(ui, chip, response.hovered(), opacity);
                // The grip marks the bottom-right corner.
                paint_grip(
                    ui,
                    Rect::from_min_size(
                        page_rect.max - Vec2::splat(PAGELET_GRIP),
                        Vec2::splat(PAGELET_GRIP),
                    ),
                    opacity,
                );
                // A link under the pointer: the hand, the link lit up, and
                // a click follows it in the main view.
                let pointer = ui.ctx().input(|i| i.pointer.hover_pos());
                let link = pointer.and_then(|at| {
                    let (x, y) = page_point(
                        size,
                        PageRect {
                            x: fit.x,
                            y: fit.y,
                            width: fit.width,
                            height: fit.height,
                        },
                        at.x,
                        at.y,
                    )?;
                    links.at(page, x, y).cloned()
                });
                if let Some(link) = link {
                    ui.set_cursor_icon(egui::CursorIcon::PointingHand);
                    // The link lights up, as one on a page does: every
                    // area, in the theme's link colour, at the panel's
                    // scale.
                    let scale = page_rect.width() / size.width;
                    let stroke = Stroke::new(LINK_OUTLINE_WIDTH, ui.visuals().hyperlink_color);
                    for area in &link.areas {
                        let min = page_rect.min + vec2(area.x, area.y) * scale;
                        let area_size = vec2(area.width, area.height) * scale;
                        ui.painter().rect_stroke(
                            Rect::from_min_size(min, area_size),
                            2.0,
                            stroke,
                            egui::StrokeKind::Outside,
                        );
                    }
                    if !close && ui.input(|i| i.pointer.primary_clicked()) {
                        follow = Some(link.target);
                    }
                }
            });
        let drawn = window.map_or(rect, |shown| shown.response.rect);
        if close {
            self.close_pagelet();
        } else if let Some(preview) = &mut self.pin_preview {
            if let Some((outer, page_size)) = resized {
                preview.rect = outer;
                preview.page_size = page_size;
                fitted =
                    Rect::from_min_size(outer.min + (outer.size() - page_size) / 2.0, page_size);
            } else {
                preview.rect = drawn;
            }
            preview.page_rect = fitted;
            preview.opacity = opacity;
            preview.resizing = resizing;
            self.pagelet = Some(Pagelet {
                x: preview.rect.min.x,
                y: preview.rect.min.y,
                width: preview.page_size.x,
                page: None,
            });
        }
        // Followed next frame, so the view's scroll applies the jump.
        if let Some(target) = follow {
            self.clicked_target = Some(target);
        }
    }

    /// The pagelet's page rect, for the tests.
    #[cfg(test)]
    fn pagelet_page_rect(&self) -> Option<Rect> {
        self.pin_preview.as_ref().map(|preview| preview.page_rect)
    }
}

/// The spreads on each side of `focus` whose renders fit `budget`: as many as
/// [`KEEP`] allows, and never fewer than [`KEEP_MIN_SPREADS`].
fn kept_spreads(
    budget: u64,
    spread_count: usize,
    focus: usize,
    layout: &noido_core::Layout,
    scale: f32,
    max_side: u32,
) -> usize {
    let bytes_of = |page: usize| {
        let size = layout.page_size(page).expect("page in range");
        render_bytes(size, scale, max_side)
    };
    let mut spreads = KEEP;
    while spreads > KEEP_MIN_SPREADS {
        let bytes: u64 = window_keep(spread_count, focus, spreads)
            .flat_map(|spread| layout.spread_pages(spread))
            .map(bytes_of)
            .sum();
        if bytes <= budget {
            break;
        }
        spreads -= 1;
    }
    spreads
}

/// The pagelet's eight resize handles: each side and corner, with its
/// direction (`-1`, `0` or `1` per axis), hit area and cursor.
fn resize_handles(page: Rect) -> Vec<((i8, i8), Rect, egui::CursorIcon)> {
    const EDGE: f32 = 6.0;
    const CORNER: f32 = 14.0;
    use egui::CursorIcon::{ResizeHorizontal, ResizeNeSw, ResizeNwSe, ResizeVertical};
    let (p, e, c) = (page, EDGE, CORNER);
    vec![
        (
            (1, 0),
            Rect::from_min_max(pos2(p.max.x - e, p.min.y + c), pos2(p.max.x, p.max.y - c)),
            ResizeHorizontal,
        ),
        (
            (-1, 0),
            Rect::from_min_max(pos2(p.min.x, p.min.y + c), pos2(p.min.x + e, p.max.y - c)),
            ResizeHorizontal,
        ),
        (
            (0, 1),
            Rect::from_min_max(pos2(p.min.x + c, p.max.y - e), pos2(p.max.x - c, p.max.y)),
            ResizeVertical,
        ),
        (
            (0, -1),
            Rect::from_min_max(pos2(p.min.x + c, p.min.y), pos2(p.max.x - c, p.min.y + e)),
            ResizeVertical,
        ),
        (
            (1, 1),
            Rect::from_min_max(pos2(p.max.x - c, p.max.y - c), p.max),
            ResizeNwSe,
        ),
        (
            (1, -1),
            Rect::from_min_max(pos2(p.max.x - c, p.min.y), pos2(p.max.x, p.min.y + c)),
            ResizeNeSw,
        ),
        (
            (-1, 1),
            Rect::from_min_max(pos2(p.min.x, p.max.y - c), pos2(p.min.x + c, p.max.y)),
            ResizeNeSw,
        ),
        (
            (-1, -1),
            Rect::from_min_max(p.min, pos2(p.min.x + c, p.min.y + c)),
            ResizeNwSe,
        ),
    ]
}

/// `page` after dragging `direction`'s handle to `pointer`: the opposite
/// side or corner stays, its `aspect` and `width` follow the pointer, and
/// it stays within `min` and `bounds`.
fn resized_page(
    page: Rect,
    aspect: f32,
    (dx, dy): (i8, i8),
    pointer: egui::Pos2,
    bounds: Rect,
    min: f32,
) -> Rect {
    let anchor = pos2(
        if dx > 0 {
            page.min.x
        } else if dx < 0 {
            page.max.x
        } else {
            page.min.x
        },
        if dy > 0 {
            page.min.y
        } else if dy < 0 {
            page.max.y
        } else {
            page.min.y
        },
    );
    // The room from the fixed side or corner to the area's edge it grows
    // towards; a size past it would push the fixed side.
    let room_x = if dx < 0 {
        anchor.x - bounds.min.x
    } else {
        bounds.max.x - anchor.x
    };
    let room_y = if dy < 0 {
        anchor.y - bounds.min.y
    } else {
        bounds.max.y - anchor.y
    };
    let max = room_x.min(room_y * aspect).max(min);
    let width = if dx != 0 && dy != 0 {
        (pointer.x - anchor.x)
            .abs()
            .max((pointer.y - anchor.y).abs() * aspect)
    } else if dx != 0 {
        (pointer.x - anchor.x).abs()
    } else {
        (pointer.y - anchor.y).abs() * aspect
    };
    let width = width.clamp(min, max);
    let height = width / aspect;
    let size = vec2(width, height);
    let min_pos = pos2(
        if dx < 0 { anchor.x - width } else { anchor.x },
        if dy < 0 { anchor.y - height } else { anchor.y },
    );
    clamp_into(Rect::from_min_size(min_pos, size), bounds)
}

/// `rect` moved inside `area`, shrunk to it if it is bigger.
fn clamp_into(rect: Rect, area: Rect) -> Rect {
    let width = rect.width().min(area.width());
    let height = rect.height().min(area.height());
    let min = pos2(
        rect.min
            .x
            .clamp(area.min.x, (area.max.x - width).max(area.min.x)),
        rect.min
            .y
            .clamp(area.min.y, (area.max.y - height).max(area.min.y)),
    );
    Rect::from_min_size(min, vec2(width, height))
}

/// `from` moved `step` towards `to`, not past it.
fn ease_towards(from: f32, to: f32, step: f32) -> f32 {
    if (to - from).abs() <= step {
        to
    } else {
        from + step * (to - from).signum()
    }
}

/// The pagelet's resize grip: the usual diagonal, on a chip.
fn paint_grip(ui: &egui::Ui, rect: Rect, opacity: f32) {
    let visuals = ui.visuals();
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let fill = visuals
        .panel_fill
        .gamma_multiply(0.85)
        .gamma_multiply(opacity);
    painter.rect_filled(rect, PAGELET_GRIP / 4.0, fill);
    let ink = visuals.weak_text_color().gamma_multiply(opacity);
    let stroke = Stroke::new(1.2, ink);
    for step in 0..3 {
        let d = 3.0 + 3.0 * step as f32;
        painter.line_segment([rect.max - vec2(d, 3.0), rect.max - vec2(3.0, d)], stroke);
    }
}

/// The pagelet's close chip: a cross on a chip, as a pin's chip is drawn.
fn paint_close(ui: &egui::Ui, rect: Rect, hovered: bool, opacity: f32) {
    let visuals = ui.visuals();
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let fill = visuals
        .panel_fill
        .gamma_multiply(if hovered { 0.95 } else { 0.85 })
        .gamma_multiply(opacity);
    painter.rect_filled(rect, PAGELET_CLOSE / 4.0, fill);
    let centre = rect.center();
    let arm = 4.0;
    let stroke = Stroke::new(1.5, visuals.weak_text_color().gamma_multiply(opacity));
    painter.line_segment([centre + vec2(-arm, -arm), centre + vec2(arm, arm)], stroke);
    painter.line_segment([centre + vec2(-arm, arm), centre + vec2(arm, -arm)], stroke);
}

impl eframe::App for NoidoApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.logic_pass(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.show(ui, Some(&*frame));
    }

    fn on_exit(&mut self) {
        self.save_now();
        self.flush_saves();
    }

    /// egui's own memory isn't wanted.
    fn persist_egui_memory(&self) -> bool {
        false
    }
}

impl NoidoApp {
    /// Carries out `action` in the window's next frame, as if from its
    /// keys: for the native menu, which acts on the window from outside.
    pub(crate) fn queue(&mut self, action: Action) {
        self.queued.push(action);
    }

    /// The actions waiting for the next frame.
    #[cfg(test)]
    pub(crate) fn queued(&self) -> &[Action] {
        &self.queued
    }

    /// What runs every pass, also while the window is hidden or minimized
    /// and `ui` is skipped.
    pub(crate) fn logic_pass(&mut self, ctx: &egui::Context) {
        // Here, not in `show`: a minimized window must still un-minimize.
        self.come_forward(ctx);
        self.reread_settings_on_focus(ctx);
    }

    /// Takes the settings as saved when the window gains the desktop's
    /// focus: off macOS each document is its own process, and another
    /// window may have saved a change since. Once per gain, not every
    /// pass. A file that can't be read leaves the settings as they are,
    /// without a word: it is said when the settings page opens. A change
    /// that failed to save is kept for this run, so no reread undoes it,
    /// and so is one still being typed on the settings page.
    fn reread_settings_on_focus(&mut self, ctx: &egui::Context) {
        // The raw input: egui's `logic` hook brings it up to date, but not
        // the rest until the ui pass. eframe merges the input of passes
        // not run, keeping the latest flag: a focus lost and regained in
        // between shows only in the events.
        let (focused, regained) = ctx.input(|i| {
            let regained =
                (i.raw.events.iter()).any(|e| matches!(e, egui::Event::WindowFocused(true)));
            (i.raw.focused, regained)
        });
        let gained = focused && (!self.window_focused || regained);
        self.window_focused = focused;
        let pending = self.settings_page.as_ref().is_some_and(|p| p.unsaved);
        if !gained || self.settings_unsaved || pending {
            return;
        }
        let Some(Ok(settings)) = self.settings_file.as_ref().map(SettingsFile::load) else {
            return;
        };
        self.settings = settings;
        // The file reads as this version's now: a page blocked from
        // saving over another version's is free to save again.
        if let Some(page) = &mut self.settings_page
            && page.blocked
        {
            page.blocked = false;
            page.error = None;
        }
    }

    /// One frame of the viewer.
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, parent: Option<&eframe::Frame>) {
        let ctx = ui.ctx().clone();
        // Before any popup is shown, while last frame's menus still count
        // as open: one that sees a tap closes in the same frame.
        if ctx.input(|i| i.pointer.primary_pressed()) {
            self.press_in_menu = egui::Popup::is_any_open(&ctx);
        }
        let restoring = std::mem::take(&mut self.maximized_pending);
        if restoring {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        } else {
            let content = ctx.content_rect();
            if let Some(frame) = ctx.input(|i| frame::frame_of(i.viewport(), content)) {
                self.capture_frame(frame);
            }
        }
        if let Some(live) = &mut self.theme_live
            && live.poll(&ctx)
        {
            ctx.request_repaint();
        }
        self.receive_renders(&ctx);
        let lowres = self.thumbnails.as_ref().map(|t| &t.textures);
        self.sidebar_view.receive(&ctx, lowres, &self.transforms);
        self.sync_from_egui();
        if let Some(mode) = self.pending_view_mode.take() {
            self.choose_view_mode(mode);
        }
        for (page, rotation) in std::mem::take(&mut self.pending_rotations) {
            self.turn_page(page, rotation);
        }
        self.receive_reload(&ctx);
        // After a reload, so an answer about the old version is dropped; and
        // after egui's scrolling is taken in, which would undo a jump.
        if let Some(named) = self.links.receive(ctx.input(|i| i.time), &self.transforms) {
            self.arrive_at_named(named);
        }
        // A different outline: an entry clicked in the old one means nothing.
        if self.links.take_outline_changed() {
            self.clicked_entry = None;
            self.sidebar_view.outline_changed();
        }
        self.arrive();
        self.handle_input(&ctx, parent);
        for action in std::mem::take(&mut self.queued) {
            self.apply(&ctx, parent, action);
        }
        self.start_screen_edge(&ctx);
        if let Some(link) = self.clicked_link.take() {
            self.follow(&ctx, link);
        }
        // A link from the pagelet waits a frame too, so the jump meets
        // egui's scroll offset rather than being undone by it.
        if let Some(target) = self.clicked_target.take() {
            self.follow_target(&ctx, target);
        }
        self.update_focus();
        self.update_thumbnails(&ctx);

        if !cfg!(target_os = "macos") {
            // Being first keeps nothing from a press: egui hands presses to
            // widgets by last frame's rects, whatever runs first. Widgets
            // under the 5-point band see the press too: the title bar along
            // the top, the sidebar (no margin) along the left and bottom.
            // The central frame's 8-point margin keeps the pages out of only
            // the outer 3 points, as egui gives a press with nothing under
            // it to a widget within 5 points. Being first lets the page view
            // see the resize cursor already set and leave out its hand.
            frame::resize_edges(&ctx);
        }
        // Off macOS, fullscreen is the pages and nothing else: the bar, and
        // what it holds, goes. No rect of it may answer in its place.
        let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if fullscreen && !cfg!(target_os = "macos") {
            self.bar = titlebar::Rects::default();
        } else {
            self.title_bar(ui, parent);
        }
        // And the pages get the window's whole area: the margins around
        // them, the desk's and the pages' own, go.
        let tight = fullscreen && !cfg!(target_os = "macos");
        self.view
            .set_margin(if tight { 0.0 } else { noido_core::MARGIN });
        self.update_search(&ctx);
        self.update_anchoring();
        for (page, text, transform) in self.search_state.take_texts() {
            // Read before the page last turned.
            if transform == self.transforms.get(page) {
                self.texts.insert(page, text);
            }
        }
        if let Some(mut pending) = self.select.copy_pending {
            // Placed like the selection, so an end placed when its page's
            // text came doesn't count as a change.
            let texts = &self.texts;
            pending.resolve(|page| texts.get(page));
            if let Some(selection) = &mut self.select.selection {
                selection.resolve(|page| texts.get(page));
            }
            if self.select.selection == Some(pending) {
                self.copy_selection(&ctx);
            } else {
                self.select.copy_pending = None;
            }
        }
        self.start_drag(&ctx);
        self.edge_scroll(&ctx);
        if self.sidebar.open {
            let current = self.current_page();
            let current_entry = self.current_entry();
            let highlighted = self.highlighted();
            let paper = self.paper_tint(&ctx);
            let mut input = sidebar::Input {
                layout: self.view.layout(),
                lowres: self.thumbnails.as_ref().map(|t| &t.textures),
                current,
                highlighted,
                paper,
                results: self.search_state.searched().map(|_| sidebar::Results {
                    hits: &self.search_state.hits,
                    generation: self.search_state.generation(),
                    status: self.search_state.status(self.view.layout().page_count()),
                    numbers: &self.links.numbers,
                }),
                // Within a quarter second: wheel steps and a flick's last
                // frames come further apart than every frame.
                scrolling: self
                    .pages_scrolled_at
                    .is_some_and(|at| ctx.input(|i| i.time) - at < 0.25),
                highlights: self.annotations.items(),
                texts: &mut self.texts,
                request_text: &|page| self.search_state.request_text(page),
                numbers: &self.links.numbers,
                outline: self.links.outline.as_mut(),
                current_entry,
                pins: &self.pins,
                locations: &self.locations,
                preview: self.pin_preview.as_ref().map(|preview| preview.page),
                transforms: &self.transforms,
                view_mode: self.view.view_mode(),
                odd_left: self.view.odd_left(),
                gapless: self.view.gapless(),
                scale_to_fit: self.transforms.scale_to_fit(),
                notes: self.settings.show_notes,
                keymap: &self.keymap,
            };
            let output = self.sidebar_view.show(ui, &mut self.sidebar, &mut input);
            if let Some((page, rotation)) = output.rotate {
                self.set_rotation(page, rotation);
            }
            if let Some((page, markdown)) = output.copy_link {
                self.copy_page_link(&ctx, page, markdown);
            }
            if let Some(mode) = output.view_mode {
                self.pending_view_mode = Some(mode);
                ctx.request_repaint();
            }
            if let Some(action) = output.action {
                self.queued.push(action);
                ctx.request_repaint();
            }
            if let Some(page) = output.clicked {
                self.leave_here();
                self.view.go_to_page(page);
                self.choose_page(page);
                self.search_state.reader_moved();
            }
            if let Some(entry) = output.outline_entry
                && let Some(target) = self
                    .links
                    .outline
                    .as_ref()
                    .and_then(|tree| tree.target(entry).cloned())
            {
                let internal = matches!(target, noido_engine::LinkTarget::Internal(_));
                self.follow_target(&ctx, target);
                if internal {
                    self.clicked_entry = Some(entry);
                }
            }
            if output.browsing.is_some() {
                self.browse = output.browsing;
            }
            if let Some(page) = output.toggle_pin {
                let pinned = self.pins.toggle(page, &self.locations);
                if !pinned
                    && self
                        .pin_preview
                        .as_ref()
                        .is_some_and(|preview| preview.page == page)
                {
                    self.close_pagelet();
                }
            }
            if let Some(page) = output.pagelet {
                if self
                    .pin_preview
                    .as_ref()
                    .is_some_and(|preview| preview.page == page)
                {
                    self.close_pagelet();
                } else if page < self.view.layout().page_count() {
                    self.open_pagelet(&ctx, page);
                }
            }
            if let Some(index) = output.hit {
                self.go_to_hit(index);
            }
        } else {
            self.sidebar_view.hidden();
        }

        // A pagelet restored open opens on the first frame. The view's rect
        // may not be known yet; `pagelet`, later this frame, keeps it below
        // the title bar once it is.
        if let Some(page) = self.pending_pagelet.take()
            && page < self.view.layout().page_count()
        {
            self.open_pagelet(&ctx, page);
        }

        // The page area changes size this frame when the sidebar opens or
        // closes; lay the pages out for it now, not a frame late.
        let mut frame = crate::theme::Theme::current(&ctx).frame(
            ctx.theme(),
            crate::theme::Surface::Central,
            ui.style(),
        );
        let bar = crate::theme::solid_bar(ui);
        if cfg!(target_os = "macos") && bar.is_some() {
            // Solid bars meet the window's edge, as AppKit's do. Not
            // elsewhere: noido's resize edges there would take presses on
            // a bar's outer side.
            frame = frame.inner_margin(0);
        } else if tight {
            // The pages have the whole window; the desk keeps nothing.
            frame = frame.inner_margin(0);
        }
        let area = ui.available_rect_before_wrap() - frame.total_margin();
        // Solid bars take room from the pages: lay them out beside the bars
        // they need there.
        let solid = bar.map(|bar| {
            let outer = (area.width(), area.height());
            let bars = noido_core::scroll_bars(outer, bar, |(width, height)| {
                self.view.content_size_at(width, height)
            });
            (bars, bars.inner(outer, bar))
        });
        if self.last_scroll.is_some() {
            let (width, height) = solid.map_or((area.width(), area.height()), |(_, room)| room);
            self.view.set_viewport_size(width, height);
            self.settle_shrink(&ctx);
        }

        let (x, y) = self.view.offset();
        let wanted = vec2(x, y);
        let move_scroll = self
            .last_scroll
            .is_some_and(|last| (last.offset - wanted).abs().max_elem() > OFFSET_EPSILON);

        frame.show(ui, |ui| {
            // egui fades the edges of scroll areas; on pages it reads as a shadow.
            ui.spacing_mut().scroll.fade.strength = 0.0;
            // A drag by the primary button pans the document, unless it
            // selects. egui's drag-to-scroll takes any button, so it is
            // off while another is down and as it is let go (it would
            // fling then).
            let other_button = ui.input(|i| {
                use egui::PointerButton::{Extra1, Extra2, Middle, Secondary};
                [Secondary, Middle, Extra1, Extra2]
                    .into_iter()
                    .any(|b| i.pointer.button_down(b) || i.pointer.button_released(b))
            });
            let panning = !other_button && self.select.drag.is_none_or(|d| d.kind == DragKind::Pan);
            let source = ScrollSource {
                drag: if panning {
                    DragScroll::Always
                } else {
                    DragScroll::Never
                },
                ..Default::default()
            };
            // No overscroll at the ends; it makes zoomed-in pages harder to
            // position. (It also keeps offsets noido sets from springing back.)
            ui.spacing_mut().scroll.kinetic.rubber_band = false;
            // A glide stops where noido moves the pages itself (a key, a
            // jump, a zoom), and where a press lands on them, by any
            // button; a primary press that stops one clicks nothing,
            // unless it had slowed to a creep. No decay time drops egui's
            // speed.
            let (moving, gliding) = glide_of(ui.ctx(), self.last_scroll.map(|last| last.id));
            let (pressed_at, primary) = ui.input(|i| {
                let at = i.pointer.press_origin().filter(|_| i.pointer.any_pressed());
                (at, i.pointer.primary_pressed())
            });
            // Not a press on a window or popup over them. (Outside
            // `input`: egui's locks don't nest.)
            let pressed_on_pages = pressed_at.is_some_and(|at| {
                self.last_scroll.is_some_and(|last| last.inner.contains(at))
                    && ui.ctx().layer_id_at(at) == Some(ui.layer_id())
            });
            if pressed_on_pages && primary {
                self.press_stopped_glide = gliding;
            }
            let clicks = ui.input(|i| {
                let button = egui::PointerButton::Primary;
                if i.pointer.button_triple_clicked(button) {
                    3
                } else if i.pointer.button_double_clicked(button) {
                    2
                } else {
                    u8::from(i.pointer.button_clicked(button))
                }
            });
            if clicks > 0 {
                self.clicks_after_glide =
                    self.press_stopped_glide || (clicks > 1 && self.clicks_after_glide);
            }
            if move_scroll || (pressed_on_pages && moving) {
                ui.spacing_mut().scroll.kinetic.decay_time = 0.0;
            }
            let mut scroll_area = ScrollArea::both().auto_shrink(false).scroll_source(source);
            if let Some((bars, _)) = solid {
                let last = self.last_scroll.map(|last| last.id);
                scroll_area = crate::theme::with_solid_bars(ui.ctx(), scroll_area, bars, last);
            }
            if move_scroll {
                scroll_area = scroll_area.scroll_offset(wanted);
            }
            // A hand where a drag pans (not over the scroll bars), unless a
            // resize edge or the sidebar's handle set a cursor already.
            let grab_free = ui.ctx().output(|o| o.cursor_icon) == egui::CursorIcon::Default;
            // Only the grab hand while a menu is open: a click on the pages
            // closes it and a drag pans, over a link, text or a handle too.
            let cursor_free = grab_free && !egui::Popup::is_any_open(ui.ctx());
            if grab_free {
                scroll_area = scroll_area
                    .on_hover_cursor(egui::CursorIcon::Grab)
                    .on_drag_cursor(egui::CursorIcon::Grabbing);
            }
            let output = crate::theme::scope(ui, crate::theme::Role::Scrollbar, |ui| {
                if let Some((bars, _)) = solid {
                    crate::theme::paint_grooves(ui, ui.available_rect_before_wrap(), bars);
                }
                let shown = scroll_area.show_viewport(ui, |ui, viewport| self.pages(ui, viewport));
                if let Some((bars, _)) = solid {
                    crate::theme::paint_thumbs(ui, &shown, bars);
                }
                shown
            });
            // The pointing hand over a link, unless a drag is under way.
            if cursor_free
                && self.hovered_link.is_some()
                && !ui.ctx().input(|i| i.pointer.is_decidedly_dragging())
            {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            // The I-beam where a drag selects: over text, or while selecting.
            let shift = ui.ctx().input(|i| i.modifiers.shift);
            let selecting = match self.select.drag {
                Some(drag) => drag.kind == DragKind::Select,
                None => {
                    self.select.over_text
                        && self.hovered_link.is_none()
                        && drag_kind(self.select.tool, shift, false) == DragKind::Select
                }
            };
            if cursor_free && selecting {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            }
            // The arrow over a handle, where a press takes it.
            let on_handle = self.select.drag.is_none()
                && self.select.pages_hovered
                && ui
                    .ctx()
                    .input(|i| i.pointer.hover_pos())
                    .is_some_and(|pos| self.select.handle_at(pos).is_some());
            if cursor_free && on_handle {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
            }
            if self.placing_note && self.select.pages_hovered {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }

            let moved = self.last_scroll.is_some_and(|last| {
                (last.offset - output.state.clamped_offset())
                    .abs()
                    .max_elem()
                    > OFFSET_EPSILON
            });
            if moved && !move_scroll {
                self.pages_scrolled_at = Some(ui.ctx().input(|i| i.time));
            }
            let size = self.last_scroll.map(|last| last.inner.size());
            self.told = size.map(|size| (wanted, size));
            self.last_scroll = Some(ScrollState {
                id: output.id,
                inner: output.inner_rect,
                offset: output.state.clamped_offset(),
            });
        });
        self.pagelet(&ctx);
        self.selection_bar(&ctx, parent);
        self.note_cards(&ctx);
        if !cfg!(target_os = "macos") {
            frame::border(&ctx);
        }
        self.settings_page(&ctx);
        self.info_page(&ctx);
        self.persist(&ctx);
        self.select.widget_focused = ctx.memory(|m| m.focused().is_some());
    }

    /// Shows the document info page while it is open.
    fn info_page(&mut self, ctx: &egui::Context) {
        let (Some(page), Some(source)) = (&mut self.info_page, &self.source) else {
            return;
        };
        // Worked out afresh each frame: an in-place edit re-files the state
        // under the document's new hash.
        let settings = self
            .persistence
            .as_ref()
            .map(|persistence| persistence.store.state_path(&persistence.slot));
        // The layout's own pages, rather than a copy of them per frame: a
        // long document's sizes are tens of kilobytes a frame.
        let layout = self.view.layout();
        let counts = self.search_state.counts();
        match info::show(
            page,
            ctx,
            source,
            layout.page_sizes(),
            settings.as_deref(),
            counts,
        ) {
            None => {}
            Some(info::Asked::Close) => self.info_page = None,
            Some(info::Asked::CopyPath) => {
                if let Some(path) = settings {
                    ctx.copy_text(path.display().to_string());
                }
            }
            Some(info::Asked::ShowFolder) => {
                if let Some(path) = settings {
                    (self.show_folder)(&path);
                }
            }
        }
    }

    /// The paper the document is shown on: the chosen one, or the one
    /// whose square on the settings page is hovered.
    fn paper(&self) -> noido_core::Paper {
        self.settings_page
            .as_ref()
            .and_then(settings::Page::preview)
            .unwrap_or(self.settings.paper)
    }

    /// The tint pages are drawn with: the colour of [`Self::paper`], faded
    /// to from the last one.
    fn paper_tint(&self, ctx: &egui::Context) -> Color32 {
        let id = egui::Id::unique("paper tint");
        let channel = |i: usize, value: u8| {
            ctx.animate_value_with_time(id.with(i), value.into(), settings::FADE)
                .round() as u8
        };
        let [r, g, b] = self.paper().rgb();
        Color32::from_rgb(channel(0, r), channel(1, g), channel(2, b))
    }

    /// Shows the settings page while it is open, saving each change: the
    /// fixed zoom's once its drag or typing ends, or the page closes.
    fn settings_page(&mut self, ctx: &egui::Context) {
        let Some(page) = &mut self.settings_page else {
            return;
        };
        // A sidebar search opened by itself is not one the reader chose.
        let sidebar = self.sidebar.open && !self.sidebar_opened_by_search;
        let current = self
            .view
            .state()
            .map(|state| Defaults::from_view(&state, sidebar));
        let output = settings::show(page, ctx, &mut self.settings, current);
        page.unsaved |= output.changed && !page.blocked;
        if output.replace || (page.unsaved && (!output.editing || output.close)) {
            self.save_settings(output.replace);
        }
        if output.close {
            self.settings_page = None;
            // Set from current view has read the flag; the reader has moved on.
            self.sidebar_opened_by_search = false;
        }
    }

    /// Saves the settings from the open page, and tells the other windows;
    /// `replace` saves over another version's file.
    fn save_settings(&mut self, replace: bool) {
        let (Some(page), Some(file)) = (&mut self.settings_page, &self.settings_file) else {
            return;
        };
        page.unsaved = false;
        let saved = file.save(&self.settings);
        self.settings_unsaved = saved.is_err();
        if saved.is_ok() {
            if replace {
                page.blocked = false;
            }
            if let Some(requests) = &self.requests {
                requests.send(crate::shell::Request::SettingsSaved(self.settings));
            }
        }
        page.error = saved.err().map(|e| format!("Couldn't save settings: {e}"));
    }
}

/// Whether the reader is still where `b` left them: same page and modes.
/// The spot on the page may differ by egui's rounding.
fn same_place(a: &ViewState, b: &ViewState) -> bool {
    a.centre.page == b.centre.page
        && a.zoom == b.zoom
        && a.scale == b.scale
        && a.continuous == b.continuous
        && a.dual == b.dual
        && a.odd_left == b.odd_left
        && a.gapless == b.gapless
}

/// The parts of a mouse wheel event that decide whether it flips a page.
#[derive(Clone, Copy)]
struct WheelStep {
    unit: egui::MouseWheelUnit,
    /// Vertical movement, positive towards the end of the document.
    down: f32,
    phase: egui::TouchPhase,
    source: egui::MouseWheelSource,
    modifiers: egui::Modifiers,
}

/// The keys pressed this frame, each with whether it is a repeat.
fn key_presses(ctx: &egui::Context) -> Vec<(KeyPress, bool)> {
    ctx.input(|i| {
        i.events
            .iter()
            .filter_map(|event| match event {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } => core_key(*key).map(|key| {
                    (
                        KeyPress {
                            key,
                            command: modifiers.command,
                            shift: modifiers.shift,
                            alt: modifiers.alt,
                        },
                        *repeat,
                    )
                }),
                _ => None,
            })
            .collect()
    })
}

fn core_key(key: egui::Key) -> Option<Key> {
    match key {
        egui::Key::PageUp => Some(Key::PageUp),
        egui::Key::PageDown => Some(Key::PageDown),
        egui::Key::Home => Some(Key::Home),
        egui::Key::End => Some(Key::End),
        egui::Key::Plus => Some(Key::Plus),
        egui::Key::Equals => Some(Key::Equals),
        egui::Key::Minus => Some(Key::Minus),
        egui::Key::W => Some(Key::W),
        egui::Key::F => Some(Key::F),
        egui::Key::C => Some(Key::C),
        egui::Key::D => Some(Key::D),
        egui::Key::O => Some(Key::O),
        egui::Key::Q => Some(Key::Q),
        egui::Key::G => Some(Key::G),
        egui::Key::S => Some(Key::S),
        egui::Key::N => Some(Key::N),
        egui::Key::Z => Some(Key::Z),
        egui::Key::Y => Some(Key::Y),
        egui::Key::I => Some(Key::I),
        egui::Key::L => Some(Key::L),
        egui::Key::Comma => Some(Key::Comma),
        egui::Key::F3 => Some(Key::F3),
        egui::Key::F11 => Some(Key::F11),
        egui::Key::F9 => Some(Key::F9),
        egui::Key::ArrowUp => Some(Key::ArrowUp),
        egui::Key::ArrowDown => Some(Key::ArrowDown),
        egui::Key::ArrowLeft => Some(Key::ArrowLeft),
        egui::Key::ArrowRight => Some(Key::ArrowRight),
        _ => None,
    }
}

/// A page drawn at `rect` on screen, for the notes' layout: the left page
/// of a spread when `left`.
fn laid_page(page: usize, rect: Rect, left: bool) -> noido_core::note_layout::LaidPage {
    use noido_core::note_layout::{Area, LaidPage, Side};
    LaidPage {
        page,
        rect: Area {
            x: rect.min.x,
            y: rect.min.y,
            width: rect.width(),
            height: rect.height(),
        },
        side: if left { Side::Left } else { Side::Right },
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::{Arc, Mutex},
    };

    use egui::{Event, Modifiers, RawInput, pos2};
    use noido_engine::{Document, EngineError, PdfBytes, PdfEngine, PixelRect, Rgba8Image, Size};

    use noido_core::{Annotation, Caret, HighlightColour, SidebarState, ViewState};
    use noido_render::{TextSearcher, Thumbnailer};
    use noido_settings::{Settings, SettingsFile};
    use noido_state::{DocKey, DocState, Frame, Store};

    use super::*;
    use crate::image::paper_colour;
    use crate::search;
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
        fn render_tile(
            &self,
            page: usize,
            s: f32,
            r: PixelRect,
        ) -> Result<Rgba8Image, EngineError> {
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

    #[test]
    fn highlights_in_text_that_reflows_are_not_anchored_yet() {
        let mut h = Harness::build_with(Arc::new(FlowEngine), |app| {
            app.with_searcher(TextSearcher::start(
                Arc::new(FlowEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            ))
        });
        h.app.annotations.add(Annotation::new(
            Caret { page: 0, char: 0 },
            Caret { page: 0, char: 5 },
            HighlightColour::Yellow,
        ));
        h.app.anchor(true, true);
        assert_eq!(h.app.anchoring.sent, None);
    }

    /// A view of [`FlowEngine`]'s document saved centred on a page it no
    /// longer has, with an anchor at character 500.
    fn flow_state_past_the_end() -> DocState {
        DocState {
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

    #[test]
    fn text_that_reflows_restores_through_its_anchor_and_saves_one() {
        let dir = tempfile::TempDir::new().unwrap();
        let h = Harness::build_with(Arc::new(FlowEngine), |app| {
            app.with_persistence(
                Store::at(dir.path()),
                test_slot(dir.path()),
                Some(flow_state_past_the_end()),
            )
        });
        let here = noido_engine::Location { part: 0, char: 500 };
        assert_eq!(
            h.app.view.first_in_view(&h.app.locations).map(|(at, _)| at),
            Some(here)
        );
        assert_eq!(
            h.app.doc_state().unwrap().anchor,
            Some(noido_core::ViewAnchor {
                at: here,
                layout: None
            })
        );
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
        fn render_tile(
            &self,
            page: usize,
            s: f32,
            r: PixelRect,
        ) -> Result<Rgba8Image, EngineError> {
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

    fn keyed_flow_app(key: &'static str, chars: usize) -> (tempfile::TempDir, Harness) {
        let dir = tempfile::TempDir::new().unwrap();
        let h = Harness::build_with(Arc::new(KeyedFlowEngine { key, chars }), |app| {
            app.with_persistence(
                Store::at(dir.path()),
                test_slot(dir.path()),
                Some(keyed_flow_state()),
            )
        });
        (dir, h)
    }

    #[test]
    fn text_that_reflows_restores_by_anchor_under_a_new_layout_key() {
        let (_dir, h) = keyed_flow_app("paper-b", 50);
        // Character 230 is on page 4 at 50 characters a page.
        assert_eq!(h.app.view.centre_page(), Some(4));
        assert_eq!(
            h.app.doc_state().unwrap().anchor.map(|a| a.layout),
            Some(Some("paper-b".to_owned()))
        );
    }

    #[test]
    fn text_that_reflows_restores_by_place_under_the_same_layout_key() {
        let (_dir, h) = keyed_flow_app("paper-a", 100);
        assert_eq!(h.app.view.centre_page(), Some(7));
    }

    /// The place a view of `key`'s layout, `chars` characters a page,
    /// comes to when opened in a window with a size at `state`.
    fn keyed_flow_place(key: &'static str, chars: usize, state: DocState) -> ViewState {
        let dir = tempfile::TempDir::new().unwrap();
        let h = Harness::build_with(Arc::new(KeyedFlowEngine { key, chars }), |app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(state))
        });
        h.app.view.state().unwrap()
    }

    #[test]
    fn a_place_waiting_for_a_window_size_is_saved_as_it_is() {
        // Saved under another layout key, the place waits to put the
        // anchor's line at the top: saved as the centre, that line came
        // back half a screen off. Under the same key it waits to centre
        // the saved point, which was saved right before too: that pass
        // only guards it.
        for (key, chars) in [("paper-b", 50), ("paper-a", 100)] {
            let dir = tempfile::TempDir::new().unwrap();
            let unshown = Harness::build_unshown(Arc::new(KeyedFlowEngine { key, chars }), |app| {
                app.with_persistence(
                    Store::at(dir.path()),
                    test_slot(dir.path()),
                    Some(keyed_flow_state()),
                )
            });
            assert_eq!(unshown.app.view.viewport_size(), (0.0, 0.0));
            let saved = unshown.app.doc_state().unwrap();
            assert_eq!(
                keyed_flow_place(key, chars, saved),
                keyed_flow_place(key, chars, keyed_flow_state()),
                "under {key}"
            );
        }
    }

    #[test]
    fn a_reload_before_the_window_has_a_size_keeps_the_waiting_place() {
        // Into the same layout, and into another one where the anchor's
        // line (character 230) is on page 9.
        for (key, chars, page) in [("paper-b", 50, 4), ("paper-c", 25, 9)] {
            let dir = tempfile::TempDir::new().unwrap();
            let opened = Arc::new(KeyedFlowEngine {
                key: "paper-b",
                chars: 50,
            });
            let mut h = Harness::build_unshown(opened, |app| {
                app.with_persistence(
                    Store::at(dir.path()),
                    test_slot(dir.path()),
                    Some(keyed_flow_state()),
                )
            });
            // The reload comes in the first frame, before the view's size.
            h.reload(Arc::new(KeyedFlowEngine { key, chars }), recompiled_key());
            h.frames(3, vec![]);
            assert_eq!(
                h.app.view.state().unwrap(),
                keyed_flow_place(key, chars, keyed_flow_state()),
                "into {key}"
            );
            assert_eq!(h.app.view.centre_page(), Some(page), "into {key}");
        }
    }

    #[test]
    fn a_reload_in_a_window_with_a_size_keeps_the_centre_not_the_anchor() {
        let (_dir, mut h) = keyed_flow_app("paper-b", 50);
        let before = h.app.view.state().unwrap();
        // At 25 characters a page the anchor's line is on page 9.
        h.reload(
            Arc::new(KeyedFlowEngine {
                key: "paper-c",
                chars: 25,
            }),
            recompiled_key(),
        );
        assert_eq!(h.app.view.state().unwrap().centre, before.centre);
    }

    #[test]
    fn the_window_keeps_the_documents_location_map() {
        let h = Harness::build_with(Arc::new(FlowEngine), |app| app);
        assert_eq!(h.app.locations, FlowDocument.locations());
        let pdf = Harness::new();
        assert!(!pdf.app.locations.reflows());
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

    /// The settings `app` shows, for tests outside this module.
    pub(crate) fn settings_of(app: &NoidoApp) -> Settings {
        app.settings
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
        fn build_with(
            engine: Arc<dyn PdfEngine>,
            setup: impl FnOnce(NoidoApp) -> NoidoApp,
        ) -> Self {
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
        fn build_unshown(
            engine: Arc<dyn PdfEngine>,
            setup: impl FnOnce(NoidoApp) -> NoidoApp,
        ) -> Self {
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
                opened: vec![],
                copied: vec![],
                maximized: false,
                fullscreen: false,
                monitor: None,
                reloads,
                repaint_delay: Duration::MAX,
                modifiers: Modifiers::NONE,
                sent_modifiers: Modifiers::NONE,
                max_texture_side,
                focused: true,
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
        }

        fn frames(&mut self, count: usize, mut events: Vec<Event>) {
            for _ in 0..count {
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
                for command in &output.platform_output.commands {
                    match command {
                        egui::OutputCommand::OpenUrl(open) => self.opened.push(open.url.clone()),
                        egui::OutputCommand::CopyText(text) => self.copied.push(text.clone()),
                        _ => {}
                    }
                }
                output.drop_without_applying_deltas();
            }
        }

        /// Hands the app a new version of the document, opened with `engine`
        /// and identified by `key`, and runs a frame.
        fn reload(&mut self, engine: Arc<dyn PdfEngine>, key: DocKey) {
            let bytes = PdfBytes::from(b"new version".to_vec());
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
                engine,
                bytes.clone(),
                self.app.transforms.clone(),
                Box::new(|| {}),
            );
            let reload = crate::watch::Reload {
                renderer,
                thumbnailer,
                sidebar,
                searcher,
                linker,
                info,
                key,
                bytes,
            };
            self.reloads.put(reload);
            self.frames(1, vec![]);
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
                engine,
                bytes.clone(),
                self.app.transforms.clone(),
                Box::new(|| {}),
            );
            self.reloads.put(crate::watch::Reload {
                renderer,
                thumbnailer,
                sidebar,
                searcher,
                linker,
                info,
                key,
                bytes,
            });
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

    #[test]
    fn zoom_in_near_bottom_keeps_centre() {
        let mut h = Harness::new();
        for _ in 0..30 {
            h.press(egui::Key::PageDown, Modifiers::NONE);
        }
        h.press(egui::Key::PageUp, Modifiers::NONE);
        h.frames(5, vec![]);
        let centre = h.centre();
        h.press(egui::Key::Plus, Modifiers::COMMAND);
        h.frames(60, vec![]);
        assert!(
            h.distance_from_centre(centre) < 1.0,
            "drifted {}",
            h.distance_from_centre(centre)
        );
    }

    #[test]
    fn left_drag_pans_both_axes() {
        let mut h = Harness::new();
        h.press(egui::Key::Plus, Modifiers::COMMAND);
        h.press(egui::Key::Plus, Modifiers::COMMAND);
        h.frames(5, vec![]);
        let (x0, y0) = h.app.view.offset();

        let at = |x: f32, y: f32| Event::PointerMoved(pos2(x, y));
        let button = |x: f32, y: f32, pressed: bool| Event::PointerButton {
            pos: pos2(x, y),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.frames(1, vec![at(500.0, 600.0)]);
        h.frames(1, vec![button(500.0, 600.0, true)]);
        for step in 1..=10 {
            let t = step as f32 / 10.0;
            h.frames(1, vec![at(500.0 - 100.0 * t, 600.0 - 200.0 * t)]);
        }
        h.frames(1, vec![button(400.0, 400.0, false)]);
        h.frames(5, vec![]);

        let (x1, y1) = h.app.view.offset();
        assert!(x1 > x0 + 50.0, "x {x0} -> {x1}");
        assert!(y1 > y0 + 150.0, "y {y0} -> {y1}");
    }

    #[test]
    fn shift_f_fits_the_window_to_the_page() {
        let mut h = Harness::new();
        // Zoomed out, so the page is smaller than the window.
        for _ in 0..2 {
            h.press(egui::Key::Minus, Modifiers::COMMAND);
        }
        h.frames(2, vec![]);
        let scale = h.app.view.scale();
        let (width, height) = h.app.view.spread_viewport_size().unwrap();
        assert!(width < h.size.x);

        h.press(egui::Key::F, Modifiers::SHIFT);
        h.frames(8, vec![]);

        let (area_width, area_height) = h.app.view.viewport_size();
        eprintln!(
            "after: window {:?} area {:?} page {width}",
            h.size,
            h.app.view.viewport_size()
        );
        assert!((area_width - width).abs() < 1.0, "{area_width} for {width}");
        assert!(
            (area_height - height).abs() < 1.0,
            "{area_height} for {height}"
        );
        assert!(h.size.x < 900.0, "the window is {} wide", h.size.x);
        assert!(h.size.y < 1000.0, "the window is {} high", h.size.y);
        // The zoom is held, not refitted.
        assert_eq!(h.app.view.scale(), scale);
        assert_eq!(h.app.view.mode(), noido_core::ZoomMode::Custom);
    }

    #[test]
    fn shift_w_fits_the_width_and_leaves_the_height() {
        let mut h = Harness::new();
        for _ in 0..2 {
            h.press(egui::Key::Minus, Modifiers::COMMAND);
        }
        h.frames(2, vec![]);
        let (width, _) = h.app.view.spread_viewport_size().unwrap();
        let height = h.app.view.viewport_size().1;

        h.press(egui::Key::W, Modifiers::SHIFT);
        h.frames(8, vec![]);

        let (area_width, area_height) = h.app.view.viewport_size();
        assert!((area_width - width).abs() < 1.0, "{area_width} for {width}");
        assert!(
            (area_height - height).abs() < 1.0,
            "{area_height} for {height}"
        );
        assert!(h.size.x < 900.0, "the window is {} wide", h.size.x);
        assert!((h.size.y - 1000.0).abs() < 1.0, "window {}", h.size.y);
    }

    #[test]
    fn fitting_the_window_keeps_the_sidebar_its_width() {
        let mut h = Harness::new();
        h.press(egui::Key::F9, Modifiers::NONE);
        for _ in 0..6 {
            h.press(egui::Key::Minus, Modifiers::COMMAND);
        }
        h.frames(3, vec![]);
        let width = h.app.sidebar.width;

        h.press(egui::Key::F, Modifiers::SHIFT);
        h.frames(10, vec![]);

        assert_eq!(h.app.sidebar.width, width);
    }

    #[test]
    fn fitting_the_window_restores_it_first() {
        let mut h = Harness::new();
        h.maximized = true;
        h.frames(1, vec![]);
        h.press(egui::Key::F, Modifiers::SHIFT);
        assert!(
            h.commands
                .contains(&egui::ViewportCommand::Maximized(false))
        );
        let sized = |h: &Harness| {
            h.commands
                .iter()
                .any(|c| matches!(c, egui::ViewportCommand::InnerSize(_)))
        };
        assert!(!sized(&h), "a maximized window takes no size");
        h.frames(8, vec![]);
        assert!(sized(&h));
    }

    #[test]
    fn fitting_the_window_leaves_fit_width_working() {
        let mut h = Harness::new();
        for _ in 0..2 {
            h.press(egui::Key::Minus, Modifiers::COMMAND);
        }
        h.press(egui::Key::F, Modifiers::SHIFT);
        h.frames(8, vec![]);
        h.press(egui::Key::W, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(h.app.view.mode(), noido_core::ZoomMode::FitWidth);
        assert!(h.app.view.layout().content_width() <= h.app.view.viewport_size().0 + 0.5);
    }

    #[test]
    fn fitting_the_window_settles_and_stays() {
        let mut h = Harness::new().solid_bars();
        h.press(egui::Key::C, Modifiers::NONE);
        h.frames(2, vec![]);
        let (width, height) = h.app.view.spread_viewport_size().unwrap();

        h.press(egui::Key::F, Modifiers::SHIFT);
        h.frames(8, vec![]);

        let (area_width, area_height) = h.app.view.viewport_size();
        assert!((area_width - width).abs() < 1.0, "{area_width} for {width}");
        assert!(
            (area_height - height).abs() < 1.0,
            "{area_height} for {height}"
        );
        // The bar a solid theme draws comes along and isn't chased.
        let asked = h.commands.len();
        h.frames(4, vec![]);
        assert_eq!(h.commands.len(), asked, "the window settled");
        // Asking again for the size it has asks for nothing.
        h.press(egui::Key::F, Modifiers::SHIFT);
        h.frames(4, vec![]);
        assert_eq!(h.commands.len(), asked, "nothing to resize");
    }

    #[test]
    fn fitting_the_window_before_it_is_laid_out_asks_nothing() {
        let mut h = Harness::new();
        // As on the first frame, when the window has given the pages no room.
        h.app.view = View::new(vec![noido_engine::Size {
            width: 612.0,
            height: 792.0,
        }]);
        let ctx = h.ctx.clone();
        for action in [Action::FitWindowWidth, Action::FitWindowPage] {
            h.app.apply(&ctx, None, action);
            assert_eq!(h.app.shrink, None, "{action:?}");
        }
    }

    #[test]
    fn fitting_the_window_asks_once_for_a_restore() {
        let mut h = Harness::new();
        h.press(egui::Key::F, Modifiers::SHIFT);
        // A window manager that keeps the window maximized.
        for _ in 0..6 {
            h.maximized = true;
            h.frames(1, vec![]);
        }
        let asked = h
            .commands
            .iter()
            .filter(|command| **command == egui::ViewportCommand::Maximized(false))
            .count();
        assert_eq!(asked, 1, "asked {asked} times");
        assert_eq!(h.app.shrink, None, "the request is dropped");
    }

    /// How many times the app has asked to leave fullscreen.
    fn fullscreen_left(h: &Harness) -> usize {
        h.commands
            .iter()
            .filter(|command| **command == egui::ViewportCommand::Fullscreen(false))
            .count()
    }

    fn fullscreen_harness() -> Harness {
        let mut h = Harness::new();
        h.fullscreen = true;
        h.frames(2, vec![]);
        h
    }

    #[test]
    fn esc_leaves_fullscreen() {
        let mut h = fullscreen_harness();
        h.press(egui::Key::Escape, Modifiers::NONE);
        assert_eq!(fullscreen_left(&h), 1);
    }

    #[test]
    fn esc_out_of_fullscreen_leaves_nothing() {
        let mut h = Harness::new();
        h.frames(2, vec![]);
        h.press(egui::Key::Escape, Modifiers::NONE);
        assert_eq!(fullscreen_left(&h), 0);
    }

    #[test]
    fn esc_clears_a_selection_before_it_leaves_fullscreen() {
        let mut h = fullscreen_harness();
        let at = |char| noido_core::Spot::At(noido_core::Caret { page: 0, char });
        h.app.select.selection = Some(noido_core::Selection {
            anchor: at(0),
            focus: at(3),
        });
        h.press(egui::Key::Escape, Modifiers::NONE);
        assert_eq!(h.app.select.selection, None);
        assert_eq!(fullscreen_left(&h), 0);
        h.frames(1, vec![]);
        h.press(egui::Key::Escape, Modifiers::NONE);
        assert_eq!(fullscreen_left(&h), 1);
    }

    /// The field's Escs come first: one clears the search, one lets go of
    /// the field; the one after leaves fullscreen. macOS keeps the bar in
    /// fullscreen; off it the bar is hidden, so the field is never there.
    #[cfg(target_os = "macos")]
    #[test]
    fn esc_in_the_search_field_stays_in_fullscreen() {
        let mut h = fullscreen_harness();
        h.press(egui::Key::F, Modifiers::COMMAND);
        h.frames(2, vec![]);
        h.typed("cat");
        h.frames(2, vec![]);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.search.is_empty(), "the search is cleared");
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(fullscreen_left(&h), 0);
        h.press(egui::Key::Escape, Modifiers::NONE);
        assert_eq!(fullscreen_left(&h), 1);
    }

    /// The Esc that leaves fullscreen loses its release on the way out,
    /// so egui takes the next Esc for a repeat. Back in fullscreen, the
    /// first Esc still leaves.
    #[test]
    fn esc_leaves_fullscreen_again_after_a_lost_release() {
        let mut h = fullscreen_harness();
        let down = Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        h.frames(1, vec![down.clone()]);
        assert_eq!(fullscreen_left(&h), 1);
        h.frames(2, vec![]);
        assert!(!h.fullscreen);
        h.fullscreen = true;
        h.frames(2, vec![]);
        h.frames(1, vec![down]);
        assert_eq!(fullscreen_left(&h), 2);
    }

    /// A held Esc does one thing: its repeats don't go on to leave.
    #[test]
    fn a_held_esc_clears_a_selection_and_stays_in_fullscreen() {
        let mut h = fullscreen_harness();
        let at = |char| noido_core::Spot::At(noido_core::Caret { page: 0, char });
        h.app.select.selection = Some(noido_core::Selection {
            anchor: at(0),
            focus: at(3),
        });
        let down = |repeat| Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers: Modifiers::NONE,
        };
        h.frames(1, vec![down(false)]);
        assert_eq!(h.app.select.selection, None);
        h.frames(1, vec![down(true)]);
        h.frames(1, vec![down(true)]);
        assert_eq!(fullscreen_left(&h), 0);
    }

    #[test]
    fn esc_with_a_modifier_stays_in_fullscreen() {
        let mut h = fullscreen_harness();
        for modifiers in [Modifiers::SHIFT, Modifiers::COMMAND, Modifiers::ALT] {
            h.press(egui::Key::Escape, modifiers);
        }
        assert_eq!(fullscreen_left(&h), 0);
    }

    /// Mid-drag the window would shrink under the pointer.
    #[test]
    fn esc_while_the_button_is_down_stays_in_fullscreen() {
        let mut h = fullscreen_harness();
        let at = page_point(&h);
        h.frames(1, vec![Event::PointerMoved(at)]);
        h.frames(
            1,
            vec![Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            }],
        );
        h.press(egui::Key::Escape, Modifiers::NONE);
        assert_eq!(fullscreen_left(&h), 0);
    }

    #[test]
    fn esc_stops_editing_a_highlight_before_it_leaves_fullscreen() {
        let mut h = fullscreen_harness();
        h.app.select.editing = Some(0);
        h.press(egui::Key::Escape, Modifiers::NONE);
        assert_eq!(h.app.select.editing, None);
        assert_eq!(fullscreen_left(&h), 0);
        h.press(egui::Key::Escape, Modifiers::NONE);
        assert_eq!(fullscreen_left(&h), 1);
    }

    /// A button focused with Tab: Esc lets go of it first. Off macOS the
    /// bar is hidden in fullscreen, so the buttons to focus are the
    /// sidebar's.
    #[test]
    fn esc_lets_go_of_a_focused_button_before_it_leaves_fullscreen() {
        let mut h = fullscreen_harness();
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        h.press(egui::Key::Tab, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(
            h.ctx.memory(|m| m.focused().is_some()),
            "Tab focused nothing"
        );
        assert!(!h.ctx.text_edit_focused(), "a field, not a button");
        h.press(egui::Key::Escape, Modifiers::NONE);
        assert_eq!(fullscreen_left(&h), 0);
        h.frames(1, vec![]);
        h.press(egui::Key::Escape, Modifiers::NONE);
        assert_eq!(fullscreen_left(&h), 1);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn esc_closing_the_menu_stays_in_fullscreen() {
        let mut h = fullscreen_harness();
        h.click(h.app.bar.menu.center());
        h.frames(2, vec![]);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(fullscreen_left(&h), 0);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn f11_enters_fullscreen() {
        let mut h = Harness::new();
        h.press(egui::Key::F11, Modifiers::NONE);
        assert!(h.fullscreen, "F11 did not enter fullscreen");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn f11_leaves_fullscreen() {
        let mut h = fullscreen_harness();
        h.press(egui::Key::F11, Modifiers::NONE);
        assert!(!h.fullscreen, "F11 did not leave fullscreen");
    }

    /// A held key repeats at the keyboard's rate: the window would flip
    /// in and out under it.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_held_f11_toggles_fullscreen_once() {
        let mut h = Harness::new();
        h.frames(1, vec![key_event(egui::Key::F11, true, false)]);
        assert!(h.fullscreen, "F11 did not enter fullscreen");
        for _ in 0..2 {
            h.frames(1, vec![key_event(egui::Key::F11, true, true)]);
            assert!(h.fullscreen, "a repeat of F11 left fullscreen");
        }
        h.frames(1, vec![key_event(egui::Key::F11, false, false)]);
        h.frames(1, vec![key_event(egui::Key::F11, true, false)]);
        assert!(!h.fullscreen, "a fresh F11 did not leave fullscreen");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_menu_enters_fullscreen() {
        let mut h = Harness::new();
        open_menu(&mut h);
        h.click_text("Full screen");
        h.frames(2, vec![]);
        assert!(h.fullscreen, "the menu did not enter fullscreen");
    }

    /// Fullscreen is the pages and nothing else: no bar, and no menu where
    /// its button was.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn fullscreen_hides_the_title_bar() {
        let mut h = Harness::new();
        let menu = h.app.bar.menu;
        assert_ne!(menu, Rect::NOTHING);
        h.fullscreen = true;
        h.frames(2, vec![]);
        assert_eq!(h.app.bar.menu, Rect::NOTHING, "the bar is still drawn");
        let pages = h.app.last_scroll.expect("no pages").inner;
        assert_eq!(pages.top(), 0.0, "the pages start below the window's top");
        h.click(menu.center());
        h.frames(2, vec![]);
        assert!(h.text_rect("Open…").is_none(), "the hidden menu opened");
    }

    /// Fullscreen gives the pages the window: no margin above, below or
    /// beside them. Fit page takes the whole height.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn fullscreen_fit_page_fills_the_height() {
        let mut h = Harness::new();
        h.press(egui::Key::F, Modifiers::NONE);
        h.press(egui::Key::F11, Modifiers::NONE);
        h.frames(3, vec![]);
        assert!(h.fullscreen);
        let rect = h.app.view.layout().page_rect(0).expect("no page");
        assert_eq!(rect.y, 0.0, "the page keeps a margin above it");
        assert!(
            (rect.height - h.size.y).abs() < 1.0,
            "the page is {} tall in a {} window",
            rect.height,
            h.size.y
        );
        let pages = h.app.last_scroll.expect("no pages").inner;
        assert_eq!(pages.top(), 0.0, "the desk keeps a band above the pages");
        assert_eq!(pages.left(), 0.0, "the desk keeps a band at the side");
        assert_eq!(pages.right(), h.size.x, "the desk keeps a band at the side");
    }

    /// Fit width in fullscreen fills the width, from the window's top.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn fullscreen_fit_width_fills_the_width() {
        let mut h = Harness::new();
        h.press(egui::Key::W, Modifiers::NONE);
        h.press(egui::Key::F11, Modifiers::NONE);
        h.frames(3, vec![]);
        let rect = h.app.view.layout().page_rect(0).expect("no page");
        assert_eq!(rect.x, 0.0, "the page keeps a margin beside it");
        assert_eq!(rect.y, 0.0, "the page keeps a margin above it");
        assert!(
            (rect.width - h.size.x).abs() < 1.0,
            "the page is {} wide in a {} window",
            rect.width,
            h.size.x
        );
        let pages = h.app.last_scroll.expect("no pages").inner;
        assert_eq!(pages.left(), 0.0);
        assert_eq!(pages.top(), 0.0);
    }

    /// A custom zoom is no fit, but fullscreen still gives it the window.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn fullscreen_custom_zoom_keeps_no_margin() {
        let mut h = Harness::new();
        h.press(egui::Key::F11, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(h.app.last_scroll.expect("no pages").inner.top(), 0.0);
        h.press(egui::Key::Equals, Modifiers::COMMAND);
        h.frames(2, vec![]);
        assert_eq!(h.app.view.mode(), noido_core::ZoomMode::Custom);
        let rect = h.app.view.layout().page_rect(0).expect("no page");
        assert_eq!(rect.x, 0.0, "the page's margin is back");
        assert_eq!(rect.y, 0.0, "the page's margin is back");
        let pages = h.app.last_scroll.expect("no pages").inner;
        assert_eq!(pages.top(), 0.0, "the desk's band is back");
        assert_eq!(pages.left(), 0.0, "the desk's band is back");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn leaving_fullscreen_brings_the_title_bar_back() {
        let mut h = fullscreen_harness();
        assert_eq!(h.app.bar.menu, Rect::NOTHING);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(!h.fullscreen);
        assert_ne!(h.app.bar.menu, Rect::NOTHING, "no bar after leaving");
    }

    /// Search lives in the bar, so its shortcut goes back to it.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn mod_f_leaves_fullscreen_and_focuses_the_search_field() {
        let mut h = fullscreen_harness();
        h.press(egui::Key::F, Modifiers::COMMAND);
        h.frames(2, vec![]);
        assert!(!h.fullscreen, "the search field needs the bar");
        assert!(h.ctx.text_edit_focused(), "the search field is not focused");
    }

    /// The field and the bar go together: the focus they held must not
    /// keep Esc for itself.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn esc_leaves_fullscreen_after_entering_it_from_the_search_field() {
        let mut h = Harness::new();
        h.press(egui::Key::F, Modifiers::COMMAND);
        h.frames(2, vec![]);
        assert!(h.ctx.text_edit_focused(), "the search field is not focused");
        h.press(egui::Key::F11, Modifiers::NONE);
        assert!(
            h.fullscreen,
            "F11 must reach the window while the field has focus"
        );
        h.frames(2, vec![]);
        h.press(egui::Key::Escape, Modifiers::NONE);
        assert_eq!(fullscreen_left(&h), 1, "the hidden field kept the Esc");
    }

    /// A window that has been asked for a size can't be fullscreen: asking
    /// for both would leave fullscreen again.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn entering_fullscreen_drops_a_pending_fit_window_request() {
        let mut h = Harness::new();
        h.app.shrink = Some(Shrink::new(300.0, 400.0));
        let ctx = h.ctx.clone();
        h.app.apply(&ctx, None, Action::ToggleFullScreen);
        assert_eq!(
            h.app.shrink, None,
            "the window would leave fullscreen to fit"
        );
    }

    /// The menu is the bar's; leaving it in egui's memory for a frame
    /// would let it swallow the next Esc.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn entering_fullscreen_closes_the_menu() {
        let mut h = Harness::new();
        open_menu(&mut h);
        assert!(h.text_rect("Open…").is_some(), "the menu is not open");
        h.press(egui::Key::F11, Modifiers::NONE);
        assert!(h.fullscreen);
        h.press(egui::Key::Escape, Modifiers::NONE);
        assert!(!h.fullscreen, "the menu kept the Esc");
    }

    /// Fit window is the window's size, not the page's, so it can't happen
    /// in fullscreen: the request takes the window out first.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn fitting_the_window_leaves_fullscreen_first() {
        let mut h = fullscreen_harness();
        h.press(egui::Key::F, Modifiers::SHIFT);
        h.frames(8, vec![]);
        assert!(!h.fullscreen, "the window can't be sized in fullscreen");
        assert!(
            h.commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::InnerSize(_))),
            "the window was not sized"
        );
    }

    #[test]
    fn esc_closing_document_info_stays_in_fullscreen() {
        let mut h = with_info_source(b"Info Title");
        h.fullscreen = true;
        show_info(&mut h);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(fullscreen_left(&h), 0);
    }

    #[test]
    fn fitting_the_window_stops_at_the_screen() {
        let mut h = Harness::new();
        let screen = vec2(700.0, 600.0);
        h.monitor = Some(screen);
        h.size = vec2(500.0, 400.0);
        h.frames(2, vec![]);
        // Zoomed in until the page is bigger than the screen both ways.
        for _ in 0..6 {
            h.press(egui::Key::Equals, Modifiers::COMMAND);
        }
        h.frames(2, vec![]);
        let (page_width, _) = h.app.view.spread_viewport_size().unwrap();
        assert!(page_width > screen.x, "the page is {page_width} wide");

        h.press(egui::Key::F, Modifiers::SHIFT);
        h.frames(8, vec![]);

        assert!(
            (h.size.x - screen.x).abs() < 1.0,
            "the window is {} wide",
            h.size.x
        );
        assert!(
            (h.size.y - screen.y).abs() < 1.0,
            "the window is {} high",
            h.size.y
        );
        let asked = h.commands.len();
        h.frames(4, vec![]);
        assert_eq!(h.commands.len(), asked, "the window settled");
    }

    #[test]
    fn fitting_the_window_restores_a_fullscreen_window_first() {
        let mut h = Harness::new();
        h.fullscreen = true;
        h.frames(1, vec![]);
        h.press(egui::Key::F, Modifiers::SHIFT);
        let restores = |h: &Harness| {
            h.commands
                .iter()
                .filter(|command| **command == egui::ViewportCommand::Fullscreen(false))
                .count()
        };
        let sized = |h: &Harness| {
            h.commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::InnerSize(_)))
        };
        assert_eq!(restores(&h), 1);
        assert!(!sized(&h), "a fullscreen window takes no size");
        h.frames(8, vec![]);
        assert!(sized(&h));
    }

    #[test]
    fn fitting_the_window_asks_once_for_a_fullscreen_restore() {
        let mut h = Harness::new();
        h.press(egui::Key::F, Modifiers::SHIFT);
        // A window manager that keeps the window full screen.
        for _ in 0..6 {
            h.fullscreen = true;
            h.frames(1, vec![]);
        }
        let asked = h
            .commands
            .iter()
            .filter(|command| **command == egui::ViewportCommand::Fullscreen(false))
            .count();
        assert_eq!(asked, 1, "asked {asked} times");
        assert_eq!(h.app.shrink, None, "the request is dropped");
    }

    #[test]
    fn fitting_the_window_twice_before_it_resizes_asks_once() {
        let mut h = Harness::new();
        for _ in 0..2 {
            h.press(egui::Key::Minus, Modifiers::COMMAND);
        }
        h.frames(2, vec![]);
        let (width, _) = h.app.view.spread_viewport_size().unwrap();
        let height = h.app.view.viewport_size().1;

        // Both presses in the frame that resizes: the second replaces the
        // request the first has not settled yet.
        let shift = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::SHIFT,
        };
        h.frames(1, vec![shift(egui::Key::F), shift(egui::Key::W)]);
        h.frames(8, vec![]);

        let (area_width, area_height) = h.app.view.viewport_size();
        assert!((area_width - width).abs() < 1.0, "{area_width} for {width}");
        // The width press keeps the height the page area had: the last press
        // is the one that counts.
        assert!(
            (area_height - height).abs() < 1.0,
            "{area_height} for {height}"
        );
        // One ask for the replacement, then it settles.
        let sized = |h: &Harness| {
            h.commands
                .iter()
                .filter(|command| matches!(command, egui::ViewportCommand::InnerSize(_)))
                .count()
        };
        assert_eq!(sized(&h), 1, "asked {} times", sized(&h));
        let asked = h.commands.len();
        h.frames(4, vec![]);
        assert_eq!(h.commands.len(), asked, "the window settled");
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

    #[test]
    fn fitting_the_window_with_no_pages_does_nothing() {
        let mut h = harness_with_no_pages(|app| app);
        let size = h.size;
        let mode = h.app.view.mode();
        let scale = h.app.view.scale();
        let ctx = h.ctx.clone();
        for action in [Action::FitWindowWidth, Action::FitWindowPage] {
            h.app.apply(&ctx, None, action);
            assert_eq!(h.app.shrink, None, "{action:?}");
        }
        h.frames(6, vec![]);

        assert_eq!(h.size, size, "the window moved");
        assert_eq!(
            h.commands
                .iter()
                .filter(|command| matches!(command, egui::ViewportCommand::InnerSize(_)))
                .count(),
            0,
            "asked for a size"
        );
        assert_eq!(h.app.view.mode(), mode);
        assert_eq!(h.app.view.scale(), scale);
    }

    #[test]
    fn c_switches_to_paged_and_page_down_flips() {
        let mut h = Harness::new();
        h.press(egui::Key::C, Modifiers::NONE);
        assert_eq!(h.app.view.current_spread(), Some(0));
        for _ in 0..3 {
            h.press(egui::Key::PageDown, Modifiers::NONE);
            h.frames(2, vec![]);
        }
        assert_eq!(h.app.view.current_spread(), Some(1));
    }

    /// The screen edge lines drawn last frame: (left, right, y) each.
    fn edge_lines(h: &Harness) -> Vec<(f32, f32, f32)> {
        fn find(shape: &egui::Shape, out: &mut Vec<(f32, f32, f32)>) {
            match shape {
                egui::Shape::LineSegment { points, stroke }
                    if stroke.width == FLASH_OUTLINE_WIDTH =>
                {
                    out.push((points[0].x, points[1].x, points[0].y));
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

    fn key_event(key: egui::Key, pressed: bool, repeat: bool) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn page_down_flashes_old_bottom_edge_once_released() {
        let mut h = Harness::new();
        let (_, top) = h.app.view.offset();
        let height = h.app.view.viewport_size().1;
        let edge = h.app.view.layout().doc_point(0.0, top + height).unwrap();
        h.frames(1, vec![key_event(egui::Key::PageDown, true, false)]);
        h.frames(2, vec![]);
        assert!(edge_lines(&h).is_empty(), "not while held");

        h.frames(1, vec![key_event(egui::Key::PageDown, false, false)]);
        let lines = edge_lines(&h);
        assert_eq!(lines.len(), 1, "{lines:?}");
        let page = h.app.view.layout().page_rect(edge.page).unwrap();
        let at = screen_pos(&h, edge.page, 0.0, edge.y);
        let left = screen_pos(&h, edge.page, 0.0, 0.0).x;
        assert!((lines[0].2 - at.y).abs() < 1.0, "{lines:?} vs {at:?}");
        assert!((lines[0].0 - left).abs() < 1.0);
        assert!((lines[0].1 - (left + page.width)).abs() < 1.0);

        h.frames(70, vec![]);
        assert!(edge_lines(&h).is_empty());
    }

    #[test]
    fn held_page_down_flashes_nothing() {
        let mut h = Harness::new();
        h.frames(1, vec![key_event(egui::Key::PageDown, true, false)]);
        h.frames(1, vec![key_event(egui::Key::PageDown, true, true)]);
        h.frames(1, vec![key_event(egui::Key::PageDown, false, false)]);
        h.frames(2, vec![]);
        assert!(edge_lines(&h).is_empty());

        // A tap after it flashes again.
        h.frames(1, vec![key_event(egui::Key::PageDown, true, false)]);
        h.frames(1, vec![key_event(egui::Key::PageDown, false, false)]);
        assert_eq!(edge_lines(&h).len(), 1);
    }

    #[test]
    fn paged_flip_flashes_no_edge() {
        let mut h = Harness::new();
        h.press(egui::Key::C, Modifiers::NONE);
        for _ in 0..5 {
            // Each scroll's flash fades before the next press.
            h.frames(70, vec![]);
            h.frames(1, vec![key_event(egui::Key::PageDown, true, false)]);
            h.frames(1, vec![key_event(egui::Key::PageDown, false, false)]);
            if h.app.view.current_spread() == Some(1) {
                break;
            }
        }
        assert_eq!(h.app.view.current_spread(), Some(1));
        assert!(edge_lines(&h).is_empty());
    }

    /// Taps `key`: down a frame, up the next.
    fn tap_page_key(h: &mut Harness, key: egui::Key) {
        h.frames(1, vec![key_event(key, true, false)]);
        h.frames(1, vec![key_event(key, false, false)]);
    }

    #[test]
    fn reload_drops_the_screen_edge() {
        let mut h = Harness::new();
        tap_page_key(&mut h, egui::Key::PageDown);
        assert_eq!(edge_lines(&h).len(), 1);
        h.reload(
            Arc::new(TextEngine::new(&[&["text"] as &[&str]; 10])),
            recompiled_key(),
        );
        h.frames(1, vec![]);
        assert!(edge_lines(&h).is_empty());
        assert!(h.app.screen_edge.is_none());
    }

    #[test]
    fn a_jump_drops_a_showing_screen_edge() {
        let mut h = Harness::new();
        tap_page_key(&mut h, egui::Key::PageDown);
        assert_eq!(edge_lines(&h).len(), 1);
        h.press(egui::Key::End, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(edge_lines(&h).is_empty());
        assert!(h.app.screen_edge.is_none());
    }

    #[test]
    fn a_jump_drops_a_pending_screen_edge() {
        let mut h = Harness::new();
        h.frames(1, vec![key_event(egui::Key::PageDown, true, false)]);
        h.press(egui::Key::Home, Modifiers::NONE);
        h.frames(1, vec![key_event(egui::Key::PageDown, false, false)]);
        h.frames(2, vec![]);
        assert!(edge_lines(&h).is_empty());
        assert!(h.app.screen_edge.is_none());
    }

    #[test]
    fn a_page_opened_while_page_down_repeats_flashes_nothing() {
        let mut h = Harness::new();
        // Opened before the key starts repeating, as a click on the
        // menu's Settings does: the repeats all come behind the page.
        h.frames(1, vec![key_event(egui::Key::PageDown, true, false)]);
        h.app.queue(Action::OpenSettings);
        h.frames(1, vec![]);
        assert!(h.app.settings_page.is_some());
        h.frames(2, vec![key_event(egui::Key::PageDown, true, true)]);
        h.frames(1, vec![key_event(egui::Key::PageDown, false, false)]);
        h.app.settings_page = None;
        h.frames(2, vec![]);
        assert!(edge_lines(&h).is_empty());
        assert!(h.app.screen_edge.is_none());
    }

    #[test]
    fn a_finished_screen_edge_off_the_shown_pages_is_forgotten() {
        let mut h = Harness::new();
        h.press(egui::Key::C, Modifiers::NONE);
        h.frames(2, vec![]);
        let off = noido_core::DocPoint {
            page: 9,
            x: 0.0,
            y: 0.0,
        };
        assert!(h.app.view.layout().page_rect(off.page).is_none());
        h.app.screen_edge = Some((off, Some(h.time)));
        h.frames(70, vec![]);
        assert!(h.app.screen_edge.is_none());
    }

    #[test]
    fn a_page_key_that_moves_nothing_keeps_the_fading_line() {
        let mut h = Harness::new();
        h.press(egui::Key::End, Modifiers::NONE);
        h.frames(2, vec![]);
        tap_page_key(&mut h, egui::Key::PageUp);
        // Back down until a press moves nothing: the line from the last
        // press that moved fades on.
        let mut moved = true;
        for _ in 0..5 {
            let before = h.app.view.offset();
            tap_page_key(&mut h, egui::Key::PageDown);
            moved = h.app.view.offset() != before;
            if !moved {
                break;
            }
        }
        assert!(!moved, "never reached the end");
        assert_eq!(edge_lines(&h).len(), 1);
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

    #[test]
    fn a_fling_glides_on() {
        let mut h = Harness::new();
        h.frames(2, vec![]);
        fling(&mut h);
        let before = h.app.view.offset().1;
        h.frames(5, vec![]);
        assert!(h.app.view.offset().1 > before);
    }

    #[test]
    fn a_zoom_stops_a_glide() {
        let mut h = Harness::new();
        h.frames(2, vec![]);
        fling(&mut h);
        h.press(egui::Key::Plus, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert_eq!(glide(&h), Vec2::ZERO);
        // The zoom settles; a glide would still be running.
        h.frames(10, vec![]);
        let after = h.app.view.offset();
        h.frames(5, vec![]);
        assert_eq!(h.app.view.offset(), after, "glided on");
    }

    #[test]
    fn a_key_stops_a_glide() {
        let mut h = Harness::new();
        h.frames(2, vec![]);
        fling(&mut h);
        h.press(egui::Key::ArrowDown, Modifiers::NONE);
        h.frames(1, vec![]);
        let after = h.app.view.offset();
        h.frames(5, vec![]);
        assert_eq!(h.app.view.offset(), after, "glided on");
    }

    #[test]
    fn a_thumbnail_click_stops_a_glide() {
        let mut h = with_sidebar(RecordingEngine::default());
        h.frames(3, vec![]);
        fling(&mut h);
        let page = *drawn_pages(&h).last().unwrap();
        click_thumbnail(&mut h, page);
        h.frames(1, vec![]);
        assert_eq!(
            h.app.chosen,
            Some(page),
            "the glide cleared the clicked page"
        );
        let after = h.app.view.offset();
        h.frames(5, vec![]);
        assert_eq!(h.app.view.offset(), after, "glided on");
    }

    #[test]
    fn only_the_primary_button_pans() {
        let mut h = Harness::new();
        h.frames(2, vec![]);
        let at = h.app.last_scroll.unwrap().inner.center();
        for button in [
            egui::PointerButton::Secondary,
            egui::PointerButton::Middle,
            egui::PointerButton::Extra1,
            egui::PointerButton::Extra2,
        ] {
            let before = h.app.view.offset();
            h.drag_with(button, at, vec2(0.0, -120.0));
            h.frames(5, vec![]);
            assert_eq!(h.app.view.offset(), before, "{button:?} panned");
        }
        h.drag(at, vec2(0.0, -120.0));
        assert!(h.app.view.offset().1 > 0.0, "the primary button didn't pan");
    }

    #[test]
    fn arrow_down_scrolls_a_step() {
        let mut h = Harness::new();
        h.frames(2, vec![]);
        h.press(egui::Key::ArrowDown, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(h.app.view.offset().1, noido_core::SCROLL_STEP);
    }

    #[test]
    fn arrows_move_the_cursor_while_searching() {
        let mut h = Harness::new();
        focus_search(&mut h);
        h.press(egui::Key::ArrowDown, Modifiers::NONE);
        h.press(egui::Key::ArrowRight, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(h.app.view.offset(), (0.0, 0.0));
    }

    #[test]
    fn arrows_leave_the_view_while_menu_is_open() {
        let mut h = Harness::new();
        h.click(h.app.bar.menu.center());
        h.frames(2, vec![]);
        assert!(egui::Popup::is_any_open(&h.ctx), "menu not open");
        h.press(egui::Key::ArrowDown, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(h.app.view.offset(), (0.0, 0.0));
    }

    #[test]
    fn arrows_leave_the_view_while_a_widget_has_focus() {
        let mut h = Harness::new();
        h.press(egui::Key::Tab, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.ctx.memory(|m| m.focused().is_some()), "nothing focused");
        h.press(egui::Key::ArrowDown, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(h.app.view.offset(), (0.0, 0.0));
    }

    /// Tabs to the title bar's sidebar toggle.
    fn tab_to_the_sidebar_toggle(h: &mut Harness) {
        let toggle = h.app.bar.sidebar;
        for _ in 0..20 {
            h.press(egui::Key::Tab, Modifiers::NONE);
            let focused = h.ctx.memory(|m| m.focused());
            if focused
                .and_then(|id| h.ctx.read_response(id))
                .map(|r| r.rect)
                == Some(toggle)
            {
                h.frames(1, vec![]);
                return;
            }
        }
        panic!("Tab never reached the sidebar toggle");
    }

    /// A click leaves an icon button without the keys, even one that had
    /// them from Tab: egui lets go of focus only for a click elsewhere,
    /// and Space or Enter would press the button again. Neither is one
    /// of the app's keys, so nothing else should happen.
    #[test]
    fn a_clicked_icon_button_does_not_take_space_or_enter() {
        for key in [egui::Key::Space, egui::Key::Enter] {
            for tab_first in [false, true] {
                let mut h = Harness::new();
                if tab_first {
                    tab_to_the_sidebar_toggle(&mut h);
                }
                h.click(h.app.bar.sidebar.center());
                h.frames(2, vec![]);
                assert!(h.app.sidebar.open, "the click did not open the sidebar");
                h.press(key, Modifiers::NONE);
                h.frames(2, vec![]);
                assert!(
                    h.app.sidebar.open,
                    "{key:?} pressed the button again (tab first: {tab_first})"
                );
            }
        }
    }

    /// A button reached with Tab still presses with Space or Enter.
    #[test]
    fn an_icon_button_reached_with_tab_presses_with_space_or_enter() {
        for key in [egui::Key::Space, egui::Key::Enter] {
            let mut h = Harness::new();
            tab_to_the_sidebar_toggle(&mut h);
            h.press(key, Modifiers::NONE);
            h.frames(2, vec![]);
            assert!(h.app.sidebar.open, "{key:?} did not press the button");
        }
    }

    #[test]
    fn alt_arrows_go_back_and_forward_while_a_widget_has_focus() {
        // egui moves focus with plain arrows only: Alt+arrows are Back and
        // Forward still.
        let mut h = Harness::new();
        h.press(egui::Key::End, Modifiers::NONE);
        let last = h.centre().page;
        assert_ne!(last, 0);
        h.press(egui::Key::Tab, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.ctx.memory(|m| m.focused().is_some()), "nothing focused");
        assert!(!h.ctx.text_edit_focused());
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        assert_eq!(h.centre().page, 0);
        h.press(egui::Key::ArrowRight, Modifiers::ALT);
        assert_eq!(h.centre().page, last);
    }

    #[test]
    fn alt_arrows_stay_in_a_text_field() {
        // A text field moves by word with them.
        let mut h = Harness::new();
        h.press(egui::Key::End, Modifiers::NONE);
        let last = h.centre().page;
        assert_ne!(last, 0);
        focus_search(&mut h);
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        h.frames(2, vec![]);
        assert_eq!(h.centre().page, last);
        assert!(h.ctx.text_edit_focused());
    }

    #[test]
    fn arrow_that_moves_nothing_keeps_place_at_hit() {
        // Continuous fit width: left and right have nowhere to go.
        let mut h = searching(&more_cats());
        search_for(&mut h, "cat");
        h.press(egui::Key::G, Modifiers::COMMAND);
        // Out of the search field.
        h.click(h.app.last_scroll.unwrap().inner.center());
        h.frames(2, vec![]);
        assert!(!h.ctx.text_edit_focused());
        assert!(h.app.search_state.at_hit);
        h.press(egui::Key::ArrowRight, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.search_state.at_hit);
    }

    /// What the renders of the pages in `keep` take, as the app counts them.
    fn kept_bytes(h: &Harness, keep: &Keep) -> u64 {
        let layout = h.app.view.layout();
        let scale = h.app.view.scale() * h.ctx.pixels_per_point();
        let max_side = render_side_limit(h.ctx.input(|i| i.max_texture_side));
        (0..layout.page_count())
            .filter(|page| keep.contains(*page))
            .map(|page| render_bytes(layout.page_size(page).unwrap(), scale, max_side))
            .sum()
    }

    #[test]
    fn a_default_window_keeps_the_whole_spread_window() {
        // Slow enough that the cheap-document rule leaves it alone.
        let engine = SlowRecordingEngine::default();
        let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
        h.until(|_| engine.0.pages().len() > 1);
        h.frames(2, vec![]);
        let layout = h.app.view.layout();
        let window = window_keep(layout.spread_count(), 0, KEEP);
        let pages =
            layout.spread_pages(window.start).start..layout.spread_pages(window.end - 1).end;
        assert_eq!(h.app.renderer.keep(), Keep::from(pages));
    }

    #[test]
    fn a_large_window_keeps_what_fits_the_budget() {
        // Slow pages, or the cheap rule answers instead of the budget.
        let engine = SlowRecordingEngine::default();
        let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
        h.size = vec2(1512.0, 982.0);
        h.ctx.set_pixels_per_point(2.0);
        h.until(|_| engine.0.pages().len() > 2);
        h.frames(2, vec![]);
        let keep = h.app.renderer.keep();
        let bytes = kept_bytes(&h, &keep);
        assert!(
            bytes <= PAGE_TEXTURE_BUDGET,
            "{} MB kept against a {} MB budget",
            bytes / (1024 * 1024),
            PAGE_TEXTURE_BUDGET / (1024 * 1024)
        );
        // As far as it goes: one spread more would not fit. `window_bytes`
        // takes the count `window_keep` does, so the kept count is one less
        // than the pages it covers.
        let pages = keep.window.len();
        assert!(
            window_bytes(&h, pages) > PAGE_TEXTURE_BUDGET,
            "kept {pages} pages, and the next window fit too"
        );
        let whole = window_keep(h.app.view.layout().spread_count(), 0, KEEP);
        assert!(
            keep.window.len() < whole.len(),
            "kept {} spreads, the window is {}",
            keep.window.len(),
            whole.len()
        );
    }

    /// What a window of `spreads` spreads around the first page would take.
    fn window_bytes(h: &Harness, spreads: usize) -> u64 {
        let layout = h.app.view.layout();
        let window = window_keep(layout.spread_count(), 0, spreads);
        let pages =
            layout.spread_pages(window.start).start..layout.spread_pages(window.end - 1).end;
        kept_bytes(h, &Keep::from(pages))
    }

    #[test]
    fn a_tiny_budget_keeps_the_page_and_the_one_beside_it() {
        // Slow pages, so the budget rather than the cheap rule answers.
        let engine = SlowRecordingEngine::default();
        let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app.with_texture_budget(1));
        // A byte holds the page on screen and no other, so the wait is only
        // for the app to be rendering at all; what it keeps is the claim.
        h.until(|_| !engine.0.pages().is_empty());
        h.frames(2, vec![]);
        let keep = h.app.renderer.keep();
        assert_eq!(
            keep,
            Keep::from(0..2),
            "the floor let another page through: {keep:?}"
        );
    }

    #[test]
    fn the_floor_keeps_the_spread_and_its_neighbours() {
        let engine = SlowRecordingEngine::default();
        let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app.with_texture_budget(1));
        go_to(&mut h, 5);
        // The page jumped to is the one a byte can hold, so it is the one
        // that shows the jump was taken.
        h.until(|_| engine.0.pages().iter().any(|&page| page >= 4));
        h.frames(2, vec![]);
        // The focus the app keeps its window around.
        let focus = h
            .app
            .view
            .layout()
            .spread_of(h.app.focus.unwrap_or(pages_shown(&h).start));
        assert!(focus > 1, "not scrolled into the document: focus {focus}");
        let keep = h.app.renderer.keep();
        for spread in focus.saturating_sub(1)..=(focus + 1) {
            let pages = h.app.view.layout().spread_pages(spread);
            for page in pages {
                assert!(
                    keep.contains(page),
                    "page {} beside focus spread {focus} dropped: {keep:?}",
                    page + 1
                );
            }
        }
    }

    #[test]
    fn the_cost_estimate_follows_a_zoom() {
        // 10 ms a megapixel is well inside a frame at this window, and well
        // outside it once a page is zoomed in to six times the pixels.
        let mut h = Harness::build_with(Arc::new(RecordingEngine::default()), |app| {
            app.with_render_cost(10.0)
        });
        h.frames(2, vec![]);
        let close = h.app.renderer.keep();
        assert_eq!(
            close.window.len(),
            2,
            "at a small scale it should keep only what is beside: {close:?}"
        );
        for _ in 0..4 {
            h.press(egui::Key::Plus, Modifiers::COMMAND);
        }
        h.frames(2, vec![]);
        let zoomed = h.app.renderer.keep();
        assert!(
            zoomed.window.len() > 2,
            "kept only {zoomed:?} after zooming in, where a page is slow again"
        );
    }

    #[test]
    fn a_cheap_document_keeps_only_what_is_beside_the_reader() {
        let engine = RecordingEngine::default();
        let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
        // The cheap rule asks for the two pages beside the reader, so the
        // wait is for those two and the assertion says no other came.
        h.until(|_| engine.pages().contains(&0) && engine.pages().contains(&1));
        assert_eq!(
            engine.pages(),
            std::collections::BTreeSet::from([0, 1]),
            "rendered beyond the window"
        );
        h.frames(2, vec![]);
        assert_eq!(h.app.renderer.keep(), Keep::from(0..2));
    }

    #[test]
    fn renders_stay_within_the_backend_texture_limit() {
        // 1024 is the smallest limit egui's own text atlas takes, and well
        // under a page at this window's fit: without the cap the page would
        // be asked for at about 1130 pixels tall.
        let engine = RecordingEngine::default();
        let mut h = Harness::build_with_limit(Arc::new(engine.clone()), 1024, |app| app);
        h.until(|_| !engine.recorded().is_empty());
        assert!(!engine.recorded().is_empty(), "no page was rendered");
        let layout = h.app.view.layout();
        for (page, scale) in engine.recorded() {
            let size = layout.page_size(page).expect("page in range");
            let side = size.width.max(size.height) * scale;
            assert!(
                side <= 1024.5,
                "page {} rendered {side} pixels on its long side, over the backend's 1024",
                page + 1
            );
        }
    }

    #[test]
    fn a_slow_document_keeps_the_spread_window() {
        let engine = SlowRecordingEngine::default();
        let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
        h.until(|_| engine.0.pages().len() > 2);
        h.frames(2, vec![]);
        let keep = h.app.renderer.keep();
        assert!(
            keep.window.len() > 2,
            "kept only {} spreads of a slow document",
            keep.window.len()
        );
    }

    #[test]
    fn only_kept_pages_are_requested() {
        // A cheap document keeps the two pages beside the reader, while the
        // prefetch reaches six pages past them: a page asked for beyond the
        // window is one the renderer has to drop, and one reaching the engine
        // here is the failure.
        let engine = RecordingEngine::default();
        let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
        h.until(|_| !engine.pages().is_empty());
        h.frames(10, vec![]);
        let keep = h.app.renderer.keep();
        for page in engine.pages() {
            assert!(
                keep.contains(page),
                "page {} rendered but not kept",
                page + 1
            );
        }
    }

    #[test]
    fn dual_paged_prefetches_whole_next_spread() {
        let mut h = Harness::new();
        // Paged first, so continuous mode never rendered the later pages.
        h.press(egui::Key::C, Modifiers::NONE);
        h.press(egui::Key::D, Modifiers::NONE);
        assert_eq!(h.app.view.current_spread(), Some(0));
        let ready = |h: &Harness| (0..4).all(|page| h.app.textures.contains_key(&page));
        h.until(|h| ready(h));
        assert!(ready(&h), "textures: {:?}", h.app.textures.keys());
    }

    #[test]
    fn d_switches_to_dual() {
        let mut h = Harness::new();
        h.press(egui::Key::D, Modifiers::NONE);
        assert!(h.app.view.dual());
        let layout = h.app.view.layout();
        assert!(layout.page_rect(1).unwrap().x > layout.page_rect(0).unwrap().x);
    }

    #[test]
    fn o_puts_page_one_alone_on_the_right() {
        let mut h = Harness::new();
        h.press(egui::Key::D, Modifiers::NONE);
        h.press(egui::Key::O, Modifiers::NONE);
        assert!(!h.app.view.odd_left());
        let layout = h.app.view.layout();
        assert_eq!(layout.spread_pages(0), 0..1);
        assert_eq!(
            layout.page_rect(0).unwrap().x,
            layout.page_rect(2).unwrap().x
        );
        assert!(!h.app.view.state().unwrap().odd_left);
        h.press(egui::Key::O, Modifiers::NONE);
        assert_eq!(h.app.view.layout().spread_pages(0), 0..2);
    }

    #[test]
    fn the_gap_between_rows_follows_the_zoom() {
        let mut h = Harness::new();
        let gap = |h: &Harness| {
            let layout = h.app.view.layout();
            let (above, below) = (layout.page_rect(0).unwrap(), layout.page_rect(1).unwrap());
            below.y - (above.y + above.height)
        };
        // Fit width in a 900-wide window shows the page larger than 100%, so
        // the gap is more than PAGE_GAP and the test would catch a fixed one.
        let scale = h.app.view.scale();
        assert!(scale > 1.0, "scale {scale}");
        let (drawn, wanted) = (gap(&h), noido_core::PAGE_GAP * scale);
        assert!((drawn - wanted).abs() < 0.01, "{drawn} for {wanted}");

        h.press(egui::Key::Plus, Modifiers::COMMAND);
        let zoomed = h.app.view.scale();
        assert!(zoomed > scale, "no zoom: {scale} to {zoomed}");
        let (drawn, wanted) = (gap(&h), noido_core::PAGE_GAP * zoomed);
        assert!((drawn - wanted).abs() < 0.01, "{drawn} for {wanted}");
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

    #[test]
    fn wheel_step_flips_fitting_page() {
        let mut h = fitted_paged();
        let step = wheel(
            egui::MouseWheelUnit::Line,
            -1.0,
            egui::MouseWheelSource::Wheel,
        );
        h.frames(1, vec![step]);
        assert_eq!(h.app.view.current_spread(), Some(1));
        let back = wheel(
            egui::MouseWheelUnit::Line,
            1.0,
            egui::MouseWheelSource::Wheel,
        );
        h.frames(1, vec![back]);
        assert_eq!(h.app.view.current_spread(), Some(0));
    }

    #[test]
    fn trackpad_flips_after_enough_distance() {
        let mut h = fitted_paged();
        let swipe = |dy| {
            wheel(
                egui::MouseWheelUnit::Point,
                dy,
                egui::MouseWheelSource::Trackpad,
            )
        };
        h.frames(1, vec![swipe(-50.0)]);
        assert_eq!(h.app.view.current_spread(), Some(0));
        h.frames(1, vec![swipe(-100.0)]);
        assert_eq!(h.app.view.current_spread(), Some(1));
    }

    #[test]
    fn momentum_never_flips() {
        let mut h = fitted_paged();
        let coast = wheel(
            egui::MouseWheelUnit::Point,
            -500.0,
            egui::MouseWheelSource::Momentum,
        );
        h.frames(1, vec![coast]);
        assert_eq!(h.app.view.current_spread(), Some(0));
    }

    #[test]
    fn sideways_scrolling_never_flips() {
        let mut h = fitted_paged();
        let sideways = Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(-3.0, 0.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        };
        let shifted = Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, -3.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::SHIFT,
        };
        h.frames(1, vec![sideways, shifted]);
        assert_eq!(h.app.view.current_spread(), Some(0));
    }

    /// On macOS, egui counts Ctrl as the command key, so Ctrl+wheel used to
    /// zoom as well as turn the page. Only Mod (Cmd) zooms the document;
    /// Ctrl is then a plain wheel and turns the page.
    #[test]
    fn ctrl_wheel_does_not_zoom_on_macos() {
        let mut h = fitted_paged();
        h.ctx.set_os(egui::os::OperatingSystem::Mac);
        crate::configure_wheel_zoom(&h.ctx);
        let before = h.app.view.scale();
        let step = Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, -1.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers {
                ctrl: true,
                ..Modifiers::NONE
            },
        };
        h.frames(4, vec![step]);
        assert_eq!(h.app.view.scale(), before);
        assert_eq!(h.app.view.current_spread(), Some(1));
    }

    /// Off macOS the command key is Ctrl, so Ctrl+wheel still zooms.
    #[test]
    fn ctrl_wheel_zooms_off_macos() {
        let mut h = fitted_paged();
        h.ctx.set_os(egui::os::OperatingSystem::Nix);
        crate::configure_wheel_zoom(&h.ctx);
        let before = h.app.view.scale();
        let step = Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, 3.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers {
                ctrl: true,
                command: true,
                ..Modifiers::NONE
            },
        };
        h.frames(4, vec![step]);
        assert!(h.app.view.scale() > before);
    }

    #[test]
    fn mod_wheel_zooms_without_flipping() {
        let mut h = fitted_paged();
        let before = h.app.view.scale();
        let step = Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, 3.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers {
                command: true,
                mac_cmd: true,
                ..Modifiers::NONE
            },
        };
        h.frames(4, vec![step]);
        assert!(h.app.view.scale() > before);
        assert_eq!(h.app.view.current_spread(), Some(0));
    }

    #[test]
    fn pinch_zooms() {
        let mut h = fitted_paged();
        let before = h.app.view.scale();
        h.frames(2, vec![Event::Zoom(1.1)]);
        assert!(h.app.view.scale() > before);
    }

    #[test]
    fn wheel_scrolls_tall_page_without_flipping() {
        let mut h = Harness::new();
        h.press(egui::Key::C, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(!h.app.view.wheel_flips());
        let step = wheel(
            egui::MouseWheelUnit::Line,
            -1.0,
            egui::MouseWheelSource::Wheel,
        );
        // egui scrolls the area under the pointer.
        h.frames(1, vec![Event::PointerMoved(pos2(450.0, 500.0))]);
        h.frames(10, vec![step]);
        assert_eq!(h.app.view.current_spread(), Some(0));
        assert!(h.app.view.offset().1 > 0.0);
    }

    #[test]
    fn resize_in_fit_width_keeps_centre() {
        let mut h = Harness::new();
        for _ in 0..3 {
            h.press(egui::Key::PageDown, Modifiers::NONE);
        }
        h.frames(5, vec![]);
        let centre = h.centre();
        h.size = vec2(1300.0, 1000.0);
        h.frames(60, vec![]);
        assert!(
            h.distance_from_centre(centre) < 1.0,
            "drifted {}",
            h.distance_from_centre(centre)
        );
    }

    fn test_key() -> DocKey {
        DocKey::new(b"test document", std::path::Path::new("/test.pdf"))
    }

    /// The test document's slot in a store at `dir`.
    fn test_slot(dir: &std::path::Path) -> noido_state::Slot {
        Store::at(dir).load(test_key()).0
    }

    #[test]
    fn restored_state_shows_saved_page() {
        let dir = tempfile::TempDir::new().unwrap();
        let state = ViewState {
            zoom: noido_core::ZoomMode::FitWidth,
            scale: 1.0,
            continuous: true,
            dual: false,
            odd_left: true,
            gapless: false,
            centre: noido_core::DocPoint {
                page: 6,
                x: 306.0,
                y: 400.0,
            },
        };
        let restored = DocState {
            frame: None,
            view: state,
            sidebar: SidebarState::default(),
            history: History::default(),
            annotations: Vec::new(),
            pins: Pins::default(),
            pagelet: None,
            anchor: None,
            transforms: noido_core::PageTransforms::default(),
        };
        let h = Harness::build(|app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(restored))
        });
        assert_eq!(h.centre().page, 6);
    }

    fn with_new_documents(defaults: noido_core::Defaults) -> noido_settings::Settings {
        noido_settings::Settings {
            new_documents: defaults,
            ..noido_settings::Settings::default()
        }
    }

    #[test]
    fn new_document_opens_with_settings() {
        let settings = with_new_documents(noido_core::Defaults {
            continuous: false,
            dual: true,
            ..Default::default()
        });
        let h = Harness::build(|app| app.with_settings(None, settings));
        assert!(!h.app.view.continuous());
        assert!(h.app.view.dual());
        assert_eq!(h.app.view.current_spread(), Some(0));
    }

    #[test]
    fn new_document_opens_with_sidebar_setting() {
        let settings = with_new_documents(noido_core::Defaults {
            sidebar: true,
            ..Default::default()
        });
        let h = Harness::build(|app| app.with_settings(None, settings));
        assert!(h.app.sidebar.open);
    }

    #[test]
    fn saved_sidebar_beats_settings() {
        let dir = tempfile::TempDir::new().unwrap();
        let settings = with_new_documents(noido_core::Defaults {
            sidebar: true,
            ..Default::default()
        });
        let restored = DocState {
            frame: None,
            view: ViewState {
                zoom: noido_core::ZoomMode::FitWidth,
                scale: 1.0,
                continuous: true,
                dual: false,
                odd_left: true,
                gapless: false,
                centre: noido_core::DocPoint {
                    page: 0,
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
        };
        let h = Harness::build(|app| {
            app.with_settings(None, settings).with_persistence(
                Store::at(dir.path()),
                test_slot(dir.path()),
                Some(restored),
            )
        });
        assert!(!h.app.sidebar.open);
    }

    #[test]
    fn fixed_zoom_setting_opens_at_that_scale() {
        let settings = with_new_documents(noido_core::Defaults {
            zoom: noido_core::StartZoom::Fixed,
            zoom_percent: 150,
            ..Default::default()
        });
        let h = Harness::build(|app| app.with_settings(None, settings));
        assert_eq!(h.app.view.scale(), 1.5);
        assert_eq!(h.app.view.offset().1, 0.0);
    }

    #[test]
    fn saved_state_beats_settings() {
        let dir = tempfile::TempDir::new().unwrap();
        let settings = with_new_documents(noido_core::Defaults {
            zoom: noido_core::StartZoom::Fixed,
            zoom_percent: 150,
            continuous: false,
            dual: true,
            odd_left: false,
            gapless: false,
            sidebar: true,
        });
        let restored = DocState {
            frame: None,
            view: ViewState {
                zoom: noido_core::ZoomMode::FitWidth,
                scale: 1.0,
                continuous: true,
                dual: false,
                odd_left: true,
                gapless: false,
                centre: noido_core::DocPoint {
                    page: 2,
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
        };
        let h = Harness::build(|app| {
            app.with_settings(None, settings).with_persistence(
                Store::at(dir.path()),
                test_slot(dir.path()),
                Some(restored),
            )
        });
        let view = &h.app.view;
        assert_eq!(view.mode(), noido_core::ZoomMode::FitWidth);
        assert!(view.continuous() && !view.dual() && view.odd_left());
        assert_eq!(h.centre().page, 2);
    }

    #[test]
    fn saves_after_idle_delay() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let mut h =
            Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
        h.press(egui::Key::PageDown, Modifiers::NONE);
        h.frames(60, vec![]);
        assert_eq!(store.load(test_key()).1, None, "saved before the delay");

        h.frames(90, vec![]);
        assert_eq!(
            store.load(test_key()).1.map(|state| state.view),
            h.app.view.state()
        );

        let file = dir
            .path()
            .join("docs")
            .join(format!("{}.toml", test_key().hex()));
        std::fs::remove_file(&file).unwrap();
        h.frames(180, vec![]);
        store.flush();
        assert!(!file.exists(), "unchanged state was saved again");
    }

    #[test]
    fn a_save_that_failed_is_tried_again() {
        let dir = tempfile::TempDir::new().unwrap();
        // A file where the store's `docs` directory belongs, so the first
        // save cannot be made.
        let blocked = dir.path().join("docs");
        fs::write(&blocked, "not a directory").unwrap();
        let store = Store::at(dir.path());
        let mut h =
            Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
        h.press(egui::Key::PageDown, Modifiers::NONE);
        h.frames(180, vec![]);
        // The write is tried on the store's thread.
        store.flush();
        let file = dir
            .path()
            .join("docs")
            .join(format!("{}.toml", test_key().hex()));
        assert!(!file.exists(), "saved where no directory can be made");
        // With the way cleared, the save it gave up on is made on the next
        // try, without the reader having to move again.
        fs::remove_file(&blocked).unwrap();
        h.frames(180, vec![]);
        assert_eq!(
            store.load(test_key()).1.map(|state| state.view),
            h.app.view.state()
        );
    }

    #[test]
    fn a_failed_save_reports_a_wait_so_the_app_wakes() {
        let dir = tempfile::TempDir::new().unwrap();
        let blocked = dir.path().join("docs");
        fs::write(&blocked, "not a directory").unwrap();
        let mut h = Harness::build(|app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), None)
        });
        h.frames(2, vec![]);
        let state = h.app.doc_state().expect("no state to save");
        let mut persistence = h.app.persistence.take().expect("no persistence");
        let store = persistence.store.clone();
        // The clock starts, and the save is tried when the delay is up.
        assert!(
            persistence
                .update(state.clone(), 0.0)
                .is_some_and(|left| left > 0.0)
        );
        // The write is queued, and a wait is reported, so the app wakes to
        // hear how it went rather than sleeping until the reader touches
        // something.
        assert_eq!(persistence.update(state.clone(), 100.0), Some(SAVE_DELAY));
        store.flush();
        // It failed: the clock starts again from this frame, so the next one
        // waits the whole delay rather than trying the save at once.
        assert_eq!(
            persistence.update(state.clone(), 100.0 + 1.0 / 60.0),
            Some(SAVE_DELAY)
        );
        // And the frame after that waits a frame less: the save is not tried
        // on every frame.
        let left = persistence
            .update(state, 100.0 + 2.0 / 60.0)
            .expect("no wait reported");
        assert!(left > 0.0 && left < SAVE_DELAY, "left {left}");
    }

    #[test]
    fn save_now_tries_again_a_save_that_failed() {
        let dir = tempfile::TempDir::new().unwrap();
        let blocked = dir.path().join("docs");
        fs::write(&blocked, "not a directory").unwrap();
        let store = Store::at(dir.path());
        let mut h =
            Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
        h.frames(2, vec![]);
        let state = h.app.doc_state().expect("no state to save");
        let persistence = h.app.persistence.as_mut().expect("no persistence");
        let _ = persistence.update(state.clone(), 0.0);
        let _ = persistence.update(state, 100.0);
        // The write fails before any frame hears of it; the window then
        // closes or the app quits.
        store.flush();
        fs::remove_file(&blocked).unwrap();
        h.app.save_now();
        store.flush();
        assert_eq!(
            store.load(test_key()).1.map(|state| state.view),
            h.app.view.state()
        );
    }

    #[test]
    fn a_landed_save_stops_the_waits() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = Harness::build(|app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), None)
        });
        h.frames(2, vec![]);
        let state = h.app.doc_state().expect("no state to save");
        let mut persistence = h.app.persistence.take().expect("no persistence");
        let store = persistence.store.clone();
        let _ = persistence.update(state.clone(), 0.0);
        assert_eq!(persistence.update(state.clone(), 100.0), Some(SAVE_DELAY));
        store.flush();
        // Written: nothing is left to wake for.
        assert_eq!(persistence.update(state, 100.0 + 1.0 / 60.0), None);
    }

    #[test]
    fn sidebar_change_is_saved() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let mut h =
            Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
        h.frames(150, vec![]);
        h.app.sidebar.open = true;
        h.frames(150, vec![]);
        assert!(store.load(test_key()).1.unwrap().sidebar.open);
    }

    #[test]
    fn f9_opens_sidebar_and_page_view_narrows() {
        let mut h = Harness::new();
        let (width, _) = h.app.view.viewport_size();
        let scale = h.app.view.scale();
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(3, vec![]);
        assert!(h.app.sidebar.open);
        let (narrower, _) = h.app.view.viewport_size();
        let sidebar = h.app.sidebar.width;
        assert!(
            (width - narrower - sidebar).abs() < 20.0,
            "{width} - {narrower} vs sidebar {sidebar}"
        );
        assert!(h.app.view.scale() < scale);

        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(3, vec![]);
        assert!(!h.app.sidebar.open);
        assert_eq!(h.app.view.viewport_size().0, width);
        assert_eq!(h.app.view.scale(), scale);
    }

    /// Whether the last frame painted a shape covering `rect` (within 1 point).
    fn painted(h: &Harness, rect: Rect) -> bool {
        h.shapes.iter().any(|clipped| {
            let shape = clipped.shape.visual_bounding_rect();
            (shape.min - rect.min).length() < 1.0 && (shape.max - rect.max).length() < 1.0
        })
    }

    #[test]
    fn toggling_sidebar_draws_pages_in_place_at_once() {
        sidebar_toggle_draws_in_place(Harness::new());
    }

    #[test]
    fn toggling_sidebar_draws_pages_in_place_with_solid_bars() {
        sidebar_toggle_draws_in_place(Harness::new().solid_bars());
    }

    /// A Mac starts with solid bars, not after a theme change: from the
    /// first frames the pages are laid out beside the bar, the thumbnails
    /// too once the sidebar opens.
    #[test]
    fn solid_bars_from_the_first_frame() {
        let mut h = Harness::build_themed(
            Arc::new(BlankEngine),
            "windows-11",
            MAX_RENDER_SIDE as usize,
            |app| app,
        );
        let inner = h.app.last_scroll.unwrap().inner;
        assert_eq!(h.app.view.viewport_size(), (inner.width(), inner.height()));
        assert!(h.app.view.layout().content_width() <= inner.width() + 0.5);

        h.press(egui::Key::F9, Modifiers::NONE);
        let bar_left = h.app.sidebar.width - 1.0 - 17.0;
        let drawn = h.app.sidebar_view.drawn();
        assert!(!drawn.is_empty());
        for (page, rect) in drawn {
            assert!(
                rect.max.x + noido_core::COLUMN_MARGIN <= bar_left + 0.5,
                "thumbnail {page} ends at {}",
                rect.max.x
            );
        }
    }

    /// The pages are laid out in the room the scroll area leaves beside a
    /// solid bar: at fit width they fit it, so no horizontal bar.
    #[test]
    fn solid_bars_leave_fitted_pages_no_horizontal_bar() {
        let mut h = Harness::new().solid_bars();
        h.frames(3, vec![]);
        let inner = h.app.last_scroll.unwrap().inner;
        assert_eq!(h.app.view.viewport_size(), (inner.width(), inner.height()));
        let layout = h.app.view.layout();
        assert!(
            layout.content_width() <= inner.width() + 0.5,
            "content {} wider than {}",
            layout.content_width(),
            inner.width()
        );
        assert!(layout.content_height() > inner.height());
    }

    /// Zoomed in past the width, the pages scroll sideways too, and are laid
    /// out above the horizontal bar.
    #[test]
    fn solid_bars_scroll_zoomed_in_pages_both_ways() {
        let mut h = Harness::new().solid_bars();
        for _ in 0..3 {
            h.press(egui::Key::Equals, Modifiers::COMMAND);
        }
        h.frames(3, vec![]);
        let inner = h.app.last_scroll.unwrap().inner;
        assert_eq!(h.app.view.viewport_size(), (inner.width(), inner.height()));
        assert!(h.app.view.layout().content_width() > inner.width());
    }

    /// With both bars, the corner where their grooves meet has no hairline
    /// through it: the vertical one ends where the horizontal groove begins.
    #[test]
    fn groove_hairlines_stop_at_the_corner() {
        let mut h = Harness::new().solid_bars();
        for _ in 0..3 {
            h.press(egui::Key::Equals, Modifiers::COMMAND);
        }
        h.frames(3, vec![]);
        let inner = h.app.last_scroll.unwrap().inner;
        let vertical: Vec<[egui::Pos2; 2]> = h
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::LineSegment { points, .. }
                    if (points[0].x - inner.max.x).abs() < 0.5
                        && (points[1].x - inner.max.x).abs() < 0.5 =>
                {
                    Some(*points)
                }
                _ => None,
            })
            .collect();
        assert!(!vertical.is_empty(), "no hairline beside the pages");
        for points in vertical {
            assert!(
                points[0].y.max(points[1].y) <= inner.max.y + 0.5,
                "hairline runs to {} through the corner below {}",
                points[0].y.max(points[1].y),
                inner.max.y
            );
        }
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

    /// A solid bar runs in a groove the bar's width, down the whole page
    /// area and sidebar; overlay bars have none.
    #[test]
    fn solid_bars_run_in_a_groove() {
        let mut h = Harness::new().solid_bars();
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(3, vec![]);
        let inner = h.app.last_scroll.unwrap().inner;
        let pages = strips(&h, inner.max.x, inner.max.x + 17.0);
        assert!(
            pages.contains(&(inner.min.y, inner.max.y)),
            "no groove beside the pages: {pages:?}"
        );
        // Inside the panel's 1-point border on its right.
        let right = h.app.sidebar.width - 1.0;
        let sidebar = strips(&h, right - 17.0, right);
        assert!(
            sidebar.iter().any(|(top, bottom)| bottom - top > 500.0),
            "no groove in the sidebar: {sidebar:?}"
        );

        let mut h = Harness::new();
        h.frames(3, vec![]);
        let inner = h.app.last_scroll.unwrap().inner;
        assert!(strips(&h, inner.max.x - 17.0, inner.max.x).is_empty());
    }

    /// A press anywhere across the groove, below the thumb, scrolls down.
    #[test]
    fn the_whole_groove_takes_clicks() {
        for dx in [0.5, 2.0, 8.5, 15.0, 16.5] {
            let mut h = Harness::new().solid_bars();
            h.frames(3, vec![]);
            let inner = h.app.last_scroll.unwrap().inner;
            let before = h.app.view.offset().1;
            h.click(pos2(inner.max.x + dx, inner.max.y - 20.0));
            h.frames(3, vec![]);
            assert!(
                h.app.view.offset().1 > before,
                "a press {dx} into the groove did not scroll"
            );
        }
    }

    /// The thumb is a capsule the theme's thumb width (windows-11: 6),
    /// centred in the 17-point groove.
    #[test]
    fn solid_bars_have_a_thin_thumb() {
        let mut h = Harness::new().solid_bars();
        h.frames(3, vec![]);
        let inner = h.app.last_scroll.unwrap().inner;
        let thumbs = strips(&h, inner.max.x + 5.5, inner.max.x + 11.5);
        assert_eq!(thumbs.len(), 1, "{thumbs:?}");
        let (top, bottom) = thumbs[0];
        assert_eq!(top, inner.min.y);
        assert!(bottom < inner.max.y);
    }

    /// On macOS solid bars meet the window's edge; elsewhere the resize
    /// edges keep them off it, and overlay bars keep the margin everywhere.
    #[test]
    fn solid_bars_meet_the_edge_on_macos() {
        let mut h = Harness::new().solid_bars();
        h.frames(3, vec![]);
        let inner = h.app.last_scroll.unwrap().inner;
        let margin = if cfg!(target_os = "macos") { 0.0 } else { 8.0 };
        assert_eq!(inner.max.x + 17.0, h.size.x - margin);

        // Overlay bars keep the margin everywhere.
        let mut h = Harness::new();
        h.frames(3, vec![]);
        let inner = h.app.last_scroll.unwrap().inner;
        assert_eq!(inner.max.x, h.size.x - 8.0);
    }

    /// The sidebar's thumbnails are laid out beside its solid bar, not
    /// under it.
    #[test]
    fn solid_bars_leave_the_thumbnails_clear() {
        let mut h = Harness::new().solid_bars();
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(3, vec![]);
        // Inside the panel's 1-point border on its right.
        let bar_left = h.app.sidebar.width - 1.0 - 17.0;
        let drawn = h.app.sidebar_view.drawn();
        assert!(!drawn.is_empty());
        for (page, rect) in drawn {
            assert!(
                rect.max.x + noido_core::COLUMN_MARGIN <= bar_left + 0.5,
                "thumbnail {page} ends at {}, the bar starts at {bar_left}",
                rect.max.x
            );
        }
    }

    /// Zoomed out, the page keeps its size but is centred in a narrower area.
    #[test]
    fn toggling_sidebar_recentres_unchanged_pages_at_once() {
        let mut h = Harness::new();
        for _ in 0..3 {
            h.press(egui::Key::Minus, Modifiers::COMMAND);
        }
        sidebar_toggle_draws_in_place(h);
    }

    fn sidebar_toggle_draws_in_place(mut h: Harness) {
        // Where the first page settles with the sidebar open, then closed.
        let page_rect = |h: &mut Harness| {
            h.frames(5, vec![]);
            h.shapes
                .iter()
                .map(|clipped| clipped.shape.visual_bounding_rect())
                .filter(|rect| rect.width() > 300.0 && rect.height() > 300.0)
                .min_by(|a, b| a.min.y.total_cmp(&b.min.y))
                .unwrap()
        };
        h.press(egui::Key::F9, Modifiers::NONE);
        let open = page_rect(&mut h);
        // The measured page area is what the scroll area then reports, so
        // the two never disagree from frame to frame.
        let inner = h.app.last_scroll.unwrap().inner;
        assert_eq!(h.app.view.viewport_size(), (inner.width(), inner.height()));
        h.press(egui::Key::F9, Modifiers::NONE);
        let closed = page_rect(&mut h);
        assert_ne!(open, closed);

        h.press(egui::Key::F9, Modifiers::NONE);
        assert!(painted(&h, open), "opening: page not at {open:?}");
        h.press(egui::Key::F9, Modifiers::NONE);
        assert!(painted(&h, closed), "closing: page not at {closed:?}");
    }

    #[test]
    fn restored_sidebar_width_is_clamped() {
        let dir = tempfile::TempDir::new().unwrap();
        let state = DocState {
            frame: None,
            view: ViewState {
                zoom: noido_core::ZoomMode::FitWidth,
                scale: 1.0,
                continuous: true,
                dual: false,
                odd_left: true,
                gapless: false,
                centre: noido_core::DocPoint {
                    page: 0,
                    x: 306.0,
                    y: 400.0,
                },
            },
            sidebar: SidebarState {
                open: true,
                width: 2000.0,
                ..Default::default()
            },
            history: History::default(),
            annotations: Vec::new(),
            pins: Pins::default(),
            pagelet: None,
            anchor: None,
            transforms: noido_core::PageTransforms::default(),
        };
        let mut h = Harness::build(|app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(state))
        });
        h.frames(3, vec![]);
        assert!(h.app.sidebar.width <= 450.0, "{}", h.app.sidebar.width);
        assert!(h.app.view.viewport_size().0 >= 400.0);
    }

    #[test]
    fn the_app_is_send() {
        fn send<T: Send>() {}
        send::<NoidoApp>();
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

    #[test]
    fn open_recent_sits_under_open_and_lines_up_with_it() {
        let mut h = recent_harness(&["/papers/a.pdf"]);
        open_menu(&mut h);
        let open = h.text_rect("Open…").expect("no Open…");
        let recent = h.text_rect("Open Recent").expect("no Open Recent");
        assert!(recent.top() > open.top(), "Open Recent is above Open…");
        // Past the checkmark column, like every other label.
        assert!(
            (recent.left() - open.left()).abs() < 0.5,
            "{open:?} and {recent:?} do not line up"
        );
    }

    /// The colours of every checkmark the last frame painted, the hidden
    /// ones left out.
    fn shown_checkmarks(h: &Harness) -> Vec<Color32> {
        fn collect(shape: &egui::Shape, into: &mut Vec<Color32>) {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == crate::titlebar::MARK => {
                    let colour = text_shape_color(t);
                    if colour.a() > 0 {
                        into.push(colour);
                    }
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, into)),
                _ => {}
            }
        }
        let mut marks = Vec::new();
        h.shapes.iter().for_each(|c| collect(&c.shape, &mut marks));
        marks
    }

    /// How light `colour` shows on a dark fill. On a light one it says
    /// nothing, since a translucent colour lets the fill through.
    fn brightness(colour: Color32) -> u32 {
        u32::from(colour.r()) + u32::from(colour.g()) + u32::from(colour.b())
    }

    /// The menu on the macOS theme in `mode`: the "Continuous" label's
    /// colour and the checked marks'.
    fn menu_colours(mode: egui::ThemePreference) -> (Color32, Vec<Color32>) {
        let mut h = Harness::new();
        crate::theme::install_preset(&h.ctx, "macos-tahoe");
        h.ctx.set_theme(mode);
        h.frames(2, vec![]);
        open_menu(&mut h);
        let label = h.text_color("Continuous").expect("no Continuous");
        let marks = shown_checkmarks(&h);
        assert!(!marks.is_empty(), "Continuous is not checked");
        (label, marks)
    }

    #[test]
    fn a_checked_mark_is_the_label_colour_made_solid_in_either_mode() {
        for mode in [egui::ThemePreference::Dark, egui::ThemePreference::Light] {
            let (label, marks) = menu_colours(mode);
            for mark in marks {
                assert_eq!(mark, label.to_opaque(), "{mode:?}");
            }
        }
    }

    #[test]
    fn a_checked_mark_is_lighter_than_the_labels_in_dark_mode() {
        // macOS draws its menu labels in 85% white; the thin mark in the
        // same grey all but disappears.
        let (label, marks) = menu_colours(egui::ThemePreference::Dark);
        for mark in marks {
            assert!(
                brightness(mark) > brightness(label),
                "mark {mark:?} is not lighter than {label:?}"
            );
        }
    }

    #[test]
    fn recent_files_are_offered_behind_open_recent() {
        let mut h = recent_harness(&["/papers/a.pdf", "/scans/b.pdf"]);
        open_menu(&mut h);
        assert!(h.text_rect("Open Recent").is_some(), "no Open Recent");
        open_recent(&mut h);
        assert!(h.text_rect("a.pdf").is_some(), "a.pdf not offered");
        assert!(h.text_rect("b.pdf").is_some(), "b.pdf not offered");
        assert!(h.text_rect("Clear recent").is_some(), "no clear entry");
    }

    #[test]
    fn a_name_that_fits_beside_the_menu_is_shown_whole() {
        let mut h = recent_harness(&["/papers/network-analysis.pdf"]);
        open_menu(&mut h);
        open_recent(&mut h);
        assert!(h.text_rect("network-analysis.pdf").is_some(), "not whole");
    }

    #[test]
    fn a_name_too_wide_beside_the_menu_is_cut_and_leaves_the_menu_in_view() {
        let name = format!(
            "{}.pdf",
            "a-very-long-paper-title-about-network-analysis-".repeat(3)
        );
        let mut h = recent_harness(&[&format!("/papers/{name}")]);
        open_menu(&mut h);
        open_recent(&mut h);
        let menu_left = h.text_rect("Fit width").expect("no Fit width").left();
        let cut = h
            .latest_texts()
            .into_iter()
            .find(|(text, _)| text.contains('…') && text.ends_with(".pdf"))
            .unwrap_or_else(|| panic!("no cut label: {:?}", h.latest_texts()));
        assert_ne!(cut.0, name, "the name was not cut");
        // Beside the menu, not across it.
        assert!(cut.1.right() <= menu_left, "{:?} covers the menu", cut);
    }

    #[test]
    fn a_narrow_window_still_keeps_the_submenu_beside_the_menu() {
        let name = format!(
            "{}.pdf",
            "a-very-long-paper-title-about-network-analysis-".repeat(3)
        );
        let mut h = recent_harness(&[&format!("/papers/{name}")]);
        // Narrower than the 900 it starts at, and wide enough that the
        // menu, which hangs under its button, still has room beside it for
        // the submenu: "Clear recent" is the widest entry in it.
        h.size = vec2(700.0, 800.0);
        h.frames(3, vec![]);
        open_menu(&mut h);
        open_recent(&mut h);
        let menu_left = h.text_rect("Fit width").expect("no Fit width").left();
        // The cut itself is the core's to make, and this window is too
        // narrow to say how much of the name survives; that it is cut and
        // stays beside the menu is this test's business.
        let cut = h
            .latest_texts()
            .into_iter()
            .find(|(text, _)| text.contains('…') && text.contains("pdf"))
            .unwrap_or_else(|| panic!("no cut label: {:?}", h.latest_texts()));
        assert!(cut.1.right() <= menu_left, "{:?} covers the menu", cut);
    }

    /// The app's narrowest window leaves no room beside the menu for the
    /// submenu: it is drawn below its own entry, over the menu, where its
    /// entries are still on the window rather than past its edge.
    #[test]
    fn the_narrowest_window_keeps_the_recent_files_on_the_window() {
        let name = format!(
            "{}.pdf",
            "a-very-long-paper-title-about-network-analysis-".repeat(3)
        );
        let mut h = recent_harness(&[&format!("/papers/{name}")]);
        h.size = vec2(480.0, 800.0);
        h.frames(3, vec![]);
        open_menu(&mut h);
        open_recent(&mut h);
        let recent = h.text_rect("Open Recent").expect("no Open Recent");
        let clear = h.text_rect("Clear recent").expect("no Clear recent");
        assert!(
            clear.top() > recent.bottom(),
            "{clear:?} is not below {recent:?}"
        );
        assert!(clear.right() <= 480.0, "{clear:?} runs past the window");
        assert!(clear.bottom() <= 800.0, "{clear:?} runs past the window");
    }

    #[test]
    fn no_recent_files_leaves_open_recent_with_nothing_to_offer() {
        let mut h = Harness::new();
        open_menu(&mut h);
        // The menu is up: "Open…" is drawn.
        assert!(h.text_rect("Open…").is_some(), "the menu is not open");
        assert!(h.text_rect("Open Recent").is_some(), "no Open Recent");
        // And it opens on nothing.
        open_recent(&mut h);
        assert!(h.text_rect("Clear recent").is_none());
    }

    #[test]
    fn clicking_clear_recent_asks_the_shell() {
        let (requests, rx, _) = shell_end();
        let mut h = Harness::build(move |mut app| {
            app = app.with_requests(requests);
            app.set_recent(vec![PathBuf::from("/papers/a.pdf")]);
            app
        });
        open_menu(&mut h);
        open_recent(&mut h);
        let clear = h.text_rect("Clear recent").expect("no clear entry");
        h.click(clear.center());
        h.frames(2, vec![]);
        assert!(matches!(
            rx.try_recv(),
            Ok(crate::shell::Request::ClearRecent)
        ));
    }

    #[test]
    fn hovering_a_recent_file_shows_where_it_is() {
        let mut h = recent_harness(&["/papers/network-analysis.pdf"]);
        open_menu(&mut h);
        open_recent(&mut h);
        let entry = h.text_rect("network-analysis.pdf").expect("not offered");
        h.frames(1, vec![Event::PointerMoved(entry.center())]);
        h.frames(60, vec![]);
        let shown = [
            "/papers/network-analysis.pdf",
            "papers/network-analysis.pdf",
        ]
        .iter()
        .any(|text| h.text_rect(text).is_some());
        assert!(shown, "no path on hover");
    }

    #[test]
    fn clicking_a_recent_file_opens_it() {
        let mut h = recent_harness(&["/papers/a.pdf"]);
        let opened: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
        let into = opened.clone();
        h.app.open = Arc::new(move |path| into.lock().unwrap().push(path.to_path_buf()));
        open_menu(&mut h);
        open_recent(&mut h);
        let entry = h.text_rect("a.pdf").expect("a.pdf not offered");
        h.click(entry.center());
        h.frames(2, vec![]);
        assert_eq!(
            opened.lock().unwrap().as_slice(),
            &[PathBuf::from("/papers/a.pdf")]
        );
    }

    /// A harness whose window keeps its state in `store`, and whose menu
    /// offers the store's recent files.
    fn persisting_harness(store: &Store, document: &std::path::Path) -> Harness {
        let store = store.clone();
        let document = document.to_path_buf();
        Harness::build(move |mut app| {
            let slot = store.load(DocKey::new(b"x", &document)).0;
            app = app.with_persistence(store.clone(), slot, None);
            app.set_recent(store.load_recent());
            app
        })
    }

    #[test]
    fn clicking_a_recent_file_moves_it_to_the_front() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let a = dir.path().join("a.pdf");
        let b = dir.path().join("b.pdf");
        for path in [&a, &b] {
            fs::write(path, b"pdf").unwrap();
        }
        store.note_recent(&a).unwrap();
        store.note_recent(&b).unwrap();
        let mut h = persisting_harness(&store, &b);
        h.app.open = Arc::new(|_| {});
        open_menu(&mut h);
        open_recent(&mut h);
        let entry = h.text_rect("a.pdf").expect("a.pdf not offered");
        h.click(entry.center());
        h.frames(2, vec![]);
        assert_eq!(
            store.load_recent(),
            vec![fs::canonicalize(&a).unwrap(), fs::canonicalize(&b).unwrap()]
        );
    }

    #[test]
    fn without_a_shell_clearing_the_recent_files_clears_the_store() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let a = dir.path().join("a.pdf");
        fs::write(&a, b"pdf").unwrap();
        store.note_recent(&a).unwrap();
        let mut h = persisting_harness(&store, &a);
        let ctx = h.ctx.clone();
        h.app.apply(&ctx, None, Action::ClearRecent);
        assert!(store.load_recent().is_empty());
        assert!(h.app.recent.is_empty());
    }

    #[test]
    fn without_a_shell_clearing_the_recent_files_clears_the_desktop_list() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let a = dir.path().join("a.pdf");
        fs::write(&a, b"pdf").unwrap();
        store.note_recent(&a).unwrap();
        let list = dir.path().join("recently-used.xbel");
        let recents = crate::desktop_recents::Recents::at(&list);
        recents.note(&a).unwrap();
        let before = fs::read_to_string(&list).unwrap();
        assert!(before.contains("name=\"noido\""));
        let mut h = persisting_harness(&store, &a);
        h.app.set_desktop_recents(recents);
        let ctx = h.ctx.clone();

        h.app.apply(&ctx, None, Action::ClearRecent);

        let after = fs::read_to_string(&list).unwrap();
        assert!(!after.contains("name=\"noido\""), "{after}");
        assert!(!after.contains("a.pdf"), "{after}");
    }

    #[test]
    fn clearing_recent_files_asks_the_shell() {
        let (requests, rx, _) = shell_end();
        let mut h = Harness::build(|app| app.with_requests(requests));
        let ctx = h.ctx.clone();
        h.app.apply(&ctx, None, Action::ClearRecent);
        assert!(matches!(
            rx.try_recv(),
            Ok(crate::shell::Request::ClearRecent)
        ));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn with_requests_quit_asks_the_shell() {
        let (requests, rx, woken) = shell_end();
        let mut h = Harness::build(|app| app.with_requests(requests));
        h.press(egui::Key::Q, Modifiers::COMMAND);
        assert!(matches!(rx.try_recv(), Ok(crate::shell::Request::Quit)));
        assert!(rx.try_recv().is_err());
        assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(
            !h.commands.contains(&egui::ViewportCommand::Close),
            "{:?}",
            h.commands
        );
    }

    #[test]
    fn close_window_with_requests_still_closes_its_window() {
        let (requests, rx, _) = shell_end();
        let mut h = Harness::build(|app| app.with_requests(requests));
        h.press(egui::Key::W, Modifiers::COMMAND);
        assert!(h.commands.contains(&egui::ViewportCommand::Close));
        assert!(rx.try_recv().is_err());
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

    #[test]
    fn quit_closes_the_window_while_settings_are_open() {
        let mut h = Harness::new();
        open_settings(&mut h);
        press_quit(&mut h);
        assert!(h.commands.contains(&egui::ViewportCommand::Close));
    }

    #[test]
    fn with_requests_quit_asks_the_shell_while_settings_are_open() {
        let (requests, rx, _) = shell_end();
        let mut h = Harness::build(|app| app.with_requests(requests));
        open_settings(&mut h);
        press_quit(&mut h);
        assert!(matches!(rx.try_recv(), Ok(crate::shell::Request::Quit)));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn quit_closes_the_window_while_document_info_is_open() {
        let mut h = with_info_source(b"Info Title");
        show_info(&mut h);
        press_quit(&mut h);
        assert!(h.commands.contains(&egui::ViewportCommand::Close));
    }

    /// The press the keymap binds to Close window, on every platform
    /// Mod+W.
    fn press_close_window(h: &mut Harness) {
        let close = KeyPress {
            key: Key::W,
            command: true,
            shift: false,
            alt: false,
        };
        assert_eq!(h.app.keymap.key_for(Action::CloseWindow), Some(close));
        h.press(egui::Key::W, Modifiers::COMMAND);
    }

    #[test]
    fn close_window_closes_the_window_while_settings_are_open() {
        let mut h = Harness::new();
        open_settings(&mut h);
        press_close_window(&mut h);
        assert!(h.commands.contains(&egui::ViewportCommand::Close));
    }

    #[test]
    fn with_requests_close_window_closes_its_window_while_settings_are_open() {
        let (requests, rx, _) = shell_end();
        let mut h = Harness::build(|app| app.with_requests(requests));
        open_settings(&mut h);
        press_close_window(&mut h);
        assert!(h.commands.contains(&egui::ViewportCommand::Close));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn close_window_closes_the_window_while_document_info_is_open() {
        let mut h = with_info_source(b"Info Title");
        show_info(&mut h);
        press_close_window(&mut h);
        assert!(h.commands.contains(&egui::ViewportCommand::Close));
    }

    #[test]
    fn other_keys_still_wait_behind_the_settings_page() {
        // A source, so Mod+I would have a page to show.
        let mut h = with_info_source(b"Info Title");
        open_settings(&mut h);
        h.press(egui::Key::F9, Modifiers::NONE);
        assert!(!h.app.sidebar.open);
        let info = KeyPress {
            key: Key::I,
            command: true,
            shift: false,
            alt: false,
        };
        assert_eq!(h.app.keymap.key_for(Action::ShowDocumentInfo), Some(info));
        h.press(egui::Key::I, Modifiers::COMMAND);
        assert!(h.app.info_page.is_none());
    }

    #[test]
    fn with_requests_a_picked_file_is_a_request_to_open() {
        let (requests, rx, _) = shell_end();
        let mut h = Harness::build(|app| app.with_requests(requests));
        h.app.pick = Box::new(|_, _, on_picked| on_picked(Path::new("/tmp/picked.pdf")));
        h.press(egui::Key::O, Modifiers::COMMAND);
        match rx.try_recv() {
            Ok(crate::shell::Request::Open {
                path,
                target,
                reply,
            }) => {
                assert_eq!(path, PathBuf::from("/tmp/picked.pdf"));
                assert!(target.is_none());
                assert!(reply.is_none());
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn with_requests_a_saved_settings_page_is_announced() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = SettingsFile::at(dir.path());
        let (requests, rx, _) = shell_end();
        let mut h = Harness::build(|app| {
            app.with_requests(requests)
                .with_settings(Some(file), Settings::default())
        });
        open_settings(&mut h);
        assert!(rx.try_recv().is_err(), "sent before any change");
        h.click_text("Gapless mode (default: off)");
        h.frames(2, vec![]);
        match rx.try_recv() {
            Ok(crate::shell::Request::SettingsSaved(settings)) => {
                assert!(settings.new_documents.gapless);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn save_now_saves_a_fresh_change() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let mut h =
            Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
        h.press(egui::Key::PageDown, Modifiers::NONE);
        assert_eq!(store.load(test_key()).1, None, "saved before the delay");
        h.app.save_now();
        assert_eq!(
            store.load(test_key()).1.map(|state| state.view),
            h.app.view.state()
        );
    }

    #[test]
    fn a_window_frame_is_saved_with_the_state() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let mut h =
            Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
        h.frames(150, vec![]);
        let frame = store.load(test_key()).1.unwrap().frame.unwrap();
        assert_eq!(
            frame,
            Frame {
                x: Some(0.0),
                y: Some(0.0),
                width: 900.0,
                height: 1000.0,
                maximized: false,
            }
        );
    }

    #[test]
    fn save_now_saves_the_frame() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let mut h =
            Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
        h.frames(1, vec![]);
        h.app.save_now();
        assert!(store.load(test_key()).1.unwrap().frame.is_some());
    }

    #[test]
    fn a_move_after_a_save_is_the_frame_that_is_written() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let mut h =
            Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
        h.frames(150, vec![]);
        h.position = pos2(50.0, 60.0);
        h.frames(1, vec![]);
        h.app.save_now();
        let frame = store.load(test_key()).1.unwrap().frame.unwrap();
        assert_eq!((frame.x, frame.y), (Some(50.0), Some(60.0)));
    }

    // The two maximized tests are off macOS: `LIVE_MAXIMIZED` is false
    // there, so the app neither reads nor restores the flag.
    #[test]
    #[cfg(not(target_os = "macos"))]
    fn a_maximized_window_keeps_its_normal_frame() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let mut h =
            Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
        let normal = h.app.window_frame().unwrap();
        h.monitor = Some(vec2(1600.0, 1200.0));
        h.maximized = true;
        h.frames(1, vec![]);
        assert_eq!(
            h.app.window_frame(),
            Some(Frame {
                maximized: true,
                ..normal
            })
        );
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn a_restored_maximized_window_is_maximized() {
        let dir = tempfile::TempDir::new().unwrap();
        let saved = Frame {
            x: Some(40.0),
            y: Some(60.0),
            width: 700.0,
            height: 800.0,
            maximized: true,
        };
        let restored = DocState {
            frame: Some(saved),
            ..remembered(0)
        };
        let h = Harness::build(|app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(restored))
        });
        assert!(h.maximized, "the window was not asked to maximize");
        assert_eq!(h.app.window_frame(), Some(saved));
    }

    #[test]
    fn a_frame_less_pass_keeps_the_last_frame() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = Harness::build(|app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), None)
        });
        let before = h.app.window_frame();
        h.fullscreen = true;
        h.frames(1, vec![]);
        assert_eq!(h.app.window_frame(), before);
    }

    #[test]
    fn a_sized_pass_does_not_erase_a_known_position() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = Harness::build(|app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), None)
        });
        let placed = h.app.window_frame().unwrap();
        h.app.capture_frame(Frame::sized(700.0, 800.0));
        assert_eq!(
            h.app.window_frame(),
            Some(Frame {
                width: 700.0,
                height: 800.0,
                ..placed
            }),
            "the place was lost or the size not taken"
        );
    }

    #[test]
    fn a_placeless_pass_can_unmaximize() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = Harness::build(|app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), None)
        });
        let placed = Frame {
            x: Some(40.0),
            y: Some(60.0),
            width: 700.0,
            height: 800.0,
            maximized: false,
        };
        h.app.capture_frame(placed);
        h.app.capture_frame(Frame {
            maximized: true,
            ..placed
        });
        h.app.capture_frame(Frame::sized(710.0, 810.0));
        assert_eq!(
            h.app.window_frame(),
            Some(Frame {
                x: Some(40.0),
                y: Some(60.0),
                width: 710.0,
                height: 810.0,
                maximized: false,
            })
        );
    }

    #[test]
    fn a_queued_action_is_carried_out_in_the_next_frame() {
        let mut h = Harness::new();
        h.app.queue(Action::OpenSettings);
        assert!(h.app.settings_page.is_none());
        h.frames(1, vec![]);
        assert!(h.app.settings_page.is_some());
        assert!(h.app.queued.is_empty());
    }

    #[test]
    fn set_settings_replaces_the_window_settings() {
        let mut h = Harness::new();
        let mut s = Settings::default();
        s.new_documents.sidebar = !s.new_documents.sidebar;
        assert_ne!(h.app.settings, s);
        h.app.set_settings(s);
        let ctx = h.ctx.clone();
        h.app.apply(&ctx, None, Action::OpenSettings);
        assert_eq!(h.app.settings, s);
    }

    #[test]
    fn mod_q_and_mod_w_send_close() {
        for key in [egui::Key::Q, egui::Key::W] {
            let mut h = Harness::new();
            h.press(key, Modifiers::COMMAND);
            assert!(
                h.commands.contains(&egui::ViewportCommand::Close),
                "{key:?} did not close"
            );
        }
    }

    #[test]
    fn mod_o_opens_the_picked_document() {
        let mut h = Harness::new();
        let opened: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
        let picked = opened.clone();
        let open: open::OnPicked =
            Arc::new(move |path| picked.lock().unwrap().push(path.to_path_buf()));
        h.app.open = open;
        // The window comes along as the dialog's parent; `None` only in tests.
        h.app.pick = Box::new(|_, _, on_picked| on_picked(Path::new("/tmp/picked.pdf")));
        h.press(egui::Key::O, Modifiers::COMMAND);
        assert_eq!(
            opened.lock().unwrap().as_slice(),
            &[PathBuf::from("/tmp/picked.pdf")]
        );
    }

    #[test]
    fn menu_entry_opens_the_picked_document() {
        let mut h = Harness::new();
        let opened: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
        let picked = opened.clone();
        let open: open::OnPicked =
            Arc::new(move |path| picked.lock().unwrap().push(path.to_path_buf()));
        h.app.open = open;
        h.app.pick = Box::new(|_, _, on_picked| on_picked(Path::new("/tmp/from-menu.pdf")));
        let entry = noido_core::menu()
            .into_iter()
            .flatten()
            .find(|entry| entry.label == "Open…")
            .unwrap();
        let ctx = h.ctx.clone();
        h.app.apply(&ctx, None, entry.action);
        assert_eq!(
            opened.lock().unwrap().as_slice(),
            &[PathBuf::from("/tmp/from-menu.pdf")]
        );
    }

    #[test]
    fn a_cancelled_pick_opens_nothing() {
        let mut h = Harness::new();
        let opened: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
        let picked = opened.clone();
        let open: open::OnPicked =
            Arc::new(move |path| picked.lock().unwrap().push(path.to_path_buf()));
        h.app.open = open;
        // A cancelled pick hands nothing over.
        h.app.pick = Box::new(|_, _, _| {});
        h.press(egui::Key::O, Modifiers::COMMAND);
        assert!(opened.lock().unwrap().is_empty());
    }

    #[test]
    fn open_dialog_starts_in_the_documents_directory() {
        let mut h = Harness::build(|app| app.with_link_path("/docs/paper.pdf".into()));
        let dirs: Arc<Mutex<Vec<Option<PathBuf>>>> = Arc::new(Mutex::new(Vec::new()));
        let seen = dirs.clone();
        h.app.pick = Box::new(move |_, directory, _| seen.lock().unwrap().push(directory));
        h.press(egui::Key::O, Modifiers::COMMAND);
        assert_eq!(
            dirs.lock().unwrap().as_slice(),
            &[Some(PathBuf::from("/docs"))]
        );
    }

    #[test]
    fn open_dialog_without_a_document_starts_in_the_default_directory() {
        let mut h = Harness::new();
        let dirs: Arc<Mutex<Vec<Option<PathBuf>>>> = Arc::new(Mutex::new(Vec::new()));
        let seen = dirs.clone();
        h.app.pick = Box::new(move |_, directory, _| seen.lock().unwrap().push(directory));
        h.press(egui::Key::O, Modifiers::COMMAND);
        assert_eq!(dirs.lock().unwrap().as_slice(), &[None]);
    }

    /// Opens the settings page.
    fn open_settings(h: &mut Harness) {
        h.press(egui::Key::Comma, Modifiers::COMMAND);
        h.frames(2, vec![]);
        assert!(h.app.settings_page.is_some(), "settings not open");
    }

    /// A harness whose settings are saved in `dir`.
    fn settings_in(dir: &std::path::Path) -> Harness {
        let file = SettingsFile::at(dir);
        Harness::build(|app| app.with_settings(Some(file), Settings::default()))
    }

    #[test]
    fn ctrl_comma_opens_settings() {
        let mut h = Harness::new();
        open_settings(&mut h);
    }

    #[test]
    fn menu_entry_opens_settings() {
        let mut h = Harness::new();
        let entry = noido_core::menu()
            .into_iter()
            .flatten()
            .find(|entry| entry.label == "Settings…")
            .unwrap();
        let ctx = h.ctx.clone();
        h.app.apply(&ctx, None, entry.action);
        assert!(h.app.settings_page.is_some());
    }

    #[test]
    fn rows_show_defaults() {
        let mut h = Harness::new();
        open_settings(&mut h);
        for text in [
            "Zoom (default: fit width)",
            "Fit width",
            "Fit page",
            "Fixed",
            "Continuous (default: on)",
            "Dual page (default: off)",
            "Odd pages left (default: on)",
            "Gapless mode (default: off)",
            "Show sidebar (default: off)",
            "Set from current view",
        ] {
            assert!(h.text_rect(text).is_some(), "{text:?} not drawn");
        }
    }

    #[test]
    fn escape_closes_settings_only() {
        let mut h = Harness::new();
        h.press(egui::Key::F9, Modifiers::NONE);
        open_settings(&mut h);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.settings_page.is_none());
        assert!(h.app.sidebar.open);
    }

    #[test]
    fn escape_in_settings_keeps_search() {
        let mut h = Harness::new();
        focus_search(&mut h);
        h.typed("pond");
        h.frames(2, vec![]);
        open_settings(&mut h);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.settings_page.is_none());
        assert_eq!(h.app.search, "pond");
    }

    #[test]
    fn view_keys_do_nothing_while_open() {
        let mut h = Harness::new();
        open_settings(&mut h);
        let before = (h.app.view.offset(), h.app.view.scale(), h.app.view.mode());
        h.press(egui::Key::D, Modifiers::NONE);
        h.press(egui::Key::F, Modifiers::NONE);
        h.frames(
            2,
            vec![wheel(
                egui::MouseWheelUnit::Line,
                -3.0,
                egui::MouseWheelSource::Wheel,
            )],
        );
        assert!(!h.app.view.dual());
        assert_eq!(
            (h.app.view.offset(), h.app.view.scale(), h.app.view.mode()),
            before
        );
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        h.press(egui::Key::D, Modifiers::NONE);
        assert!(h.app.view.dual());
    }

    #[test]
    fn changing_a_setting_saves_it() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = settings_in(dir.path());
        open_settings(&mut h);
        h.click_text("Dual page (default: off)");
        h.frames(2, vec![]);
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert!(saved.new_documents.dual);
        assert!(!h.app.view.dual(), "the open document changed");
    }

    #[test]
    fn choosing_fixed_zoom_saves_it() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = settings_in(dir.path());
        open_settings(&mut h);
        h.click_text("Fixed");
        h.frames(2, vec![]);
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert_eq!(saved.new_documents.zoom, noido_core::StartZoom::Fixed);
    }

    /// A harness whose settings are saved in `dir` and announced on the
    /// returned channel, one message a save, with the settings page open
    /// and Fixed zoom chosen (saved, and drained from the channel).
    fn fixed_zoom_page(
        dir: &std::path::Path,
    ) -> (Harness, std::sync::mpsc::Receiver<crate::shell::Request>) {
        let file = SettingsFile::at(dir);
        let (requests, rx, _) = shell_end();
        let mut h = Harness::build(|app| {
            app.with_requests(requests)
                .with_settings(Some(file), Settings::default())
        });
        open_settings(&mut h);
        h.click_text("Fixed");
        h.frames(2, vec![]);
        assert_eq!(saves(&rx), 1, "choosing Fixed saves once");
        (h, rx)
    }

    /// How many saves were announced since the last call.
    fn saves(rx: &std::sync::mpsc::Receiver<crate::shell::Request>) -> usize {
        rx.try_iter()
            .filter(|r| matches!(r, crate::shell::Request::SettingsSaved(_)))
            .count()
    }

    /// Clicks the fixed zoom field into editing and types `digits` one
    /// key a frame.
    fn type_zoom(h: &mut Harness, digits: &str) {
        h.click_text("100");
        h.frames(1, vec![]);
        for digit in digits.chars() {
            h.typed(&digit.to_string());
        }
        h.frames(1, vec![]);
    }

    #[test]
    fn typing_a_fixed_zoom_saves_once_on_enter() {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut h, rx) = fixed_zoom_page(dir.path());
        type_zoom(&mut h, "150");
        assert_eq!(h.app.settings.new_documents.zoom_percent, 150);
        assert_eq!(saves(&rx), 0, "saved while typing");
        h.press(egui::Key::Enter, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(saves(&rx), 1);
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert_eq!(saved.new_documents.zoom_percent, 150);
    }

    #[test]
    fn dragging_a_fixed_zoom_saves_once_when_let_go() {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut h, rx) = fixed_zoom_page(dir.path());
        let at = h.text_rect("100").unwrap().center();
        h.drag(at, Vec2::new(40.0, 0.0));
        h.frames(2, vec![]);
        let percent = h.app.settings.new_documents.zoom_percent;
        assert!(percent > 100, "the drag didn't change the zoom");
        assert_eq!(saves(&rx), 1);
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert_eq!(saved.new_documents.zoom_percent, percent);
    }

    #[test]
    fn a_typed_fixed_zoom_is_saved_when_escape_closes_the_page() {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut h, rx) = fixed_zoom_page(dir.path());
        type_zoom(&mut h, "150");
        // One Esc both leaves the field and closes the page.
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.settings_page.is_none());
        assert_eq!(saves(&rx), 1);
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert_eq!(saved.new_documents.zoom_percent, 150);
    }

    #[test]
    fn a_typed_fixed_zoom_is_saved_on_quit() {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut h, rx) = fixed_zoom_page(dir.path());
        type_zoom(&mut h, "150");
        assert_eq!(saves(&rx), 0, "saved while typing");
        h.app.save_now();
        assert_eq!(saves(&rx), 1);
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert_eq!(saved.new_documents.zoom_percent, 150);
    }

    #[test]
    fn a_typed_fixed_zoom_is_saved_when_the_close_button_closes_the_page() {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut h, rx) = fixed_zoom_page(dir.path());
        type_zoom(&mut h, "150");
        h.click_text("Close");
        h.frames(2, vec![]);
        assert!(h.app.settings_page.is_none());
        assert_eq!(saves(&rx), 1);
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert_eq!(saved.new_documents.zoom_percent, 150);
    }

    #[test]
    fn a_typed_fixed_zoom_is_saved_when_settings_is_chosen_again() {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut h, rx) = fixed_zoom_page(dir.path());
        type_zoom(&mut h, "150");
        // As Cmd+, (the macOS menu's Settings item) does with the page
        // open: it closes the page, as Esc does.
        h.app.queue(Action::OpenSettings);
        h.frames(2, vec![]);
        assert!(h.app.settings_page.is_none());
        assert_eq!(h.app.settings.new_documents.zoom_percent, 150);
        assert_eq!(saves(&rx), 1);
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert_eq!(saved.new_documents.zoom_percent, 150);
    }

    #[test]
    fn a_typed_fixed_zoom_that_fails_to_save_is_kept_when_settings_is_chosen_again() {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut h, _rx) = fixed_zoom_page(dir.path());
        let _read_only = ReadOnly::new(dir.path());
        type_zoom(&mut h, "150");
        h.app.queue(Action::OpenSettings);
        h.frames(2, vec![]);
        assert!(h.app.settings_page.is_none(), "kept open on a failed save");
        assert_eq!(
            h.app.settings.new_documents.zoom_percent, 150,
            "kept for this run"
        );
        assert!(h.app.settings_unsaved, "the save did not fail");
    }

    #[test]
    fn a_typed_fixed_zoom_is_saved_when_the_window_loses_focus() {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut h, rx) = fixed_zoom_page(dir.path());
        type_zoom(&mut h, "150");
        h.focus(false);
        assert_eq!(saves(&rx), 1);
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert_eq!(saved.new_documents.zoom_percent, 150);
    }

    #[test]
    fn a_typed_fixed_zoom_is_kept_over_a_focus_lost_and_regained_between_passes() {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut h, _rx) = fixed_zoom_page(dir.path());
        type_zoom(&mut h, "150");
        // No pass ran while the window was away, so the field never lost
        // its focus and the change was not saved: no reread undoes it.
        h.frames(
            1,
            vec![Event::WindowFocused(false), Event::WindowFocused(true)],
        );
        h.frames(1, vec![]);
        assert_eq!(h.app.settings.new_documents.zoom_percent, 150);
    }

    #[test]
    fn set_from_current_view_copies_view() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = settings_in(dir.path());
        h.press(egui::Key::Equals, Modifiers::COMMAND);
        h.press(egui::Key::C, Modifiers::NONE);
        h.press(egui::Key::G, Modifiers::NONE);
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        let percent = (h.app.view.scale() * 100.0).round() as u32;
        open_settings(&mut h);
        h.click_text("Set from current view");
        h.frames(2, vec![]);
        let saved = SettingsFile::at(dir.path()).load().unwrap().new_documents;
        assert_eq!(saved.zoom, noido_core::StartZoom::Fixed);
        assert_eq!(saved.zoom_percent, percent);
        assert!(!saved.continuous);
        assert!(saved.gapless);
        assert!(saved.sidebar);
    }

    #[test]
    fn set_from_current_view_leaves_out_a_sidebar_search_opened() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = settings_in(dir.path());
        focus_search(&mut h);
        h.typed("pond");
        h.frames(2, vec![]);
        assert!(h.app.sidebar.open, "search did not open the sidebar");
        open_settings(&mut h);
        h.click_text("Set from current view");
        h.frames(2, vec![]);
        let saved = SettingsFile::at(dir.path()).load().unwrap().new_documents;
        assert!(!saved.sidebar, "a sidebar search opened was saved");
    }

    #[test]
    fn closing_settings_makes_a_sidebar_search_opened_the_readers() {
        let mut h = Harness::new();
        focus_search(&mut h);
        h.typed("pond");
        h.frames(2, vec![]);
        assert!(h.app.sidebar.open, "search did not open the sidebar");
        open_settings(&mut h);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.settings_page.is_none(), "settings not closed");
        focus_search(&mut h);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.sidebar.open, "the sidebar closed with the search");
    }

    #[test]
    fn closing_settings_by_settings_again_makes_a_sidebar_search_opened_the_readers() {
        let mut h = Harness::new();
        focus_search(&mut h);
        h.typed("pond");
        h.frames(2, vec![]);
        assert!(h.app.sidebar.open, "search did not open the sidebar");
        open_settings(&mut h);
        // Cmd+, on macOS, with the page open: it closes, as Esc closes it.
        h.app.queue(Action::OpenSettings);
        h.frames(2, vec![]);
        assert!(h.app.settings_page.is_none(), "settings not closed");
        focus_search(&mut h);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.sidebar.open, "the sidebar closed with the search");
    }

    #[test]
    fn gapless_row_saves() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = settings_in(dir.path());
        open_settings(&mut h);
        h.click_text("Gapless mode (default: off)");
        h.frames(2, vec![]);
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert!(saved.new_documents.gapless);
        assert!(!h.app.view.gapless(), "the open document changed");
    }

    #[test]
    fn new_document_opens_gapless() {
        let settings = with_new_documents(noido_core::Defaults {
            dual: true,
            gapless: true,
            ..Default::default()
        });
        let h = Harness::build(|app| app.with_settings(None, settings));
        assert!(h.app.view.gapless());
        assert_eq!(
            h.app.view.layout().page_rect(1).unwrap().x,
            h.app.view.layout().page_rect(0).unwrap().x + 612.0 * h.app.view.scale()
        );
    }

    #[test]
    fn sidebar_row_saves() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = settings_in(dir.path());
        open_settings(&mut h);
        h.click_text("Show sidebar (default: off)");
        h.frames(2, vec![]);
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert!(saved.new_documents.sidebar);
        assert!(!h.app.sidebar.open, "the open document changed");
    }

    #[test]
    fn opening_settings_rereads_the_file() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = settings_in(dir.path());
        // Another noido saved a change since this one started.
        let file = SettingsFile::at(dir.path());
        let mut other = Settings::default();
        other.new_documents.continuous = false;
        file.save(&other).unwrap();
        open_settings(&mut h);
        h.click_text("Dual page (default: off)");
        h.frames(2, vec![]);
        let saved = file.load().unwrap().new_documents;
        assert!(saved.dual);
        assert!(!saved.continuous, "the other window's change was lost");
    }

    /// Another noido saves `paper` in `dir`, as the reader would there.
    fn save_paper_elsewhere(dir: &std::path::Path, paper: noido_core::Paper) {
        let file = SettingsFile::at(dir);
        let mut other = file.load().unwrap_or_default();
        other.paper = paper;
        file.save(&other).unwrap();
    }

    /// The reader goes to another window and comes back.
    fn switch_away_and_back(h: &mut Harness) {
        h.focus(false);
        h.focus(true);
    }

    #[test]
    fn coming_back_to_the_window_takes_settings_saved_elsewhere() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = settings_in(dir.path());
        assert_eq!(h.app.settings.paper, noido_core::Paper::White);
        h.focus(false);
        save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
        h.focus(true);
        assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
        assert_eq!(h.app.paper(), noido_core::Paper::Sepia);
    }

    #[test]
    fn settings_are_reread_only_when_the_window_comes_forward() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = settings_in(dir.path());
        switch_away_and_back(&mut h);
        // Saved while this window had the focus all along.
        save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
        h.frames(5, vec![]);
        assert_eq!(
            h.app.settings.paper,
            noido_core::Paper::White,
            "reread without the window coming forward"
        );
        switch_away_and_back(&mut h);
        assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
    }

    #[test]
    fn an_unreadable_settings_file_on_coming_back_keeps_the_settings() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("settings.toml");
        let mut h = settings_in(dir.path());
        save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
        switch_away_and_back(&mut h);
        open_settings(&mut h);
        for broken in ["not toml [", "version = 2\n"] {
            std::fs::write(&path, broken).unwrap();
            switch_away_and_back(&mut h);
            assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia, "{broken:?}");
            let page = h.app.settings_page.as_ref().unwrap();
            assert!(page.error.is_none(), "{broken:?}: {:?}", page.error);
            assert!(!page.blocked, "{broken:?}");
        }
    }

    #[test]
    fn coming_back_to_a_blocked_page_after_the_file_is_mended_unblocks_it() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "version = 2\n").unwrap();
        let mut h = settings_in(dir.path());
        open_settings(&mut h);
        assert!(h.app.settings_page.as_ref().unwrap().blocked);
        h.focus(false);
        save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
        h.focus(true);
        let page = h.app.settings_page.as_ref().unwrap();
        assert!(!page.blocked, "still blocked");
        assert!(page.error.is_none(), "{:?}", page.error);
        assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
        h.click_text("Gapless mode (default: off)");
        h.frames(2, vec![]);
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert!(saved.new_documents.gapless, "the change was not saved");
        assert_eq!(
            saved.paper,
            noido_core::Paper::Sepia,
            "the other change was lost"
        );
    }

    #[test]
    fn failed_save_shows_error() {
        let dir = tempfile::TempDir::new().unwrap();
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, "").unwrap();
        let mut h = settings_in(&blocker.join("noido"));
        open_settings(&mut h);
        h.click_text("Dual page (default: off)");
        h.frames(2, vec![]);
        let error = h.app.settings_page.as_ref().unwrap().error.clone();
        assert!(error.is_some_and(|e| e.starts_with("Couldn't save settings")));
        assert!(h.app.settings.new_documents.dual, "kept for this run");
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

    /// A settings page open on `dir` with a change ("Dual page") that
    /// failed to save: the file reads, but its folder takes no new file.
    fn failed_save_in(dir: &std::path::Path) -> Harness {
        save_paper_elsewhere(dir, noido_core::Paper::White);
        let mut h = settings_in(dir);
        open_settings(&mut h);
        let _read_only = ReadOnly::new(dir);
        h.click_text("Dual page (default: off)");
        h.frames(2, vec![]);
        assert!(
            h.app.settings_page.as_ref().unwrap().error.is_some(),
            "the save did not fail"
        );
        h
    }

    #[test]
    fn coming_back_keeps_a_change_that_failed_to_save() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = failed_save_in(dir.path());
        switch_away_and_back(&mut h);
        assert!(
            h.app.settings.new_documents.dual,
            "the unsaved change was undone"
        );
    }

    #[test]
    fn coming_back_after_a_failed_save_then_opening_settings_rereads_again() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = failed_save_in(dir.path());
        // Opening the page again rereads the file: the failed change is
        // gone.
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.settings_page.is_none());
        open_settings(&mut h);
        assert!(!h.app.settings.new_documents.dual, "not reread");
        h.focus(false);
        save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
        h.focus(true);
        assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
    }

    #[test]
    fn coming_back_after_a_failed_save_then_settings_from_elsewhere_rereads_again() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = failed_save_in(dir.path());
        // As the macOS shell hands over another window's save.
        h.app
            .set_settings(SettingsFile::at(dir.path()).load().unwrap());
        h.focus(false);
        save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
        h.focus(true);
        assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
    }

    #[test]
    fn coming_back_after_a_failed_save_then_a_good_one_rereads_again() {
        let dir = tempfile::TempDir::new().unwrap();
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, "").unwrap();
        let mut h = settings_in(&blocker.join("noido"));
        open_settings(&mut h);
        h.click_text("Dual page (default: off)");
        h.frames(2, vec![]);
        // The way is clear again: the next change saves.
        std::fs::remove_file(&blocker).unwrap();
        h.click_text("Gapless mode (default: off)");
        h.frames(2, vec![]);
        assert!(h.app.settings_page.as_ref().unwrap().error.is_none());
        h.focus(false);
        save_paper_elsewhere(&blocker.join("noido"), noido_core::Paper::Sepia);
        h.focus(true);
        assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
    }

    #[test]
    fn a_focus_lost_and_regained_between_passes_rereads() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = settings_in(dir.path());
        save_paper_elsewhere(dir.path(), noido_core::Paper::Sepia);
        // eframe merges the input of frames not run: the flag says
        // focused throughout, the events say otherwise.
        h.frames(
            1,
            vec![Event::WindowFocused(false), Event::WindowFocused(true)],
        );
        assert_eq!(h.app.settings.paper, noido_core::Paper::Sepia);
    }

    #[test]
    fn a_newer_settings_file_says_so_and_is_not_saved_over() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("settings.toml");
        let newer = "version = 2\n[new_documents]\ndual = true\n";
        std::fs::write(&path, newer).unwrap();
        let mut h = settings_in(dir.path());
        open_settings(&mut h);
        let error = h.app.settings_page.as_ref().unwrap().error.clone();
        assert!(
            error.as_deref().is_some_and(|e| e.contains("version 2")),
            "{error:?}"
        );
        assert!(
            !h.app.settings.new_documents.dual,
            "the newer file's values were used"
        );
        h.click_text("Gapless mode (default: off)");
        h.frames(2, vec![]);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            newer,
            "a newer file was saved over"
        );
        assert!(
            h.app.settings.new_documents.gapless,
            "the change was not kept for this run"
        );
        assert!(
            h.app.settings_page.as_ref().unwrap().error.is_some(),
            "the notice went away"
        );
    }

    #[test]
    fn replacing_a_newer_settings_file_saves_these_settings() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "version = 2\n[new_documents]\ndual = true\n").unwrap();
        let mut h = settings_in(dir.path());
        open_settings(&mut h);
        h.click_text("Gapless mode (default: off)");
        h.frames(2, vec![]);
        h.click_text("Replace it with these settings");
        h.frames(2, vec![]);
        let saved = SettingsFile::at(dir.path())
            .load()
            .expect("still another version's");
        assert!(
            saved.new_documents.gapless,
            "the page's settings were not written"
        );
        assert!(
            !saved.new_documents.dual,
            "the newer file's values came along"
        );
        let page = h.app.settings_page.as_ref().unwrap();
        assert!(!page.blocked, "still blocked");
        assert!(page.error.is_none(), "{:?}", page.error);
        h.click_text("Continuous (default: on)");
        h.frames(2, vec![]);
        assert!(
            !SettingsFile::at(dir.path())
                .load()
                .unwrap()
                .new_documents
                .continuous,
            "the file does not save after replacing it"
        );
    }

    #[test]
    fn a_replaced_settings_file_is_announced() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = SettingsFile::at(dir.path());
        std::fs::write(dir.path().join("settings.toml"), "version = 2\n").unwrap();
        let (requests, rx, _) = shell_end();
        let mut h = Harness::build(|app| {
            app.with_requests(requests)
                .with_settings(Some(file), Settings::default())
        });
        open_settings(&mut h);
        h.click_text("Gapless mode (default: off)");
        h.frames(2, vec![]);
        assert!(rx.try_recv().is_err(), "sent while blocked");
        h.click_text("Replace it with these settings");
        h.frames(2, vec![]);
        match rx.try_recv() {
            Ok(crate::shell::Request::SettingsSaved(settings)) => {
                assert!(settings.new_documents.gapless);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_failed_replace_says_so_and_stays_blocked() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "version = 2\n").unwrap();
        let mut h = settings_in(dir.path());
        open_settings(&mut h);
        // The file can't be written now.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        h.click_text("Replace it with these settings");
        h.frames(2, vec![]);
        let page = h.app.settings_page.as_ref().unwrap();
        assert!(page.blocked, "the page unblocked without saving");
        let error = page.error.clone().unwrap_or_default();
        assert!(error.starts_with("Couldn't save settings"), "{error:?}");
        assert!(
            h.text_rect("Replace it with these settings").is_some(),
            "no way to try again"
        );
        // Once the path can be written again, the same button retries.
        std::fs::remove_dir(&path).unwrap();
        h.click_text("Replace it with these settings");
        h.frames(2, vec![]);
        assert!(
            SettingsFile::at(dir.path()).load().is_ok(),
            "the retry did not save"
        );
        let page = h.app.settings_page.as_ref().unwrap();
        assert!(!page.blocked, "still blocked after the retry");
        assert!(page.error.is_none(), "{:?}", page.error);
    }

    #[test]
    fn a_mended_file_no_longer_blocks() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "version = 2\n").unwrap();
        let mut h = settings_in(dir.path());
        open_settings(&mut h);
        assert!(h.app.settings_page.as_ref().unwrap().blocked);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        std::fs::write(&path, "version = 1\n").unwrap();
        open_settings(&mut h);
        assert!(!h.app.settings_page.as_ref().unwrap().blocked);
        h.click_text("Gapless mode (default: off)");
        h.frames(2, vec![]);
        assert!(
            SettingsFile::at(dir.path())
                .load()
                .unwrap()
                .new_documents
                .gapless,
            "the page did not save after the file was mended"
        );
    }

    #[test]
    fn a_broken_settings_file_is_not_shown_on_the_page() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "not toml [").unwrap();
        let mut h = settings_in(dir.path());
        open_settings(&mut h);
        assert!(
            h.app.settings_page.as_ref().unwrap().error.is_none(),
            "a syntax error is not the page's business"
        );
        h.click_text("Gapless mode (default: off)");
        h.frames(2, vec![]);
        assert!(
            SettingsFile::at(dir.path())
                .load()
                .unwrap()
                .new_documents
                .gapless,
            "the change was not saved"
        );
    }

    /// Puts the cursor in the search field.
    fn focus_search(h: &mut Harness) {
        h.press(egui::Key::F, Modifiers::COMMAND);
        h.frames(2, vec![]);
        assert!(h.ctx.text_edit_focused(), "search field not focused");
    }

    #[test]
    fn typing_w_in_search_keeps_zoom() {
        let mut h = Harness::new();
        let mode = h.app.view.mode();
        focus_search(&mut h);
        h.frames(
            1,
            vec![
                Event::Key {
                    key: egui::Key::W,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                },
                Event::Text("w".into()),
            ],
        );
        assert_eq!(h.app.view.mode(), mode);
        assert_eq!(h.app.search, "w");

        let scale = h.app.view.scale();
        h.press(egui::Key::Equals, Modifiers::COMMAND);
        h.frames(2, vec![]);
        assert!(h.app.view.scale() > scale);
        // Typing opened the sidebar; F9 works while typing.
        h.press(egui::Key::F9, Modifiers::NONE);
        assert!(!h.app.sidebar.open);
    }

    #[test]
    fn typing_opens_sidebar_and_two_escs_close_it() {
        let mut h = Harness::new();
        focus_search(&mut h);
        h.typed("pond");
        h.frames(2, vec![]);
        assert!(h.app.sidebar.open);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.sidebar.open, "the first Esc only clears");
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(!h.app.sidebar.open);
        assert!(!h.ctx.text_edit_focused());
    }

    #[test]
    fn enter_does_not_open_sidebar() {
        let mut h = Harness::new();
        focus_search(&mut h);
        h.press(egui::Key::Enter, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(!h.app.sidebar.open);
    }

    /// Text and Enter in one frame, as a paste or an IME commit followed
    /// by Enter can come: the first text still opens the sidebar.
    #[test]
    fn text_and_enter_in_one_frame_open_sidebar() {
        let mut h = Harness::new();
        focus_search(&mut h);
        let enter = |pressed| Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        h.frames(
            1,
            vec![Event::Text("pond".into()), enter(true), enter(false)],
        );
        h.frames(2, vec![]);
        assert_eq!(h.app.search, "pond");
        assert!(h.app.sidebar.open);
    }

    #[test]
    fn esc_keeps_sidebar_opened_by_toggle() {
        let mut h = Harness::new();
        h.press(egui::Key::F9, Modifiers::NONE);
        focus_search(&mut h);
        h.press(egui::Key::Enter, Modifiers::NONE);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.sidebar.open);
    }

    #[test]
    fn search_field_keeps_min_width() {
        let mut h = Harness::new();
        h.size = vec2(480.0, 600.0);
        h.frames(3, vec![]);
        assert!(h.app.bar.search.width() >= 160.0, "{:?}", h.app.bar.search);
        h.app.sidebar = SidebarState {
            open: true,
            width: 160.0,
            ..Default::default()
        };
        h.frames(3, vec![]);
        assert!(h.app.bar.search.width() >= 160.0, "{:?}", h.app.bar.search);
    }

    #[test]
    fn long_name_keeps_menu_on_screen() {
        let name = "a very long file name ".repeat(10);
        let mut h = Harness::build(|app| app.with_name(name));
        h.size = vec2(480.0, 600.0);
        h.frames(3, vec![]);
        let menu = h.app.bar.menu;
        assert!(menu.min.x >= 0.0 && menu.max.x <= 480.0, "{menu:?}");
    }

    #[test]
    fn g_toggles_gapless() {
        let mut h = Harness::new();
        assert!(!h.app.view.gapless());
        h.press(egui::Key::G, Modifiers::NONE);
        assert!(h.app.view.gapless());
        h.frames(2, vec![]);
        h.press(egui::Key::G, Modifiers::NONE);
        assert!(!h.app.view.gapless());
    }

    #[test]
    fn menu_gapless_matches_key() {
        let mut h = Harness::new();
        let entry = noido_core::menu()
            .into_iter()
            .flatten()
            .find(|entry| entry.label == "Gapless mode")
            .unwrap();
        let ctx = h.ctx.clone();
        h.app.apply(&ctx, None, entry.action);
        assert!(h.app.view.gapless());
    }

    #[test]
    fn reload_keeps_gapless() {
        let mut h = Harness::new();
        h.press(egui::Key::G, Modifiers::NONE);
        h.frames(3, vec![]);
        h.reload(Arc::new(SizedEngine::letter(12)), recompiled_key());
        h.frames(3, vec![]);
        assert!(h.app.view.gapless());
    }

    #[test]
    fn menu_dual_matches_key() {
        let mut h = Harness::new();
        let entry = noido_core::menu()
            .into_iter()
            .flatten()
            .find(|entry| entry.label == "Dual page")
            .unwrap();
        let ctx = h.ctx.clone();
        h.app.apply(&ctx, None, entry.action);
        assert!(h.app.view.dual());
    }

    #[test]
    fn status_text_counts_from_one() {
        assert_eq!(
            crate::titlebar::status_text(&noido_core::PageNumbers::default(), 2, 10, 1.06),
            "3 / 10 · 106 %"
        );
    }

    /// A point on the title bar with no control under it.
    fn empty_bar_point(h: &Harness) -> egui::Pos2 {
        pos2(h.app.bar.search.right() + 20.0, h.app.bar.search.center().y)
    }

    /// A point in the middle of the page area.
    fn page_point(h: &Harness) -> egui::Pos2 {
        h.app.last_scroll.unwrap().inner.center()
    }

    #[test]
    fn open_hand_over_pages() {
        let mut h = Harness::new();
        let at = page_point(&h);
        h.frames(2, vec![Event::PointerMoved(at)]);
        assert_eq!(h.cursor, egui::CursorIcon::Grab);
    }

    #[test]
    fn closed_hand_while_dragging() {
        let mut h = Harness::new();
        let at = page_point(&h);
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.frames(1, vec![Event::PointerMoved(at)]);
        h.frames(1, vec![button(true)]);
        h.frames(1, vec![Event::PointerMoved(at + vec2(0.0, -30.0))]);
        assert_eq!(h.cursor, egui::CursorIcon::Grabbing);
        h.frames(1, vec![button(false)]);
        h.frames(1, vec![]);
        assert_eq!(h.cursor, egui::CursorIcon::Grab);
    }

    /// A point on the vertical scroll bar, at the page area's right edge.
    fn scroll_bar_point(h: &Harness) -> egui::Pos2 {
        let inner = h.app.last_scroll.unwrap().inner;
        pos2(inner.right() - 3.0, inner.top() + 40.0)
    }

    #[test]
    fn no_hand_over_scroll_bar() {
        let mut h = Harness::new();
        let at = scroll_bar_point(&h);
        h.frames(3, vec![Event::PointerMoved(at)]);
        h.frames(2, vec![]);
        assert_eq!(h.cursor, egui::CursorIcon::Default);
    }

    #[test]
    fn no_closed_hand_dragging_scroll_bar() {
        let mut h = Harness::new();
        let at = scroll_bar_point(&h);
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.frames(3, vec![Event::PointerMoved(at)]);
        h.frames(1, vec![button(true)]);
        h.frames(1, vec![Event::PointerMoved(at + vec2(0.0, 30.0))]);
        assert_ne!(h.cursor, egui::CursorIcon::Grabbing);
    }

    #[test]
    fn no_hand_over_title_bar() {
        let mut h = Harness::new();
        let at = empty_bar_point(&h);
        h.frames(2, vec![Event::PointerMoved(at)]);
        assert_eq!(h.cursor, egui::CursorIcon::Default);
    }

    #[test]
    fn no_hand_under_settings_page() {
        let mut h = Harness::new();
        open_settings(&mut h);
        // A corner of the page area, outside the dialog.
        let at = h.app.last_scroll.unwrap().inner.left_bottom() + vec2(20.0, -20.0);
        h.frames(2, vec![Event::PointerMoved(at)]);
        assert_ne!(h.cursor, egui::CursorIcon::Grab);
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

    #[test]
    fn comic_info_hides_pdf_rows() {
        let mut h = with_comic_info_source();
        h.press(egui::Key::I, Modifiers::COMMAND);
        h.until(|h| h.text_rect("CBZ comic archive").is_some());
        assert!(h.text_rect("2456 × 3375 px").is_some());
        for text in ["PDF version", "Tagged", "Outline", "Fonts"] {
            assert!(h.text_rect(text).is_none(), "{text:?} drawn");
        }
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

    #[test]
    fn ctrl_i_shows_document_info() {
        let mut h = with_info_source(b"Info Title");
        show_info(&mut h);
        for text in [
            "paper.pdf",
            "/docs",
            "10 bytes",
            "Info Title",
            "Åsa Olson",
            "2024-03-05 14:22 +01:00",
            "10",
            "216 × 279 mm (612 × 792 pt)",
            "1.7",
            "Minion Pro",
            "Regular, Italic",
            "Helvetica",
            "Regular (not embedded)",
        ] {
            assert!(h.text_rect(text).is_some(), "{text:?} not drawn");
        }
    }

    /// An engine whose properties thread panics as it opens the document.
    struct PanickingProps;

    impl PdfEngine for PanickingProps {
        fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
            panic!("the properties thread fell over");
        }
    }

    #[test]
    fn document_info_says_so_when_the_properties_thread_dies() {
        let source = crate::info::Source {
            engine: Arc::new(PanickingProps),
            bytes: PdfBytes::from(b"%PDF".to_vec()),
            path: "/docs/paper.pdf".into(),
        };
        let mut h = Harness::build(|app| app.with_source(source));
        h.press(egui::Key::I, Modifiers::COMMAND);
        h.until(|h| h.text_rect("Couldn't read").is_some());
        assert!(h.text_rect("Reading…").is_none(), "still reading");
    }

    /// Like [`PropsEngine`], each open waiting for a go-ahead on `0`.
    struct GatedProps(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);

    impl PdfEngine for GatedProps {
        fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
            let _ = self.0.lock().unwrap().recv();
            Ok(Box::new(BookDocument))
        }
    }

    /// Properties like a typeset book's: long names, many styles.
    struct BookDocument;

    impl Document for BookDocument {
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
            let fonts = [
                "Intervogue-BlackOblq",
                "Intervogue-MedOblq",
                "Intervogue-BoldOblq",
                "Intervogue-Reg",
                "Intervogue-Black",
                "Intervogue-Med",
                "Intervogue-Bold",
                "MinionPro-SemiboldSubh",
                "MinionPro-Semibold",
                "MinionPro-SemiboldIt",
                "DeutscheZierschrift",
                "AlbertusMedium-Regular",
                "MrsEavesOT-BoldItalic",
            ];
            noido_engine::Properties {
                creator: Some("Adobe InDesign 17.1 (Windows)".into()),
                producer: Some("Adobe PDF Library 16.0.5".into()),
                version: Some("1.7".into()),
                fonts: fonts
                    .iter()
                    .map(|name| noido_engine::Font {
                        name: format!("ABCDEF+{name}"),
                        embedded: true,
                    })
                    .collect(),
                ..Default::default()
            }
        }
    }

    #[test]
    fn info_stays_still_when_the_properties_arrive() {
        let (go, gate) = std::sync::mpsc::channel();
        let title = "A title long enough that it has to wrap onto a second line in the dialog";
        let source = crate::info::Source {
            engine: Arc::new(GatedProps(std::sync::Mutex::new(gate))),
            bytes: PdfBytes::from(title.as_bytes().to_vec()),
            path: "/docs/paper.pdf".into(),
        };
        let mut h = Harness::build(|app| app.with_source(source));
        for _ in 0..2 {
            h.press(egui::Key::I, Modifiers::COMMAND);
            h.frames(3, vec![]);
            go.send(()).unwrap();
            let mut seen = vec![];
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_millis(5));
                h.frames(1, vec![]);
                seen.push(h.text_rect("Document info").unwrap().min.x);
            }
            assert!(h.text_rect("Intervogue").is_some(), "properties not shown");
            assert!(seen.iter().all(|&x| x == seen[0]), "dialog moved: {seen:?}");
            h.press(egui::Key::Escape, Modifiers::NONE);
            h.frames(2, vec![]);
        }
    }

    #[test]
    fn info_scroll_bar_runs_along_the_right_edge() {
        let (go, gate) = std::sync::mpsc::channel();
        go.send(()).unwrap();
        let source = crate::info::Source {
            engine: Arc::new(GatedProps(std::sync::Mutex::new(gate))),
            bytes: PdfBytes::default(),
            path: "/docs/paper.pdf".into(),
        };
        let mut h = Harness::build(|app| app.with_source(source));
        h.size = vec2(900.0, 500.0);
        h.press(egui::Key::I, Modifiers::COMMAND);
        // The title is the one line the page surely draws; the section that
        // names the font may be below the fold of a window this short.
        h.until(|h| h.text_rect("Document info").is_some());
        h.frames(3, vec![]);
        let modal = h
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("document-info")))
            .unwrap();
        h.frames(
            10,
            vec![Event::PointerMoved(pos2(
                modal.right() - 4.0,
                modal.center().y,
            ))],
        );
        fn rects(shape: &egui::Shape, out: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Rect(r) => out.push(r.rect),
                egui::Shape::Vec(v) => v.iter().for_each(|s| rects(s, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        h.shapes.iter().for_each(|c| rects(&c.shape, &mut out));
        // The scroll bar: narrow and tall, inside the page.
        out.retain(|r| {
            r.width() < 20.0 && r.height() > 30.0 && modal.x_range().contains(r.center().x)
        });
        assert!(!out.is_empty(), "no scroll bar");
        for bar in out {
            assert!(
                modal.right() - bar.right() <= 4.0,
                "bar ends at {}, the page at {}",
                bar.right(),
                modal.right()
            );
        }
    }

    #[test]
    fn info_shows_the_folder_without_the_way_there() {
        let source = crate::info::Source {
            engine: Arc::new(PropsEngine),
            bytes: PdfBytes::from(b"Info Title".to_vec()),
            path: "/docs/scans/../papers/./paper.pdf".into(),
        };
        let mut h = Harness::build(|app| app.with_source(source));
        show_info(&mut h);
        assert!(h.text_rect("/docs/papers").is_some(), "folder not folded");
        assert!(
            h.text_rect("/docs/scans/../papers").is_none(),
            "the way there is shown"
        );
    }

    /// A harness whose document is `engine`'s pages, with a searcher on it,
    /// so Document info can count.
    fn info_with_text(engine: &TextEngine) -> Harness {
        let searcher = engine.clone();
        let source = crate::info::Source {
            engine: Arc::new(engine.clone()),
            bytes: PdfBytes::default(),
            path: "/docs/paper.pdf".into(),
        };
        Harness::build_with(Arc::new(engine.clone()), move |app| {
            // The thread shares the app's transforms, as the window's do.
            let transforms = app.transforms.clone();
            app.with_source(source).with_searcher(TextSearcher::start(
                Arc::new(searcher),
                PdfBytes::default(),
                transforms,
                Box::new(|| {}),
            ))
        })
    }

    #[test]
    fn document_info_shows_the_statistics() {
        // Two pages: 3 + 2 words, 11 + 5 characters, 9 + 4 without spaces.
        let engine = TextEngine::new(&[&["the cat sat"], &["a dog"]]);
        let mut h = info_with_text(&engine);
        h.press(egui::Key::I, Modifiers::COMMAND);
        h.until(|h| h.text_rect("Words").is_some());
        h.until(|h| h.text_rect("Counting…").is_none());
        for text in [
            "Statistics",
            "Pages",
            "2",
            "Words",
            "5",
            "Characters",
            "16",
            "Characters (no spaces)",
            "13",
        ] {
            assert!(h.text_rect(text).is_some(), "{text:?} not drawn");
        }
    }

    #[test]
    fn info_headings_are_spaced_alike() {
        let engine = TextEngine::new(&[&["the cat sat"]]);
        let mut h = info_with_text(&engine);
        h.press(egui::Key::I, Modifiers::COMMAND);
        h.until(|h| h.text_rect("Words").is_some());
        h.frames(3, vec![]);
        fn rects(shape: &egui::Shape, out: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Text(t) => out.push(Rect::from_min_size(t.pos, t.galley.size())),
                egui::Shape::Vec(v) => v.iter().for_each(|s| rects(s, out)),
                _ => {}
            }
        }
        let mut texts = vec![];
        h.shapes.iter().for_each(|c| rects(&c.shape, &mut texts));
        // From the heading to the first row under it: the nearest text
        // below that starts at the heading's left edge. Rows are found by
        // place, not by name: a "Pages" tab elsewhere would match too.
        let gap = |heading: &str| {
            let heading = h.text_rect(heading).unwrap();
            let row = texts
                .iter()
                .filter(|r| r.left() == heading.left() && r.top() > heading.bottom())
                .map(|r| r.top())
                .fold(f32::INFINITY, f32::min);
            row - heading.bottom()
        };
        assert_eq!(gap("File"), gap("Statistics"));
    }

    #[test]
    fn document_info_counts_until_the_pages_are_read() {
        let engine = TextEngine::new(&[&["the cat sat"]]).gated();
        let mut h = info_with_text(&engine);
        h.press(egui::Key::I, Modifiers::COMMAND);
        h.frames(10, vec![]);
        assert!(h.text_rect("Counting…").is_some(), "no placeholder");
        engine.open_gate();
        h.until(|h| h.text_rect("3").is_some());
        assert!(h.text_rect("Counting…").is_none(), "still counting");
    }

    #[test]
    fn nothing_is_counted_until_the_page_asks() {
        // The visible pages' text is read on open, for picking; what must
        // wait for Document info is the counting.
        let engine = TextEngine::new(&[&["the cat sat"], &["a dog"]]);
        let mut h = info_with_text(&engine);
        h.frames(20, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(h.app.search_state.counts().is_none(), "counted unasked");
        h.press(egui::Key::I, Modifiers::COMMAND);
        h.until(|h| h.app.search_state.counts().is_some_and(|c| c.done()));
        assert!(engine.calls() >= 2, "not every page was read");
    }

    #[test]
    fn format_no_longer_lists_the_pages() {
        let engine = TextEngine::new(&[&["the cat sat"], &["a dog"]]);
        let mut h = info_with_text(&engine);
        h.press(egui::Key::I, Modifiers::COMMAND);
        h.until(|h| h.text_rect("Words").is_some());
        let pages = h.texts().iter().filter(|t| *t == "Pages").count();
        assert_eq!(pages, 1, "Pages drawn {pages} times");
    }

    #[test]
    fn document_info_counts_the_new_version_after_a_reload() {
        let engine = TextEngine::new(&[&["x"]]);
        let mut h = info_with_text(&engine);
        h.press(egui::Key::I, Modifiers::COMMAND);
        h.until(|h| h.text_rect("Words").is_some());
        h.until(|h| h.text_rect("Counting…").is_none());
        // "alpha beta gamma delta": 4 words, 22 characters.
        h.reload(
            Arc::new(TextEngine::new(&[&["alpha beta gamma delta"]])),
            recompiled_key(),
        );
        h.until(|h| h.text_rect("22").is_some());
        assert!(h.text_rect("4").is_some(), "the new words");
    }

    #[test]
    fn rows_without_values_are_left_out() {
        let mut h = with_info_source(b"Info Title");
        show_info(&mut h);
        for text in ["Subject", "Keywords", "Modified", "Outline"] {
            assert!(h.text_rect(text).is_none(), "{text:?} drawn");
        }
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

    /// The settings file the document in `h` is kept in.
    fn settings_file(dir: &std::path::Path) -> String {
        Store::at(dir)
            .state_path(&test_slot(dir))
            .display()
            .to_string()
    }

    #[test]
    fn info_shows_where_the_settings_are_kept() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = info_with_settings(dir.path(), Arc::default());
        show_info(&mut h);
        assert!(h.text_rect("Settings").is_some(), "no settings row");
        let path = settings_file(dir.path());
        assert!(h.text_rect(&path).is_some(), "{path:?} not drawn");
    }

    #[test]
    fn the_settings_buttons_end_where_the_page_does() {
        let dir = tempfile::TempDir::new().unwrap();
        // Long enough that the path fills the row and wraps where no break
        // is wanted.
        let folder_dir = dir.path().join("a".repeat(40));
        let mut h = info_with_settings(&folder_dir, Arc::default());
        // Short enough that the page scrolls, so its bar takes its room.
        h.size = vec2(900.0, 500.0);
        show_info(&mut h);
        h.frames(3, vec![]);
        // The page's columns end where its text does.
        let edge = h.text_rect("Document info").unwrap().left() + crate::info::WIDTH;
        let copy = h.widget_rect(egui::Id::unique(crate::info::COPY_BUTTON));
        let folder = h.widget_rect(egui::Id::unique(crate::info::FOLDER_BUTTON));
        assert!(copy.right() < folder.left(), "{copy:?} and {folder:?}");
        assert!(
            folder.right() <= edge + 0.5,
            "the folder button ends at {}, the page at {edge}",
            folder.right()
        );
        let path = h.text_rect(&settings_file(&folder_dir)).expect("no path");
        assert!(
            path.right() <= copy.left(),
            "the path runs under the buttons: {path:?} and {copy:?}"
        );
    }

    #[test]
    fn the_settings_path_copies() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = info_with_settings(dir.path(), Arc::default());
        show_info(&mut h);
        h.click_id(egui::Id::unique(crate::info::COPY_BUTTON));
        h.frames(1, vec![]);
        assert_eq!(h.copied.last(), Some(&settings_file(dir.path())));
    }

    #[test]
    fn the_settings_folder_opens() {
        let dir = tempfile::TempDir::new().unwrap();
        let opened = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut h = info_with_settings(dir.path(), opened.clone());
        show_info(&mut h);
        h.click_id(egui::Id::unique(crate::info::FOLDER_BUTTON));
        h.frames(1, vec![]);
        let file = Store::at(dir.path()).state_path(&test_slot(dir.path()));
        assert_eq!(*opened.lock().unwrap(), vec![file]);
    }

    #[test]
    fn the_settings_row_follows_the_document_to_its_new_hash() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = info_with_settings(dir.path(), Arc::default());
        show_info(&mut h);
        assert!(h.text_rect(&settings_file(dir.path())).is_some());
        // An in-place edit refiles the state under the document's new hash.
        let key = DocKey::new(b"new version", std::path::Path::new("/test.pdf"));
        h.reload(Arc::new(PropsEngine), key.clone());
        let moved = Store::at(dir.path())
            .state_path(&Store::at(dir.path()).load(key).0)
            .display()
            .to_string();
        h.until(|h| h.text_rect(&moved).is_some());
        assert!(h.text_rect(&moved).is_some(), "the old name stays");
        assert!(
            h.text_rect(&settings_file(dir.path())).is_none(),
            "the old name is still drawn"
        );
    }

    /// The info page shows the pages the layout has now, not a copy taken
    /// when it opened: a version with other pages reaches its rows, and so
    /// does a page turned under the open dialog.
    #[test]
    fn the_info_page_shows_the_pages_the_layout_has_now() {
        let mut h = with_info_source(b"Info Title");
        show_info(&mut h);
        assert!(
            h.text_rect("216 × 279 mm (612 × 792 pt)").is_some(),
            "the page size is not the document's"
        );
        let a4 = Size {
            width: 595.0,
            height: 842.0,
        };
        h.reload(Arc::new(SizedEngine(1000, a4)), test_key());
        assert!(h.app.info_page.is_some(), "the info page closed on reload");
        h.until(|h| h.text_rect("1 000").is_some());
        assert!(h.text_rect("1 000").is_some(), "the page count is stale");
        assert!(
            h.text_rect("210 × 297 mm (595 × 842 pt)").is_some(),
            "the page size is stale"
        );
        // A view action reaches the document under the open dialog — the
        // menu and the title bar still work — and turning one page makes
        // the sizes differ. The row follows the layout, not a copy of it
        // taken when the page opened.
        h.app.pending_rotations.push((1, noido_core::Rotation::R90));
        h.frames(2, vec![]);
        assert!(
            h.text_rect("mixed").is_some(),
            "the page size is a snapshot"
        );
    }

    #[test]
    fn info_leaves_out_the_settings_row_without_a_store() {
        let mut h = with_info_source(b"Info Title");
        show_info(&mut h);
        assert!(h.text_rect("Settings").is_none(), "a settings row is drawn");
        assert!(
            h.ctx
                .read_response(egui::Id::unique(crate::info::COPY_BUTTON))
                .is_none(),
            "a copy button is drawn"
        );
    }

    #[test]
    fn menu_entry_shows_document_info() {
        let mut h = with_info_source(b"Info Title");
        let entry = noido_core::menu()
            .into_iter()
            .flatten()
            .find(|entry| entry.label == "Document info…")
            .unwrap();
        let ctx = h.ctx.clone();
        h.app.apply(&ctx, None, entry.action);
        h.until(|h| h.text_rect("Info Title").is_some());
        assert!(h.text_rect("Info Title").is_some());
    }

    #[test]
    fn escape_closes_document_info_only() {
        let mut h = with_info_source(b"Info Title");
        h.press(egui::Key::F9, Modifiers::NONE);
        show_info(&mut h);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.info_page.is_none());
        assert!(h.app.sidebar.open);
    }

    #[test]
    fn view_keys_do_nothing_while_info_is_shown() {
        let mut h = with_info_source(b"Info Title");
        show_info(&mut h);
        let before = (h.app.view.offset(), h.app.view.scale(), h.app.view.mode());
        h.press(egui::Key::PageDown, Modifiers::NONE);
        h.press(egui::Key::D, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(
            (h.app.view.offset(), h.app.view.scale(), h.app.view.mode()),
            before
        );
    }

    #[test]
    fn info_shown_during_a_reload_reads_the_new_version() {
        let mut h = with_info_source(b"Info Title");
        show_info(&mut h);
        h.reload(Arc::new(BlankEngine), recompiled_key());
        h.until(|h| h.text_rect("new version").is_some());
        assert!(h.text_rect("new version").is_some());
        assert!(h.text_rect("Info Title").is_none());
    }

    #[test]
    fn ctrl_i_without_a_source_does_nothing() {
        let mut h = Harness::new();
        h.press(egui::Key::I, Modifiers::COMMAND);
        h.frames(2, vec![]);
        assert!(h.app.info_page.is_none());
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn resize_edge_keeps_its_cursor() {
        let mut h = Harness::new();
        let at = pos2(h.size.x - 2.0, page_point(&h).y);
        h.frames(2, vec![Event::PointerMoved(at)]);
        assert_eq!(h.cursor, egui::CursorIcon::ResizeEast);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn close_button_closes() {
        let mut h = Harness::new();
        h.click(h.app.bar.close.center());
        assert!(h.commands.contains(&egui::ViewportCommand::Close));
    }

    #[test]
    fn double_click_empty_bar_maximises() {
        let mut h = Harness::new();
        let at = empty_bar_point(&h);
        h.click(at);
        h.click(at);
        assert!(
            h.commands.contains(&egui::ViewportCommand::Maximized(true)),
            "{:?}",
            h.commands
        );
    }

    #[test]
    fn drag_on_empty_bar_starts_move() {
        let mut h = Harness::new();
        h.drag(empty_bar_point(&h), vec2(30.0, 10.0));
        assert!(h.started_move());
    }

    #[test]
    fn only_the_primary_button_moves_the_window() {
        let mut h = Harness::new();
        for button in [
            egui::PointerButton::Secondary,
            egui::PointerButton::Middle,
            egui::PointerButton::Extra1,
            egui::PointerButton::Extra2,
        ] {
            h.drag_with(button, empty_bar_point(&h), vec2(30.0, 10.0));
            assert!(!h.started_move(), "{button:?} moved the window");
        }
    }

    #[test]
    fn drag_on_bar_buttons_does_not_move_window() {
        let mut h = Harness::new();
        let toggle = pos2(h.app.bar.search.left() - 20.0, h.app.bar.search.center().y);
        let mut buttons = vec![toggle, h.app.bar.menu.center()];
        if !cfg!(target_os = "macos") {
            buttons.push(h.app.bar.close.center());
        }
        for at in buttons {
            h.drag(at, vec2(30.0, 10.0));
            assert!(!h.started_move(), "dragging from {at:?} moved the window");
        }
    }

    #[test]
    fn esc_keeps_sidebar_reopened_by_toggle() {
        let mut h = Harness::new();
        focus_search(&mut h);
        h.typed("x");
        h.press(egui::Key::F9, Modifiers::NONE);
        h.press(egui::Key::F9, Modifiers::NONE);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.sidebar.open);
    }

    #[test]
    fn esc_keeps_sidebar_after_leaving_search() {
        let mut h = Harness::new();
        focus_search(&mut h);
        h.typed("x");
        h.click(pos2(600.0, 500.0));
        assert!(!h.ctx.text_edit_focused());
        focus_search(&mut h);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.sidebar.open);
    }

    #[test]
    fn drag_on_search_field_does_not_move_window() {
        let mut h = Harness::new();
        h.drag(h.app.bar.search.center(), vec2(30.0, 10.0));
        assert!(!h.started_move());
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn edge_press_begins_resize() {
        let mut h = Harness::new();
        h.click(pos2(1.0, 500.0));
        assert!(
            h.commands.contains(&egui::ViewportCommand::BeginResize(
                egui::ResizeDirection::West
            )),
            "{:?}",
            h.commands
        );
    }

    /// The band along the top, and the side bands where the bar meets
    /// them, are the window's edge: a drag there resizes and doesn't also
    /// move the window. Just below the top band the bar moves the window;
    /// maximised, with no edge, the top moves it too.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn drag_in_top_band_resizes_without_moving() {
        let mut h = Harness::new();
        let x = empty_bar_point(&h).x;
        h.drag(pos2(x, 2.0), vec2(0.0, 30.0));
        assert!(
            h.commands.contains(&egui::ViewportCommand::BeginResize(
                egui::ResizeDirection::North
            )),
            "{:?}",
            h.commands
        );
        assert!(!h.started_move(), "{:?}", h.commands);

        // The bar's ends meet the window's sides: the same there. Below
        // the sidebar toggle, which covers the band beside it.
        let mut h = Harness::new();
        let y = h.app.bar.sidebar.bottom() + 2.0;
        h.drag(pos2(2.0, y), vec2(30.0, 0.0));
        assert!(
            h.commands.contains(&egui::ViewportCommand::BeginResize(
                egui::ResizeDirection::West
            )),
            "{:?}",
            h.commands
        );
        assert!(!h.started_move(), "{:?}", h.commands);

        let mut h = Harness::new();
        h.drag(pos2(x, 7.0), vec2(0.0, 30.0));
        assert!(h.started_move(), "{:?}", h.commands);
        assert!(
            !h.commands
                .iter()
                .any(|c| matches!(c, egui::ViewportCommand::BeginResize(_))),
            "{:?}",
            h.commands
        );

        let mut h = Harness::new();
        h.maximized = true;
        h.drag(pos2(x, 2.0), vec2(0.0, 30.0));
        assert!(h.started_move(), "{:?}", h.commands);
    }

    /// The band along the top belongs to the window's edge, as a title
    /// bar's does under mutter: a double-click there resizes on each press
    /// and doesn't maximise. Just below it, the bar maximises and nothing
    /// resizes. Maximised, the top is bar again.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn double_click_in_top_band_resizes_without_maximising() {
        let mut h = Harness::new();
        let x = empty_bar_point(&h).x;
        h.click(pos2(x, 2.0));
        h.click(pos2(x, 2.0));
        assert!(
            h.commands.contains(&egui::ViewportCommand::BeginResize(
                egui::ResizeDirection::North
            )),
            "{:?}",
            h.commands
        );
        assert!(
            !h.commands
                .iter()
                .any(|c| matches!(c, egui::ViewportCommand::Maximized(_))),
            "{:?}",
            h.commands
        );

        // Maximised, there is no edge: the top restores.
        let mut h = Harness::new();
        h.maximized = true;
        h.click(pos2(x, 2.0));
        h.click(pos2(x, 2.0));
        assert!(
            h.commands
                .contains(&egui::ViewportCommand::Maximized(false)),
            "{:?}",
            h.commands
        );

        let mut h = Harness::new();
        h.click(pos2(x, 7.0));
        h.click(pos2(x, 7.0));
        assert!(
            h.commands.contains(&egui::ViewportCommand::Maximized(true)),
            "{:?}",
            h.commands
        );
        assert!(
            !h.commands
                .iter()
                .any(|c| matches!(c, egui::ViewportCommand::BeginResize(_))),
            "{:?}",
            h.commands
        );
    }

    #[test]
    fn no_resize_band_when_maximised() {
        let mut h = Harness::new();
        h.maximized = true;
        h.click(pos2(1.0, 500.0));
        assert!(
            !h.commands
                .iter()
                .any(|c| matches!(c, egui::ViewportCommand::BeginResize(_))),
            "{:?}",
            h.commands
        );
    }

    fn blank_texture(ctx: &egui::Context, name: &str) -> PageImage {
        let image = Rgba8Image::from_premultiplied(1, 1, vec![255; 4]).unwrap();
        PageImage::load(ctx, name.into(), noido_render::color_image(image))
    }

    #[test]
    fn page_image_prefers_full_render() {
        let mut h = Harness::build(|app| {
            let thumbnailer = Thumbnailer::start(
                Arc::new(BlankEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_thumbnails(thumbnailer)
        });
        let full = blank_texture(&h.ctx, "full");
        let thumbnail = blank_texture(&h.ctx, "thumbnail");
        // No frames run below, so nothing new arrives after clearing.
        h.app.textures.clear();
        let thumbnails = &mut h.app.thumbnails.as_mut().unwrap().textures;
        thumbnails.clear();
        thumbnails.insert(3, thumbnail.clone());
        assert_eq!(
            h.app.page_image(3).map(|i| i.texture.id()),
            Some(thumbnail.texture.id())
        );
        h.app.textures.insert(3, full.clone());
        assert_eq!(
            h.app.page_image(3).map(|i| i.texture.id()),
            Some(full.texture.id())
        );
        assert!(h.app.page_image(4).is_none());
    }

    #[test]
    fn jump_shows_thumbnail_before_full_render() {
        let (gate, gate_rx) = std::sync::mpsc::channel::<()>();
        let engine = Arc::new(GatedEngine(Arc::new(std::sync::Mutex::new(gate_rx))));
        let mut h = Harness::build_with(engine, |app| {
            let thumbnailer = Thumbnailer::start(
                Arc::new(BlankEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_thumbnails(thumbnailer)
        });
        for _ in 0..10 {
            h.press(egui::Key::PageDown, Modifiers::NONE);
        }
        let page = h.app.view.centre_page().unwrap();
        assert!(page > 3, "page {page}");
        h.until(|h| {
            h.app
                .thumbnails
                .as_ref()
                .unwrap()
                .textures
                .contains_key(&page)
        });
        let thumbnails = &h.app.thumbnails.as_ref().unwrap().textures;
        let thumbnail = thumbnails
            .get(&page)
            .expect("thumbnail arrived")
            .texture
            .id();
        assert!(!h.app.textures.contains_key(&page));
        assert_eq!(
            h.app.page_image(page).map(|i| i.texture.id()),
            Some(thumbnail)
        );
        drop(gate);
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

    #[test]
    fn full_render_fades_in_over_its_thumbnail() {
        let (gate, gate_rx) = std::sync::mpsc::channel::<()>();
        let engine = Arc::new(GatedEngine(Arc::new(std::sync::Mutex::new(gate_rx))));
        let mut h = Harness::build_with(engine, |app| {
            let thumbnailer = Thumbnailer::start(
                Arc::new(BlankEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_thumbnails(thumbnailer)
        });
        let has_thumbnail =
            |h: &Harness| h.app.thumbnails.as_ref().unwrap().textures.contains_key(&0);
        h.until(has_thumbnail);
        assert!(has_thumbnail(&h), "no thumbnail");
        let thumbnail = h.app.thumbnails.as_ref().unwrap().textures[&0].texture.id();
        drop(gate);
        h.until(|h| h.app.textures.contains_key(&0));
        let full = h.app.textures[&0].texture.id();
        h.frames(1, vec![]);
        let drawn = drawn_textures(&h, None);
        let under = drawn.iter().position(|id| *id == thumbnail);
        let over = drawn.iter().position(|id| *id == full);
        assert!(
            matches!((under, over), (Some(u), Some(o)) if u < o),
            "thumbnail under the render: {drawn:?}"
        );
        assert!(
            h.repaint_delay < Duration::from_millis(20),
            "no repaint while fading"
        );
        h.frames(FADE_FRAMES, vec![]);
        let drawn = drawn_textures(&h, None);
        assert!(
            drawn.contains(&full) && !drawn.contains(&thumbnail),
            "{drawn:?}"
        );
    }

    #[test]
    fn render_before_its_thumbnail_does_not_fade() {
        let (gate, gate_rx) = std::sync::mpsc::channel::<()>();
        let gated = Arc::new(GatedEngine(Arc::new(std::sync::Mutex::new(gate_rx))));
        let mut h = Harness::build(|app| {
            let thumbnailer = Thumbnailer::start(
                gated,
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_thumbnails(thumbnailer)
        });
        h.until(|h| h.app.textures.contains_key(&0));
        let full = h.app.textures[&0].texture.id();
        drop(gate);
        let has_thumbnail =
            |h: &Harness| h.app.thumbnails.as_ref().unwrap().textures.contains_key(&0);
        h.until(has_thumbnail);
        assert!(has_thumbnail(&h), "no thumbnail");
        h.frames(1, vec![]);
        assert_eq!(drawn_textures(&h, None), [full]);
    }

    #[test]
    fn rerender_does_not_fade() {
        let mut h = Harness::build(|app| {
            let thumbnailer = Thumbnailer::start(
                Arc::new(BlankEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_thumbnails(thumbnailer)
        });
        h.until(|h| {
            h.app.textures.contains_key(&0)
                && h.app.thumbnails.as_ref().unwrap().textures.contains_key(&0)
        });
        h.frames(FADE_FRAMES, vec![]);
        let thumbnail = h.app.thumbnails.as_ref().unwrap().textures[&0].texture.id();
        let before = h.app.textures[&0].texture.id();
        h.press(egui::Key::Plus, Modifiers::COMMAND);
        h.until(|h| h.app.textures.get(&0).map(|t| t.texture.id()) != Some(before));
        let after = h.app.textures[&0].texture.id();
        assert_ne!(after, before, "no re-render");
        for _ in 0..3 {
            let drawn = drawn_textures(&h, None);
            assert!(!drawn.contains(&thumbnail), "{drawn:?}");
            h.frames(1, vec![]);
        }
    }

    #[test]
    fn renders_the_window_ahead_and_keeps_within_reach() {
        // 30 pages, so the window doesn't reach both ends, and slow ones, so
        // the reader keeps a window at all.
        let mut h = Harness::build_with(Arc::new(SlowEngine30), |app| app);
        h.press(egui::Key::C, Modifiers::NONE);
        h.press(egui::Key::F, Modifiers::NONE);
        h.frames(2, vec![]);
        for _ in 0..12 {
            h.press(egui::Key::PageDown, Modifiers::NONE);
        }
        assert_eq!(h.app.view.current_spread(), Some(12));
        let window = window_order(30, 12, Direction::Forward, PREFETCH_BUDGET);
        let ready = |h: &Harness| window.iter().all(|page| h.app.textures.contains_key(page));
        h.until(|h| ready(h));
        let mut pages: Vec<_> = h.app.textures.keys().copied().collect();
        pages.sort();
        assert!(ready(&h), "window {window:?}, textures {pages:?}");
        let keep = window_keep(30, 12, KEEP);
        assert!(
            pages.iter().all(|page| keep.contains(page)),
            "kept beyond {keep:?}: {pages:?}"
        );
        assert!(
            !pages.contains(&(12 + 7)),
            "rendered beyond the window: {pages:?}"
        );
    }

    #[test]
    fn pulling_past_the_top_does_not_overscroll() {
        let mut h = Harness::new();
        h.frames(5, vec![]);
        // The top of the first page as painted: the highest page-wide shape.
        let page_width = h.app.view.layout().page_rect(0).unwrap().width;
        let first_page_top = |h: &Harness| {
            h.shapes
                .iter()
                .map(|clipped| clipped.shape.visual_bounding_rect())
                .filter(|rect| (rect.width() - page_width).abs() < 1.0)
                .map(|rect| rect.min.y)
                .fold(f32::INFINITY, f32::min)
        };
        let resting = first_page_top(&h);
        assert!(resting.is_finite());

        let at = |y: f32| Event::PointerMoved(pos2(450.0, y));
        let button = |y: f32, pressed: bool| Event::PointerButton {
            pos: pos2(450.0, y),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.frames(1, vec![at(300.0)]);
        h.frames(1, vec![button(300.0, true)]);
        for step in 1..=10 {
            h.frames(1, vec![at(300.0 + 20.0 * step as f32)]);
        }
        // Still holding the button: rubber-banding would show here.
        let pulled = first_page_top(&h);
        h.frames(1, vec![button(500.0, false)]);
        assert!(
            (pulled - resting).abs() < 0.5,
            "page top {resting} -> {pulled}"
        );
    }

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

    /// 200 wide, short pages, so several fill the viewport at fit width;
    /// records every page rendered.
    #[derive(Clone, Default)]
    struct WideEngine(Arc<std::sync::Mutex<Vec<usize>>>);

    impl WideEngine {
        fn rendered(&self) -> Vec<usize> {
            self.0.lock().unwrap().clone()
        }
    }

    impl PdfEngine for WideEngine {
        fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
            Ok(Box::new(self.clone()))
        }
    }

    impl Document for WideEngine {
        fn page_count(&self) -> usize {
            200
        }
        fn page_size(&self, _page: usize) -> Result<Size, EngineError> {
            Ok(Size {
                width: 1000.0,
                height: 300.0,
            })
        }
        fn render_tile(
            &self,
            page: usize,
            scale: f32,
            tile: PixelRect,
        ) -> Result<Rgba8Image, EngineError> {
            self.0.lock().unwrap().push(page);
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

    #[test]
    fn reload_keeps_page_and_spot() {
        let mut h = Harness::new();
        go_to(&mut h, 6);
        let centre = h.centre();
        // A4 now: the spot is in page points, so it stays on the page.
        let a4 = Size {
            width: 595.0,
            height: 842.0,
        };
        h.reload(Arc::new(SizedEngine(12, a4)), recompiled_key());
        h.frames(3, vec![]);
        assert_eq!(h.app.view.layout().page_count(), 12);
        assert_eq!(h.app.view.layout().page_size(0), Some(a4));
        // Fit width centres the narrower page, so only the height on the
        // page is kept exactly.
        assert_eq!(h.centre().page, centre.page);
        assert!(
            (h.centre().y - centre.y).abs() < 0.5,
            "moved from {centre:?} to {:?}",
            h.centre()
        );
    }

    #[test]
    fn reload_clamps_to_last_page() {
        let mut h = Harness::new();
        go_to(&mut h, 8);
        h.reload(Arc::new(SizedEngine::letter(4)), recompiled_key());
        h.frames(3, vec![]);
        assert_eq!(h.centre().page, 3);
    }

    #[test]
    fn reload_keeps_modes_and_sidebar() {
        let mut h = Harness::new();
        h.press(egui::Key::D, Modifiers::NONE);
        h.press(egui::Key::C, Modifiers::NONE);
        h.press(egui::Key::Equals, Modifiers::COMMAND);
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(3, vec![]);
        let before = h.app.view.state().unwrap();
        h.reload(Arc::new(SizedEngine::letter(12)), recompiled_key());
        h.frames(3, vec![]);
        assert_eq!(h.app.view.layout().page_count(), 12);
        let after = h.app.view.state().unwrap();
        assert_eq!(after.zoom, before.zoom);
        assert_eq!(after.scale, before.scale);
        assert_eq!(after.continuous, before.continuous);
        assert_eq!(after.dual, before.dual);
        assert!(h.app.sidebar.open);
    }

    #[test]
    fn reload_keeps_old_images_until_new_ones_arrive() {
        let mut h = Harness::new();
        h.until(|h| !images(h).is_empty());
        let before = images(&h);
        assert!(!before.is_empty(), "no page rendered");
        // Renders of the new version wait until the gate goes.
        let (gate, gated) = std::sync::mpsc::channel::<()>();
        let engine = GatedEngine(Arc::new(std::sync::Mutex::new(gated)));
        h.reload(Arc::new(engine), recompiled_key());
        assert_eq!(images(&h), before);
        drop(gate);
    }

    #[test]
    fn reload_drops_images_past_new_count() {
        let mut h = Harness::new();
        go_to(&mut h, 8);
        h.until(|h| h.app.textures.keys().any(|&page| page >= 4));
        assert!(h.app.textures.keys().any(|&page| page >= 4));
        h.reload(Arc::new(SizedEngine::letter(4)), recompiled_key());
        assert!(
            h.app.textures.keys().all(|&page| page < 4),
            "textures: {:?}",
            h.app.textures.keys()
        );
    }

    #[test]
    fn reload_saves_under_new_key() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let mut h =
            Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
        h.frames(150, vec![]);
        assert!(store.load(test_key()).1.is_some(), "not saved before");
        let frame = h.app.window_frame();

        h.reload(Arc::new(SizedEngine::letter(12)), recompiled_key());
        h.press(egui::Key::PageDown, Modifiers::NONE);
        h.frames(150, vec![]);
        // The move and the save are made on the store's thread.
        store.flush();
        let state_file = |key: DocKey| dir.path().join("docs").join(format!("{}.toml", key.hex()));
        assert!(
            state_file(recompiled_key()).exists(),
            "not saved under the new key"
        );
        assert!(!state_file(test_key()).exists(), "old state left behind");
        let (_, saved) = store.load(recompiled_key());
        assert_eq!(saved.map(|state| state.view), h.app.view.state());
        assert_eq!(store.load(recompiled_key()).1.unwrap().frame, frame);
    }

    #[test]
    fn a_minimized_window_comes_forward_in_the_logic_pass_without_a_ui_pass() {
        let activation = crate::instance::Activation::default();
        let mut h = Harness::build(|app| app.with_activation(activation.clone()));
        h.frames(1, vec![]);
        activation.request(None);
        // While minimized, eframe runs only the logic pass.
        let ctx = h.ctx.clone();
        let output = ctx.run_logic(&RawInput::default(), |ctx| h.app.logic_pass(ctx));
        let commands = output
            .viewport_commands
            .get(&egui::ViewportId::ROOT)
            .cloned()
            .unwrap_or_default();
        assert!(commands.contains(&egui::ViewportCommand::Minimized(false)));
        assert!(commands.contains(&egui::ViewportCommand::Focus));
        assert!(activation.take().is_none(), "left set");
    }

    #[test]
    fn activation_raises_window() {
        let activation = crate::instance::Activation::default();
        let mut h = Harness::build(|app| app.with_activation(activation.clone()));
        h.frames(1, vec![]);
        assert!(!h.commands.contains(&egui::ViewportCommand::Focus));
        activation.request(None);
        h.frames(1, vec![]);
        assert!(
            h.commands
                .contains(&egui::ViewportCommand::Minimized(false))
        );
        assert!(h.commands.contains(&egui::ViewportCommand::Focus));
        assert!(
            h.commands
                .contains(&egui::ViewportCommand::RequestUserAttention(
                    egui::UserAttentionType::Informational
                ))
        );
        assert!(activation.take().is_none(), "left set");
    }

    /// A version cut short mid-write must not cost the reader their place.
    #[test]
    fn reload_after_short_version_returns_to_place() {
        let mut h = Harness::new();
        go_to(&mut h, 8);
        let centre = h.centre();
        h.reload(Arc::new(SizedEngine::letter(4)), recompiled_key());
        h.frames(3, vec![]);
        assert_eq!(h.centre().page, 3);
        h.reload(Arc::new(SizedEngine::letter(10)), test_key());
        h.frames(3, vec![]);
        assert_eq!(h.centre().page, centre.page);
        assert!((h.centre().y - centre.y).abs() < 0.5, "{:?}", h.centre());
    }

    #[test]
    fn moving_after_short_version_keeps_new_place() {
        let mut h = Harness::new();
        go_to(&mut h, 8);
        h.reload(Arc::new(SizedEngine::letter(4)), recompiled_key());
        h.press(egui::Key::PageUp, Modifiers::NONE);
        h.press(egui::Key::PageUp, Modifiers::NONE);
        h.frames(3, vec![]);
        let moved = h.centre().page;
        assert!(moved < 3);
        h.reload(Arc::new(SizedEngine::letter(10)), test_key());
        h.frames(3, vec![]);
        assert_eq!(h.centre().page, moved);
    }

    /// Pages whose renders always fail.
    struct FailingEngine(usize);

    impl PdfEngine for FailingEngine {
        fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
            Ok(Box::new(FailingEngine(self.0)))
        }
    }

    impl Document for FailingEngine {
        fn page_count(&self) -> usize {
            self.0
        }
        fn page_size(&self, page: usize) -> Result<Size, EngineError> {
            BlankDocument.page_size(page)
        }
        fn render_tile(&self, _: usize, _: f32, _: PixelRect) -> Result<Rgba8Image, EngineError> {
            Err(EngineError::Render("broken".into()))
        }
    }

    #[test]
    fn failed_render_drops_old_image() {
        let mut h = Harness::new();
        h.until(|h| h.app.textures.contains_key(&0));
        h.reload(Arc::new(FailingEngine(10)), recompiled_key());
        h.until(|h| !h.app.textures.contains_key(&0));
        assert!(!h.app.textures.contains_key(&0), "old image of page 1 kept");
    }

    /// Where the last frame painted `text`, if it did.
    fn text_rect(h: &Harness, text: &str) -> Option<Rect> {
        fn find(shape: &egui::Shape, text: &str) -> Option<Rect> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    Some(shape.visual_bounding_rect())
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, text)),
                _ => None,
            }
        }
        h.shapes.iter().find_map(|c| find(&c.shape, text))
    }

    /// The first page's rectangle on screen.
    fn first_page_rect(h: &Harness) -> Rect {
        let r = h.app.view.layout().page_rect(0).unwrap();
        let scroll = h.app.last_scroll.expect("no pages drawn");
        let min = scroll.inner.min - scroll.offset + vec2(r.x, r.y);
        Rect::from_min_size(min, vec2(r.width, r.height))
    }

    #[test]
    fn a_failed_page_says_so_in_its_middle() {
        let mut h = Harness::build_with(Arc::new(FailingEngine(10)), |app| app);
        h.until(|h| h.app.tracker.failed(0));
        h.frames(2, vec![]);
        let label = text_rect(&h, crate::image::FAILED_PAGE)
            .expect("no failure label on a page whose render failed");
        let page = first_page_rect(&h);
        assert!(
            (label.center() - page.center()).length() < 2.0,
            "label {label:?} not in the middle of page {page:?}"
        );
    }

    #[test]
    fn a_failed_page_keeps_its_thumbnail_with_the_label_at_its_foot() {
        let mut h = Harness::build_with(Arc::new(FailingEngine(10)), |app| {
            let thumbnailer = Thumbnailer::start(
                Arc::new(BlankEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_thumbnails(thumbnailer)
        });
        h.until(|h| h.app.tracker.failed(0) && h.app.thumbnail(0).is_some());
        h.frames(2, vec![]);
        let page = first_page_rect(&h);
        let thumbnail = h.app.thumbnail(0).unwrap().texture.id();
        assert!(drawn_textures(&h, Some(page)).contains(&thumbnail));
        let label = text_rect(&h, crate::image::FAILED_PAGE).expect("no failure label");
        assert!(
            page.contains_rect(label),
            "label {label:?} outside {page:?}"
        );
        assert!(
            label.center().y > page.center().y + page.height() / 4.0,
            "label {label:?} not at the foot of {page:?}"
        );
    }

    /// A page narrower than the label would only show a cut-off label: it
    /// is greyed alone.
    #[test]
    fn a_narrow_failed_page_is_greyed_without_a_label() {
        let mut h = Harness::build_with(Arc::new(FailingEngine(10)), |app| app);
        h.size = vec2(160.0, 200.0);
        h.frames(10, vec![]);
        h.until(|h| h.app.tracker.failed(0));
        h.frames(2, vec![]);
        let page = first_page_rect(&h);
        assert!(page.width() < 150.0, "page {page:?} not narrow");
        let greyed = h.shapes.iter().any(|clipped| {
            matches!(&clipped.shape, egui::Shape::Rect(r)
                if r.fill == crate::image::FAILED_PAGE_SHADE
                    && (r.rect.min - page.min).length() < 1.0
                    && (r.rect.max - page.max).length() < 1.0)
        });
        assert!(greyed, "page {page:?} not greyed");
        assert!(text_rect(&h, crate::image::FAILED_PAGE).is_none());
    }

    #[test]
    fn a_loading_page_has_no_failure_label() {
        let (gate, gate_rx) = std::sync::mpsc::channel::<()>();
        let engine = Arc::new(GatedEngine(Arc::new(std::sync::Mutex::new(gate_rx))));
        let mut h = Harness::build_with(engine, |app| app);
        h.frames(3, vec![]);
        assert!(!h.app.textures.contains_key(&0), "page 1 rendered already");
        assert!(painted(&h, first_page_rect(&h)), "page 1 not drawn");
        assert!(text_rect(&h, crate::image::FAILED_PAGE).is_none());
        drop(gate);
    }

    #[test]
    fn the_pagelet_labels_a_failed_page() {
        let mut h = sidebar_on(Arc::new(FailingEngine(10)));
        open_pagelet(&mut h, 2);
        h.until(|h| h.app.tracker.failed(2));
        // Past the pagelet's fade in.
        h.frames(FADE_FRAMES * 4, vec![]);
        let pagelet = h.app.pagelet_page_rect().expect("no pagelet");
        let labelled = h.shapes.iter().any(|clipped| {
            matches!(&clipped.shape, egui::Shape::Text(t) if t.galley.text() == crate::image::FAILED_PAGE)
                && (clipped.shape.visual_bounding_rect().center() - pagelet.center()).length() < 2.0
        });
        assert!(labelled, "no failure label in the pagelet at {pagelet:?}");
    }

    #[test]
    fn a_rendered_page_has_no_failure_label() {
        let mut h = Harness::new();
        h.until(|h| h.app.textures.contains_key(&0));
        h.frames(2, vec![]);
        assert!(text_rect(&h, crate::image::FAILED_PAGE).is_none());
    }

    #[test]
    fn old_images_outside_window_are_dropped() {
        let mut h = Harness::build_with(Arc::new(BlankEngine30), |app| app);
        h.until(|h| h.app.textures.contains_key(&0));
        // The new version's renders fail, so nothing replaces the old images.
        h.reload(Arc::new(FailingEngine(30)), recompiled_key());
        go_to(&mut h, 25);
        h.frames(3, vec![]);
        assert!(
            !h.app.textures.contains_key(&0),
            "textures: {:?}",
            h.app.textures.keys()
        );
    }

    #[test]
    fn failed_thumbnail_drops_old_one() {
        let mut h = Harness::build(|app| {
            let thumbnailer = Thumbnailer::start(
                Arc::new(BlankEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_thumbnails(thumbnailer)
        });
        let has_thumbnail =
            |h: &Harness| h.app.thumbnails.as_ref().unwrap().textures.contains_key(&0);
        h.until(has_thumbnail);
        assert!(has_thumbnail(&h));
        h.reload(Arc::new(FailingEngine(10)), recompiled_key());
        h.until(|h| !has_thumbnail(h));
        assert!(!has_thumbnail(&h), "old thumbnail of page 1 kept");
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

    /// Thirty Letter pages, 30 ms each: enough pages for a window and slow
    /// enough that the reader keeps one.
    struct SlowEngine30;

    impl PdfEngine for SlowEngine30 {
        fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
            Ok(Box::new(SlowEngine30))
        }
    }

    impl Document for SlowEngine30 {
        fn page_count(&self) -> usize {
            30
        }
        fn page_size(&self, page: usize) -> Result<Size, EngineError> {
            BlankDocument30.page_size(page)
        }
        fn render_tile(
            &self,
            page: usize,
            scale: f32,
            tile: PixelRect,
        ) -> Result<Rgba8Image, EngineError> {
            std::thread::sleep(std::time::Duration::from_millis(30));
            BlankDocument30.render_tile(page, scale, tile)
        }
    }

    /// The same recorder, taking 30 ms a page: a document slow enough to keep
    /// a window of renders for.
    #[derive(Clone, Default)]
    struct SlowRecordingEngine(RecordingEngine);

    impl PdfEngine for SlowRecordingEngine {
        fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
            Ok(Box::new(self.clone()))
        }
    }

    impl Document for SlowRecordingEngine {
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
            std::thread::sleep(std::time::Duration::from_millis(30));
            self.0.0.lock().unwrap().push((page, scale));
            BlankDocument.render_tile(page, scale, tile)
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

    #[test]
    fn sidebar_shows_a_thumbnail_per_visible_page() {
        let h = with_sidebar(RecordingEngine::default());
        let drawn = h.app.sidebar_view.drawn();
        assert!(drawn.len() >= 2, "{drawn:?}");
        let pages = drawn_pages(&h);
        assert_eq!(pages, (0..pages.len()).collect::<Vec<_>>());
        let width = h.app.sidebar_view.thumb_width();
        assert!(
            (width - (h.app.sidebar.width - 2.0 * noido_core::COLUMN_MARGIN)).abs() < 2.0,
            "{width} in a sidebar {} wide",
            h.app.sidebar.width
        );
        for (_, rect) in drawn {
            assert!((rect.width() - width).abs() < 0.5, "{rect:?}");
            assert!((rect.height() / rect.width() - 792.0 / 612.0).abs() < 0.01);
            assert!(rect.max.x <= h.app.sidebar.width);
        }
    }

    #[test]
    fn sidebar_shows_pages_not_spreads_in_dual_mode() {
        let mut h = with_sidebar(RecordingEngine::default());
        let sizes = |h: &Harness| -> Vec<Vec2> {
            h.app
                .sidebar_view
                .drawn()
                .iter()
                .map(|(_, r)| r.size())
                .collect()
        };
        let before = sizes(&h);
        h.press(egui::Key::D, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.view.dual());
        // The sidebar may have scrolled to the new centre page.
        let pages = drawn_pages(&h);
        assert!(pages.windows(2).all(|w| w[1] == w[0] + 1), "{pages:?}");
        assert!(
            sizes(&h)
                .iter()
                .all(|size| (*size - before[0]).length() < 0.01),
            "{:?} vs {before:?}",
            sizes(&h)
        );
    }

    /// The pages drawn last frame and the sidebar's margin around them, of
    /// the 10 pages.
    fn drawn_with_margin(h: &Harness) -> std::collections::BTreeSet<usize> {
        let drawn = drawn_pages(h);
        let (first, last) = (drawn[0], *drawn.last().unwrap());
        (first.saturating_sub(2)..(last + 3).min(10)).collect()
    }

    #[test]
    fn sidebar_requests_visible_pages_and_a_margin_at_its_width() {
        let engine = RecordingEngine::default();
        let mut h = with_sidebar(engine.clone());
        let wanted = drawn_with_margin(&h);
        assert!(wanted.len() > drawn_pages(&h).len(), "{wanted:?}");
        h.until(|_| engine.pages() == wanted);
        assert_eq!(engine.pages(), wanted);
        let scale = h.app.sidebar_view.thumb_width() / 612.0;
        for (page, recorded) in engine.recorded() {
            assert!(
                (recorded / scale - 1.0).abs() < 0.01,
                "page {page}: {recorded} vs {scale}"
            );
        }
    }

    #[test]
    fn widening_sidebar_requests_larger_scale() {
        let engine = RecordingEngine::default();
        let mut h = with_sidebar(engine.clone());
        h.until(|_| !engine.recorded().is_empty());
        let (width, scale) = (h.app.sidebar.width, engine.recorded()[0].1);
        h.drag(pos2(width - 1.0, 500.0), vec2(100.0, 0.0));
        h.frames(2, vec![]);
        assert!(
            h.app.sidebar.width > width + 50.0,
            "{}",
            h.app.sidebar.width
        );
        h.until(|_| engine.recorded().iter().any(|&(_, s)| s > scale * 1.2));
        assert!(engine.recorded().iter().any(|&(_, s)| s > scale * 1.2));
    }

    #[test]
    fn sidebar_rerequests_on_pixels_per_point_change() {
        let engine = RecordingEngine::default();
        let mut h = with_sidebar(engine.clone());
        h.until(|_| !engine.recorded().is_empty());
        h.ctx.set_pixels_per_point(2.0);
        h.frames(2, vec![]);
        // The window is narrower in points now, so the sidebar may be too.
        let scale = h.app.sidebar_view.thumb_width() * 2.0 / 612.0;
        let sharp = |s: f32| (s / scale - 1.0).abs() < 0.01;
        h.until(|_| engine.recorded().iter().any(|&(_, s)| sharp(s)));
        assert!(
            engine.recorded().iter().any(|&(_, s)| sharp(s)),
            "{:?} vs {scale}",
            engine.recorded()
        );
    }

    #[test]
    fn sidebar_drops_sharp_images_scrolled_out() {
        let engine = RecordingEngine::default();
        let mut h = with_sidebar(engine.clone());
        h.until(|h| h.app.sidebar_view.sharp_pages().contains(&0));
        wheel_sidebar(&mut h, -10_000.0);
        let drawn = drawn_pages(&h);
        assert!(drawn.contains(&9), "{drawn:?}");
        let kept = drawn_with_margin(&h);
        let sharp = h.app.sidebar_view.sharp_pages();
        assert!(!sharp.contains(&0), "{sharp:?}");
        assert!(sharp.iter().all(|page| kept.contains(page)), "{sharp:?}");
    }

    /// Presses `key` `times` times, each once the sidebar's renders have
    /// come in; the current page's thumbnail is drawn at once, and sharp.
    fn page_with_sidebar(h: &mut Harness, key: egui::Key, times: usize) {
        h.frames(1, vec![Event::PointerMoved(pos2(600.0, 500.0))]);
        let settled = |h: &Harness| {
            let sharp = h.app.sidebar_view.sharp_pages();
            drawn_with_margin(h).iter().all(|page| sharp.contains(page))
        };
        for _ in 0..times {
            h.until(settled);
            assert!(
                settled(h),
                "drawn {:?}, sharp {:?}",
                drawn_pages(h),
                h.app.sidebar_view.sharp_pages()
            );
            h.press(key, Modifiers::NONE);
            let current = h.app.current_page().unwrap();
            let sharp = h.app.sidebar_view.sharp_pages();
            assert!(
                drawn_pages(h).contains(&current) && sharp.contains(&current),
                "page {current} drawn {:?}, sharp {sharp:?}",
                drawn_pages(h)
            );
        }
    }

    #[test]
    fn sidebar_thumbnails_are_sharp_when_paging_into_view() {
        let mut h = with_sidebar(RecordingEngine::default());
        page_with_sidebar(&mut h, egui::Key::PageDown, 9);
        assert_eq!(h.app.current_page(), Some(9));
        page_with_sidebar(&mut h, egui::Key::PageUp, 9);
        assert_eq!(h.app.current_page(), Some(0));
    }

    #[test]
    fn sidebar_thumbnails_are_sharp_when_paging_into_view_in_dual_mode() {
        let mut h = with_sidebar(RecordingEngine::default());
        // Paged: a PageDown is a spread. In this small window a continuous
        // one scrolls past several, beyond any margin.
        h.press(egui::Key::C, Modifiers::NONE);
        h.press(egui::Key::D, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.view.dual());
        page_with_sidebar(&mut h, egui::Key::PageDown, 5);
        assert_eq!(
            h.app.view.layout().spread_of(9),
            h.app.view.current_spread().unwrap()
        );
        page_with_sidebar(&mut h, egui::Key::PageUp, 5);
        assert_eq!(h.app.view.current_spread(), Some(0));
    }

    /// A margin page's render arrives out of view: when it comes into view
    /// it is already there, with nothing to fade from.
    #[test]
    fn sidebar_margin_render_does_not_fade() {
        let mut h = Harness::build(|app| {
            let thumbnailer = Thumbnailer::start(
                Arc::new(UnopenableEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            let sidebar = Renderer::start_background(
                Arc::new(BlankEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_thumbnails(thumbnailer)
                .with_sidebar_renderer(sidebar)
        });
        let lowres = blank_texture(&h.ctx, "lowres");
        let textures = &mut h.app.thumbnails.as_mut().unwrap().textures;
        for page in 0..10 {
            textures.insert(page, lowres.clone());
        }
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        let margin = *drawn_pages(&h).last().unwrap() + 1;
        h.until(|h| h.app.sidebar_view.sharp_pages().contains(&margin));
        assert!(h.app.sidebar_view.sharp_pages().contains(&margin));
        assert!(!h.app.sidebar_view.fading(margin));
    }

    #[test]
    fn closing_sidebar_drops_sharp_images() {
        let mut h = with_sidebar(RecordingEngine::default());
        h.until(|h| !h.app.sidebar_view.sharp_pages().is_empty());
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(5, vec![]);
        assert!(h.app.sidebar_view.sharp_pages().is_empty());
        assert!(h.app.sidebar_view.drawn().is_empty());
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

    #[test]
    fn sharp_thumbnails_survive_other_tabs() {
        for away in [SidebarTab::Outline, SidebarTab::Results] {
            let engine = RecordingEngine::default();
            let mut h = with_sidebar(engine.clone());
            let sharp = sharp_settled(&mut h);
            let renders = engine.recorded().len();
            click_tab(&mut h, away);
            h.frames(5, vec![]);
            assert_eq!(h.app.sidebar_view.sharp_pages(), sharp, "{away:?}");
            click_tab(&mut h, SidebarTab::Thumbnails);
            // At once: sharp, and not asked for again.
            assert_eq!(h.app.sidebar_view.sharp_pages(), sharp, "{away:?}");
            assert!(!h.app.sidebar_view.drawn().is_empty());
            h.frames(5, vec![]);
            std::thread::sleep(std::time::Duration::from_millis(50));
            h.frames(2, vec![]);
            assert_eq!(engine.recorded().len(), renders, "{away:?}: rendered again");
        }
    }

    #[test]
    fn no_new_sharp_renders_off_the_thumbnails_tab() {
        let engine = RecordingEngine::default();
        let mut h = with_sidebar(engine.clone());
        let sharp = sharp_settled(&mut h);
        let renders = engine.recorded().len();
        click_tab(&mut h, SidebarTab::Outline);
        go_to(&mut h, 9);
        h.frames(10, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(50));
        h.frames(2, vec![]);
        assert_eq!(engine.recorded().len(), renders, "asked for new renders");
        assert_eq!(h.app.sidebar_view.sharp_pages(), sharp);
    }

    /// The thumbnails follow the page again on coming back, shedding the
    /// images out of range.
    #[test]
    fn thumbnails_follow_and_shed_on_coming_back_from_far() {
        let engine = RecordingEngine::default();
        let mut h = with_sidebar(engine.clone());
        let sharp = sharp_settled(&mut h);
        assert!(sharp.contains(&0), "{sharp:?}");
        click_tab(&mut h, SidebarTab::Outline);
        go_to(&mut h, 9);
        h.frames(3, vec![]);
        // Still there off the tab, so shedding them is something.
        assert!(h.app.sidebar_view.sharp_pages().contains(&0));
        click_tab(&mut h, SidebarTab::Thumbnails);
        let drawn = drawn_pages(&h);
        assert!(drawn.contains(&9), "{drawn:?}");
        let kept = drawn_with_margin(&h);
        let now = h.app.sidebar_view.sharp_pages();
        assert!(!now.contains(&0), "{now:?}");
        assert!(now.iter().all(|page| kept.contains(page)), "{now:?}");
        h.until(|h| h.app.sidebar_view.sharp_pages().contains(&9));
        assert!(h.app.sidebar_view.sharp_pages().contains(&9));
    }

    /// Closing the sidebar from another tab frees the sharp images and the
    /// renderer's keep range, though the thumbnails count as not shown.
    #[test]
    fn closing_from_other_tabs_frees_sharp_images() {
        for away in [SidebarTab::Outline, SidebarTab::Results] {
            let mut h = with_sidebar(RecordingEngine::default());
            sharp_settled(&mut h);
            click_tab(&mut h, away);
            h.frames(3, vec![]);
            assert!(!h.app.sidebar_view.sharp_pages().is_empty(), "{away:?}");
            h.press(egui::Key::F9, Modifiers::NONE);
            h.frames(5, vec![]);
            assert!(!h.app.sidebar.open);
            assert!(h.app.sidebar_view.sharp_pages().is_empty(), "{away:?}");
            assert_eq!(h.app.sidebar_view.kept_pages(), 0..0, "{away:?}");
            assert_eq!(h.app.sidebar_view.renderer_keep(), 0..0, "{away:?}");
            // Opened again, and back on the thumbnails, they are asked
            // for afresh.
            h.press(egui::Key::F9, Modifiers::NONE);
            click_tab(&mut h, SidebarTab::Thumbnails);
            h.until(|h| !h.app.sidebar_view.sharp_pages().is_empty());
            assert!(!h.app.sidebar_view.sharp_pages().is_empty(), "{away:?}");
        }
    }

    /// A sidebar over low-res thumbnails whose sharp renders wait for the
    /// returned gate to drop.
    fn gated_over_lowres() -> (std::sync::mpsc::Sender<()>, Harness) {
        let (gate, waiting) = std::sync::mpsc::channel::<()>();
        let engine = Arc::new(GatedEngine(Arc::new(std::sync::Mutex::new(waiting))));
        let mut h = Harness::build(|app| {
            let thumbnailer = Thumbnailer::start(
                Arc::new(UnopenableEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            let sidebar = Renderer::start_background(
                engine,
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_thumbnails(thumbnailer)
                .with_sidebar_renderer(sidebar)
        });
        let lowres = blank_texture(&h.ctx, "lowres");
        let textures = &mut h.app.thumbnails.as_mut().unwrap().textures;
        for page in 0..10 {
            textures.insert(page, lowres.clone());
        }
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        (gate, h)
    }

    /// Renders landing while another tab shows are simply there on coming
    /// back: no fade from the low-res thumbnail, which is not drawn.
    #[test]
    fn renders_landing_off_the_tab_show_without_a_fade() {
        let (gate, mut h) = gated_over_lowres();
        let kept: Vec<usize> = h.app.sidebar_view.kept_pages().collect();
        assert!(!kept.is_empty());
        assert!(h.app.sidebar_view.sharp_pages().is_empty());
        click_tab(&mut h, SidebarTab::Outline);
        drop(gate);
        // A fade is short: looked for on every frame they land in.
        let faded = std::cell::Cell::new(false);
        h.until(|h| {
            let fading = kept.iter().any(|&page| h.app.sidebar_view.fading(page));
            faded.set(faded.get() || fading);
            h.app.sidebar_view.sharp_pages() == kept
        });
        assert_eq!(h.app.sidebar_view.sharp_pages(), kept);
        assert!(!faded.get(), "faded in off the tab");
        click_tab(&mut h, SidebarTab::Thumbnails);
        assert!(kept.iter().all(|&page| !h.app.sidebar_view.fading(page)));
        let (_, first) = h.app.sidebar_view.drawn()[0];
        let drawn = drawn_textures(&h, Some(first));
        assert_eq!(drawn.len(), 1, "{drawn:?}");
    }

    /// Closed from another tab before any render landed, the sidebar still
    /// lets go of the pages asked for: none lands while it is closed.
    #[test]
    fn closing_with_renders_in_flight_lets_them_go() {
        let (gate, mut h) = gated_over_lowres();
        click_tab(&mut h, SidebarTab::Results);
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(3, vec![]);
        assert_eq!(h.app.sidebar_view.kept_pages(), 0..0);
        assert_eq!(h.app.sidebar_view.renderer_keep(), 0..0);
        drop(gate);
        std::thread::sleep(std::time::Duration::from_millis(50));
        h.frames(3, vec![]);
        assert!(h.app.sidebar_view.sharp_pages().is_empty());
    }

    /// Scrolled away by the reader, the thumbnails follow the current page
    /// again on coming back from another tab.
    #[test]
    fn thumbnails_follow_on_coming_back_after_scrolling_away() {
        let mut h = with_sidebar(RecordingEngine::default());
        sharp_settled(&mut h);
        wheel_sidebar(&mut h, -10_000.0);
        assert!(!drawn_pages(&h).contains(&0));
        click_tab(&mut h, SidebarTab::Outline);
        click_tab(&mut h, SidebarTab::Thumbnails);
        let drawn = drawn_pages(&h);
        assert!(drawn.contains(&0), "{drawn:?}");
    }

    /// The same on closing and reopening the sidebar.
    #[test]
    fn thumbnails_follow_on_reopening_after_scrolling_away() {
        let mut h = with_sidebar(RecordingEngine::default());
        sharp_settled(&mut h);
        wheel_sidebar(&mut h, -10_000.0);
        assert!(!drawn_pages(&h).contains(&0));
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        let drawn = drawn_pages(&h);
        assert!(drawn.contains(&0), "{drawn:?}");
    }

    fn sepia() -> Color32 {
        let [r, g, b] = noido_core::Paper::Sepia.rgb();
        Color32::from_rgb(r, g, b)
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

    #[test]
    fn the_harness_uses_the_fixed_theme() {
        let h = Harness::new();
        assert_eq!(
            h.ctx.global_style().visuals.panel_fill,
            Color32::from_rgb(0x22, 0x22, 0x26)
        );
        assert_eq!(
            h.theme().palette(egui::Theme::Dark).selection,
            h.ctx.global_style().visuals.selection.bg_fill
        );
    }

    #[test]
    fn title_bar_uses_theme_colours() {
        let mut h = Harness::new();
        h.app.name = "test.pdf".into();
        h.frames(1, vec![]);
        let palette = h.theme().palette(egui::Theme::Dark);
        let status = titlebar::status_text(
            &h.app.links.numbers,
            h.app.current_page().unwrap_or(0),
            h.app.view.layout().page_count(),
            h.app.view.scale(),
        );
        assert_eq!(h.text_color("test.pdf"), Some(palette.title_text));
        assert_eq!(h.text_color(&status), Some(palette.muted));
        assert!(!filled_with(&h, palette.title_bar).is_empty());
    }

    /// The bar AppKit makes for a unified toolbar: 52 pt, the window
    /// buttons centred in it and ending 73 pt in; the first control
    /// keeps a 15 pt gap after them, and the menu mirrors them on the
    /// right.
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_title_bar_is_appkits_unified_bar() {
        let h = Harness::new();
        let toggle = h.app.bar.sidebar;
        assert_eq!(toggle.left(), 88.0, "{toggle:?}");
        assert_eq!(toggle.center().y, 26.0, "{toggle:?}");
        assert_eq!(h.app.bar.search.center().y, 26.0, "{:?}", h.app.bar.search);
        let pages = h.app.last_scroll.unwrap().inner;
        assert!(pages.top() >= 52.0, "{pages:?}");
        // The menu's glyph, 8 pt inside its button, as far from the right
        // edge as the window buttons are from the left.
        let menu = h.app.bar.menu;
        assert_eq!(h.size.x - (menu.right() - 8.0), 19.0, "{menu:?}");
        assert_eq!(menu.center().y, 26.0, "{menu:?}");
    }

    /// In fullscreen there are no window buttons: the first control's
    /// glyph is as far from the left edge as the menu's from the right.
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_fullscreen_title_bar_keeps_its_sides() {
        let mut h = Harness::new();
        h.fullscreen = true;
        h.frames(2, vec![]);
        let toggle = h.app.bar.sidebar;
        assert_eq!(toggle.left() + 8.0, 19.0, "{toggle:?}");
        let menu = h.app.bar.menu;
        assert_eq!(h.size.x - (menu.right() - 8.0), 19.0, "{menu:?}");
    }

    #[test]
    fn the_menu_scrolls_when_the_window_is_short() {
        let mut h = Harness::new();
        h.size = vec2(900.0, 600.0);
        h.frames(2, vec![]);
        h.click(h.app.bar.menu.center());
        h.frames(30, vec![]);
        // The menu stops at the window's edge instead of running past it...
        let first = h.text_rect("Open…").expect("the menu opens");
        // ...and starts below the button that opened it, not over the
        // title bar.
        let menu = h.app.bar.menu;
        assert!(
            first.top() > menu.bottom(),
            "{first:?} is not below the menu button at {menu:?}"
        );
        let last = h.text_rect("Dual page").expect("the menu fills the window");
        assert!(last.bottom() <= 600.0, "{last:?} is inside the window");
        assert!(
            h.text_rect("Quit").is_none(),
            "Quit is past the room the window has"
        );
        // ...and the rest is a wheel away.
        let over = egui::pos2(first.center().x, first.center().y + 80.0);
        h.frames(1, vec![Event::PointerMoved(over)]);
        for _ in 0..12 {
            h.frames(
                2,
                vec![wheel(
                    egui::MouseWheelUnit::Line,
                    -3.0,
                    egui::MouseWheelSource::Wheel,
                )],
            );
        }
        let quit = h.text_rect("Quit").expect("the menu scrolls to Quit");
        assert!(quit.bottom() <= 600.0, "{quit:?} is inside the window");
    }

    /// The app's smallest window, where the menu is taller than the whole
    /// window: it must still hang below its button, never over the bar.
    #[test]
    fn the_menu_stays_below_its_button_in_the_shortest_window() {
        let mut h = Harness::new();
        h.size = vec2(480.0, 300.0);
        h.frames(2, vec![]);
        h.click(h.app.bar.menu.center());
        h.frames(30, vec![]);
        let first = h.text_rect("Open…").expect("the menu opens");
        let menu = h.app.bar.menu;
        assert!(
            first.top() > menu.bottom(),
            "{first:?} is not below the menu button at {menu:?}"
        );
        assert!(
            h.text_rect("Quit").is_none(),
            "Quit is past the room the window has"
        );
    }

    #[test]
    fn the_menu_may_use_the_whole_window() {
        let mut h = Harness::new();
        h.size = vec2(900.0, 1400.0);
        h.frames(2, vec![]);
        h.click(h.app.bar.menu.center());
        h.frames(30, vec![]);
        let quit = h
            .text_rect("Quit")
            .expect("a tall window shows the whole menu");
        assert!(quit.bottom() <= 1400.0, "{quit:?} is inside the window");
    }

    #[test]
    fn wheeling_the_menu_does_not_turn_the_page() {
        let mut h = fitted_paged();
        open_menu(&mut h);
        let first = h.text_rect("Open…").expect("the menu opens");
        let over = egui::pos2(first.center().x, first.center().y + 80.0);
        h.frames(1, vec![Event::PointerMoved(over)]);
        let page = h.app.current_page();
        for _ in 0..12 {
            h.frames(
                2,
                vec![wheel(
                    egui::MouseWheelUnit::Line,
                    -3.0,
                    egui::MouseWheelSource::Wheel,
                )],
            );
        }
        assert_eq!(h.app.current_page(), page, "the wheel turned the page");
        assert!(
            h.text_rect("Quit").is_some(),
            "the wheel did not reach the menu"
        );
    }

    #[test]
    fn menu_uses_the_menu_fill_and_hover() {
        let mut h = Harness::new();
        let palette = h.theme().palette(egui::Theme::Dark);
        h.click(h.app.bar.menu.center());
        h.frames(30, vec![]);
        assert!(!filled_deep(&h, palette.menu_fill).is_empty());
        // An entry near the top: a long menu is taller than the window and
        // the rest is a wheel away.
        let entry = h.text_rect("Fit width").expect("the menu's first entries");
        h.frames(30, vec![Event::PointerMoved(entry.center())]);
        assert!(!filled_deep(&h, palette.menu_hover).is_empty());
    }

    #[test]
    fn settings_uses_the_dialog_fill() {
        let mut h = Harness::new();
        let palette = h.theme().palette(egui::Theme::Dark);
        let ctx = h.ctx.clone();
        h.app.apply(&ctx, None, Action::OpenSettings);
        h.frames(30, vec![]);
        let dialog = egui::CornerRadius::same(18);
        assert!(
            filled_rects_deep(&h, palette.dialog_fill)
                .iter()
                .any(|r| r.corner_radius == dialog),
            "settings frame not at the dialog radius"
        );
    }

    #[test]
    fn info_uses_the_dialog_fill() {
        let mut h = with_info_source(b"Info Title");
        show_info(&mut h);
        h.frames(30, vec![]);
        let palette = h.theme().palette(egui::Theme::Dark);
        let dialog = egui::CornerRadius::same(18);
        assert!(
            filled_rects_deep(&h, palette.dialog_fill)
                .iter()
                .any(|r| r.corner_radius == dialog),
            "info frame not at the dialog radius"
        );
    }

    #[test]
    fn menu_labels_use_the_menu_text_colour() {
        let mut h = Harness::new();
        let palette = h.theme().palette(egui::Theme::Dark);
        h.click(h.app.bar.menu.center());
        h.frames(1, vec![]);
        assert_eq!(h.text_color("Open…"), Some(palette.menu_text));
    }

    #[test]
    fn search_field_uses_the_input_fill() {
        let h = Harness::new();
        let palette = h.theme().palette(egui::Theme::Dark);
        assert!(!filled_with(&h, palette.input).is_empty());
    }

    // macOS draws the traffic lights itself, so there is no close button.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn close_hover_uses_the_danger_colour() {
        let mut h = Harness::new();
        let palette = h.theme().palette(egui::Theme::Dark);
        h.frames(1, vec![Event::PointerMoved(h.app.bar.close.center())]);
        assert!(!filled_with(&h, palette.danger).is_empty());
    }

    #[test]
    fn a_queued_theme_requests_a_repaint() {
        let (live, tx) =
            crate::theme::Live::with_loader(|| Ok(crate::theme::Theme::preset("adwaita").unwrap()));
        let mut h = Harness::build(move |app| app.with_theme(live));
        tx.send(()).unwrap();
        h.frames(1, vec![]);
        assert_eq!(h.repaint_delay, Duration::ZERO);
    }

    #[test]
    fn changing_the_theme_repaints_without_restarting() {
        let mut h = Harness::new();
        let dark = h.theme().palette(egui::Theme::Dark).title_text;
        h.ctx.set_theme(egui::ThemePreference::Light);
        h.frames(1, vec![]);
        let light = h.theme().palette(egui::Theme::Light).title_text;
        assert_ne!(dark, light);
        h.app.name = "test.pdf".into();
        h.frames(1, vec![]);
        assert_eq!(h.text_color("test.pdf"), Some(light));
    }

    #[test]
    fn a_theme_change_reaches_an_open_dialog() {
        let mut h = Harness::new();
        let ctx = h.ctx.clone();
        h.app.apply(&ctx, None, Action::OpenSettings);
        h.frames(30, vec![]);
        h.ctx.set_theme(egui::ThemePreference::Light);
        h.frames(30, vec![]);
        let light = h.theme().palette(egui::Theme::Light).dialog_fill;
        let dialog = egui::CornerRadius::same(18);
        assert!(
            filled_rects_deep(&h, light)
                .iter()
                .any(|r| r.corner_radius == dialog),
            "open settings did not repaint with the light dialog"
        );
    }

    #[test]
    fn a_light_theme_sits_the_pages_on_the_desk() {
        let mut h = Harness::new();
        h.ctx.set_theme(egui::ThemePreference::Light);
        h.frames(1, vec![]);
        let desk = Color32::from_rgb(0xd2, 0xd2, 0xd3);
        assert_ne!(desk, h.ctx.global_style().visuals.panel_fill);
        let area = filled_with(&h, desk);
        assert!(
            area.iter()
                .any(|r| r.min.y >= TITLE_BAR_HEIGHT && r.width() > 200.0 && r.height() > 200.0),
            "no desk below the title bar: {area:?}"
        );
    }

    #[test]
    fn a_dark_theme_keeps_its_background_behind_the_pages() {
        let h = Harness::new();
        let area = filled_with(&h, Color32::from_rgb(0x22, 0x22, 0x26));
        assert!(
            area.iter().any(|r| r.width() > 200.0 && r.height() > 200.0),
            "no page area on the background: {area:?}"
        );
    }

    #[test]
    fn changing_the_theme_changes_the_global_style() {
        let mut h = Harness::new();
        h.ctx.set_theme(egui::ThemePreference::Light);
        h.frames(1, vec![]);
        assert_eq!(
            h.ctx.global_style().visuals.panel_fill,
            Color32::from_rgb(0xfa, 0xfa, 0xfb)
        );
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

    /// The tints of the textured meshes drawn last frame: pages and
    /// thumbnails.
    fn image_tints(h: &Harness) -> Vec<Color32> {
        h.shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    Some(mesh.vertices.iter().map(|v| v.color))
                }
                _ => None,
            })
            .flatten()
            .collect()
    }

    #[test]
    fn placeholders_are_paper_coloured() {
        let mut h = Harness::build_with(Arc::new(SlowEngine::default()), |app| {
            app.with_settings(None, on_sepia())
        });
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        let sepia = filled_with(&h, sepia());
        let thumbnails: Vec<Rect> = h.app.sidebar_view.drawn().iter().map(|d| d.1).collect();
        assert!(!thumbnails.is_empty());
        for rect in &thumbnails {
            assert!(sepia.contains(rect), "thumbnail {rect:?} not sepia");
        }
        assert!(sepia.len() > thumbnails.len(), "no sepia page");
    }

    #[test]
    fn pages_and_thumbnails_are_tinted_with_paper() {
        let mut h = Harness::build(|app| {
            // Fails to open: no low-res thumbnails arrive to replace ours.
            let thumbnailer = Thumbnailer::start(
                Arc::new(UnopenableEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_thumbnails(thumbnailer)
                .with_settings(None, on_sepia())
        });
        let lowres = blank_texture(&h.ctx, "lowres");
        h.app
            .thumbnails
            .as_mut()
            .unwrap()
            .textures
            .insert(0, lowres.clone());
        h.press(egui::Key::F9, Modifiers::NONE);
        h.until(|h| images(h).len() > 1);
        let thumbnail = h.shapes.iter().any(|clipped| {
            matches!(&clipped.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == lowres.texture.id())
        });
        assert!(thumbnail, "thumbnail not drawn");
        // Pages fading in over the thumbnail are tinted lighter until done, so
        // a tint is the paper scaled by its own alpha, premultiplied: that is
        // what every one must be, whether its fade is finished or only under
        // way. Waiting for the fades to finish made the check a matter of
        // whether a render arrived in time, and on a slow runner one did not.
        let paper = sepia();
        let of_paper = |c: u8, a: u8| (c as u32 * a as u32) as f32 / 255.0;
        for tint in image_tints(&h) {
            let [r, g, b, a] = tint.to_array();
            // Premultiplying rounds each channel on its own, so a channel is
            // the paper's within one of it.
            let off = |got: u8, want: f32| (got as f32 - want).abs() <= 1.0;
            assert!(
                off(r, of_paper(paper.r(), a))
                    && off(g, of_paper(paper.g(), a))
                    && off(b, of_paper(paper.b(), a)),
                "not the paper at {a} of it: {tint:?}"
            );
        }
    }

    #[test]
    fn choosing_paper_saves_and_shows_it() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = settings_in(dir.path());
        h.until(|h| !images(h).is_empty());
        open_settings(&mut h);
        // Until the page has faded in: its colours are dimmed before.
        h.frames(30, vec![]);
        let swatch = filled_with(&h, sepia());
        assert_eq!(swatch.len(), 1, "one sepia square: {swatch:?}");
        h.click(swatch[0].center());
        // Until the fade to it has ended.
        h.frames(30, vec![]);
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert_eq!(saved.paper, noido_core::Paper::Sepia);
        let tints = image_tints(&h);
        assert!(!tints.is_empty());
        assert!(tints.iter().all(|&tint| tint == sepia()), "{tints:?}");
    }

    #[test]
    fn hovering_paper_previews_it_without_saving() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = settings_in(dir.path());
        h.until(|h| !images(h).is_empty());
        open_settings(&mut h);
        h.frames(30, vec![]);
        let swatch = filled_with(&h, sepia())[0];
        // Until the fade to it has ended.
        h.frames(30, vec![Event::PointerMoved(swatch.center())]);
        let tints = image_tints(&h);
        assert!(!tints.is_empty());
        assert!(tints.iter().all(|&tint| tint == sepia()), "{tints:?}");
        let away = h.text_rect("Close").unwrap();
        h.frames(30, vec![Event::PointerMoved(away.center())]);
        let tints = image_tints(&h);
        assert!(
            tints.iter().all(|&tint| tint == Color32::WHITE),
            "{tints:?}"
        );
        assert_eq!(h.app.settings.paper, noido_core::Paper::White);
        assert!(!SettingsFile::at(dir.path()).path().exists(), "saved");
    }

    #[test]
    fn hover_change_on_paper_row_asks_for_a_frame() {
        let mut h = Harness::new();
        open_settings(&mut h);
        h.frames(30, vec![]);
        let sepia = filled_with(&h, sepia())[0];
        let grey = filled_with(&h, paper_colour(noido_core::Paper::Grey))[0];
        let close = h.text_rect("Close").unwrap();
        // The page is drawn before the settings page sees a move, so the
        // preview and the scrim change a frame later. egui asks for that
        // frame after any pointer input; were it not to, they would stick.
        for event in [
            Event::PointerMoved(grey.center()),
            Event::PointerMoved(close.center()),
            Event::PointerMoved(sepia.center()),
            Event::PointerGone,
        ] {
            h.frames(1, vec![event.clone()]);
            assert_eq!(h.repaint_delay, Duration::ZERO, "after {event:?}");
            h.frames(30, vec![]);
        }
        assert_eq!(h.app.paper(), noido_core::Paper::White);
    }

    #[test]
    fn paper_squares_show_every_paper_in_listed_order() {
        let mut h = Harness::new();
        open_settings(&mut h);
        h.frames(30, vec![]);
        // Every coloured square in the dialog, left to right as painted.
        let mut row: Vec<_> = noido_core::Paper::ALL
            .into_iter()
            .flat_map(|paper| {
                filled_with(&h, paper_colour(paper))
                    .into_iter()
                    .filter(|rect| rect.width() == 20.0 && rect.height() == 20.0)
                    .map(move |rect| (paper, rect.center()))
            })
            .collect();
        row.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
        // Written out, not read from `Paper::ALL`: the row is what the user
        // asked for, so a reordering should fail here rather than agree.
        let expected = [
            noido_core::Paper::White,
            noido_core::Paper::Sepia,
            noido_core::Paper::Bisque,
            noido_core::Paper::Sand,
            noido_core::Paper::Grey,
            noido_core::Paper::DarkGrey,
            noido_core::Paper::DarkerGrey,
        ];
        let order: Vec<_> = row.iter().map(|&(paper, _)| paper).collect();
        assert_eq!(order, expected, "squares in the wrong order");
        assert!(
            row.windows(2).all(|pair| pair[0].1.y == pair[1].1.y),
            "not one row: {row:?}"
        );
    }

    #[test]
    fn between_paper_squares_previews_one_of_them() {
        let mut h = Harness::new();
        open_settings(&mut h);
        h.frames(30, vec![]);
        let sepia = filled_with(&h, sepia())[0];
        let bisque = filled_with(&h, paper_colour(noido_core::Paper::Bisque))[0];
        assert!(sepia.max.x < bisque.min.x, "squares touch");
        let between = pos2((sepia.max.x + bisque.min.x) / 2.0, sepia.center().y);
        h.frames(2, vec![Event::PointerMoved(between)]);
        let preview = h.app.paper();
        assert!(
            [noido_core::Paper::Sepia, noido_core::Paper::Bisque].contains(&preview),
            "{preview:?}"
        );
    }

    #[test]
    fn paper_label_is_one_gap_from_the_first_square() {
        let mut h = Harness::new();
        open_settings(&mut h);
        h.frames(30, vec![]);
        let label = h.text_rect("Paper").unwrap();
        let white = filled_with(&h, Color32::WHITE)
            .into_iter()
            .find(|rect| rect.width() == 20.0 && rect.height() == 20.0)
            .unwrap();
        let sepia = filled_with(&h, sepia())[0];
        // One item spacing, as between the squares.
        let gap = h.ctx.global_style().spacing.item_spacing.x;
        let between_squares = sepia.min.x - white.max.x;
        assert_eq!(between_squares, gap, "between the squares");
        let after_label = white.min.x - label.max.x;
        assert!(
            (after_label - gap).abs() < 0.5,
            "{after_label} after the label, {gap} an item spacing"
        );
        // The focus ring round the first square still clears the label.
        h.press(egui::Key::Tab, Modifiers::NONE);
        h.frames(2, vec![]);
        let left = h
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(r)
                    if r.stroke.width > 0.0
                        && r.rect.contains_rect(white)
                        && r.rect.width() > white.width()
                        && r.rect.width() < 2.0 * white.width() =>
                {
                    Some(r.rect.min.x - r.stroke.width)
                }
                _ => None,
            })
            .reduce(f32::min)
            .expect("no focus ring");
        assert!(
            left > label.max.x,
            "ring at {left}, label to {}",
            label.max.x
        );
    }

    #[test]
    fn paper_fades_to_the_hovered_one() {
        let mut h = Harness::new();
        h.until(|h| !images(h).is_empty());
        open_settings(&mut h);
        h.frames(30, vec![]);
        let swatch = filled_with(&h, sepia())[0];
        // A frame to see the hover, one to start the fade.
        h.frames(3, vec![Event::PointerMoved(swatch.center())]);
        let tint = image_tints(&h)[0];
        assert!(tint != Color32::WHITE && tint != sepia(), "{tint:?}");
        h.frames(30, vec![]);
        assert_eq!(image_tints(&h)[0], sepia());
    }

    /// The dimming drawn over the whole window, if any.
    fn scrim(h: &Harness) -> Option<Color32> {
        let window = Rect::from_min_size(pos2(0.0, 0.0), h.size);
        h.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(r) if r.rect == window && r.fill.a() > 0 => Some(r.fill),
            _ => None,
        })
    }

    #[test]
    fn hovering_paper_row_clears_scrim() {
        let mut h = Harness::new();
        open_settings(&mut h);
        h.frames(30, vec![]);
        assert!(scrim(&h).is_some(), "no scrim to begin with");
        let label = h.text_rect("Paper").unwrap();
        h.frames(30, vec![Event::PointerMoved(label.center())]);
        assert_eq!(scrim(&h), None);
        let away = h.text_rect("Close").unwrap();
        h.frames(30, vec![Event::PointerMoved(away.center())]);
        assert!(scrim(&h).is_some(), "scrim not back");
    }

    #[test]
    fn focus_on_a_paper_square_clears_scrim() {
        let mut h = Harness::new();
        open_settings(&mut h);
        h.frames(30, vec![]);
        assert!(scrim(&h).is_some(), "no scrim to begin with");
        h.press(egui::Key::Tab, Modifiers::NONE);
        h.frames(30, vec![]);
        assert_eq!(scrim(&h), None, "scrim with a square focused");
        // Past the last square, onto what follows the row.
        for _ in noido_core::Paper::ALL {
            h.press(egui::Key::Tab, Modifiers::NONE);
        }
        h.frames(30, vec![]);
        assert_eq!(ringed_papers(&h), vec![], "a square still focused");
        assert!(scrim(&h).is_some(), "scrim not back");
    }

    /// Shift+Tab moves focus at the start of the next frame, and an arrow
    /// key at the end of its own: either way the squares see the change a
    /// frame after the key, in a frame with no input. The scrim still
    /// follows with no further input: egui gives each request for a frame
    /// two, for such frame-late changes.
    #[test]
    fn focus_moved_a_frame_late_still_moves_the_scrim() {
        let mut h = Harness::new();
        open_settings(&mut h);
        h.frames(30, vec![]);
        // Onto "Fit width", the first widget after the squares.
        for _ in 0..=noido_core::Paper::ALL.len() {
            h.press(egui::Key::Tab, Modifiers::NONE);
        }
        h.frames(30, vec![]);
        assert!(scrim(&h).is_some(), "no scrim with Fit width focused");
        h.press(egui::Key::Tab, Modifiers::SHIFT);
        settle(&mut h);
        assert_eq!(
            ringed_papers(&h),
            vec![noido_core::Paper::DarkerGrey],
            "not back on the last square"
        );
        assert_eq!(scrim(&h), None, "scrim with a square focused");
        // Off the row the same way: from the first square, Shift+Tab wraps
        // round to the last widget.
        for _ in 1..noido_core::Paper::ALL.len() {
            h.press(egui::Key::Tab, Modifiers::SHIFT);
        }
        settle(&mut h);
        assert_eq!(ringed_papers(&h), vec![noido_core::Paper::White]);
        h.press(egui::Key::Tab, Modifiers::SHIFT);
        settle(&mut h);
        assert_eq!(ringed_papers(&h), vec![], "a square still focused");
        assert!(scrim(&h).is_some(), "scrim not back");
        // Arrow keys move focus at the end of the frame: down off the row
        // from the last square, Tabbed to round from Close.
        for _ in 0..=noido_core::Paper::ALL.len() {
            h.press(egui::Key::Tab, Modifiers::NONE);
        }
        settle(&mut h);
        assert_eq!(ringed_papers(&h), vec![noido_core::Paper::DarkerGrey]);
        assert_eq!(scrim(&h), None, "scrim with a square focused");
        h.press(egui::Key::ArrowDown, Modifiers::NONE);
        settle(&mut h);
        assert_eq!(ringed_papers(&h), vec![], "a square still focused");
        assert!(scrim(&h).is_some(), "scrim not back after an arrow");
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

    /// The paper squares last frame, by the paper they show.
    fn paper_squares(h: &Harness) -> Vec<(noido_core::Paper, Rect)> {
        noido_core::Paper::ALL
            .into_iter()
            .flat_map(|paper| {
                filled_with(h, paper_colour(paper))
                    .into_iter()
                    .filter(|rect| rect.width() == 20.0 && rect.height() == 20.0)
                    .map(move |rect| (paper, rect))
            })
            .collect()
    }

    /// The papers whose squares have a stroke drawn around them, apart
    /// from their own frame: one wider than the square, but not by much
    /// (the dialog's frame is around them all).
    fn ringed_papers(h: &Harness) -> Vec<noido_core::Paper> {
        let squares = paper_squares(h);
        let rings: Vec<Rect> = h
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(r) if r.stroke.width > 0.0 => Some(r.rect),
                _ => None,
            })
            .collect();
        squares
            .into_iter()
            .filter(|(_, square)| {
                rings.iter().any(|ring| {
                    ring.contains_rect(*square)
                        && ring.width() > square.width()
                        && ring.width() < 2.0 * square.width()
                })
            })
            .map(|(paper, _)| paper)
            .collect()
    }

    #[test]
    fn tabbing_onto_a_paper_square_rings_it() {
        let mut h = Harness::new();
        open_settings(&mut h);
        h.frames(30, vec![]);
        assert_eq!(ringed_papers(&h), vec![], "ringed before any Tab");
        h.press(egui::Key::Tab, Modifiers::NONE);
        h.frames(2, vec![]);
        // The first square is the chosen one, white: its selection frame
        // is always there, so the ring has to be more than that.
        assert_eq!(ringed_papers(&h), vec![noido_core::Paper::White]);
        h.press(egui::Key::Tab, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(ringed_papers(&h), vec![noido_core::Paper::Sepia]);
    }

    #[test]
    fn sidebar_draws_lowres_without_sharp() {
        let mut h = Harness::build(|app| {
            // Fails to open: no low-res thumbnails arrive to replace ours.
            let thumbnailer = Thumbnailer::start(
                Arc::new(UnopenableEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_thumbnails(thumbnailer)
        });
        let lowres = blank_texture(&h.ctx, "lowres");
        h.app
            .thumbnails
            .as_mut()
            .unwrap()
            .textures
            .insert(0, lowres.clone());
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        let (_, first) = h.app.sidebar_view.drawn()[0];
        let shown = h.shapes.iter().any(|clipped| match &clipped.shape {
            egui::Shape::Mesh(mesh) => {
                mesh.texture_id == lowres.texture.id()
                    && first.contains(clipped.shape.visual_bounding_rect().center())
            }
            _ => false,
        });
        assert!(shown);
    }

    #[test]
    fn sidebar_render_fades_in_over_lowres() {
        let (gate, gate_rx) = std::sync::mpsc::channel::<()>();
        let gated = Arc::new(GatedEngine(Arc::new(std::sync::Mutex::new(gate_rx))));
        let mut h = Harness::build(|app| {
            let thumbnailer = Thumbnailer::start(
                Arc::new(UnopenableEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            let sidebar = Renderer::start_background(
                gated,
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_thumbnails(thumbnailer)
                .with_sidebar_renderer(sidebar)
        });
        let lowres = blank_texture(&h.ctx, "lowres");
        h.app
            .thumbnails
            .as_mut()
            .unwrap()
            .textures
            .insert(0, lowres.clone());
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        let (_, first) = h.app.sidebar_view.drawn()[0];
        assert_eq!(drawn_textures(&h, Some(first)), [lowres.texture.id()]);
        drop(gate);
        h.until(|h| h.app.sidebar_view.sharp_pages().contains(&0));
        h.frames(1, vec![]);
        let drawn = drawn_textures(&h, Some(first));
        assert_eq!(drawn.len(), 2, "{drawn:?}");
        assert_eq!(drawn[0], lowres.texture.id(), "lowres under the render");
        assert!(
            h.repaint_delay < Duration::from_millis(20),
            "no repaint while fading"
        );
        h.frames(FADE_FRAMES, vec![]);
        let drawn = drawn_textures(&h, Some(first));
        assert_eq!(drawn.len(), 1, "{drawn:?}");
        assert_ne!(drawn[0], lowres.texture.id());
    }

    #[test]
    fn sidebar_render_before_lowres_does_not_fade() {
        let mut h = Harness::build(|app| {
            let thumbnailer = Thumbnailer::start(
                Arc::new(UnopenableEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            let sidebar = Renderer::start_background(
                Arc::new(BlankEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_thumbnails(thumbnailer)
                .with_sidebar_renderer(sidebar)
        });
        h.press(egui::Key::F9, Modifiers::NONE);
        h.until(|h| h.app.sidebar_view.sharp_pages().contains(&0));
        let lowres = blank_texture(&h.ctx, "lowres");
        h.app
            .thumbnails
            .as_mut()
            .unwrap()
            .textures
            .insert(0, lowres.clone());
        h.frames(1, vec![]);
        let (_, first) = h.app.sidebar_view.drawn()[0];
        let drawn = drawn_textures(&h, Some(first));
        assert_eq!(drawn.len(), 1, "{drawn:?}");
        assert_ne!(drawn[0], lowres.texture.id());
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

    /// Clicks the thumbnail of `page`, which must be in view.
    #[test]
    fn sidebar_uses_the_sidebar_fill_and_selection() {
        let mut h = Harness::new();
        h.app.sidebar.open = true;
        h.frames(2, vec![]);
        let palette = h.theme().palette(egui::Theme::Dark);
        assert!(!filled_deep(&h, palette.sidebar).is_empty());
        assert!(!filled_deep(&h, palette.sidebar_selection).is_empty());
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

    #[test]
    fn hovering_a_card_draws_an_arrow_on_its_right_edge() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        let thumb = thumb_rect(&h, 2);
        h.frames(1, vec![Event::PointerMoved(thumb.center())]);
        let arrow = arrow_rect(&h, 2);
        assert!(
            (arrow.max.x - thumb.max.x).abs() < 0.5,
            "{arrow:?} vs {thumb:?}"
        );
        assert!(
            (arrow.width() - 24.0).abs() < 0.5,
            "not one icon and padding: {arrow:?}"
        );
        assert!((arrow.min.y - thumb.min.y).abs() < 0.5);
        assert!((arrow.center().y - thumb.center().y).abs() < 0.5);
    }

    /// The arrow's chip as painted last frame, and its fill.
    fn arrow_chip(h: &Harness, strip: Rect) -> (Rect, Color32) {
        let shape = arrow_chip_shape(h, strip);
        (shape.rect, shape.fill)
    }

    /// The arrow's chip as painted last frame.
    fn arrow_chip_shape(h: &Harness, strip: Rect) -> egui::epaint::RectShape {
        let chip = Rect::from_center_size(strip.center(), egui::Vec2::splat(sidebar::ARROW_STRIP));
        h.shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(r) if r.rect == chip => Some(r.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no chip at {chip:?}"))
    }

    #[test]
    fn the_arrows_chip_is_the_pins_style() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        let thumb = thumb_rect(&h, 2);
        h.frames(1, vec![Event::PointerMoved(thumb.center())]);
        let strip = arrow_rect(&h, 2);
        let (chip, fill) = arrow_chip(&h, strip);
        assert!((chip.center() - strip.center()).length() < 0.5, "{chip:?}");
        let pin = pin_rect(&h, 2);
        let pin_fill = h
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(r) if r.rect == pin => Some(r.fill),
                _ => None,
            })
            .expect("the pin's chip");
        assert_eq!(fill, pin_fill, "not the pin's chip");
    }

    #[test]
    fn the_arrows_chip_has_an_outline() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        let thumb = thumb_rect(&h, 2);
        h.frames(1, vec![Event::PointerMoved(thumb.center())]);
        let chip = arrow_chip_shape(&h, arrow_rect(&h, 2));
        assert!(chip.stroke.width > 0.0, "the chip has no outline");
        assert_ne!(chip.stroke.color, Color32::TRANSPARENT);
    }

    #[test]
    fn hovering_the_arrow_brightens_its_chip() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        let thumb = thumb_rect(&h, 2);
        h.frames(1, vec![Event::PointerMoved(thumb.center())]);
        let strip = arrow_rect(&h, 2);
        let (_, resting) = arrow_chip(&h, strip);
        h.frames(1, vec![Event::PointerMoved(strip.center())]);
        h.frames(1, vec![]);
        let (_, hovered) = arrow_chip(&h, strip);
        assert_ne!(resting, hovered, "the chip did not brighten");
        assert_eq!(h.cursor, egui::CursorIcon::PointingHand);
    }

    #[test]
    fn the_arrows_records_do_not_outlive_the_sidebar() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        let thumb = thumb_rect(&h, 2);
        h.frames(1, vec![Event::PointerMoved(thumb.center())]);
        assert_eq!(arrow_rect(&h, 2).max.x, thumb.max.x);
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(3, vec![]);
        assert!(!h.app.sidebar.open);
        assert!(
            h.app.sidebar_view.arrow_icons().is_empty(),
            "the arrow outlived the sidebar: {:?}",
            h.app.sidebar_view.arrow_icons()
        );
    }

    #[test]
    fn the_arrow_is_drawn_only_while_the_pointer_is_over_the_card() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        let thumb = thumb_rect(&h, 2);
        h.frames(1, vec![Event::PointerMoved(thumb.center())]);
        assert_eq!(arrow_rect(&h, 2).max.x, thumb.max.x);
        h.frames(1, vec![Event::PointerMoved(egui::pos2(4.0, 4.0))]);
        assert!(
            h.app
                .sidebar_view
                .arrow_icons()
                .iter()
                .all(|(p, _)| *p != 2),
            "the arrow outlived the pointer"
        );
    }

    #[test]
    fn an_arrow_press_opens_the_pagelet_without_moving() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        let scroll = h.app.view.offset();
        open_pagelet(&mut h, 2);
        assert!(pagelet_on(&h, 2));
        assert_eq!(h.app.current_page(), Some(0), "it navigated");
        assert_eq!(h.app.chosen, None, "it navigated");
        assert_eq!(h.app.view.offset(), scroll, "it scrolled");
    }

    #[test]
    fn a_second_arrow_press_closes_the_pagelet() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        open_pagelet(&mut h, 2);
        let rect = h.app.pin_preview.as_ref().unwrap().rect;
        let arrow = arrow_rect(&h, 2);
        h.click(arrow.center());
        h.frames(2, vec![]);
        assert!(h.app.pin_preview.is_none(), "the arrow did not close it");
        let card = thumb_rect(&h, 2);
        h.frames(1, vec![Event::PointerMoved(card.center())]);
        let arrow = arrow_rect(&h, 2);
        h.click(arrow.center());
        wait_for_pagelet(&mut h, 2);
        assert_eq!(
            h.app.pin_preview.as_ref().unwrap().rect,
            rect,
            "the place moved"
        );
    }

    #[test]
    fn a_pins_card_arrow_opens_the_pagelet() {
        let mut h = pinned_on(&[5]);
        open_pagelet(&mut h, 5);
        assert!(pagelet_on(&h, 5));
        assert_eq!(h.app.current_page(), Some(0), "it navigated");
    }

    #[test]
    fn the_arrows_ink_marks_the_pagelet_page() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        open_pagelet(&mut h, 2);
        let arrow_ink = |h: &Harness, page: usize| {
            h.app
                .sidebar_view
                .arrow_inks()
                .iter()
                .find(|(p, _)| *p == page)
                .map(|(_, colour)| *colour)
                .unwrap_or_else(|| panic!("page {page}'s arrow ink not recorded"))
        };
        let accent = h.ctx.global_style().visuals.selection.stroke.color;
        // Only the hovered card draws its arrow, so read each in its own
        // frame: the open page's, then another's.
        h.frames(1, vec![]);
        assert_eq!(arrow_ink(&h, 2), accent, "the open page's arrow");
        h.frames(1, vec![Event::PointerMoved(thumb_rect(&h, 1).center())]);
        h.frames(1, vec![]);
        assert_ne!(arrow_ink(&h, 1), accent, "another page's arrow");
    }

    #[test]
    fn the_pagelet_page_always_shows_its_arrow() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        open_pagelet(&mut h, 2);
        // Off the card, and off the sidebar: the open page keeps its arrow.
        h.frames(1, vec![Event::PointerMoved(egui::pos2(600.0, 500.0))]);
        let strip = arrow_rect(&h, 2);
        assert!(strip.width() > 0.0);
        arrow_chip(&h, strip);
        let banded = h
            .shapes
            .iter()
            .any(|clipped| matches!(&clipped.shape, egui::Shape::Rect(r) if r.rect == strip));
        assert!(!banded, "the strip is drawn under a pointer far away");
        assert!(
            h.app
                .sidebar_view
                .arrow_icons()
                .iter()
                .all(|(p, _)| *p == 2),
            "another card showed its arrow: {:?}",
            h.app.sidebar_view.arrow_icons()
        );
    }

    #[test]
    fn the_arrow_and_the_pin_stay_clear_of_each_other() {
        for mut h in [sidebar_on(Arc::new(BlankEngine)), pinned_on(&[2, 7])] {
            let thumb = thumb_rect(&h, 2);
            h.frames(1, vec![Event::PointerMoved(thumb.center())]);
            let arrow = arrow_rect(&h, 2);
            let pin = pin_rect(&h, 2);
            assert!(!arrow.intersects(pin), "{arrow:?} meets {pin:?}");
        }
    }

    #[test]
    fn every_visible_thumbnail_has_a_pin_at_its_top_centre() {
        let h = sidebar_on(Arc::new(BlankEngine));
        let drawn = drawn_pages(&h);
        assert!(!drawn.is_empty());
        for page in drawn {
            let (thumb, pin) = (thumb_rect(&h, page), pin_rect(&h, page));
            assert!(thumb.contains_rect(pin), "{page}: {pin:?} in {thumb:?}");
            assert!(
                (pin.center().x - thumb.center().x).abs() < 0.5,
                "{page}: not centred: {pin:?} over {thumb:?}"
            );
            assert!(
                (pin.min.y - thumb.min.y - 4.0).abs() < 0.5,
                "{page}: not at the top: {pin:?} over {thumb:?}"
            );
        }
    }

    #[test]
    fn clicking_a_pin_pins_without_navigating() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        h.click(pin_rect(&h, 2).center());
        h.frames(2, vec![]);
        assert!(h.app.pins.contains(2, &h.app.locations));
        assert_eq!(h.app.chosen, None, "it navigated");
        assert_eq!(h.app.current_page(), Some(0));
        // Again unpins.
        h.click(pin_rect(&h, 2).center());
        h.frames(2, vec![]);
        assert!(!h.app.pins.contains(2, &h.app.locations));
    }

    #[test]
    fn a_pinned_pins_ink_is_the_accent() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        let ink = |h: &Harness, page: usize| {
            h.app
                .sidebar_view
                .pin_inks()
                .iter()
                .find(|(p, _)| *p == page)
                .map(|(_, colour)| *colour)
                .unwrap_or_else(|| panic!("page {page}'s ink not recorded"))
        };
        let accent = h.ctx.global_style().visuals.selection.stroke.color;
        h.click(pin_rect(&h, 2).center());
        h.frames(2, vec![]);
        assert_eq!(ink(&h, 2), accent, "a pinned page's pin");
        assert_ne!(ink(&h, 1), accent, "an unpinned page's pin");
    }

    #[test]
    fn hovering_a_pin_brightens_its_chip() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        let pin = pin_rect(&h, 2);
        let chip_fill = |h: &Harness| {
            h.shapes.iter().find_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(r) if r.rect == pin => Some(r.fill),
                _ => None,
            })
        };
        let resting = chip_fill(&h).expect("a chip");
        h.frames(1, vec![Event::PointerMoved(pin.center())]);
        h.frames(1, vec![]);
        let hovered = chip_fill(&h).expect("a chip");
        assert_ne!(hovered, resting, "the chip did not brighten");
        assert_eq!(h.cursor, egui::CursorIcon::PointingHand);
    }

    #[test]
    fn a_card_click_pins_nothing() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        // The middle of the card, clear of the pin.
        h.click(thumb_rect(&h, 2).center());
        h.frames(2, vec![]);
        assert!(
            h.app.pins.pages(&h.app.locations).is_empty(),
            "the card click pinned"
        );
        assert_eq!(h.app.current_page(), Some(2));
    }

    #[test]
    fn pins_survive_a_saved_state() {
        let dir = tempfile::TempDir::new().unwrap();
        let restored = DocState {
            frame: None,
            view: ViewState {
                zoom: noido_core::ZoomMode::FitWidth,
                scale: 1.0,
                continuous: true,
                dual: false,
                odd_left: true,
                gapless: false,
                centre: noido_core::DocPoint {
                    page: 6,
                    x: 306.0,
                    y: 400.0,
                },
            },
            sidebar: SidebarState::default(),
            history: History::default(),
            annotations: Vec::new(),
            pins: Pins::from_sorted([2, 7]),
            pagelet: None,
            anchor: None,
            transforms: noido_core::PageTransforms::default(),
        };
        let h = Harness::build(|app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(restored))
        });
        assert_eq!(h.app.pins.pages(&h.app.locations), [2, 7]);
    }

    /// A harness with pins set, the sidebar open, on the Pins tab.
    fn pinned_on(pins: &[usize]) -> Harness {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        h.app.pins = Pins::from_sorted(pins.iter().copied());
        click_tab(&mut h, SidebarTab::Pins);
        h
    }

    #[test]
    fn four_tabs_fit_their_shares_at_the_narrowest_sidebar() {
        // The width must be set before the panel's first show: afterwards
        // its own persisted width wins.
        let mut h = Harness::build_with(Arc::new(BlankEngine), |mut app| {
            app.sidebar.open = true;
            app.sidebar.width = noido_core::SIDEBAR_MIN_WIDTH;
            app
        });
        h.frames(3, vec![]);
        assert_eq!(
            h.app.sidebar.width,
            noido_core::SIDEBAR_MIN_WIDTH,
            "the panel took another width"
        );
        let tabs = h.app.sidebar_view.tab_rects().to_vec();
        assert_eq!(tabs.len(), 4);
        for (tab, rect) in tabs {
            let label = h
                .latest_texts()
                .into_iter()
                .find(|(t, r)| rect.contains_rect(*r) && !t.is_empty())
                .unwrap_or_else(|| panic!("no label in {tab:?}"));
            assert!(
                rect.contains_rect(label.1),
                "{tab:?}: {:?} outside {rect:?}",
                label.0
            );
        }
    }

    #[test]
    fn the_pins_tab_shows_only_the_pinned_pages() {
        let h = pinned_on(&[2, 7]);
        assert_eq!(drawn_pages(&h), [2, 7]);
        // Each card carries its pin too, so it can be unpinned here.
        let icons = h.app.sidebar_view.pin_icons();
        assert_eq!(icons.len(), 2);
        assert!(icons.iter().all(|(_, _, pinned)| *pinned));
    }

    #[test]
    fn clicking_a_pins_pin_unpins_it_without_previewing() {
        let mut h = pinned_on(&[2]);
        h.click(pin_rect(&h, 2).center());
        // Longer than the double-click window.
        h.frames(40, vec![]);
        assert!(!h.app.pins.contains(2, &h.app.locations));
        assert!(h.app.pin_preview.is_none(), "it previewed");
        assert!(drawn_pages(&h).is_empty(), "the card stayed");
    }

    #[test]
    fn an_empty_pins_tab_says_how_to_pin() {
        let h = pinned_on(&[]);
        assert!(
            h.texts()
                .iter()
                .any(|t| t == "No pins yet. Pin pages from the Pages tab.")
        );
        assert!(drawn_pages(&h).is_empty());
    }

    #[test]
    fn the_pins_tab_marks_the_current_page() {
        let mut h = pinned_on(&[2, 7]);
        click_tab(&mut h, SidebarTab::Thumbnails);
        click_thumbnail(&mut h, 2);
        click_tab(&mut h, SidebarTab::Pins);
        let fill = h.ctx.global_style().visuals.selection.bg_fill;
        let card = thumb_rect(&h, 2);
        assert!(filled_with(&h, fill).iter().any(|r| r.intersects(card)));
    }

    #[test]
    fn the_pins_tab_keeps_the_pages_renders() {
        let engine = RecordingEngine::default();
        let mut h = with_sidebar(engine.clone());
        let sharp = sharp_settled(&mut h);
        h.app.pins = Pins::from_sorted([8, 9]);
        click_tab(&mut h, SidebarTab::Pins);
        h.until(|h| h.app.sidebar_view.pinned_kept().len() == 2);
        assert_eq!(h.app.sidebar_view.pinned_kept(), &[8, 9]);
        // The Pages tab's sharp thumbnails are still there.
        for page in sharp {
            assert!(h.app.sidebar_view.sharp_pages().contains(&page), "{page}");
        }
        // Once the pinned pages' renders have settled, going back to Pages
        // asks for nothing again.
        h.until(|h| h.app.sidebar_view.sharp_pages().contains(&9));
        h.frames(3, vec![]);
        let renders = engine.recorded().len();
        click_tab(&mut h, SidebarTab::Thumbnails);
        h.frames(5, vec![]);
        assert_eq!(engine.recorded().len(), renders, "asked for Pages again");
    }

    #[test]
    fn the_pins_tab_fades_a_sharp_render_in() {
        let (gate, waiting) = std::sync::mpsc::channel::<()>();
        let engine = Arc::new(GatedEngine(Arc::new(std::sync::Mutex::new(waiting))));
        let mut h = Harness::build(|app| {
            let thumbnailer = Thumbnailer::start(
                Arc::new(UnopenableEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            let sidebar = Renderer::start_background(
                engine,
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_thumbnails(thumbnailer)
                .with_sidebar_renderer(sidebar)
        });
        let lowres = blank_texture(&h.ctx, "lowres");
        let textures = &mut h.app.thumbnails.as_mut().unwrap().textures;
        for page in 0..10 {
            textures.insert(page, lowres.clone());
        }
        h.app.pins = Pins::from_sorted([0]);
        h.app.sidebar.open = true;
        h.frames(2, vec![]);
        click_tab(&mut h, SidebarTab::Pins);
        h.frames(2, vec![]);
        assert!(h.app.sidebar_view.sharp_pages().is_empty());
        drop(gate);
        let faded = std::cell::Cell::new(false);
        h.until(|h| {
            faded.set(faded.get() || h.app.sidebar_view.fading(0));
            h.app.sidebar_view.sharp_pages().contains(&0)
        });
        assert!(h.app.sidebar_view.sharp_pages().contains(&0));
        assert!(faded.get(), "the pinned page popped in without a fade");
    }

    #[test]
    fn the_pagelet_asks_for_its_page_at_the_panels_scale() {
        let engine = RecordingEngine::default();
        let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
        h.press(egui::Key::F9, Modifiers::NONE);
        h.app.pins = Pins::from_sorted([5]);
        click_tab(&mut h, SidebarTab::Pins);
        open_pagelet(&mut h, 5);
        let ppp = h.ctx.pixels_per_point();
        // The panel's page rect settles after its first frame; wait for a
        // render at the scale the settled rect calls for.
        h.until(|h| {
            let Some(rect) = h.app.pagelet_page_rect() else {
                return false;
            };
            let page = h.app.view.layout().page_size(5).unwrap();
            let wanted = rect.width() / page.width * h.ctx.pixels_per_point();
            engine
                .recorded()
                .iter()
                .any(|(page, scale)| *page == 5 && (*scale - wanted).abs() < 0.05 * wanted)
        });
        let page = h.app.view.layout().page_size(5).unwrap();
        let rect = h.app.pagelet_page_rect().unwrap();
        let wanted = rect.width() / page.width * ppp;
        let recorded = engine.recorded();
        let scales: Vec<f32> = recorded
            .iter()
            .filter(|(p, _)| *p == 5)
            .map(|(_, s)| *s)
            .collect();
        assert!(!scales.is_empty(), "page 5 never rendered");
        assert!(
            scales.iter().any(|s| (s - wanted).abs() < 0.05 * wanted),
            "{scales:?} vs {wanted}"
        );
    }

    #[test]
    fn the_pagelet_keeps_its_page_far_from_the_view() {
        let engine = RecordingEngine::default();
        let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
        h.press(egui::Key::F9, Modifiers::NONE);
        h.app.pins = Pins::from_sorted([9]);
        click_tab(&mut h, SidebarTab::Pins);
        open_pagelet(&mut h, 9);
        h.until(|h| h.app.textures.contains_key(&9));
        // The main view stays on page 0: the pagelet's page stays sharp.
        h.frames(10, vec![]);
        assert!(
            h.app.textures.contains_key(&9),
            "the pagelet's page was dropped"
        );
        // Closed, it is let go like any page off the keep.
        let rect = h.app.pin_preview.as_ref().unwrap().rect;
        let chip = egui::pos2(
            rect.max.x - PAGELET_PADDING - PAGELET_CLOSE / 2.0,
            rect.min.y + PAGELET_PADDING + PAGELET_CLOSE / 2.0,
        );
        h.click(chip);
        h.frames(5, vec![]);
        h.until(|h| !h.app.textures.contains_key(&9));
        assert!(!h.app.textures.contains_key(&9));
    }

    #[test]
    fn a_page_both_visible_and_previewed_settles_on_one_scale() {
        let engine = RecordingEngine::default();
        let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
        h.press(egui::Key::F9, Modifiers::NONE);
        h.app.pins = Pins::from_sorted([0]);
        click_tab(&mut h, SidebarTab::Pins);
        open_pagelet(&mut h, 0);
        zoomed_out(&mut h);
        h.frames(30, vec![]);
        // Settled: no further renders of it.
        let settled = engine.recorded().len();
        h.frames(30, vec![]);
        assert_eq!(engine.recorded().len(), settled, "still re-rendering");
        let last = engine
            .recorded()
            .into_iter()
            .rev()
            .find_map(|(page, scale)| (page == 0).then_some(scale))
            .expect("page 0 rendered");
        let panel = h.app.pagelet_page_rect().unwrap().width() / 612.0 * h.ctx.pixels_per_point();
        let display = h.app.view.scale() * h.ctx.pixels_per_point();
        let wanted = panel.max(display);
        assert!((last - wanted).abs() < 0.1 * wanted, "{last} vs {wanted}");
    }

    /// The alpha of the image mesh drawn over `rect` in the last frame.
    fn image_alpha(h: &Harness, rect: Rect) -> Option<u8> {
        fn find(shape: &egui::Shape, rect: Rect) -> Option<u8> {
            match shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    let points: Vec<egui::Pos2> =
                        mesh.vertices.iter().map(|vertex| vertex.pos).collect();
                    let drawn = egui::Rect::from_points(&points);
                    let same = (drawn.min - rect.min).length() < 1.5
                        && (drawn.max - rect.max).length() < 1.5;
                    same.then(|| mesh.vertices[0].color.a())
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, rect)),
                _ => None,
            }
        }
        h.shapes.iter().find_map(|c| find(&c.shape, rect))
    }

    /// The alpha of the pagelet's surface (its frame fill) last frame.
    fn surface_alpha(h: &Harness, rect: Rect) -> Option<u8> {
        fn find(shape: &egui::Shape, rect: Rect) -> Option<u8> {
            match shape {
                egui::Shape::Rect(r)
                    if (r.rect.min - rect.min).length() < 1.5
                        && (r.rect.max - rect.max).length() < 1.5
                        && r.fill.a() > 0 =>
                {
                    Some(r.fill.a())
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, rect)),
                _ => None,
            }
        }
        h.shapes.iter().find_map(|c| find(&c.shape, rect))
    }

    #[test]
    fn the_pagelet_fades_to_half_off_the_pointer() {
        let mut h = pinned_on(&[0]);
        open_pagelet(&mut h, 0);
        h.until(|h| h.app.textures.contains_key(&0));
        let page = h.app.pagelet_page_rect().unwrap();
        // Away from the panel and the sidebar.
        let away = h.app.last_scroll.unwrap().inner.max - vec2(30.0, 30.0);
        h.frames(1, vec![Event::PointerMoved(away)]);
        h.frames(20, vec![]);
        assert_eq!(image_alpha(&h, page), Some(128), "off the pointer");
        let panel = h.app.pin_preview.as_ref().unwrap().rect;
        assert_eq!(
            surface_alpha(&h, panel),
            Some(128),
            "the surface stayed opaque"
        );
        // On the panel: opaque.
        let at = panel.center();
        h.frames(1, vec![Event::PointerMoved(at)]);
        h.frames(20, vec![]);
        assert_eq!(image_alpha(&h, page), Some(255), "on the pointer");
        assert_eq!(
            surface_alpha(&h, panel),
            Some(255),
            "the surface stayed faded"
        );
    }

    #[test]
    fn the_pagelet_stays_opaque_over_the_sidebar() {
        let mut h = pinned_on(&[0]);
        open_pagelet(&mut h, 0);
        h.until(|h| h.app.textures.contains_key(&0));
        let page = h.app.pagelet_page_rect().unwrap();
        // The pointer rests on the card it clicked: in the sidebar.
        h.frames(20, vec![]);
        assert_eq!(image_alpha(&h, page), Some(255), "faded over the sidebar");
        let view = h.app.last_scroll.unwrap().inner;
        let sidebar = egui::pos2(view.min.x - 30.0, view.min.y + 40.0);
        h.frames(1, vec![Event::PointerMoved(sidebar)]);
        h.frames(20, vec![]);
        assert_eq!(image_alpha(&h, page), Some(255), "faded over the sidebar");
        // Away from both, it fades.
        let away = view.max - vec2(30.0, 30.0);
        h.frames(1, vec![Event::PointerMoved(away)]);
        h.frames(20, vec![]);
        assert_eq!(image_alpha(&h, page), Some(128), "stayed opaque off it");
    }

    #[test]
    fn a_card_click_leaves_the_pagelet_open() {
        let mut h = pinned_on(&[2, 5]);
        open_pagelet(&mut h, 2);
        let rect = h.app.pin_preview.as_ref().unwrap().rect;
        let card = thumb_rect(&h, 5);
        h.click(card.center());
        h.frames(2, vec![]);
        assert!(
            pagelet_on(&h, 2),
            "the pagelet closed or changed page: {:?}",
            h.app.pin_preview.as_ref().map(|p| p.page)
        );
        assert_eq!(h.app.pin_preview.as_ref().unwrap().rect, rect);
        assert_eq!(h.app.current_page(), Some(5));
    }

    #[test]
    fn a_pins_card_click_goes_there_at_once() {
        let mut h = pinned_on(&[5]);
        let card = thumb_rect(&h, 5);
        h.click(card.center());
        h.frames(1, vec![]);
        assert_eq!(h.app.current_page(), Some(5), "it did not navigate at once");
        assert_eq!(h.app.chosen, Some(5));
        assert!(h.app.pin_preview.is_none(), "it opened the pagelet");
    }

    #[test]
    fn an_arrow_on_another_page_swaps_the_page_and_keeps_the_place() {
        let mut h = pinned_on(&[2, 5]);
        open_pagelet(&mut h, 2);
        let rect = h.app.pin_preview.as_ref().unwrap().rect;
        open_pagelet(&mut h, 5);
        assert!(pagelet_on(&h, 5));
        assert_eq!(h.app.pin_preview.as_ref().unwrap().rect, rect);
    }

    #[test]
    fn the_pagelets_page_fades_in_without_a_pointer_move() {
        // A render that arrives after the window's own opening animation:
        // only the page's fade can ask for the frames that finish it.
        let (gate, waiting) = std::sync::mpsc::channel::<()>();
        let engine = Arc::new(GatedEngine(Arc::new(std::sync::Mutex::new(waiting))));
        let mut h = Harness::build_with(engine, |app| {
            app.with_thumbnails(Thumbnailer::start(
                Arc::new(UnopenableEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            ))
        });
        let lowres = blank_texture(&h.ctx, "lowres 9");
        h.app
            .thumbnails
            .as_mut()
            .unwrap()
            .textures
            .insert(9, lowres);
        h.press(egui::Key::F9, Modifiers::NONE);
        h.app.pins = Pins::from_sorted([9]);
        click_tab(&mut h, SidebarTab::Pins);
        h.frames(2, vec![]);
        open_pagelet(&mut h, 9);
        // Past the window's own fade-in, the page still waiting.
        h.frames(20, vec![]);
        assert!(!h.app.textures.contains_key(&9));
        drop(gate);
        h.until(|h| h.app.textures.contains_key(&9));
        h.frames(3, vec![]);
        assert!(h.app.fades.started(9), "no fade to watch");
        assert_eq!(
            h.repaint_delay,
            Duration::ZERO,
            "the pagelet's fade asked for no repaint"
        );
        // And the page ends up sharp: the pointer is in the sidebar, so the
        // panel is opaque.
        h.frames(15, vec![]);
        let page = h.app.pagelet_page_rect().unwrap();
        assert_eq!(image_alpha(&h, page), Some(255));
    }

    #[test]
    fn reduced_motion_swaps_the_fade_at_once() {
        let mut h = pinned_on(&[0]).reduced_motion();
        open_pagelet(&mut h, 0);
        h.until(|h| h.app.textures.contains_key(&0));
        // Past the page's own fade-in, then away from the panel and the
        // sidebar: with reduced motion the panel is half at once.
        h.frames(20, vec![]);
        let away = h.app.last_scroll.unwrap().inner.max - vec2(30.0, 30.0);
        h.frames(1, vec![Event::PointerMoved(away)]);
        h.frames(1, vec![]);
        let page = h.app.pagelet_page_rect().unwrap();
        assert_eq!(image_alpha(&h, page), Some(128));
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

    #[test]
    fn a_link_in_the_pagelet_moves_the_main_view() {
        let mut h = pagelet_linking(&[0], 0);
        let at = pagelet_pos(&h, 100.0, 96.0);
        hover_link(&mut h, at);
        h.click(at);
        h.frames(3, vec![]);
        assert_eq!(h.app.chosen, Some(5));
        assert_eq!(h.app.history.back_entries().len(), 1);
        assert!(h.app.pin_preview.is_some(), "the pagelet closed");
        assert_eq!(h.app.pin_preview.as_ref().unwrap().page, 0);
        // The main view is scrolled onto the target, not just marked.
        assert_eq!(h.centre().page, 5);
    }

    #[test]
    fn a_link_in_the_pagelet_lights_up_on_hover() {
        let mut h = pagelet_linking(&[0], 0);
        let at = pagelet_pos(&h, 100.0, 96.0);
        hover_link(&mut h, at);
        // Past the window's own fade-in, which dims everything it paints.
        h.frames(10, vec![]);
        let outlines = link_outlines(&h);
        assert!(!outlines.is_empty(), "no outline under the pointer");
        // The pagelet's link, at the pagelet's scale.
        let page = h.app.pagelet_page_rect().unwrap();
        let scale = page.width() / 612.0;
        let wanted = Rect::from_min_size(
            page.min + vec2(72.0, 90.0) * scale,
            vec2(60.0, 12.0) * scale,
        );
        assert!(
            outlines
                .iter()
                .any(|r| (r.center() - wanted.center()).length() < 1.5),
            "{outlines:?} vs {wanted:?}"
        );
    }

    #[test]
    fn a_web_link_in_the_pagelet_opens_it() {
        let mut h = pagelet_linking(&[0], 0);
        let at = pagelet_pos(&h, 100.0, 206.0);
        h.click(at);
        h.frames(2, vec![]);
        assert_eq!(h.opened, vec!["https://example.org/".to_owned()]);
    }

    #[test]
    fn a_click_in_the_pagelet_outside_its_links_does_nothing() {
        let mut h = pagelet_linking(&[0], 0);
        // A point on the pagelet's page that is not one of its links: in a
        // bare part of the page, over the page drawn beneath the panel.
        let at = pagelet_pos(&h, 300.0, 700.0);
        h.frames(1, vec![Event::PointerMoved(at)]);
        h.frames(1, vec![]);
        // The pages beneath take no hover from the pointer over the panel.
        assert!(h.app.hovered_link.is_none(), "the view's link was hovered");
        assert!(!h.app.select.pages_hovered, "the pages were hovered");
        h.click(at);
        h.frames(2, vec![]);
        assert_eq!(h.app.chosen, None, "reached the view beneath");
        assert!(h.app.history.back_entries().is_empty());
    }

    #[test]
    fn the_pins_keep_does_not_outlive_a_shorter_reload() {
        let engine = RecordingEngine::default();
        let mut h = with_sidebar(engine);
        h.app.pins = Pins::from_sorted([9]);
        click_tab(&mut h, SidebarTab::Pins);
        h.frames(3, vec![]);
        h.reload(Arc::new(SizedEngine::letter(3)), recompiled_key());
        h.frames(3, vec![]);
        let keep = h.app.sidebar_view.renderer_keep();
        assert!(keep.end <= 3, "{keep:?}");
    }

    #[test]
    fn pins_off_the_thumbnails_window_are_rendered_and_kept() {
        let engine = RecordingEngine::default();
        let mut h = with_sidebar(engine.clone());
        h.app.pins = Pins::from_sorted([9]);
        click_tab(&mut h, SidebarTab::Pins);
        h.until(|h| h.app.sidebar_view.sharp_pages().contains(&9));
        assert!(h.app.sidebar_view.pinned_kept().contains(&9));
        assert!(engine.pages().contains(&9));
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

    #[test]
    fn the_close_chip_closes_the_pagelet() {
        let mut h = pinned_on(&[5]);
        open_pagelet(&mut h, 5);
        let rect = h.app.pin_preview.as_ref().unwrap().rect;
        let chip = egui::pos2(
            rect.max.x - PAGELET_PADDING - PAGELET_CLOSE / 2.0,
            rect.min.y + PAGELET_PADDING + PAGELET_CLOSE / 2.0,
        );
        h.click(chip);
        h.frames(2, vec![]);
        assert!(h.app.pin_preview.is_none(), "the chip did not close it");
    }

    #[test]
    fn a_pin_click_opens_no_pagelet() {
        let mut h = pinned_on(&[]);
        click_tab(&mut h, SidebarTab::Thumbnails);
        h.click(pin_rect(&h, 2).center());
        h.frames(40, vec![]);
        assert!(
            h.app.pins.contains(2, &h.app.locations),
            "the pin did not pin"
        );
        assert!(h.app.pin_preview.is_none(), "the pin opened the pagelet");
    }

    #[test]
    fn there_is_one_pagelet_and_it_keeps_its_place() {
        let mut h = pinned_on(&[2, 5]);
        open_pagelet(&mut h, 2);
        let rect = h.app.pin_preview.as_ref().unwrap().rect;
        h.drag(rect.min + vec2(40.0, 40.0), vec2(60.0, 40.0));
        h.frames(2, vec![]);
        let mine = h.app.pin_preview.as_ref().unwrap().rect;
        assert_ne!(mine, rect, "the panel did not move");
        // Another pin swaps the page; the one pagelet keeps its place.
        open_pagelet(&mut h, 5);
        assert_eq!(h.app.pin_preview.as_ref().unwrap().rect, mine);
    }

    #[test]
    fn a_first_pagelet_sits_in_the_documents_corner() {
        let mut h = pinned_on(&[2]);
        open_pagelet(&mut h, 2);
        h.frames(1, vec![]);
        let panel = h.app.pin_preview.as_ref().unwrap().rect;
        let view = h.app.last_scroll.unwrap().inner;
        assert!(
            (panel.min.x - view.min.x).abs() < 1.0,
            "{panel:?} vs {view:?}"
        );
        assert!(
            (panel.min.y - (view.min.y + PAGELET_PADDING)).abs() < 1.0,
            "{panel:?} vs {view:?}"
        );
    }

    #[test]
    fn the_open_pagelet_is_saved_with_the_document() {
        let mut h = pinned_on(&[2]);
        open_pagelet(&mut h, 2);
        assert_eq!(
            h.app.doc_state().unwrap().pagelet.unwrap().page,
            Some(noido_core::Place::of_page(
                2,
                &noido_engine::LocationMap::identity()
            )),
            "an open pagelet is saved with its page"
        );
        let rect = h.app.pin_preview.as_ref().unwrap().rect;
        let chip = egui::pos2(
            rect.max.x - PAGELET_PADDING - PAGELET_CLOSE / 2.0,
            rect.min.y + PAGELET_PADDING + PAGELET_CLOSE / 2.0,
        );
        h.click(chip);
        h.frames(2, vec![]);
        assert_eq!(
            h.app.doc_state().unwrap().pagelet.unwrap().page,
            None,
            "a closed pagelet is saved shut"
        );
    }

    #[test]
    fn an_open_pagelet_is_restored_with_the_document() {
        let dir = tempfile::TempDir::new().unwrap();
        let restored = DocState {
            frame: None,
            view: ViewState {
                zoom: noido_core::ZoomMode::FitWidth,
                scale: 1.0,
                continuous: true,
                dual: false,
                odd_left: true,
                gapless: false,
                centre: noido_core::DocPoint {
                    page: 0,
                    x: 306.0,
                    y: 400.0,
                },
            },
            sidebar: SidebarState::default(),
            history: History::default(),
            annotations: Vec::new(),
            pins: Pins::from_sorted([2]),
            pagelet: Some(noido_state::Pagelet {
                x: 300.0,
                y: 120.0,
                width: 360.0,
                page: Some(noido_core::Place::of_page(
                    2,
                    &noido_engine::LocationMap::identity(),
                )),
            }),
            anchor: None,
            transforms: noido_core::PageTransforms::default(),
        };
        let h = Harness::build(|app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(restored))
        });
        assert!(pagelet_on(&h, 2), "the pagelet did not reopen");
        let panel = h.app.pin_preview.as_ref().unwrap().rect;
        assert!((panel.min.x - 300.0).abs() < 1.0, "{panel:?}");
        assert!((panel.min.y - 120.0).abs() < 1.0, "{panel:?}");
        let page = h.app.pagelet_page_rect().unwrap();
        assert!((page.width() - 360.0).abs() < 1.0, "{page:?}");
    }

    #[test]
    fn a_pagelet_saved_over_the_title_bar_is_restored_below_it() {
        let dir = tempfile::TempDir::new().unwrap();
        let restored = DocState {
            frame: None,
            view: ViewState {
                zoom: noido_core::ZoomMode::FitWidth,
                scale: 1.0,
                continuous: true,
                dual: false,
                odd_left: true,
                gapless: false,
                centre: noido_core::DocPoint {
                    page: 0,
                    x: 306.0,
                    y: 400.0,
                },
            },
            sidebar: SidebarState::default(),
            history: History::default(),
            annotations: Vec::new(),
            pins: Pins::from_sorted([2]),
            pagelet: Some(noido_state::Pagelet {
                x: 300.0,
                y: 0.0,
                width: 360.0,
                page: Some(noido_core::Place::of_page(
                    2,
                    &noido_engine::LocationMap::identity(),
                )),
            }),
            anchor: None,
            transforms: noido_core::PageTransforms::default(),
        };
        let h = Harness::build(|app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(restored))
        });
        assert!(pagelet_on(&h, 2), "the pagelet did not reopen");
        let panel = h.app.pin_preview.as_ref().unwrap().rect;
        let view = h.app.last_scroll.unwrap().inner;
        assert!(
            (panel.min.y - (view.min.y + PAGELET_PADDING)).abs() < 1.0,
            "{panel:?} vs {view:?}"
        );
    }

    #[test]
    fn a_restored_pagelet_reopens_on_its_page_even_unpinned() {
        let dir = tempfile::TempDir::new().unwrap();
        let restored = DocState {
            frame: None,
            view: ViewState {
                zoom: noido_core::ZoomMode::FitWidth,
                scale: 1.0,
                continuous: true,
                dual: false,
                odd_left: true,
                gapless: false,
                centre: noido_core::DocPoint {
                    page: 0,
                    x: 306.0,
                    y: 400.0,
                },
            },
            sidebar: SidebarState::default(),
            history: History::default(),
            annotations: Vec::new(),
            pins: Pins::from_sorted([2]),
            pagelet: Some(noido_state::Pagelet {
                x: 300.0,
                y: 120.0,
                width: 360.0,
                page: Some(noido_core::Place::of_page(
                    9,
                    &noido_engine::LocationMap::identity(),
                )),
            }),
            anchor: None,
            transforms: noido_core::PageTransforms::default(),
        };
        let h = Harness::build(|app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(restored))
        });
        assert!(
            pagelet_on(&h, 9),
            "an unpinned page did not reopen: {:?}",
            h.app.pin_preview.as_ref().map(|p| p.page)
        );
    }

    #[test]
    fn the_pagelets_place_is_restored_with_the_document() {
        let dir = tempfile::TempDir::new().unwrap();
        let restored = DocState {
            frame: None,
            view: ViewState {
                zoom: noido_core::ZoomMode::FitWidth,
                scale: 1.0,
                continuous: true,
                dual: false,
                odd_left: true,
                gapless: false,
                centre: noido_core::DocPoint {
                    page: 0,
                    x: 306.0,
                    y: 400.0,
                },
            },
            sidebar: SidebarState::default(),
            history: History::default(),
            annotations: Vec::new(),
            pins: Pins::from_sorted([2]),
            pagelet: Some(noido_state::Pagelet {
                x: 300.0,
                y: 120.0,
                width: 360.0,
                page: None,
            }),
            anchor: None,
            transforms: noido_core::PageTransforms::default(),
        };
        let mut h = Harness::build(|app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(restored))
        });
        h.app.sidebar.open = true;
        h.frames(2, vec![]);
        click_tab(&mut h, SidebarTab::Pins);
        open_pagelet(&mut h, 2);
        let panel = h.app.pin_preview.as_ref().unwrap().rect;
        assert!((panel.min.x - 300.0).abs() < 1.0, "{panel:?}");
        assert!((panel.min.y - 120.0).abs() < 1.0, "{panel:?}");
        let page = h.app.pagelet_page_rect().unwrap();
        assert!((page.width() - 360.0).abs() < 1.0, "{page:?}");
    }

    /// The pagelet's resize grip's centre.
    fn grip_centre(h: &Harness) -> egui::Pos2 {
        h.app.pagelet_page_rect().unwrap().max - Vec2::splat(PAGELET_GRIP / 2.0)
    }

    #[test]
    fn resizing_the_pagelet_keeps_the_pages_aspect() {
        let mut h = pinned_on(&[0]);
        open_pagelet(&mut h, 0);
        let before = h.app.pagelet_page_rect().unwrap();
        let panel = h.app.pin_preview.as_ref().unwrap().rect;
        h.drag(grip_centre(&h), vec2(80.0, 20.0));
        h.frames(3, vec![]);
        let after = h.app.pagelet_page_rect().unwrap();
        eprintln!(
            "before={before:?} after={after:?} panel={:?}",
            h.app.pin_preview.as_ref().unwrap().rect
        );
        assert!(
            after.width() > before.width() + 10.0,
            "{before:?} -> {after:?}"
        );
        assert!(
            (after.width() / after.height() - 612.0 / 792.0).abs() < 0.01,
            "{after:?}"
        );
        let moved = h.app.pin_preview.as_ref().unwrap().rect;
        assert!(
            (moved.min - panel.min).length() < 1.0,
            "it moved: {panel:?} -> {moved:?}"
        );
    }

    /// The pagelet's resize handles take drags, not focus: they are
    /// invisible, and a focused one would take the arrow keys from
    /// scrolling.
    #[test]
    fn tab_never_focuses_a_pagelet_resize_handle() {
        let mut h = pinned_on(&[0]);
        open_pagelet(&mut h, 0);
        let handles: Vec<Rect> = resize_handles(h.app.pagelet_page_rect().unwrap())
            .into_iter()
            .map(|(_, hit, _)| hit)
            .collect();
        for _ in 0..40 {
            h.press(egui::Key::Tab, Modifiers::NONE);
            let focused = h.ctx.memory(|m| m.focused());
            if let Some(response) = focused.and_then(|id| h.ctx.read_response(id)) {
                assert!(
                    !handles.contains(&response.rect),
                    "a resize handle took focus: {:?}",
                    response.rect
                );
            }
        }
    }

    /// Opens the pagelet on page 0 and returns its page rect.
    fn pagelet_page(h: &mut Harness) -> Rect {
        open_pagelet(h, 0);
        h.app.pagelet_page_rect().unwrap()
    }

    /// Opens the pagelet on page 0, moves it down to leave room above,
    /// and returns its page rect.
    fn lowered_pagelet_page(h: &mut Harness) -> Rect {
        let page = pagelet_page(h);
        h.drag(page.center(), vec2(0.0, 100.0));
        h.frames(2, vec![]);
        let lowered = h.app.pagelet_page_rect().unwrap();
        assert!(lowered.min.y > page.min.y + 50.0, "{page:?} -> {lowered:?}");
        lowered
    }

    #[test]
    fn resizing_from_the_left_edge_keeps_the_right_edge() {
        let mut h = pinned_on(&[0]);
        let before = pagelet_page(&mut h);
        let at = egui::pos2(before.min.x + 3.0, before.center().y);
        h.drag(at, vec2(-40.0, 0.0));
        h.frames(3, vec![]);
        let after = h.app.pagelet_page_rect().unwrap();
        assert!(
            (after.max.x - before.max.x).abs() < 1.0,
            "{before:?} -> {after:?}"
        );
        assert!(after.width() > before.width() + 20.0, "{after:?}");
        assert!((after.width() / after.height() - 612.0 / 792.0).abs() < 0.01);
    }

    #[test]
    fn resizing_from_the_right_edge_keeps_the_left_edge() {
        let mut h = pinned_on(&[0]);
        let before = pagelet_page(&mut h);
        let at = egui::pos2(before.max.x - 3.0, before.center().y);
        h.drag(at, vec2(40.0, 0.0));
        h.frames(3, vec![]);
        let after = h.app.pagelet_page_rect().unwrap();
        assert!(
            (after.min.x - before.min.x).abs() < 1.0,
            "{before:?} -> {after:?}"
        );
        assert!(after.width() > before.width() + 20.0, "{after:?}");
    }

    #[test]
    fn resizing_from_the_top_edge_keeps_the_bottom() {
        let mut h = pinned_on(&[0]);
        let before = lowered_pagelet_page(&mut h);
        let at = egui::pos2(before.center().x, before.min.y + 3.0);
        h.drag(at, vec2(0.0, -20.0));
        h.frames(3, vec![]);
        let after = h.app.pagelet_page_rect().unwrap();
        assert!(
            (after.max.y - before.max.y).abs() < 1.0,
            "{before:?} -> {after:?}"
        );
        assert!(after.height() > before.height() + 15.0, "{after:?}");
    }

    #[test]
    fn resizing_from_the_bottom_edge_keeps_the_top() {
        let mut h = pinned_on(&[0]);
        let before = pagelet_page(&mut h);
        let at = egui::pos2(before.center().x, before.max.y - 3.0);
        h.drag(at, vec2(0.0, 30.0));
        h.frames(3, vec![]);
        let after = h.app.pagelet_page_rect().unwrap();
        assert!(
            (after.min.y - before.min.y).abs() < 1.0,
            "{before:?} -> {after:?}"
        );
        assert!(after.height() > before.height() + 20.0, "{after:?}");
    }

    #[test]
    fn a_pagelet_over_the_sidebar_keeps_its_x() {
        let mut h = pinned_on(&[2]);
        open_pagelet(&mut h, 2);
        let rect = h.app.pin_preview.as_ref().unwrap().rect;
        // Move it left, over the sidebar.
        h.drag(rect.center(), vec2(-200.0, 0.0));
        h.frames(2, vec![]);
        let moved = h.app.pin_preview.as_ref().unwrap().rect;
        let view = h.app.last_scroll.unwrap().inner;
        assert!(
            moved.min.x < view.min.x,
            "not over the sidebar: {moved:?} vs {view:?}"
        );
        // Close it, then open it again as a click would.
        h.app.close_pagelet();
        h.frames(1, vec![]);
        let ctx = h.ctx.clone();
        h.app.open_pagelet(&ctx, 2);
        h.frames(1, vec![]);
        assert!(
            (h.app.pin_preview.as_ref().unwrap().rect.min.x - moved.min.x).abs() < 1.0,
            "moved when reopened"
        );
    }

    #[test]
    fn the_pagelet_stays_opaque_while_a_handle_is_dragged() {
        let mut h = pinned_on(&[0]);
        let _ = pagelet_page(&mut h);
        h.until(|h| h.app.textures.contains_key(&0));
        h.frames(20, vec![]);
        let page = h.app.pagelet_page_rect().unwrap();
        let corner = page.max - Vec2::splat(2.0);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.frames(1, vec![Event::PointerMoved(corner)]);
        h.frames(1, vec![button(corner, true)]);
        // Far past the window: the panel stops at its edge, the pointer
        // does not.
        let out = egui::pos2(1200.0, 1200.0);
        h.frames(1, vec![Event::PointerMoved(out)]);
        h.frames(20, vec![]);
        let panel = h.app.pin_preview.as_ref().unwrap().rect;
        assert!(!panel.contains(out), "{out:?} in {panel:?}");
        assert_eq!(
            image_alpha(&h, h.app.pagelet_page_rect().unwrap()),
            Some(255),
            "translucent while the border is dragged"
        );
        h.frames(1, vec![button(out, false)]);
        h.frames(20, vec![]);
        assert_eq!(
            image_alpha(&h, h.app.pagelet_page_rect().unwrap()),
            Some(128),
            "still opaque after the drag"
        );
    }

    #[test]
    fn resizing_stops_at_the_shortest_pagelet() {
        let mut h = pinned_on(&[0]);
        open_pagelet(&mut h, 0);
        h.drag(grip_centre(&h), vec2(-2000.0, -2000.0));
        h.frames(3, vec![]);
        let once = h.app.pagelet_page_rect().unwrap();
        h.drag(grip_centre(&h), vec2(-2000.0, -2000.0));
        h.frames(3, vec![]);
        let twice = h.app.pagelet_page_rect().unwrap();
        assert!(
            (twice.width() - once.width()).abs() < 0.5,
            "{once:?} -> {twice:?}"
        );
        assert!((twice.width() / twice.height() - 612.0 / 792.0).abs() < 0.01);
    }

    #[test]
    fn dragging_the_pagelet_up_stops_below_the_title_bar() {
        let mut h = pinned_on(&[2]);
        open_pagelet(&mut h, 2);
        let rect = h.app.pin_preview.as_ref().unwrap().rect;
        h.drag(rect.center(), vec2(0.0, -400.0));
        h.frames(2, vec![]);
        let moved = h.app.pin_preview.as_ref().unwrap().rect;
        let view = h.app.last_scroll.unwrap().inner;
        assert!(
            (moved.min.y - (view.min.y + PAGELET_PADDING)).abs() < 1.0,
            "{moved:?} vs {view:?}"
        );
    }

    #[test]
    fn resizing_the_pagelet_up_stops_below_the_title_bar() {
        let mut h = pinned_on(&[0]);
        let before = lowered_pagelet_page(&mut h);
        let at = egui::pos2(before.center().x, before.min.y + 3.0);
        h.drag(at, vec2(0.0, -400.0));
        h.frames(3, vec![]);
        let panel = h.app.pin_preview.as_ref().unwrap().rect;
        let view = h.app.last_scroll.unwrap().inner;
        assert!(
            (panel.min.y - (view.min.y + PAGELET_PADDING)).abs() < 1.0,
            "{panel:?} vs {view:?}"
        );
        // It grew up to the limit; the bottom stayed.
        let after = h.app.pagelet_page_rect().unwrap();
        assert!(
            (after.max.y - before.max.y).abs() < 1.0,
            "{before:?} -> {after:?}"
        );
    }

    #[test]
    fn with_the_sidebar_shut_the_pagelet_keeps_a_gap_from_the_window() {
        let mut h = pinned_on(&[2]);
        open_pagelet(&mut h, 2);
        h.app.sidebar.open = false;
        h.frames(2, vec![]);
        let rect = h.app.pin_preview.as_ref().unwrap().rect;
        h.drag(rect.center(), vec2(-2000.0, -2000.0));
        h.frames(2, vec![]);
        let moved = h.app.pin_preview.as_ref().unwrap().rect;
        let view = h.app.last_scroll.unwrap().inner;
        let content = h.ctx.content_rect();
        assert!(
            (moved.min.x - (content.min.x + PAGELET_PADDING)).abs() < 1.0,
            "{moved:?} vs {content:?}"
        );
        assert!(
            (moved.min.y - (view.min.y + PAGELET_PADDING)).abs() < 1.0,
            "{moved:?} vs {view:?}"
        );
    }

    #[test]
    fn closing_and_reopening_keeps_the_pagelets_rect() {
        let mut h = pinned_on(&[2, 5]);
        open_pagelet(&mut h, 2);
        let first = h.app.pin_preview.as_ref().unwrap().rect;
        let chip = egui::pos2(
            first.max.x - PAGELET_PADDING - PAGELET_CLOSE / 2.0,
            first.min.y + PAGELET_PADDING + PAGELET_CLOSE / 2.0,
        );
        h.click(chip);
        h.frames(2, vec![]);
        open_pagelet(&mut h, 2);
        assert_eq!(h.app.pin_preview.as_ref().unwrap().rect, first);
    }

    #[test]
    fn unpinning_the_previewed_page_closes_the_pagelet() {
        let mut h = pinned_on(&[2]);
        open_pagelet(&mut h, 2);
        click_tab(&mut h, SidebarTab::Thumbnails);
        h.click(pin_rect(&h, 2).center());
        h.frames(2, vec![]);
        assert!(!h.app.pins.contains(2, &h.app.locations));
        assert!(h.app.pin_preview.is_none());
    }

    #[test]
    fn a_reload_to_fewer_pages_closes_a_lost_pagelet_and_prunes_pins() {
        let mut h = pinned_on(&[5, 9]);
        open_pagelet(&mut h, 9);
        h.reload(Arc::new(SizedEngine::letter(3)), recompiled_key());
        h.frames(2, vec![]);
        assert!(
            h.app.pins.pages(&h.app.locations).is_empty(),
            "{:?}",
            h.app.pins.pages(&h.app.locations)
        );
        assert!(h.app.pin_preview.is_none());
    }

    /// Zooms out until pages are much shorter than the window.
    fn zoomed_out(h: &mut Harness) {
        for _ in 0..4 {
            h.press(egui::Key::Minus, Modifiers::COMMAND);
        }
        h.frames(2, vec![]);
    }

    #[test]
    fn click_on_thumbnail_goes_to_page() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        click_thumbnail(&mut h, 2);
        let rect = h.app.view.layout().page_rect(2).unwrap();
        assert!((h.app.view.offset().1 - (rect.y - noido_core::MARGIN)).abs() < 1.0);
        assert_eq!(h.app.view.mode(), noido_core::ZoomMode::FitWidth);
        assert_eq!(h.app.current_page(), Some(2));
    }

    #[test]
    fn click_keeps_paged_and_dual() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        h.press(egui::Key::C, Modifiers::NONE);
        h.press(egui::Key::D, Modifiers::NONE);
        h.frames(2, vec![]);
        click_thumbnail(&mut h, 2);
        let view = &h.app.view;
        assert!(!view.continuous() && view.dual());
        assert_eq!(view.current_spread(), Some(view.layout().spread_of(2)));
    }

    #[test]
    fn click_on_short_page_highlights_it() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        zoomed_out(&mut h);
        click_thumbnail(&mut h, 2);
        assert_ne!(h.app.view.centre_page(), Some(2));
        assert_eq!(h.app.current_page(), Some(2));
        assert_eq!(h.app.sidebar_view.highlighted(), 2..3);
    }

    #[test]
    fn click_on_last_page_highlights_it() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        wheel_sidebar(&mut h, -10_000.0);
        click_thumbnail(&mut h, 9);
        assert_eq!(h.app.current_page(), Some(9));
        assert_eq!(h.app.sidebar_view.highlighted(), 9..10);
    }

    #[test]
    fn scrolling_page_view_clears_chosen_page() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        zoomed_out(&mut h);
        click_thumbnail(&mut h, 2);
        assert_eq!(h.app.chosen, Some(2));
        h.frames(1, vec![Event::PointerMoved(pos2(600.0, 500.0))]);
        let step = wheel(
            egui::MouseWheelUnit::Point,
            -50.0,
            egui::MouseWheelSource::Wheel,
        );
        h.frames(1, vec![step]);
        h.frames(10, vec![]);
        assert_eq!(h.app.chosen, None);
        assert_eq!(h.app.current_page(), h.app.view.centre_page());
    }

    #[test]
    fn page_key_clears_chosen_page() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        zoomed_out(&mut h);
        click_thumbnail(&mut h, 2);
        h.press(egui::Key::PageDown, Modifiers::NONE);
        assert_eq!(h.app.chosen, None);
    }

    #[test]
    fn resize_keeps_chosen_page() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        zoomed_out(&mut h);
        click_thumbnail(&mut h, 2);
        h.size += vec2(100.0, 100.0);
        h.frames(5, vec![]);
        h.size -= vec2(200.0, 200.0);
        h.frames(5, vec![]);
        assert_eq!(h.app.chosen, Some(2));
    }

    #[test]
    fn dual_mode_highlights_both_pages_of_spread() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        h.press(egui::Key::D, Modifiers::NONE);
        h.frames(2, vec![]);
        click_thumbnail(&mut h, 2);
        let layout = h.app.view.layout();
        let spread = layout.spread_pages(layout.spread_of(2));
        assert_eq!(spread.len(), 2);
        assert_eq!(h.app.sidebar_view.highlighted(), spread);
    }

    #[test]
    fn sidebar_follows_current_page() {
        let mut h = sidebar_on(Arc::new(BlankEngine30));
        go_to(&mut h, 20);
        h.frames(10, vec![]);
        let page = h.app.current_page().unwrap();
        let (_, rect) = *h
            .app
            .sidebar_view
            .drawn()
            .iter()
            .find(|(p, _)| *p == page)
            .expect("current page in view");
        assert!(rect.min.y >= TITLE_BAR_HEIGHT, "{rect:?}");
        assert!(
            rect.max.y + noido_core::LABEL_HEIGHT <= h.size.y,
            "{rect:?}"
        );
    }

    #[test]
    fn hand_scrolled_sidebar_stays_until_page_changes() {
        let mut h = sidebar_on(Arc::new(BlankEngine30));
        wheel_sidebar(&mut h, -100_000.0);
        assert!(drawn_pages(&h).contains(&29));
        h.frames(10, vec![]);
        assert!(drawn_pages(&h).contains(&29));
        h.frames(1, vec![Event::PointerMoved(pos2(600.0, 500.0))]);
        h.press(egui::Key::PageDown, Modifiers::NONE);
        h.frames(10, vec![]);
        let page = h.app.current_page().unwrap();
        assert!(
            drawn_pages(&h).contains(&page),
            "{page} {:?}",
            drawn_pages(&h)
        );
    }

    #[test]
    fn a_taller_window_doesnt_count_as_browsing() {
        let mut h = sidebar_on(Arc::new(BlankEngine30));
        h.press(egui::Key::End, Modifiers::NONE);
        h.frames(10, vec![]);
        assert!(drawn_pages(&h).contains(&29), "{:?}", drawn_pages(&h));
        assert_eq!(h.app.browse, None);
        // The sidebar's offset is clamped to its new, smaller range.
        h.size += vec2(0.0, 300.0);
        h.frames(5, vec![]);
        assert_eq!(h.app.browse, None);
    }

    #[test]
    fn a_reload_to_fewer_pages_doesnt_count_as_browsing() {
        let mut h = sidebar_on(Arc::new(BlankEngine30));
        wheel_sidebar(&mut h, -100_000.0);
        assert!(drawn_pages(&h).contains(&29), "{:?}", drawn_pages(&h));
        assert_eq!(h.app.current_page(), Some(0));
        // The sidebar's offset is clamped to the shorter column.
        h.reload(Arc::new(SizedEngine::letter(10)), recompiled_key());
        h.frames(5, vec![]);
        assert_eq!(h.app.current_page(), Some(0));
        assert_eq!(h.app.browse, None);
    }

    #[test]
    fn browsing_sidebar_moves_thumbnailer_focus() {
        let engine = Arc::new(SizedEngine::letter(200));
        let mut h = Harness::build_with(engine.clone(), |app| {
            app.with_thumbnails(Thumbnailer::start(
                engine,
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            ))
        });
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        wheel_sidebar(&mut h, -1_000_000.0);
        let sent = h.app.thumbnails.as_ref().unwrap().sent;
        assert!(sent.is_some_and(|page| page >= 100), "{sent:?}");
        // The reader's page is untouched.
        assert_eq!(h.app.current_page(), Some(0));
    }

    #[test]
    fn wheel_over_sidebar_does_not_flip() {
        let mut h = fitted_paged();
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        let spread = h.app.view.current_spread();
        h.frames(1, vec![Event::PointerMoved(pos2(100.0, 500.0))]);
        let step = wheel(
            egui::MouseWheelUnit::Line,
            -1.0,
            egui::MouseWheelSource::Wheel,
        );
        h.frames(1, vec![step]);
        h.frames(5, vec![]);
        assert_eq!(h.app.view.current_spread(), spread);
    }

    #[test]
    fn reload_drops_lowres_thumbnails_of_reshaped_pages() {
        let mut h = Harness::build(|app| {
            let thumbnailer = Thumbnailer::start(
                Arc::new(BlankEngine),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            );
            app.with_thumbnails(thumbnailer)
        });
        let lowres = |h: &Harness| {
            let textures = &h.app.thumbnails.as_ref().unwrap().textures;
            let mut ids: Vec<_> = textures
                .iter()
                .map(|(&page, image)| (page, image.texture.id()))
                .collect();
            ids.sort_by_key(|&(page, _)| page);
            ids
        };
        h.until(|h| !lowres(h).is_empty());
        let before = lowres(&h);
        // Pages of the same size keep theirs until new ones arrive.
        h.reload_with_sidebar(
            Arc::new(SizedEngine::letter(10)),
            RecordingEngine::default(),
            recompiled_key(),
        );
        let pages = |ids: &[(usize, egui::TextureId)]| -> Vec<usize> {
            ids.iter().map(|&(page, _)| page).collect()
        };
        assert_eq!(pages(&lowres(&h)), pages(&before));
        // Turned on their side, they would be stretched. Only a thumbnail
        // made for the new shape may show.
        let before = lowres(&h);
        let landscape = Size {
            width: 792.0,
            height: 612.0,
        };
        h.reload_with_sidebar(
            Arc::new(SizedEngine(10, landscape)),
            RecordingEngine::default(),
            recompiled_key(),
        );
        let stale: Vec<_> = lowres(&h)
            .into_iter()
            .filter(|entry| before.contains(entry))
            .collect();
        assert_eq!(stale, vec![]);
    }

    #[test]
    fn reload_drops_sharp_thumbnails_of_reshaped_pages() {
        let mut h = with_sidebar(RecordingEngine::default());
        h.until(|h| !h.app.sidebar_view.sharp_pages().is_empty());
        // Pages of the same size keep theirs until new ones arrive. The
        // reload's frame takes in renders before the reload, so none from
        // the new renderer is in yet.
        let kept = h.app.sidebar_view.sharp_pages();
        h.reload_with_sidebar(
            Arc::new(SizedEngine::letter(10)),
            RecordingEngine::default(),
            recompiled_key(),
        );
        assert_eq!(h.app.sidebar_view.sharp_pages(), kept);
        // Turned on their side, they would be stretched.
        let landscape = Size {
            width: 792.0,
            height: 612.0,
        };
        h.reload_with_sidebar(
            Arc::new(SizedEngine(10, landscape)),
            RecordingEngine::default(),
            recompiled_key(),
        );
        assert_eq!(h.app.sidebar_view.sharp_pages(), Vec::<usize>::new());
    }

    #[test]
    fn reload_swaps_sidebar_renderer() {
        let mut h = with_sidebar(RecordingEngine::default());
        h.until(|h| !h.app.sidebar_view.sharp_pages().is_empty());
        click_thumbnail(&mut h, 1);
        let engine = RecordingEngine::default();
        h.reload_with_sidebar(
            Arc::new(SizedEngine::letter(5)),
            engine.clone(),
            recompiled_key(),
        );
        h.until(|_| !engine.recorded().is_empty());
        assert!(!engine.recorded().is_empty(), "new sidebar renderer unused");
        assert!(
            h.app
                .sidebar_view
                .sharp_pages()
                .iter()
                .all(|&page| page < 5)
        );
        assert_eq!(h.app.chosen, None);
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

    #[test]
    fn render_arriving_while_closed_is_requested_again() {
        let engine = SlowEngine::default();
        let mut h = Harness::build({
            let engine = engine.clone();
            move |app| {
                let renderer = Renderer::start_background(
                    Arc::new(engine),
                    PdfBytes::default(),
                    noido_render::Transforms::default(),
                    Box::new(|| {}),
                );
                app.with_sidebar_renderer(renderer)
            }
        });
        h.press(egui::Key::F9, Modifiers::NONE);
        // The first render is under way, not merely asked for: the sleeps
        // this replaces could pass while the pool had not started it.
        h.until(|_| engine.started.load(std::sync::atomic::Ordering::SeqCst) > 0);
        // Closed while it is on its way; it arrives meanwhile.
        h.press(egui::Key::F9, Modifiers::NONE);
        h.until(|_| engine.finished.load(std::sync::atomic::Ordering::SeqCst) > 0);
        h.frames(2, vec![]);
        h.press(egui::Key::F9, Modifiers::NONE);
        let all_sharp = |h: &Harness| {
            let drawn = drawn_pages(h);
            !drawn.is_empty() && h.app.sidebar_view.sharp_pages() == drawn
        };
        h.until(|h| all_sharp(h));
        assert!(
            all_sharp(&h),
            "drawn {:?} sharp {:?}",
            drawn_pages(&h),
            h.app.sidebar_view.sharp_pages()
        );
    }

    /// Whether a gradient to transparent, egui's scroll-area edge fade, was
    /// painted left of `x`.
    fn fade_left_of(h: &Harness, x: f32) -> bool {
        h.shapes.iter().any(|clipped| match &clipped.shape {
            egui::Shape::Mesh(mesh) => {
                let alphas: Vec<u8> = mesh.vertices.iter().map(|v| v.color.a()).collect();
                clipped.shape.visual_bounding_rect().max.x <= x
                    && alphas.contains(&0)
                    && alphas.iter().any(|&a| a > 0)
            }
            _ => false,
        })
    }

    #[test]
    fn sidebar_edges_have_no_fade() {
        let mut h = sidebar_on(Arc::new(BlankEngine30));
        wheel_sidebar(&mut h, -2_000.0);
        assert!(!fade_left_of(&h, h.app.sidebar.width + 1.0));
    }

    /// Rectangles painted in the selection colour last frame.
    fn selection_rects(h: &Harness) -> Vec<Rect> {
        let fill = h.ctx.global_style().visuals.selection.bg_fill;
        let tabs = h.app.sidebar_view.tab_rects();
        h.shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                // Not the title bar's buttons, nor the sidebar's tabs.
                egui::Shape::Rect(r)
                    if r.fill == fill
                        && r.rect.min.y >= TITLE_BAR_HEIGHT
                        && !tabs.iter().any(|(_, t)| t.contains_rect(r.rect)) =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn current_page_has_frame_and_number_pill() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        click_thumbnail(&mut h, 1);
        let (_, thumb) = h.app.sidebar_view.drawn()[1];
        let rects = selection_rects(&h);
        let frame = thumb.expand(sidebar::HIGHLIGHT);
        assert!(rects.contains(&frame), "{rects:?} vs {frame:?}");
        // A pill behind the number, under the frame, narrower than the page.
        let pill = rects
            .iter()
            .find(|r| {
                r.min.y >= frame.max.y && r.max.y <= thumb.max.y + noido_core::LABEL_HEIGHT + 2.0
            })
            .unwrap_or_else(|| panic!("no pill in {rects:?}"));
        assert!(
            pill.width() < thumb.width() / 2.0 && pill.height() > 12.0,
            "{pill:?}"
        );
        assert!((pill.center().x - thumb.center().x).abs() < 0.5);
        // Apart from the frame, and with room below before the next one.
        assert!(pill.min.y - frame.max.y >= 3.0, "{pill:?} under {frame:?}");
        let (_, next) = h.app.sidebar_view.drawn()[2];
        let next_frame = next.expand(sidebar::HIGHLIGHT);
        assert!(
            next_frame.min.y - pill.max.y >= 9.0,
            "{pill:?} over {next_frame:?}"
        );
        // Only the current page has them.
        assert_eq!(rects.len(), 2, "{rects:?}");
    }

    #[test]
    fn dragging_sidebar_scrolls_it_without_clicking() {
        let mut h = sidebar_on(Arc::new(BlankEngine30));
        let (_, before) = h.app.sidebar_view.drawn()[0];
        h.drag(before.center(), vec2(0.0, -300.0));
        h.frames(10, vec![]);
        let first = drawn_pages(&h)[0];
        let (_, after) = h.app.sidebar_view.drawn()[0];
        assert!(
            first > 0 || after.min.y < before.min.y - 200.0,
            "{before:?} {after:?}"
        );
        assert_eq!(h.app.chosen, None, "the drag counted as a click");
    }

    /// The top of the sidebar's thumb (solid bars), drawn last frame.
    fn sidebar_thumb_top(h: &Harness) -> f32 {
        // Inside the panel's 1-point border; the 6-point thumb centred in
        // the 17-point groove.
        let groove = h.app.sidebar.width - 1.0 - 17.0;
        let thumbs = strips(h, groove + 5.5, groove + 11.5);
        assert_eq!(thumbs.len(), 1, "{thumbs:?}");
        thumbs[0].0
    }

    /// Pages forward until the sidebar has to follow, and lets it settle.
    fn page_until_the_sidebar_follows(h: &mut Harness) {
        h.frames(1, vec![Event::PointerMoved(pos2(600.0, 500.0))]);
        for _ in 0..30 {
            let before = h.app.sidebar_view.offset();
            h.press(egui::Key::PageDown, Modifiers::NONE);
            h.frames(30, vec![]);
            if h.app.sidebar_view.offset() > before + 1.0 {
                return;
            }
        }
        panic!("the sidebar never followed");
    }

    /// After a PageDown that makes the sidebar follow: the thumb's top
    /// before, then each frame from the press's own the sidebar's offset,
    /// the thumb's top, and whether the frame asked for another at once.
    fn follow_frames(h: &mut Harness, frames: usize) -> (f32, Vec<f32>, Vec<f32>, Vec<bool>) {
        page_until_the_sidebar_follows(h);
        let start = sidebar_thumb_top(h);
        let (mut offsets, mut tops, mut repaints) = (vec![], vec![], vec![]);
        h.press(egui::Key::PageDown, Modifiers::NONE);
        for frame in 0..frames {
            if frame > 0 {
                h.frames(1, vec![]);
            }
            offsets.push(h.app.sidebar_view.offset());
            tops.push(sidebar_thumb_top(h));
            repaints.push(h.repaint_delay == Duration::ZERO);
        }
        (start, offsets, tops, repaints)
    }

    #[test]
    fn sidebar_thumb_glides_while_the_thumbnails_jump() {
        let mut h = sidebar_on(Arc::new(BlankEngine30)).solid_bars();
        let (start, offsets, tops, repaints) = follow_frames(&mut h, 30);
        // The thumbnails are there at once.
        assert!(offsets.iter().all(|o| *o == offsets[0]), "{offsets:?}");
        let end = *tops.last().unwrap();
        assert!(end > start + 1.0, "{start} {tops:?}");
        // The thumb is on its way from the press's own frame.
        assert!(tops[0] > start && tops[0] < end - 0.5, "{start} {tops:?}");
        // Drawn again until there, without input.
        assert!(repaints[..15].iter().all(|r| *r), "{repaints:?}");
        // There within a third of a second.
        assert_eq!(tops[20], end, "{start} {tops:?}");
        for pair in tops.windows(2) {
            assert!(pair[1] >= pair[0], "{start} {tops:?}");
        }
    }

    /// Scrolling the pages by wheel or flick, the thumb follows gently:
    /// still on its way when the quick pace would have stopped, so it
    /// doesn't stand still between pages.
    #[test]
    fn sidebar_thumb_follows_a_flick_gently() {
        let mut h = sidebar_on(Arc::new(BlankEngine30)).solid_bars();
        page_until_the_sidebar_follows(&mut h);
        h.frames(1, vec![Event::PointerMoved(pos2(600.0, 500.0))]);
        let step = wheel(
            egui::MouseWheelUnit::Point,
            -1500.0,
            egui::MouseWheelSource::Wheel,
        );
        h.frames(1, vec![step]);
        let (mut offsets, mut tops) = (vec![], vec![]);
        for _ in 0..120 {
            h.frames(1, vec![]);
            offsets.push(h.app.sidebar_view.offset());
            tops.push(sidebar_thumb_top(&h));
        }
        let last_follow = offsets
            .windows(2)
            .rposition(|w| w[1] != w[0])
            .expect("the sidebar followed")
            + 1;
        let end = *tops.last().unwrap();
        assert!(tops[last_follow + 20] < end - 0.1, "{last_follow} {tops:?}");
        assert_eq!(tops[last_follow + 60], end, "{last_follow} {tops:?}");
    }

    /// Key steps in quick succession stay quick: noido moved the pages,
    /// not a wheel or flick.
    #[test]
    fn sidebar_thumb_stays_quick_for_repeated_keys() {
        let mut h = sidebar_on(Arc::new(BlankEngine30)).solid_bars();
        page_until_the_sidebar_follows(&mut h);
        h.press(egui::Key::PageDown, Modifiers::NONE);
        h.frames(4, vec![]);
        let before = h.app.sidebar_view.offset();
        h.press(egui::Key::PageDown, Modifiers::NONE);
        assert!(
            h.app.sidebar_view.offset() > before + 1.0,
            "no second follow"
        );
        let mut tops = vec![sidebar_thumb_top(&h)];
        for _ in 0..40 {
            h.frames(1, vec![]);
            tops.push(sidebar_thumb_top(&h));
        }
        assert_eq!(tops[20], tops[40], "{tops:?}");
        assert_eq!(h.app.pages_scrolled_at, None);
    }

    /// Mid-glide, the pointer coming over the groove puts the thumb where
    /// egui takes presses on it.
    #[test]
    fn sidebar_thumb_is_in_place_under_the_pointer() {
        let mut h = sidebar_on(Arc::new(BlankEngine30)).solid_bars();
        page_until_the_sidebar_follows(&mut h);
        h.press(egui::Key::PageDown, Modifiers::NONE);
        let on_its_way = sidebar_thumb_top(&h);
        let groove = h.app.sidebar.width - 1.0 - 17.0;
        h.frames(1, vec![Event::PointerMoved(pos2(groove + 8.0, 500.0))]);
        let at = sidebar_thumb_top(&h);
        h.frames(30, vec![]);
        assert!(on_its_way < at - 0.5, "{on_its_way} {at}");
        assert_eq!(at, sidebar_thumb_top(&h));
    }

    /// Back from the list of matches, the thumb is drawn where it is, as
    /// on opening the sidebar: it was out of sight.
    #[test]
    fn sidebar_thumb_jumps_back_from_the_matches() {
        let mut pages: Vec<&[&str]> = vec![&["a dog"]; 30];
        pages[25] = &["a cat"];
        let mut h = searching(&TextEngine::new(&pages)).solid_bars();
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        let top = sidebar_thumb_top(&h);
        // Off to page 25 from the list of matches.
        search_for(&mut h, "cat");
        h.frames(2, vec![]);
        let (_, row) = h.app.sidebar_view.result_rows()[0];
        h.click(row.center());
        h.frames(2, vec![]);
        assert_eq!(h.app.view.centre_page(), Some(25));
        focus_search(&mut h);
        h.press(egui::Key::Escape, Modifiers::NONE);
        assert_eq!(h.app.search_state.searched(), None);
        let first = sidebar_thumb_top(&h);
        assert!(first > top + 100.0, "{top} {first}");
        h.frames(30, vec![]);
        assert_eq!(first, sidebar_thumb_top(&h));
    }

    #[test]
    fn sidebar_thumb_jumps_with_reduced_motion() {
        let mut h = sidebar_on(Arc::new(BlankEngine30))
            .solid_bars()
            .reduced_motion();
        let (start, _, tops, _) = follow_frames(&mut h, 3);
        assert!(tops[0] > start + 1.0, "{start} {tops:?}");
        assert_eq!(tops[0], tops[2], "{start} {tops:?}");
    }

    /// Closed mid-glide and opened again, the thumb is drawn in place, as
    /// on any opening.
    #[test]
    fn sidebar_thumb_is_in_place_on_reopening() {
        let mut h = sidebar_on(Arc::new(BlankEngine30)).solid_bars();
        page_until_the_sidebar_follows(&mut h);
        let start = sidebar_thumb_top(&h);
        h.press(egui::Key::PageDown, Modifiers::NONE);
        assert!(sidebar_thumb_top(&h) > start, "no glide");
        h.press(egui::Key::F9, Modifiers::NONE);
        assert!(!h.app.sidebar.open);
        h.press(egui::Key::F9, Modifiers::NONE);
        let first = sidebar_thumb_top(&h);
        h.frames(30, vec![]);
        assert_eq!(first, sidebar_thumb_top(&h));
    }

    #[test]
    fn sidebar_thumb_goes_with_the_reader_scrolling_mid_glide() {
        let mut h = sidebar_on(Arc::new(BlankEngine30)).solid_bars();
        // Settled, the thumb's top is linear in the offset: two points.
        let (offset0, top0) = (h.app.sidebar_view.offset(), sidebar_thumb_top(&h));
        page_until_the_sidebar_follows(&mut h);
        let (offset1, top1) = (h.app.sidebar_view.offset(), sidebar_thumb_top(&h));
        let in_place =
            |offset: f32| top0 + (offset - offset0) * (top1 - top0) / (offset1 - offset0);
        h.press(egui::Key::PageDown, Modifiers::NONE);
        h.frames(1, vec![Event::PointerMoved(pos2(100.0, 500.0))]);
        let step = wheel(
            egui::MouseWheelUnit::Point,
            300.0,
            egui::MouseWheelSource::Wheel,
        );
        let mut last = h.app.sidebar_view.offset();
        h.frames(1, vec![step]);
        let mut moved = 0;
        for _ in 0..30 {
            let offset = h.app.sidebar_view.offset();
            if offset != last {
                // The reader moved it: the thumb is with the thumbnails
                // that very frame, not gliding.
                moved += 1;
                let top = sidebar_thumb_top(&h);
                assert!(
                    (top - in_place(offset)).abs() < 0.5,
                    "at {offset} the thumb is at {top}, in place {}",
                    in_place(offset)
                );
            }
            last = offset;
            h.frames(1, vec![]);
        }
        assert!(moved > 0, "the wheel never moved the sidebar");
    }

    /// Flings the sidebar's list upwards from `at` with the primary button,
    /// so it glides on down; `offset` reads the list's scroll offset.
    fn fling_sidebar(h: &mut Harness, at: egui::Pos2, offset: fn(&Harness) -> f32) {
        fling_at(h, at);
        let before = offset(h);
        h.frames(2, vec![]);
        assert!(offset(h) > before, "no glide");
    }

    fn thumbnails_offset(h: &Harness) -> f32 {
        h.app.sidebar_view.offset()
    }

    fn outline_list_offset(h: &Harness) -> f32 {
        h.app.sidebar_view.outline_offset()
    }

    #[test]
    fn only_the_primary_button_pans_the_sidebar() {
        let mut h = sidebar_on(Arc::new(BlankEngine30));
        let at = pos2(100.0, 500.0);
        for button in [
            egui::PointerButton::Secondary,
            egui::PointerButton::Middle,
            egui::PointerButton::Extra1,
            egui::PointerButton::Extra2,
        ] {
            let before = thumbnails_offset(&h);
            // Close a menu a right-click opened.
            h.press(egui::Key::Escape, Modifiers::NONE);
            h.drag_with(button, at, vec2(0.0, -120.0));
            h.frames(5, vec![]);
            assert_eq!(thumbnails_offset(&h), before, "{button:?} panned");
        }
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.drag(at, vec2(0.0, -120.0));
        h.frames(5, vec![]);
        assert!(thumbnails_offset(&h) > 0.0, "the primary button didn't pan");
    }

    #[test]
    fn a_click_that_stops_a_thumbnails_glide_jumps_nowhere() {
        let mut h = sidebar_on(Arc::new(BlankEngine30));
        fling_sidebar(&mut h, pos2(100.0, 500.0), thumbnails_offset);
        let page = drawn_pages(&h)[1];
        click_thumbnail(&mut h, page);
        assert_eq!(h.app.chosen, None, "the click jumped");
        let after = thumbnails_offset(&h);
        h.frames(5, vec![]);
        assert_eq!(thumbnails_offset(&h), after, "glided on");
        // The next click is a click again.
        click_thumbnail(&mut h, page);
        assert_eq!(h.app.chosen, Some(page));
    }

    #[test]
    fn a_click_on_a_thumbnails_glide_slower_than_the_cut_off_jumps() {
        let mut h = sidebar_on(Arc::new(BlankEngine30));
        fling_sidebar(&mut h, pos2(100.0, 500.0), thumbnails_offset);
        glide_until_slow(&mut h, |h| h.app.sidebar_view.thumbnails_id().unwrap());
        let page = drawn_pages(&h)[1];
        click_thumbnail(&mut h, page);
        assert_eq!(h.app.chosen, Some(page));
        // The click ends the creep.
        let id = h.app.sidebar_view.thumbnails_id().unwrap();
        assert_eq!(glide_speed(&h, id), 0.0, "still gliding");
        let after = thumbnails_offset(&h);
        h.frames(5, vec![]);
        assert_eq!(thumbnails_offset(&h), after, "crept on");
    }

    #[test]
    fn a_click_that_stops_an_outline_glide_jumps_nowhere() {
        let mut h = outline_ready(&long_outline(80));
        let at = outline_rows(&h)[10].row.center();
        fling_sidebar(&mut h, at, outline_list_offset);
        let row = outline_rows(&h)[5].clone();
        h.click(row.row.center());
        h.frames(2, vec![]);
        assert_eq!(h.app.chosen, None, "the click jumped");
        let after = outline_list_offset(&h);
        h.frames(5, vec![]);
        assert_eq!(outline_list_offset(&h), after, "glided on");
        // The next click is a click again, once it can't make a double
        // click with the last one.
        past_double_click(&mut h);
        let at = row.row.center();
        let under = outline_rows(&h)
            .into_iter()
            .find(|r| r.row.contains(at))
            .unwrap();
        h.click(at);
        h.frames(2, vec![]);
        assert_eq!(h.app.clicked_entry, Some(under.entry));
    }

    #[test]
    fn a_double_click_that_stops_an_outline_glide_jumps_from_a_branch() {
        // Folded branches, each with a child: a double click unfolds one.
        let headings = (0..80)
            .map(|i| {
                branch(
                    heading(&format!("Heading {i}"), i),
                    false,
                    vec![heading(&format!("Child {i}"), i)],
                )
            })
            .collect();
        let engine = TextEngine::new(&vec![&["x"] as &[&str]; 80]).with_outline(headings);
        let mut h = outline_ready(&engine);
        let at = outline_rows(&h)[10].row.center();
        fling_sidebar(&mut h, at, outline_list_offset);
        h.click(at);
        h.frames(2, vec![]);
        let under = outline_rows(&h)
            .into_iter()
            .find(|r| r.row.contains(at))
            .unwrap();
        h.click(at);
        h.frames(2, vec![]);
        assert_eq!(h.app.clicked_entry, Some(under.entry), "no jump");
        assert!(
            !row_titles(&h).iter().any(|t| t.starts_with("Child")),
            "unfolded: {:?}",
            row_titles(&h)
        );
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

    #[test]
    fn a_click_that_stops_a_pins_glide_jumps_nowhere() {
        let mut h = all_pinned();
        fling_sidebar(&mut h, pos2(100.0, 500.0), pins_list_offset);
        let page = drawn_pages(&h)[1];
        click_thumbnail(&mut h, page);
        assert_eq!(h.app.chosen, None, "the click jumped");
        assert!(h.app.pin_preview.is_none(), "the click previewed");
        let after = pins_list_offset(&h);
        h.frames(5, vec![]);
        assert_eq!(pins_list_offset(&h), after, "glided on");
        // The next click is a click again.
        past_double_click(&mut h);
        click_thumbnail(&mut h, page);
        assert!(
            h.app.chosen == Some(page) || h.app.pin_preview.is_some(),
            "the next click did nothing"
        );
    }

    #[test]
    fn a_click_that_stops_a_pins_glide_keeps_the_pin() {
        let mut h = all_pinned();
        fling_sidebar(&mut h, pos2(100.0, 500.0), pins_list_offset);
        let page = drawn_pages(&h)[1];
        // Pressed in the frame after the chip was read, before the glide
        // takes it from under the pointer: egui hits what it drew last.
        let at = pin_rect(&h, page).center();
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.frames(1, vec![Event::PointerMoved(at), button(true)]);
        h.frames(1, vec![button(false)]);
        h.frames(2, vec![]);
        assert!(h.app.pins.contains(page, &h.app.locations), "unpinned");
        // The next click on it is a click again.
        past_double_click(&mut h);
        h.click(pin_rect(&h, page).center());
        h.frames(2, vec![]);
        assert!(!h.app.pins.contains(page, &h.app.locations), "still pinned");
    }

    fn results_list_offset(h: &Harness) -> f32 {
        h.app.sidebar_view.results_offset()
    }

    #[test]
    fn a_click_that_stops_a_matches_glide_jumps_nowhere() {
        let engine = TextEngine::new(&[&["the cat sat"] as &[&str]; 60]);
        let mut h = searching(&engine);
        search_for(&mut h, "cat");
        h.frames(2, vec![]);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
        let current = h.app.search_state.hits.current();
        let at = h.app.sidebar_view.result_rows()[3].1.center();
        fling_sidebar(&mut h, at, results_list_offset);
        let row = |h: &Harness| {
            h.app
                .sidebar_view
                .result_rows()
                .iter()
                .find(|(_, r)| r.contains(at))
                .map(|(i, _)| *i)
                .unwrap()
        };
        h.click(at);
        h.frames(2, vec![]);
        assert_eq!(
            h.app.search_state.hits.current(),
            current,
            "the click jumped"
        );
        let after = results_list_offset(&h);
        h.frames(5, vec![]);
        assert_eq!(results_list_offset(&h), after, "glided on");
        // The next click is a click again.
        past_double_click(&mut h);
        let under = row(&h);
        h.click(at);
        h.frames(2, vec![]);
        assert_eq!(h.app.search_state.hits.current(), Some(under));
    }

    // Text highlights on the thumbnails.

    /// The thumbnail of `page` drawn last frame.
    fn sidebar_thumb(h: &Harness, page: usize) -> Rect {
        h.app
            .sidebar_view
            .drawn()
            .iter()
            .find_map(|&(drawn, rect)| (drawn == page).then_some(rect))
            .unwrap_or_else(|| panic!("page {page} is not drawn: {:?}", drawn_pages(h)))
    }

    /// The rectangles of `colour` painted inside `thumb` last frame.
    fn marks_in(h: &Harness, thumb: Rect, colour: Color32) -> Vec<Rect> {
        filled_with(h, colour)
            .into_iter()
            .filter(|mark| thumb.contains(mark.center()))
            .collect()
    }

    #[test]
    fn sidebar_paints_highlights_on_thumbnails() {
        let (mut h, _) = selecting();
        h.press(egui::Key::F9, Modifiers::NONE);
        h.until(|h| drawn_pages(h).contains(&0));
        let dark = h.ctx.global_style().visuals.dark_mode;
        let fill = select::highlight_fill(HighlightColour::Yellow, dark);
        assert!(
            marks_in(&h, sidebar_thumb(&h, 0), fill).is_empty(),
            "a mark before the highlight was made"
        );

        h.app.annotations.add(Annotation::new(
            Caret { page: 0, char: 0 },
            Caret { page: 0, char: 7 },
            HighlightColour::Yellow,
        ));
        h.frames(2, vec![]);
        let thumb = sidebar_thumb(&h, 0);
        let marks = marks_in(&h, thumb, fill);
        assert_eq!(marks.len(), 1, "{marks:?}");

        // Scaled from the highlight's page-point rectangle, as on the page.
        let noido_core::PageTextState::Known(text) = h.app.texts.get(0) else {
            panic!("page 0's text is not known");
        };
        let area = text.rects(0..7)[0];
        let scale = thumb.width() / 612.0;
        let expected =
            thumb.min + vec2(area.x + area.width / 2.0, area.y + area.height / 2.0) * scale;
        assert!(
            (marks[0].center() - expected).length() < 0.5,
            "{} is not at {expected:?}",
            marks[0].center()
        );
        let expected_size = vec2(area.width, area.height) * scale;
        assert!(
            (marks[0].size() - expected_size).length() < 0.5,
            "{:?} is not {expected_size:?}",
            marks[0].size()
        );
    }

    #[test]
    fn sidebar_paints_a_highlight_across_pages_on_each_thumbnail() {
        let (mut h, engine) = selecting();
        h.press(egui::Key::F9, Modifiers::NONE);
        h.until(|h| drawn_pages(h).contains(&1));
        h.app.annotations.add(Annotation::new(
            Caret { page: 0, char: 5 },
            Caret { page: 1, char: 3 },
            HighlightColour::Blue,
        ));
        h.until(|h| matches!(h.app.texts.get(1), noido_core::PageTextState::Known(_)));
        h.frames(2, vec![]);
        let dark = h.ctx.global_style().visuals.dark_mode;
        let fill = select::highlight_fill(HighlightColour::Blue, dark);
        for page in 0..2 {
            let thumb = sidebar_thumb(&h, page);
            assert!(
                !marks_in(&h, thumb, fill).is_empty(),
                "page {page} has no mark in {thumb:?}"
            );
        }
        // Both pages' text was asked for once; further frames add nothing.
        let calls = engine.calls();
        h.frames(5, vec![]);
        assert_eq!(engine.calls(), calls, "the sidebar asked for text again");
    }

    #[test]
    fn sidebar_waits_for_a_pages_text_before_marking_its_thumbnail() {
        let engine = TextEngine::new(&[&["the cat sat"], &["a dog"]]).gated();
        let mut h = searching(&engine);
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        h.app.annotations.add(Annotation::new(
            Caret { page: 0, char: 0 },
            Caret { page: 0, char: 7 },
            HighlightColour::Green,
        ));
        h.frames(2, vec![]);
        let dark = h.ctx.global_style().visuals.dark_mode;
        let fill = select::highlight_fill(HighlightColour::Green, dark);
        assert!(
            marks_in(&h, sidebar_thumb(&h, 0), fill).is_empty(),
            "a mark before the page's text arrived"
        );

        engine.open_gate();
        h.until(|h| matches!(h.app.texts.get(0), noido_core::PageTextState::Known(_)));
        h.frames(2, vec![]);
        assert!(
            !marks_in(&h, sidebar_thumb(&h, 0), fill).is_empty(),
            "no mark after the text arrived"
        );
    }

    #[test]
    fn search_results_show_no_thumbnail_marks() {
        let (mut h, _) = selecting();
        h.press(egui::Key::F9, Modifiers::NONE);
        h.until(|h| drawn_pages(h).contains(&0));
        h.app.annotations.add(Annotation::new(
            Caret { page: 0, char: 0 },
            Caret { page: 0, char: 7 },
            HighlightColour::Pink,
        ));
        h.frames(2, vec![]);
        let dark = h.ctx.global_style().visuals.dark_mode;
        let fill = select::highlight_fill(HighlightColour::Pink, dark);
        let in_sidebar = |h: &Harness| {
            filled_with(h, fill)
                .into_iter()
                .any(|mark| mark.max.x < h.app.sidebar.width)
        };
        assert!(in_sidebar(&h), "no mark in the sidebar to begin with");

        search_for(&mut h, "cat");
        h.frames(2, vec![]);
        assert!(h.app.sidebar_view.drawn().is_empty());
        assert!(!in_sidebar(&h), "a mark over the matches");
    }

    // ---- Search ----

    /// Letter pages with text: each page's lines, 12 pt glyphs 6 pt wide,
    /// lines 20 pt apart from y = 100, starting at x = 72. Counts `text`
    /// calls; with a gate, each `text` call waits until the gate opens (or,
    /// with `gate_pages`, each call for one of those pages).
    #[derive(Clone)]
    struct TextEngine {
        pages: Arc<Vec<Vec<String>>>,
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
            let mut glyphs = Vec::new();
            for (line, text) in self.pages[page].iter().enumerate() {
                let y = 100.0 + line as f32 * 20.0;
                for (i, c) in text.chars().enumerate() {
                    let x = 72.0 + i as f32 * 6.0;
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

    #[test]
    fn opening_extracts_only_visible_pages() {
        let engine = TextEngine::cats();
        let mut h = searching(&engine);
        h.frames(20, vec![]);
        let (_, top) = h.app.view.offset();
        let height = h.app.last_scroll.unwrap().inner.height();
        let visible = h.app.view.layout().visible_pages(top, top + height).len();
        assert!(visible > 0);
        // The opening read covers the visible pages as one batch: wait for the
        // batch, not for its first page, or the count below is a sample.
        h.until(|_| engine.calls() >= visible);
        h.frames(2, vec![]);
        assert_eq!(engine.calls(), visible);
    }

    /// The harness of [`searching`], keeping only `bytes` of page text.
    fn searching_with_text(engine: &TextEngine, bytes: usize) -> Harness {
        let searcher = engine.clone();
        Harness::build_with(Arc::new(engine.clone()), move |app| {
            let transforms = app.transforms.clone();
            app.with_searcher(TextSearcher::start(
                Arc::new(searcher),
                PdfBytes::default(),
                transforms,
                Box::new(|| {}),
            ))
            .with_text_budget(bytes)
        })
    }

    #[test]
    fn first_focus_reads_no_more_than_the_page_shown() {
        let engine = TextEngine::cats();
        let mut h = searching(&engine);
        h.frames(10, vec![]);
        let (_, top) = h.app.view.offset();
        let height = h.app.last_scroll.unwrap().inner.height();
        let visible = h.app.view.layout().visible_pages(top, top + height).len();
        assert!(visible > 0);
        // The batch is waited for, not sampled: a count taken part way through
        // would be overrun by the rest of it during the focus below.
        h.until(|_| engine.calls() >= visible);
        h.frames(2, vec![]);
        let shown = engine.calls();
        assert!(shown < 10, "opening read {shown} pages");
        // The field takes focus to be typed into; the reading is the walk's
        // work, when there is a query.
        focus_search(&mut h);
        h.frames(5, vec![]);
        h.frames(2, vec![]);
        assert_eq!(engine.calls(), shown, "focusing the field read the book");
    }

    /// Twelve hundred and eighty pages of prose: more text than the budget
    /// holds by an order of magnitude.
    fn prose() -> TextEngine {
        const LINE: &str = "the quick brown fox jumps over the lazy dog, and then it does it again";
        let page: [&str; 20] = [LINE; 20];
        let pages: Vec<&[&str]> = (0..1_280).map(|_| &page[..]).collect();
        TextEngine::new(&pages)
    }

    #[test]
    fn a_book_read_through_keeps_only_what_the_budget_holds() {
        let engine = prose();
        let mut h = searching_with_text(&engine, 1 << 20);
        h.until(|h| matches!(h.app.texts.get(0), PageTextState::Known(_)));
        go_to(&mut h, 40);
        h.until(|h| h.centre().page >= 40);
        h.frames(2, vec![]);
        let kept = h.app.texts.retained_bytes();
        assert!(
            kept <= 1 << 20,
            "{kept} bytes of text kept after forty pages, on a megabyte budget"
        );
        assert!(kept > 0, "the page on screen has no text");
    }

    #[test]
    fn a_search_leaves_the_app_holding_only_the_page_shown() {
        // The walk's own half — that it reads pages without keeping them —
        // is the text thread's, and the searcher tests pin it. This is the
        // app's: a query does not fill `Texts`, however many pages it reads.
        let engine = prose();
        let mut h = searching_with_text(&engine, 1 << 20);
        search_for(&mut h, "lazy");
        h.frames(2, vec![]);
        assert!(
            engine.calls() > 100,
            "the search read only {} pages",
            engine.calls()
        );
        let kept = h.app.texts.retained_bytes();
        assert!(
            kept <= 1 << 20,
            "{kept} bytes of text kept after searching, on a megabyte budget"
        );
        assert!(kept > 0, "the page on screen has no text");
    }

    #[test]
    fn a_copy_of_more_pages_than_the_budget_holds_finishes() {
        let engine = prose();
        // A megabyte holds about eighteen of these pages; the copy spans
        // sixty.
        let mut h = searching_with_text(&engine, 1 << 20);
        h.frames(2, vec![]);
        let selection = noido_core::Selection {
            anchor: noido_core::Spot::At(noido_core::Caret { page: 0, char: 0 }),
            focus: noido_core::Spot::At(noido_core::Caret { page: 60, char: 5 }),
        };
        h.app.select.selection = Some(selection);
        h.frames(1, vec![egui::Event::Copy]);
        // The copy needs every page of the selection at once, so the budget
        // has to give way rather than the copy re-reading for ever.
        h.until(|h| h.app.select.copy_pending.is_none());
        assert!(
            h.app.select.copy_pending.is_none(),
            "the copy of sixty pages never finished"
        );
        assert!(!h.copied.is_empty(), "nothing was copied");
        let calls = engine.calls();
        h.frames(10, vec![]);
        assert_eq!(
            engine.calls(),
            calls,
            "the text thread is still being read after the copy finished"
        );
    }

    #[test]
    fn text_of_a_page_out_of_reach_is_let_go() {
        let engine = TextEngine::cats();
        // Room for barely one page: only what is on screen stays.
        let mut h = searching_with_text(&engine, 200);
        h.until(|h| matches!(h.app.texts.get(0), PageTextState::Known(_)));
        go_to(&mut h, 3);
        h.until(|h| h.centre().page >= 3);
        h.until(|h| matches!(h.app.texts.get(3), PageTextState::Known(_)));
        h.frames(2, vec![]);
        assert!(
            matches!(h.app.texts.get(0), PageTextState::Unknown),
            "page 1's text stayed with the reader on page {}",
            h.centre().page
        );
        assert!(
            matches!(h.app.texts.get(3), PageTextState::Known(_)),
            "the page on screen lost its text"
        );

        // Back to it: read again, since the thread was told to forget it.
        let calls = engine.calls();
        while h.centre().page > 0 {
            h.press(egui::Key::PageUp, Modifiers::NONE);
        }
        h.until(|h| matches!(h.app.texts.get(0), PageTextState::Known(_)));
        assert!(
            engine.calls() > calls,
            "page 1's text came back without being read again"
        );
    }

    #[test]
    fn reload_brings_new_searcher() {
        let engine = TextEngine::cats();
        let mut h = searching(&engine);
        h.frames(5, vec![]);
        // Let the pages on screen arrive first: a read asked for before the
        // reload can be served after it and look like a new read.
        let arrived = |h: &Harness| {
            let mut visible = pages_shown(h);
            !visible.is_empty()
                && visible.all(|p| matches!(h.app.texts.get(p), PageTextState::Known(_)))
        };
        h.until(arrived);
        assert!(arrived(&h), "the pages on screen never got their text");
        let old = engine.calls();
        let new = TextEngine::cats();
        h.reload(Arc::new(new.clone()), recompiled_key());
        // A query is read by the new version's thread; the old one is not
        // asked again.
        search_for(&mut h, "cat");
        assert!(
            new.calls() >= 10,
            "the new version was searched on {} pages",
            new.calls()
        );
        assert_eq!(engine.calls(), old, "the old version was read again");
    }

    /// Types `text` into the search field and waits for the search to finish.
    fn search_for(h: &mut Harness, text: &str) {
        focus_search(h);
        h.typed(text);
        let done = |h: &Harness| {
            h.app.search_state.searched() == Some(text) && h.app.search_state.finished()
        };
        h.until(done);
        assert!(done(h), "search never finished");
    }

    #[test]
    fn typing_searches_after_delay() {
        let engine = TextEngine::cats();
        let mut h = searching(&engine);
        focus_search(&mut h);
        h.typed("cat");
        h.frames(5, vec![]);
        assert_eq!(h.app.search_state.searched(), None);
        h.frames(15, vec![]);
        assert_eq!(h.app.search_state.searched(), Some("cat"));
    }

    #[test]
    fn first_hit_is_jumped_to_once() {
        let engine = TextEngine::cats();
        let mut h = searching(&engine);
        search_for(&mut h, "cat");
        assert_eq!(h.app.search_state.hits.len(), 2);
        assert_eq!(h.app.search_state.hits.current(), Some(0));
        assert_eq!(h.app.view.centre_page(), Some(2));
        assert_eq!(h.app.search_state.first(), search::First::Done);
    }

    #[test]
    fn search_starts_at_current_page() {
        let engine = TextEngine::cats();
        let mut h = searching(&engine);
        go_to(&mut h, 5);
        search_for(&mut h, "cat");
        assert_eq!(h.app.search_state.hits.current(), Some(1));
        assert_eq!(h.app.view.centre_page(), Some(7));
    }

    #[test]
    fn reader_move_cancels_pending_jump() {
        let engine = TextEngine::cats().gated();
        let mut h = searching(&engine);
        focus_search(&mut h);
        h.typed("cat");
        h.frames(20, vec![]);
        assert_eq!(h.app.search_state.searched(), Some("cat"));
        h.press(egui::Key::PageDown, Modifiers::NONE);
        h.frames(3, vec![]);
        let offset = h.app.view.offset();
        engine.open_gate();
        h.until(|h| h.app.search_state.finished());
        h.frames(3, vec![]);
        assert_eq!(h.app.search_state.hits.len(), 2);
        assert_eq!(h.app.view.offset(), offset);
        assert_eq!(h.app.search_state.hits.current(), None);
    }

    #[test]
    fn stale_generation_is_ignored() {
        let engine = TextEngine::cats();
        let mut h = searching(&engine);
        search_for(&mut h, "a");
        h.typed("t");
        h.until(|h| h.app.search_state.searched() == Some("at") && h.app.search_state.finished());
        // "cat", "sat" on page 2, "cat" on page 7.
        let hits = &h.app.search_state.hits;
        assert_eq!(hits.len(), 3);
        for i in 0..3 {
            assert_eq!(hits.get(i).unwrap().text.range.len(), 2);
        }
    }

    #[test]
    fn typing_keeps_sidebar_hidden_after_f9() {
        let engine = TextEngine::cats();
        let mut h = searching(&engine);
        focus_search(&mut h);
        h.typed("c");
        h.frames(2, vec![]);
        assert!(h.app.sidebar.open);
        h.press(egui::Key::F9, Modifiers::NONE);
        assert!(!h.app.sidebar.open);
        h.typed("a");
        h.frames(20, vec![]);
        assert!(!h.app.sidebar.open);
    }

    #[test]
    fn esc_clears_search_and_keeps_focus() {
        let engine = TextEngine::cats();
        let mut h = searching(&engine);
        search_for(&mut h, "cat");
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(h.app.search, "");
        assert!(h.app.search_state.hits.is_empty());
        assert_eq!(h.app.search_state.searched(), None);
        assert!(h.ctx.text_edit_focused());
        assert!(h.app.sidebar.open);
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

    #[test]
    fn tabs_show_labels() {
        let h = sidebar_on(Arc::new(BlankEngine));
        let texts = h.texts();
        for label in ["Pages", "Pins", "Outline", "Search"] {
            assert!(texts.iter().any(|t| t == label), "{label}: {texts:?}");
        }
        let rects = h.app.sidebar_view.tab_rects().to_vec();
        assert_eq!(rects.len(), 4);
        // The narrowest width is checked in
        // `four_tabs_fit_their_shares_at_the_narrowest_sidebar`.
        // The active tab is filled with the selection colour.
        let fill = h.ctx.global_style().visuals.selection.bg_fill;
        let (_, pages) = h.app.sidebar_view.tab_rects()[0];
        assert!(h.shapes.iter().any(|c| {
            matches!(&c.shape, egui::Shape::Rect(r) if r.fill == fill && pages.contains_rect(r.rect))
        }));
        let (_, outline) = *h
            .app
            .sidebar_view
            .tab_rects()
            .iter()
            .find(|(tab, _)| *tab == SidebarTab::Outline)
            .expect("an Outline tab");
        assert!(!h.shapes.iter().any(|c| {
            matches!(&c.shape, egui::Shape::Rect(r) if r.fill == fill && outline.contains_rect(r.rect))
        }));
    }

    #[test]
    fn clicking_a_tab_switches() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        click_tab(&mut h, SidebarTab::Outline);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Outline);
        assert_eq!(h.app.sidebar.last, SidebarTab::Outline);
        assert!(h.app.sidebar_view.drawn().is_empty());
        click_tab(&mut h, SidebarTab::Thumbnails);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Thumbnails);
        assert!(!h.app.sidebar_view.drawn().is_empty());
    }

    #[test]
    fn search_goes_to_results_and_clearing_returns() {
        let mut h = searching(&more_cats());
        h.press(egui::Key::F9, Modifiers::NONE);
        click_tab(&mut h, SidebarTab::Outline);
        search_for(&mut h, "cat");
        h.frames(2, vec![]);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
        assert!(!h.app.sidebar_view.result_rows().is_empty());
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Outline);
        assert!(h.app.sidebar_view.result_rows().is_empty());
    }

    #[test]
    fn new_query_from_another_tab_goes_to_results() {
        let mut h = searching(&more_cats());
        h.press(egui::Key::F9, Modifiers::NONE);
        search_for(&mut h, "cat");
        click_tab(&mut h, SidebarTab::Thumbnails);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Thumbnails);
        h.app.search = "dog".into();
        h.until(|h| h.app.search_state.searched() == Some("dog") && h.app.search_state.finished());
        h.frames(2, vec![]);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
    }

    #[test]
    fn stepping_hits_from_another_tab_stays() {
        let mut h = searching(&more_cats());
        h.press(egui::Key::F9, Modifiers::NONE);
        search_for(&mut h, "cat");
        click_tab(&mut h, SidebarTab::Thumbnails);
        let before = current(&h);
        h.press(egui::Key::F3, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_ne!(current(&h), before);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Thumbnails);
    }

    #[test]
    fn search_stays_while_on_another_tab() {
        let mut h = searching(&more_cats());
        h.press(egui::Key::F9, Modifiers::NONE);
        search_for(&mut h, "cat");
        let hits = h.app.search_state.hits.len();
        click_tab(&mut h, SidebarTab::Outline);
        h.frames(3, vec![]);
        assert_eq!(h.app.search_state.searched(), Some("cat"));
        assert_eq!(h.app.search_state.hits.len(), hits);
        assert!(hits > 0);
        click_tab(&mut h, SidebarTab::Results);
        assert!(!h.app.sidebar_view.result_rows().is_empty());
    }

    #[test]
    fn reload_rerunning_the_search_does_not_switch() {
        let mut h = searching(&more_cats());
        h.press(egui::Key::F9, Modifiers::NONE);
        search_for(&mut h, "cat");
        click_tab(&mut h, SidebarTab::Thumbnails);
        h.reload(Arc::new(more_cats()), recompiled_key());
        h.until(|h| h.app.search_state.finished() && !h.app.search_state.hits.is_empty());
        h.frames(2, vec![]);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Thumbnails);
    }

    /// A reload during the typing delay searches the new text, a new
    /// query, so it shows the results as the delay would have.
    #[test]
    fn reload_while_typing_goes_to_results() {
        let mut h = searching(&more_cats());
        h.press(egui::Key::F9, Modifiers::NONE);
        search_for(&mut h, "cat");
        click_tab(&mut h, SidebarTab::Thumbnails);
        focus_search(&mut h);
        h.typed("dog");
        assert_eq!(h.app.search_state.searched(), Some("cat"));
        h.reload(Arc::new(more_cats()), recompiled_key());
        assert_eq!(h.app.search_state.searched(), Some("dog"));
        h.frames(2, vec![]);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
    }

    /// A reload during the typing delay with blank text clears the
    /// search, so the tab before the results returns, as the delay does.
    #[test]
    fn reload_while_typing_blank_returns_from_results() {
        let mut h = searching(&more_cats());
        h.press(egui::Key::F9, Modifiers::NONE);
        click_tab(&mut h, SidebarTab::Thumbnails);
        search_for(&mut h, "cat");
        h.frames(2, vec![]);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
        focus_search(&mut h);
        h.typed("  ");
        assert_eq!(h.app.search_state.searched(), Some("cat"));
        h.reload(Arc::new(more_cats()), recompiled_key());
        assert_eq!(h.app.search_state.searched(), None);
        h.frames(2, vec![]);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Thumbnails);
    }

    #[test]
    fn results_tab_without_a_search_says_so() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        click_tab(&mut h, SidebarTab::Results);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
        assert!(h.texts().iter().any(|t| t == "No search"));
        assert_eq!(h.app.sidebar.last, SidebarTab::Thumbnails);
    }

    #[test]
    fn thumbnails_not_drawn_off_the_tab() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        click_tab(&mut h, SidebarTab::Thumbnails);
        assert!(!h.app.sidebar_view.drawn().is_empty());
        click_tab(&mut h, SidebarTab::Outline);
        h.frames(3, vec![]);
        assert!(h.app.sidebar_view.drawn().is_empty());
        click_tab(&mut h, SidebarTab::Thumbnails);
        assert!(!h.app.sidebar_view.drawn().is_empty());
    }

    #[test]
    fn search_with_closed_sidebar_then_esc_twice() {
        let mut h = searching(&more_cats());
        h.app.sidebar.choose(SidebarTab::Outline);
        assert!(!h.app.sidebar.open);
        search_for(&mut h, "cat");
        h.frames(2, vec![]);
        assert!(h.app.sidebar.open);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Results);
        assert!(!h.app.sidebar_view.result_rows().is_empty());
        // Results are not what is saved.
        assert_eq!(h.app.doc_state().unwrap().sidebar.last, SidebarTab::Outline);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(!h.app.sidebar.open);
        assert_eq!(h.app.sidebar.tab, SidebarTab::Outline);
        assert_eq!(h.app.doc_state().unwrap().sidebar.last, SidebarTab::Outline);
    }

    #[test]
    fn reload_reruns_search_without_moving() {
        let engine = TextEngine::cats();
        let mut h = searching(&engine);
        search_for(&mut h, "cat");
        let offset = h.app.view.offset();
        let mut pages: Vec<&[&str]> = vec![&["a dog"]; 10];
        pages[4] = &["cat"];
        pages[8] = &["cat"];
        h.reload(Arc::new(TextEngine::new(&pages)), recompiled_key());
        h.until(|h| h.app.search_state.finished() && !h.app.search_state.hits.is_empty());
        h.frames(2, vec![]);
        let hits = &h.app.search_state.hits;
        let found: Vec<usize> = (0..hits.len()).map(|i| hits.get(i).unwrap().page).collect();
        assert_eq!(found, [4, 8]);
        assert_eq!(hits.current(), Some(0));
        assert_eq!(h.app.view.offset(), offset);
    }

    /// A reload during the typing delay searches the new text, which has
    /// never jumped, so it jumps to its first hit as the delay would have.
    #[test]
    fn reload_while_typing_jumps_to_new_text() {
        let mut h = searching(&TextEngine::cats());
        search_for(&mut h, "cat");
        assert_eq!(h.app.view.centre_page(), Some(2));
        h.typed(" sat");
        let mut pages: Vec<&[&str]> = vec![&["a dog"]; 10];
        pages[2] = &["a cat"];
        pages[6] = &["the cat sat"];
        h.reload(Arc::new(TextEngine::new(&pages)), recompiled_key());
        assert_eq!(h.app.search_state.searched(), Some("cat sat"));
        h.until(|h| h.app.search_state.finished() && !h.app.search_state.hits.is_empty());
        h.frames(3, vec![]);
        assert_eq!(current(&h), Some(0));
        assert_eq!(h.app.view.centre_page(), Some(6));
    }

    /// A reload while the query's search is still on its way to the first
    /// hit keeps that search's jump: the hit, when it comes, is gone to.
    #[test]
    fn reload_before_first_hit_keeps_the_jump() {
        let engine = TextEngine::cats().gated();
        let mut h = searching(&engine);
        focus_search(&mut h);
        h.typed("cat");
        h.frames(20, vec![]);
        assert_eq!(h.app.search_state.searched(), Some("cat"));
        assert_eq!(h.app.search_state.hits.current(), None);
        let offset = h.app.view.offset();
        let mut pages: Vec<&[&str]> = vec![&["a dog"]; 10];
        pages[6] = &["the cat sat"];
        let reloaded = TextEngine::new(&pages).gated();
        h.reload(Arc::new(reloaded.clone()), recompiled_key());
        h.frames(3, vec![]);
        assert_eq!(h.app.view.offset(), offset);
        reloaded.open_gate();
        h.until(|h| h.app.search_state.finished() && !h.app.search_state.hits.is_empty());
        h.frames(3, vec![]);
        assert_eq!(current(&h), Some(0));
        assert_eq!(h.app.view.centre_page(), Some(6));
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

    #[test]
    fn enter_goes_to_next_hit_and_wraps() {
        let mut h = searching(&more_cats());
        search_for(&mut h, "cat");
        assert_eq!(current(&h), Some(0));
        h.press(egui::Key::Enter, Modifiers::NONE);
        assert_eq!(current(&h), Some(1));
        h.frames(1, vec![]);
        assert!(h.ctx.text_edit_focused(), "Enter keeps the field focused");
        h.press(egui::Key::Enter, Modifiers::NONE);
        h.press(egui::Key::Enter, Modifiers::NONE);
        assert_eq!(current(&h), Some(3));
        assert_eq!(h.app.view.centre_page(), Some(7));
        h.press(egui::Key::Enter, Modifiers::NONE);
        assert_eq!(current(&h), Some(0));
    }

    #[test]
    fn shift_enter_goes_back() {
        let mut h = searching(&more_cats());
        search_for(&mut h, "cat");
        h.press(egui::Key::Enter, Modifiers::SHIFT);
        assert_eq!(current(&h), Some(3));
        h.press(egui::Key::Enter, Modifiers::SHIFT);
        assert_eq!(current(&h), Some(2));
    }

    #[test]
    fn mod_g_and_f3_outside_field() {
        let mut h = searching(&more_cats());
        search_for(&mut h, "cat");
        h.click(pos2(600.0, 500.0));
        assert!(!h.ctx.text_edit_focused());
        h.press(egui::Key::G, Modifiers::COMMAND);
        assert_eq!(current(&h), Some(1));
        h.press(egui::Key::F3, Modifiers::NONE);
        assert_eq!(current(&h), Some(2));
        h.press(egui::Key::G, Modifiers::COMMAND | Modifiers::SHIFT);
        assert_eq!(current(&h), Some(1));
        h.press(egui::Key::F3, Modifiers::SHIFT);
        assert_eq!(current(&h), Some(0));
    }

    /// A step during the typing delay searches the new text at once and
    /// goes to its first hit, not to the old query's next one.
    fn step_while_typing_searches_new_text(key: egui::Key, modifiers: Modifiers) {
        let mut h = searching(&TextEngine::cats());
        search_for(&mut h, "cat");
        assert_eq!(h.app.view.centre_page(), Some(2));
        // "cat sat" is only on page 2; the old query's next hit, and its
        // previous one wrapping round, are on 7.
        h.typed(" sat");
        h.press(key, modifiers);
        assert_eq!(h.app.view.centre_page(), Some(2), "went to an old hit");
        assert_eq!(h.app.search_state.searched(), Some("cat sat"));
        h.until(|h| h.app.search_state.finished());
        h.frames(3, vec![]);
        assert_eq!(h.app.search_state.hits.len(), 1);
        assert_eq!(current(&h), Some(0));
        assert_eq!(h.app.view.centre_page(), Some(2));
    }

    #[test]
    fn enter_while_typing_searches_new_text() {
        step_while_typing_searches_new_text(egui::Key::Enter, Modifiers::NONE);
    }

    #[test]
    fn f3_while_typing_searches_new_text() {
        step_while_typing_searches_new_text(egui::Key::F3, Modifiers::NONE);
    }

    /// Back goes to the new text's hit before the current page, here
    /// wrapping round to its only one, not to the old query's previous hit.
    #[test]
    fn shift_enter_while_typing_searches_new_text() {
        step_while_typing_searches_new_text(egui::Key::Enter, Modifiers::SHIFT);
    }

    /// A step typed into the delay from page `from` of [`more_cats`]:
    /// where it lands once the search is done, page and hit.
    fn step_while_typing_from(
        from: usize,
        key: egui::Key,
        modifiers: Modifiers,
    ) -> (Option<usize>, Option<usize>) {
        let mut h = searching(&more_cats());
        go_to(&mut h, from);
        assert_eq!(h.app.view.centre_page(), Some(from));
        focus_search(&mut h);
        h.typed("cat");
        h.press(key, modifiers);
        assert_eq!(h.app.search_state.searched(), Some("cat"));
        h.until(|h| h.app.search_state.finished());
        h.frames(3, vec![]);
        (h.app.view.centre_page(), current(&h))
    }

    /// Back during the delay goes to the last hit before the current
    /// page, where a step back from the delayed search's jump would go.
    #[test]
    fn shift_enter_while_typing_goes_to_last_hit_before() {
        assert_eq!(
            step_while_typing_from(5, egui::Key::Enter, Modifiers::SHIFT),
            (Some(2), Some(1))
        );
    }

    /// Before the first hit, back wraps round to the last, as a step back
    /// from the first hit does.
    #[test]
    fn shift_enter_while_typing_wraps_to_last_hit() {
        assert_eq!(
            step_while_typing_from(1, egui::Key::Enter, Modifiers::SHIFT),
            (Some(7), Some(3))
        );
    }

    #[test]
    fn shift_f3_while_typing_goes_to_last_hit_before() {
        assert_eq!(
            step_while_typing_from(5, egui::Key::F3, Modifiers::SHIFT),
            (Some(2), Some(1))
        );
    }

    #[test]
    fn enter_while_typing_goes_to_first_hit_from_page() {
        assert_eq!(
            step_while_typing_from(5, egui::Key::Enter, Modifiers::NONE),
            (Some(5), Some(2))
        );
    }

    /// Twenty pages, "cat" on pages 1, 3, 5 and 10, page 18's text gated.
    fn gated_cats() -> TextEngine {
        let mut pages: Vec<&[&str]> = vec![&["a dog"]; 20];
        for page in [1, 3, 5, 10] {
            pages[page] = &["one cat"];
        }
        TextEngine::new(&pages).gated_pages(&[18])
    }

    /// The page of the current hit.
    fn current_hit_page(h: &Harness) -> Option<usize> {
        let hits = &h.app.search_state.hits;
        hits.current().and_then(|i| hits.get(i)).map(|hit| hit.page)
    }

    /// On page 3 of [`gated_cats`], "cat" typed and stepped back from
    /// during the delay: the search waits at page 18 with the hits on 3,
    /// 5 and 10 in, the step back to page 1 still to come.
    fn back_pending(engine: &TextEngine) -> Harness {
        let mut h = searching(engine);
        go_to(&mut h, 3);
        assert_eq!(h.app.view.centre_page(), Some(3));
        focus_search(&mut h);
        h.typed("cat");
        h.press(egui::Key::Enter, Modifiers::SHIFT);
        h.until(|h| h.app.search_state.hits.len() == 3);
        assert!(!h.app.search_state.finished());
        assert_eq!(h.app.search_state.first(), search::First::Back);
        h
    }

    /// A second step while the first one back waits is the reader's pick:
    /// the search finishing does not take the view away from it.
    #[test]
    fn second_step_drops_pending_back() {
        let engine = gated_cats();
        let mut h = back_pending(&engine);
        h.press(egui::Key::Enter, Modifiers::SHIFT);
        assert_eq!(current_hit_page(&h), Some(3));
        engine.open_gate();
        h.until(|h| h.app.search_state.finished());
        h.frames(3, vec![]);
        assert_eq!(current_hit_page(&h), Some(3));
        assert_eq!(h.app.view.centre_page(), Some(3));
    }

    /// So is a click on a result while the step back waits.
    #[test]
    fn click_on_result_drops_pending_back() {
        let engine = gated_cats();
        let mut h = back_pending(&engine);
        h.frames(2, vec![]);
        let (_, row) = h.app.sidebar_view.result_rows()[2];
        h.click(row.center());
        h.frames(2, vec![]);
        assert_eq!(current_hit_page(&h), Some(10));
        engine.open_gate();
        h.until(|h| h.app.search_state.finished());
        h.frames(3, vec![]);
        assert_eq!(current_hit_page(&h), Some(10));
        assert_eq!(h.app.view.centre_page(), Some(10));
    }

    /// The reader moving while the step back waits drops it, as it drops
    /// a jump.
    #[test]
    fn reader_move_cancels_pending_back() {
        let engine = gated_cats();
        let mut h = back_pending(&engine);
        h.press(egui::Key::PageDown, Modifiers::NONE);
        h.frames(3, vec![]);
        let offset = h.app.view.offset();
        engine.open_gate();
        h.until(|h| h.app.search_state.finished());
        h.frames(3, vec![]);
        assert_eq!(h.app.view.offset(), offset);
        assert_eq!(current(&h), None);
    }

    /// A reload while the step back waits keeps it: the re-run search,
    /// when done, goes to the last hit before the page.
    #[test]
    fn reload_keeps_pending_back() {
        let engine = gated_cats();
        let mut h = back_pending(&engine);
        let reloaded = gated_cats();
        reloaded.open_gate();
        h.reload(Arc::new(reloaded), recompiled_key());
        engine.open_gate();
        h.until(|h| h.app.search_state.finished());
        h.frames(3, vec![]);
        assert_eq!(current_hit_page(&h), Some(1));
        assert_eq!(h.app.view.centre_page(), Some(1));
    }

    /// A step on a field emptied in the same frame clears the search
    /// rather than stepping through the old hits.
    #[test]
    fn step_on_emptied_field_clears_search() {
        let mut h = searching(&TextEngine::cats());
        search_for(&mut h, "cat");
        assert_eq!(h.app.view.centre_page(), Some(2));
        let key = |key, pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let mut events = Vec::new();
        for _ in 0.."cat".len() {
            events.extend([
                key(egui::Key::Backspace, true),
                key(egui::Key::Backspace, false),
            ]);
        }
        events.extend([key(egui::Key::Enter, true), key(egui::Key::Enter, false)]);
        h.frames(1, events);
        assert_eq!(h.app.search, "");
        assert_eq!(h.app.view.centre_page(), Some(2), "went to an old hit");
        assert_eq!(h.app.search_state.searched(), None);
        assert!(h.app.search_state.hits.is_empty());
    }

    #[test]
    fn next_after_scrolling_goes_from_view() {
        let mut h = searching(&more_cats());
        search_for(&mut h, "cat");
        go_to(&mut h, 6);
        h.press(egui::Key::G, Modifiers::COMMAND);
        assert_eq!(current(&h), Some(3));
        let top = h.app.view.offset().1;
        let bottom = top + h.app.view.viewport_size().1;
        assert!(h.app.view.layout().visible_pages(top, bottom).contains(&7));
    }

    #[test]
    fn previous_after_scrolling_goes_from_view() {
        let mut h = searching(&more_cats());
        search_for(&mut h, "cat");
        go_to(&mut h, 6);
        h.press(egui::Key::G, Modifiers::COMMAND | Modifiers::SHIFT);
        // The last hit starting above the view's bottom: page 5's, or page
        // 6's view reaches page 7's top.
        let page = h
            .app
            .search_state
            .hits
            .get(current(&h).unwrap())
            .unwrap()
            .page;
        assert!(page == 5 || page == 7, "{page}");
        assert_ne!(current(&h), Some(1));
    }

    #[test]
    fn next_without_hits_does_nothing() {
        let mut h = searching(&more_cats());
        let offset = h.app.view.offset();
        h.press(egui::Key::G, Modifiers::COMMAND);
        h.press(egui::Key::F3, Modifiers::SHIFT);
        assert_eq!(current(&h), None);
        assert_eq!(h.app.view.offset(), offset);
        search_for(&mut h, "zebra");
        h.press(egui::Key::Enter, Modifiers::NONE);
        assert_eq!(current(&h), None);
    }

    #[test]
    fn next_in_paged_mode_flips_to_hit() {
        let mut h = searching(&more_cats());
        h.press(egui::Key::C, Modifiers::NONE);
        assert!(!h.app.view.continuous());
        search_for(&mut h, "cat");
        assert_eq!(h.app.view.current_spread(), Some(2));
        h.press(egui::Key::G, Modifiers::COMMAND);
        h.press(egui::Key::G, Modifiers::COMMAND);
        assert_eq!(h.app.view.current_spread(), Some(5));
    }

    #[test]
    fn mod_f_selects_existing_text() {
        let mut h = searching(&more_cats());
        search_for(&mut h, "cat");
        h.click(pos2(600.0, 500.0));
        focus_search(&mut h);
        h.typed("dog");
        assert_eq!(h.app.search, "dog");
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

    #[test]
    fn highlights_drawn_for_visible_hits() {
        let mut h = searching(&more_cats());
        search_for(&mut h, "cat");
        h.frames(2, vec![]);
        let warning = h.theme().palette(egui::Theme::Dark).warning;
        let current = filled(&h, search::current_fill(warning));
        assert_eq!(current.len(), 1, "{current:?}");
        // "a cat": "cat" is chars 2..5 of the first line, at 72 + 2 × 6 pt.
        let scale = h.app.view.scale();
        assert!(
            (current[0].width() - 18.0 * scale).abs() < 1.0,
            "{current:?}"
        );
        assert!(
            (current[0].height() - 12.0 * scale).abs() < 1.0,
            "{current:?}"
        );
        let others = filled(&h, search::highlight_fill(warning));
        assert!(!others.is_empty());
        assert!(others.iter().all(|r| r.min.y > current[0].min.y));
    }

    #[test]
    fn sidebar_shows_results_while_text() {
        let mut h = searching(&more_cats());
        search_for(&mut h, "cat");
        h.frames(2, vec![]);
        assert!(h.app.sidebar.open);
        assert!(h.app.sidebar_view.drawn().is_empty(), "thumbnails drawn");
        let rows: Vec<usize> = h
            .app
            .sidebar_view
            .result_rows()
            .iter()
            .map(|&(i, _)| i)
            .collect();
        assert_eq!(rows, [0, 1, 2, 3]);
    }

    #[test]
    fn click_on_result_goes_to_hit() {
        let mut h = searching(&more_cats());
        search_for(&mut h, "cat");
        h.frames(2, vec![]);
        let (_, row) = h.app.sidebar_view.result_rows()[3];
        h.click(row.center());
        h.frames(2, vec![]);
        assert_eq!(current(&h), Some(3));
        assert_eq!(h.app.view.centre_page(), Some(7));
    }

    #[test]
    fn results_follow_current_hit() {
        let pages: Vec<&[&str]> = vec![&["cat"]; 60];
        let mut h = searching(&TextEngine::new(&pages));
        search_for(&mut h, "cat");
        for _ in 0..40 {
            h.press(egui::Key::G, Modifiers::COMMAND);
        }
        h.frames(3, vec![]);
        assert_eq!(current(&h), Some(40));
        let rows = h.app.sidebar_view.result_rows();
        assert!(rows.iter().any(|&(i, _)| i == 40), "{rows:?}");
    }

    /// The list of matches scrolls with the same solid bar as the
    /// thumbnails: its cards beside it, in a groove, with a thin thumb, and
    /// a press in the groove scrolls.
    #[test]
    fn results_have_the_solid_bar() {
        let pages: Vec<&[&str]> = vec![&["cat"]; 60];
        let mut h = searching(&TextEngine::new(&pages)).solid_bars();
        search_for(&mut h, "cat");
        h.frames(3, vec![]);
        // Inside the panel's 1-point border on its right.
        let right = h.app.sidebar.width - 1.0;
        let groove = right - 17.0;
        let rows = h.app.sidebar_view.result_rows().to_vec();
        assert!(!rows.is_empty());
        for (index, row) in &rows {
            assert!(
                row.max.x <= groove + 0.5,
                "card {index} ends at {}, the bar starts at {groove}",
                row.max.x
            );
        }
        let grooves = strips(&h, groove, right);
        assert!(
            grooves.iter().any(|(top, bottom)| bottom - top > 500.0),
            "no groove: {grooves:?}"
        );
        assert_eq!(strips(&h, groove + 5.5, groove + 11.5).len(), 1, "no thumb");

        // Mid-groove: its outer few points are the sidebar's resize handle.
        let first = rows[0].0;
        h.click(pos2(groove + 8.5, 900.0));
        h.frames(3, vec![]);
        assert!(
            h.app.sidebar_view.result_rows()[0].0 > first,
            "a press in the groove did not scroll the matches"
        );
    }

    /// The matches' cards end left of the scroll bar when the list
    /// overflows, solid or floating, at the narrowest sidebar too; a list
    /// that fits gets the whole width.
    #[test]
    fn result_cards_leave_the_scroll_bar_clear() {
        for (solid, bar) in [(false, 12.0), (true, 17.0)] {
            for width in [None, Some(noido_core::SIDEBAR_MIN_WIDTH)] {
                let make = |count: usize| {
                    let pages: Vec<&[&str]> = vec![&["cat"]; count];
                    let mut h = searching(&TextEngine::new(&pages));
                    if solid {
                        h = h.solid_bars();
                    }
                    if let Some(width) = width {
                        h.app.sidebar.width = width;
                    }
                    search_for(&mut h, "cat");
                    h.frames(4, vec![]);
                    h
                };
                let h = make(60);
                let bar_left = h.app.sidebar.width - 1.0 - bar;
                let rows = h.app.sidebar_view.result_rows();
                assert!(rows.len() > 5, "{}", rows.len());
                for (index, row) in rows {
                    assert!(
                        row.max.x <= bar_left + 0.5,
                        "solid {solid}, {width:?}: card {index} ends at {}, the bar starts at {bar_left}",
                        row.max.x
                    );
                }
                let short = make(2);
                let rows = short.app.sidebar_view.result_rows();
                assert_eq!(rows.len(), 2);
                for (_, row) in rows {
                    let edge = short.app.sidebar.width - 1.0;
                    assert!(
                        row.max.x >= edge - 0.5,
                        "solid {solid}, {width:?}: a list that fits ends at {}",
                        row.max.x
                    );
                }
            }
        }
    }

    /// The cards' text keeps the panel's colours under the scrollbar role:
    /// the matched word is drawn in the strong text colour, whether the bars
    /// are solid (where the role makes egui's thumb colours transparent) or
    /// overlay.
    #[test]
    fn results_keep_their_text_colours_under_the_scrollbar_role() {
        for solid in [true, false] {
            let pages: Vec<&[&str]> = vec![&["cat"]; 60];
            let mut h = searching(&TextEngine::new(&pages));
            if solid {
                h = h.solid_bars();
            }
            search_for(&mut h, "cat");
            h.frames(3, vec![]);
            let strong = h.ctx.global_style().visuals.strong_text_color();
            let sidebar = h.app.sidebar.width;
            let colours: Vec<Color32> = h
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.pos.x < sidebar => Some(text),
                    _ => None,
                })
                .flat_map(|text| text.galley.job.sections.iter().map(|s| s.format.color))
                .collect();
            assert!(
                colours.contains(&strong),
                "solid {solid}: no match in {strong:?} among {colours:?}"
            );
            assert!(
                !colours.contains(&Color32::TRANSPARENT),
                "solid {solid}: invisible text"
            );
        }
    }

    /// A few matches need no bar: the cards take the whole width.
    #[test]
    fn few_results_need_no_solid_bar() {
        let mut h = searching(&more_cats()).solid_bars();
        search_for(&mut h, "cat");
        h.frames(3, vec![]);
        let right = h.app.sidebar.width - 1.0;
        for (index, row) in h.app.sidebar_view.result_rows() {
            assert_eq!(row.max.x, right, "card {index}");
        }
        assert!(strips(&h, right - 17.0, right).is_empty());
    }

    #[test]
    fn results_are_cards_of_one_height() {
        let mut h = searching(&more_cats());
        search_for(&mut h, "cat");
        h.frames(2, vec![]);
        let rows = h.app.sidebar_view.result_rows();
        assert!(rows.len() > 1, "{rows:?}");
        let font = egui::TextStyle::Body.resolve(&h.ctx.global_style());
        let body = h.ctx.fonts_mut(|fonts| fonts.row_height(&font));
        for &(_, row) in rows {
            assert_eq!(row.height(), rows[0].1.height());
            // A header and three lines of text.
            assert!(row.height() > 4.0 * body, "{} vs {body}", row.height());
        }
    }

    #[test]
    fn cleared_search_shows_thumbnails_again() {
        let mut h = searching(&more_cats());
        search_for(&mut h, "cat");
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(3, vec![]);
        assert!(h.app.sidebar_view.result_rows().is_empty());
        assert!(!h.app.sidebar_view.drawn().is_empty());
        let warning = h.theme().palette(egui::Theme::Dark).warning;
        assert!(filled(&h, search::highlight_fill(warning)).is_empty());
        assert!(filled(&h, search::current_fill(warning)).is_empty());
    }

    #[test]
    fn counter_and_status() {
        let mut h = searching(&more_cats());
        search_for(&mut h, "cat");
        assert_eq!(h.app.search_state.counter(), "1 of 4");
        search_for(&mut h, "zebra");
        assert_eq!(h.app.search_state.counter(), "No matches");
    }

    #[test]
    fn previous_in_dual_mode_finds_visible_right_page_hit() {
        let mut pages: Vec<&[&str]> = vec![&["a dog"]; 10];
        pages[5] = &["cat"];
        pages[9] = &["cat"];
        let mut h = searching(&TextEngine::new(&pages));
        h.press(egui::Key::C, Modifiers::NONE);
        h.press(egui::Key::D, Modifiers::NONE);
        search_for(&mut h, "cat");
        let spread = h.app.view.current_spread();
        let shown = h.app.view.layout().spread_pages(spread.unwrap());
        assert!(shown.contains(&5), "{shown:?}");
        h.click(pos2(600.0, 500.0));
        // A reader move that keeps the spread: next/previous go from the view.
        h.press(egui::Key::Minus, Modifiers::COMMAND);
        assert_eq!(h.app.view.current_spread(), spread);
        h.press(egui::Key::F3, Modifiers::SHIFT);
        assert_eq!(current(&h), Some(0), "the visible hit on page 5");
        h.press(egui::Key::Equals, Modifiers::COMMAND);
        assert_eq!(h.app.view.current_spread(), spread);
        h.press(egui::Key::F3, Modifiers::NONE);
        assert_eq!(current(&h), Some(0), "the visible hit on page 5");
    }

    #[test]
    fn thumbnails_keep_their_place_after_search() {
        let mut pages: Vec<&[&str]> = vec![&["a dog"]; 30];
        pages[25] = &["cat"];
        let mut h = searching(&TextEngine::new(&pages));
        h.press(egui::Key::F9, Modifiers::NONE);
        go_to(&mut h, 25);
        h.frames(5, vec![]);
        assert!(drawn_pages(&h).contains(&25));
        search_for(&mut h, "cat");
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(5, vec![]);
        assert!(drawn_pages(&h).contains(&25), "{:?}", drawn_pages(&h));
        assert_eq!(h.app.browse, None);
    }

    #[test]
    fn blank_query_is_no_search() {
        let mut h = searching(&TextEngine::cats());
        focus_search(&mut h);
        h.typed("  ");
        h.frames(20, vec![]);
        assert_eq!(h.app.search_state.searched(), None);
        assert_eq!(h.app.search_state.counter(), "");
        assert_eq!(h.app.search_state.status(10), "");
    }

    #[test]
    fn results_scroll_to_new_querys_first_hit() {
        let pages: Vec<&[&str]> = vec![&["cat"]; 60];
        let mut h = searching(&TextEngine::new(&pages));
        search_for(&mut h, "ca");
        h.frames(3, vec![]);
        wheel_sidebar(&mut h, -2000.0);
        assert!(
            !h.app
                .sidebar_view
                .result_rows()
                .iter()
                .any(|&(i, _)| i == 0)
        );
        h.typed("t");
        h.until(|h| h.app.search_state.searched() == Some("cat") && h.app.search_state.finished());
        h.frames(3, vec![]);
        assert_eq!(current(&h), Some(0));
        let rows = h.app.sidebar_view.result_rows();
        assert!(rows.iter().any(|&(i, _)| i == 0), "{rows:?}");
    }

    /// 200 pages, "cat" on pages 0 and 150.
    fn far_cats() -> TextEngine {
        let mut pages: Vec<&[&str]> = vec![&["a dog"]; 200];
        pages[0] = &["cat"];
        pages[150] = &["cat"];
        TextEngine::new(&pages)
    }

    #[test]
    fn next_hit_page_rendered_ahead() {
        let engine = far_cats();
        let mut h = searching(&engine);
        search_for(&mut h, "cat");
        assert_eq!(h.app.view.centre_page(), Some(0));
        h.until(|_| engine.rendered.lock().unwrap().contains(&150));
        assert!(engine.rendered.lock().unwrap().contains(&150));
        h.until(|h| h.app.textures.contains_key(&150));
        assert!(h.app.textures.contains_key(&150));
    }

    #[test]
    fn stepping_there_and_back_stays_sharp() {
        let engine = far_cats();
        let mut h = searching(&engine);
        search_for(&mut h, "cat");
        h.until(|h| h.app.textures.contains_key(&150));
        h.press(egui::Key::G, Modifiers::COMMAND);
        assert_eq!(h.app.view.centre_page(), Some(150));
        h.frames(10, vec![]);
        assert!(h.app.textures.contains_key(&0), "page 0 dropped");
        h.press(egui::Key::G, Modifiers::COMMAND);
        assert_eq!(h.app.view.centre_page(), Some(0));
        assert!(h.app.textures.contains_key(&150), "page 150 dropped");
    }

    #[test]
    fn without_search_only_the_window_is_kept() {
        let engine = far_cats();
        let mut h = searching(&engine);
        h.frames(30, vec![]);
        // The renderer drops a page outside the keep window before the engine
        // sees it, so the pages rendered say nothing about what was wanted
        // kept; this reads the window the app kept.
        h.until(|_| !engine.rendered.lock().unwrap().is_empty());
        h.frames(2, vec![]);
        let keep = h.app.renderer.keep();
        assert!(
            keep.extra.is_empty(),
            "kept outside the window: {:?}",
            keep.extra
        );
    }

    #[test]
    fn previous_hit_behind_the_prefetch_window_is_rendered() {
        let mut pages: Vec<&[&str]> = vec![&["a dog"]; 40];
        pages[20] = &["cat"];
        pages[26] = &["cat owl"];
        let engine = TextEngine::new(&pages);
        let mut h = searching(&engine);
        // A jump there, not scrolling past page 20.
        search_for(&mut h, "owl");
        assert_eq!(h.app.view.centre_page(), Some(26));
        assert!(!engine.rendered.lock().unwrap().contains(&20));
        search_for(&mut h, "cat");
        assert_eq!(h.app.view.centre_page(), Some(26));
        // Six pages behind: inside the keep window, outside the 3 behind
        // rendered ahead.
        h.until(|_| engine.rendered.lock().unwrap().contains(&20));
        assert!(engine.rendered.lock().unwrap().contains(&20));
    }

    #[test]
    fn dual_mode_renders_hit_spread_ahead() {
        let engine = far_cats();
        let mut h = searching(&engine);
        h.press(egui::Key::D, Modifiers::NONE);
        search_for(&mut h, "cat");
        let layout = h.app.view.layout();
        let spread = layout.spread_pages(layout.spread_of(150));
        h.until(|_| {
            let rendered = engine.rendered.lock().unwrap();
            spread.clone().all(|p| rendered.contains(&p))
        });
        let rendered = engine.rendered.lock().unwrap();
        assert!(spread.clone().all(|p| rendered.contains(&p)), "{spread:?}");
    }

    /// 200 pages; a link on page 0 jumps to page 150.
    fn far_link_engine() -> TextEngine {
        let mut pages: Vec<&[&str]> = vec![&["a dog"]; 200];
        pages[0] = &["first line", "second line"];
        TextEngine::new(&pages).with_links(
            0,
            vec![internal(
                vec![area(72.0, 90.0, 60.0, 12.0)],
                150,
                Some(300.0),
            )],
        )
    }

    #[test]
    fn history_target_kept_after_a_far_jump() {
        let engine = far_link_engine();
        let mut h = linking(&engine);
        h.until(|h| h.app.textures.contains_key(&0));
        click_link(&mut h, 0, 100.0, 96.0);
        assert_eq!(h.app.view.centre_page(), Some(150));
        go_to(&mut h, 155);
        h.frames(5, vec![]);
        assert!(
            h.app.textures.contains_key(&0),
            "page 0 dropped: {:?}",
            h.app.textures.keys().collect::<Vec<_>>()
        );
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        assert_eq!(h.app.view.centre_page(), Some(0));
    }

    #[test]
    fn forward_target_kept_after_going_back() {
        let engine = far_link_engine();
        let mut h = linking(&engine);
        h.until(|h| h.app.textures.contains_key(&0));
        click_link(&mut h, 0, 100.0, 96.0);
        h.until(|h| h.app.textures.contains_key(&150));
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        assert_eq!(h.app.view.centre_page(), Some(0));
        h.frames(5, vec![]);
        assert!(
            h.app.textures.contains_key(&150),
            "page 150 dropped: {:?}",
            h.app.textures.keys().collect::<Vec<_>>()
        );
        h.press(egui::Key::ArrowRight, Modifiers::ALT);
        assert_eq!(h.app.view.centre_page(), Some(150));
    }

    #[test]
    fn dual_mode_keeps_the_history_targets_spread() {
        let engine = far_link_engine();
        let mut h = linking(&engine);
        h.press(egui::Key::D, Modifiers::NONE);
        h.frames(2, vec![]);
        h.until(|h| {
            let layout = h.app.view.layout();
            let spread = layout.spread_pages(layout.spread_of(0));
            spread
                .clone()
                .all(|page| h.app.textures.contains_key(&page))
        });
        click_link(&mut h, 0, 100.0, 96.0);
        go_to(&mut h, 155);
        h.frames(5, vec![]);
        let layout = h.app.view.layout();
        let spread = layout.spread_pages(layout.spread_of(0));
        assert!(
            spread
                .clone()
                .all(|page| h.app.textures.contains_key(&page)),
            "{spread:?} dropped: {:?}",
            h.app.textures.keys().collect::<Vec<_>>()
        );
    }

    /// The pages the page view shows now.
    fn pages_shown(h: &Harness) -> std::ops::Range<usize> {
        let (_, top) = h.app.view.offset();
        let (_, height) = h.app.view.viewport_size();
        h.app.view.layout().visible_pages(top, top + height)
    }

    #[test]
    fn a_far_jump_keeps_the_pages_visible_beside_the_history_target() {
        let engine = WideEngine::default();
        let mut h = Harness::build_with(Arc::new(engine), |app| app);
        let band = pages_shown(&h);
        assert!(band.len() >= 3, "only {band:?} shown");
        h.until(|h| band.clone().all(|page| h.app.textures.contains_key(&page)));
        // A page jump, as an open or a wanted page asks for: leave, then go.
        h.app.arrival = Some((Target::Page(150), true));
        h.frames(3, vec![]);
        assert!(h.app.view.centre_page().is_some_and(|page| page >= 150));
        let kept: Vec<usize> = band
            .clone()
            .filter(|page| h.app.textures.contains_key(page))
            .collect();
        assert_eq!(
            kept,
            band.clone().collect::<Vec<_>>(),
            "dropped after the jump: {:?}",
            h.app.textures.keys().collect::<Vec<_>>()
        );
        // Back is sharp at once: nothing was dropped, so nothing re-renders.
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        assert!(
            band.clone().all(|page| h.app.textures.contains_key(&page)),
            "dropped on the way back: {:?}",
            h.app.textures.keys().collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_history_targets_band_is_kept_but_not_rendered_ahead() {
        let engine = WideEngine::default();
        let mut h = Harness::build_with(Arc::new(engine.clone()), |app| app);
        let band = pages_shown(&h);
        assert!(band.len() >= 3, "only {band:?} shown");
        h.until(|h| band.clone().all(|page| h.app.textures.contains_key(&page)));
        h.app.arrival = Some((Target::Page(150), true));
        h.frames(3, vec![]);
        // Zooming asks for every page the view keeps at the new scale. The
        // band stays kept, but the pages of it beyond the target's own spread
        // (which is prefetched) are never in the order asked for.
        let before = engine.rendered().len();
        let ctx = h.ctx.clone();
        h.app.apply(&ctx, None, Action::ZoomIn);
        h.frames(3, vec![]);
        let target = h.app.history.back_entries().last().expect("a Back target");
        let layout = h.app.view.layout();
        let page = target.page(&h.app.locations).unwrap();
        let requested = layout.spread_pages(layout.spread_of(page));
        let ahead: Vec<usize> = engine.rendered()[before..]
            .iter()
            .copied()
            .filter(|page| band.contains(page) && !requested.contains(page))
            .collect();
        assert!(ahead.is_empty(), "band rendered ahead: {ahead:?}");
    }

    #[test]
    fn stale_history_entry_survives_a_shorter_reload() {
        // An end-to-end guard on the reload-and-history path: the layout clamps
        // the stale page's spread, so the guard in `pages()` is not what makes
        // this pass. Its only extra effect is the dual/odd-left-false neighbour.
        let mut h = linking(&link_engine());
        click_link(&mut h, 0, 100.0, 96.0);
        assert_eq!(h.app.view.centre_page(), Some(5));
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        assert_eq!(h.app.view.centre_page(), Some(0));
        // A version with four pages: the Forward target, page 5, is gone.
        h.reload(Arc::new(SizedEngine::letter(4)), recompiled_key());
        h.frames(5, vec![]);
        assert_eq!(h.app.view.centre_page(), Some(0));
    }

    #[test]
    fn search_field_has_room_above_and_below_the_text() {
        let h = Harness::new();
        // egui's 20 pt, plus 2 pt above and below.
        assert_eq!(h.app.bar.search.height(), 24.0);
    }

    // ---- Links ----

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

    #[test]
    fn hand_over_a_link() {
        let mut h = linking(&link_engine());
        let at = screen_pos(&h, 0, 100.0, 96.0);
        hover_link(&mut h, at);
    }

    #[test]
    fn link_outlines_use_the_theme_link_colour() {
        let mut h = linking(&link_engine());
        let palette = h.theme().palette(egui::Theme::Dark);
        assert_eq!(h.ctx.global_style().visuals.hyperlink_color, palette.link);
        let at = screen_pos(&h, 0, 100.0, 96.0);
        hover_link(&mut h, at);
        assert!(!link_outlines(&h).is_empty());
    }

    #[test]
    fn grab_beside_a_link() {
        let mut h = linking(&link_engine());
        let at = screen_pos(&h, 0, 100.0, 96.0);
        hover_link(&mut h, at);
        let beside = screen_pos(&h, 0, 400.0, 600.0);
        h.frames(2, vec![Event::PointerMoved(beside)]);
        assert_eq!(h.cursor, egui::CursorIcon::Grab);
        assert!(link_outlines(&h).is_empty());
    }

    #[test]
    fn outline_drawn_around_every_area_of_hovered_link() {
        let mut h = linking(&link_engine());
        let at = screen_pos(&h, 0, 100.0, 306.0);
        hover_link(&mut h, at);
        let outlines = link_outlines(&h);
        assert_eq!(outlines.len(), 2, "{outlines:?}");
        let second = screen_pos(&h, 0, 72.0, 320.0);
        assert!(
            outlines.iter().any(|r| (r.min - second).length() < 4.0),
            "{outlines:?}"
        );
    }

    #[test]
    fn no_hand_over_scroll_bar_at_a_link() {
        let engine = TextEngine::new(&[&["text"] as &[&str]; 3]).with_links(
            0,
            vec![web(
                "https://page.example/",
                vec![area(0.0, 0.0, 612.0, 792.0)],
            )],
        );
        let mut h = linking(&engine);
        for _ in 0..3 {
            h.app.view.apply(Action::ZoomIn);
        }
        h.frames(2, vec![]);
        let at = screen_pos(&h, 0, 300.0, 300.0);
        hover_link(&mut h, at);
        let bar = scroll_bar_point(&h);
        assert!(h.app.view.layout().page_rect(0).unwrap().width > h.size.x);
        h.frames(3, vec![Event::PointerMoved(bar)]);
        assert_ne!(h.cursor, egui::CursorIcon::PointingHand);
    }

    #[test]
    fn topmost_of_overlapping_links_wins() {
        let mut h = linking(&link_engine());
        let at = screen_pos(&h, 0, 350.0, 430.0);
        hover_link(&mut h, at);
        h.until(|h| h.text_rect("https://y.example/").is_some());
        assert!(h.text_rect("https://y.example/").is_some());
        assert!(h.text_rect("https://x.example/").is_none());
    }

    #[test]
    fn hand_appears_when_links_arrive_under_still_pointer() {
        let engine = link_engine().gated_links();
        let mut h = linking(&engine);
        let at = screen_pos(&h, 0, 100.0, 96.0);
        h.frames(5, vec![Event::PointerMoved(at)]);
        assert_eq!(h.cursor, egui::CursorIcon::Grab);
        engine.open_link_gate();
        h.until(|h| h.cursor == egui::CursorIcon::PointingHand);
        assert_eq!(h.cursor, egui::CursorIcon::PointingHand);
    }

    #[test]
    fn web_link_shows_its_address() {
        let mut h = linking(&link_engine());
        let at = screen_pos(&h, 0, 100.0, 206.0);
        hover_link(&mut h, at);
        h.until(|h| h.text_rect("https://example.org/").is_some());
        assert!(h.text_rect("https://example.org/").is_some());
    }

    #[test]
    fn a_web_link_with_spaces_around_shows_its_address_as_it_opens() {
        let uri = " \thttps://example.org/\n";
        let engine = TextEngine::new(&[&["text"] as &[&str]; 3])
            .with_links(0, vec![web(uri, vec![area(72.0, 100.0, 100.0, 20.0)])]);
        let mut h = linking(&engine);
        let at = screen_pos(&h, 0, 100.0, 110.0);
        hover_link(&mut h, at);
        h.until(|h| h.text_rect("https://example.org/").is_some());
        assert!(h.text_rect("https://example.org/").is_some());
        assert!(h.text_rect(uri).is_none());
        h.click(at);
        h.frames(1, vec![]);
        assert_eq!(h.opened, vec!["https://example.org/".to_owned()]);
    }

    #[test]
    fn a_long_web_link_shows_the_start_of_its_address_and_opens_it_whole() {
        // Two bytes a letter, so a cut by bytes would split one.
        let uri = format!("https://example.org/{}", "å".repeat(500));
        let engine = TextEngine::new(&[&["text"] as &[&str]; 3])
            .with_links(0, vec![web(&uri, vec![area(72.0, 100.0, 100.0, 20.0)])]);
        let mut h = linking(&engine);
        let at = screen_pos(&h, 0, 100.0, 110.0);
        hover_link(&mut h, at);
        let shown = format!("{}…", uri.chars().take(200).collect::<String>());
        h.until(|h| h.text_rect(&shown).is_some());
        assert!(h.text_rect(&shown).is_some());
        assert!(h.text_rect(&uri).is_none());
        h.click(at);
        h.frames(1, vec![]);
        assert_eq!(h.opened, vec![uri]);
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

    #[test]
    fn click_on_internal_link_centres_target() {
        let mut h = linking(&link_engine());
        click_link(&mut h, 0, 100.0, 96.0);
        let target = screen_pos(&h, 5, 72.0, 300.0);
        let centre = h.app.last_scroll.unwrap().inner.center();
        assert!(
            (target.y - centre.y).abs() < 1.0,
            "{target:?} vs {centre:?}"
        );
    }

    #[test]
    fn click_sets_target_as_current_page() {
        let mut h = linking(&link_engine());
        click_link(&mut h, 0, 100.0, 96.0);
        assert_eq!(h.app.chosen, Some(5));
    }

    /// A harness on the link engine with the main menu open.
    fn linking_with_menu_open() -> Harness {
        let mut h = linking(&link_engine());
        h.until(|h| h.app.links.at(0, 100.0, 96.0).is_some());
        h.click(h.app.bar.menu.center());
        h.frames(2, vec![]);
        assert!(egui::Popup::is_any_open(&h.ctx), "menu not open");
        h
    }

    #[test]
    fn no_hand_or_outline_over_a_link_while_a_menu_is_open() {
        let mut h = linking_with_menu_open();
        let at = screen_pos(&h, 0, 100.0, 96.0);
        h.frames(3, vec![Event::PointerMoved(at)]);
        assert!(egui::Popup::is_any_open(&h.ctx), "menu closed");
        assert_ne!(h.cursor, egui::CursorIcon::PointingHand);
        assert!(link_outlines(&h).is_empty(), "{:?}", link_outlines(&h));
    }

    #[test]
    fn a_click_that_closes_a_menu_follows_no_link() {
        let mut h = linking_with_menu_open();
        let at = screen_pos(&h, 0, 100.0, 96.0);
        h.click(at);
        h.frames(2, vec![]);
        assert!(!egui::Popup::is_any_open(&h.ctx), "menu still open");
        assert_eq!(h.app.chosen, None);
        assert_eq!(h.app.view.offset(), (0.0, 0.0));
        // With the menu gone, the next click follows the link.
        h.click(at);
        h.frames(2, vec![]);
        assert_eq!(h.app.chosen, Some(5));
    }

    #[test]
    fn a_tap_that_closes_a_menu_follows_no_link() {
        let mut h = linking_with_menu_open();
        let at = screen_pos(&h, 0, 100.0, 96.0);
        h.tap(at);
        assert!(!egui::Popup::is_any_open(&h.ctx), "menu still open");
        assert_ne!(h.cursor, egui::CursorIcon::PointingHand);
        assert!(link_outlines(&h).is_empty(), "{:?}", link_outlines(&h));
        h.frames(2, vec![]);
        assert_eq!(h.app.chosen, None);
        assert_eq!(h.app.view.offset(), (0.0, 0.0));
        h.tap(at);
        h.frames(2, vec![]);
        assert_eq!(h.app.chosen, Some(5));
    }

    #[test]
    fn a_tap_that_closes_the_page_menu_follows_no_link() {
        let mut h = linking(&link_engine());
        h.until(|h| h.app.links.at(0, 100.0, 96.0).is_some());
        h.right_click(screen_pos(&h, 0, 450.0, 600.0));
        assert!(egui::Popup::is_any_open(&h.ctx), "menu not open");
        let at = screen_pos(&h, 0, 100.0, 96.0);
        h.tap(at);
        assert!(!egui::Popup::is_any_open(&h.ctx), "menu still open");
        assert_ne!(h.cursor, egui::CursorIcon::PointingHand);
        assert!(link_outlines(&h).is_empty(), "{:?}", link_outlines(&h));
        h.frames(2, vec![]);
        assert_eq!(h.app.chosen, None);
        assert_eq!(h.app.view.offset(), (0.0, 0.0));
    }

    #[test]
    fn drag_starting_on_link_pans_and_does_not_follow() {
        let mut h = linking(&link_engine());
        let at = screen_pos(&h, 0, 100.0, 96.0);
        hover_link(&mut h, at);
        h.drag(at, vec2(0.0, -100.0));
        h.frames(2, vec![]);
        // Panned (kinetic scrolling may carry it further), not followed.
        let y = h.app.view.offset().1;
        assert!(y >= 90.0, "{y}");
        assert_eq!(h.app.chosen, None);
    }

    #[test]
    fn click_in_paged_mode_shows_target_spread() {
        let mut h = linking(&link_engine());
        h.press(egui::Key::C, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(!h.app.view.continuous());
        click_link(&mut h, 0, 100.0, 96.0);
        assert_eq!(h.app.view.current_spread(), Some(5));
    }

    #[test]
    fn click_on_web_link_opens_it() {
        let mut h = linking(&link_engine());
        click_link(&mut h, 0, 100.0, 206.0);
        assert_eq!(h.opened, vec!["https://example.org/".to_owned()]);
        assert_eq!(h.app.chosen, None);
    }

    #[test]
    fn javascript_and_file_links_do_not_open() {
        let engine = TextEngine::new(&[&["text"] as &[&str]; 3]).with_links(
            0,
            vec![
                web("javascript:alert(1)", vec![area(72.0, 100.0, 100.0, 20.0)]),
                web("file:///etc/passwd", vec![area(72.0, 200.0, 100.0, 20.0)]),
                web("no scheme at all", vec![area(72.0, 300.0, 100.0, 20.0)]),
            ],
        );
        let mut h = linking(&engine);
        for y in [110.0, 210.0, 310.0] {
            click_link(&mut h, 0, 100.0, y);
        }
        assert!(h.opened.is_empty(), "{:?}", h.opened);
    }

    #[test]
    fn uppercase_https_and_mailto_open() {
        let engine = TextEngine::new(&[&["text"] as &[&str]; 3]).with_links(
            0,
            vec![
                web("HTTPS://EXAMPLE.ORG/", vec![area(72.0, 100.0, 100.0, 20.0)]),
                web(
                    "mailto:someone@example.org",
                    vec![area(72.0, 200.0, 100.0, 20.0)],
                ),
            ],
        );
        let mut h = linking(&engine);
        click_link(&mut h, 0, 100.0, 110.0);
        click_link(&mut h, 0, 100.0, 210.0);
        assert_eq!(
            h.opened,
            vec![
                "HTTPS://EXAMPLE.ORG/".to_owned(),
                "mailto:someone@example.org".to_owned()
            ]
        );
    }

    #[test]
    fn web_links_with_spaces_around_open_without_them() {
        let engine = TextEngine::new(&[&["text"] as &[&str]; 3]).with_links(
            0,
            vec![
                web(
                    " \thttps://example.org/\n",
                    vec![area(72.0, 100.0, 100.0, 20.0)],
                ),
                web(
                    "\u{0}\u{1f} javascript:alert(1) ",
                    vec![area(72.0, 200.0, 100.0, 20.0)],
                ),
            ],
        );
        let mut h = linking(&engine);
        click_link(&mut h, 0, 100.0, 110.0);
        click_link(&mut h, 0, 100.0, 210.0);
        assert_eq!(h.opened, vec!["https://example.org/".to_owned()]);
    }

    #[test]
    fn flash_drawn_after_jump_and_gone_after_a_second() {
        let mut h = linking(&link_engine());
        click_link(&mut h, 0, 100.0, 96.0);
        h.until(|h| !flash_outlines(h).is_empty());
        assert!(!flash_outlines(&h).is_empty());
        let flash = flash_outlines(&h);
        assert_eq!(flash.len(), 1);
        // No line below 300 on page 5: a bar at its height.
        let at = screen_pos(&h, 5, 72.0, 300.0);
        assert!(
            (flash[0].center().y - at.y).abs() < 4.0,
            "{flash:?} vs {at:?}"
        );
        h.frames(70, vec![]);
        assert!(flash_outlines(&h).is_empty());
    }

    #[test]
    fn new_jump_replaces_flash() {
        let engine = link_engine().with_links(
            5,
            vec![internal(
                vec![area(72.0, 280.0, 100.0, 30.0)],
                8,
                Some(85.0),
            )],
        );
        let mut h = linking(&engine);
        click_link(&mut h, 0, 100.0, 96.0);
        h.until(|h| !flash_outlines(h).is_empty());
        assert!(!flash_outlines(&h).is_empty());
        click_link(&mut h, 5, 100.0, 295.0);
        // Page 8's first line, from 90.4 down.
        let line = screen_pos(&h, 8, 72.0, 90.4);
        h.until(|h| {
            flash_outlines(h)
                .iter()
                .any(|r| (r.min - line).length() < 4.0)
        });
        let flash = flash_outlines(&h);
        assert_eq!(flash.len(), 1, "{flash:?}");
        assert!(
            (flash[0].min - line).length() < 4.0,
            "{flash:?} vs {line:?}"
        );
    }

    #[test]
    fn reload_drops_links_and_flash() {
        // The jump lands on page 5, where each version has a link of its own.
        let old = link_engine().with_links(
            5,
            vec![web(
                "https://old.example/",
                vec![area(300.0, 250.0, 100.0, 30.0)],
            )],
        );
        let mut h = linking(&old);
        click_link(&mut h, 0, 100.0, 96.0);
        h.until(|h| !flash_outlines(h).is_empty());
        assert!(!flash_outlines(&h).is_empty());
        let new = TextEngine::new(&[&["text"] as &[&str]; 10]).with_links(
            5,
            vec![web(
                "https://new.example/",
                vec![area(72.0, 330.0, 100.0, 30.0)],
            )],
        );
        h.reload(Arc::new(new), recompiled_key());
        h.frames(1, vec![]);
        assert!(flash_outlines(&h).is_empty());
        let stale = screen_pos(&h, 5, 350.0, 265.0);
        h.frames(5, vec![Event::PointerMoved(stale)]);
        assert_eq!(h.cursor, egui::CursorIcon::Grab);
        let fresh = screen_pos(&h, 5, 100.0, 345.0);
        hover_link(&mut h, fresh);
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

    #[test]
    fn a_click_that_stops_a_glide_with_the_select_tool_follows_no_link() {
        let mut h = linking(&linked_everywhere());
        h.press(egui::Key::S, Modifiers::NONE);
        h.frames(2, vec![]);
        // With the tool on, Shift pans.
        h.modifiers = Modifiers::SHIFT;
        fling(&mut h);
        h.modifiers = Modifiers::NONE;
        let at = h.app.last_scroll.unwrap().inner.center();
        h.click(at);
        h.frames(2, vec![]);
        assert!(h.opened.is_empty(), "{:?}", h.opened);
        let after = h.app.view.offset();
        h.frames(5, vec![]);
        assert_eq!(h.app.view.offset(), after, "glided on");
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

    #[test]
    fn a_click_after_a_fling_across_pages_that_fit_follows_a_link() {
        let mut h = linking(&linked_everywhere());
        h.frames(2, vec![]);
        let at = h.app.last_scroll.unwrap().inner.center();
        fling_by(&mut h, at, vec2(-40.0, 0.0));
        h.frames(1, vec![]);
        // Nothing moves, but egui keeps the speed.
        assert_eq!(h.app.view.offset(), (0.0, 0.0));
        assert!(glide(&h).x.abs() >= GLIDE_CUTOFF, "{:?}", glide(&h));
        h.click(at);
        h.frames(2, vec![]);
        assert_eq!(h.opened, vec!["https://example.org/".to_owned()]);
    }

    #[test]
    fn a_click_on_a_glide_slower_than_the_cut_off_follows_a_link() {
        let mut h = linking(&linked_everywhere());
        h.frames(2, vec![]);
        fling(&mut h);
        glide_until_slow(&mut h, |h| h.app.last_scroll.unwrap().id);
        let at = h.app.last_scroll.unwrap().inner.center();
        h.click(at);
        h.frames(2, vec![]);
        assert_eq!(h.opened, vec!["https://example.org/".to_owned()]);
        // The click ends the creep.
        assert_eq!(glide(&h), Vec2::ZERO, "still gliding");
        let after = h.app.view.offset();
        h.frames(5, vec![]);
        assert_eq!(h.app.view.offset(), after, "crept on");
    }

    #[test]
    fn a_right_click_stops_a_glide() {
        let mut h = linking(&linked_everywhere());
        h.frames(2, vec![]);
        fling(&mut h);
        let at = h.app.last_scroll.unwrap().inner.center();
        h.drag_with(egui::PointerButton::Secondary, at, Vec2::ZERO);
        h.frames(2, vec![]);
        let after = h.app.view.offset();
        h.frames(5, vec![]);
        assert_eq!(h.app.view.offset(), after, "glided on");
    }

    #[test]
    fn a_click_that_stops_a_glide_follows_no_link() {
        let mut h = linking(&linked_everywhere());
        h.frames(2, vec![]);
        fling(&mut h);
        let at = h.app.last_scroll.unwrap().inner.center();
        h.click(at);
        h.frames(2, vec![]);
        assert!(h.opened.is_empty(), "{:?}", h.opened);
        let after = h.app.view.offset();
        h.frames(5, vec![]);
        assert_eq!(h.app.view.offset(), after, "glided on");
        // The next click is a click again.
        h.click(at);
        h.frames(2, vec![]);
        assert_eq!(h.opened, vec!["https://example.org/".to_owned()]);
    }

    /// Eleven pages full of lines of words, so a word is under the
    /// pointer wherever a glide stops, long enough that a word selected
    /// there puts no handle under the pointer; with the select tool on.
    fn text_everywhere() -> Harness {
        let line = format!("the cat {}", "abcdefghijklmnopqrstuvwxyz ".repeat(3));
        let lines = vec![line.as_str(); 34];
        let engine = TextEngine::new(&[lines.as_slice(); 11]);
        let mut h = searching(&engine);
        h.until(|h| matches!(h.app.texts.get(0), noido_core::PageTextState::Known(_)));
        h.press(egui::Key::S, Modifiers::NONE);
        h.frames(2, vec![]);
        h
    }

    /// Flings the pages with Shift held, which pans with the select tool
    /// on, and stops the glide with a click at the pages' centre with
    /// `modifiers` held; returns where it clicked.
    fn stop_a_glide_with_a_click(h: &mut Harness, modifiers: Modifiers) -> egui::Pos2 {
        h.modifiers = Modifiers::SHIFT;
        fling(h);
        h.modifiers = modifiers;
        // On a line of text where this glide stops, not between two.
        let at = h.app.last_scroll.unwrap().inner.center() - vec2(0.0, 8.0);
        h.click(at);
        h.modifiers = Modifiers::NONE;
        at
    }

    #[test]
    fn a_click_that_stops_a_glide_keeps_the_selection() {
        let mut h = text_everywhere();
        drag_text(&mut h, 0, (73.0, 95.0), (112.0, 95.0), Modifiers::NONE);
        assert_eq!(selected_on(&h, 0), Some(0..7));
        let selection = h.app.select.selection;
        let at = stop_a_glide_with_a_click(&mut h, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(h.app.select.selection, selection);
        // The next click is a click again.
        past_double_click(&mut h);
        h.click(at);
        h.frames(1, vec![]);
        assert_eq!(h.app.select.selection, None);
    }

    #[test]
    fn a_click_that_stops_a_glide_selects_no_highlight() {
        let mut h = text_everywhere();
        let caret = |page| Caret { page, char: 0 };
        h.app.annotations.add(Annotation::new(
            caret(0),
            caret(10),
            HighlightColour::Yellow,
        ));
        let at = stop_a_glide_with_a_click(&mut h, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(h.app.select.editing, None);
        // The next click is a click again.
        past_double_click(&mut h);
        h.click(at);
        h.frames(1, vec![]);
        assert_eq!(h.app.select.editing, Some(0));
    }

    #[test]
    fn a_double_click_that_stops_a_glide_selects_no_word() {
        let mut h = text_everywhere();
        let at = stop_a_glide_with_a_click(&mut h, Modifiers::NONE);
        h.click(at);
        h.frames(2, vec![]);
        assert_eq!(h.app.select.selection, None);
        // The next double click is a double click again.
        past_double_click(&mut h);
        h.click(at);
        h.click(at);
        h.frames(1, vec![]);
        assert!(h.app.select.selection.is_some());
    }

    #[test]
    fn a_shift_click_that_stops_a_glide_extends_no_selection() {
        let mut h = text_everywhere();
        drag_text(&mut h, 0, (73.0, 95.0), (112.0, 95.0), Modifiers::NONE);
        let selection = h.app.select.selection;
        let at = stop_a_glide_with_a_click(&mut h, Modifiers::SHIFT);
        h.frames(2, vec![]);
        assert_eq!(h.app.select.selection, selection);
        // The next Shift+click extends again.
        past_double_click(&mut h);
        h.modifiers = Modifiers::SHIFT;
        h.click(at);
        h.modifiers = Modifiers::NONE;
        h.frames(1, vec![]);
        assert_ne!(h.app.select.selection, selection);
    }

    #[test]
    fn a_triple_click_that_stops_a_glide_selects_a_word() {
        let mut h = text_everywhere();
        let at = stop_a_glide_with_a_click(&mut h, Modifiers::NONE);
        h.click(at);
        h.click(at);
        h.frames(2, vec![]);
        let (start, end) = h.app.select.selection.unwrap().carets().unwrap();
        assert_eq!(end.char - start.char, 26, "not a word");
        // Not for want of a line there: three clicks after it select it.
        past_double_click(&mut h);
        h.click(at);
        h.click(at);
        h.click(at);
        h.frames(2, vec![]);
        let (start, end) = h.app.select.selection.unwrap().carets().unwrap();
        assert_eq!(end.char - start.char, 89, "not the line");
    }

    #[test]
    fn reload_drops_a_click_from_the_old_version() {
        let mut h = linking(&link_engine());
        let at = screen_pos(&h, 0, 100.0, 206.0);
        hover_link(&mut h, at);
        // Clicked in the frame before the reload, followed in the next.
        h.click(at);
        assert!(h.app.clicked_link.is_some(), "no click waiting");
        h.reload(Arc::new(link_engine()), recompiled_key());
        h.frames(2, vec![]);
        assert!(h.opened.is_empty(), "{:?}", h.opened);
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

    #[test]
    fn reload_drops_a_pagelet_click_from_the_old_version() {
        let mut h = pagelet_linking(&[0], 0);
        let at = pagelet_pos(&h, 100.0, 206.0);
        h.click(at);
        assert!(h.app.clicked_target.is_some(), "no click waiting");
        h.reload(Arc::new(link_engine()), recompiled_key());
        h.frames(2, vec![]);
        assert!(h.opened.is_empty(), "{:?}", h.opened);
    }

    #[test]
    fn a_link_drops_the_screen_edge() {
        let mut h = linking(&link_engine());
        fading_edge(&mut h);
        click_link(&mut h, 0, 100.0, 96.0);
        assert_eq!(h.app.chosen, Some(5), "the link wasn't followed");
        assert!(h.app.screen_edge.is_none());
    }

    #[test]
    fn forward_drops_the_screen_edge() {
        let mut h = linking(&link_engine());
        click_link(&mut h, 0, 100.0, 96.0);
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        h.frames(2, vec![]);
        fading_edge(&mut h);
        h.press(egui::Key::ArrowRight, Modifiers::ALT);
        h.frames(1, vec![]);
        assert_eq!(h.centre().page, 5, "Forward didn't go");
        assert!(h.app.screen_edge.is_none());
    }

    #[test]
    fn a_search_hit_drops_the_screen_edge() {
        let mut h = searching(&TextEngine::cats());
        search_for(&mut h, "cat");
        assert_eq!(h.app.search_state.hits.current(), Some(0), "no hit");
        // Set after the search, so it can't time out while that runs.
        fading_edge(&mut h);
        let before = h.app.view.offset();
        h.app.go_to_hit(1);
        assert_ne!(h.app.view.offset(), before, "the view didn't move");
        assert!(h.app.screen_edge.is_none());
    }

    #[test]
    fn a_search_hit_in_view_keeps_the_screen_edge() {
        let mut h = searching(&TextEngine::cats());
        search_for(&mut h, "dog");
        assert_eq!(h.app.search_state.hits.current(), Some(0), "no hit");
        // Set after the search, so it can't time out while that runs.
        fading_edge(&mut h);
        let before = h.app.view.offset();
        h.app.go_to_hit(0);
        assert_eq!(h.app.view.offset(), before, "the view moved");
        assert!(h.app.screen_edge.is_some(), "dropped");
    }

    #[test]
    fn back_before_the_flash_comes_drops_it() {
        let mut h = linking(&link_engine());
        click_link(&mut h, 0, 100.0, 96.0);
        // At once, before the links thread says where the target is.
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        h.frames(10, vec![]);
        assert!(h.app.links.flash(h.time).is_none(), "flashed");
    }

    #[test]
    fn back_drops_the_link_flash() {
        let mut h = linking(&link_engine());
        click_link(&mut h, 0, 100.0, 96.0);
        h.until(|h| !flash_outlines(h).is_empty());
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        h.frames(2, vec![]);
        assert!(flash_outlines(&h).is_empty());
        assert!(h.app.links.flash(h.time).is_none(), "still running");
    }

    #[test]
    fn tab_never_focuses_the_page_area() {
        let mut h = linking(&link_engine());
        for _ in 0..40 {
            h.press(egui::Key::Tab, Modifiers::NONE);
            let focused = h.ctx.memory(|m| m.focused());
            if let Some(response) = focused.and_then(|id| h.ctx.read_response(id)) {
                assert!(
                    response.rect.height() < 2000.0,
                    "the page area took focus: {:?}",
                    response.rect
                );
            }
        }
    }

    /// The title bar's empty part takes clicks and drags (to maximise and
    /// to move the window), not focus: focused, it would take the arrow
    /// keys from scrolling.
    #[test]
    fn tab_never_focuses_the_title_bar_background() {
        let mut h = Harness::new();
        for _ in 0..40 {
            h.press(egui::Key::Tab, Modifiers::NONE);
            let focused = h.ctx.memory(|m| m.focused());
            if let Some(response) = focused.and_then(|id| h.ctx.read_response(id)) {
                assert!(
                    response.rect.width() < h.size.x,
                    "the title bar's background took focus: {:?}",
                    response.rect
                );
            }
        }
    }

    /// Clicks `button` (the mouse's back or forward) mid-window.
    fn mouse_button(h: &mut Harness, button: egui::PointerButton) {
        let pos = pos2(h.size.x / 2.0, h.size.y / 2.0);
        let event = |pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.frames(1, vec![Event::PointerMoved(pos)]);
        h.frames(1, vec![event(true)]);
        h.frames(1, vec![event(false)]);
        h.frames(1, vec![]);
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

    fn shows_status(h: &Harness, start: &str) -> bool {
        h.texts().iter().any(|t| t.starts_with(start))
    }

    #[test]
    fn title_bar_shows_the_printed_number() {
        let mut h = linking(&labelled());
        h.until(numbers_known);
        h.frames(1, vec![]);
        assert!(shows_status(&h, "i (1 / 4) · "), "{:?}", h.texts());
    }

    #[test]
    fn title_bar_shows_file_numbers_before_the_reply() {
        let engine = labelled().gated_links();
        let mut h = linking(&engine);
        h.frames(3, vec![]);
        assert!(shows_status(&h, "1 / 4 · "), "{:?}", h.texts());
        engine.open_link_gate();
    }

    #[test]
    fn thumbnail_label_shows_both_numbers() {
        let mut h = linking(&labelled());
        h.app.sidebar.open = true;
        h.until(numbers_known);
        h.frames(2, vec![]);
        assert!(h.text_color("i (1)").is_some(), "{:?}", h.texts());
    }

    #[test]
    fn search_card_shows_both_numbers() {
        let engine = TextEngine::cats().with_labels(&[None, None, Some("iii")]);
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
        h.until(numbers_known);
        search_for(&mut h, "cat");
        h.frames(2, vec![]);
        assert!(h.text_color("Page iii (3)").is_some(), "{:?}", h.texts());
    }

    #[test]
    fn no_labels_look_as_before() {
        let engine = TextEngine::new(&[&["one"], &["two"]]);
        let mut h = linking(&engine);
        h.app.sidebar.open = true;
        h.frames(5, vec![]);
        assert!(shows_status(&h, "1 / 2 · "), "{:?}", h.texts());
        assert!(h.text_color("1").is_some(), "{:?}", h.texts());
    }

    #[test]
    fn reload_keeps_labels_until_the_reply() {
        let mut h = linking(&labelled());
        h.until(numbers_known);
        let new = TextEngine::new(&[&["one"]])
            .with_labels(&[Some("x")])
            .gated_links();
        h.reload(Arc::new(new.clone()), recompiled_key());
        h.frames(2, vec![]);
        assert!(shows_status(&h, "i (1 / 1) · "), "{:?}", h.texts());
        new.open_link_gate();
        h.until(|h| shows_status(h, "x (1 / 1) · "));
        assert!(shows_status(&h, "x (1 / 1) · "), "{:?}", h.texts());
    }

    #[test]
    fn long_label_keeps_the_file_number_at_narrow_width() {
        let label = "A label far too long to fit under any thumbnail at all";
        let engine = TextEngine::new(&[&["one"]]).with_labels(&[Some(label)]);
        let mut h = linking(&engine);
        h.app.sidebar.open = true;
        h.app.sidebar.width = noido_core::SIDEBAR_MIN_WIDTH;
        h.until(numbers_known);
        h.frames(2, vec![]);
        let shown = h
            .texts()
            .into_iter()
            .find(|t| t.ends_with("… (1)"))
            .unwrap_or_else(|| panic!("no elided number: {:?}", h.texts()));
        assert!(shown.starts_with("A label"), "{shown}");
        assert!(shown.len() < label.len(), "{shown}");
    }

    #[test]
    fn following_a_link_and_going_back() {
        let mut h = linking(&link_engine());
        click_link(&mut h, 0, 100.0, 96.0);
        assert_eq!(h.centre().page, 5);
        go_to(&mut h, 7);
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        assert_eq!(h.centre().page, 0);
        h.press(egui::Key::ArrowRight, Modifiers::ALT);
        assert_eq!(h.centre().page, 7);
    }

    #[test]
    fn thumbnail_click_adds_an_entry() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        click_thumbnail(&mut h, 2);
        assert_eq!(h.app.current_page(), Some(2));
        assert_eq!(h.app.history.back_entries().len(), 1);
        mouse_button(&mut h, egui::PointerButton::Extra1);
        assert_eq!(h.app.current_page(), Some(0));
        mouse_button(&mut h, egui::PointerButton::Extra2);
        assert_eq!(h.app.current_page(), Some(2));
    }

    #[test]
    fn home_and_end_jump_pages_and_come_back() {
        let mut h = Harness::new();
        go_to(&mut h, 5);
        let read_to = h.centre();
        h.press(egui::Key::Home, Modifiers::NONE);
        assert_eq!(h.centre().page, 0);
        assert_eq!(h.app.view.offset().1, 0.0);
        h.press(egui::Key::Home, Modifiers::NONE);
        assert_eq!(
            h.app.history.back_entries().len(),
            1,
            "a press that moves nothing adds no entry"
        );
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        assert!(h.distance_from_centre(read_to) < 1.0);
        h.press(egui::Key::End, Modifiers::NONE);
        assert_eq!(h.centre().page, 9);
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        assert_eq!(h.centre().page, 5);
    }

    #[test]
    fn back_keeps_the_zoom_and_modes() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        click_thumbnail(&mut h, 2);
        h.press(egui::Key::Plus, Modifiers::COMMAND);
        h.press(egui::Key::D, Modifiers::NONE);
        let before = (h.app.view.mode(), h.app.view.scale(), h.app.view.dual());
        mouse_button(&mut h, egui::PointerButton::Extra1);
        assert_eq!(h.app.current_page(), Some(0));
        assert_eq!(
            (h.app.view.mode(), h.app.view.scale(), h.app.view.dual()),
            before
        );
    }

    #[test]
    fn a_search_is_one_entry() {
        let engine = TextEngine::cats();
        let mut h = searching(&engine);
        search_for(&mut h, "cat");
        assert_eq!(h.app.view.centre_page(), Some(2));
        h.press(egui::Key::G, Modifiers::COMMAND);
        assert_eq!(h.app.view.centre_page(), Some(7));
        mouse_button(&mut h, egui::PointerButton::Extra1);
        assert_eq!(h.app.view.centre_page(), Some(0));
        assert!(h.app.history.back_entries().is_empty());
    }

    #[test]
    fn ctrl_g_after_reading_away_adds_an_entry() {
        let engine = TextEngine::cats();
        let mut h = searching(&engine);
        search_for(&mut h, "cat");
        go_to(&mut h, 4);
        let read_to = h.app.view.centre_page();
        h.press(egui::Key::G, Modifiers::COMMAND);
        assert_eq!(h.app.view.centre_page(), Some(7));
        mouse_button(&mut h, egui::PointerButton::Extra1);
        assert_eq!(h.app.view.centre_page(), read_to);
    }

    #[test]
    fn history_is_in_the_saved_state() {
        let mut h = linking(&link_engine());
        click_link(&mut h, 0, 100.0, 96.0);
        let state = h.app.doc_state().unwrap();
        assert_eq!(state.history.back_entries().len(), 1);
        assert_eq!(
            state.history.back_entries()[0].page(&noido_engine::LocationMap::identity()),
            Some(0)
        );
    }

    #[test]
    fn back_after_the_file_got_shorter() {
        let mut h = sidebar_on(Arc::new(BlankEngine30));
        go_to(&mut h, 20);
        wheel_sidebar(&mut h, 100_000.0);
        click_thumbnail(&mut h, 1);
        assert_eq!(h.app.current_page(), Some(1));
        h.reload(Arc::new(BlankEngine), recompiled_key());
        assert_eq!(h.app.current_page(), Some(1));
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        assert_eq!(h.centre().page, 9);
    }

    #[test]
    fn back_does_nothing_behind_the_settings() {
        let mut h = linking(&link_engine());
        click_link(&mut h, 0, 100.0, 96.0);
        h.press(egui::Key::Comma, Modifiers::COMMAND);
        assert!(h.app.settings_page.is_some());
        mouse_button(&mut h, egui::PointerButton::Extra1);
        assert_eq!(h.centre().page, 5);
    }

    #[test]
    fn a_new_query_without_moving_adds_no_entry() {
        let engine = TextEngine::cats();
        let mut h = searching(&engine);
        search_for(&mut h, "cat");
        assert_eq!(h.app.view.centre_page(), Some(2));
        h.press(egui::Key::Escape, Modifiers::NONE);
        search_for(&mut h, "cat");
        mouse_button(&mut h, egui::PointerButton::Extra1);
        assert_eq!(h.app.view.centre_page(), Some(0));
        assert!(h.app.history.back_entries().is_empty());
    }

    // ---- Arriving from a link ----

    pub(crate) fn remembered(page: usize) -> DocState {
        DocState {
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

    #[test]
    fn opens_at_the_linked_page() {
        let h = Harness::build(|app| app.opening_at(Some(Target::Page(5))));
        assert_eq!(h.centre().page, 5);
        assert_eq!(h.app.current_page(), Some(5));
        assert!(h.app.history.back_entries().is_empty());
    }

    #[test]
    fn opening_at_a_page_of_no_pages_does_nothing() {
        let h = harness_with_no_pages(|app| app.opening_at(Some(Target::Page(2))));
        assert_eq!(h.app.current_page(), None);
    }

    #[test]
    fn opening_past_the_end_goes_to_the_last_page() {
        let h = Harness::build(|app| app.opening_at(Some(Target::Page(99))));
        assert_eq!(h.app.current_page(), Some(9));
    }

    #[test]
    fn opening_at_a_page_keeps_the_remembered_place_for_back() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = Harness::build(|app| {
            app.with_persistence(
                Store::at(dir.path()),
                test_slot(dir.path()),
                Some(remembered(7)),
            )
            .opening_at(Some(Target::Page(2)))
        });
        assert_eq!(h.app.current_page(), Some(2));
        assert_eq!(
            h.app.view.state().unwrap().zoom,
            noido_core::ZoomMode::Custom
        );
        assert!((h.app.view.scale() - 0.8).abs() < 1e-4);
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        assert_eq!(h.centre().page, 7);
    }

    #[test]
    fn hand_over_jumps_and_back_returns() {
        let activation = crate::instance::Activation::default();
        let mut h = Harness::build(|app| app.with_activation(activation.clone()));
        go_to(&mut h, 4);
        activation.request(Some(Target::Page(8)));
        h.frames(1, vec![]);
        assert_eq!(h.app.current_page(), Some(8));
        assert!(h.commands.contains(&egui::ViewportCommand::Focus));
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        assert_eq!(h.centre().page, 4);
    }

    #[test]
    fn a_hand_over_while_starting_wins_over_the_launch_s_own_page() {
        // A second launch can hand over before the first frame.
        let activation = crate::instance::Activation::default();
        activation.request(Some(Target::Page(8)));
        let h = Harness::build(|app| {
            app.opening_at(Some(Target::Page(2)))
                .with_activation(activation.clone())
        });
        assert_eq!(h.app.current_page(), Some(8));
        assert!(activation.take().is_none(), "left set");
    }

    #[test]
    fn hand_over_without_a_page_only_comes_forward() {
        let activation = crate::instance::Activation::default();
        let mut h = Harness::build(|app| app.with_activation(activation.clone()));
        go_to(&mut h, 4);
        let page = h.centre().page;
        activation.request(None);
        h.frames(1, vec![]);
        assert_eq!(h.centre().page, page);
        assert!(h.app.history.back_entries().is_empty());
    }

    /// A harness on ten pages with a place named "sec" on page 6, opening
    /// at `target`.
    fn named_places(target: Target) -> Harness {
        let engine = TextEngine::new(&[&["a line"] as &[&str]; 10]).with_named("sec", 6);
        let linker = engine.clone();
        Harness::build_with(Arc::new(engine), move |app| {
            app.with_linker(noido_render::Linker::start(
                Arc::new(linker),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            ))
            .opening_at(Some(target))
        })
    }

    #[test]
    fn named_place_is_followed() {
        let mut h = named_places(Target::Named("sec".into()));
        h.until(|h| h.app.current_page() == Some(6));
        assert_eq!(h.app.current_page(), Some(6));
        assert!(h.app.links.flash(h.time).is_none(), "flashed");
    }

    #[test]
    fn unknown_named_place_stays() {
        let mut h = named_places(Target::Named("nope".into()));
        // An answer comes for a name the document has not got, and is taken
        // in: that is what makes the wait a fact rather than a timeout.
        h.until(|h| h.app.links.named_replies() > 0);
        assert_eq!(h.app.current_page(), Some(0));
        assert!(h.app.history.back_entries().is_empty());
    }

    /// A harness on ten pages with a place named "sec" on page 6, opening
    /// at it; the lookup waits until `engine.open_link_gate()`.
    fn gated_named_place() -> (Harness, TextEngine) {
        let engine = TextEngine::new(&[&["a line"] as &[&str]; 10])
            .with_named("sec", 6)
            .gated_links();
        let linker = engine.clone();
        let h = Harness::build_with(Arc::new(engine.clone()), move |app| {
            app.with_linker(noido_render::Linker::start(
                Arc::new(linker),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            ))
            .opening_at(Some(Target::Named("sec".into())))
        });
        (h, engine)
    }

    #[test]
    fn moving_drops_a_pending_named_place() {
        let (mut h, engine) = gated_named_place();
        go_to(&mut h, 2);
        let page = h.centre().page;
        engine.open_link_gate();
        h.until(|h| h.app.links.named_replies() > 0);
        assert_eq!(h.centre().page, page);
    }

    #[test]
    fn a_reload_drops_the_old_versions_named_place() {
        let (mut h, engine) = gated_named_place();
        let page = h.centre().page;
        // The old version's answer is made and left unread: no frames here,
        // which would take it in. The limit only stops a hang.
        engine.open_link_gate();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while engine.answered() == 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "the answer was never made"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        h.reload(
            Arc::new(TextEngine::new(&[&["a line"] as &[&str]; 10])),
            recompiled_key(),
        );
        // The reload runs a frame of its own, and the frame that could read
        // the old answer is behind it: nothing to wait for but the premise
        // above, that the answer had arrived.
        assert_eq!(h.centre().page, page);
    }

    #[test]
    fn newer_arrival_drops_a_pending_named_place() {
        let activation = crate::instance::Activation::default();
        let engine = TextEngine::new(&[&["a line"] as &[&str]; 10])
            .with_named("sec", 6)
            .gated_links();
        let linker = engine.clone();
        let mut h = Harness::build_with(Arc::new(engine.clone()), {
            let activation = activation.clone();
            move |app| {
                app.with_linker(noido_render::Linker::start(
                    Arc::new(linker),
                    PdfBytes::default(),
                    noido_render::Transforms::default(),
                    Box::new(|| {}),
                ))
                .with_activation(activation)
            }
        });
        activation.request(Some(Target::Named("sec".into())));
        h.frames(1, vec![]);
        activation.request(Some(Target::Page(2)));
        h.frames(1, vec![]);
        engine.open_link_gate();
        h.until(|h| h.app.links.named_replies() > 0);
        assert_eq!(h.app.current_page(), Some(2));
    }

    #[test]
    fn copy_link_copies_the_centre_page() {
        let mut h = Harness::build(|app| {
            app.with_name("Some Book.pdf".into())
                .with_link_path("/b/Some Book.pdf".into())
        });
        go_to(&mut h, 4);
        let page = h.centre().page + 1;
        h.press(egui::Key::L, Modifiers::COMMAND);
        h.press(egui::Key::L, Modifiers::COMMAND | Modifiers::SHIFT);
        assert_eq!(
            h.copied,
            vec![
                format!("noido:///b/Some%20Book.pdf#page={page}"),
                format!("[Some Book, p. {page}](noido:///b/Some%20Book.pdf#page={page})"),
            ]
        );
    }

    #[test]
    fn copy_without_a_path_does_nothing() {
        let mut h = Harness::new();
        h.press(egui::Key::L, Modifiers::COMMAND);
        assert!(h.copied.is_empty());
    }

    // Text selection.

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

    #[test]
    fn shift_drag_selects_and_does_not_pan() {
        let (mut h, _) = selecting();
        let offset = h.app.view.offset();
        drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
        assert_eq!(selected_on(&h, 0), Some(0..5));
        assert_eq!(h.app.view.offset(), offset);
    }

    #[test]
    fn plain_drag_pans_and_selects_nothing() {
        let (mut h, _) = selecting();
        let offset = h.app.view.offset();
        drag_text(&mut h, 0, (73.0, 300.0), (100.0, 95.0), Modifiers::NONE);
        assert_eq!(h.app.select.selection, None);
        assert_ne!(h.app.view.offset(), offset);
    }

    #[test]
    fn tool_drag_selects_and_shift_drag_pans_keeping_it() {
        let (mut h, _) = selecting();
        h.press(egui::Key::S, Modifiers::NONE);
        drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::NONE);
        assert_eq!(selected_on(&h, 0), Some(0..5));
        let offset = h.app.view.offset();
        drag_text(&mut h, 0, (73.0, 300.0), (100.0, 115.0), Modifiers::SHIFT);
        assert_ne!(h.app.view.offset(), offset);
        assert_eq!(selected_on(&h, 0), Some(0..5));
    }

    #[test]
    fn s_and_the_application_menu_toggle_the_tool() {
        let mut h = Harness::new();
        h.press(egui::Key::S, Modifiers::NONE);
        assert!(h.app.select.tool);
        let entry = noido_core::menu()
            .into_iter()
            .flatten()
            .find(|entry| entry.label == "Select text")
            .unwrap();
        let ctx = h.ctx.clone();
        h.app.apply(&ctx, None, entry.action);
        assert!(!h.app.select.tool);
    }

    #[test]
    fn the_title_bar_has_no_select_tool_button() {
        let mut h = Harness::new();
        h.frames(2, vec![]);
        let gap = h.ctx.global_style().spacing.item_spacing.x;
        let between = h.app.bar.search.min.x - h.app.bar.sidebar.max.x;
        assert!(
            between <= gap + 1.0,
            "the search field starts {between} after the sidebar button, not its {gap} gap: room for another button"
        );
    }

    #[test]
    fn selection_is_drawn() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
        let fill = h
            .ctx
            .global_style()
            .visuals
            .selection
            .bg_fill
            .gamma_multiply(SELECTION_OPACITY);
        let drawn = filled_with(&h, fill);
        let inside = screen_pos(&h, 0, 80.0, 95.0);
        assert!(drawn.iter().any(|r| r.contains(inside)), "{drawn:?}");
    }

    #[test]
    fn esc_clears_selection() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
        h.press(egui::Key::Escape, Modifiers::NONE);
        assert_eq!(h.app.select.selection, None);
        assert_eq!(h.app.select.editing, None);

        // With a highlight selected for editing, Esc lets go of it too and
        // leaves the highlight drawn where it is stored.
        select_the_highlight(&mut h);
        h.press(egui::Key::Escape, Modifiers::NONE);
        assert_eq!(h.app.select.selection, None);
        assert_eq!(h.app.select.editing, None);
        let dark = h.ctx.global_style().visuals.dark_mode;
        let fill = select::highlight_fill(HighlightColour::Yellow, dark);
        let at = screen_pos(&h, 0, 80.0, 95.0);
        assert!(
            filled_with(&h, fill).iter().any(|r| r.contains(at)),
            "the highlight is not drawn at {at:?}"
        );
    }

    #[test]
    fn esc_in_search_field_keeps_selection() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
        focus_search(&mut h);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(1, vec![]);
        assert_eq!(selected_on(&h, 0), Some(0..5));
    }

    #[test]
    fn click_on_pages_clears_selection() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
        let at = screen_pos(&h, 0, 300.0, 400.0);
        h.click(at);
        h.frames(1, vec![]);
        assert_eq!(h.app.select.selection, None);
    }

    #[test]
    fn ibeam_over_text_with_shift() {
        let (mut h, _) = selecting();
        let at = screen_pos(&h, 0, 80.0, 95.0);
        h.modifiers = Modifiers::SHIFT;
        h.frames(2, vec![Event::PointerMoved(at)]);
        assert_eq!(h.cursor, egui::CursorIcon::Text);
        h.modifiers = Modifiers::NONE;
        h.frames(2, vec![Event::PointerMoved(at)]);
        assert_eq!(h.cursor, egui::CursorIcon::Grab);
    }

    #[test]
    fn selection_follows_zoom() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
        h.press(egui::Key::Equals, Modifiers::COMMAND);
        h.frames(3, vec![]);
        let fill = h
            .ctx
            .global_style()
            .visuals
            .selection
            .bg_fill
            .gamma_multiply(SELECTION_OPACITY);
        let inside = screen_pos(&h, 0, 80.0, 95.0);
        let outside = screen_pos(&h, 0, 120.0, 95.0);
        let drawn = filled_with(&h, fill);
        assert!(drawn.iter().any(|r| r.contains(inside)), "{drawn:?}");
        assert!(!drawn.iter().any(|r| r.contains(outside)), "{drawn:?}");
    }

    #[test]
    fn reload_clears_selection() {
        let (mut h, _) = selecting();
        go_to(&mut h, 2);
        h.until(|h| matches!(h.app.texts.get(2), noido_core::PageTextState::Known(_)));
        drag_text(&mut h, 2, (73.0, 95.0), (90.0, 95.0), Modifiers::SHIFT);
        assert!(selected_on(&h, 2).is_some());
        h.reload(Arc::new(TextEngine::new(&[&["short"]])), recompiled_key());
        h.frames(3, vec![]);
        assert_eq!(h.app.select.selection, None);
    }

    /// Presses at page point (`x`, `y`) on page 0 with `modifiers`, moves
    /// to screen point `to` and holds there for `frames` frames, then
    /// releases. Returns the offset before the release.
    fn hold_drag(
        h: &mut Harness,
        (x, y): (f32, f32),
        to: egui::Pos2,
        modifiers: Modifiers,
        frames: usize,
    ) -> (f32, f32) {
        let from = screen_pos(h, 0, x, y);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        h.modifiers = modifiers;
        h.frames(1, vec![Event::PointerMoved(from)]);
        h.frames(1, vec![button(from, true)]);
        h.frames(1, vec![Event::PointerMoved(from + (to - from) * 0.5)]);
        h.frames(1, vec![Event::PointerMoved(to)]);
        h.frames(frames, vec![]);
        let offset = h.app.view.offset();
        h.frames(1, vec![button(to, false)]);
        h.modifiers = Modifiers::NONE;
        offset
    }

    #[test]
    fn drag_past_bottom_scrolls_and_extends() {
        let (mut h, _) = selecting();
        let before = h.app.view.offset();
        let below = h.app.last_scroll.unwrap().inner.center_bottom() + vec2(0.0, 50.0);
        let after = hold_drag(&mut h, (73.0, 95.0), below, Modifiers::SHIFT, 30);
        assert!(after.1 > before.1 + 100.0, "{before:?} → {after:?}");
        // The drag ran onto the next page, whose far caret waits for that
        // page's text: on a slower machine it lands a frame or two after
        // the button is released, so wait for it rather than assume it.
        h.until(|h| h.app.select.selection.is_some_and(|s| s.carets().is_some()));
        let (start, end) = h
            .app
            .select
            .selection
            .and_then(|s| s.carets())
            .expect("the far end never became a caret");
        assert!(end.page > start.page, "{start:?}..{end:?}");
    }

    #[test]
    fn drag_past_right_edge_scrolls_sideways() {
        let (mut h, _) = selecting();
        for _ in 0..4 {
            h.press(egui::Key::Equals, Modifiers::COMMAND);
        }
        h.frames(3, vec![]);
        let before = h.app.view.offset();
        let inner = h.app.last_scroll.unwrap().inner;
        let right = egui::pos2(inner.right() + 50.0, inner.center().y);
        let at = (inner.left() + 20.0, inner.center().y);
        let p = h
            .app
            .view
            .layout()
            .doc_point(
                at.0 - inner.left() + before.0,
                at.1 - inner.top() + before.1,
            )
            .unwrap();
        let after = hold_drag(&mut h, (p.x, p.y), right, Modifiers::SHIFT, 30);
        assert!(after.0 > before.0 + 100.0, "{before:?} → {after:?}");
    }

    #[test]
    fn no_edge_scroll_when_panning() {
        let (mut h, _) = selecting();
        let below = h.app.last_scroll.unwrap().inner.center_bottom() + vec2(0.0, 50.0);
        let from = screen_pos(&h, 0, 73.0, 400.0);
        h.frames(1, vec![Event::PointerMoved(from)]);
        h.frames(
            1,
            vec![Event::PointerButton {
                pos: from,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            }],
        );
        h.frames(1, vec![Event::PointerMoved(below)]);
        h.frames(3, vec![]);
        let held = h.app.view.offset();
        h.frames(20, vec![]);
        assert_eq!(h.app.view.offset(), held);
    }

    /// Selects "the cat" on page 0 with Shift+drag.
    fn select_the_cat(h: &mut Harness) {
        drag_text(h, 0, (73.0, 95.0), (112.0, 95.0), Modifiers::SHIFT);
        assert_eq!(selected_on(h, 0), Some(0..7));
    }

    #[test]
    fn copy_event_copies_selection() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        h.frames(1, vec![Event::Copy]);
        assert_eq!(h.copied, vec!["the cat".to_owned()]);
    }

    #[test]
    fn copy_in_search_field_does_not_copy_selection() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        focus_search(&mut h);
        h.frames(1, vec![Event::Copy]);
        assert!(!h.copied.contains(&"the cat".to_owned()), "{:?}", h.copied);
    }

    #[test]
    fn copy_with_nothing_selected_does_nothing() {
        let (mut h, _) = selecting();
        h.frames(1, vec![Event::Copy]);
        assert!(h.copied.is_empty());
    }

    #[test]
    fn bar_shows_on_release_and_copies() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        h.frames(1, vec![]);
        let copy = h.text_rect("Copy").expect("the bar shows");
        let line_top = screen_pos(&h, 0, 100.0, 90.4).y;
        assert!(copy.bottom() <= line_top, "{copy:?} above {line_top}");
        h.click(copy.center());
        h.frames(1, vec![]);
        assert_eq!(h.copied, vec!["the cat".to_owned()]);
        assert!(
            h.app.select.selection.is_some(),
            "a click on the bar keeps it"
        );
    }

    #[test]
    fn bar_hidden_while_dragging() {
        let (mut h, _) = selecting();
        let from = screen_pos(&h, 0, 73.0, 95.0);
        let to = screen_pos(&h, 0, 112.0, 95.0);
        h.modifiers = Modifiers::SHIFT;
        h.frames(1, vec![Event::PointerMoved(from)]);
        h.frames(
            1,
            vec![Event::PointerButton {
                pos: from,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::SHIFT,
            }],
        );
        h.frames(2, vec![Event::PointerMoved(to)]);
        assert!(h.text_rect("Copy").is_none());
    }

    #[test]
    fn handle_drag_moves_that_end_with_tool_off() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        h.frames(1, vec![]);
        let offset = h.app.view.offset();
        let end = h.app.select.handles[1].expect("the end's handle shows");
        let step = screen_pos(&h, 0, 126.0, 95.0).x - screen_pos(&h, 0, 114.0, 95.0).x;
        h.drag(end, vec2(step, 0.0));
        h.frames(1, vec![]);
        assert_eq!(selected_on(&h, 0), Some(0..9));
        assert_eq!(h.app.view.offset(), offset);
    }

    #[test]
    fn arrow_over_a_handle() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        h.frames(1, vec![]);
        let end = h.app.select.handles[1].expect("the end's handle shows");
        let edge = end + vec2(select::HANDLE_REACH, 0.0);
        h.frames(2, vec![Event::PointerMoved(edge)]);
        assert_eq!(h.cursor, egui::CursorIcon::Default);
        h.modifiers = Modifiers::SHIFT;
        h.frames(2, vec![Event::PointerMoved(end)]);
        assert_eq!(h.cursor, egui::CursorIcon::Default);
        h.modifiers = Modifiers::NONE;
        let away = end + vec2(select::HANDLE_REACH + 2.0, 0.0);
        h.frames(2, vec![Event::PointerMoved(away)]);
        assert_ne!(h.cursor, egui::CursorIcon::Default);
    }

    #[test]
    fn arrow_while_dragging_a_handle() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        h.frames(1, vec![]);
        let end = h.app.select.handles[1].expect("the end's handle shows");
        let button = |pressed| Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.frames(1, vec![Event::PointerMoved(end)]);
        h.frames(1, vec![button(true)]);
        h.frames(2, vec![Event::PointerMoved(end + vec2(0.0, 40.0))]);
        assert_eq!(h.cursor, egui::CursorIcon::Default);
        h.frames(1, vec![button(false)]);
    }

    #[test]
    fn copy_waits_for_unknown_pages() {
        let engine =
            TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated();
        let mut h = searching(&engine);
        let at = |page, char| noido_core::Spot::At(noido_core::Caret { page, char });
        h.app.select.selection = Some(noido_core::Selection {
            anchor: at(0, 0),
            focus: at(1, 3),
        });
        h.frames(1, vec![Event::Copy]);
        assert!(h.copied.is_empty());
        engine.open_gate();
        h.until(|h| !h.copied.is_empty());
        assert_eq!(h.copied, vec!["the cat sat on the mat a d".to_owned()]);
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

    #[test]
    fn double_click_selects_word_with_tool() {
        let (mut h, _) = selecting();
        h.press(egui::Key::S, Modifiers::NONE);
        click_times(&mut h, (99.0, 95.0), 2, Modifiers::NONE);
        assert_eq!(selected_on(&h, 0), Some(4..7));
    }

    #[test]
    fn triple_click_selects_line_with_shift() {
        let (mut h, _) = selecting();
        click_times(&mut h, (80.0, 115.0), 3, Modifiers::SHIFT);
        assert_eq!(selected_on(&h, 0), Some(12..22));
    }

    #[test]
    fn double_click_with_tool_off_selects_nothing() {
        let (mut h, _) = selecting();
        click_times(&mut h, (99.0, 95.0), 2, Modifiers::NONE);
        assert_eq!(h.app.select.selection, None);
    }

    #[test]
    fn shift_click_extends() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        h.frames(10, vec![]);
        click_times(&mut h, (127.0, 95.0), 1, Modifiers::SHIFT);
        assert_eq!(selected_on(&h, 0), Some(0..9));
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

    #[test]
    fn shift_click_on_link_extends_and_does_not_follow() {
        let mut h = linking_text();
        // Right to left, so a shift+click to its left extends it: the
        // bar covers the line above, not this one.
        drag_text(&mut h, 0, (130.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
        assert_eq!(selected_on(&h, 0), Some(5..10));
        let at = screen_pos(&h, 0, 75.0, 96.0);
        hover_link(&mut h, at);
        h.frames(10, vec![]);
        click_times(&mut h, (75.0, 96.0), 1, Modifiers::SHIFT);
        assert_eq!(selected_on(&h, 0), Some(1..10));
        assert_eq!(h.app.chosen, None);
    }

    /// A point on the pages clear of the open main menu, and of any other
    /// layer above the pages: searched for, from the bottom left, as the
    /// menu's place and size differ by platform (on macOS it sits at the
    /// window's right edge, in a taller title bar).
    fn clear_of_the_menu(h: &Harness) -> egui::Pos2 {
        let inner = h.app.last_scroll.unwrap().inner.shrink(60.0);
        let steps = |len: f32| (0..=(len / 40.0) as usize).map(|i| i as f32 * 40.0);
        steps(inner.width())
            .flat_map(|dx| steps(inner.height()).map(move |dy| (dx, dy)))
            .map(|(dx, dy)| inner.left_bottom() + vec2(dx, -dy))
            .find(|&at| h.ctx.layer_id_at(at).map(|l| l.order) == Some(egui::Order::Background))
            .expect("the menu covers the pages")
    }

    #[test]
    fn a_drag_with_a_menu_open_pans_and_keeps_the_menu() {
        let mut h = linking_text();
        open_menu(&mut h);
        let at = clear_of_the_menu(&h);
        h.drag(at, vec2(0.0, -80.0));
        h.frames(2, vec![]);
        assert!(egui::Popup::is_any_open(&h.ctx), "menu closed");
        assert_ne!(h.app.view.offset(), (0.0, 0.0));
    }

    /// With a menu open a click on the pages closes it and a drag pans:
    /// the grab hand over text and links, not the I-beam or the hand.
    #[test]
    fn grab_over_text_and_links_while_a_menu_is_open() {
        let mut h = linking_text();
        h.press(egui::Key::S, Modifiers::NONE);
        let text = screen_pos(&h, 0, 100.0, 116.0);
        let link = screen_pos(&h, 0, 100.0, 96.0);
        h.frames(2, vec![Event::PointerMoved(text)]);
        assert_eq!(h.cursor, egui::CursorIcon::Text);
        hover_link(&mut h, link);
        open_menu(&mut h);
        assert!(egui::Popup::is_any_open(&h.ctx), "menu not open");
        for at in [text, link] {
            h.frames(2, vec![Event::PointerMoved(at)]);
            assert!(egui::Popup::is_any_open(&h.ctx), "menu closed");
            assert_eq!(
                h.ctx.layer_id_at(at).map(|l| l.order),
                Some(egui::Order::Background),
                "under the menu"
            );
            assert_eq!(h.cursor, egui::CursorIcon::Grab, "at {at:?}");
        }
    }

    #[test]
    fn tool_click_on_link_follows() {
        let mut h = linking_text();
        h.press(egui::Key::S, Modifiers::NONE);
        click_link(&mut h, 0, 100.0, 96.0);
        assert_eq!(h.app.chosen, Some(5));
    }

    #[test]
    fn tool_drag_from_link_selects_and_does_not_follow() {
        let mut h = linking_text();
        h.press(egui::Key::S, Modifiers::NONE);
        let at = screen_pos(&h, 0, 73.0, 96.0);
        hover_link(&mut h, at);
        drag_text(&mut h, 0, (73.0, 96.0), (100.0, 96.0), Modifiers::NONE);
        assert_eq!(selected_on(&h, 0), Some(0..5));
        assert_eq!(h.app.chosen, None);
    }

    #[test]
    fn press_on_scroll_bar_neither_selects_nor_clears() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        let bar = scroll_bar_point(&h);
        h.click(bar);
        h.frames(1, vec![]);
        assert_eq!(
            selected_on(&h, 0),
            Some(0..7),
            "a click on the bar keeps it"
        );
        h.press(egui::Key::S, Modifiers::NONE);
        let x = h.app.view.offset().0;
        h.drag(bar, vec2(0.0, 60.0));
        h.frames(1, vec![]);
        assert_eq!(
            selected_on(&h, 0),
            Some(0..7),
            "a drag on the bar doesn't select"
        );
        assert_eq!(h.app.view.offset().0, x);
    }

    #[test]
    fn no_ibeam_over_scroll_bar() {
        let (mut h, _) = selecting();
        h.press(egui::Key::S, Modifiers::NONE);
        let bar = scroll_bar_point(&h);
        h.frames(2, vec![Event::PointerMoved(bar)]);
        assert_ne!(h.cursor, egui::CursorIcon::Text);
    }

    #[test]
    fn new_selection_drops_pending_copy() {
        let engine =
            TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated();
        let mut h = searching(&engine);
        let at = |page, char| noido_core::Spot::At(noido_core::Caret { page, char });
        h.app.select.selection = Some(noido_core::Selection {
            anchor: at(0, 0),
            focus: at(1, 3),
        });
        h.frames(1, vec![Event::Copy]);
        h.app.select.selection = Some(noido_core::Selection {
            anchor: at(0, 4),
            focus: at(0, 7),
        });
        engine.open_gate();
        h.until(|h| matches!(h.app.texts.get(1), noido_core::PageTextState::Known(_)));
        h.frames(3, vec![]);
        assert!(h.copied.is_empty(), "{:?}", h.copied);
    }

    #[test]
    fn pending_copy_survives_an_end_being_placed() {
        let engine =
            TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated();
        let mut h = searching(&engine);
        let at = |page, char| noido_core::Spot::At(noido_core::Caret { page, char });
        let waiting = noido_core::Spot::Waiting(noido_core::DocPoint {
            page: 0,
            x: 99.0,
            y: 95.0,
        });
        h.app.select.selection = Some(noido_core::Selection {
            anchor: waiting,
            focus: at(1, 3),
        });
        h.frames(1, vec![Event::Copy]);
        engine.open_gate();
        h.until(|h| !h.copied.is_empty());
        assert_eq!(h.copied, vec!["at sat on the mat a d".to_owned()]);
    }

    #[test]
    fn tool_click_with_a_wobble_on_link_follows_without_selecting() {
        let mut h = linking_text();
        h.press(egui::Key::S, Modifiers::NONE);
        // Just left of a glyph's middle, so the wobble crosses it.
        let at = screen_pos(&h, 0, 104.0, 96.0);
        hover_link(&mut h, at);
        h.drag(at, vec2(5.0, 0.0));
        h.frames(1, vec![]);
        assert_eq!(h.app.select.selection, None);
        assert_eq!(h.app.chosen, Some(5));
    }

    #[test]
    fn drag_without_a_button_held_ends() {
        let (mut h, _) = selecting();
        let origin = screen_pos(&h, 0, 73.0, 95.0);
        h.app.select.drag = Some(select::Drag {
            kind: DragKind::Select,
            origin,
            moved: true,
            started: false,
            handle: None,
            shift: true,
        });
        h.frames(1, vec![Event::PointerMoved(screen_pos(&h, 0, 112.0, 95.0))]);
        h.frames(1, vec![]);
        assert!(h.app.select.drag.is_none());
    }

    #[test]
    fn esc_closing_the_menu_keeps_selection() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        h.click(h.app.bar.menu.center());
        h.frames(2, vec![]);
        assert!(egui::Popup::is_any_open(&h.ctx), "the menu is open");
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(1, vec![]);
        assert_eq!(selected_on(&h, 0), Some(0..7));
    }

    #[test]
    fn click_on_a_handle_over_a_link_does_not_follow() {
        let engine = TextEngine::new(&[&["first line", "second line"] as &[&str]; 3]).with_links(
            0,
            vec![internal(
                vec![area(60.0, 80.0, 300.0, 60.0)],
                2,
                Some(300.0),
            )],
        );
        let mut h = linking_text_with(engine);
        drag_text(&mut h, 0, (73.0, 95.0), (100.0, 95.0), Modifiers::SHIFT);
        let selected = selected_on(&h, 0);
        h.frames(1, vec![]);
        let end = h.app.select.handles[1].expect("the end's handle shows");
        h.frames(3, vec![Event::PointerMoved(end)]);
        assert_eq!(h.cursor, egui::CursorIcon::Default);
        h.click(end);
        h.frames(2, vec![]);
        assert_eq!(h.app.chosen, None);
        assert_eq!(selected_on(&h, 0), selected);
    }

    /// With the menu open a press on a handle takes no handle: a click
    /// there closes the menu and a drag pans, so it shows the grab hand.
    #[test]
    fn grab_over_a_handle_with_the_menu_open() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        h.frames(1, vec![]);
        let end = h.app.select.handles[1].expect("the end's handle shows");
        h.click(h.app.bar.menu.center());
        h.frames(2, vec![]);
        assert!(egui::Popup::is_any_open(&h.ctx), "the menu is open");
        h.frames(2, vec![Event::PointerMoved(end)]);
        assert!(egui::Popup::is_any_open(&h.ctx), "the menu closed");
        assert_eq!(h.cursor, egui::CursorIcon::Grab);
    }

    /// Presses on page 0's text and holds the pointer at `at`; the offsets
    /// after each of `seconds` seconds.
    fn hold_selecting_at(h: &mut Harness, at: egui::Pos2, seconds: usize) -> Vec<(f32, f32)> {
        let from = screen_pos(h, 0, 73.0, 95.0);
        let button = |pressed| Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::SHIFT,
        };
        h.modifiers = Modifiers::SHIFT;
        h.frames(1, vec![Event::PointerMoved(from)]);
        h.frames(1, vec![button(true)]);
        h.frames(1, vec![Event::PointerMoved(at)]);
        let mut offsets = vec![h.app.view.offset()];
        for _ in 0..seconds {
            h.frames(60, vec![]);
            offsets.push(h.app.view.offset());
        }
        h.frames(1, vec![button(false)]);
        h.modifiers = Modifiers::NONE;
        offsets
    }

    fn long_selecting() -> Harness {
        let engine = TextEngine::new(&[&["the cat sat", "on the mat"] as &[&str]; 30]);
        let mut h = searching(&engine);
        h.until(|h| matches!(h.app.texts.get(0), noido_core::PageTextState::Known(_)));
        h
    }

    #[test]
    fn edge_scroll_speeds_up_while_held() {
        let mut h = long_selecting();
        let edge = h.app.last_scroll.unwrap().inner.center_bottom() - vec2(0.0, 1.0);
        let o = hold_selecting_at(&mut h, edge, 2);
        let (first, second) = (o[1].1 - o[0].1, o[2].1 - o[1].1);
        assert!(first > 0.0, "{o:?}");
        assert!(second > first * 1.5, "{o:?}");
    }

    #[test]
    fn edge_scroll_speed_up_starts_again_after_leaving_the_band() {
        let mut h = long_selecting();
        let inner = h.app.last_scroll.unwrap().inner;
        let edge = inner.center_bottom() - vec2(0.0, 1.0);
        let from = screen_pos(&h, 0, 73.0, 95.0);
        h.modifiers = Modifiers::SHIFT;
        h.frames(1, vec![Event::PointerMoved(from)]);
        h.frames(
            1,
            vec![Event::PointerButton {
                pos: from,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::SHIFT,
            }],
        );
        let second_at = |h: &mut Harness| {
            let start = h.app.view.offset().1;
            h.frames(60, vec![]);
            h.app.view.offset().1 - start
        };
        h.frames(1, vec![Event::PointerMoved(edge)]);
        let first = second_at(&mut h);
        h.frames(1, vec![Event::PointerMoved(inner.center())]);
        h.frames(10, vec![]);
        h.frames(1, vec![Event::PointerMoved(edge)]);
        let again = second_at(&mut h);
        assert!(first > 0.0);
        assert!(again < first * 1.25, "first {first}, again {again}");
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

    #[test]
    fn colour_swatch_in_bar_creates_highlight_and_selects_it() {
        let (mut h, _) = selecting();
        highlight_the_cat(&mut h);
        // The new highlight is selected for editing, so the reader can
        // recolour or delete it without clicking it again.
        assert_eq!(h.app.select.editing, Some(0));
        assert_eq!(selected_on(&h, 0), Some(0..7));
        assert!(h.app.select.bar_rect.is_some(), "the bar stays open");
        assert!(h.app.select.delete_rect.is_some(), "the bar offers delete");
        // The quote may arrive from the text thread at any time.
        let items: Vec<_> = h
            .app
            .annotations
            .items()
            .iter()
            .map(|i| Annotation {
                quote: None,
                ..i.clone()
            })
            .collect();
        assert_eq!(
            items,
            [Annotation::new(
                Caret { page: 0, char: 0 },
                Caret { page: 0, char: 7 },
                HighlightColour::Yellow
            )]
        );
    }

    #[test]
    fn highlight_is_drawn_and_follows_zoom() {
        let (mut h, _) = selecting();
        highlight_the_cat(&mut h);
        let dark = h.ctx.global_style().visuals.dark_mode;
        let fill = select::highlight_fill(HighlightColour::Yellow, dark);
        let at = screen_pos(&h, 0, 80.0, 95.0);
        assert!(
            filled_with(&h, fill).iter().any(|r| r.contains(at)),
            "not drawn at {at:?}"
        );
        h.press(egui::Key::Equals, Modifiers::COMMAND);
        h.frames(3, vec![]);
        let zoomed = screen_pos(&h, 0, 80.0, 95.0);
        let rects = filled_with(&h, fill);
        assert!(
            rects.iter().any(|r| r.contains(zoomed)),
            "not at {zoomed:?}"
        );
        assert!(!rects.iter().any(|r| r.contains(at)), "still at {at:?}");
    }

    // ---- Anchoring highlights ----

    fn quotes(h: &Harness) -> Vec<Option<String>> {
        h.app
            .annotations
            .items()
            .iter()
            .map(|i| i.quote.as_ref().map(|q| q.exact.clone()))
            .collect()
    }

    #[test]
    fn made_highlight_gains_a_quote() {
        let (mut h, _) = selecting();
        highlight_the_cat(&mut h);
        h.until(|h| h.app.annotations.items()[0].quote.is_some());
        assert_eq!(quotes(&h), vec![Some("the cat".to_owned())]);
    }

    #[test]
    fn reload_moves_a_highlight_with_its_text() {
        let (mut h, _) = selecting();
        highlight_the_cat(&mut h);
        h.until(|h| h.app.annotations.items()[0].quote.is_some());
        let moved =
            TextEngine::new(&[&["so the cat sat", "on the mat"], &["a dog"], &["one more"]]);
        h.reload(Arc::new(moved), recompiled_key());
        h.until(|h| h.app.annotations.items()[0].span().0.char == 3);
        let item = &h.app.annotations.items()[0];
        assert_eq!((item.span().0.char, item.span().1.char), (3, 10));
        assert!(!item.orphaned);
    }

    #[test]
    fn a_highlight_made_during_a_reload_gets_its_quote() {
        let (mut h, _) = selecting();
        highlight_the_cat(&mut h);
        h.until(|h| h.app.annotations.items()[0].quote.is_some());
        let moved =
            TextEngine::new(&[&["so the cat sat", "on the mat"], &["a dog"], &["one more"]])
                .gated();
        h.reload(Arc::new(moved.clone()), recompiled_key());
        h.app.annotations.add(Annotation::new(
            Caret { page: 1, char: 0 },
            Caret { page: 1, char: 5 },
            HighlightColour::Yellow,
        ));
        h.app.anchor(true, false);
        assert_eq!(h.app.annotations.items().len(), 2);
        moved.open_gate();
        h.until(|h| {
            let items = h.app.annotations.items();
            items[0].span().0.char == 3 && items[1].quote.is_some()
        });
        let items = h.app.annotations.items();
        assert_eq!(items[0].span().0.char, 3);
        assert!(items[1].quote.is_some(), "no quote: {:?}", quotes(&h));
    }

    #[test]
    fn reload_orphans_a_highlight_whose_text_went() {
        let (mut h, _) = selecting();
        highlight_the_cat(&mut h);
        h.until(|h| h.app.annotations.items()[0].quote.is_some());
        let gone = TextEngine::new(&[&["a dog sat", "on the mat"], &["a dog"], &["one more"]]);
        h.reload(Arc::new(gone), recompiled_key());
        h.until(|h| h.app.annotations.items()[0].orphaned);
        assert!(h.app.annotations.items()[0].orphaned);
        h.frames(2, vec![]);
        let dark = h.ctx.global_style().visuals.dark_mode;
        let fill = select::highlight_fill(HighlightColour::Yellow, dark);
        assert!(filled_with(&h, fill).is_empty(), "still drawn");
        assert_eq!(h.app.doc_state().unwrap().annotations.len(), 1);
    }

    #[test]
    fn reload_with_fewer_pages_keeps_drawing() {
        let (mut h, _) = selecting();
        h.app.annotations.add(Annotation::new(
            Caret { page: 2, char: 0 },
            Caret { page: 2, char: 3 },
            HighlightColour::Yellow,
        ));
        h.app.anchor(true, false);
        h.until(|h| h.app.annotations.items()[0].quote.is_some());
        let shorter = TextEngine::new(&[&["the cat sat", "on the mat"]]);
        h.reload(Arc::new(shorter), recompiled_key());
        h.until(|h| {
            let item = &h.app.annotations.items()[0];
            item.orphaned || item.span().0.part == 0
        });
        let item = &h.app.annotations.items()[0];
        assert!(item.orphaned || item.span().0.part == 0, "{item:?}");
    }

    #[test]
    fn change_during_anchoring_is_kept() {
        let engine =
            TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated();
        engine.open_gate();
        let mut h = searching(&engine);
        h.until(|h| matches!(h.app.texts.get(0), noido_core::PageTextState::Known(_)));
        // The text thread forgets the page, and reads it again behind the gate.
        h.app.search_state.forget(0);
        engine.close_gate();
        highlight_the_cat(&mut h);
        // A second highlight, on the line below, while the first waits.
        h.app.select.clear();
        drag_text(&mut h, 0, (73.0, 115.0), (100.0, 115.0), Modifiers::SHIFT);
        h.frames(1, vec![]);
        let index = HighlightColour::ALL.len() - 1;
        let swatch = h.app.select.swatches[index].expect("the bar offers the colours");
        h.click(swatch.center());
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items().len(), 2);
        engine.open_gate();
        h.until(|h| h.app.annotations.items().iter().all(|i| i.quote.is_some()));
        assert!(quotes(&h).iter().all(Option::is_some), "{:?}", quotes(&h));
        assert_eq!(h.app.annotations.items().len(), 2);
    }

    /// A gated `selecting()`: the text thread reads page 0 again behind a
    /// closed gate, so anchoring waits until it opens.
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

    /// Makes a second highlight on "on the" with the last swatch.
    fn highlight_on_the(h: &mut Harness) {
        h.app.select.clear();
        drag_text(h, 0, (73.0, 115.0), (100.0, 115.0), Modifiers::SHIFT);
        h.frames(1, vec![]);
        let index = HighlightColour::ALL.len() - 1;
        let swatch = h.app.select.swatches[index].expect("the bar offers the colours");
        h.click(swatch.center());
        h.frames(1, vec![]);
    }

    #[test]
    fn a_colour_changed_during_anchoring_is_kept() {
        let (mut h, engine) = selecting_gated();
        highlight_the_cat(&mut h);
        assert_eq!(h.app.select.editing, Some(0));
        let swatch = h.app.select.swatches[1].expect("the bar offers the colours");
        h.click(swatch.center());
        h.frames(1, vec![]);
        assert_eq!(
            h.app.annotations.items()[0].colour,
            Some(HighlightColour::ALL[1])
        );
        engine.open_gate();
        h.until(|h| h.app.annotations.items()[0].quote.is_some());
        assert!(h.app.annotations.items()[0].quote.is_some(), "no quote");
        assert_eq!(
            h.app.annotations.items()[0].colour,
            Some(HighlightColour::ALL[1])
        );
    }

    #[test]
    fn a_removal_during_anchoring_is_kept() {
        let (mut h, engine) = selecting_gated();
        highlight_the_cat(&mut h);
        highlight_on_the(&mut h);
        assert_eq!(h.app.annotations.items().len(), 2);
        let delete = h.app.select.delete_rect.expect("the bar offers delete");
        h.click(delete.center());
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items().len(), 1);
        engine.open_gate();
        h.until(|h| h.app.annotations.items()[0].quote.is_some());
        assert_eq!(h.app.annotations.items().len(), 1);
        assert_eq!(quotes(&h), vec![Some("the cat".to_owned())]);
    }

    #[test]
    fn a_relocation_drops_editing() {
        let (mut h, _) = selecting();
        highlight_the_cat(&mut h);
        h.until(|h| h.app.annotations.items()[0].quote.is_some());
        let moved =
            TextEngine::new(&[&["so the cat sat", "on the mat"], &["a dog"], &["one more"]])
                .gated();
        h.reload(Arc::new(moved.clone()), recompiled_key());
        let (start, end) = {
            let item = &h.app.annotations.items()[0];
            (item.span().0, item.span().1)
        };
        h.app.select.editing = Some(0);
        h.app.select.selection = Some(noido_core::Selection {
            anchor: noido_core::Spot::At(start.into()),
            focus: noido_core::Spot::At(end.into()),
        });
        moved.open_gate();
        h.until(|h| h.app.annotations.items()[0].span().0.char == 3);
        assert_eq!(h.app.annotations.items()[0].span().0.char, 3);
        assert_eq!(h.app.select.editing, None);
        assert_eq!(h.app.select.selection, None);
    }

    /// A harness for a document opened with `highlight` saved, its file
    /// `edited` since or not.
    fn opened_with(
        engine: TextEngine,
        highlight: Annotation,
        edited: bool,
    ) -> (Harness, tempfile::TempDir) {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let saved_as = if edited {
            DocKey::new(b"the old version", std::path::Path::new("/test.pdf"))
        } else {
            test_key()
        };
        let state = DocState {
            frame: None,
            view: ViewState {
                zoom: noido_core::ZoomMode::FitWidth,
                scale: 1.0,
                continuous: true,
                dual: false,
                odd_left: true,
                gapless: false,
                centre: noido_core::DocPoint {
                    page: 0,
                    x: 306.0,
                    y: 400.0,
                },
            },
            sidebar: SidebarState::default(),
            history: History::default(),
            annotations: vec![highlight],
            pins: Pins::default(),
            pagelet: None,
            anchor: None,
            transforms: noido_core::PageTransforms::default(),
        };
        let first = store.load(saved_as).0;
        store.save(&first, &state).unwrap();
        let (slot, restored) = store.load(test_key());
        assert_eq!(slot.edited(), edited);
        let searcher = engine.clone();
        let path = dir.path().to_owned();
        let h = Harness::build_with(Arc::new(engine), move |app| {
            app.with_searcher(TextSearcher::start(
                Arc::new(searcher),
                PdfBytes::default(),
                noido_render::Transforms::default(),
                Box::new(|| {}),
            ))
            .with_persistence(Store::at(&path), slot, restored)
        });
        (h, dir)
    }

    // Markdown, through the engine the windows use.

    fn markdown_bytes(source: &str) -> PdfBytes {
        PdfBytes::from(source.as_bytes().to_vec())
    }

    /// A harness for the markdown `bytes` as `document::open` starts one:
    /// one `AnyEngine` for the renderer and the text thread, with the
    /// state in the store at `dir` restored if there is any.
    fn markdown_harness(bytes: &PdfBytes, dir: &std::path::Path) -> Harness {
        let engine = Arc::new(crate::document::AnyEngine::new());
        let searcher = engine.clone();
        let text = bytes.clone();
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
                .with_persistence(store, slot, restored)
            },
        );
        h.until(|h| matches!(h.app.texts.get(0), noido_core::PageTextState::Known(_)));
        h
    }

    fn fixture_markdown() -> PdfBytes {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/sample.md");
        PdfBytes::from(std::fs::read(path).unwrap())
    }

    #[test]
    fn a_markdown_fixture_opens_and_searches() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = markdown_harness(&fixture_markdown(), dir.path());
        assert!(h.app.locations.reflows());
        search_for(&mut h, "strong");
        assert_eq!(h.app.search_state.hits.len(), 1);
    }

    #[test]
    fn a_search_finds_words_split_at_a_hyphen_in_the_source() {
        // Words of every length before it, so that some line ends at the
        // hyphen; few enough to stay on one page, as a search is by page.
        let source: String = (0..50)
            .map(|i| format!("{} well-known ", "o".repeat(i % 13 + 1)))
            .collect();
        let dir = tempfile::TempDir::new().unwrap();
        let bytes = markdown_bytes(&source);
        // A line really ends at a source hyphen, and the next starts with
        // the rest of the word.
        let document = crate::document::AnyEngine::new()
            .open(bytes.clone())
            .unwrap();
        assert_eq!(document.page_count(), 1);
        let broken = noido_text::PageText::new(document.text(0).unwrap())
            .text()
            .contains("well-\nknown");
        assert!(broken, "no line ends in \"well-\" before \"known\"");
        let mut h = markdown_harness(&bytes, dir.path());
        search_for(&mut h, "well-known");
        assert_eq!(h.app.search_state.hits.len(), 50);
        search_for(&mut h, "wellknown");
        assert_eq!(h.app.search_state.hits.len(), 0);
    }

    #[test]
    fn a_highlight_on_markdown_comes_back_on_the_same_characters() {
        let dir = tempfile::TempDir::new().unwrap();
        let bytes = fixture_markdown();
        let mut h = markdown_harness(&bytes, dir.path());
        // The glyphs of "heading" (the first page is the title) from the
        // engine itself.
        let document = crate::document::AnyEngine::new()
            .open(bytes.clone())
            .unwrap();
        let glyphs = document.text(0).unwrap();
        let all: String = glyphs.iter().map(|g| g.text.as_str()).collect();
        let word = "heading";
        let starts: Vec<usize> = glyphs
            .iter()
            .scan(0, |at, g| {
                let start = *at;
                *at += g.text.len();
                Some(start)
            })
            .collect();
        let at = all.find(word).unwrap();
        let first = starts.iter().position(|s| *s == at).unwrap();
        let last = starts
            .iter()
            .position(|s| *s == at + word.len() - 1)
            .unwrap();
        let (from, _) = glyphs[first].quad.bounds();
        let (_, to) = glyphs[last].quad.bounds();
        let y = (from.y + to.y) / 2.0;
        drag_text(
            &mut h,
            0,
            (from.x + 0.5, y),
            (to.x - 0.5, y),
            Modifiers::SHIFT,
        );
        h.frames(1, vec![]);
        let swatch = h.app.select.swatches[0].expect("the bar offers the colours");
        h.click(swatch.center());
        h.frames(1, vec![]);
        let made = h.app.annotations.items().to_vec();
        assert_eq!(made.len(), 1);

        let state = h.app.doc_state().unwrap();
        let store = Store::at(dir.path());
        store.save(&test_slot(dir.path()), &state).unwrap();
        store.flush();
        drop(h);
        let again = markdown_harness(&bytes, dir.path());
        let restored = again.app.annotations.items();
        assert_eq!(
            (restored[0].span().0, restored[0].span().1),
            (made[0].span().0, made[0].span().1)
        );
        assert!(!restored[0].orphaned);

        let map = document.locations();
        let selected = |highlight: &Annotation| {
            let text = noido_text::PageText::new(glyphs.clone());
            let range = highlight.on_page(0, text.char_count(), &map).unwrap();
            text.text()
                .chars()
                .skip(range.start)
                .take(range.len())
                .collect::<String>()
        };
        assert_eq!(selected(&made[0]), "heading");
        assert_eq!(selected(&restored[0]), "heading");
    }

    fn the_cat() -> Annotation {
        Annotation::new(
            Caret { page: 0, char: 0 },
            Caret { page: 0, char: 7 },
            HighlightColour::Yellow,
        )
    }

    #[test]
    fn opening_fills_a_missing_quote() {
        let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]);
        let (mut h, _dir) = opened_with(engine, the_cat(), false);
        h.until(|h| h.app.annotations.items()[0].quote.is_some());
        assert_eq!(quotes(&h), vec![Some("the cat".to_owned())]);
    }

    #[test]
    fn opening_an_edited_file_takes_no_new_quote() {
        let engine =
            TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated();
        let (mut h, _dir) = opened_with(engine.clone(), the_cat(), true);
        assert!(h.app.anchoring.sent.is_some(), "anchoring was asked for");
        engine.open_gate();
        h.until(|h| h.app.anchoring.sent.is_none());
        assert!(h.app.anchoring.sent.is_none(), "never answered");
        assert_eq!(quotes(&h), vec![None]);
    }

    #[test]
    fn a_resized_highlight_gets_a_quote_for_its_new_range() {
        let (mut h, _) = selecting();
        highlight_the_cat(&mut h);
        h.until(|h| h.app.annotations.items()[0].quote.is_some());
        h.frames(1, vec![]);
        let end = h.app.select.handles[1].expect("the end's handle shows");
        let step = screen_pos(&h, 0, 126.0, 95.0).x - screen_pos(&h, 0, 114.0, 95.0).x;
        h.drag(end, vec2(step, 0.0));
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items()[0].span().1.char, 9);
        h.until(|h| h.app.annotations.items()[0].quote.is_some());
        assert_eq!(quotes(&h), vec![Some("the cat s".to_owned())]);
    }

    #[test]
    fn undo_to_a_list_without_a_quote_fills_it_again() {
        let (mut h, engine) = selecting_gated();
        highlight_the_cat(&mut h);
        highlight_on_the(&mut h);
        engine.open_gate();
        h.until(|h| h.app.annotations.items().iter().all(|i| i.quote.is_some()));
        // The list before the second highlight was kept without a quote.
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.until(|h| h.app.annotations.items().len() == 1 && h.app.anchoring.sent.is_none());
        assert_eq!(quotes(&h), vec![Some("the cat".to_owned())]);
    }

    #[test]
    fn undo_and_redo_highlight_creation() {
        let (mut h, _) = selecting();
        highlight_the_cat(&mut h);
        assert_eq!(h.app.annotations.items().len(), 1);
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert!(h.app.annotations.items().is_empty());
        h.press(egui::Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items().len(), 1);
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert!(h.app.annotations.items().is_empty());
        h.press(egui::Key::Y, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items().len(), 1);
    }

    // Editing a highlight.

    /// Clicks the yellow highlight on "the cat", selecting it for editing.
    fn click_the_highlight(h: &mut Harness) {
        let at = screen_pos(h, 0, 85.0, 95.0);
        h.click(at);
        h.frames(1, vec![]);
        assert_eq!(h.app.select.editing, Some(0));
    }

    /// Makes the yellow highlight on "the cat" and selects it for editing.
    fn select_the_highlight(h: &mut Harness) {
        highlight_the_cat(h);
        click_the_highlight(h);
    }

    /// The fill the selection is painted with, at the theme's opacity.
    fn selection_fill(h: &Harness) -> Color32 {
        h.ctx
            .global_style()
            .visuals
            .selection
            .bg_fill
            .gamma_multiply(SELECTION_OPACITY)
    }

    #[test]
    fn click_highlight_selects_it_with_tool_off_and_shows_handles_and_delete() {
        let (mut h, _) = selecting();
        highlight_the_cat(&mut h);
        click_the_highlight(&mut h);
        assert!(!h.app.select.tool, "the select tool is off");
        assert!(
            h.app.select.handles[0].is_some(),
            "the start's handle shows"
        );
        assert!(h.app.select.handles[1].is_some(), "the end's handle shows");
        assert!(h.app.select.delete_rect.is_some(), "the bar offers delete");
        let fill = selection_fill(&h);
        assert!(
            filled_with(&h, fill).is_empty(),
            "the selected highlight is not painted blue"
        );
        let empty = screen_pos(&h, 0, 300.0, 400.0);
        h.click(empty);
        h.frames(1, vec![]);
        assert_eq!(h.app.select.editing, None);
        assert_eq!(h.app.select.selection, None);
    }

    #[test]
    fn click_highlight_selects_it_with_tool_on() {
        let (mut h, _) = selecting();
        highlight_the_cat(&mut h);
        h.press(egui::Key::S, Modifiers::NONE);
        h.frames(1, vec![]);
        assert!(h.app.select.tool);
        click_the_highlight(&mut h);
        assert_eq!(selected_on(&h, 0), Some(0..7));
    }

    #[test]
    fn bar_hangs_from_the_click_on_a_highlight() {
        let (mut h, _) = selecting();
        let caret = |char| Caret { page: 0, char };
        // "the cat sat": a highlight long enough that its end sits well
        // away from a click near its start.
        h.app.annotations.add(Annotation::new(
            caret(0),
            caret(11),
            HighlightColour::Yellow,
        ));
        let click = screen_pos(&h, 0, 75.0, 95.0);
        h.click(click);
        h.frames(1, vec![]);
        assert_eq!(h.app.select.editing, Some(0));
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        // Hung from the click, the gap above it.
        assert!(
            (bar.bottom() - (click.y - SELECTION_BAR_GAP)).abs() <= 1.0,
            "the bar {bar:?} does not hang from the click at {click:?}"
        );
        // Centred on the click, or as near the window's left edge as a
        // bar this wide can get.
        assert!(
            (bar.center().x - click.x).abs() <= 3.0 || bar.left() <= 1.0,
            "the bar {bar:?} is not over the click at {click:?}"
        );
        let line_top = screen_pos(&h, 0, 100.0, 90.4).y;
        assert!(
            bar.bottom() <= line_top,
            "the bar {bar:?} is not above the line at {line_top}"
        );

        // Further into the highlight there is room to centre it, and the
        // highlight's own end (its right edge) is the wrong place.
        past_double_click(&mut h);
        let into = screen_pos(&h, 0, 127.0, 95.0);
        h.click(into);
        h.frames(1, vec![]);
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        assert!(
            (bar.center().x - into.x).abs() <= 3.0,
            "the bar {bar:?} is not over the click at {into:?}"
        );
    }

    /// The bar is drawn hanging from `at`: the gap above it and centred on
    /// it, or as near the window's left edge as a bar this wide can get.
    fn assert_bar_hangs_from(h: &Harness, at: egui::Pos2) {
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        assert!(
            (bar.bottom() - (at.y - SELECTION_BAR_GAP)).abs() <= 1.0,
            "the bar {bar:?} does not hang from {at:?}"
        );
        assert!(
            (bar.center().x - at.x).abs() <= 3.0 || bar.left() <= 1.0,
            "the bar {bar:?} is not over {at:?}"
        );
    }

    /// The bar is drawn above the selection's first line, centred on `x`
    /// or as near the window's left edge as a bar this wide can get.
    fn assert_bar_above_the_start(h: &Harness, x: f32) {
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        let (top, _) = h.app.select.caret_lines[0].expect("the start is placed");
        assert!(
            (bar.bottom() - (top.y - SELECTION_BAR_GAP)).abs() <= 1.0,
            "the bar {bar:?} is not above the start at {top:?}"
        );
        assert!(
            (bar.center().x - x).abs() <= 3.0 || bar.left() <= 1.0,
            "the bar {bar:?} is not over {x}"
        );
    }

    #[test]
    fn clicking_a_highlight_keeps_the_bar_by_the_mouse() {
        let (mut h, _) = selecting();
        let caret = |char| Caret { page: 0, char };
        h.app.annotations.add(Annotation::new(
            caret(0),
            caret(21),
            HighlightColour::Yellow,
        ));
        let click = screen_pos(&h, 0, 127.0, 95.0);
        h.click(click);
        h.frames(2, vec![]);
        assert_eq!(h.app.select.editing, Some(0));
        assert_bar_hangs_from(&h, click);
    }

    #[test]
    fn bar_goes_above_an_upward_drag() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (130.0, 115.0), (127.0, 95.0), Modifiers::SHIFT);
        h.frames(1, vec![]);
        assert_bar_above_the_start(&h, screen_pos(&h, 0, 127.0, 95.0).x);
    }

    #[test]
    fn bar_goes_above_one_line_at_the_mouses_x() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (73.0, 95.0), (200.0, 95.0), Modifiers::SHIFT);
        h.frames(1, vec![]);
        assert_bar_above_the_start(&h, screen_pos(&h, 0, 200.0, 95.0).x);
    }

    #[test]
    fn bar_goes_above_a_selections_start_handle_let_go() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (73.0, 95.0), (130.0, 95.0), Modifiers::SHIFT);
        h.frames(1, vec![]);
        let knob = h.app.select.handles[0].expect("the start's handle shows");
        let by = vec2(screen_pos(&h, 0, 114.0, 95.0).x - knob.x, 0.0);
        h.drag(knob, by);
        h.frames(2, vec![]);
        assert_bar_above_the_start(&h, (knob + by).x);
    }

    #[test]
    fn bar_goes_above_a_highlights_start_handle_let_go() {
        let (mut h, _) = selecting();
        let caret = |char| Caret { page: 0, char };
        h.app.annotations.add(Annotation::new(
            caret(0),
            caret(11),
            HighlightColour::Yellow,
        ));
        h.click(screen_pos(&h, 0, 127.0, 95.0));
        h.frames(1, vec![]);
        let knob = h.app.select.handles[0].expect("the start's handle shows");
        let by = vec2(screen_pos(&h, 0, 114.0, 95.0).x - knob.x, 0.0);
        h.drag(knob, by);
        h.frames(2, vec![]);
        assert_eq!(h.app.select.editing, Some(0));
        assert_bar_above_the_start(&h, (knob + by).x);
    }

    /// The bar is drawn below the selection's last knob, and below the mouse
    /// if that is further down, as it is on a handle let go.
    fn assert_bar_below_the_end(h: &Harness, mouse: egui::Pos2) {
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        let (_, bottom) = h.app.select.caret_lines[1].expect("the end is placed");
        let clear = bottom.y.max(mouse.y) + BELOW_END;
        assert!(
            (bar.top() - clear).abs() <= 1.0,
            "the bar {bar:?} is not below the end at {bottom:?} and the mouse at {mouse:?}"
        );
    }

    /// Over more than one line, which end a handle is decides where the bar
    /// goes. On one line it goes above either way.
    #[test]
    fn bar_goes_above_a_two_line_selections_start_handle_let_go() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (73.0, 95.0), (127.0, 115.0), Modifiers::SHIFT);
        h.frames(2, vec![]);
        let knob = h.app.select.handles[0].expect("the start's handle shows");
        let by = vec2(12.0, 0.0);
        h.drag(knob, by);
        h.frames(2, vec![]);
        assert_bar_above_the_start(&h, (knob + by).x);
    }

    #[test]
    fn bar_goes_below_a_two_line_selections_end_handle_let_go() {
        let (mut h, _) = selecting();
        // Made upwards, so that the end let go of differs from the one before.
        drag_text(&mut h, 0, (127.0, 115.0), (73.0, 95.0), Modifiers::SHIFT);
        h.frames(2, vec![]);
        let knob = h.app.select.handles[1].expect("the end's handle shows");
        let by = vec2(12.0, 0.0);
        h.drag(knob, by);
        h.frames(2, vec![]);
        assert_bar_below_the_end(&h, knob + by);
    }

    #[test]
    fn bar_goes_above_an_end_handle_let_go_across_the_start() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (73.0, 115.0), (127.0, 115.0), Modifiers::SHIFT);
        h.frames(2, vec![]);
        let knob = h.app.select.handles[1].expect("the end's handle shows");
        let to = screen_pos(&h, 0, 100.0, 95.0);
        let by = vec2(to.x - knob.x, to.y - knob.y + 6.0);
        h.drag(knob, by);
        h.frames(2, vec![]);
        assert_eq!(h.app.select.bar_end(), Some(0));
        assert_bar_above_the_start(&h, (knob + by).x);
    }

    /// A highlight over the two lines, clicked so that its bar is by the mouse.
    fn two_line_highlight(h: &mut Harness, click: (f32, f32)) {
        let caret = |char| Caret { page: 0, char };
        h.app.annotations.add(Annotation::new(
            caret(0),
            caret(21),
            HighlightColour::Yellow,
        ));
        h.click(screen_pos(h, 0, click.0, click.1));
        h.frames(2, vec![]);
        assert_eq!(h.app.select.editing, Some(0));
        assert_eq!(h.app.select.bar_end(), None);
    }

    #[test]
    fn bar_goes_above_a_two_line_highlights_start_handle_let_go() {
        let (mut h, _) = selecting();
        two_line_highlight(&mut h, (120.0, 115.0));
        let knob = h.app.select.handles[0].expect("the start's handle shows");
        let by = vec2(12.0, 0.0);
        h.drag(knob, by);
        h.frames(2, vec![]);
        assert_eq!(h.app.select.editing, Some(0));
        assert_bar_above_the_start(&h, (knob + by).x);
    }

    #[test]
    fn bar_goes_below_a_two_line_highlights_end_handle_let_go() {
        let (mut h, _) = selecting();
        two_line_highlight(&mut h, (75.0, 95.0));
        let knob = h.app.select.handles[1].expect("the end's handle shows");
        let by = vec2(-12.0, 0.0);
        h.drag(knob, by);
        h.frames(2, vec![]);
        assert_eq!(h.app.select.editing, Some(0));
        assert_bar_below_the_end(&h, knob + by);
    }

    #[test]
    fn a_highlights_handle_pressed_and_let_go_keeps_the_bar_by_the_click() {
        let (mut h, _) = selecting();
        two_line_highlight(&mut h, (75.0, 95.0));
        let before = h.app.select.bar_rect.expect("the bar is drawn");
        let knob = h.app.select.handles[1].expect("the end's handle shows");
        h.click(knob);
        h.frames(2, vec![]);
        assert_eq!(h.app.select.editing, Some(0));
        assert_eq!(h.app.select.bar_end(), None);
        assert_eq!(h.app.select.bar_rect, Some(before));
    }

    #[test]
    fn bar_clears_a_knob_scrolled_out_of_view() {
        let engine = TextEngine::new(&[
            &[
                "the cat sat",
                "on the mat",
                "a third one",
                "and a fourth",
                "and a fifth",
            ],
            &["a dog"],
        ]);
        let mut h = searching(&engine);
        h.until(|h| matches!(h.app.texts.get(0), noido_core::PageTextState::Known(_)));
        let caret = |char| Caret { page: 0, char };
        h.app.annotations.add(Annotation::new(
            caret(0),
            caret(55),
            HighlightColour::Yellow,
        ));
        h.frames(2, vec![]);
        h.click(screen_pos(&h, 0, 80.0, 155.0));
        h.frames(2, vec![]);
        let inner = h.app.last_scroll.unwrap().inner;
        let knob = |h: &Harness| {
            let (_, bottom) = h.app.select.caret_lines[0].expect("the start is placed");
            Rect::from_center_size(
                bottom + vec2(0.0, select::HANDLE_RADIUS),
                Vec2::splat(2.0 * select::HANDLE_RADIUS),
            )
        };
        // The wheel scrolls by what it is asked, with no momentum: the knob's
        // centre just above the view, so no handle shows but its lower part
        // is in view.
        let dy = knob(&h).center().y - (inner.top() - 3.0);
        h.frames(1, vec![Event::PointerMoved(inner.center())]);
        h.frames(
            30,
            vec![wheel(
                egui::MouseWheelUnit::Point,
                -dy,
                egui::MouseWheelSource::Wheel,
            )],
        );
        h.frames(30, vec![]);
        assert!(
            knob(&h).bottom() > inner.top(),
            "the knob is wholly out of view"
        );
        // A click on the highlight where the bar above it just fits in the
        // view, reaching over the knob's lower part.
        let size = h.app.select.bar_size.expect("the bar was measured");
        let click = pos2(
            screen_pos(&h, 0, 80.0, 95.0).x,
            inner.top() + 1.0 + size.y + SELECTION_BAR_GAP,
        );
        assert!(click.y - SELECTION_BAR_GAP - size.y < knob(&h).bottom());
        past_double_click(&mut h);
        h.click(click);
        h.frames(2, vec![]);
        assert_eq!(h.app.select.editing, Some(0));
        assert_eq!(h.app.select.handles[0], None);
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        assert!(
            !bar.intersects(knob(&h)),
            "the bar {bar:?} covers {:?}",
            knob(&h)
        );
    }

    #[test]
    fn a_highlights_handle_let_go_on_its_other_end_leaves_the_bar_where_it_is() {
        let (mut h, _) = selecting();
        two_line_highlight(&mut h, (75.0, 95.0));
        let before = h.app.select.bar_rect.expect("the bar is drawn");
        let from = h.app.select.handles[0].expect("the start's handle shows");
        let to = h.app.select.handles[1].expect("the end's handle shows");
        h.drag(from, to - from);
        h.frames(2, vec![]);
        // Nothing changed: the highlight keeps its range, and the bar its place.
        assert_eq!(h.app.select.editing, Some(0));
        assert_eq!(h.app.select.bar_rect, Some(before));
    }

    #[test]
    fn bar_goes_below_a_shift_click_extending_a_selection_downwards() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (150.0, 95.0), (127.0, 95.0), Modifiers::SHIFT);
        past_double_click(&mut h);
        let at = screen_pos(&h, 0, 300.0, 115.0);
        h.modifiers = Modifiers::SHIFT;
        h.click(at);
        h.frames(2, vec![]);
        h.modifiers = Modifiers::NONE;
        assert_bar_below_the_end(&h, at);
    }

    #[test]
    fn bar_goes_below_a_shift_click_extending_a_highlight_downwards() {
        let (mut h, _) = selecting();
        let caret = |char| Caret { page: 0, char };
        h.app
            .annotations
            .add(Annotation::new(caret(0), caret(7), HighlightColour::Yellow));
        h.click(screen_pos(&h, 0, 80.0, 95.0));
        h.frames(2, vec![]);
        past_double_click(&mut h);
        let at = screen_pos(&h, 0, 300.0, 115.0);
        h.modifiers = Modifiers::SHIFT;
        h.click(at);
        h.frames(2, vec![]);
        h.modifiers = Modifiers::NONE;
        assert_eq!(h.app.select.editing, Some(0));
        assert_bar_below_the_end(&h, at);
    }

    #[test]
    fn bar_goes_above_a_shift_click_extending_a_highlight_upwards() {
        let (mut h, _) = selecting();
        let caret = |char| Caret { page: 0, char };
        // Only the second line.
        h.app.annotations.add(Annotation::new(
            caret(12),
            caret(21),
            HighlightColour::Yellow,
        ));
        h.click(screen_pos(&h, 0, 110.0, 115.0));
        h.frames(2, vec![]);
        assert_eq!(h.app.select.editing, Some(0));
        past_double_click(&mut h);
        let at = screen_pos(&h, 0, 300.0, 95.0);
        h.modifiers = Modifiers::SHIFT;
        h.click(at);
        h.frames(2, vec![]);
        h.modifiers = Modifiers::NONE;
        assert_eq!(h.app.select.editing, Some(0));
        assert_bar_above_the_start(&h, at.x);
    }

    #[test]
    fn a_handle_pressed_and_let_go_leaves_the_bar_where_it_is() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (130.0, 115.0), (127.0, 95.0), Modifiers::SHIFT);
        h.frames(1, vec![]);
        let before = h.app.select.bar_rect.expect("the bar is drawn");
        let knob = h.app.select.handles[1].expect("the end's handle shows");
        h.click(knob);
        h.frames(2, vec![]);
        assert_eq!(h.app.select.bar_rect, Some(before));
    }

    #[test]
    fn bar_goes_above_a_double_click() {
        let (mut h, _) = selecting();
        click_times(&mut h, (127.0, 95.0), 2, Modifiers::SHIFT);
        assert_eq!(selected_on(&h, 0), Some(8..11));
        h.frames(1, vec![]);
        assert_bar_above_the_start(&h, screen_pos(&h, 0, 127.0, 95.0).x);
    }

    #[test]
    fn bar_goes_above_a_triple_click() {
        let (mut h, _) = selecting();
        click_times(&mut h, (127.0, 95.0), 3, Modifiers::SHIFT);
        assert_eq!(selected_on(&h, 0).map(|r| r.start), Some(0));
        h.frames(1, vec![]);
        assert_bar_above_the_start(&h, screen_pos(&h, 0, 127.0, 95.0).x);
    }

    #[test]
    fn bar_goes_above_a_shift_click_on_the_first_line() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (73.0, 115.0), (100.0, 115.0), Modifiers::SHIFT);
        past_double_click(&mut h);
        // Off to the side of the bar, which would take the press.
        let at = screen_pos(&h, 0, 300.0, 95.0);
        h.modifiers = Modifiers::SHIFT;
        h.click(at);
        h.frames(2, vec![]);
        h.modifiers = Modifiers::NONE;
        assert_bar_above_the_start(&h, at.x);
    }

    #[test]
    fn no_bar_after_a_double_click_on_a_page_without_text() {
        let engine = TextEngine::new(&[&[]]);
        let mut h = searching(&engine);
        h.until(|h| matches!(h.app.texts.get(0), noido_core::PageTextState::Known(_)));
        click_times(&mut h, (300.0, 400.0), 2, Modifiers::SHIFT);
        h.frames(1, vec![]);
        assert_eq!(h.app.select.selection, None);
        assert_eq!(h.app.select.bar_rect, None);
    }

    #[test]
    fn bar_stays_in_view_when_a_drag_is_released_past_the_windows_edge() {
        let (mut h, _) = selecting();
        let inner = h.app.last_scroll.unwrap().inner;
        let from = screen_pos(&h, 0, 73.0, 95.0);
        h.modifiers = Modifiers::SHIFT;
        h.drag(from, pos2(from.x + 200.0, inner.bottom() + 200.0) - from);
        h.modifiers = Modifiers::NONE;
        // The drag ran onto the next page; the bar waits for its text.
        h.until(|h| h.app.select.selection.is_some_and(|s| s.carets().is_some()));
        h.frames(2, vec![]);
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        assert!(
            inner.contains_rect(bar),
            "the bar {bar:?} is not within the view {inner:?}"
        );
    }

    #[test]
    fn panning_leaves_the_bar_on_its_page_point() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (73.0, 115.0), (127.0, 115.0), Modifiers::SHIFT);
        h.frames(1, vec![]);
        let offset = h.app.view.offset();
        drag_text(&mut h, 0, (300.0, 400.0), (300.0, 370.0), Modifiers::NONE);
        h.frames(1, vec![]);
        assert_ne!(h.app.view.offset(), offset, "the drag did not pan");
        let bar_at = h.app.select.bar_at.expect("the bar has its point");
        let point = screen_pos(&h, 0, 127.0, 115.0);
        assert!(
            (bar_at - point).length() <= 1.0,
            "the bar hangs from {bar_at:?}, not its page point at {point:?}"
        );
    }

    /// The knob of each end is free of the bar.
    fn assert_bar_clears_the_handles(h: &Harness) {
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        for knob in h.app.select.handles.into_iter().flatten() {
            let knob = Rect::from_center_size(knob, Vec2::splat(2.0 * select::HANDLE_RADIUS));
            assert!(!bar.intersects(knob), "the bar {bar:?} covers {knob:?}");
        }
    }

    /// The bar below the selection has its top this far under the end's
    /// caret, or the mouse past it: past the knob and the gap.
    const BELOW_END: f32 = 2.0 * select::HANDLE_RADIUS + SELECTION_BAR_GAP;

    #[test]
    fn bar_goes_past_a_mouse_let_go_below_the_text() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (73.0, 95.0), (130.0, 160.0), Modifiers::SHIFT);
        h.frames(2, vec![]);
        // Let go in the blank below the text: past the mouse too, so a
        // click where it let go does not land on the bar.
        let mouse = screen_pos(&h, 0, 130.0, 160.0);
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        assert!(
            (bar.top() - (mouse.y + BELOW_END)).abs() <= 1.0,
            "the bar {bar:?} is not below the mouse at {mouse:?}"
        );
    }

    #[test]
    fn bar_goes_below_a_drag_down() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (73.0, 95.0), (127.0, 115.0), Modifiers::SHIFT);
        h.frames(2, vec![]);
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        let (_, bottom) = h.app.select.caret_lines[1].expect("the end is placed");
        assert!(
            (bar.top() - (bottom.y + BELOW_END)).abs() <= 1.0,
            "the bar {bar:?} is not below the end at {bottom:?}"
        );
    }

    #[test]
    fn bar_goes_below_a_drag_down_at_any_zoom() {
        let (mut h, _) = selecting();
        // Zoomed out until the first line's knob reaches the second line.
        for _ in 0..4 {
            h.press(egui::Key::Minus, Modifiers::COMMAND);
            h.frames(3, vec![]);
        }
        assert!(h.app.view.layout().scale() < 0.7, "not zoomed out enough");
        // Zooming moved the page: back to its top, for the lines to be in view.
        h.frames(1, vec![Event::PointerMoved(pos2(600.0, 700.0))]);
        h.frames(
            2,
            vec![wheel(
                egui::MouseWheelUnit::Point,
                2000.0,
                egui::MouseWheelSource::Wheel,
            )],
        );
        drag_text(&mut h, 0, (73.0, 95.0), (127.0, 115.0), Modifiers::SHIFT);
        h.frames(2, vec![]);
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        let (_, bottom) = h.app.select.caret_lines[1].expect("the end is placed");
        assert!(
            bar.top() > bottom.y,
            "the bar {bar:?} is not below the end at {bottom:?}"
        );
    }

    #[test]
    fn clicking_a_highlight_moves_the_bar_off_a_handle_it_would_cover() {
        let (mut h, _) = selecting();
        let caret = |char| Caret { page: 0, char };
        h.app.annotations.add(Annotation::new(
            caret(0),
            caret(21),
            HighlightColour::Yellow,
        ));
        // On the second line, the bar over the mouse lands on the first's knob.
        h.click(screen_pos(&h, 0, 110.0, 115.0));
        h.frames(2, vec![]);
        assert_eq!(h.app.select.editing, Some(0));
        assert_bar_clears_the_handles(&h);
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        let (_, bottom) = h.app.select.caret_lines[1].expect("the end is placed");
        assert!(
            (bar.top() - (bottom.y + BELOW_END)).abs() <= 1.0,
            "the bar {bar:?} is not below the end at {bottom:?}"
        );
    }

    #[test]
    fn bar_is_placed_with_its_measured_size() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        h.frames(2, vec![]);
        let drawn = h.app.select.bar_rect.expect("the bar is drawn");
        assert_eq!(h.app.select.bar_size, Some(drawn.size()));
        // Told it is far wider, it is pushed that far in from the window's
        // edge, for the frame until it measures itself again.
        h.app.select.bar_size = Some(vec2(800.0, drawn.height()));
        h.frames(1, vec![]);
        let pushed = h.app.select.bar_rect.expect("the bar is drawn");
        assert!(
            (pushed.center().x - 400.0).abs() <= 1.0,
            "the bar {pushed:?} did not go by its size"
        );
        h.frames(1, vec![]);
        assert_eq!(h.app.select.bar_rect, Some(drawn));
    }

    #[test]
    fn making_a_highlight_leaves_the_bar_where_it_is() {
        let (mut h, _) = selecting();
        drag_text(&mut h, 0, (130.0, 115.0), (127.0, 95.0), Modifiers::SHIFT);
        h.frames(1, vec![]);
        let before = h.app.select.bar_rect.expect("the bar is drawn");
        let swatch = h.app.select.swatches[0].expect("the bar offers the colours");
        h.click(swatch.center());
        h.frames(2, vec![]);
        assert_eq!(h.app.select.editing, Some(0));
        assert_eq!(h.app.select.bar_rect, Some(before));
    }

    #[test]
    fn bar_follows_the_clicked_line_when_the_view_moves() {
        let (mut h, _) = selecting();
        let caret = |char| Caret { page: 0, char };
        h.app.annotations.add(Annotation::new(
            caret(0),
            caret(11),
            HighlightColour::Yellow,
        ));
        let click = screen_pos(&h, 0, 75.0, 95.0);
        h.click(click);
        h.frames(1, vec![]);
        let before = h.app.select.bar_rect.expect("the bar is drawn");
        assert!(
            (before.bottom() - (click.y - SELECTION_BAR_GAP)).abs() <= 1.0,
            "the bar {before:?} does not hang from the click at {click:?}"
        );

        // Move the view under the bar: the page point clicked moves on
        // screen, and the bar goes with it.
        h.frames(1, vec![Event::PointerMoved(pos2(450.0, 500.0))]);
        h.frames(
            1,
            vec![wheel(
                egui::MouseWheelUnit::Point,
                -60.0,
                egui::MouseWheelSource::Wheel,
            )],
        );
        h.frames(2, vec![]);
        let now = screen_pos(&h, 0, 75.0, 95.0);
        let after = h.app.select.bar_rect.expect("the bar is still drawn");
        assert_ne!(
            after.bottom(),
            before.bottom(),
            "the page did not move: {now:?} is still at the click {click:?}"
        );
        assert!(
            (after.bottom() - (now.y - SELECTION_BAR_GAP)).abs() <= 1.0,
            "the bar {after:?} is not above the clicked line now at {now:?}"
        );
    }

    #[test]
    fn bar_hides_when_the_clicked_line_leaves_the_view() {
        let (mut h, _) = selecting();
        let caret = |char| Caret { page: 0, char };
        h.app.annotations.add(Annotation::new(
            caret(0),
            caret(11),
            HighlightColour::Yellow,
        ));
        h.click(screen_pos(&h, 0, 75.0, 95.0));
        h.frames(1, vec![]);
        assert!(h.app.select.bar_rect.is_some(), "the bar is drawn");

        // Scrolled well past the clicked line, the bar goes with it and
        // out of the viewport.
        h.frames(1, vec![Event::PointerMoved(pos2(450.0, 500.0))]);
        h.frames(
            2,
            vec![wheel(
                egui::MouseWheelUnit::Point,
                -3000.0,
                egui::MouseWheelSource::Wheel,
            )],
        );
        assert!(
            h.app.select.bar_rect.is_none(),
            "the bar is still drawn at {:?}",
            h.app.select.bar_rect
        );

        // Back at the top, the bar hangs from the click again.
        for _ in 0..5 {
            h.frames(1, vec![Event::PointerMoved(pos2(450.0, 500.0))]);
            h.frames(
                2,
                vec![wheel(
                    egui::MouseWheelUnit::Point,
                    2000.0,
                    egui::MouseWheelSource::Wheel,
                )],
            );
        }
        let bar = h.app.select.bar_rect.expect("the bar is back");
        let click = screen_pos(&h, 0, 75.0, 95.0);
        assert!(
            (bar.bottom() - (click.y - SELECTION_BAR_GAP)).abs() <= 1.0,
            "the bar {bar:?} is not above the click now at {click:?}"
        );
    }

    #[test]
    fn copy_in_the_bar_keeps_the_highlight_selected() {
        let (mut h, _) = selecting();
        select_the_highlight(&mut h);
        let copy = h.text_rect("Copy").expect("the bar shows Copy");
        h.click(copy.center());
        h.frames(1, vec![]);
        assert_eq!(h.copied, vec!["the cat".to_owned()]);
        assert_eq!(h.app.select.editing, Some(0));
        assert_eq!(selected_on(&h, 0), Some(0..7));
        assert!(h.app.select.bar_rect.is_some(), "the bar stays open");
    }

    #[test]
    fn the_bar_and_its_swatches_are_bigger() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        h.frames(1, vec![]);
        let bar = h.app.select.bar_rect.expect("the bar is drawn");
        // The sizes as literals: a test against the constants would pass
        // whatever they were shrunk to.
        for swatch in h.app.select.swatches {
            let swatch = swatch.expect("the bar offers the colours");
            assert!(
                swatch.width() >= 27.0 && swatch.height() >= 27.0,
                "the swatch {swatch:?} is smaller than 27 points"
            );
        }
        assert!(
            bar.height() >= 48.0,
            "the bar is {} tall, not 48: {bar:?}",
            bar.height()
        );
    }

    #[test]
    fn the_bar_keeps_its_delete_button_until_there_is_a_highlight() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        h.frames(1, vec![]);
        let fresh = h.app.select.bar_rect.expect("the bar is drawn");
        // The button is there from the start, disabled, so the bar does
        // not widen under the pointer once a highlight is made.
        let delete = h
            .app
            .select
            .delete_rect
            .expect("the bar offers Delete before a highlight exists");
        h.click(delete.center());
        h.frames(1, vec![]);
        assert!(
            h.app.annotations.items().is_empty(),
            "a disabled Delete acted"
        );
        assert_eq!(selected_on(&h, 0), Some(0..7));
        assert!(h.app.select.delete_rect.is_some(), "the bar stays open");

        let swatch = h.app.select.swatches[0].expect("the bar offers the colours");
        h.click(swatch.center());
        h.frames(1, vec![]);
        assert_eq!(h.app.select.editing, Some(0));
        let made = h.app.select.bar_rect.expect("the bar is still drawn");
        assert_eq!(
            made.width(),
            fresh.width(),
            "the bar changed width when the highlight was made: {fresh:?} then {made:?}"
        );
    }

    #[test]
    fn the_bar_offers_a_swatch_for_every_colour() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        h.frames(1, vec![]);
        assert!(
            h.app.select.swatches.iter().all(Option::is_some),
            "the bar leaves a colour out: {:?}",
            h.app.select.swatches
        );
    }

    #[test]
    fn the_bar_rings_the_swatch_of_the_selected_colour() {
        let (mut h, _) = selecting();
        // Not Yellow: the first swatch, which a bar that always rings the
        // first one would still get right.
        highlight_the_cat_in(&mut h, HighlightColour::Blue);
        click_the_highlight(&mut h);
        // The bar fades in; let it reach full strength before reading it.
        h.frames(20, vec![]);
        let ring = h.ctx.global_style().visuals.selection.stroke.color;
        let ringed = |h: &Harness, colour: HighlightColour| {
            let index = HighlightColour::ALL
                .iter()
                .position(|c| *c == colour)
                .expect("the colour is offered");
            let swatch = h.app.select.swatches[index].expect("the bar offers the colours");
            stroked_circles(h, ring)
                .iter()
                .any(|(centre, radius)| swatch.contains(*centre) && *radius > select::SWATCH_RADIUS)
        };
        assert!(ringed(&h, HighlightColour::Blue), "blue is ringed");
        assert!(!ringed(&h, HighlightColour::Yellow), "yellow is not ringed");
        assert!(!ringed(&h, HighlightColour::Green), "green is not ringed");
    }

    #[test]
    fn hovering_a_swatch_names_its_colour() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        h.frames(1, vec![]);
        // The names as literals: a mis-mapped colour_name would still match
        // itself, so two colours sharing a name must fail here.
        let names = ["Yellow", "Green", "Blue", "Pink", "Purple"];
        for ((index, colour), name) in HighlightColour::ALL.into_iter().enumerate().zip(names) {
            let swatch = h.app.select.swatches[index].expect("the bar offers the colours");
            h.frames(1, vec![Event::PointerMoved(swatch.center())]);
            h.frames(40, vec![]);
            let Some(tip) = h.text_rect(name) else {
                panic!("{colour:?} is not named {name:?}");
            };
            // The bar sits over the selection, so a tooltip under the swatch
            // lands on the pointer and is unreadable.
            let bar = h.app.select.bar_rect.expect("the bar is drawn");
            assert!(
                tip.bottom() <= bar.top() + 0.5,
                "{name:?}'s tooltip {tip:?} is not above the bar {bar:?} (0.5px rounding allowed)"
            );
        }
    }

    #[test]
    fn drag_highlight_handle_resizes_it_and_undoes_in_one_step() {
        let (mut h, _) = selecting();
        select_the_highlight(&mut h);
        let end = h.app.select.handles[1].expect("the end's handle shows");
        let step = screen_pos(&h, 0, 126.0, 95.0).x - screen_pos(&h, 0, 114.0, 95.0).x;
        h.drag(end, vec2(step, 0.0));
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.get(0).unwrap().span().1.char, 9);
        assert_eq!(h.app.select.editing, Some(0));
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.get(0).unwrap().span().1.char, 7);
        assert_eq!(h.app.annotations.get(0).unwrap().span().0.char, 0);
        assert_eq!(h.app.select.editing, None);
    }

    /// Two short pages, both in view, their second's text held back; the
    /// highlight on page 0 is selected for editing and its end's handle is
    /// let go of on page 1, so both ends wait for page 1's text. Returns
    /// the point the end was placed from, and where the pointer let go.
    fn highlight_let_go_on_a_waiting_page()
    -> (Harness, TextEngine, noido_core::DocPoint, egui::Pos2) {
        let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"]])
            .with_sizes(vec![
                Size {
                    width: 612.0,
                    height: 300.0,
                };
                2
            ])
            .gated_pages(&[1]);
        let mut h = searching(&engine);
        h.until(|h| matches!(h.app.texts.get(0), noido_core::PageTextState::Known(_)));
        assert!(
            matches!(h.app.texts.get(1), noido_core::PageTextState::Unknown),
            "page 1's text is still to come"
        );
        select_the_highlight(&mut h);
        let end = h.app.select.handles[1].expect("the end's handle shows");
        let to = screen_pos(&h, 1, 95.0, 110.0);
        h.frames(1, vec![Event::PointerMoved(end)]);
        h.frames(
            1,
            vec![Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            }],
        );
        h.frames(1, vec![Event::PointerMoved(to)]);
        let Some(noido_core::Spot::Waiting(point)) = h.app.select.selection.map(|s| s.focus) else {
            panic!("the end waits: {:?}", h.app.select.selection);
        };
        assert_eq!(point.page, 1, "the end is on the page without text");
        h.frames(
            1,
            vec![Event::PointerButton {
                pos: to,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        h.frames(1, vec![]);
        assert_eq!(
            h.app.annotations.get(0).unwrap().span().1.char,
            7,
            "the highlight keeps its range until the text says what it is"
        );
        (h, engine, point, to)
    }

    /// An end let go of on a page whose text is still to come keeps the
    /// resize: the highlight takes the dragged range when the text arrives,
    /// rather than keeping its stored one and forgetting the drag.
    #[test]
    fn a_highlights_end_let_go_while_its_text_waits_is_kept() {
        let (mut h, engine, point, _) = highlight_let_go_on_a_waiting_page();
        engine.open_gate();
        h.until(|h| matches!(h.app.texts.get(1), noido_core::PageTextState::Known(_)));
        h.frames(2, vec![]);
        let noido_core::Spot::At(caret) =
            noido_core::spot_at(h.app.view.layout(), point, h.app.texts.get(1))
        else {
            panic!("page 1's text came; the end is placed");
        };
        assert_eq!(caret.page, 1);
        assert_eq!(
            h.app.annotations.get(0).unwrap().span().1,
            noido_engine::Location {
                part: 1,
                char: caret.char,
            },
            "the resize landed once the text came"
        );
    }

    /// While an end waits for its page's text, the highlight keeps showing
    /// the range it has, and its bar stays where the drag let go, rather
    /// than both vanishing until the text comes.
    #[test]
    fn a_highlight_whose_end_waits_keeps_its_range_and_bar() {
        let (h, engine, _point, at) = highlight_let_go_on_a_waiting_page();
        assert!(
            h.app.select.selection.is_some_and(|s| s.carets().is_none()),
            "the end is still waiting: nothing here is under test otherwise"
        );
        let dark = h.ctx.global_style().visuals.dark_mode;
        let fill = select::highlight_fill(HighlightColour::Yellow, dark);
        let shown = screen_pos(&h, 0, 85.0, 95.0);
        assert!(
            filled_with(&h, fill).iter().any(|r| r.contains(shown)),
            "the highlight is not drawn at {shown:?} while its end waits"
        );
        let bar_at = h
            .app
            .select
            .bar_at
            .expect("the bar hangs from where the drag let go");
        assert!(
            (bar_at - at).length() < 0.5,
            "the bar is at {bar_at:?}, not where the drag let go, {at:?}"
        );
        engine.open_gate();
    }

    /// Turning a page whose text is still to come moves the end waiting on
    /// it with the page: when the text comes, the end lands at the caret
    /// under where the mouse let go on the page as it is now, not under the
    /// point it was on before the turn.
    #[test]
    fn a_waiting_end_moves_with_its_page_turned() {
        let (mut h, engine, point, _) = highlight_let_go_on_a_waiting_page();
        let engine_size = Size {
            width: 612.0,
            height: 300.0,
        };
        let old = h.app.transforms.get(1);
        h.app.set_rotation(1, noido_core::Rotation::R90);
        h.frames(1, vec![]);
        let new = h.app.transforms.get(1);
        assert_eq!(new.rotation, noido_core::Rotation::R90, "page 1 turned");
        assert!(
            h.app.select.selection.is_some_and(|s| s.carets().is_none()),
            "the end still waits: nothing here is under test otherwise"
        );
        let moved = noido_core::PageTransform::remap(
            noido_engine::Point {
                x: point.x,
                y: point.y,
            },
            old,
            new,
            engine_size,
        );
        let remapped = noido_core::DocPoint {
            x: moved.x,
            y: moved.y,
            ..point
        };
        engine.open_gate();
        h.until(|h| matches!(h.app.texts.get(1), noido_core::PageTextState::Known(_)));
        h.frames(2, vec![]);
        let placed = |p: noido_core::DocPoint| match noido_core::spot_at(
            h.app.view.layout(),
            p,
            h.app.texts.get(1),
        ) {
            noido_core::Spot::At(caret) => caret,
            other => panic!("page 1's text came, so a point on it places: {other:?}"),
        };
        let stale = placed(point);
        let here = placed(remapped);
        assert_ne!(
            stale, here,
            "the turn must move the caret the point lands at"
        );
        assert_eq!(
            h.app.annotations.get(0).unwrap().span().1,
            noido_engine::Location {
                part: 1,
                char: here.char,
            },
            "the resize lands under the pointer on the turned page, \
             not at {stale:?} from before the turn"
        );
    }

    /// A highlight's handle dragged off a page leaves nothing painted
    /// there: the live range is the range, not the one it had before.
    #[test]
    fn a_highlights_handle_dragged_off_a_page_paints_nothing_there() {
        let engine =
            TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"]]).with_sizes(vec![
                Size {
                    width: 612.0,
                    height: 300.0,
                };
                2
            ]);
        let mut h = searching(&engine);
        h.until(|h| matches!(h.app.texts.get(1), noido_core::PageTextState::Known(_)));
        select_the_highlight(&mut h);
        // Take the end onto page 1 and let go: the highlight covers both.
        let end = h.app.select.handles[1].expect("the end's handle shows");
        let onto = screen_pos(&h, 1, 110.0, 110.0);
        h.drag(end, onto - end);
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.get(0).unwrap().span().1.part, 1);
        let dark = h.ctx.global_style().visuals.dark_mode;
        let fill = select::highlight_fill(HighlightColour::Yellow, dark);
        let covered = screen_pos(&h, 1, 75.0, 95.0);
        assert!(
            filled_with(&h, fill).iter().any(|r| r.contains(covered)),
            "page 1 is covered to begin with"
        );
        // Hold the end and drag it back onto page 0: page 1 is outside the
        // live range, so the highlight goes from it while the drag runs.
        let end = h.app.select.handles[1].expect("the end's handle shows");
        let back = screen_pos(&h, 0, 100.0, 120.0);
        h.frames(1, vec![Event::PointerMoved(end)]);
        h.frames(
            1,
            vec![Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            }],
        );
        h.frames(1, vec![Event::PointerMoved(back)]);
        assert!(
            !filled_with(&h, fill).iter().any(|r| r.contains(covered)),
            "the live range is not on page 1, but the stored one is painted there"
        );
    }

    #[test]
    fn dragging_a_handle_draws_the_live_range() {
        let (mut h, _) = selecting();
        select_the_highlight(&mut h);
        let end = h.app.select.handles[1].expect("the end's handle shows");
        let step = screen_pos(&h, 0, 126.0, 95.0).x - screen_pos(&h, 0, 114.0, 95.0).x;
        // Hold the end's handle and drag it two characters on, without
        // letting go.
        h.frames(1, vec![Event::PointerMoved(end)]);
        h.frames(
            1,
            vec![Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            }],
        );
        h.frames(1, vec![Event::PointerMoved(end + vec2(step, 0.0))]);
        assert_eq!(h.app.annotations.get(0).unwrap().span().1.char, 7);
        let dark = h.ctx.global_style().visuals.dark_mode;
        let fill = select::highlight_fill(HighlightColour::Yellow, dark);
        let live = screen_pos(&h, 0, 120.0, 95.0);
        assert!(
            filled_with(&h, fill).iter().any(|r| r.contains(live)),
            "the live range is not drawn at {live:?}"
        );
    }

    #[test]
    fn a_fresh_selection_drag_lets_go_of_the_highlight() {
        let (mut h, _) = selecting();
        select_the_highlight(&mut h);
        h.press(egui::Key::S, Modifiers::NONE);
        h.frames(1, vec![]);
        assert!(h.app.select.tool);
        drag_text(&mut h, 0, (90.0, 95.0), (112.0, 95.0), Modifiers::NONE);
        assert_eq!(h.app.select.editing, None);
        assert_eq!(selected_on(&h, 0), Some(3..7));
        let highlight = h.app.annotations.get(0).expect("the highlight is kept");
        assert_eq!((highlight.span().0.char, highlight.span().1.char), (0, 7));
    }

    #[test]
    fn collapsing_highlight_handle_reverts_to_stored_range() {
        let (mut h, _) = selecting();
        select_the_highlight(&mut h);
        let start = h.app.select.handles[0].expect("the start's handle shows");
        let end = h.app.select.handles[1].expect("the end's handle shows");
        h.drag(end, start - end);
        h.frames(1, vec![]);
        let highlight = h.app.annotations.get(0).expect("the highlight is kept");
        assert_eq!((highlight.span().0.char, highlight.span().1.char), (0, 7));
        assert_eq!(selected_on(&h, 0), Some(0..7));
    }

    #[test]
    fn colour_swatch_recolours_selected_highlight_and_keeps_it_selected() {
        let (mut h, _) = selecting();
        select_the_highlight(&mut h);
        let swatch = h.app.select.swatches[2].expect("the bar offers the colours");
        h.click(swatch.center());
        h.frames(1, vec![]);
        assert_eq!(
            h.app.annotations.get(0).unwrap().colour,
            Some(HighlightColour::Blue)
        );
        assert_eq!(h.app.select.editing, Some(0));
        assert_eq!(selected_on(&h, 0), Some(0..7));
        assert!(h.app.select.bar_rect.is_some(), "the bar stays open");
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert_eq!(
            h.app.annotations.get(0).unwrap().colour,
            Some(HighlightColour::Yellow)
        );
    }

    #[test]
    fn delete_button_and_backspace_remove_selected_highlight() {
        let (mut h, _) = selecting();
        select_the_highlight(&mut h);
        let delete = h.app.select.delete_rect.expect("the bar offers delete");
        h.click(delete.center());
        h.frames(1, vec![]);
        assert!(h.app.annotations.items().is_empty());
        assert_eq!(h.app.select.editing, None);
        assert_eq!(h.app.select.selection, None);

        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items().len(), 1);
        click_the_highlight(&mut h);
        h.press(egui::Key::Backspace, Modifiers::NONE);
        h.frames(1, vec![]);
        assert!(h.app.annotations.items().is_empty());

        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(1, vec![]);
        click_the_highlight(&mut h);
        h.press(egui::Key::Delete, Modifiers::NONE);
        h.frames(1, vec![]);
        assert!(h.app.annotations.items().is_empty());
    }

    #[test]
    fn undo_with_no_history_keeps_the_selection() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert_eq!(selected_on(&h, 0), Some(0..7));
    }

    #[test]
    fn backspace_behind_the_settings_page_keeps_the_highlight() {
        let (mut h, _) = selecting();
        select_the_highlight(&mut h);
        open_settings(&mut h);
        h.press(egui::Key::Backspace, Modifiers::NONE);
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items().len(), 1);
    }

    #[test]
    fn delete_behind_the_settings_page_keeps_the_highlight() {
        let (mut h, _) = selecting();
        select_the_highlight(&mut h);
        open_settings(&mut h);
        h.press(egui::Key::Delete, Modifiers::NONE);
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items().len(), 1);
    }

    #[test]
    fn undo_and_redo_behind_the_settings_page_keep_the_highlight() {
        let (mut h, _) = selecting();
        select_the_highlight(&mut h);
        open_settings(&mut h);
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items().len(), 1);
        h.app.annotations.undo();
        h.press(egui::Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
        h.frames(1, vec![]);
        assert!(h.app.annotations.items().is_empty());
    }

    #[test]
    fn undo_from_the_menu_behind_the_settings_page_keeps_the_highlight() {
        let (mut h, _) = selecting();
        select_the_highlight(&mut h);
        open_settings(&mut h);
        h.app.queued.push(Action::Undo);
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items().len(), 1);
    }

    #[test]
    fn backspace_and_undo_in_search_field_leave_highlight_alone() {
        let (mut h, _) = selecting();
        select_the_highlight(&mut h);
        focus_search(&mut h);
        h.typed("cat");
        h.press(egui::Key::Backspace, Modifiers::NONE);
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items().len(), 1);
    }

    #[test]
    fn copy_copies_selected_highlight_across_pages() {
        let engine =
            TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"], &["one more"]]).gated();
        let mut h = searching(&engine);
        let at = |page, char| noido_core::Spot::At(Caret { page, char });
        let index = h
            .app
            .annotations
            .add(Annotation::new(
                Caret { page: 0, char: 0 },
                Caret { page: 1, char: 3 },
                HighlightColour::Yellow,
            ))
            .expect("the highlight is added");
        h.app.select.editing = Some(index);
        h.app.select.selection = Some(noido_core::Selection {
            anchor: at(0, 0),
            focus: at(1, 3),
        });
        h.frames(1, vec![Event::Copy]);
        assert!(h.copied.is_empty());
        engine.open_gate();
        h.until(|h| !h.copied.is_empty());
        assert_eq!(h.copied, vec!["the cat sat on the mat a d".to_owned()]);
    }

    #[test]
    fn click_overlapping_highlights_picks_shorter_and_double_click_selects_word() {
        let (mut h, _) = selecting();
        let caret = |char| Caret { page: 0, char };
        let colour = HighlightColour::Yellow;
        h.app
            .annotations
            .add(Annotation::new(caret(0), caret(11), colour));
        h.app
            .annotations
            .add(Annotation::new(caret(4), caret(7), HighlightColour::Green));
        // A point inside both highlights picks the shorter one.
        let cat = screen_pos(&h, 0, 99.0, 95.0);
        h.click(cat);
        h.frames(1, vec![]);
        assert_eq!(h.app.select.editing, Some(1));
        assert_eq!(selected_on(&h, 0), Some(4..7));
        // A point only the longer one covers picks it.
        let the = screen_pos(&h, 0, 75.0, 95.0);
        h.click(the);
        h.frames(1, vec![]);
        assert_eq!(h.app.select.editing, Some(0));
        assert_eq!(selected_on(&h, 0), Some(0..11));
        // These two count as a double click rather than a third and
        // fourth.
        past_double_click(&mut h);
        // A double click selects the word instead, not the highlight.
        click_times(&mut h, (123.0, 95.0), 2, Modifiers::SHIFT);
        assert_eq!(h.app.select.editing, None);
        assert_eq!(selected_on(&h, 0), Some(8..11));
    }

    #[test]
    fn link_and_highlight_plain_click_follows_link_shift_click_selects_highlight() {
        let mut h = linking_text();
        h.app.annotations.add(Annotation::new(
            Caret { page: 0, char: 0 },
            Caret { page: 0, char: 10 },
            HighlightColour::Yellow,
        ));
        click_link(&mut h, 0, 100.0, 96.0);
        assert_eq!(h.app.chosen, Some(5));
        assert_eq!(h.app.select.editing, None);

        // Back to the link's page; the clicks below are single ones.
        for _ in 0..20 {
            if h.centre().page == 0 {
                break;
            }
            h.press(egui::Key::PageUp, Modifiers::NONE);
            h.frames(1, vec![]);
        }
        h.app.chosen = None;
        past_double_click(&mut h);
        assert_eq!(h.centre().page, 0);
        click_times(&mut h, (100.0, 96.0), 1, Modifiers::SHIFT);
        assert_eq!(h.app.select.editing, Some(0));
        assert_eq!(h.app.chosen, None);

        past_double_click(&mut h);
        click_times(&mut h, (120.0, 96.0), 1, Modifiers::SHIFT);
        assert_eq!(h.app.select.editing, Some(0));
        assert_eq!(h.app.chosen, None);
        assert_eq!(selected_on(&h, 0), Some(0..8));
        // The extend reached the stored highlight, not just the selection.
        assert_eq!(h.app.annotations.get(0).unwrap().span().1.char, 8);

        // A Shift+click back onto the start swaps the selection's ends
        // rather than collapsing it, so the stored range stays put.
        past_double_click(&mut h);
        click_times(&mut h, (73.0, 95.0), 1, Modifiers::SHIFT);
        let highlight = h.app.annotations.get(0).expect("the highlight is kept");
        assert_eq!((highlight.span().0.char, highlight.span().1.char), (0, 8));
        assert_eq!(selected_on(&h, 0), Some(0..8));

        // A Shift+click while the selection has collapsed to one caret
        // restores the stored range instead of shrinking the highlight to
        // nothing.
        let caret = noido_core::Spot::At(Caret { page: 0, char: 8 });
        h.app.select.selection = Some(noido_core::Selection {
            anchor: caret,
            focus: caret,
        });
        past_double_click(&mut h);
        click_times(&mut h, (121.0, 95.0), 1, Modifiers::SHIFT);
        let highlight = h.app.annotations.get(0).expect("the highlight is kept");
        assert_eq!((highlight.span().0.char, highlight.span().1.char), (0, 8));
        assert_eq!(selected_on(&h, 0), Some(0..8));
    }

    #[test]
    fn highlights_persist_in_doc_state() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let mut h =
            Harness::build(|app| app.with_persistence(store.clone(), test_slot(dir.path()), None));
        h.app.annotations.add(Annotation::new(
            Caret { page: 0, char: 0 },
            Caret { page: 0, char: 7 },
            HighlightColour::Yellow,
        ));
        h.frames(150, vec![]);
        assert_eq!(
            store.load(test_key()).1.unwrap().annotations,
            h.app.annotations.items()
        );
    }

    // ---- Outline ----

    const NO_OUTLINE: &str = "This document has no outline";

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

    fn row_entries(h: &Harness) -> Vec<usize> {
        outline_rows(h).into_iter().map(|r| r.entry).collect()
    }

    fn row_of(h: &Harness, title: &str) -> crate::sidebar::OutlineRowRects {
        outline_rows(h)
            .into_iter()
            .find(|r| r.title == title)
            .unwrap_or_else(|| panic!("no row {title:?}: {:?}", row_titles(h)))
    }

    /// The titles of the rows filled as the current entry's.
    fn marked_rows(h: &Harness) -> Vec<String> {
        let fill = h.ctx.global_style().visuals.selection.bg_fill;
        outline_rows(h)
            .into_iter()
            .filter(|r| {
                h.shapes.iter().any(|c| {
                    matches!(&c.shape, egui::Shape::Rect(s) if s.fill == fill && r.row.contains_rect(s.rect))
                })
            })
            .map(|r| r.title)
            .collect()
    }

    fn click_row(h: &mut Harness, title: &str) {
        let row = row_of(h, title);
        h.click(row.row.center());
        h.frames(2, vec![]);
    }

    /// Moves the pointer onto the row and runs a frame there.
    fn hover_row(h: &mut Harness, title: &str) {
        let row = row_of(h, title);
        h.frames(1, vec![Event::PointerMoved(row.row.center())]);
        h.frames(1, vec![]);
    }

    /// Where `text` was drawn last frame, within `row`'s height.
    fn text_in_row(h: &Harness, text: &str, row: Rect) -> Option<Rect> {
        h.latest_texts()
            .into_iter()
            .find(|(t, r)| t == text && row.y_range().contains(r.center().y))
            .map(|(_, r)| r)
    }

    fn shows_no_outline(h: &Harness) -> bool {
        h.texts().iter().any(|t| t == NO_OUTLINE)
    }

    #[test]
    fn row_shows_title_and_number() {
        let h = outline_ready(&outline_engine());
        assert_eq!(
            row_titles(&h),
            [
                "Preface",
                "Part One",
                "Chapter 1",
                "Chapter 2",
                "Web",
                "Script",
                "Void"
            ]
        );
        let number = |title: &str| row_of(&h, title).number;
        // The short form: a printed number alone, a file number where the
        // page has no label.
        assert_eq!(number("Chapter 2"), "61");
        assert_eq!(number("Preface"), "(1)");
        // Web and no-target rows have none.
        assert_eq!(number("Web"), "");
        assert_eq!(number("Void"), "");
        assert_eq!(number("Part One"), "");
        assert!(h.texts().contains(&"61".to_owned()), "{:?}", h.texts());
        assert!(h.texts().contains(&"Chapter 2".to_owned()));
        // Deeper rows are indented, and the number is the weak colour.
        let (preface, chapter) = (row_of(&h, "Preface"), row_of(&h, "Chapter 2"));
        let left = |title: &str, row: &crate::sidebar::OutlineRowRects| {
            text_in_row(&h, title, row.row).unwrap().min.x
        };
        assert!(left("Chapter 2", &chapter) > left("Preface", &preface) + 5.0);
        assert_ne!(h.text_color("61"), h.text_color("Chapter 2"));
    }

    #[test]
    fn click_jumps_flashes_and_adds_history() {
        let mut h = outline_ready(&outline_engine());
        hover_row(&mut h, "Chapter 2");
        assert_eq!(h.cursor, egui::CursorIcon::PointingHand);
        click_row(&mut h, "Chapter 2");
        assert_eq!(h.app.chosen, Some(5));
        assert_eq!(h.app.clicked_entry, Some(4));
        assert_eq!(h.centre().page, 5);
        assert_eq!(h.app.history.back_entries().len(), 1);
        h.until(|h| !flash_outlines(h).is_empty());
        assert!(!flash_outlines(&h).is_empty());
        assert_eq!(marked_rows(&h), ["Chapter 2"]);
        h.press(egui::Key::ArrowLeft, Modifiers::ALT);
        assert_eq!(h.centre().page, 0);
    }

    #[test]
    fn click_on_chevron_folds_without_jumping() {
        let mut h = outline_ready(&outline_engine());
        let row = row_of(&h, "Chapter 1");
        let chevron = row.chevron.expect("a branch has a chevron");
        assert!(chevron.width() >= row.row.height(), "{chevron:?}");
        assert!(row_of(&h, "Chapter 2").chevron.is_none());
        assert!(row_of(&h, "Preface").chevron.is_none());
        h.click(chevron.center());
        h.frames(2, vec![]);
        assert!(row_titles(&h).contains(&"Section 1.1".to_owned()));
        assert_eq!(h.app.chosen, None);
        assert_eq!(h.app.clicked_entry, None);
        assert!(h.app.history.back_entries().is_empty());
        assert_eq!(h.centre().page, 0);
        let chevron = row_of(&h, "Chapter 1").chevron.unwrap();
        h.click(chevron.center());
        h.frames(2, vec![]);
        assert!(!row_titles(&h).contains(&"Section 1.1".to_owned()));
        assert!(h.app.history.back_entries().is_empty());
    }

    #[test]
    fn click_on_targetless_parent_toggles() {
        let mut h = outline_ready(&outline_engine());
        hover_row(&mut h, "Part One");
        assert_eq!(h.cursor, egui::CursorIcon::PointingHand);
        click_row(&mut h, "Part One");
        assert_eq!(
            row_titles(&h),
            ["Preface", "Part One", "Web", "Script", "Void"]
        );
        assert_eq!(h.app.chosen, None);
        assert!(h.app.history.back_entries().is_empty());
        click_row(&mut h, "Part One");
        assert!(row_titles(&h).contains(&"Chapter 2".to_owned()));
    }

    #[test]
    fn click_on_targetless_leaf_does_nothing() {
        let mut h = outline_ready(&outline_engine());
        let before = row_titles(&h);
        hover_row(&mut h, "Void");
        assert_ne!(h.cursor, egui::CursorIcon::PointingHand);
        click_row(&mut h, "Void");
        assert_eq!(row_titles(&h), before);
        assert_eq!(h.app.chosen, None);
        assert_eq!(h.app.clicked_entry, None);
        assert!(h.app.history.back_entries().is_empty());
        assert_eq!(h.centre().page, 0);
    }

    #[test]
    fn drag_scrolls_without_jumping() {
        let mut h = outline_ready(&long_outline(100));
        let first = outline_rows(&h)[0].row.center();
        assert_eq!(h.app.sidebar_view.outline_offset(), 0.0);
        h.drag(first + vec2(0.0, 300.0), vec2(0.0, -300.0));
        h.frames(30, vec![]);
        assert!(h.app.sidebar_view.outline_offset() > 100.0);
        assert_eq!(h.app.chosen, None);
        assert_eq!(h.app.clicked_entry, None);
        assert!(h.app.history.back_entries().is_empty());
    }

    #[test]
    fn web_entry_opens_only_allowed_schemes() {
        let mut h = outline_ready(&outline_engine());
        click_row(&mut h, "Web");
        assert_eq!(h.opened, ["https://example.org/".to_owned()]);
        click_row(&mut h, "Script");
        assert_eq!(h.opened.len(), 1, "{:?}", h.opened);
        assert_eq!(h.app.chosen, None);
        assert!(h.app.history.back_entries().is_empty());
    }

    /// A reader with branches of each kind, folded and open: with and
    /// without targets, one a web address.
    fn double_click_engine() -> TextEngine {
        TextEngine::new(&[&["x"] as &[&str]; 10]).with_outline(vec![
            heading("Top", 0),
            branch(heading("Chap", 3), false, vec![heading("Kid", 4)]),
            branch(heading("Open", 6), true, vec![heading("OKid", 7)]),
            branch(untargeted("Folder"), false, vec![heading("FKid", 8)]),
            branch(untargeted("OpenFolder"), true, vec![heading("OFKid", 9)]),
            branch(
                address("WebB", "https://example.org/"),
                false,
                vec![heading("WKid", 9)],
            ),
            heading("Leaf", 8),
        ])
    }

    /// Two presses in quick succession at `at`.
    fn double_click(h: &mut Harness, at: egui::Pos2) {
        h.click(at);
        h.click(at);
        h.frames(2, vec![]);
    }

    fn double_click_row(h: &mut Harness, title: &str) {
        let at = row_of(h, title).row.center();
        double_click(h, at);
    }

    #[test]
    fn double_click_on_a_folded_branch_with_a_target_jumps_once_and_unfolds() {
        let mut h = outline_ready(&double_click_engine());
        let row = row_of(&h, "Chap").row;
        let offset = h.app.sidebar_view.outline_offset();
        double_click(&mut h, row.center());
        assert_eq!(h.app.history.back_entries().len(), 1);
        assert_eq!(h.app.chosen, Some(3));
        assert!(row_titles(&h).contains(&"Kid".to_owned()));
        assert_eq!(row_of(&h, "Chap").row, row);
        assert_eq!(h.app.sidebar_view.outline_offset(), offset);
    }

    #[test]
    fn double_click_on_an_open_branch_with_a_target_keeps_it_open() {
        let mut h = outline_ready(&double_click_engine());
        double_click_row(&mut h, "Open");
        assert_eq!(h.app.history.back_entries().len(), 1);
        assert!(row_titles(&h).contains(&"OKid".to_owned()));
    }

    #[test]
    fn double_click_on_a_branch_without_a_target_ends_unfolded() {
        let mut h = outline_ready(&double_click_engine());
        double_click_row(&mut h, "Folder");
        assert!(row_titles(&h).contains(&"FKid".to_owned()));
        double_click_row(&mut h, "OpenFolder");
        assert!(row_titles(&h).contains(&"OFKid".to_owned()));
        assert!(h.app.history.back_entries().is_empty());
    }

    #[test]
    fn double_click_on_a_leaf_jumps_once() {
        let mut h = outline_ready(&double_click_engine());
        double_click_row(&mut h, "Leaf");
        assert_eq!(h.app.history.back_entries().len(), 1);
        assert_eq!(h.app.chosen, Some(8));
    }

    #[test]
    fn double_click_on_the_chevron_toggles_twice() {
        let mut h = outline_ready(&double_click_engine());
        let at = row_of(&h, "Chap").chevron.unwrap().center();
        double_click(&mut h, at);
        assert!(!row_titles(&h).contains(&"Kid".to_owned()));
        assert!(h.app.history.back_entries().is_empty());
        let at = row_of(&h, "Open").chevron.unwrap().center();
        double_click(&mut h, at);
        assert!(row_titles(&h).contains(&"OKid".to_owned()));
    }

    #[test]
    fn double_click_on_a_web_branch_opens_once_and_unfolds() {
        let mut h = outline_ready(&double_click_engine());
        double_click_row(&mut h, "WebB");
        assert_eq!(h.opened, ["https://example.org/".to_owned()]);
        assert!(row_titles(&h).contains(&"WKid".to_owned()));
    }

    #[test]
    fn mark_follows_the_pages_without_unfolding() {
        let mut h = outline_ready(&outline_engine());
        let before = row_titles(&h);
        go_to(&mut h, 4);
        h.frames(2, vec![]);
        // Section 1.1 is inside the folded Chapter 1: it stands for it.
        assert_eq!(marked_rows(&h), ["Chapter 1"]);
        assert_eq!(row_titles(&h), before);
        go_to(&mut h, 6);
        h.frames(2, vec![]);
        assert_eq!(marked_rows(&h), ["Chapter 2"]);
        let selection = h.ctx.global_style().visuals.selection.stroke.color;
        assert_eq!(h.text_color("Chapter 2"), Some(selection));
        assert_eq!(h.text_color("61"), Some(selection));
        assert_eq!(row_titles(&h), before);
    }

    #[test]
    fn mark_lands_on_visible_ancestor() {
        let mut h = outline_ready(&outline_engine());
        let chevron = row_of(&h, "Chapter 1").chevron.unwrap();
        h.click(chevron.center());
        go_to(&mut h, 4);
        h.frames(3, vec![]);
        assert_eq!(marked_rows(&h), ["Section 1.1"]);
        let chevron = row_of(&h, "Chapter 1").chevron.unwrap();
        h.click(chevron.center());
        h.frames(2, vec![]);
        assert_eq!(marked_rows(&h), ["Chapter 1"]);
    }

    #[test]
    fn tree_scrolls_to_the_marked_row() {
        let mut h = outline_ready(&long_outline(80));
        assert!(!row_entries(&h).contains(&70));
        go_to(&mut h, 70);
        h.frames(4, vec![]);
        let current = h.app.current_entry().expect("an entry is current");
        assert!(current >= 69, "{current}");
        assert!(row_entries(&h).contains(&current), "{:?}", row_entries(&h));
        assert!(!marked_rows(&h).is_empty());
    }

    #[test]
    fn folding_does_not_scroll() {
        let headings = (0..100)
            .map(|i| match i {
                60 => branch(
                    heading("Heading 60", 60),
                    true,
                    vec![heading_at("60.1", 60, 300.0), heading_at("60.2", 60, 500.0)],
                ),
                i => heading(&format!("Heading {i}"), i),
            })
            .collect();
        let engine = TextEngine::new(&[&["x"] as &[&str]; 100]).with_outline(headings);
        let mut h = outline_ready(&engine);
        go_to(&mut h, 62);
        h.frames(4, vec![]);
        // The reader scrolls the outline until the current entry is just
        // out of sight below, the branch still in view.
        let rows = outline_rows(&h);
        let height = rows[1].row.min.y - rows[0].row.min.y;
        let current = h.app.current_entry().unwrap();
        h.frames(1, vec![Event::PointerMoved(rows[5].row.center())]);
        for _ in 0..40 {
            if !row_entries(&h).contains(&current) {
                break;
            }
            h.frames(
                1,
                vec![Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0.0, height),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: Modifiers::NONE,
                }],
            );
            h.frames(30, vec![]);
        }
        assert!(!row_entries(&h).contains(&current));
        assert!(row_of(&h, "Heading 60").chevron.is_some());
        let offset = h.app.sidebar_view.outline_offset();
        assert!(offset > 100.0, "{offset}");
        let chevron = row_of(&h, "Heading 60").chevron.unwrap();
        h.click(chevron.center());
        h.frames(4, vec![]);
        assert!(!row_titles(&h).contains(&"60.1".to_owned()));
        assert_eq!(h.app.sidebar_view.outline_offset(), offset);
    }

    #[test]
    fn reader_scrolling_stands_until_the_entry_changes() {
        let mut h = outline_ready(&long_outline(100));
        let at = outline_rows(&h)[0].row.center() + vec2(0.0, 300.0);
        h.drag(at, vec2(0.0, -300.0));
        h.frames(120, vec![]);
        let offset = h.app.sidebar_view.outline_offset();
        assert!(offset > 100.0, "{offset}");
        h.frames(30, vec![]);
        assert_eq!(h.app.sidebar_view.outline_offset(), offset);
        // The entry (the first) is out of sight and stays so.
        assert!(!row_entries(&h).contains(&0));
        go_to(&mut h, 90);
        h.frames(4, vec![]);
        let current = h.app.current_entry().unwrap();
        assert!(row_entries(&h).contains(&current), "{current}");
    }

    #[test]
    fn clicked_entry_stays_marked_near_the_end() {
        let engine = TextEngine::new(&[&["x"] as &[&str]; 10]).with_outline(vec![
            heading("Intro", 0),
            heading("Last", 9),
            heading_at("Back", 9, 700.0),
        ]);
        let mut h = outline_ready(&engine);
        click_row(&mut h, "Back");
        h.frames(3, vec![]);
        // The jump stops short of the target at the end of the document.
        assert_eq!(marked_rows(&h), ["Back"]);
    }

    #[test]
    fn clicked_entry_mark_ends_when_the_reader_moves() {
        let mut h = outline_ready(&outline_engine());
        click_row(&mut h, "Chapter 1");
        assert_eq!(marked_rows(&h), ["Chapter 1"]);
        assert_eq!(h.app.clicked_entry, Some(2));
        go_to(&mut h, 6);
        h.frames(2, vec![]);
        assert_eq!(h.app.clicked_entry, None);
        assert_eq!(marked_rows(&h), ["Chapter 2"]);
        // Another way of choosing a page ends it too. A pause first: two
        // clicks on a row in quick succession are a double click.
        h.frames(30, vec![]);
        click_row(&mut h, "Chapter 1");
        assert_eq!(marked_rows(&h), ["Chapter 1"]);
        h.press(egui::Key::Home, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(h.app.clicked_entry, None);
        assert_eq!(marked_rows(&h), ["Preface"]);
    }

    #[test]
    fn dual_mode_marks_a_right_hand_chapter() {
        let headings = (0..10)
            .map(|i| heading(&format!("P{}", i + 1), i))
            .collect();
        let engine = TextEngine::new(&[&["x"] as &[&str]; 10]).with_outline(headings);
        let mut h = outline_ready(&engine);
        h.press(egui::Key::D, Modifiers::NONE);
        assert!(h.app.view.dual());
        let mut right_hand = 0;
        for spread in 0..h.app.view.layout().spread_count() {
            let pages = h.app.view.layout().spread_pages(spread);
            if pages.len() != 2 {
                continue;
            }
            h.app.view.go_to_page(pages.start);
            h.frames(4, vec![]);
            let point = h.app.view.reading_point(None).unwrap();
            right_hand += usize::from(point.page == pages.end - 1);
            assert_eq!(
                marked_rows(&h),
                [format!("P{}", point.page + 1)],
                "spread {pages:?}"
            );
        }
        assert!(right_hand > 0, "no spread read on its right-hand page");
    }

    #[test]
    fn empty_state_after_the_reply_not_before() {
        let engine = TextEngine::new(&[&["x"] as &[&str]; 3]).gated_links();
        let mut h = outline_harness(&engine);
        h.frames(4, vec![]);
        assert!(h.app.links.outline.is_none());
        assert!(!shows_no_outline(&h), "{:?}", h.texts());
        engine.open_link_gate();
        h.until(shows_no_outline);
        assert!(shows_no_outline(&h), "{:?}", h.texts());
    }

    /// The empty-state text wraps in a narrow sidebar rather than widening it.
    #[test]
    fn empty_outline_text_keeps_a_narrow_sidebar_narrow() {
        let bare = TextEngine::new(&[&["x"] as &[&str]; 3]);
        let mut h = outline_harness_at(&bare, Some(noido_core::SIDEBAR_MIN_WIDTH));
        h.until(shows_no_outline);
        h.frames(3, vec![]);
        assert!(shows_no_outline(&h), "{:?}", h.texts());
        assert_eq!(h.app.sidebar.width, 160.0);
    }

    #[test]
    fn no_search_text_keeps_a_narrow_sidebar_narrow() {
        let mut h = Harness::build_with(Arc::new(BlankEngine), |mut app| {
            app.sidebar.open = true;
            app.sidebar.choose(SidebarTab::Results);
            app.sidebar.width = noido_core::SIDEBAR_MIN_WIDTH;
            app
        });
        h.frames(3, vec![]);
        assert!(h.texts().iter().any(|t| t == "No search"));
        assert_eq!(h.app.sidebar.width, 160.0);
    }

    #[test]
    fn saved_outline_tab_with_no_outline_shows_the_empty_state() {
        let mut h = outline_ready(&outline_engine());
        assert_eq!(h.app.sidebar.last, SidebarTab::Outline);
        let bare = TextEngine::new(&[&["x"] as &[&str]; 10]).gated_links();
        h.reload(Arc::new(bare.clone()), recompiled_key());
        h.frames(2, vec![]);
        // The old tree stands until the reply.
        assert!(row_titles(&h).contains(&"Preface".to_owned()));
        bare.open_link_gate();
        h.until(shows_no_outline);
        assert!(shows_no_outline(&h), "{:?}", h.texts());
        assert!(outline_rows(&h).is_empty());
        assert_eq!(h.app.sidebar.tab, SidebarTab::Outline);
    }

    #[test]
    fn reload_same_outline_keeps_folding() {
        let mut h = outline_ready(&outline_engine());
        click_row(&mut h, "Part One");
        let folded = row_titles(&h);
        assert!(!folded.contains(&"Chapter 2".to_owned()));
        let same = outline_engine().gated_links();
        h.reload(Arc::new(same.clone()), recompiled_key());
        same.open_link_gate();
        h.until(|h| h.app.links.outline_replies() > 0);
        h.frames(3, vec![]);
        assert_eq!(row_titles(&h), folded);
    }

    /// The outline's rows and page numbers end left of the scroll bar when
    /// the list overflows, solid or floating; a list that fits gets the
    /// whole width.
    #[test]
    fn outline_rows_leave_the_scroll_bar_clear() {
        for (solid, bar) in [(false, 12.0), (true, 17.0)] {
            let make = |engine: &TextEngine| {
                let mut h = outline_harness(engine);
                if solid {
                    h = h.solid_bars();
                }
                h.until(|h| h.app.links.outline.is_some());
                h.frames(4, vec![]);
                h
            };
            let h = make(&long_outline(200));
            // Inside the panel's 1-point border on its right.
            let bar_left = h.app.sidebar.width - 1.0 - bar;
            let rows = outline_rows(&h);
            assert!(rows.len() > 5, "{}", rows.len());
            for row in &rows {
                assert!(
                    row.row.max.x <= bar_left + 0.5,
                    "solid {solid}: row {} ends at {}, the bar starts at {bar_left}",
                    row.title,
                    row.row.max.x
                );
                let number = text_in_row(&h, &row.number, row.row)
                    .unwrap_or_else(|| panic!("no number {:?}", row.number));
                assert!(number.max.x <= bar_left + 0.5, "solid {solid}: {number:?}");
            }
            let short = make(&long_outline(3));
            let rows = outline_rows(&short);
            assert_eq!(rows.len(), 3);
            for row in &rows {
                assert!(
                    row.row.max.x >= short.app.sidebar.width - 1.0 - 0.5,
                    "solid {solid}: a list that fits ends at {}",
                    row.row.max.x
                );
            }
        }
    }

    /// Folding starts over with a changed tree, so rows move under an
    /// entry index that stays: the sidebar follows the mark again.
    #[test]
    fn reload_changed_outline_follows_the_mark_again() {
        let tree = |changed: &str| {
            let kids = (0..200)
                .map(|i| {
                    let title = if i == 50 {
                        changed.to_owned()
                    } else {
                        format!("Kid {i}")
                    };
                    heading(&title, 1)
                })
                .collect();
            TextEngine::new(&[&["x"] as &[&str]; 10]).with_outline(vec![
                branch(untargeted("Big"), true, kids),
                heading("After", 5),
            ])
        };
        let mut h = outline_ready(&tree("Kid 50"));
        h.click(row_of(&h, "Big").chevron.unwrap().center());
        h.frames(2, vec![]);
        go_to(&mut h, 5);
        h.frames(3, vec![]);
        assert_eq!(marked_rows(&h), ["After"]);
        let changed = tree("Kid fifty").gated_links();
        h.reload(Arc::new(changed.clone()), recompiled_key());
        changed.open_link_gate();
        h.until(|h| h.app.links.outline_replies() > 0);
        h.frames(4, vec![]);
        assert!(
            h.app.sidebar_view.outline_offset() > 0.0,
            "scrolled to the mark"
        );
        assert_eq!(marked_rows(&h), ["After"], "{:?}", row_titles(&h));
    }

    #[test]
    fn reload_shorter_outline_drops_stale_mark() {
        let mut h = outline_ready(&outline_engine());
        let short = TextEngine::new(&[&["x"] as &[&str]; 3])
            .with_outline(vec![heading("A", 0), heading("B", 1)])
            .gated_links();
        h.reload(Arc::new(short.clone()), recompiled_key());
        h.frames(2, vec![]);
        // The old tree is still shown, and the reader clicks in it.
        click_row(&mut h, "Chapter 2");
        assert_eq!(h.app.clicked_entry, Some(4));
        short.open_link_gate();
        h.until(|h| h.app.links.outline_replies() > 0);
        h.frames(3, vec![]);
        assert_eq!(row_titles(&h), ["A", "B"]);
        assert_eq!(h.app.clicked_entry, None);
        assert!(h.app.chosen <= Some(2), "{:?}", h.app.chosen);
        assert!(h.app.current_entry().is_none_or(|entry| entry < 2));
        assert!(marked_rows(&h).len() <= 1);
    }

    #[test]
    fn target_past_the_end_goes_to_the_last_page() {
        let mut labels = [None; 10];
        labels[9] = Some("end");
        let engine = TextEngine::new(&[&["x"] as &[&str]; 10])
            .with_labels(&labels)
            .with_outline(vec![heading("Intro", 0), heading("Beyond", 99)]);
        let mut h = outline_ready(&engine);
        assert_eq!(row_of(&h, "Beyond").number, "end");
        click_row(&mut h, "Beyond");
        assert_eq!(h.app.chosen, Some(9));
        assert_eq!(h.centre().page, 9);
        assert_eq!(marked_rows(&h), ["Beyond"]);
    }

    #[test]
    fn narrow_sidebar_keeps_chevron_and_number() {
        const LONG: &str = "with a title far too long to fit into any outline row";
        let mut node = heading(&format!("Depth 64 {LONG}"), 9);
        for depth in (0..64).rev() {
            node = branch(
                heading(&format!("Depth {depth} {LONG}"), 9),
                true,
                vec![node],
            );
        }
        let mut labels = [None; 10];
        labels[9] = Some("A label far too long for a row");
        let engine = TextEngine::new(&[&["x"] as &[&str]; 10])
            .with_labels(&labels)
            .with_outline(vec![node]);
        let mut h = outline_harness_at(&engine, Some(noido_core::SIDEBAR_MIN_WIDTH));
        h.size = vec2(900.0, 2400.0);
        h.until(|h| h.app.links.outline.is_some() && numbers_known(h));
        h.frames(4, vec![]);
        let rows = outline_rows(&h);
        assert!(rows.len() > 60, "{}", rows.len());
        assert_eq!(h.app.sidebar.width, 160.0);
        assert!(rows[0].row.width() <= 160.0, "{:?}", rows[0].row);
        assert!(rows.last().unwrap().row.width() <= 160.0);
        for row in &rows {
            let inside = |rect: Rect| row.row.contains_rect(rect.expand(-0.01));
            let number = text_in_row(&h, &row.number, row.row)
                .unwrap_or_else(|| panic!("no number {:?}", row.number));
            assert!(inside(number), "{number:?} in {:?}", row.row);
            assert!(number.width() <= row.row.width() / 3.0 + 1.0, "{number:?}");
            let title = text_in_row(&h, &row.title, row.row)
                .unwrap_or_else(|| panic!("no title {:?}", row.title));
            assert!(inside(title), "{title:?} in {:?}", row.row);
            assert!(title.max.x <= number.min.x + 0.5, "{title:?} {number:?}");
            if let Some(chevron) = row.chevron {
                assert!(inside(chevron), "{chevron:?} in {:?}", row.row);
                assert!(chevron.max.x <= title.min.x + 0.5, "{chevron:?} {title:?}");
            }
        }
        let deepest = rows.last().unwrap();
        assert!(deepest.title.starts_with("Depth 64"), "{}", deepest.title);
    }

    #[test]
    fn hundred_thousand_rows_draw_only_the_visible() {
        let headings = (0..100_000)
            .map(|i| heading(&format!("Heading {i}"), i % 10))
            .collect();
        let engine = TextEngine::new(&[&["x"] as &[&str]; 10]).with_outline(headings);
        let h = outline_ready(&engine);
        let drawn = outline_rows(&h).len();
        assert!(drawn > 0 && drawn < 100, "{drawn}");
        assert_eq!(h.app.links.outline.as_ref().unwrap().rows().len(), 100_000);
    }

    // ---- Turning a page ----

    use noido_core::{PageTransform, PageTransforms, Rotation, ViewMode};

    fn letter_turned() -> Size {
        Size {
            width: 792.0,
            height: 612.0,
        }
    }

    #[test]
    fn set_rotation_turns_the_page_and_keeps_the_view() {
        let mut h = Harness::new();
        // Mid-document: at the top, the view stays at the top instead.
        for _ in 0..4 {
            h.press(egui::Key::PageDown, Modifiers::NONE);
        }
        h.frames(30, vec![]);
        let before = h.centre();
        assert!(before.page >= 2, "{before:?}");
        h.app.set_rotation(5, Rotation::R90);
        h.frames(2, vec![]);
        assert_eq!(h.app.view.layout().page_size(5), Some(letter_turned()));
        assert_eq!(h.app.transforms.get(5).rotation, Rotation::R90);
        let after = h.centre();
        assert_eq!(after.page, before.page);
        assert!((after.y - before.y).abs() < 1.0, "{before:?} vs {after:?}");
    }

    /// One Letter page whose renders are as large as asked, each waiting for
    /// a token from the gate, counting the renders that finish: a test can
    /// then wait for one rather than for a while.
    #[derive(Clone)]
    struct SizedGated {
        tokens: Arc<std::sync::Mutex<std::sync::mpsc::Receiver<()>>>,
        renders: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl PdfEngine for SizedGated {
        fn open(&self, _bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
            Ok(Box::new(self.clone()))
        }
    }

    impl Document for SizedGated {
        fn page_count(&self) -> usize {
            1
        }
        fn page_size(&self, page: usize) -> Result<Size, EngineError> {
            BlankDocument.page_size(page)
        }
        fn render_tile(
            &self,
            _: usize,
            _: f32,
            tile: PixelRect,
        ) -> Result<Rgba8Image, EngineError> {
            let _ = self.tokens.lock().unwrap().recv();
            let pixels = vec![255; tile.width as usize * tile.height as usize * 4];
            self.renders
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(Rgba8Image::from_premultiplied(tile.width, tile.height, pixels).unwrap())
        }
    }

    #[test]
    fn a_stale_render_is_not_shown() {
        let (gate, tokens) = std::sync::mpsc::channel();
        let engine = SizedGated {
            tokens: Arc::new(std::sync::Mutex::new(tokens)),
            renders: Arc::default(),
        };
        let finished = engine.renders.clone();
        let mut h = Harness::build_with(Arc::new(engine), |app| app);
        // The upright render is under way, waiting for its token.
        h.app.set_rotation(0, Rotation::R90);
        h.frames(2, vec![]);
        gate.send(()).unwrap();
        // Wait for a render to come back rather than for a while; on a slow
        // runner the turn can reach the queue before the upright render is
        // taken from it, and then this token releases the turned one.
        h.until(|_| finished.load(std::sync::atomic::Ordering::SeqCst) > 0);
        h.frames(2, vec![]);
        // Whatever came back, nothing upright is drawn: a render of the page
        // as it was before the turn is dropped, not shown. A page turned by
        // 90 degrees is wider than it is tall, an upright one taller than
        // wide.
        if let Some(image) = h.app.textures.get(&0) {
            let [w, tall] = image.texture.size();
            assert!(w > tall, "an upright render was shown, {w} by {tall}");
        }
        // The turn's own render, once its token comes.
        gate.send(()).unwrap();
        h.until(|h| h.app.textures.contains_key(&0));
        let [w, h_] = h.app.textures[&0].texture.size();
        assert!(w > h_, "{w}×{h_}");
    }

    #[test]
    fn rotating_a_page_redoes_the_search() {
        let engine = TextEngine::new(&[&["Hello World"], &["nothing"]]);
        let searcher = engine.clone();
        let mut h = Harness::build_with(Arc::new(engine), move |app| {
            let transforms = app.transforms.clone();
            app.with_searcher(TextSearcher::start(
                Arc::new(searcher),
                PdfBytes::default(),
                transforms,
                Box::new(|| {}),
            ))
        });
        search_for(&mut h, "World");
        let rect = |h: &Harness| h.app.search_state.hits.on_page(0)[0].text.rects[0];
        let wide = rect(&h);
        assert!(wide.width > wide.height, "{wide:?}");
        h.app.set_rotation(0, Rotation::R90);
        h.until(|h| {
            h.app.search_state.finished()
                && !h.app.search_state.hits.on_page(0).is_empty()
                && rect(h).height > rect(h).width
        });
        let tall = rect(&h);
        assert!(tall.height > tall.width, "{tall:?}");
    }

    /// A harness searching `pages` with a text thread that shares the
    /// app's turns, after a search for `query` has finished.
    fn turned_search(pages: &[&[&str]], query: &str) -> Harness {
        let engine = TextEngine::new(pages);
        let searcher = engine.clone();
        let mut h = Harness::build_with(Arc::new(engine), move |app| {
            let transforms = app.transforms.clone();
            app.with_searcher(TextSearcher::start(
                Arc::new(searcher),
                PdfBytes::default(),
                transforms,
                Box::new(|| {}),
            ))
        });
        search_for(&mut h, query);
        h
    }

    #[test]
    fn turning_a_page_without_hits_leaves_the_search_alone() {
        let mut h = turned_search(&[&["cat"], &["dog"], &["cat"]], "cat");
        h.app.search_state.hits.set_current(Some(1));
        let generation = h.app.search_state.generation();
        h.app.set_rotation(1, Rotation::R90);
        h.frames(4, vec![]);
        assert_eq!(h.app.search_state.generation(), generation);
        assert_eq!(h.app.search_state.hits.current(), Some(1));
    }

    #[test]
    fn turning_a_page_with_hits_keeps_the_current_hit() {
        // Each hit in turn, so one is not where a plain re-run would land.
        for current in 0..3 {
            let mut h = turned_search(&[&["cat"], &["cat"], &["cat"]], "cat");
            h.app.search_state.hits.set_current(Some(current));
            h.app.set_rotation(1, Rotation::R90);
            h.frames(2, vec![]);
            h.until(|h| h.app.search_state.finished() && h.app.search_state.hits.len() == 3);
            let kept = h.app.search_state.hits.current();
            let page = kept
                .and_then(|i| h.app.search_state.hits.get(i))
                .map(|hit| hit.page);
            assert_eq!(page, Some(current), "current {kept:?}");
        }
    }

    #[test]
    fn links_into_a_rotated_page_land_on_the_content() {
        let engine = link_engine();
        let linker = engine.clone();
        let mut h = Harness::build_with(Arc::new(engine), move |app| {
            let transforms = app.transforms.clone();
            app.with_linker(noido_render::Linker::start(
                Arc::new(linker),
                PdfBytes::default(),
                transforms,
                Box::new(|| {}),
            ))
        });
        // Page 0's links are known before page 5 turns.
        let at = screen_pos(&h, 0, 100.0, 96.0);
        hover_link(&mut h, at);
        h.app.set_rotation(5, Rotation::R90);
        h.frames(2, vec![]);
        click_link(&mut h, 0, 100.0, 96.0);
        // (72, 300) on the upright page is (492, 72) once turned.
        let target = screen_pos(&h, 5, 492.0, 72.0);
        let centre = h.app.last_scroll.unwrap().inner.center();
        assert!(
            (target.y - centre.y).abs() < 1.0,
            "{target:?} vs {centre:?}"
        );
    }

    #[test]
    fn rotations_are_saved_and_restored() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = Harness::new();
        h.app.set_rotation(2, Rotation::R90);
        h.frames(1, vec![]);
        let state = h.app.doc_state().unwrap();
        assert_eq!(state.transforms.get(2).rotation, Rotation::R90);
        let restored = Harness::build(|app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(state))
        });
        assert_eq!(restored.app.transforms.get(2).rotation, Rotation::R90);
        assert_eq!(
            restored.app.view.layout().page_size(2),
            Some(letter_turned())
        );
    }

    #[test]
    fn a_document_opens_with_its_saved_turns_as_document_open_does() {
        let dir = tempfile::TempDir::new().unwrap();
        let turn = |rotation| PageTransform {
            rotation,
            ..PageTransform::default()
        };
        let mut state = Harness::new().app.doc_state().unwrap();
        state.transforms = PageTransforms::from_records([(2, turn(Rotation::R90))]);
        // A spot on page 2 as it shows turned: 792 wide, 612 high.
        state.view.centre = noido_core::DocPoint {
            page: 2,
            x: 396.0,
            y: 500.0,
        };
        let transforms = noido_render::Transforms::new(state.transforms.clone());
        let h = Harness::build_turned(
            Arc::new(BlankEngine),
            "adwaita",
            transforms,
            MAX_RENDER_SIDE as usize,
            |app| app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(state)),
        );
        assert_eq!(h.app.view.layout().page_size(2), Some(letter_turned()));
        assert_eq!(h.app.transforms.get(2).rotation, Rotation::R90);
        // The saved centre is already on the turned page: not turned again.
        let centre = h.centre();
        assert_eq!(centre.page, 2);
        assert!((centre.y - 500.0).abs() < 1.0, "{centre:?}");
    }

    #[test]
    fn restored_rotations_past_the_end_are_dropped() {
        let dir = tempfile::TempDir::new().unwrap();
        let turn = |rotation| PageTransform {
            rotation,
            ..PageTransform::default()
        };
        let state = DocState {
            frame: None,
            transforms: PageTransforms::from_records([
                (1, turn(Rotation::R180)),
                (40, turn(Rotation::R90)),
            ]),
            ..Harness::new().app.doc_state().unwrap()
        };
        let h = Harness::build(|app| {
            app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(state))
        });
        assert_eq!(
            h.app.transforms.snapshot(),
            PageTransforms::from_records([(1, turn(Rotation::R180))])
        );
    }

    #[test]
    fn reload_keeps_rotations_and_drops_those_past_the_end() {
        let mut h = Harness::new();
        h.app.set_rotation(1, Rotation::R90);
        h.app.set_rotation(5, Rotation::R270);
        h.frames(1, vec![]);
        let four = TextEngine::new(&[&["a"], &["b"], &["c"], &["d"]]);
        h.reload(Arc::new(four), recompiled_key());
        h.frames(2, vec![]);
        assert_eq!(h.app.view.layout().page_count(), 4);
        assert_eq!(h.app.transforms.get(1).rotation, Rotation::R90);
        assert_eq!(h.app.transforms.get(5).rotation, Rotation::R0);
        assert_eq!(h.app.view.layout().page_size(1), Some(letter_turned()));
    }

    // ---- The rotation menu ----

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

    fn offers_angles(h: &Harness) -> bool {
        let texts = h.texts();
        ANGLES.iter().all(|a| texts.iter().any(|t| t == a))
    }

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

    #[test]
    fn the_page_menu_offers_the_select_tool_first() {
        let mut h = Harness::new();
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        let select = h.text_rect("Select text").expect("no Select text entry");
        let link = h
            .text_rect("Copy link to page")
            .expect("no Copy link entry");
        assert!(select.max.y <= link.min.y, "{select:?} below {link:?}");
        assert!(!checked(&h, "Select text"));
        let shortcut = h.text_rect("S").expect("no shortcut on the row");
        assert!(
            (shortcut.center().y - select.center().y).abs() < select.height() / 2.0,
            "{shortcut:?} is not on the Select text row"
        );
    }

    #[test]
    fn choosing_select_text_from_the_page_menu_toggles_the_tool() {
        let mut h = Harness::new();
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        h.click_text("Select text");
        h.frames(2, vec![]);
        assert!(h.app.select.tool);
        assert!(
            h.text_rect("Select text").is_none(),
            "the menu stayed open: {:?}",
            h.texts()
        );
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        assert!(checked(&h, "Select text"));
        h.click_text("Select text");
        h.frames(2, vec![]);
        assert!(!h.app.select.tool);
    }

    #[test]
    fn the_page_menu_puts_the_links_above_rotation() {
        let mut h = Harness::new();
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        let link = h
            .text_rect("Copy link to page")
            .expect("no Copy link entry");
        let markdown = h
            .text_rect("Copy Markdown link to page")
            .expect("no Copy Markdown link entry");
        let rotation = turn_entry(&h).expect("no Rotate page entry");
        assert!(link.max.y <= markdown.min.y, "{link:?} over {markdown:?}");
        assert!(
            markdown.max.y <= rotation.min.y,
            "{markdown:?} over {rotation:?}"
        );
        assert!(h.text_rect("0°").is_none(), "the angles are in the submenu");
    }

    #[test]
    fn the_page_menu_repeats_the_view_toggles() {
        let mut h = Harness::new();
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        h.frames(3, vec![]);
        assert!(
            h.text_rect("View mode").is_none(),
            "the entry is still there"
        );
        let row = ViewMode::ALL
            .iter()
            .map(|mode| h.widget_rect(crate::rotation_menu::view_mode_button_id(*mode)))
            .fold(Rect::NOTHING, |row, button| row.union(button));
        let mut last = row;
        for label in [
            "Continuous",
            "Dual page",
            "Odd pages left",
            "Gapless mode",
            "Scale to fit",
        ] {
            let entry = h.text_rect(label).unwrap_or_else(|| panic!("no {label}"));
            assert!(last.max.y <= entry.min.y, "{label} not below the last");
            last = entry;
        }
        let rotation = turn_entry(&h).expect("no Rotate page entry");
        assert!(
            last.max.y <= rotation.min.y,
            "{rotation:?} above the toggles"
        );
    }

    #[test]
    fn the_page_menus_view_toggles_take_effect() {
        let mut h = Harness::new();
        assert!(!h.app.view.dual() && h.app.view.continuous());
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        h.click_text("Dual page");
        h.frames(2, vec![]);
        assert!(h.app.view.dual(), "Dual page did nothing");
        assert!(!h.app.transforms.scale_to_fit());
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        h.click_text("Scale to fit");
        h.frames(2, vec![]);
        assert!(h.app.transforms.scale_to_fit(), "Scale to fit did nothing");
    }

    #[test]
    fn the_page_menus_view_toggles_show_the_checks() {
        let mut h = Harness::new();
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        assert!(checked(&h, "Continuous"));
        assert!(!checked(&h, "Dual page"));
        assert!(checked(&h, "Odd pages left"));
        assert!(!checked(&h, "Gapless mode"));
        assert!(!checked(&h, "Scale to fit"));
        h.click(screen_pos(&h, 0, 500.0, 700.0));
        h.frames(2, vec![]);
        h.app.view.apply(Action::ToggleGapless);
        h.frames(2, vec![]);
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        assert!(checked(&h, "Gapless mode"));
    }

    #[test]
    fn the_view_mode_icons_sit_in_a_row() {
        let mut h = Harness::new();
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        h.frames(3, vec![]);
        let at = |mode| h.widget_rect(crate::rotation_menu::view_mode_button_id(mode));
        let single_paged = at(ViewMode {
            dual: false,
            continuous: false,
        });
        let spread_paged = at(ViewMode {
            dual: true,
            continuous: false,
        });
        let single_cont = at(ViewMode {
            dual: false,
            continuous: true,
        });
        let spread_cont = at(ViewMode {
            dual: true,
            continuous: true,
        });
        // One row: single paged, spread paged, single continuous, spread
        // continuous.
        let y = single_paged.center().y;
        for rect in [single_paged, spread_paged, single_cont, spread_cont] {
            assert!((rect.center().y - y).abs() < 0.5, "{rect:?}");
        }
        assert!(single_paged.max.x < spread_paged.min.x);
        assert!(spread_paged.max.x < single_cont.min.x);
        assert!(single_cont.max.x < spread_cont.min.x);
        // The row is inset to the labels, not their check marks.
        let label = h.text_rect("Continuous").expect("no Continuous label");
        assert!(
            (single_paged.left() - label.left()).abs() < 0.5,
            "the row starts at {}, the labels at {}",
            single_paged.left(),
            label.left()
        );
    }

    /// The stroked page rectangles painted into `mode`'s View mode button.
    fn drawn_page_rects(h: &Harness, mode: ViewMode) -> Vec<Rect> {
        let button = h.widget_rect(crate::rotation_menu::view_mode_button_id(mode));
        fn collect(shape: &egui::Shape, button: Rect, out: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Rect(rect) if rect.stroke.width > 0.0 => {
                    if button.contains(rect.rect.center()) {
                        out.push(rect.rect);
                    }
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, button, out)),
                _ => {}
            }
        }
        let mut pages = Vec::new();
        h.shapes
            .iter()
            .for_each(|c| collect(&c.shape, button, &mut pages));
        pages
    }

    #[test]
    fn the_paged_icons_sit_at_the_top_like_the_continuing_ones() {
        let mut h = Harness::new();
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        h.frames(3, vec![]);
        for (paged, continuing) in [
            (
                ViewMode {
                    dual: false,
                    continuous: false,
                },
                ViewMode {
                    dual: false,
                    continuous: true,
                },
            ),
            (
                ViewMode {
                    dual: true,
                    continuous: false,
                },
                ViewMode {
                    dual: true,
                    continuous: true,
                },
            ),
        ] {
            let paged = drawn_page_rects(&h, paged);
            let continuing = drawn_page_rects(&h, continuing);
            assert_eq!(paged.len(), continuing.len(), "{paged:?} vs {continuing:?}");
            for (without, with) in paged.iter().zip(&continuing) {
                assert!(
                    (without.top() - with.top()).abs() < 0.5,
                    "a paged icon sits at {}, a continuing one at {}",
                    without.top(),
                    with.top()
                );
            }
        }
    }

    #[test]
    fn choosing_a_view_mode_sets_both_axes() {
        let mut h = Harness::new();
        for mode in ViewMode::ALL {
            h.right_click(screen_pos(&h, 0, 306.0, 400.0));
            h.click_id(crate::rotation_menu::view_mode_button_id(mode));
            h.frames(2, vec![]);
            assert_eq!(
                (h.app.view.dual(), h.app.view.continuous()),
                (mode.dual, mode.continuous),
                "{mode:?}"
            );
            assert!(
                h.ctx
                    .read_response(crate::rotation_menu::view_mode_button_id(mode))
                    .is_none(),
                "the menu stayed open"
            );
        }
    }

    #[test]
    fn switching_to_continuous_from_the_page_menu_keeps_the_page() {
        let mut h = Harness::new();
        // Spread, one spread at a time, a few spreads in.
        h.press(egui::Key::D, Modifiers::NONE);
        h.press(egui::Key::C, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.view.dual() && !h.app.view.continuous());
        for _ in 0..3 {
            h.press(egui::Key::PageDown, Modifiers::NONE);
        }
        h.frames(2, vec![]);
        let before = h.centre().page;
        assert!(before >= 4, "only reached page {before}");
        h.right_click(screen_pos(&h, before, 306.0, 300.0));
        h.click_id(crate::rotation_menu::view_mode_button_id(ViewMode {
            dual: true,
            continuous: true,
        }));
        h.frames(2, vec![]);
        assert!(h.app.view.continuous(), "the mode did not change");
        assert_eq!(h.centre().page, before, "the reader was sent back");
    }

    #[test]
    fn a_view_toggle_from_a_thumbnail_menu_takes_effect() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        assert!(!h.app.view.dual());
        h.right_click(drawn_card(&h, 2).center());
        h.click_text("Dual page");
        h.frames(2, vec![]);
        assert!(h.app.view.dual(), "Dual page did nothing");
    }

    #[test]
    fn a_view_mode_from_a_thumbnail_menu_lays_the_pages_out() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        h.right_click(drawn_card(&h, 2).center());
        h.click_id(crate::rotation_menu::view_mode_button_id(ViewMode {
            dual: true,
            continuous: false,
        }));
        h.frames(2, vec![]);
        assert!(h.app.view.dual());
        assert!(!h.app.view.continuous());
    }

    #[test]
    fn the_link_entries_show_their_shortcuts() {
        let mut h = Harness::new();
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        let (link, markdown) = if cfg!(target_os = "macos") {
            ("⌘L", "⇧⌘L")
        } else {
            ("Ctrl+L", "Shift+Ctrl+L")
        };
        let texts = h.texts();
        assert!(texts.iter().any(|t| t == link), "{texts:?}");
        assert!(texts.iter().any(|t| t == markdown), "{texts:?}");
    }

    #[test]
    fn the_angles_are_right_aligned_with_their_marks_on_the_left() {
        let mut h = Harness::new();
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        open_rotation(&mut h);
        let angles: Vec<Rect> = ANGLES
            .iter()
            .map(|angle| h.text_rect(angle).unwrap_or_else(|| panic!("no {angle}")))
            .collect();
        let right = angles[0].max.x;
        for (angle, rect) in ANGLES.iter().zip(&angles) {
            assert!(
                (rect.max.x - right).abs() < 0.5,
                "{angle} ends at {}, not {right}",
                rect.max.x
            );
        }
        let beside: Vec<(Rect, Rect)> = angles
            .iter()
            .map(|angle| {
                let (mark, _) = mark_beside(&h, *angle).expect("no mark beside an angle");
                (mark, *angle)
            })
            .collect();
        let left = beside[0].0.min.x;
        for (mark, angle) in &beside {
            assert!(
                (mark.min.x - left).abs() < 0.5,
                "a mark starts at {}, not {left}",
                mark.min.x
            );
            assert!(mark.max.x < angle.min.x, "{mark:?} not left of {angle:?}");
        }
    }

    #[test]
    fn copying_from_the_page_menu_uses_the_page_it_was_opened_on() {
        let mut h = Harness::build(|app| {
            app.with_name("Some Book.pdf".into())
                .with_link_path("/b/Some Book.pdf".into())
        });
        h.press(egui::Key::D, Modifiers::NONE);
        h.frames(2, vec![]);
        // The click is on the right-hand page of the second spread, not
        // the page the reader is centred on.
        let page = 2;
        assert_ne!(h.centre().page, page);
        let at = screen_pos(&h, page, 306.0, 300.0);
        h.right_click(at);
        h.click_text("Copy link to page");
        h.frames(2, vec![]);
        h.right_click(at);
        h.click_text("Copy Markdown link to page");
        h.frames(2, vec![]);
        let number = page + 1;
        assert_eq!(
            h.copied,
            vec![
                format!("noido:///b/Some%20Book.pdf#page={number}"),
                format!("[Some Book, p. {number}](noido:///b/Some%20Book.pdf#page={number})"),
            ]
        );
    }

    #[test]
    fn the_rotation_menus_mark_is_the_label_colour_made_solid() {
        for mode in [egui::ThemePreference::Dark, egui::ThemePreference::Light] {
            let mut h = Harness::new();
            crate::theme::install_preset(&h.ctx, "macos-tahoe");
            h.ctx.set_theme(mode);
            h.frames(2, vec![]);
            h.right_click(screen_pos(&h, 0, 306.0, 400.0));
            open_rotation(&mut h);
            let label = h.text_rect("0°").expect("no 0°");
            let (_, colour) = mark_beside(&h, label).expect("no mark beside 0°");
            assert_eq!(
                colour,
                h.text_color("0°").expect("no 0°").to_opaque(),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn the_rotation_entry_opens_the_angles() {
        let mut h = Harness::new();
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        assert!(!offers_angles(&h), "the angles showed before the entry");
        open_rotation(&mut h);
        assert_eq!(h.app.transforms.get(0).rotation, Rotation::R0);
        assert!(offers_angles(&h), "{:?}", h.texts());
    }

    #[test]
    fn the_turn_entry_names_the_pages_current_angle() {
        for (rotation, label) in [
            (Rotation::R0, "Rotate page"),
            (Rotation::R90, "Rotate page (90°)"),
            (Rotation::R180, "Rotate page (180°)"),
            (Rotation::R270, "Rotate page (270°)"),
        ] {
            // A fresh harness each time: a menu left open would swallow the
            // next right-click, and closing it by clicking a page point can
            // land on the menu itself, whose place moves with the angle.
            let mut h = Harness::new();
            h.app.set_rotation(0, rotation);
            h.frames(2, vec![]);
            h.right_click(screen_pos(&h, 0, 306.0, 400.0));
            assert!(
                h.text_rect(label).is_some(),
                "{rotation:?}: no {label:?} in {:?}",
                h.texts()
            );
        }
    }

    #[test]
    fn the_turn_entry_follows_the_page_the_menu_was_opened_on() {
        // The current page is turned, the page under the menu is not.
        let mut h = Harness::new();
        h.app.set_rotation(0, Rotation::R90);
        h.frames(2, vec![]);
        h.right_click(screen_pos(&h, 1, 306.0, 10.0));
        assert_eq!(turn_label(&h).as_deref(), Some("Rotate page"));

        // A thumbnail names its own page's angle, not the current page's.
        let mut h = sidebar_on(Arc::new(BlankEngine));
        h.app.set_rotation(2, Rotation::R90);
        h.frames(2, vec![]);
        h.right_click(drawn_card(&h, 2).center());
        assert_eq!(turn_label(&h).as_deref(), Some("Rotate page (90°)"));

        // So does a pin.
        let mut h = pinned_on(&[4]);
        h.app.set_rotation(4, Rotation::R90);
        h.frames(2, vec![]);
        h.right_click(drawn_card(&h, 4).center());
        assert_eq!(turn_label(&h).as_deref(), Some("Rotate page (90°)"));
    }

    #[test]
    fn a_click_outside_closes_the_page_menu() {
        let mut h = Harness::new();
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        open_rotation(&mut h);
        assert!(offers_angles(&h));
        // On the page, in the window, left of the menu: a point below the
        // window proves only that a click off the window closes it.
        let entry = h.text_rect("Rotate page").expect("no turn entry");
        let outside = screen_pos(&h, 0, 100.0, 300.0);
        assert!(
            h.app.last_scroll.unwrap().inner.contains(outside),
            "{outside:?} is not in the window"
        );
        assert!(outside.x < entry.left(), "{outside:?} is inside the menu");
        h.click(outside);
        h.frames(2, vec![]);
        assert!(!offers_angles(&h), "{:?}", h.texts());
        assert!(turn_entry(&h).is_none(), "{:?}", h.texts());
        assert_eq!(h.app.transforms.get(0).rotation, Rotation::R0);
    }

    #[test]
    fn right_click_on_a_page_offers_links_and_rotation() {
        let mut h = Harness::new();
        h.right_click(screen_pos(&h, 0, 306.0, 400.0));
        assert!(
            h.text_rect("Copy link to page").is_some(),
            "{:?}",
            h.texts()
        );
        assert!(
            h.text_rect("Copy Markdown link to page").is_some(),
            "{:?}",
            h.texts()
        );
        assert!(turn_entry(&h).is_some(), "{:?}", h.texts());
        assert!(!offers_angles(&h), "{:?}", h.texts());
        open_rotation(&mut h);
        assert!(offers_angles(&h), "{:?}", h.texts());
    }

    #[test]
    fn choosing_an_angle_turns_the_page_under_the_pointer() {
        let mut h = Harness::new();
        h.press(egui::Key::D, Modifiers::NONE);
        h.frames(2, vec![]);
        assert!(h.app.view.dual());
        // Page 0 alone, then 1|2: the right-hand page of the second spread.
        let at = screen_pos(&h, 2, 306.0, 300.0);
        h.right_click(at);
        open_rotation(&mut h);
        h.click_text("90°");
        h.frames(2, vec![]);
        assert_eq!(h.app.transforms.get(2).rotation, Rotation::R90);
        assert_eq!(h.app.transforms.get(1).rotation, Rotation::R0);
    }

    #[test]
    fn the_current_angle_is_checked() {
        let mut h = Harness::new();
        h.app.set_rotation(0, Rotation::R180);
        h.frames(2, vec![]);
        h.right_click(screen_pos(&h, 0, 300.0, 300.0));
        open_rotation(&mut h);
        assert!(checked(&h, "180°"));
        assert!(!checked(&h, "0°"));
        assert!(!checked(&h, "90°"));
    }

    #[test]
    fn angles_are_absolute() {
        let mut h = Harness::new();
        let pick = |h: &mut Harness, angle: &str| {
            let at = screen_pos(h, 0, 200.0, 200.0);
            h.right_click(at);
            open_rotation(h);
            h.click_text(angle);
            h.frames(2, vec![]);
        };
        pick(&mut h, "90°");
        assert_eq!(h.app.transforms.get(0).rotation, Rotation::R90);
        pick(&mut h, "90°");
        assert_eq!(h.app.transforms.get(0).rotation, Rotation::R90);
        pick(&mut h, "180°");
        assert_eq!(h.app.transforms.get(0).rotation, Rotation::R180);
        pick(&mut h, "0°");
        assert_eq!(h.app.transforms.get(0).rotation, Rotation::R0);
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

    #[test]
    fn right_click_on_a_thumbnail_turns_that_page() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        let before = h.centre();
        h.right_click(drawn_card(&h, 2).center());
        open_rotation(&mut h);
        assert!(offers_angles(&h), "{:?}", h.texts());
        h.click_text("270°");
        h.frames(2, vec![]);
        assert_eq!(h.app.transforms.get(2).rotation, Rotation::R270);
        assert_eq!(h.centre().page, before.page);
    }

    #[test]
    fn right_click_on_a_thumbnail_leaves_the_select_tool_out() {
        let mut h = sidebar_on(Arc::new(BlankEngine));
        h.right_click(drawn_card(&h, 2).center());
        assert!(
            h.text_rect("Select text").is_none(),
            "the card's menu is about that page: {:?}",
            h.texts()
        );
    }

    #[test]
    fn right_click_on_a_thumbnail_copies_that_pages_link() {
        let mut h = Harness::build_with(Arc::new(BlankEngine), |app| {
            app.with_name("Some Book.pdf".into())
                .with_link_path("/b/Some Book.pdf".into())
        });
        h.press(egui::Key::F9, Modifiers::NONE);
        h.frames(2, vec![]);
        h.right_click(drawn_card(&h, 2).center());
        h.click_text("Copy link to page");
        h.frames(2, vec![]);
        assert_eq!(h.copied, vec!["noido:///b/Some%20Book.pdf#page=3"]);
    }

    #[test]
    fn right_click_on_a_pin_turns_that_page() {
        let mut h = pinned_on(&[4]);
        h.frames(2, vec![]);
        let before = h.centre();
        h.right_click(drawn_card(&h, 4).center());
        open_rotation(&mut h);
        assert!(offers_angles(&h), "{:?}", h.texts());
        h.click_text("90°");
        h.frames(2, vec![]);
        assert_eq!(h.app.transforms.get(4).rotation, Rotation::R90);
        assert_eq!(h.centre().page, before.page);
    }

    #[test]
    fn right_click_on_a_pin_leaves_the_select_tool_out() {
        let mut h = pinned_on(&[4]);
        h.frames(2, vec![]);
        h.right_click(drawn_card(&h, 4).center());
        assert!(
            h.text_rect("Select text").is_none(),
            "the card's menu is about that page: {:?}",
            h.texts()
        );
    }

    #[test]
    fn right_click_off_the_pages_opens_no_menu() {
        let mut h = Harness::new();
        // Left of page 0, in the desk beside it.
        let page = screen_pos(&h, 0, 0.0, 300.0);
        h.right_click(page - vec2(6.0, 0.0));
        assert!(
            !h.texts().iter().any(|t| t == "Copy link to page"),
            "{:?}",
            h.texts()
        );
        // In the gap between pages 0 and 1.
        let below = screen_pos(&h, 0, 306.0, 792.0);
        h.right_click(below + vec2(0.0, 6.0));
        assert!(
            !h.texts().iter().any(|t| t == "Copy link to page"),
            "{:?}",
            h.texts()
        );
    }

    #[test]
    fn the_pagelet_takes_the_turned_shape_of_its_page() {
        let mut h = pinned_on(&[4]);
        open_pagelet(&mut h, 4);
        let upright = h.app.pagelet_page_rect().unwrap();
        assert!(upright.height() > upright.width(), "{upright:?}");
        h.app.set_rotation(4, Rotation::R90);
        h.frames(4, vec![]);
        assert!(pagelet_on(&h, 4));
        let turned = h.app.pagelet_page_rect().unwrap();
        assert!(turned.width() > turned.height(), "{turned:?}");
        // The panel itself turns, not just the page inside the old box.
        let panel = h.app.pin_preview.as_ref().unwrap().rect;
        assert!(panel.width() > panel.height(), "{panel:?}");
    }

    // ---- Scale to fit ----

    fn page_of(width: f32, height: f32) -> Size {
        Size { width, height }
    }

    /// Five pages with text: 0 to 3 are A4, page 4 is twice as large.
    fn mixed_engine() -> TextEngine {
        let mut sizes = vec![page_of(595.0, 842.0); 4];
        sizes.push(page_of(1190.0, 1684.0));
        TextEngine::new(&[&["the cat sat"] as &[&str]; 5]).with_sizes(sizes)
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

    #[test]
    fn scale_to_fit_toggles_and_refits_every_page() {
        let mut h = fitting(&mixed_engine());
        assert!(!h.app.transforms.scale_to_fit());
        assert_eq!(shown(&h, 4), page_of(1190.0, 1684.0));
        toggle_scale_to_fit(&mut h);
        assert!(h.app.transforms.scale_to_fit());
        assert_eq!(shown(&h, 4), page_of(595.0, 842.0));
        assert_eq!(shown(&h, 0), page_of(595.0, 842.0));
        assert_eq!(h.app.transforms.get(4).scale, 0.5);
        toggle_scale_to_fit(&mut h);
        assert!(!h.app.transforms.scale_to_fit());
        assert_eq!(shown(&h, 4), page_of(1190.0, 1684.0));
        assert_eq!(h.app.transforms.get(4).scale, 1.0);
    }

    #[test]
    fn scale_to_fit_gives_the_ordinary_pages_the_window_width() {
        let mut h = fitting(&mixed_engine());
        let width = |h: &Harness, page: usize| {
            let a = screen_pos(h, page, 0.0, 0.0);
            let b = screen_pos(h, page, shown(h, page).width, 0.0);
            b.x - a.x
        };
        let before = width(&h, 0);
        toggle_scale_to_fit(&mut h);
        // The oversized page no longer sets the zoom.
        assert!(width(&h, 0) > before * 1.9, "{before} vs {}", width(&h, 0));
        assert_eq!(shown(&h, 4).width, shown(&h, 0).width);
    }

    #[test]
    fn scale_to_fit_keeps_the_view_on_its_page() {
        for page in [4, 2] {
            let mut h = fitting(&mixed_engine());
            h.app.arrival = Some((Target::Page(page), false));
            h.frames(4, vec![]);
            let before = h.centre();
            assert_eq!(
                before.page,
                page,
                "{before:?} {:?} {:?}",
                h.app.view.offset(),
                h.app.view.layout().page_rect(page)
            );
            let size = shown(&h, page);
            toggle_scale_to_fit(&mut h);
            let after = h.centre();
            assert_eq!(
                after.page,
                page,
                "{before:?} {after:?} {:?} {:?}",
                h.app.view.offset(),
                h.app.view.layout().page_rect(page)
            );
            let factor = shown(&h, page).width / size.width;
            assert!(
                (after.x - before.x * factor).abs() < 1.0,
                "{before:?} {after:?}"
            );
            assert!(
                (after.y - before.y * factor).abs() < 1.0,
                "{before:?} {after:?}"
            );
        }
    }

    #[test]
    fn rotating_a_page_refits_while_scale_to_fit_is_on() {
        let mut h = fitting(&mixed_engine());
        toggle_scale_to_fit(&mut h);
        h.app.set_rotation(4, Rotation::R90);
        h.frames(2, vec![]);
        // 1684 x 1190 against the box 595 x 842.
        let size = shown(&h, 4);
        assert!((size.width - 595.0).abs() < 0.5, "{size:?}");
        assert!(
            (size.height - 1190.0 * 595.0 / 1684.0).abs() < 0.5,
            "{size:?}"
        );
        assert_eq!(h.app.transforms.get(4).rotation, Rotation::R90);
        assert_eq!(shown(&h, 0), page_of(595.0, 842.0));
    }

    #[test]
    fn scale_to_fit_is_saved_and_restored() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = fitting(&mixed_engine());
        toggle_scale_to_fit(&mut h);
        let state = h.app.doc_state().unwrap();
        assert!(state.transforms.scale_to_fit());
        // Reopened with the pages as the engine has them.
        let restored = Harness::build_with(Arc::new(mixed_engine()), |app| {
            app.with_persistence(
                Store::at(dir.path()),
                test_slot(dir.path()),
                Some(state.clone()),
            )
        });
        assert!(restored.app.transforms.scale_to_fit());
        assert_eq!(shown(&restored, 4), page_of(595.0, 842.0));
        // And as `document::open` starts it: the threads already fit.
        let transforms = noido_render::Transforms::new(state.transforms.clone());
        let opened = Harness::build_turned(
            Arc::new(mixed_engine()),
            "adwaita",
            transforms,
            MAX_RENDER_SIDE as usize,
            |app| app.with_persistence(Store::at(dir.path()), test_slot(dir.path()), Some(state)),
        );
        assert!(opened.app.transforms.scale_to_fit());
        assert_eq!(shown(&opened, 4), page_of(595.0, 842.0));
    }

    /// The state as `document::open` gets it from disk: the file keeps
    /// the toggle and the turns, never the scales.
    #[test]
    fn scale_to_fit_comes_back_from_the_state_file() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut h = fitting(&mixed_engine());
        toggle_scale_to_fit(&mut h);
        let store = Store::at(dir.path());
        let slot = test_slot(dir.path());
        store.save(&slot, &h.app.doc_state().unwrap()).unwrap();
        let (slot, loaded) = store.load(test_key());
        let loaded = loaded.unwrap();
        assert!(loaded.transforms.scale_to_fit());
        assert_eq!(loaded.transforms.get(4).scale, 1.0);
        let transforms = noido_render::Transforms::new(loaded.transforms.clone());
        let opened = Harness::build_turned(
            Arc::new(mixed_engine()),
            "adwaita",
            transforms,
            MAX_RENDER_SIDE as usize,
            |app| app.with_persistence(store, slot, Some(loaded)),
        );
        assert!(opened.app.transforms.scale_to_fit());
        assert_eq!(opened.app.transforms.get(4).scale, 0.5);
        assert_eq!(shown(&opened, 4), page_of(595.0, 842.0));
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

    #[test]
    fn a_reload_fits_its_own_pages() {
        let mut h = fitting(&trio_engine(page_of(1190.0, 1684.0)));
        toggle_scale_to_fit(&mut h);
        assert_eq!(h.app.transforms.get(2).scale, 0.5);
        // The new version has no oversized page.
        h.reload(Arc::new(trio_engine(page_of(595.0, 842.0))), new_version());
        assert!(h.app.transforms.scale_to_fit());
        assert_eq!(h.app.transforms.get(2).scale, 1.0);
        assert_eq!(shown(&h, 2), page_of(595.0, 842.0));
    }

    #[test]
    fn a_reload_to_larger_pages_fits_them() {
        let mut h = fitting(&trio_engine(page_of(595.0, 842.0)));
        toggle_scale_to_fit(&mut h);
        h.reload(
            Arc::new(trio_engine(page_of(1190.0, 1684.0))),
            new_version(),
        );
        assert_eq!(h.app.transforms.get(2).scale, 0.5);
        assert_eq!(shown(&h, 2), page_of(595.0, 842.0));
        // Toggling off works from the kept engine sizes.
        toggle_scale_to_fit(&mut h);
        assert_eq!(shown(&h, 2), page_of(1190.0, 1684.0));
    }

    #[test]
    fn a_highlight_follows_its_text_when_scaled() {
        let mut h = fitting(&mixed_engine());
        h.app.annotations.add(Annotation::new(
            Caret { page: 4, char: 0 },
            Caret { page: 4, char: 7 },
            HighlightColour::Yellow,
        ));
        h.app.arrival = Some((Target::Page(4), false));
        h.frames(4, vec![]);
        h.until(|h| matches!(h.app.texts.get(4), noido_core::PageTextState::Known(_)));
        h.frames(3, vec![]);
        let dark = h.ctx.global_style().visuals.dark_mode;
        let fill = select::highlight_fill(HighlightColour::Yellow, dark);
        // "the cat" spans x 72 to 114, about y 90 to 102, on the page.
        let at = screen_pos(&h, 4, 80.0, 95.0);
        assert!(filled_with(&h, fill).iter().any(|r| r.contains(at)));
        toggle_scale_to_fit(&mut h);
        h.until(|h| matches!(h.app.texts.get(4), noido_core::PageTextState::Known(_)));
        h.frames(3, vec![]);
        let at = screen_pos(&h, 4, 40.0, 47.5);
        let rects = filled_with(&h, fill);
        assert!(
            rects.iter().any(|r| r.contains(at)),
            "not at {at:?}: {rects:?}"
        );
        let old = screen_pos(&h, 4, 80.0, 95.0);
        assert!(!rects.iter().any(|r| r.contains(old)), "still at {old:?}");
    }

    #[test]
    fn a_search_hit_is_drawn_at_the_scaled_place() {
        let mut h = fitting(&mixed_engine());
        search_for(&mut h, "cat");
        h.app.arrival = Some((Target::Page(4), false));
        h.frames(4, vec![]);
        toggle_scale_to_fit(&mut h);
        // "cat" is 18 points wide on the page, 9 once halved.
        h.until(|h| {
            h.app.search_state.finished()
                && h.app
                    .search_state
                    .hits
                    .on_page(4)
                    .first()
                    .is_some_and(|hit| hit.text.rects[0].width < 12.0)
        });
        h.frames(3, vec![]);
        let warning = h.theme().palette(egui::Theme::Dark).warning;
        let mut rects = filled(&h, search::highlight_fill(warning));
        rects.extend(filled(&h, search::current_fill(warning)));
        // "cat" spans x 96 to 114, y about 90 to 102, on the page.
        let new = screen_pos(&h, 4, 52.0, 48.0);
        assert!(rects.iter().any(|r| r.contains(new)), "{new:?}: {rects:?}");
        let old = screen_pos(&h, 4, 105.0, 96.0);
        assert!(!rects.iter().any(|r| r.contains(old)), "{old:?}: {rects:?}");
    }

    /// `engine`'s links thread shares the app's transforms.
    fn fitted_linking(engine: &TextEngine) -> Harness {
        let linker = engine.clone();
        let mut h = Harness::build_with(Arc::new(engine.clone()), move |app| {
            let transforms = app.transforms.clone();
            app.with_linker(noido_render::Linker::start(
                Arc::new(linker),
                PdfBytes::default(),
                transforms,
                Box::new(|| {}),
            ))
        });
        h.frames(2, vec![]);
        h
    }

    #[test]
    fn a_link_area_on_a_scaled_page_is_clicked_at_the_scaled_place() {
        // On page 4 (twice A4): a link at (72, 90), 60 by 12, to page 1.
        let engine = mixed_engine().with_links(
            4,
            vec![internal(vec![area(72.0, 90.0, 60.0, 12.0)], 1, Some(300.0))],
        );
        let mut h = fitted_linking(&engine);
        toggle_scale_to_fit(&mut h);
        h.app.arrival = Some((Target::Page(4), false));
        h.frames(4, vec![]);
        // Where the area was before scaling is no longer a link.
        let old = screen_pos(&h, 4, 100.0, 96.0);
        h.frames(3, vec![Event::PointerMoved(old)]);
        assert_ne!(h.cursor, egui::CursorIcon::PointingHand);
        click_link(&mut h, 4, 50.0, 48.0);
        let target = screen_pos(&h, 1, 72.0, 300.0);
        let centre = h.app.last_scroll.unwrap().inner.center();
        assert!(
            (target.y - centre.y).abs() < 1.0,
            "{target:?} vs {centre:?}"
        );
    }

    #[test]
    fn a_link_to_a_scaled_page_lands_on_its_content() {
        let engine = mixed_engine().with_links(
            0,
            vec![internal(vec![area(72.0, 90.0, 60.0, 12.0)], 4, Some(300.0))],
        );
        let mut h = fitted_linking(&engine);
        toggle_scale_to_fit(&mut h);
        // The zoom changed; bring page 0 back to the top.
        h.app.arrival = Some((Target::Page(0), false));
        h.frames(4, vec![]);
        click_link(&mut h, 0, 100.0, 96.0);
        // (72, 300) on the page is (36, 150) once halved.
        let target = screen_pos(&h, 4, 36.0, 150.0);
        let centre = h.app.last_scroll.unwrap().inner.center();
        assert!(
            (target.y - centre.y).abs() < 1.0,
            "{target:?} vs {centre:?}"
        );
    }

    #[test]
    fn a_thumbnail_is_made_again_for_a_scaled_page() {
        let engine = mixed_engine();
        let thumbs = engine.clone();
        let mut h = Harness::build_with(Arc::new(engine), move |app| {
            let transforms = app.transforms.clone();
            app.with_thumbnails(Thumbnailer::start(
                Arc::new(thumbs),
                PdfBytes::default(),
                transforms,
                Box::new(|| {}),
            ))
        });
        let texture = |h: &Harness| {
            h.app
                .thumbnails
                .as_ref()
                .and_then(|t| t.textures.get(&4))
                .map(|image| image.texture.id())
        };
        h.until(|h| texture(h).is_some());
        let before = texture(&h).expect("no thumbnail of page 4");
        toggle_scale_to_fit(&mut h);
        h.until(|h| texture(h).is_some_and(|id| id != before));
        assert!(texture(&h).is_some_and(|id| id != before));
    }

    #[test]
    fn the_menu_marks_scale_to_fit_once_it_is_on() {
        let mut h = fitting(&mixed_engine());
        open_menu(&mut h);
        assert!(!checked(&h, "Scale to fit"));
        h.click_text("Scale to fit");
        h.frames(3, vec![]);
        assert!(h.app.transforms.scale_to_fit());
        open_menu(&mut h);
        assert!(checked(&h, "Scale to fit"));
    }

    // ---- Notes ----

    /// A note at the gap before char `char` of page `page` (fixed pages:
    /// the part is the page).
    fn add_spot(h: &mut Harness, page: usize, char: usize, text: &str) -> usize {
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
        assert!(h.app.annotations.set_note_text(0, text));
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

    fn icon_of(h: &Harness, index: usize) -> Rect {
        h.app
            .note_icons
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, rect)| *rect)
            .expect("the note has an icon")
    }

    #[test]
    fn a_note_icon_is_large_and_outlined_in_black() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "a note");
        let icon = icon_of(&h, index);
        assert_eq!(icon.size(), vec2(22.0, 22.0));
        fn outline(shape: &egui::Shape, icon: Rect) -> bool {
            match shape {
                egui::Shape::Rect(r) => {
                    icon.contains_rect(r.rect)
                        && r.rect.width() > icon.width() - 4.0
                        && r.stroke.color == egui::Color32::BLACK
                        && r.stroke.width >= 1.5
                }
                egui::Shape::Vec(shapes) => shapes.iter().any(|s| outline(s, icon)),
                _ => false,
            }
        }
        assert!(
            h.shapes.iter().any(|c| outline(&c.shape, icon)),
            "no black outline"
        );
    }

    #[test]
    fn a_spot_note_draws_an_icon_above_its_caret() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "a note");
        let icon = icon_of(&h, index);
        let caret = caret_on_screen(&h, 0, 7);
        assert!(
            (icon.width() - crate::notes::ICON_SIZE).abs() < 0.01,
            "{icon:?}"
        );
        assert!(
            (icon.height() - crate::notes::ICON_SIZE).abs() < 0.01,
            "{icon:?}"
        );
        assert!((icon.max.y - caret.min.y).abs() < 0.5, "{icon:?} {caret:?}");
        assert!((icon.min.x - caret.min.x).abs() < 0.5, "{icon:?} {caret:?}");
        h.press(egui::Key::Equals, Modifiers::COMMAND);
        h.frames(3, vec![]);
        let zoomed = icon_of(&h, index);
        assert!(
            (zoomed.width() - crate::notes::ICON_SIZE).abs() < 0.01,
            "{zoomed:?}"
        );
        let caret = caret_on_screen(&h, 0, 7);
        assert!(
            (zoomed.max.y - caret.min.y).abs() < 0.5,
            "{zoomed:?} {caret:?}"
        );
    }

    #[test]
    fn a_highlight_note_draws_its_icon_at_the_highlights_end() {
        let (mut h, _) = selecting();
        noted_cat(&mut h, "why");
        let icon = icon_of(&h, 0);
        let end = caret_on_screen(&h, 0, 7);
        assert!((icon.min.x - end.min.x).abs() < 0.5, "{icon:?} {end:?}");
        assert!((icon.max.y - end.min.y).abs() < 0.5, "{icon:?} {end:?}");
    }

    #[test]
    fn a_plain_highlight_has_no_icon() {
        let (mut h, _) = selecting();
        highlight_the_cat(&mut h);
        h.frames(1, vec![]);
        assert!(h.app.note_icons.is_empty(), "{:?}", h.app.note_icons);
    }

    #[test]
    fn a_press_on_an_icon_is_not_the_texts() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 12, "here");
        let icon = icon_of(&h, index);
        // Shift+drag from the icon across the line under it selects
        // nothing: the press was the note's.
        let to = screen_pos(&h, 0, 200.0, 115.0);
        h.modifiers = Modifiers::SHIFT;
        h.drag(icon.center(), to - icon.center());
        h.frames(1, vec![]);
        h.modifiers = Modifiers::NONE;
        assert_eq!(h.app.select.selection, None);
        assert_eq!(h.app.select.editing, None);
    }

    #[test]
    fn two_notes_at_one_spot_pick_the_newest() {
        let (mut h, _) = selecting();
        add_spot(&mut h, 0, 7, "first");
        let second = add_spot(&mut h, 0, 7, "second");
        let icon = icon_of(&h, second);
        assert_eq!(h.app.note_at(icon.center()), Some(second));
    }

    // ---- Note cards ----

    fn hover(h: &mut Harness, at: egui::Pos2) {
        h.frames(1, vec![Event::PointerMoved(at)]);
    }

    /// Somewhere on the first page away from its text and notes.
    fn away(h: &Harness) -> egui::Pos2 {
        screen_pos(h, 0, 400.0, 600.0)
    }

    fn controls_of(h: &Harness, index: usize) -> crate::notes::Controls {
        h.app
            .cards
            .controls
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, c)| *c)
            .expect("the card is drawn")
    }

    fn note_text(h: &Harness, index: usize) -> Option<String> {
        h.app
            .annotations
            .get(index)
            .and_then(|a| a.note.as_ref())
            .map(|n| n.text.clone())
    }

    /// Opens `index`'s card with a click on its icon.
    fn open_card(h: &mut Harness, index: usize) {
        let icon = icon_of(h, index);
        h.click(icon.center());
        h.frames(1, vec![]);
        assert!(h.app.cards.open.contains(&index), "not opened");
    }

    /// Clicks into `index`'s text field and types `text`.
    fn type_in(h: &mut Harness, index: usize, text: &str) {
        let field = controls_of(h, index).text;
        h.click(field.center());
        h.frames(1, vec![]);
        h.typed(text);
        h.frames(1, vec![]);
    }

    #[test]
    fn hovering_an_icon_peeks_and_leaving_closes_after_the_grace() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "peeked at");
        let at = icon_of(&h, index).center();
        hover(&mut h, at);
        h.frames(1, vec![]);
        assert_eq!(h.app.cards.peek, Some(index));
        assert!(
            h.texts().iter().any(|t| t == "peeked at"),
            "{:?}",
            h.texts()
        );
        let at = away(&h);
        hover(&mut h, at);
        h.frames(5, vec![]);
        assert_eq!(h.app.cards.peek, Some(index), "gone before the grace");
        h.frames(30, vec![]);
        assert_eq!(h.app.cards.peek, None);
        assert!(!h.texts().iter().any(|t| t == "peeked at"));
    }

    #[test]
    fn the_pointer_can_move_from_icon_into_the_peek() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "a long read");
        let at = icon_of(&h, index).center();
        hover(&mut h, at);
        h.frames(1, vec![]);
        let card = controls_of(&h, index).card;
        let at = card.center();
        hover(&mut h, at);
        h.frames(30, vec![]);
        assert_eq!(h.app.cards.peek, Some(index));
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

    /// With every note shown, scrolls a card's top 20 points past the top
    /// of the pages, under the title bar: a laid-out card scrolls with
    /// its page.
    fn card_under_the_bar(h: &mut Harness) -> (usize, Rect) {
        h.app.settings.show_notes = true;
        let index = add_spot(h, 0, 7, "under the bar");
        h.frames(1, vec![]);
        let view = h.app.last_scroll.unwrap().inner;
        let card = controls_of(h, index).card;
        scroll_by(h, card.top() - view.top() + 20.0);
        let card = controls_of(h, index).card;
        assert!(
            card.top() < view.top() && card.bottom() > view.top(),
            "not half under the bar: {card:?} in {view:?}"
        );
        (index, view)
    }

    #[test]
    fn a_card_scrolled_under_the_title_bar_is_cut_off_at_the_pages() {
        let (mut h, _) = selecting();
        let (index, view) = card_under_the_bar(&mut h);
        let card = controls_of(&h, index).card;
        // The card's frame: from its corner, as large as the card and its
        // shadow.
        let frame = h
            .shapes
            .iter()
            .find(|s| {
                let bounds = s.shape.visual_bounding_rect();
                (bounds.min - card.min).length() < 3.0 && bounds.contains_rect(card)
            })
            .expect("the card's frame is drawn");
        assert!(
            frame.clip_rect.top() >= view.top() - 0.5,
            "drawn over the title bar: clip {:?}, pages {view:?}",
            frame.clip_rect
        );
    }

    #[test]
    fn the_pointer_over_a_cards_hidden_part_is_not_on_the_card() {
        let (mut h, _) = selecting();
        let (index, view) = card_under_the_bar(&mut h);
        let card = controls_of(&h, index).card;
        hover(&mut h, pos2(card.center().x, card.bottom() - 10.0));
        assert_eq!(h.app.cards.lit, Some(index), "not lit on its shown part");
        hover(
            &mut h,
            pos2(card.center().x, (card.top() + view.top()) / 2.0),
        );
        assert_eq!(h.app.cards.lit, None, "lit from under the title bar");
    }

    #[test]
    fn a_card_under_the_title_bar_takes_no_press_there() {
        let (mut h, _) = selecting();
        let (index, view) = card_under_the_bar(&mut h);
        let card = controls_of(&h, index).card;
        // A drag on the header, hidden by the bar, doesn't move the card.
        let from = pos2(card.center().x, (card.top() + view.top()) / 2.0);
        h.frames(1, vec![Event::PointerMoved(from)]);
        h.frames(
            1,
            vec![Event::PointerButton {
                pos: from,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            }],
        );
        h.frames(1, vec![Event::PointerMoved(from + vec2(0.0, 100.0))]);
        assert_eq!(
            h.app.cards.dragging, None,
            "the hidden header took the drag"
        );
        h.frames(
            1,
            vec![Event::PointerButton {
                pos: from + vec2(0.0, 100.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        h.frames(2, vec![]);
        assert_eq!(controls_of(&h, index).card, card);
    }

    #[test]
    fn a_click_opens_and_a_second_closes() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "opened");
        open_card(&mut h, index);
        let at = away(&h);
        hover(&mut h, at);
        h.frames(30, vec![]);
        assert!(h.texts().iter().any(|t| t == "opened"), "closed by leaving");
        open_card_again_closes(&mut h, index);
    }

    fn open_card_again_closes(h: &mut Harness, index: usize) {
        let icon = icon_of(h, index);
        h.click(icon.center());
        h.frames(1, vec![]);
        assert!(!h.app.cards.open.contains(&index), "still open");
    }

    #[test]
    fn typing_and_leaving_commits_one_undo_step() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "old");
        open_card(&mut h, index);
        type_in(&mut h, index, "abc");
        assert_eq!(
            note_text(&h, index).as_deref(),
            Some("old"),
            "written early"
        );
        let at = away(&h);
        h.click(at);
        h.frames(1, vec![]);
        let text = note_text(&h, index).unwrap();
        assert!(text.contains("abc") && text.contains("old"), "{text}");
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert_eq!(note_text(&h, index).as_deref(), Some("old"));
    }

    #[test]
    fn mod_z_in_the_field_undoes_typing_not_the_document() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "old");
        open_card(&mut h, index);
        type_in(&mut h, index, "abc");
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert_eq!(
            h.app.annotations.items().len(),
            1,
            "the document was undone"
        );
        assert!(h.app.cards.draft.is_some());
    }

    #[test]
    fn esc_in_the_field_commits_and_closes() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "old");
        open_card(&mut h, index);
        type_in(&mut h, index, "abc");
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(1, vec![]);
        assert!(note_text(&h, index).unwrap().contains("abc"));
        assert!(!h.app.cards.shown().contains(&index));
    }

    #[test]
    fn delete_on_a_spot_card_removes_the_spot() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "going");
        open_card(&mut h, index);
        let at = controls_of(&h, index).delete.center();
        h.click(at);
        h.frames(1, vec![]);
        assert!(h.app.annotations.items().is_empty());
        assert!(h.app.cards.open.is_empty());
    }

    #[test]
    fn delete_on_a_highlight_card_keeps_the_highlight() {
        let (mut h, _) = selecting();
        noted_cat(&mut h, "going");
        open_card(&mut h, 0);
        let at = controls_of(&h, 0).delete.center();
        h.click(at);
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items().len(), 1);
        assert_eq!(h.app.annotations.items()[0].note, None);
        assert!(h.app.cards.open.is_empty());
    }

    #[test]
    fn a_swatch_on_a_spot_card_colours_it() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "pink");
        open_card(&mut h, index);
        let pink = HighlightColour::ALL
            .iter()
            .position(|c| *c == HighlightColour::Pink)
            .unwrap();
        let at = controls_of(&h, index).swatches[pink].center();
        h.click(at);
        h.frames(1, vec![]);
        assert_eq!(
            h.app.annotations.items()[index].colour,
            Some(HighlightColour::Pink)
        );
        assert!(h.app.cards.open.contains(&index), "the card stays open");
    }

    #[test]
    fn hovering_a_card_brightens_its_icon() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "lit");
        open_card(&mut h, index);
        let full = h.ctx.global_style().visuals.window_fill;
        let at = away(&h);
        hover(&mut h, at);
        h.frames(1, vec![]);
        let icon = icon_of(&h, index);
        let lit = |h: &Harness| filled_with(h, full).iter().any(|r| icon.contains_rect(*r));
        assert!(!lit(&h), "lit without the pointer");
        let at = controls_of(&h, index).card.center();
        hover(&mut h, at);
        h.frames(1, vec![]);
        assert!(lit(&h), "not lit with the pointer on the card");
    }

    #[test]
    fn an_open_card_scrolls_with_the_page() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 15, "scrolls");
        open_card(&mut h, index);
        let at = away(&h);
        hover(&mut h, at);
        let (card, icon) = (controls_of(&h, index).card, icon_of(&h, index));
        h.press(egui::Key::ArrowDown, Modifiers::NONE);
        h.frames(10, vec![]);
        let moved = icon_of(&h, index).min - icon.min;
        assert!(moved.y < -1.0, "the page did not scroll: {moved:?}");
        let card_moved = controls_of(&h, index).card.min - card.min;
        assert!(
            (card_moved - moved).length() < 0.5,
            "{card_moved:?} vs {moved:?}"
        );
    }

    #[test]
    fn undo_outside_the_field_closes_cards() {
        let (mut h, _) = selecting();
        let first = add_spot(&mut h, 0, 7, "first");
        let second = add_spot(&mut h, 0, 15, "second");
        open_card(&mut h, first);
        open_card(&mut h, second);
        let at = away(&h);
        hover(&mut h, at);
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items().len(), 1, "the second was undone");
        assert!(h.app.cards.open.is_empty(), "{:?}", h.app.cards.open);
        h.press(egui::Key::Z, Modifiers::COMMAND.plus(Modifiers::SHIFT));
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items().len(), 2);
        assert!(h.app.cards.open.is_empty());
    }

    // ---- Moving and resizing cards; drafts kept ----

    /// A point on `index`'s card header between the colours and Delete.
    fn header_of(h: &Harness, index: usize) -> egui::Pos2 {
        let c = controls_of(h, index);
        let buttons = c.auto.map_or(c.delete.min.x, |(a, _)| a.min.x);
        pos2(
            (c.swatches[4].max.x + buttons) / 2.0,
            c.swatches[4].center().y,
        )
    }

    fn card_of(h: &Harness, index: usize) -> Option<noido_core::Note> {
        h.app.annotations.get(index).and_then(|a| a.note.clone())
    }

    /// Whether a line was drawn with an end at `at`.
    fn line_from(h: &Harness, at: egui::Pos2) -> bool {
        fn find(shape: &egui::Shape, at: egui::Pos2) -> bool {
            match shape {
                egui::Shape::LineSegment { points, .. } => {
                    points.iter().any(|p| p.distance(at) < 1.0)
                }
                egui::Shape::Vec(shapes) => shapes.iter().any(|s| find(s, at)),
                _ => false,
            }
        }
        h.shapes.iter().any(|c| find(&c.shape, at))
    }

    #[test]
    fn dragging_an_open_cards_header_moves_it_and_draws_a_line() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "moved");
        open_card(&mut h, index);
        let before = controls_of(&h, index).card;
        let icon = icon_of(&h, index);
        assert!(!line_from(&h, icon.center()), "a line before moving");
        let at = header_of(&h, index);
        h.drag(at, vec2(60.0, 40.0));
        h.frames(1, vec![]);
        let after = controls_of(&h, index).card;
        assert!(
            (after.min - before.min - vec2(60.0, 40.0)).length() < 1.0,
            "{before:?} to {after:?}"
        );
        assert!(card_of(&h, index).unwrap().offset.is_some());
        assert!(line_from(&h, icon.center()), "no line to the icon");
        // Where a card sits is no undo step: undo takes the note's writing,
        // and redo brings the card back where it was moved to.
        let offset = card_of(&h, index).unwrap().offset;
        let at = away(&h);
        hover(&mut h, at);
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert_eq!(card_of(&h, index), None, "undo took the move");
        h.press(egui::Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
        h.frames(1, vec![]);
        assert_eq!(card_of(&h, index).unwrap().offset, offset);
    }

    #[test]
    fn the_line_to_a_moved_card_is_clipped_to_the_view() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "tied");
        open_card(&mut h, index);
        let at = header_of(&h, index);
        h.drag(at, vec2(60.0, 40.0));
        h.frames(1, vec![]);
        let view = h.app.last_scroll.unwrap().inner;
        let from = icon_of(&h, index).center();
        let clips: Vec<Rect> = h
            .shapes
            .iter()
            .filter(|c| match &c.shape {
                egui::Shape::LineSegment { points, .. } => {
                    points.iter().any(|p| p.distance(from) < 1.0)
                }
                _ => false,
            })
            .map(|c| c.clip_rect)
            .collect();
        assert!(!clips.is_empty(), "no line");
        for clip in clips {
            assert!(view.contains_rect(clip), "{clip:?} beyond {view:?}");
        }
    }

    #[test]
    fn a_card_moved_past_the_view_stays_in_it_while_moving() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "far");
        open_card(&mut h, index);
        let view = h.app.last_scroll.unwrap().inner;
        let at = header_of(&h, index);
        let past = at + vec2(view.width() * 2.0, view.height() * 2.0);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.frames(1, vec![Event::PointerMoved(at)]);
        h.frames(1, vec![button(at, true)]);
        for step in 1..=4 {
            let pos = at + (past - at) * (step as f32 / 4.0);
            h.frames(1, vec![Event::PointerMoved(pos)]);
        }
        let moving = controls_of(&h, index).card;
        assert!(view.contains_rect(moving), "{moving:?} out of {view:?}");
        h.frames(1, vec![button(past, false)]);
        h.frames(1, vec![]);
        let placed = controls_of(&h, index).card;
        assert!(
            (placed.min - moving.min).length() < 1.0,
            "jumped from {moving:?} to {placed:?}"
        );
    }

    #[test]
    fn the_grip_resizes_a_peek_card_but_its_header_does_not_move_it() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "peeked");
        let at = icon_of(&h, index).center();
        hover(&mut h, at);
        h.frames(1, vec![]);
        assert_eq!(h.app.cards.peek, Some(index));
        let before = controls_of(&h, index).card;
        let grip = controls_of(&h, index).grip.center();
        h.drag(grip, vec2(40.0, 30.0));
        h.frames(1, vec![]);
        let size = card_of(&h, index).unwrap().size.expect("resized");
        assert!(
            (size[0] - (before.width() + 40.0)).abs() < 1.0,
            "{size:?} from {before:?}"
        );
        assert!(h.app.cards.peek == Some(index), "the peek closed");
        let at = header_of(&h, index);
        h.drag(at, vec2(60.0, 40.0));
        h.frames(1, vec![]);
        assert_eq!(card_of(&h, index).unwrap().offset, None, "a peek moved");
    }

    #[test]
    fn a_card_keeps_its_offset_when_reopened() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "here");
        open_card(&mut h, index);
        let at = header_of(&h, index);
        h.drag(at, vec2(50.0, 30.0));
        h.frames(1, vec![]);
        let moved = controls_of(&h, index).card;
        let close = controls_of(&h, index).close.center();
        h.click(close);
        h.frames(1, vec![]);
        assert!(h.app.cards.open.is_empty());
        open_card(&mut h, index);
        assert!((controls_of(&h, index).card.min - moved.min).length() < 1.0);
    }

    #[test]
    fn deleting_a_highlight_closes_its_card_not_another() {
        let (mut h, _) = selecting();
        noted_cat(&mut h, "on the cat");
        let spot = add_spot(&mut h, 0, 15, "on the mat");
        open_card(&mut h, 0);
        open_card(&mut h, spot);
        let at = away(&h);
        hover(&mut h, at);
        click_the_highlight(&mut h);
        h.press(egui::Key::Backspace, Modifiers::NONE);
        h.frames(2, vec![]);
        assert_eq!(h.app.annotations.items().len(), 1);
        assert_eq!(h.app.cards.open, vec![0]);
        assert!(h.texts().iter().any(|t| t == "on the mat"));
        assert!(!h.texts().iter().any(|t| t == "on the cat"));
    }

    #[test]
    fn a_draft_survives_a_reload() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "old");
        open_card(&mut h, index);
        type_in(&mut h, index, "typed");
        let moved =
            TextEngine::new(&[&["so the cat sat", "on the mat"], &["a dog"], &["one more"]]);
        h.reload(Arc::new(moved), recompiled_key());
        // Written as the new version comes in, not whenever focus goes.
        assert!(note_text(&h, index).unwrap().contains("typed"));
        assert_eq!(h.app.cards.draft, None);
    }

    #[test]
    fn a_draft_is_saved_with_the_document() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "old");
        open_card(&mut h, index);
        type_in(&mut h, index, "typed");
        let state = h.app.doc_state().unwrap();
        let text = &state.annotations[index].note.as_ref().unwrap().text;
        assert!(text.contains("typed"), "{text}");
        assert_eq!(
            note_text(&h, index).as_deref(),
            Some("old"),
            "the draft was written"
        );
    }

    #[test]
    fn an_anchoring_answer_keeps_the_draft() {
        let (mut h, engine) = selecting_gated();
        highlight_the_cat(&mut h);
        h.app.select.clear();
        assert!(h.app.annotations.set_note_text(0, "old"));
        h.frames(1, vec![]);
        open_card(&mut h, 0);
        type_in(&mut h, 0, "typed");
        engine.open_gate();
        h.until(|h| h.app.annotations.items()[0].quote.is_some());
        h.frames(2, vec![]);
        assert_eq!(h.app.cards.draft_on(), Some(0));
        assert_eq!(note_text(&h, 0).as_deref(), Some("old"));
        assert!(h.app.cards.draft.as_ref().unwrap().text.contains("typed"));
    }

    // ---- Making notes ----

    fn press_note(h: &mut Harness) {
        let note = h.app.select.note_rect.expect("the bar offers Note");
        h.click(note.center());
        h.frames(1, vec![]);
    }

    fn focused_on(h: &Harness, index: usize) -> bool {
        h.app
            .cards
            .text_id(index)
            .is_some_and(|id| h.ctx.memory(|m| m.has_focus(id)))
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

    #[test]
    fn note_on_a_fresh_selection_makes_a_highlight_and_opens_its_note() {
        let (mut h, _) = selecting();
        select_the_cat(&mut h);
        h.frames(1, vec![]);
        press_note(&mut h);
        assert_eq!(h.app.annotations.items().len(), 1);
        assert!(focused_on(&h, 0), "the note's field has no focus");
        write_and_leave(&mut h, "x");
        let item = &h.app.annotations.items()[0];
        assert_eq!(item.colour, Some(HighlightColour::Yellow));
        assert_eq!(item.note.as_ref().map(|n| n.text.as_str()), Some("x"));
        assert!(item.is_highlight());
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items()[0].note, None);
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(1, vec![]);
        assert!(h.app.annotations.items().is_empty());
    }

    #[test]
    fn note_uses_the_colour_last_picked() {
        let (mut h, _) = selecting();
        highlight_the_cat_in(&mut h, HighlightColour::Pink);
        h.press(egui::Key::Backspace, Modifiers::NONE);
        h.frames(1, vec![]);
        assert!(h.app.annotations.items().is_empty());
        select_the_cat(&mut h);
        h.frames(1, vec![]);
        press_note(&mut h);
        assert_eq!(
            h.app.annotations.items()[0].colour,
            Some(HighlightColour::Pink)
        );
    }

    #[test]
    fn note_on_a_selected_highlight_opens_its_card_with_its_text() {
        let (mut h, _) = selecting();
        noted_cat(&mut h, "hello");
        click_the_highlight(&mut h);
        assert_eq!(h.app.select.editing, Some(0));
        press_note(&mut h);
        assert_eq!(h.app.select.editing, None, "the bar stayed");
        assert!(h.app.cards.open.contains(&0));
        assert_eq!(h.app.cards.draft_on(), Some(0));
        assert_eq!(h.app.cards.draft.as_ref().unwrap().text, "hello");
        assert!(focused_on(&h, 0));
    }

    #[test]
    fn n_then_a_click_on_text_starts_a_note_there() {
        let (mut h, _) = selecting();
        h.press(egui::Key::N, Modifiers::NONE);
        assert!(h.app.placing_note);
        let at = screen_pos(&h, 0, 112.0, 95.0);
        h.click(at);
        h.frames(1, vec![]);
        assert!(!h.app.placing_note);
        let draft = h.app.cards.draft.clone().expect("a draft");
        let cat = noido_core::Location { part: 0, char: 7 };
        assert_eq!(draft.target, crate::notes::DraftTarget::NewSpot(cat));
        assert!(
            focused_on(&h, crate::notes::NEW),
            "the new note's field has no focus"
        );
        assert_eq!(h.app.select.selection, None, "the click selected");
        write_and_leave(&mut h, "here");
        let item = &h.app.annotations.items()[0];
        assert_eq!(item.span(), (cat, cat));
        assert_eq!(item.note.as_ref().unwrap().text, "here");
    }

    #[test]
    fn n_then_a_click_on_a_note_opens_it_and_places_nothing() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "there");
        h.press(egui::Key::N, Modifiers::NONE);
        h.click(icon_of(&h, index).center());
        h.frames(1, vec![]);
        assert!(!h.app.placing_note, "still placing");
        assert_eq!(h.app.cards.draft, None, "a new note was started");
        assert!(h.app.cards.open.contains(&index), "the note did not open");
        assert_eq!(h.app.annotations.items().len(), 1);
    }

    /// Turns Show notes on, as Shift+N would without saving it.
    fn showing(h: &mut Harness) {
        h.app.settings.show_notes = true;
        h.frames(2, vec![]);
    }

    /// The cards drawn last frame, by note.
    fn cards_drawn(h: &Harness) -> Vec<(usize, Rect)> {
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

    /// Whether no two of `cards` share more than an edge.
    fn none_overlap(cards: &[(usize, Rect)]) -> bool {
        cards.iter().enumerate().all(|(i, (_, a))| {
            cards[i + 1..]
                .iter()
                .all(|(_, b)| !a.shrink(0.5).intersects(b.shrink(0.5)))
        })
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

    #[test]
    fn the_wheel_over_a_short_card_scrolls_the_document() {
        let (mut h, _) = selecting();
        h.size = vec2(700.0, 500.0);
        h.press(egui::Key::W, Modifiers::NONE);
        h.press(egui::Key::Home, Modifiers::NONE);
        h.frames(2, vec![]);
        let index = add_spot(&mut h, 0, 2, "short");
        open_card(&mut h, index);
        let before = h.app.view.offset().1;
        let controls = controls_of(&h, index);
        wheel_at(&mut h, controls.text.intersect(controls.card).center());
        assert!(h.app.view.offset().1 > before, "the document stayed put");
    }

    #[test]
    fn scrolling_over_a_card_is_the_reader_moving() {
        let (mut h, _) = selecting();
        h.size = vec2(700.0, 500.0);
        h.press(egui::Key::W, Modifiers::NONE);
        h.press(egui::Key::Home, Modifiers::NONE);
        h.frames(2, vec![]);
        let index = add_spot(&mut h, 0, 2, "short");
        open_card(&mut h, index);
        // As after going to a search hit.
        h.app.searched_away = true;
        h.app.search_state.at_hit = true;
        let spread = h.app.view.current_spread();
        let before = h.app.view.offset().1;
        let controls = controls_of(&h, index);
        wheel_at(&mut h, controls.text.intersect(controls.card).center());
        assert!(h.app.view.offset().1 > before, "no scroll");
        assert_eq!(h.app.view.current_spread(), spread, "the spread changed");
        assert!(!h.app.searched_away);
        assert!(!h.app.search_state.at_hit);
    }

    #[test]
    fn the_wheel_over_a_long_cards_text_scrolls_the_text() {
        let (mut h, _) = selecting();
        h.size = vec2(700.0, 500.0);
        h.press(egui::Key::W, Modifiers::NONE);
        h.press(egui::Key::Home, Modifiers::NONE);
        h.frames(2, vec![]);
        let long = (1..=30).map(|n| format!("line {n}")).collect::<Vec<_>>();
        let index = add_spot(&mut h, 0, 2, &long.join("\n"));
        open_card(&mut h, index);
        let before = h.app.view.offset().1;
        let controls = controls_of(&h, index);
        wheel_at(&mut h, controls.text.intersect(controls.card).center());
        assert_eq!(h.app.view.offset().1, before, "the document scrolled");
    }

    #[test]
    fn the_wheel_over_a_long_card_on_top_of_a_short_one_scrolls_only_the_text() {
        let (mut h, _) = selecting();
        h.size = vec2(700.0, 500.0);
        h.press(egui::Key::W, Modifiers::NONE);
        h.press(egui::Key::Home, Modifiers::NONE);
        h.frames(2, vec![]);
        let short = add_spot(&mut h, 0, 2, "short");
        open_card(&mut h, short);
        let long = (1..=30).map(|n| format!("line {n}")).collect::<Vec<_>>();
        let long = add_spot(&mut h, 0, 3, &long.join("\n"));
        open_card(&mut h, long);
        let under = controls_of(&h, short).card;
        let top = controls_of(&h, long);
        let both = top.text.intersect(top.card).intersect(under);
        assert!(both.is_positive(), "the cards don't overlap");
        let before = h.app.view.offset().1;
        wheel_at(&mut h, both.center());
        assert_eq!(h.app.view.offset().1, before, "the document scrolled");
    }

    #[test]
    fn shift_n_shows_every_card_and_hides_them_all() {
        let (mut h, _) = selecting();
        let a = add_spot(&mut h, 0, 2, "one");
        let b = add_spot(&mut h, 0, 7, "two");
        open_card(&mut h, a);
        h.press(egui::Key::N, Modifiers::SHIFT);
        h.frames(2, vec![]);
        assert!(h.app.settings.show_notes);
        let drawn: Vec<usize> = cards_drawn(&h).iter().map(|(i, _)| *i).collect();
        assert!(drawn.contains(&a) && drawn.contains(&b), "{drawn:?}");
        let at = away(&h);
        hover(&mut h, at);
        h.press(egui::Key::N, Modifiers::SHIFT);
        h.frames(30, vec![]);
        assert!(!h.app.settings.show_notes);
        assert!(cards_drawn(&h).is_empty(), "{:?}", cards_drawn(&h));
        assert!(h.app.cards.open.is_empty(), "a card opened by hand stayed");
    }

    #[test]
    fn with_room_cards_sit_beside_the_page() {
        let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
        showing(&mut h);
        let page = page_on_screen(&h, 0);
        let drawn = cards_drawn(&h);
        assert_eq!(drawn.len(), 3, "{drawn:?}");
        for (i, card) in &drawn {
            assert!(card.min.x >= page.max.x, "{i}: {card:?} beside {page:?}");
            let text = controls_of(&h, *i).text;
            assert!(text.height() >= 30.0, "{i}: its text has {text:?}");
            assert!(
                card.contains_rect(text),
                "{i}: text {text:?} out of {card:?}"
            );
        }
        assert!(none_overlap(&drawn), "{drawn:?}");
    }

    #[test]
    fn without_room_cards_sit_on_the_page_apart() {
        let mut h = three_notes(vec2(700.0, 1000.0), egui::Key::W);
        showing(&mut h);
        let page = page_on_screen(&h, 0);
        let drawn = cards_drawn(&h);
        assert_eq!(drawn.len(), 3, "{drawn:?}");
        for (i, card) in &drawn {
            assert!(card.intersects(page), "{i}: {card:?} off {page:?}");
        }
        assert!(none_overlap(&drawn), "{drawn:?}");
    }

    #[test]
    fn clicking_an_icon_hides_and_shows_its_card() {
        let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
        showing(&mut h);
        h.click(icon_of(&h, 1).center());
        h.frames(1, vec![]);
        // Off the icon, so its card isn't peeked at.
        let at = away(&h);
        hover(&mut h, at);
        h.frames(30, vec![]);
        let drawn: Vec<usize> = cards_drawn(&h).iter().map(|(i, _)| *i).collect();
        assert_eq!(drawn.len(), 2, "{drawn:?}");
        assert!(!drawn.contains(&1));
        h.click(icon_of(&h, 1).center());
        h.frames(1, vec![]);
        assert_eq!(cards_drawn(&h).len(), 3);
    }

    #[test]
    fn the_close_button_hides_a_laid_out_card() {
        let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
        showing(&mut h);
        h.click(controls_of(&h, 2).close.center());
        h.frames(1, vec![]);
        let drawn: Vec<usize> = cards_drawn(&h).iter().map(|(i, _)| *i).collect();
        assert_eq!(drawn, vec![0, 1]);
        assert!(h.app.cards.hidden.contains(&2));
    }

    #[test]
    fn esc_in_a_laid_out_card_hides_it() {
        let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
        showing(&mut h);
        type_in(&mut h, 2, "!");
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(2, vec![]);
        let drawn: Vec<usize> = cards_drawn(&h).iter().map(|(i, _)| *i).collect();
        assert_eq!(drawn, vec![0, 1]);
        assert!(h.app.cards.hidden.contains(&2));
        assert_eq!(card_of(&h, 2).unwrap().text, "three!", "not written");
    }

    #[test]
    fn show_notes_switched_in_another_window_starts_the_cards_afresh() {
        let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
        showing(&mut h);
        h.click(controls_of(&h, 2).close.center());
        h.frames(1, vec![]);
        assert!(h.app.cards.hidden.contains(&2));
        let mut off = h.app.settings;
        off.show_notes = false;
        h.app.set_settings(off);
        h.frames(1, vec![]);
        let mut on = off;
        on.show_notes = true;
        h.app.set_settings(on);
        h.frames(2, vec![]);
        assert!(h.app.cards.hidden.is_empty(), "{:?}", h.app.cards.hidden);
        assert_eq!(cards_drawn(&h).len(), 3);
        // Off hides every card, those opened by hand too.
        let mut off = h.app.settings;
        off.show_notes = false;
        h.app.set_settings(off);
        open_card(&mut h, 0);
        h.app.set_settings(on);
        h.frames(1, vec![]);
        h.app.set_settings(off);
        let at = away(&h);
        hover(&mut h, at);
        h.frames(30, vec![]);
        assert!(cards_drawn(&h).is_empty(), "{:?}", cards_drawn(&h));
    }

    #[test]
    fn scrolling_moves_cards_with_the_page() {
        let mut h = three_notes(vec2(700.0, 1000.0), egui::Key::W);
        showing(&mut h);
        let offsets = |h: &Harness| -> Vec<Vec2> {
            cards_drawn(h)
                .iter()
                .map(|(i, card)| card.min - icon_of(h, *i).min)
                .collect()
        };
        let before = offsets(&h);
        let icon = icon_of(&h, 0);
        h.press(egui::Key::ArrowDown, Modifiers::NONE);
        h.frames(3, vec![]);
        assert_ne!(icon_of(&h, 0), icon, "did not scroll");
        assert_eq!(offsets(&h), before);
    }

    #[test]
    fn undo_while_shown_keeps_every_card_shown() {
        let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
        showing(&mut h);
        h.click(controls_of(&h, 0).close.center());
        h.frames(1, vec![]);
        assert!(h.app.cards.hidden.contains(&0));
        h.click(controls_of(&h, 1).delete.center());
        h.frames(1, vec![]);
        assert_eq!(cards_drawn(&h).len(), 1);
        let at = away(&h);
        hover(&mut h, at);
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(2, vec![]);
        assert_eq!(cards_drawn(&h).len(), 3, "{:?}", cards_drawn(&h));
        assert!(h.app.cards.hidden.is_empty());
    }

    #[test]
    fn a_newer_settings_file_is_not_saved_over_by_shift_n() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("settings.toml");
        let newer = "version = 2\nshow_notes = true\n";
        std::fs::write(&path, newer).unwrap();
        let mut h = settings_in(dir.path());
        let was = h.app.settings.show_notes;
        h.press(egui::Key::N, Modifiers::SHIFT);
        h.frames(2, vec![]);
        assert_eq!(h.app.settings.show_notes, !was, "not toggled for this run");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
    }

    #[test]
    fn the_toggle_is_saved_and_shared() {
        let dir = tempfile::TempDir::new().unwrap();
        let (requests, rx, _) = shell_end();
        let file = SettingsFile::at(dir.path());
        let mut h = Harness::build(|app| {
            app.with_settings(Some(file), Settings::default())
                .with_requests(requests)
        });
        assert!(h.app.settings.show_notes);
        h.press(egui::Key::N, Modifiers::SHIFT);
        h.frames(2, vec![]);
        let saved = SettingsFile::at(dir.path()).load().unwrap();
        assert!(!saved.show_notes, "not saved");
        let shared = rx
            .try_iter()
            .any(|r| matches!(r, crate::shell::Request::SettingsSaved(s) if !s.show_notes));
        assert!(shared, "other windows not told");
    }

    #[test]
    fn a_moved_card_on_the_page_stays_where_it_was_put() {
        let mut h = three_notes(vec2(700.0, 1000.0), egui::Key::W);
        showing(&mut h);
        let laid = controls_of(&h, 1).card;
        let by = vec2(40.0, 300.0);
        let at = header_of(&h, 1);
        h.drag(at, by);
        h.frames(2, vec![]);
        assert!(card_of(&h, 1).unwrap().offset.is_some(), "no offset kept");
        let moved = controls_of(&h, 1).card;
        assert!(
            (moved.min - laid.min - by).length() < 1.0,
            "{laid:?} to {moved:?}"
        );
        assert!(none_overlap(&cards_drawn(&h)), "{:?}", cards_drawn(&h));
        // Undo leaves it: where a card sits is no undo step.
        let at = away(&h);
        hover(&mut h, at);
        h.press(egui::Key::Z, Modifiers::COMMAND);
        h.frames(3, vec![]);
        assert_eq!(controls_of(&h, 1).card.min, moved.min, "undo moved it");
    }

    #[test]
    fn the_a_button_is_lit_until_a_card_is_moved_and_puts_it_back() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "placed");
        open_card(&mut h, index);
        let auto = controls_of(&h, index).card;
        assert_eq!(controls_of(&h, index).auto.map(|(_, lit)| lit), Some(true));
        let at = header_of(&h, index);
        h.drag(at, vec2(60.0, 40.0));
        h.frames(1, vec![]);
        assert_eq!(controls_of(&h, index).auto.map(|(_, lit)| lit), Some(false));
        let (button, _) = controls_of(&h, index).auto.unwrap();
        h.click(button.center());
        h.frames(2, vec![]);
        let note = card_of(&h, index).unwrap();
        assert_eq!((note.offset, note.size), (None, None));
        assert_eq!(controls_of(&h, index).card, auto, "not back in place");
        assert_eq!(controls_of(&h, index).auto.map(|(_, lit)| lit), Some(true));
    }

    #[test]
    fn a_default_cards_header_is_one_row() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "default");
        open_card(&mut h, index);
        let c = controls_of(&h, index);
        let (auto, _) = c.auto.expect("no A");
        assert!(auto.min.x >= c.swatches[4].max.x, "{auto:?} on the colours");
        assert!(
            auto.top() < c.swatches[4].bottom(),
            "the buttons on a second row"
        );
    }

    #[test]
    fn a_narrowest_cards_header_controls_do_not_overlap() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "narrow");
        open_card(&mut h, index);
        let grip = controls_of(&h, index).grip.center();
        h.drag(grip, vec2(-400.0, 0.0));
        h.frames(2, vec![]);
        let c = controls_of(&h, index);
        assert!(
            (c.card.width() - crate::notes::CARD_MIN.x).abs() < 1.0,
            "{:?}",
            c.card
        );
        let mut rects: Vec<Rect> = c.swatches.to_vec();
        rects.extend([c.delete, c.close, c.auto.expect("no A").0]);
        for (i, a) in rects.iter().enumerate() {
            assert!(c.card.contains_rect(*a), "{a:?} outside {:?}", c.card);
            for b in &rects[i + 1..] {
                assert!(
                    !a.intersects(*b) || a.intersect(*b).area() < 0.01,
                    "{a:?} on {b:?}"
                );
            }
        }
        assert!(!c.text.intersects(c.delete), "the text under the buttons");
    }

    #[test]
    fn the_a_button_puts_back_a_resized_card() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "sized");
        open_card(&mut h, index);
        let auto = controls_of(&h, index).card;
        let grip = controls_of(&h, index).grip.center();
        h.drag(grip, vec2(40.0, 30.0));
        h.frames(1, vec![]);
        assert!(card_of(&h, index).unwrap().size.is_some(), "not resized");
        assert_eq!(controls_of(&h, index).auto.map(|(_, lit)| lit), Some(false));
        let (button, _) = controls_of(&h, index).auto.unwrap();
        h.click(button.center());
        h.frames(2, vec![]);
        assert_eq!(card_of(&h, index).unwrap().size, None);
        assert_eq!(controls_of(&h, index).card, auto);
    }

    #[test]
    fn a_card_in_the_margin_stays_put_when_dragged_and_has_no_a() {
        let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
        showing(&mut h);
        let page = page_on_screen(&h, 0);
        let laid = controls_of(&h, 1).card;
        assert!(laid.min.x >= page.max.x, "not in the margin: {laid:?}");
        assert_eq!(controls_of(&h, 1).auto, None, "an A in the margin");
        let at = header_of(&h, 1);
        h.drag(at, vec2(-300.0, 60.0));
        h.frames(2, vec![]);
        assert_eq!(card_of(&h, 1).unwrap().offset, None);
        assert_eq!(controls_of(&h, 1).card, laid, "it moved");
    }

    #[test]
    fn a_moved_card_goes_to_the_margin_when_there_is_room_and_back_when_not() {
        let mut h = three_notes(vec2(700.0, 1000.0), egui::Key::F);
        showing(&mut h);
        let at = header_of(&h, 1);
        h.drag(at, vec2(40.0, 300.0));
        h.frames(2, vec![]);
        let offset = card_of(&h, 1).unwrap().offset.expect("not moved");
        let from_icon = |h: &Harness| controls_of(h, 1).card.min - icon_of(h, 1).min;
        assert!((from_icon(&h) - vec2(offset[0], offset[1])).length() < 1.0);
        h.size = vec2(1600.0, 1000.0);
        h.frames(4, vec![]);
        let page = page_on_screen(&h, 0);
        let card = controls_of(&h, 1).card;
        assert!(card.min.x >= page.max.x, "not in the margin: {card:?}");
        assert!(none_overlap(&cards_drawn(&h)), "{:?}", cards_drawn(&h));
        h.size = vec2(700.0, 1000.0);
        h.frames(4, vec![]);
        assert!(
            (from_icon(&h) - vec2(offset[0], offset[1])).length() < 1.0,
            "not back where it was put"
        );
    }

    #[test]
    fn a_peek_beside_a_margin_hangs_from_its_icon_without_an_a() {
        let mut h = three_notes(vec2(700.0, 1000.0), egui::Key::F);
        showing(&mut h);
        let at = header_of(&h, 1);
        h.drag(at, vec2(40.0, 300.0));
        h.frames(2, vec![]);
        assert!(card_of(&h, 1).unwrap().offset.is_some(), "not moved");
        h.size = vec2(1600.0, 1000.0);
        h.frames(4, vec![]);
        h.click(controls_of(&h, 1).close.center());
        h.frames(1, vec![]);
        let icon = icon_of(&h, 1);
        hover(&mut h, icon.center());
        h.frames(1, vec![]);
        assert_eq!(h.app.cards.peek, Some(1), "no peek");
        let card = controls_of(&h, 1);
        assert_eq!(card.auto, None, "an A beside a margin");
        let view = h.app.last_scroll.unwrap().inner;
        let hanging = crate::notes::card_rect(icon, card.card.size(), None, view);
        assert!(
            (card.card.min - hanging.min).length() < 1.0,
            "{:?} at its moved place, not {:?}",
            card.card,
            hanging
        );
    }

    #[test]
    fn a_card_being_written_does_not_move_when_a_note_is_added() {
        let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
        showing(&mut h);
        type_in(&mut h, 2, "x");
        assert!(focused_on(&h, 2), "not writing");
        let writing = controls_of(&h, 2).card;
        // First in reading order: the stack would push the others down.
        let first = add_spot(&mut h, 0, 0, "first");
        h.frames(2, vec![]);
        assert!(focused_on(&h, 2), "the field lost focus");
        assert_eq!(controls_of(&h, 2).card.min, writing.min, "it moved");
        assert!(cards_drawn(&h).iter().any(|(i, _)| *i == first));
        assert!(none_overlap(&cards_drawn(&h)), "{:?}", cards_drawn(&h));
    }

    #[test]
    fn a_card_rejoins_the_layout_when_writing_ends_without_an_offset() {
        let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
        showing(&mut h);
        type_in(&mut h, 2, "x");
        add_spot(&mut h, 0, 0, "first");
        h.frames(2, vec![]);
        let at = away(&h);
        h.click(at);
        h.frames(2, vec![]);
        assert!(!focused_on(&h, 2));
        assert_eq!(card_of(&h, 2).unwrap().offset, None, "kept as moved");
        assert!(none_overlap(&cards_drawn(&h)), "{:?}", cards_drawn(&h));
    }

    #[test]
    fn a_note_deleted_from_its_card_keeps_the_others_shown() {
        let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
        showing(&mut h);
        h.click(controls_of(&h, 2).close.center());
        h.frames(1, vec![]);
        h.click(controls_of(&h, 0).delete.center());
        h.frames(2, vec![]);
        let drawn: Vec<usize> = cards_drawn(&h).iter().map(|(i, _)| *i).collect();
        assert_eq!(drawn, vec![0], "the note after it was lost");
        assert_eq!(h.app.cards.hidden, vec![1], "the hidden one moved");
    }

    #[test]
    fn hiding_an_emptied_card_hides_no_other() {
        let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
        showing(&mut h);
        backspace_in(&mut h, 1);
        for _ in 0..3 {
            h.press(egui::Key::Backspace, Modifiers::NONE);
        }
        h.frames(1, vec![]);
        h.click(controls_of(&h, 1).close.center());
        h.frames(2, vec![]);
        assert_eq!(
            h.app.annotations.items().len(),
            2,
            "the emptied spot stayed"
        );
        assert!(h.app.cards.hidden.is_empty(), "{:?}", h.app.cards.hidden);
        let drawn: Vec<usize> = cards_drawn(&h).iter().map(|(i, _)| *i).collect();
        assert_eq!(drawn, vec![0, 1]);
    }

    #[test]
    fn a_hidden_card_peeked_at_can_be_written_in() {
        let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
        showing(&mut h);
        h.click(controls_of(&h, 1).close.center());
        h.frames(1, vec![]);
        let icon = icon_of(&h, 1).center();
        hover(&mut h, icon);
        h.frames(1, vec![]);
        assert_eq!(h.app.cards.peek, Some(1), "no peek");
        type_in(&mut h, 1, "z");
        let at = away(&h);
        hover(&mut h, at);
        h.frames(30, vec![]);
        assert!(focused_on(&h, 1), "the field lost focus");
        assert!(
            cards_drawn(&h).iter().any(|(i, _)| *i == 1),
            "the card being written vanished"
        );
    }

    #[test]
    fn the_left_page_of_a_spread_of_unequal_pages_uses_the_left_margin() {
        let size = |height| Size {
            width: 612.0,
            height,
        };
        let engine = TextEngine::new(&[&["the cat sat", "on the mat"], &["a dog"]])
            .with_sizes(vec![size(792.0), size(500.0)]);
        let mut h = searching(&engine);
        h.until(|h| matches!(h.app.texts.get(0), noido_core::PageTextState::Known(_)));
        h.size = vec2(2200.0, 1000.0);
        h.press(egui::Key::D, Modifiers::NONE);
        h.press(egui::Key::F, Modifiers::NONE);
        h.frames(3, vec![]);
        let (left, right) = (page_on_screen(&h, 0), page_on_screen(&h, 1));
        assert!(
            left.max.x <= right.min.x,
            "not a spread: {left:?} {right:?}"
        );
        let index = add_spot(&mut h, 0, 2, "left");
        showing(&mut h);
        let card = controls_of(&h, index).card;
        assert!(card.max.x <= left.min.x, "{card:?} not left of {left:?}");
    }

    #[test]
    fn a_new_note_near_the_bottom_opens_in_view() {
        let (mut h, _) = selecting();
        h.size = vec2(700.0, 260.0);
        h.press(egui::Key::W, Modifiers::NONE);
        h.frames(2, vec![]);
        showing(&mut h);
        h.press(egui::Key::Home, Modifiers::NONE);
        h.frames(3, vec![]);
        let at = screen_pos(&h, 0, 112.0, 95.0);
        let view = h.app.last_scroll.unwrap().inner;
        assert!(
            view.contains(at) && at.y > view.center().y,
            "{at:?} in {view:?}"
        );
        h.press(egui::Key::N, Modifiers::NONE);
        h.click(at);
        h.frames(2, vec![]);
        assert!(h.app.cards.draft.is_some(), "no note started");
        let card = controls_of(&h, crate::notes::NEW).card;
        let view = h.app.last_scroll.unwrap().inner;
        assert!(view.contains_rect(card), "{card:?} out of {view:?}");
    }

    #[test]
    fn narrowing_the_window_moves_cards_onto_the_page() {
        let mut h = three_notes(vec2(1600.0, 1000.0), egui::Key::F);
        showing(&mut h);
        h.size = vec2(700.0, 1000.0);
        h.press(egui::Key::W, Modifiers::NONE);
        h.frames(3, vec![]);
        let page = page_on_screen(&h, 0);
        let drawn = cards_drawn(&h);
        assert_eq!(drawn.len(), 3, "{drawn:?}");
        for (i, card) in &drawn {
            assert!(card.intersects(page), "{i}: {card:?} off {page:?}");
        }
        assert!(none_overlap(&drawn), "{drawn:?}");
    }

    #[test]
    fn n_then_esc_places_nothing() {
        let (mut h, _) = selecting();
        h.press(egui::Key::N, Modifiers::NONE);
        h.press(egui::Key::Escape, Modifiers::NONE);
        h.frames(1, vec![]);
        assert!(!h.app.placing_note);
        let at = screen_pos(&h, 0, 112.0, 95.0);
        h.click(at);
        h.frames(1, vec![]);
        assert_eq!(h.app.cards.draft, None);
    }

    #[test]
    fn n_then_a_click_on_a_page_without_text_keeps_placing() {
        let mut h = textless();
        h.press(egui::Key::N, Modifiers::NONE);
        let at = screen_pos(&h, 0, 300.0, 400.0);
        h.click(at);
        h.frames(1, vec![]);
        assert!(h.app.placing_note);
        assert_eq!(h.app.cards.draft, None);
    }

    #[test]
    fn a_new_note_left_empty_leaves_nothing() {
        let (mut h, _) = selecting();
        h.press(egui::Key::N, Modifiers::NONE);
        let at = screen_pos(&h, 0, 112.0, 95.0);
        h.click(at);
        h.frames(1, vec![]);
        assert!(h.app.cards.draft.is_some());
        write_and_leave(&mut h, "");
        assert_eq!(h.app.cards.draft, None);
        assert!(h.app.annotations.items().is_empty());
        assert!(!h.app.annotations.undo(), "an undo step for nothing");
    }

    #[test]
    fn add_note_here_places_at_the_right_click() {
        let (mut h, _) = selecting();
        let at = screen_pos(&h, 0, 112.0, 95.0);
        h.right_click(at);
        let entry = h.text_rect("Add note here").expect("the menu offers it");
        h.click(entry.center());
        h.frames(1, vec![]);
        let draft = h.app.cards.draft.clone().expect("a draft");
        let cat = noido_core::Location { part: 0, char: 7 };
        assert_eq!(draft.target, crate::notes::DraftTarget::NewSpot(cat));
        assert!(focused_on(&h, crate::notes::NEW));
    }

    #[test]
    fn add_note_here_is_disabled_on_a_page_without_text() {
        let mut h = textless();
        let at = screen_pos(&h, 0, 300.0, 400.0);
        h.right_click(at);
        let entry = h.text_rect("Add note here").expect("the menu offers it");
        h.click(entry.center());
        h.frames(1, vec![]);
        assert_eq!(h.app.cards.draft, None);
        assert!(!h.app.placing_note);
    }

    // ---- Review fixes ----

    /// Clicks at the end of `index`'s text and takes one character away.
    fn backspace_in(h: &mut Harness, index: usize) {
        let field = controls_of(h, index).text;
        h.click(field.right_center() - vec2(4.0, 0.0));
        h.frames(1, vec![]);
        h.press(egui::Key::End, Modifiers::NONE);
        h.press(egui::Key::Backspace, Modifiers::NONE);
        h.frames(1, vec![]);
    }

    #[test]
    fn writing_in_a_card_after_a_spot_was_emptied_edits_that_card() {
        let (mut h, _) = selecting();
        let a = add_spot(&mut h, 0, 3, "A");
        let b = add_spot(&mut h, 0, 15, "B");
        let c = add_spot(&mut h, 0, 18, "C");
        // Apart, so each field can be clicked.
        h.app.annotations.set_card(b, None, Some([360.0, 20.0]));
        h.app.annotations.set_card(c, None, Some([0.0, 260.0]));
        h.app.annotations.set_card(a, None, Some([0.0, 20.0]));
        // Opened as clicks would, without clicking past the cards.
        h.app.cards.open = vec![a, b, c];
        h.frames(1, vec![]);
        let at = away(&h);
        hover(&mut h, at);
        backspace_in(&mut h, a);
        assert_eq!(
            h.app.cards.draft.as_ref().map(|d| d.text.as_str()),
            Some("")
        );
        let field = controls_of(&h, b).text;
        h.click(field.center());
        h.frames(2, vec![]);
        h.typed("X");
        h.frames(1, vec![]);
        let at = away(&h);
        h.click(at);
        h.frames(2, vec![]);
        let texts: Vec<String> = (0..h.app.annotations.items().len())
            .filter_map(|i| note_text(&h, i))
            .collect();
        assert_eq!(texts.len(), 2, "{texts:?}");
        assert!(
            texts[0].contains('B') && texts[0].contains('X'),
            "{texts:?}"
        );
        assert_eq!(texts[1], "C", "{texts:?}");
    }

    #[test]
    fn typing_in_a_new_note_with_the_pointer_on_its_icon_types_once() {
        let (mut h, _) = selecting();
        h.press(egui::Key::N, Modifiers::NONE);
        let at = screen_pos(&h, 0, 112.0, 95.0);
        h.click(at);
        h.frames(1, vec![]);
        let icon = icon_of(&h, crate::notes::NEW);
        hover(&mut h, icon.center());
        h.frames(1, vec![]);
        h.typed("ab");
        h.frames(1, vec![]);
        assert_eq!(h.app.cards.draft.as_ref().unwrap().text, "ab");
    }

    #[test]
    fn a_spot_emptied_in_its_card_leaves_the_bar_on_the_highlight_clicked() {
        let (mut h, _) = selecting();
        let spot = add_spot(&mut h, 0, 15, "A");
        highlight_the_cat(&mut h);
        h.app.select.clear();
        h.frames(1, vec![]);
        open_card(&mut h, spot);
        backspace_in(&mut h, spot);
        click_the_highlight(&mut h);
        h.frames(1, vec![]);
        assert_eq!(h.app.annotations.items().len(), 1);
        assert_eq!(h.app.select.editing, Some(0));
    }

    #[test]
    fn add_note_from_the_title_bar_menu_waits_for_a_click() {
        let (mut h, _) = selecting();
        open_menu(&mut h);
        let entry = h.text_rect("Add note").expect("no Add note");
        h.click(entry.center());
        h.frames(2, vec![]);
        assert!(h.app.placing_note);
    }

    #[test]
    fn an_open_card_goes_with_its_icon_out_of_view() {
        let (mut h, _) = selecting();
        let index = add_spot(&mut h, 0, 7, "goes");
        open_card(&mut h, index);
        let at = away(&h);
        hover(&mut h, at);
        let view = h.app.last_scroll.unwrap().inner;
        for _ in 0..60 {
            if icon_of(&h, index).max.y < view.min.y {
                break;
            }
            h.press(egui::Key::ArrowDown, Modifiers::NONE);
            h.frames(2, vec![]);
        }
        assert!(icon_of(&h, index).max.y < view.min.y, "never scrolled out");
        h.frames(1, vec![]);
        let drawn = h.app.cards.controls.iter().find(|(i, _)| *i == index);
        assert!(
            drawn.is_none_or(|(_, c)| !view.intersects(c.card) || c.card.min.y < view.min.y),
            "held in view: {drawn:?}"
        );
        assert!(h.app.cards.open.contains(&index), "closed");
    }

    #[test]
    fn a_new_note_gets_its_quote() {
        let (mut h, _) = selecting();
        h.press(egui::Key::N, Modifiers::NONE);
        let at = screen_pos(&h, 0, 112.0, 95.0);
        h.click(at);
        h.frames(1, vec![]);
        write_and_leave(&mut h, "x");
        assert_eq!(h.app.annotations.items().len(), 1);
        h.until(|h| h.app.annotations.items()[0].quote.is_some());
    }
}
