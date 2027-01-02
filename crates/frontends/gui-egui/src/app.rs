use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui::scroll_area::{DragScroll, ScrollSource};
use eframe::egui::{self, Color32, Rect, ScrollArea, Sense, Stroke, Vec2, WidgetInfo, pos2, vec2};
use noido_core::render_plan::{self, RenderPlan, Situation};
use noido_core::{
    Action, Annotation, AnnotationId, Defaults, Direction, DragKind, HighlightColour, History, Key,
    KeyPress, Keymap, LocationMap, OFFSET_EPSILON, PageRect, Pins, PresetId, RenderTracker,
    SidebarState, Spot, Stop, THUMBNAIL_BUDGET, Target, View, ViewMode, ViewState, drag_kind,
    fit_page, page_point, render_side_limit, window_keep,
};
use noido_render::{DocumentInfo, RenderRequest, Renderer, Thumbnailer};
use noido_session::{
    Arrived, Change, DraftTarget, First, Mark, NotSaved, Session, Source, Stepped,
};
use noido_settings::Settings;
use noido_state::{DocKey, DocState, Frame, Moved, Pagelet, Slot, Store};

use crate::failure::Notice;
use crate::feed::LastChange;
use crate::frame;
use crate::image::{
    FAILED_PAGE, Fades, PageImage, UNREADABLE_PAGE, paint_areas, paint_failure, paint_page,
};
use crate::info;
use crate::instance::Activation;
use crate::leave::{Question, Unsaved};
use crate::links::{FLASH_SECONDS, Links, Named};
use crate::note_cards::NoteCards;
use crate::notes::{self, CardId};
use crate::open;
use crate::page_number::PageNumber;
use crate::relayout::Typesetting;
use crate::search;
use crate::search_field;
use crate::select;
use crate::settings;
use crate::shrink::{self, Shrink};
use crate::sidebar::{self, SidebarView};
use crate::titlebar::{self, TypesetAs};
use crate::typesetting;
use crate::watch::{Reload, Version, Watcher};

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

/// How many seconds a document that was moved here waits for the notes of the
/// one it replaces to be saved, and then for the second look.
const ARRIVE_WITHIN: f64 = 5.0;
/// How often it looks whether they are.
const ARRIVE_POLL: Duration = Duration::from_millis(50);

/// How long a quit waits for the second try of a save that failed. The
/// first is waited for as long as it takes. Settings and presets are waited
/// for no longer than this in all, so nothing of theirs keeps noido open.
pub const RETRY_WAIT: Duration = Duration::from_secs(if cfg!(test) { 30 } else { 2 });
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
    /// How opaque it is drawn: 1 under the pointer or while its close chip
    /// has focus, 0.5 otherwise.
    opacity: f32,
    /// Whether a resize handle is being dragged.
    resizing: bool,
    /// Whether the close chip has the keyboard's focus.
    close_focused: bool,
}

/// What egui's scroll area reported at the end of the last frame.
#[derive(Clone, Copy)]
pub(crate) struct ScrollState {
    /// The scroll area's id.
    id: egui::Id,
    /// The visible area, in screen coordinates.
    pub(crate) inner: Rect,
    /// The visible area with the room that solid bars take from it.
    pub(crate) outer: Rect,
    pub(crate) offset: Vec2,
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

/// Where a button went down, in a frame that has the press. egui forgets the
/// place at the release, which for a tap on a touchpad can come in the same
/// frame.
pub(crate) fn pressed_at(input: &egui::InputState) -> Option<egui::Pos2> {
    if !input.pointer.any_pressed() {
        return None;
    }
    input.pointer.press_origin().or_else(|| {
        input.events.iter().rev().find_map(|event| match event {
            egui::Event::PointerButton {
                pos, pressed: true, ..
            } => Some(*pos),
            _ => None,
        })
    })
}

/// The offset, the scale and, for paged mode, the spread shown.
type PagesPlace = ((f32, f32), f32, Option<usize>);

fn pages_place(view: &View) -> PagesPlace {
    (view.offset(), view.scale(), view.current_spread())
}

/// The pages as laid out for this frame (see [`NoidoApp::place`]).
struct Placed {
    /// Where they are, to check that nothing moves them afterwards.
    at: PagesPlace,
    /// The desk around them.
    frame: egui::Frame,
    /// The area inside the frame, with the scroll bars.
    area: Rect,
    /// The room a solid scroll bar takes, where the bars are solid.
    bar: Option<f32>,
    /// The solid bars that are shown, and the room they leave.
    solid: Option<(noido_core::Bars, (f32, f32))>,
    /// The scroll offset.
    wanted: Vec2,
    /// Whether noido moved the pages, so that egui must take `wanted`.
    move_scroll: bool,
}

/// Where a window keeps whether its coast is stopped (see [`stop_coast`]).
/// macOS windows share a context: each has its own.
fn coast_key(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("noido coast stopped", ctx.viewport_id()))
}

/// Whether the rest of the window's coast is dropped.
fn coast_stopped(ctx: &egui::Context) -> bool {
    let key = coast_key(ctx);
    ctx.data(|d| d.get_temp(key).unwrap_or(false))
}

/// Whether the system is scrolling on after a flick on the trackpad. macOS
/// does that itself, with wheel events; elsewhere egui glides.
fn coasting(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.scroll_source()) == Some(egui::MouseWheelSource::Momentum)
}

/// Drops the rest of a trackpad's coast, from this frame on: noido moved
/// what is under the pointer, which would drift on in its new place.
pub(crate) fn stop_coast(ctx: &egui::Context) {
    if coasting(ctx) {
        let key = coast_key(ctx);
        ctx.data_mut(|d| d.insert_temp(key, true));
        ctx.input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
    }
}

/// Keeps a stopped coast from scrolling this frame, until a gesture starts
/// or ends or something else scrolls. Called once a frame, first.
fn drop_stopped_coast(ctx: &egui::Context) {
    if !coast_stopped(ctx) {
        return;
    }
    let over = ctx.input(|i| {
        i.events.iter().any(|event| {
            matches!(event, egui::Event::MouseWheel { phase, source, .. }
                if *source != egui::MouseWheelSource::Momentum
                    || *phase != egui::TouchPhase::Move)
        })
    });
    if over {
        let key = coast_key(ctx);
        ctx.data_mut(|d| d.remove::<bool>(key));
    } else {
        ctx.input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
    }
}

/// How much to zoom this frame: egui's, without what a stopped coast adds.
fn zoom_delta(ctx: &egui::Context) -> f32 {
    if !coast_stopped(ctx) {
        return ctx.input(|i| i.zoom_delta());
    }
    ctx.input(|i| {
        let pinches = i.events.iter().filter_map(|event| match event {
            egui::Event::Zoom(factor) => Some(*factor),
            _ => None,
        });
        pinches.product()
    })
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
    /// The pages whose renders have come back, in order, so a test can wait.
    #[cfg(test)]
    renders_received: Vec<usize>,
    /// The page and scale of every render asked for, so a test can count
    /// them without waiting for the render thread.
    #[cfg(test)]
    renders_asked: Vec<(usize, f32)>,
    /// Full renders fading in over their thumbnails.
    fades: Fades,
    keymap: Keymap,
    last_scroll: Option<ScrollState>,
    /// When egui last moved the pages itself (wheel, flick, drag, bar),
    /// in egui's time, rather than noido setting where they are.
    pages_scrolled_at: Option<f64>,
    /// Trackpad distance scrolled towards the next flip, positive downwards.
    flip_distance: f32,
    /// Where the window was, as last seen; `None` until it has one.
    frame: Option<Frame>,
    /// Whether a restored maximized window still has to be maximized on
    /// the first pass it shows.
    maximized_pending: bool,
    /// Where Back and Forward go.
    history: History,
    /// Where each page's characters sit in the document's parts.
    locations: Arc<noido_engine::LocationMap>,
    /// The settings the text was laid out under: the key of its anchors.
    layout_key: Option<String>,
    /// How the document is typeset. Nothing to one that isn't.
    typesetting: Option<Typesetting>,
    /// The page the pagelet came to in a new layout or at the open, and the
    /// text it shows: the page may start before it, and layouts in a row
    /// would walk backwards.
    pagelet_text: Option<(usize, noido_core::Place)>,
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
    /// A hit moved the view since the reader last did, by scrolling or by
    /// a jump: later hits, of this search or a new one, add no history
    /// entry.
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
    /// Search opened the sidebar, so Esc in its field closes it again.
    sidebar_opened_by_search: bool,
    /// The document's text, the search in it, its highlights and notes.
    session: Session,
    /// Where the title bar's parts were drawn last frame, and the search
    /// field also in the sidebar.
    bar: titlebar::Rects,
    /// The search field, if the cursor was in it last frame.
    search_focused: Option<egui::Id>,
    /// Whether the window was fullscreen last frame.
    was_fullscreen: bool,
    /// The page number floating over the pages in fullscreen.
    page_number: PageNumber,
    /// Esc is down, by noido's count; see `fresh_escape`.
    escape_down: bool,
    /// Whether the window was fullscreen when `escape_down` was last
    /// looked at.
    escape_fullscreen: Option<bool>,
    /// Whether the window had the desktop's focus last pass; see
    /// `reread_settings_on_focus`.
    window_focused: bool,
    /// Brings new versions of the document when its file changes.
    watcher: Option<Watcher>,
    /// Another document that was moved here, while this one's notes are saved.
    arriving: Option<Arriving>,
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
    /// [`NoidoApp::refit`] keeps the second where the reader is.
    clamped: Option<(Wanted, ViewState)>,
    /// The settings, with a change on the page still being typed.
    settings: Settings,
    /// Where they come from, and where changes go.
    choices: settings::Choices,
    /// The settings page, while it is open.
    settings_page: Option<settings::Page>,
    typesetting_page: Option<typesetting::Page>,
    /// The last change made on the Typesetting page.
    preset_change: LastChange,
    /// The document's file, for the info page; `None` in tests without one.
    source: Option<info::Source>,
    /// The document info page, while it is open.
    info_page: Option<info::Page>,
    /// Actions asked of the window from outside it (the native menu),
    /// carried out in its next frame.
    queued: Vec<Action>,
    /// The pages' links.
    links: Links,
    /// The text selection and the select tool.
    select: select::State,
    /// The link under the pointer this frame.
    hovered_link: Option<noido_engine::Link>,
    /// The link clicked last frame, followed at the start of the next:
    /// the view takes egui's offset first.
    clicked_link: Option<noido_engine::Link>,
    /// The last primary press came while a menu was open: the click it
    /// ends closes the menu and does nothing on the pages. Taken at the start of
    /// the frame, before any popup is shown: a popup that sees the press
    /// and the release in one frame closes before the pages are drawn.
    press_in_menu: bool,
    /// Whether the last press on the pages landed while they glided: it
    /// stops the glide and clicks nothing.
    press_stopped_glide: bool,
    /// Whether the clicks counting toward a double or triple click began
    /// with one that stopped a glide: that one counts for none.
    clicks_after_glide: bool,
    /// Where the pages stood before anything moved them this frame, and
    /// again once the wheel has: what else moves them stops a trackpad's
    /// coast over them. Not where egui's offset is brought in line: that
    /// follows on the coast's own zoom.
    stood: Option<PagesPlace>,
    /// The note icons drawn this frame, in drawing order, with
    /// their note: what a press on the pages hits first.
    note_icons: Vec<(CardId, Rect)>,
    /// The page of each of `note_icons`, in the same order.
    note_icon_pages: Vec<usize>,
    /// The pages drawn this frame, on screen, and whether each is the left
    /// page of a spread: where notes' cards go round.
    drawn_pages: Vec<(usize, Rect, bool)>,
    /// The scroll content on screen this frame: all that can be scrolled
    /// to, which cards on a page stay within.
    content: Rect,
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
    /// How many times pages were turned or scaled, or fitted again.
    reshaped: usize,
    /// Picks a PDF when asked, in the desktop's own dialog, handing it to
    /// [`NoidoApp::open`] with the window as the dialog's parent and the
    /// open document's directory as the dialog's starting point: the real
    /// dialog never blocks, so the window keeps painting while it is up.
    /// Fakes in tests.
    pick: open::Pick,
    /// Opens another document in a new window; `Arc` so the picker's
    /// thread can call it. Fakes in tests.
    open: open::Open,
    /// Where `open` says that it couldn't.
    unopened: open::Unopened,
    /// That it couldn't, while the window says so.
    notice: Option<Notice>,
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
    /// The question whether to leave changes behind that can't be saved.
    question: Option<Question>,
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
    /// The pages it was last told the reader is waiting for.
    loading: Vec<usize>,
}

/// Another document that was moved to the path of the open one. It is shown
/// once the notes of that are on disk, and it still counts as moved with those;
/// from `until` on the path keeps them, saved or not.
struct Arriving {
    reload: Reload,
    until: f64,
    /// What a second look for it finds, asked for after the save.
    again: Option<Receiver<Option<Moved>>>,
}

impl NoidoApp {
    pub fn new(renderer: Renderer, info: DocumentInfo) -> Self {
        let page_count = info.page_sizes.len();
        let unopened = open::Unopened::default();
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
            #[cfg(test)]
            renders_received: Vec::new(),
            #[cfg(test)]
            renders_asked: Vec::new(),
            fades: Fades::default(),
            keymap: Keymap::native(),
            last_scroll: None,
            pages_scrolled_at: None,
            flip_distance: 0.0,
            frame: None,
            maximized_pending: false,
            history: History::default(),
            locations: info.locations.clone(),
            layout_key: info.layout_key,
            typesetting: None,
            pagelet_text: None,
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
            // Until `with_session`: without anything to read.
            session: Session::new(page_count, info.locations, Arc::new(|| {})),
            bar: titlebar::Rects::default(),
            escape_down: false,
            escape_fullscreen: None,
            search_focused: None,
            was_fullscreen: false,
            page_number: PageNumber::default(),
            window_focused: true,
            watcher: None,
            arriving: None,
            theme_live: None,
            activation: None,
            link_path: None,
            arrival: None,
            named_leaves: false,
            clamped: None,
            settings: Settings::default(),
            choices: settings::Choices::none(),
            settings_page: None,
            typesetting_page: None,
            preset_change: LastChange::default(),
            source: None,
            info_page: None,
            queued: Vec::new(),
            links: Links::new(page_count),
            select: select::State::default(),
            hovered_link: None,
            clicked_link: None,
            press_in_menu: false,
            press_stopped_glide: false,
            clicks_after_glide: false,
            stood: None,
            note_icons: Vec::new(),
            note_icon_pages: Vec::new(),
            drawn_pages: Vec::new(),
            content: Rect::ZERO,
            placing_note: false,
            placing_from: 0,
            last_colour: HighlightColour::Yellow,
            menu_point: None,
            cards: notes::Cards::default(),
            reshaped: 0,
            pick: Box::new(open::pick_document),
            requests: None,
            question: None,
            open: open::in_new_process(unopened.clone()),
            unopened,
            notice: None,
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
        self.arrive_at(target);
        self
    }

    fn arrive_at(&mut self, target: Option<Target>) {
        let remembered = self.session.was_saved();
        self.arrival = target.map(|target| (target, remembered));
    }

    /// Links copied from the window point at `canonical`.
    /// Its links to other files are followed from the folder it is in.
    pub fn with_link_path(mut self, canonical: std::path::PathBuf) -> Self {
        self.links
            .set_folder(canonical.parent().map(Path::to_path_buf));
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

    /// What a failed page says: the file may have gone out from under it.
    fn failure_label(&self) -> &'static str {
        match &self.source {
            Some(source) if !source.bytes.readable() => UNREADABLE_PAGE,
            _ => FAILED_PAGE,
        }
    }

    /// Lays the document out again as `typesetting` comes to say.
    pub fn with_typesetting(mut self, typesetting: Typesetting) -> Self {
        self.typesetting = Some(typesetting);
        self
    }

    /// Whether the document is laid out by a preset: an EPUB or markdown.
    fn is_typeset(&self) -> bool {
        self.layout_key.is_some()
    }

    /// What `Typeset as` offers for the document, if it is typeset.
    fn typeset_as(&self) -> Option<TypesetAs> {
        let typesetting = self.typesetting.as_ref().filter(|_| self.is_typeset())?;
        Some(TypesetAs {
            presets: typesetting.presets(),
            current: typesetting.in_use(),
        })
    }

    /// Typesets the document by the preset `id` from now on.
    pub fn choose_preset(&mut self, id: PresetId) {
        if let Some(typesetting) = &mut self.typesetting {
            typesetting.preset = id;
        }
    }

    /// Has the document laid out again when its preset is another, or has
    /// other values, and shows the new pages when they are ready.
    fn follow_presets(&mut self, ctx: &egui::Context) {
        let (true, Some(typesetting), Some(source)) =
            (self.is_typeset(), &mut self.typesetting, &self.source)
        else {
            return;
        };
        let engine = typesetting.follow(&source.engine, &source.bytes, &self.transforms);
        if let (Some(engine), Some(watcher)) = (engine, &self.watcher) {
            watcher.set_engine(engine);
        }
        if let Some(version) = typesetting.take() {
            self.relaid(version, ctx);
        }
    }

    /// Shows the same contents laid out anew, at the same place. No change
    /// of the document: highlights, Undo and the file's key stay.
    fn relaid(&mut self, version: Version, ctx: &egui::Context) {
        self.note_cards().hold_card(ctx);
        let pagelet = self.pagelet_page().zip(self.pagelet_place());
        let old_sizes = self.view.layout().page_sizes().to_vec();
        self.replace_version(version, Change::LaidOut, |app, page_sizes, old| {
            app.view.reflow(page_sizes, old, &app.locations);
            // A page of the old layout.
            app.clamped = None;
        });
        self.drop_reshaped_images(&old_sizes);
        if let Some((page, text)) = pagelet {
            self.move_pagelet(page, text);
        }
        self.settle_version(ctx);
    }

    /// Drops the images of pages that have another size than in
    /// `old_sizes`: they would be drawn stretched until the new renders are
    /// there.
    fn drop_reshaped_images(&mut self, old_sizes: &[noido_engine::Size]) {
        let sizes = self.view.layout().page_sizes();
        self.textures
            .retain(|&page, _| sizes.get(page) == old_sizes.get(page));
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

    /// Reads and searches the document's text with `session`, which gets the
    /// highlights in [`Self::with_persistence`]: that comes after this.
    pub fn with_session(mut self, session: Session) -> Self {
        debug_assert!(self.session.annotations().items().is_empty());
        self.session = session;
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
            loading: Vec::new(),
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

    /// Takes in the thumbnails made.
    fn update_thumbnails(&mut self, ctx: &egui::Context) {
        let Some(thumbnails) = &mut self.thumbnails else {
            return;
        };
        let page_count = self.view.layout().page_count();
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
        self.session.reader_moved();
        self.searched_away = false;
        // Now, as another move in this frame may lead back.
        self.refit(|_| {});
    }

    /// Puts a link to the page the title bar shows on the clipboard: bare,
    /// or as a Markdown link labelled with the document's name and the page,
    /// or in text that reflows the heading.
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
        // In text that reflows the page is another in another preset: the
        // link has the first character on it too, if it has any.
        let first = self.locations.runs_on(page).next().map(|(_, run)| run);
        let target = match first {
            Some(run) => Target::Text {
                page,
                at: run.start,
            },
            None => Target::Page(page),
        };
        let link = if markdown {
            let heading = first.and_then(|run| self.heading_over(page, run.top));
            noido_core::markdown_link(path, &self.name, &target, heading)
        } else {
            noido_core::place_link(path, &target)
        };
        if let Some(link) = link {
            ctx.copy_text(link);
        }
    }

    /// The title of the outline's last entry at or before `y` on `page`, the
    /// innermost of several there; `None` before the first, and while the
    /// outline of these pages is still to come.
    fn heading_over(&self, page: usize, y: f32) -> Option<&str> {
        let tree = self.links.current_outline()?;
        let entry = tree.current(noido_core::DocPoint { page, x: 0.0, y })?;
        Some(tree.title(entry))
    }

    /// Moves the view with `go`, which is given where the characters are. If
    /// that moved it, returns where the reader was; the screen edge and the
    /// flash marked that place, and go.
    fn moved(&mut self, go: impl FnOnce(&mut View, &LocationMap)) -> Option<Stop> {
        let from = self.view.stop(&self.locations);
        // Whoever calls this was asked for a place by the reader, who then
        // wants that one and not the one a short version took: also when
        // it is the place they are at.
        self.clamped = None;
        let locations = &self.locations;
        if !self.view.moves(|view| go(view, locations)) {
            return None;
        }
        self.page_number.turned();
        self.drop_flashes();
        from
    }

    /// Moves the view with `go`, remembering the place left for Back if it
    /// moved; returns whether it did.
    fn jump(&mut self, go: impl FnOnce(&mut View, &LocationMap)) -> bool {
        let left = self.moved(go);
        if let Some(from) = left {
            self.history.leave(from);
            // The next hit is a jump of its own, from here.
            self.searched_away = false;
        }
        left.is_some()
    }

    /// A [`Self::jump`] to a place the reader asked for: a named place
    /// still being looked up is no longer wanted.
    fn jump_to(&mut self, go: impl FnOnce(&mut View, &LocationMap)) {
        self.links.cancel_named();
        self.jump(go);
    }

    /// Jumps to `page`, clicked in the sidebar or gone to by a button.
    fn jump_to_page(&mut self, page: usize) {
        self.jump_to(|view, _| view.go_to_page(page));
        self.choose_page(page);
        self.session.reader_moved();
    }

    /// Forgets the screen edge and the link flash, showing or to come:
    /// after a jump or a reload they would mark a place left behind.
    fn drop_flashes(&mut self) {
        self.screen_edge = None;
        self.links.stop_flash();
    }

    fn go_back(&mut self) {
        self.step_history(true);
    }

    fn go_forward(&mut self) {
        self.step_history(false);
    }

    /// Goes back or forward to the nearest place that moves the view.
    fn step_history(&mut self, back: bool) {
        let Some(here) = self.view.stop(&self.locations) else {
            return;
        };
        let (view, locations) = (&mut self.view, &self.locations);
        let go = |to: Stop| view.moves(|view| view.go_to_stop(&to, locations));
        let moved = if back {
            self.history.back(here, go)
        } else {
            self.history.forward(here, go)
        };
        if moved {
            self.page_number.turned();
            self.drop_flashes();
            self.reader_moved();
        }
    }

    /// The nearest places Back and Forward would go to, as many each way as
    /// [`HISTORY_KEEP`] keeps.
    fn nearest_history_targets(&self) -> Vec<noido_core::DocPoint> {
        self.history
            .back_stops()
            .take(HISTORY_KEEP)
            .chain(self.history.forward_stops().take(HISTORY_KEEP))
            .filter_map(|stop| stop.point(&self.locations))
            .collect()
    }

    /// Searches the field's text once it has rested, and takes in hits.
    fn update_search(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if let Some(left) = self.search_edited(now) {
            if left <= 0.0 {
                self.search_typed(First::Jump);
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(left));
            }
        }
        if self.session.receive().arrived == Some(Arrived::Jump)
            && let Some(current) = self.session.search().hits().current()
        {
            self.go_to_hit(current);
        }
    }

    /// The highlights are as a step of Undo or Redo has left them.
    fn stepped(&mut self, ctx: &egui::Context) {
        self.select.clear();
        self.settle_cards();
        // What was typed before the step isn't for the field to undo.
        for (id, _) in self.session.annotations().notes() {
            notes::forget_typing(ctx, id.into());
        }
    }

    /// Puts in what was found about where the highlights are, and carries out
    /// the presses of Undo and Redo that waited for that.
    fn update_anchoring(&mut self, ctx: &egui::Context) {
        if self.session.has_found() {
            // What is found may take its icon out of view.
            let held = self.cards.held(&self.session).is_some();
            self.note_cards().hold_card(ctx);
            let before = self.note_cards().held_at();
            if self.session.apply_found().relocated {
                // The selection and the edited highlight are at the old place.
                self.select.clear();
            }
            if !held && self.note_cards().held_at() == before {
                // It is where it was: if it is cut off, the reader has
                // scrolled it there.
                self.cards.held = None;
            }
        }
        // Answered, or nothing is to be asked, or no one answers.
        if !self.session.is_looking()
            && self.session.draft_is_hidden()
            && self.cards.held(&self.session).is_none()
        {
            // Out of view, its card has no icon to be drawn at again: it is
            // as any other note whose text is gone.
            self.cards.commit(&mut self.session);
        }
        while let Some(stepped) = self.session.step_waiting() {
            if let Stepped::Changed(_) = stepped {
                self.stepped(ctx);
            }
        }
    }

    /// Takes in the field's text at time `now`, as
    /// [`Session::edit_query`] does, and returns the seconds until it
    /// is due to be searched. The first letter typed opens the sidebar and
    /// shows the results list, its search still to come; later ones leave
    /// them be. Deciding that here, where the text is
    /// taken in, keeps it right whichever comes first in a frame: a step
    /// or [`Self::update_search`].
    fn search_edited(&mut self, now: f64) -> Option<f64> {
        let was_empty = self.session.search().text().is_empty();
        let was_wanted = self.session.search().wanted();
        let left = self.session.edit_query(&self.search, now);
        // Text deleted before it was searched has no search to clear.
        match (was_wanted, self.session.search().wanted()) {
            (false, true) => self.sidebar.search_started(),
            (true, false) => self.sidebar.search_cleared(),
            _ => {}
        }
        if was_empty && !self.search.is_empty() && !self.sidebar.open {
            self.sidebar.open = true;
            self.sidebar_opened_by_search = true;
        }
        left
    }

    /// Searches the field's text from the current page, `first` saying
    /// where to go, or clears the search if the field is empty.
    fn search_typed(&mut self, first: First) {
        let from = self.current_page().unwrap_or(0);
        self.session.start_search(from, first);
        self.search_query_changed();
    }

    /// A new query was started: its results show. Or the search was
    /// cleared: the tab before them returns.
    fn search_query_changed(&mut self) {
        if self.session.search().searched().is_some() {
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
            self.search_typed(if forward { First::Jump } else { First::Back });
            return;
        }
        if let Some(index) = self.hit_target(forward) {
            self.go_to_hit(index);
        }
    }

    /// The hit next (`forward`) or previous would go to: from the current
    /// hit if the view is still where it put it, or still shows it, else
    /// from the view.
    fn hit_target(&self, forward: bool) -> Option<usize> {
        let hits = self.session.search().hits();
        let current = hits.current().and_then(|index| hits.get(index));
        if current.is_some_and(|hit| self.session.search().at_hit() || self.hit_in_view(hit)) {
            return if forward {
                hits.next()
            } else {
                hits.previous()
            };
        }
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

    /// Whether some of `hit`'s first line is in view.
    fn hit_in_view(&self, hit: &noido_core::Hit) -> bool {
        let layout = self.view.layout();
        let (Some(page), Some(rect)) = (layout.page_rect(hit.page), hit.text.rects.first()) else {
            return false;
        };
        let (left, top) = self.view.offset();
        let (width, height) = self.view.viewport_size();
        let (x, y) = (
            page.x + rect.x * layout.scale(),
            page.y + rect.y * layout.scale(),
        );
        x < left + width
            && left < x + rect.width * layout.scale()
            && y < top + height
            && top < y + rect.height * layout.scale()
    }

    /// Makes hit `index` current and brings it into view.
    fn go_to_hit(&mut self, index: usize) {
        self.session.pick_hit(index);
        let Some(hit) = self.session.search().hits().get(index) else {
            return;
        };
        let (page, rects) = (hit.page, hit.text.rects.clone());
        // A hit already in view moves nothing. A search is one jump, its
        // first hit that moves the view: stepping from hit to hit, or
        // searching again from a hit, adds nothing.
        if let Some(from) = self.moved(|view, _| view.reveal(page, &rects))
            && !std::mem::replace(&mut self.searched_away, true)
        {
            self.history.leave(from);
        }
        self.chosen = None;
        self.session.hit_shown();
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
        self.session.set_text_budget(bytes);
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

    /// Takes over a window that is up already, at the size and place the
    /// reader has given it: it is maximized only if it is `unsettled`, not
    /// having had a frame to do so in. Goes to `target`, if the document
    /// was asked for again while it opened.
    pub(crate) fn take_over(&mut self, target: Option<Target>, unsettled: bool) {
        self.maximized_pending &= unsettled;
        if target.is_some() {
            self.arrive_at(target);
        }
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

    /// Asks the shell, not the window, to quit and to open documents.
    pub fn with_requests(mut self, requests: crate::shell::Requests) -> Self {
        let to_open = requests.clone();
        self.open = Arc::new(move |path, target| {
            to_open.send(crate::shell::Request::Open {
                path: path.to_path_buf(),
                target,
                reply: None,
            });
        });
        self.requests = Some(requests);
        self
    }

    /// Takes the settings as another window or another noido has changed
    /// them, but for a change here that is still being typed.
    fn take_settings(&mut self, ctx: &egui::Context) {
        let Some(settings) = self.choices.take(&self.settings) else {
            return;
        };
        // Shift+N elsewhere: here too, every card shown or none.
        if settings.show_notes != self.settings.show_notes {
            self.note_cards().cards_afresh(ctx);
            self.settle_selection();
        }
        self.settings = settings;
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
    #[allow(
        clippy::disallowed_methods,
        reason = "on the window thread, for a small file of noido's own"
    )]
    fn note_recent(&mut self, path: &Path) {
        let Some(store) = self.session.store() else {
            return;
        };
        if let Err(e) = store.note_recent(path) {
            eprintln!("noido: cannot save the recent files: {e}");
        }
        self.recent = store.recent();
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
        self.choices.hand_over(&self.settings);
        self.save_typed_preset();
        if let Some(state) = self.doc_state() {
            self.session.set_state(state);
            self.session.save();
        }
    }

    /// Saves the document's state now, waits for the write, and tries once
    /// more if it failed: why the state isn't on disk even so. The first
    /// write is waited for as long as it takes, or for `limit`, past which
    /// it is left to go on; the second for [`RETRY_WAIT`].
    #[allow(
        clippy::disallowed_methods,
        reason = "on the window thread: closing waits for the save"
    )]
    pub fn save_or_why(&mut self, limit: Option<Duration>) -> Option<Unsaved> {
        self.save_now();
        let store = self.session.store()?;
        match limit {
            None => store.flush(),
            Some(limit) => {
                if !store.flush_within(limit) {
                    return None;
                }
            }
        }
        // Saves what the first save didn't, and nothing if it landed.
        self.save_again(RETRY_WAIT)
    }

    /// Tries once more to save the document's state, waiting no longer than
    /// `limit`: why it isn't on disk even so.
    pub fn save_again(&mut self, limit: Duration) -> Option<Unsaved> {
        self.save_now();
        self.unsaved_after(limit)
    }

    /// Why the state isn't on disk once the save under way has landed or
    /// failed, or hasn't done either within `limit`.
    #[allow(
        clippy::disallowed_methods,
        reason = "on the window thread: closing waits for the save"
    )]
    pub fn unsaved_after(&self, limit: Duration) -> Option<Unsaved> {
        let NotSaved { why, loses_work } = self.session.wait_saved(limit).err()?;
        Some(Unsaved {
            name: self.name.clone(),
            why: why.to_string(),
            lost: loses_work,
        })
    }

    /// Asks `question` over the window, in place of one asked before.
    pub fn ask(&mut self, question: Question) {
        self.question = Some(question);
    }

    /// Whether the question is open.
    #[cfg(test)]
    pub(crate) fn is_asking(&self) -> bool {
        self.question.is_some()
    }

    /// Takes back the question, as if answered by Cancel.
    pub fn stop_asking(&mut self) {
        self.question = None;
    }

    /// Leaves behind what isn't saved: nothing waits for the disk any more.
    pub fn give_up_saving(&self) {
        if let Some(store) = self.session.store() {
            store.give_up();
        }
    }

    /// Waits until the saves made so far have landed: for a quit.
    #[allow(
        clippy::disallowed_methods,
        reason = "on the window thread: closing waits for the save"
    )]
    pub fn flush_saves(&self) {
        if let Some(store) = self.session.store() {
            store.flush();
        }
    }

    /// Comes forward when `activation` is set.
    pub fn with_activation(mut self, activation: Activation) -> Self {
        self.activation = Some(activation);
        self
    }

    /// Brings the window forward if a later launch asked.
    fn come_forward(&mut self, ctx: &egui::Context) {
        let Some(request) = self.activation.as_ref().and_then(Activation::take) else {
            return;
        };
        come_forward(ctx);
        if let Some(target) = request.target {
            self.arrival = Some((target, true));
        }
    }

    /// Goes where a link asked: to a page or a place in text at once, like a
    /// thumbnail click; to a named place once the links thread has found it.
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
                let page = page.min(last);
                if leave {
                    self.jump_to(|view, _| view.go_to_page(page));
                } else {
                    self.view.go_to_page(page);
                }
                self.choose_page(page);
                self.session.reader_moved();
            }
            Target::Named(name) => {
                self.named_leaves = leave;
                self.links.resolve(name);
            }
            Target::Text { page, at } => {
                let mut shown = None;
                if leave {
                    self.jump_to(|view, locations| {
                        shown = view.go_to_text(page, at, locations);
                    });
                } else {
                    shown = self.view.go_to_text(page, at, &self.locations);
                }
                if let Some(page) = shown {
                    self.choose_page(page);
                    self.session.reader_moved();
                }
            }
        }
    }

    /// Goes to the named place asked for, now that it is known.
    fn arrive_at_named(&mut self, named: Named) {
        match named {
            Named::Found(target) => {
                if self.named_leaves {
                    self.jump_to(|view, _| view.go_to_target(&target));
                } else {
                    self.view.go_to_target(&target);
                }
                let last = self.view.layout().page_count().saturating_sub(1);
                self.choose_page(target.page.min(last));
                self.session.reader_moved();
            }
            Named::Unknown(name) => {
                eprintln!("noido: no place named {name:?} in the document");
            }
            Named::Unreadable(name) => {
                eprintln!("noido: place {name:?} not looked up: the file can't be read right now");
            }
        }
    }

    /// Takes in the newest version of the document the watcher brought, if
    /// any. Called after the view has caught up with egui's scrolling, so
    /// the place it keeps is the current one.
    fn receive_reload(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if let Some(reload) = self.watcher.as_ref().and_then(Watcher::try_recv) {
            // In place of one that still waits, unless the file is back to
            // what is shown.
            let shown = self.session.key().map(DocKey::hex);
            let waiting = self.arriving.take().map(|arriving| arriving.reload);
            let is_back = shown == Some(reload.key.hex());
            let reload = reload.in_place_of(waiting.filter(|_| !is_back));
            let until = now + ARRIVE_WITHIN;
            self.arriving = Some(Arriving {
                reload,
                until,
                again: None,
            });
        }
        let Some(mut arriving) = self.arriving.take() else {
            return;
        };
        if arriving.reload.moved.is_none() || self.session.store().is_none() {
            self.reload(arriving.reload, ctx);
            return;
        }
        let answer = arriving.again.as_ref().map(Receiver::try_recv);
        match answer {
            Some(Err(TryRecvError::Empty)) => {}
            // Nothing was made since it was asked for.
            Some(answer) if !self.has_unsaved_work() => {
                match answer.ok().flatten() {
                    Some(moved) => self.show_moved(arriving.reload, moved, ctx),
                    None => self.reload(arriving.reload, ctx),
                }
                return;
            }
            _ => {
                // While the text that the highlights were made in is at hand.
                self.save_now();
                arriving.again = self.look_again(&arriving.reload, ctx);
                if arriving.again.is_some() {
                    // The save may have landed long ago, with no frame since.
                    arriving.until = now + ARRIVE_WITHIN;
                }
            }
        }
        if now < arriving.until {
            self.arriving = Some(arriving);
            ctx.request_repaint_after(ARRIVE_POLL);
        } else {
            self.reload(arriving.reload, ctx);
        }
    }

    /// Asks again for what is kept for `reload`, on another thread, once the
    /// notes of the open document are on disk.
    fn look_again(
        &mut self,
        reload: &Reload,
        ctx: &egui::Context,
    ) -> Option<Receiver<Option<Moved>>> {
        let key = reload.moved.as_ref()?.key().clone();
        if self.has_unsaved_work() {
            return None;
        }
        let (finder, ctx) = (self.session.store()?.finder(), ctx.clone());
        let (answer, again) = mpsc::channel();
        std::thread::Builder::new()
            .name("noido-moved".into())
            .spawn(move || {
                let _ = answer.send(finder.moved_here(&key));
                ctx.request_repaint();
            })
            .ok()?;
        Some(again)
    }

    /// Whether the document has notes, highlights, pins or page turns that
    /// aren't on disk yet.
    fn has_unsaved_work(&mut self) -> bool {
        let Some(state) = self.doc_state() else {
            return false;
        };
        self.session.set_state(state);
        self.session.loses_work()
    }

    /// Shows `reload`, another document that was moved to the path of this
    /// one, with what is kept for it. What this one had is on disk, and is
    /// kept aside there.
    fn show_moved(&mut self, reload: Reload, moved: Moved, ctx: &egui::Context) {
        let Reload { version, key, .. } = reload;
        self.cards = notes::Cards::default();
        self.close_pagelet();
        self.pending_pagelet = None;
        let (width, height) = self.view.viewport_size();
        self.replace_version(version, Change::Other, |app, page_sizes, _| {
            app.view = View::with_defaults(page_sizes, &app.settings.new_documents);
            app.view.set_viewport_size(width, height);
            app.clamped = None;
        });
        let Some(state) = self.session.restore_moved(moved, key) else {
            return;
        };
        self.restore(&state);
        if let Some(typesetting) = &mut self.typesetting {
            let (kind, presets) = (typesetting.kind, typesetting.presets());
            typesetting.preset = noido_core::preset_of(state.preset, true, kind, &presets);
        }
        self.settle_version(ctx);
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
        // Whole, with the turns past the document's end.
        self.transforms.replace(new.clone());
        if changed.is_empty() {
            return;
        }
        self.reshaped += 1;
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
        self.refit(|view| view.set_page_sizes(&sizes, remap));
        for &page in &changed {
            self.history.map_points(page, |p| remap(page, p));
            // An end waiting for the page's text, or the bar hanging from
            // the page, is a point on the page as it was.
            self.select.remap(page, |p| remap(page, p));
        }
        // So is the point an open menu is about.
        if let Some(p) = &mut self.menu_point
            && changed.contains(&p.page)
        {
            *p = remap(p.page, *p);
        }
        let page_count = self.view.layout().page_count();
        // Every page is asked for anew: a fit's scale may have changed.
        self.tracker = RenderTracker::new(page_count);
        for &page in &changed {
            self.textures.remove(&page);
            if let Some(thumbnails) = &mut self.thumbnails {
                thumbnails.textures.remove(&page);
                thumbnails.thumbnailer.refresh(page);
            }
            self.sidebar_view.page_turned(page, page_count);
        }
        // Only the changed pages' hits moved; the search runs again only
        // for them, and keeps the reader's current hit.
        let from = self.view.centre_page().unwrap_or(0);
        self.session.pages_turned(&changed, from);
        self.links.forget_pages();
        self.reshape_pagelet(|page| changed.contains(&page));
    }

    /// Shows `reload`, a new version of the document, at the same place.
    fn reload(&mut self, reload: Reload, ctx: &egui::Context) {
        self.note_cards().hold_card(ctx);
        let Reload { version, key, .. } = reload;
        // Laid out by another preset than the pages shown, which follow it or
        // have gone before: the place is then the text's, not the page's.
        let other_preset = self.typesetting.is_some()
            && !self.view.waits_to_restore()
            && (self.source.as_ref())
                .is_some_and(|source| !Arc::ptr_eq(&source.engine, &version.engine));
        let page_count = version.info.engine_sizes.len();
        let old_count = self.view.layout().page_count();
        let current = self.view.state();
        let wanted = self.wanted_place();
        let here = current.map(|state| Wanted {
            state,
            shown: (state.centre.page < old_count).then(|| self.transforms.get(state.centre.page)),
        });
        // A version no longer than this one has nothing to go back to: the
        // reader stays where they are, and the place stays remembered.
        let back = wanted.filter(|_| page_count > old_count);
        let remembered = wanted.or(here);
        // A place restored before the window had a size still waits for
        // one: it is restored again from what it was restored from, so
        // the new version makes the same choice the open did.
        let waiting = self.view.waits_to_restore().then(|| {
            self.view
                .anchor(&self.locations, self.layout_key.as_deref())
        });
        // In text that reflows the anchor says where the place went.
        let anchored = matches!(waiting, Some(Some(_)));
        // The pagelet goes with its text where the place does.
        let pagelet = (other_preset || waiting.is_some())
            .then(|| self.pagelet_page().zip(self.pagelet_place()))
            .flatten();
        let old_sizes = self.view.layout().page_sizes().to_vec();
        let (width, height) = self.view.viewport_size();
        self.replace_version(version, Change::Edited(key), |app, page_sizes, old| {
            if other_preset {
                app.view.reflow(page_sizes, old, &app.locations);
                // A page of the other layout.
                app.clamped = None;
                return;
            }
            // With scale to fit, the page may be shown at another scale.
            let state = back
                .or(here)
                .map(|place| place.on(&app.transforms.snapshot(), &app.engine_sizes));
            let mut view = View::new(page_sizes);
            view.set_viewport_size(width, height);
            match (&state, waiting) {
                (Some(state), Some(anchor)) => view.restore_in(
                    state,
                    anchor.as_ref(),
                    app.layout_key.as_deref(),
                    &app.locations,
                ),
                // Clamps to the last page when pages were lost.
                (Some(state), None) => view.restore(state),
                (None, _) => {}
            }
            app.clamped = remembered
                .filter(|_| !anchored)
                .and_then(|wanted| moved_from(wanted, &view));
            app.view = view;
        });
        if other_preset {
            self.drop_reshaped_images(&old_sizes);
        }
        if let Some((page, text)) = pagelet {
            self.move_pagelet(page, text);
        } else {
            // It stays at its page number, whatever text is there now.
            self.pagelet_text = None;
            let sizes = self.view.layout().page_sizes().to_vec();
            self.reshape_pagelet(|page| sizes.get(page) != old_sizes.get(page));
        }
        self.settle_version(ctx);
    }

    /// Takes `version`'s pages and threads for those there are; `place` puts
    /// the view on the new pages, given their sizes and where the
    /// characters were. [`Self::settle_version`] comes after it.
    fn replace_version(
        &mut self,
        version: Version,
        change: Change,
        place: impl FnOnce(&mut Self, Vec<noido_engine::Size>, &noido_engine::LocationMap),
    ) {
        let Version {
            renderer,
            thumbnailer,
            sidebar,
            linker,
            info,
            engine,
            bytes,
        } = version;
        let page_count = info.engine_sizes.len();
        // The shared transforms take the new version's fit now that it is
        // the shown one, and not before.
        // Turns past its end wait there for a longer version.
        let old = self.transforms.snapshot();
        let mut fitted = old.clone();
        fitted.refit(&info.engine_sizes);
        // A page gone is at scale 1 until it is back, and so are the
        // places on it.
        for page in 0..page_count.max(self.engine_sizes.len()) {
            let (from, to) = (old.get(page).scale, fitted.get(page).scale);
            if from != to {
                let by = to / from;
                self.history.map_points(page, |p| noido_core::DocPoint {
                    x: p.x * by,
                    y: p.y * by,
                    ..p
                });
            }
        }
        let page_sizes = info
            .engine_sizes
            .iter()
            .enumerate()
            .map(|(page, &size)| fitted.get(page).size(size))
            .collect();
        self.transforms.replace(fitted);
        self.engine_sizes = info.engine_sizes;
        if *self.locations != *info.locations {
            self.history.forget_centres();
        }
        let old_locations = std::mem::replace(&mut self.locations, info.locations);
        self.layout_key = info.layout_key;
        let old_sizes = self.view.layout().page_sizes().to_vec();
        place(self, page_sizes, &old_locations);
        // Pins past the end stay, out of sight: see `Pins::pages`.
        if self
            .pin_preview
            .as_ref()
            .is_some_and(|preview| preview.page >= page_count)
        {
            self.close_pagelet();
        }
        self.tracker = RenderTracker::new(page_count);
        // Dropping the old renderer drops renders still on their way.
        self.renderer = renderer;
        // The old images stay in the new layout until new renders replace
        // them, so the page doesn't flash white.
        self.textures.retain(|&page, _| page < page_count);
        if let Some(thumbnails) = &mut self.thumbnails {
            thumbnails.thumbnailer = thumbnailer;
            thumbnails.sent = None;
            thumbnails.loading.clear();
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
            .replace(sidebar, &old_sizes, self.view.layout().page_sizes());
        let source = Source {
            engine: engine.clone(),
            bytes: bytes.clone(),
            transforms: self.transforms.clone(),
            page_sizes: self.engine_sizes(),
            locations: self.locations.clone(),
            layout_key: self.layout_key.clone(),
        };
        self.session.replace(source, change);
        self.links.set_linker(linker, page_count);
        if let Some(source) = &mut self.source {
            source.engine = engine;
            source.bytes = bytes;
        }
    }

    /// Drops what meant something on the pages there were, and searches the
    /// new ones.
    fn settle_version(&mut self, ctx: &egui::Context) {
        self.select.clear();
        // What a page's menu was opened on is elsewhere now, or gone: the
        // menu closes.
        self.menu_page = None;
        self.menu_point = None;
        self.sidebar_view.close_menu(ctx);
        let from = self.view.centre_page().unwrap_or(0);
        if self.session.rerun_search(from) {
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
        // An open info page reads the new version.
        if self.info_page.is_some() {
            self.open_info_page(ctx);
        }
    }

    /// Opens the document as the settings of `choices` say a new one opens;
    /// a state restored afterwards by [`Self::with_persistence`] takes over.
    pub fn with_settings(mut self, mut choices: settings::Choices) -> Self {
        let settings = choices.take(&self.settings).unwrap_or_default();
        let layout = self.view.layout();
        let sizes = (0..layout.page_count())
            .filter_map(|page| layout.page_size(page))
            .collect();
        let (width, height) = self.view.viewport_size();
        self.view = View::with_defaults(sizes, &settings.new_documents);
        self.view.set_viewport_size(width, height);
        self.sidebar.open = settings.new_documents.sidebar;
        self.settings = settings;
        self.choices = choices;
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
            self.restore(state);
        }
        #[allow(
            clippy::disallowed_methods,
            reason = "on the worker that loads the document"
        )]
        let frame = restored
            .as_ref()
            .and_then(|state| state.frame)
            .or_else(|| store.last_frame());
        self.frame = frame;
        self.maximized_pending =
            crate::frame::LIVE_MAXIMIZED && frame.is_some_and(|frame| frame.maximized);
        self.session.keep_in(store, slot, restored);
        self
    }

    /// Puts everything back that was saved for the document, but for its
    /// window, and the highlights and notes, which the session has.
    fn restore(&mut self, state: &DocState) {
        // Before the view: its saved place is on the pages as turned.
        let mut saved = state.transforms.clone();
        // The file keeps the turns and the toggle, not the scales.
        let engine_sizes = self.engine_sizes();
        saved.refit(&engine_sizes);
        self.reshape(saved, &engine_sizes);
        self.view.restore_in(
            &state.view,
            state.anchor.as_ref(),
            self.layout_key.as_deref(),
            &self.locations,
        );
        self.sidebar = state.sidebar;
        self.history = state.history.clone();
        self.pins = state.pins.clone();
        self.pagelet = state.pagelet.map(|pagelet| Pagelet {
            page: None,
            ..pagelet
        });
        if let Some(text) = state.pagelet.and_then(|pagelet| pagelet.page) {
            self.pending_pagelet = text.page(&self.locations);
            self.pagelet_text = self.pending_pagelet.map(|page| (page, text));
        }
    }

    /// What is remembered about the document now, but for its highlights and
    /// notes, which the session has; `None` without pages.
    fn doc_state(&self) -> Option<DocState> {
        Some(DocState {
            preset: (self.typesetting.as_ref())
                .filter(|_| self.is_typeset())
                .map(|typesetting| typesetting.preset.clone()),
            frame: self.frame,
            view: self.view.state()?,
            sidebar: self.sidebar,
            history: self.history.clone(),
            annotations: Vec::new(),
            pins: self.pins.clone(),
            pagelet: self.pagelet.map(|pagelet| Pagelet {
                page: self.pagelet_place(),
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
        if self.session.store().is_none() {
            return;
        }
        let Some(state) = self.doc_state() else {
            return;
        };
        self.session.set_state(state);
        let now = ctx.input(|i| i.time);
        if let Some(left) = self.session.save_settled(now) {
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
            self.refit(|view| view.set_viewport_size(last.inner.width(), last.inner.height()));
        }
    }

    /// Where the reader was before a reload to fewer pages moved them, if
    /// they are still where it left them.
    fn wanted_place(&self) -> Option<Wanted> {
        let (wanted, left) = self.clamped?;
        same_place(&stands(&self.view)?, &left).then_some(wanted)
    }

    /// Lays the pages out anew because their room or their shape changed.
    /// A fit gets another scale, and the end of the document may push the
    /// view: that is not the reader moving, so a place remembered over a
    /// short version stays remembered. Everything but the reader's own
    /// moves, zooms and modes goes through here. One of those since the
    /// last call forgets the place; every frame calls this, so coming back
    /// later doesn't bring it back.
    fn refit(&mut self, change: impl FnOnce(&mut View)) {
        let wanted = self.wanted_place();
        change(&mut self.view);
        self.clamped = wanted.and_then(|wanted| moved_from(wanted, &self.view));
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

    /// Whether the settings, document info or Typesetting page is open, or a
    /// dialog: it
    /// covers the document, so the document's highlights must not change
    /// behind it.
    /// Presses (all but Quit and Close window) and the selection's bar wait
    /// for it to close, and Undo, Redo and the delete keys are held back;
    /// view actions still reach the document, from the menu and the title
    /// bar.
    fn page_open(&self) -> bool {
        self.settings_page.is_some()
            || self.info_page.is_some()
            || self.typesetting_page.is_some()
            || self.dialog_open()
    }

    /// Whether the window asks or says something that has to be answered
    /// first: the question, or that a picked document couldn't be opened.
    fn dialog_open(&self) -> bool {
        self.question.is_some() || self.notice.is_some()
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
        drop_stopped_coast(ctx);
        let start = self.stood.take();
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
            if self.typesetting_page.is_some() && !self.dialog_open() {
                self.flip_behind_page(ctx);
            }
            return;
        }
        let (wheel, pointer, repeated) = ctx.input(|i| {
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
            (wheel_steps(i), i.pointer.hover_pos(), repeated)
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
            if delete && let Some(id) = self.select.editing {
                self.session.remove(id);
                self.settle_cards();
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
        if over_pages && start.is_some_and(|start| start != pages_place(&self.view)) {
            stop_coast(ctx);
        }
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
            self.wheel_flips(wheel);
        }
        let zoom = zoom_delta(ctx);
        if zoom != 1.0 {
            self.reader_moved();
            let anchor = self.last_scroll.and_then(|last| {
                pointer
                    .filter(|p| last.inner.contains(*p))
                    .map(|p| (p.x - last.inner.min.x, p.y - last.inner.min.y))
            });
            self.view.zoom_by(zoom, anchor);
        }
        self.stood = over_pages.then(|| pages_place(&self.view));
    }

    fn wheel_flips(&mut self, steps: Vec<WheelStep>) {
        let spread = self.view.current_spread();
        for step in steps {
            self.wheel_flip(step);
        }
        if self.view.current_spread() != spread {
            self.page_number.turned();
            self.reader_moved();
        }
    }

    /// Flips the pages behind the Typesetting page, which leaves no other
    /// input to them.
    fn flip_behind_page(&mut self, ctx: &egui::Context) {
        let (steps, pointer) = ctx.input(|i| (wheel_steps(i), i.pointer.hover_pos()));
        let over_pages = pointer.is_some_and(|at| {
            self.last_scroll.is_some_and(|last| last.inner.contains(at))
                && ctx
                    .layer_id_at(at)
                    .is_none_or(|layer| layer.order < egui::Order::Foreground)
        });
        if over_pages {
            self.wheel_flips(steps);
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
        let typeset_as = self.typeset_as();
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
            counter: self.session.search().counter(),
            counter_means: self.session.search().counter_means(),
            recent: &self.recent,
            typeset_as: typeset_as.as_ref(),
            inert: self.typesetting_page.is_some(),
        };
        let focus = std::mem::take(&mut self.search_focus_requested);
        let output = titlebar::panel(ui, |ui| titlebar::show(ui, &bar, &mut self.search, focus));
        self.bar = output.rects;
        self.search_field_used(ui.ctx(), output.search);
        if let Some(path) = output.recent {
            self.note_recent(&path);
            (self.open)(&path, None);
        }
        if let Some(preset) = output.preset {
            self.choose_preset(preset);
        }
        let ctx = ui.ctx().clone();
        for action in output.actions {
            self.apply(&ctx, parent, action);
        }
    }

    /// Acts on what the reader did in the search field, wherever it is
    /// drawn.
    fn search_field_used(&mut self, ctx: &egui::Context, output: search_field::Output) {
        self.search_focused = output.focused;
        if let Some(forward) = output.step {
            self.step_hit(forward, ctx.input(|i| i.time));
        }
        if output.cancelled {
            if self.search.is_empty() {
                if std::mem::take(&mut self.sidebar_opened_by_search) {
                    self.sidebar.open = false;
                }
            } else {
                // The first Esc clears the search; the field keeps focus.
                self.search.clear();
                self.session.clear_search();
                self.sidebar.search_cleared();
                self.search_focus_requested = true;
            }
        }
        // Opening the settings page takes the cursor out of the field; that
        // is not moving on.
        if output.left && !self.page_open() {
            // The reader moved on; the sidebar is theirs now.
            self.sidebar_opened_by_search = false;
        }
    }

    /// Carries out `action`, from a key or the menu. `parent` is the
    /// window, for dialogs that ask for it.
    fn apply(&mut self, ctx: &egui::Context, parent: Option<&eframe::Frame>, action: Action) {
        // From the native menu too, whose keys come past the question.
        if self.dialog_open() && !matches!(action, Action::Quit | Action::CloseWindow) {
            return;
        }
        // The native menu's shortcuts, again.
        if self.typesetting_page.is_some()
            && !matches!(
                action,
                Action::Quit
                    | Action::CloseWindow
                    | Action::ToggleFullScreen
                    | Action::OpenDocument
                    | Action::ClearRecent
                    | Action::OpenSettings
                    | Action::EditPresets
            )
        {
            return;
        }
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
                // In fullscreen there is no bar: the field is the sidebar's.
                if !self.sidebar.open && ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
                    self.sidebar.open = true;
                    self.sidebar_opened_by_search = true;
                }
                self.search_focus_requested = true;
            }
            Action::ToggleSelectTool => self.select.tool = !self.select.tool,
            // Behind the settings or info page, where it can't be seen.
            Action::Undo | Action::Redo if self.page_open() => {}
            Action::Undo | Action::Redo => {
                if let Some(id) = notes::draft_card(&self.session) {
                    // Its field would go on as a note begun after the press.
                    let field = notes::field_id(id);
                    ctx.memory_mut(|m| m.surrender_focus(field));
                }
                self.cards.commit(&mut self.session);
                let stepped = if action == Action::Undo {
                    self.session.undo()
                } else {
                    self.session.redo()
                };
                if let Stepped::Changed(_) = stepped {
                    self.stepped(ctx);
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
                    if let Some(store) = self.session.store()
                        && let Err(e) = store.clear_recent()
                    {
                        eprintln!("noido: cannot clear the recent files: {e}");
                    }
                    #[allow(
                        clippy::disallowed_methods,
                        reason = "on the window thread, for one file and only when asked for"
                    )]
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
                // path is known; otherwise the desktop's default. On macOS
                // always the default, where the panel was last, as ⌘O from
                // the menu bar: they are one command there.
                let directory = self
                    .link_path
                    .as_deref()
                    .filter(|_| !cfg!(target_os = "macos"))
                    .and_then(std::path::Path::parent)
                    .map(std::path::Path::to_path_buf);
                // The dialog answers on its own thread, long after this
                // frame: the window may have to say that it can't open it.
                let (open, ctx, window) = (self.open.clone(), ctx.clone(), ctx.viewport_id());
                let on_picked = Arc::new(move |path: &Path| {
                    open(path, None);
                    ctx.request_repaint_of(window);
                });
                (self.pick)(parent, directory, on_picked);
            }
            Action::EditPresets => {
                // Opened again (from the macOS menu), it closes.
                if self.close_typesetting_page() || self.dialog_open() {
                    return;
                }
                let Some(typesetting) = &self.typesetting else {
                    return;
                };
                let preset = if self.is_typeset() {
                    typesetting.in_use()
                } else {
                    PresetId::pocketbook()
                };
                if self.settings_page.is_some() {
                    self.apply(ctx, parent, Action::OpenSettings);
                }
                self.info_page = None;
                self.placing_note = false;
                // So Esc closes the page, not the search behind it.
                ctx.memory_mut(|m| m.stop_text_input());
                self.preset_change.page_opens();
                self.typesetting_page = Some(typesetting::Page::open(preset));
            }
            Action::OpenSettings => {
                // With the page already open (Cmd+, from the macOS menu),
                // it closes as Esc closes it: a change still being typed
                // is saved, and kept for this run if that fails.
                if self.settings_page.take().is_some() {
                    self.choices.page_closes(&self.settings);
                    // As the page's own close: the reader has moved on.
                    self.sidebar_opened_by_search = false;
                    return;
                }
                self.close_typesetting_page();
                self.info_page = None;
                // The page is up at once. What another noido has saved since
                // comes a moment later, and so does the word that the file
                // is a newer noido's.
                self.choices.page_opens();
                // So Esc closes the page, not the search behind it.
                ctx.memory_mut(|m| m.stop_text_input());
                self.settings_page = Some(settings::Page::default());
            }
            // Jumps, like a thumbnail click: Back returns to where the reader
            // was; a press that moves nothing leaves no entry.
            Action::FirstPage | Action::LastPage => {
                if self.jump(|view, _| view.apply(action)) {
                    self.reader_moved();
                }
            }
            Action::ToggleNotes => self.toggle_notes(ctx),
            Action::AddNote => {
                // Behind a settings or info page there are no pages to
                // place it on.
                if !self.page_open() {
                    self.placing_note = true;
                    self.placing_from = ctx.cumulative_pass_nr();
                }
            }
            // Mod+I waits behind an open page, but the macOS menu's Cmd+I
            // comes past it, repeating while held.
            Action::ShowDocumentInfo if self.page_open() => {}
            Action::ShowDocumentInfo => {
                if self.source.is_some() {
                    // So Esc closes the page, not the search behind it.
                    ctx.memory_mut(|m| m.stop_text_input());
                    self.open_info_page(ctx);
                    // The counts are what the reader came for; the walk
                    // starts here rather than at open.
                    self.session.count();
                }
            }
            _ => {
                let place = |view: &View| (view.offset(), view.current_spread(), view.scale());
                let before = place(&self.view);
                self.view.apply(action);
                let fits = matches!(action, Action::FitPage | Action::FitWidth);
                if fits && self.view.scale() != before.2 {
                    // Fitted already, but to another page.
                    self.reshaped += 1;
                }
                // A press that moves nothing leaves the last line fading.
                if matches!(action, Action::ScrollScreenUp | Action::ScrollScreenDown)
                    && let Some(edge) = self.view.take_screen_edge()
                {
                    self.screen_edge = Some((edge, None));
                }
                // An arrow at an edge moves nothing; the place stays.
                if place(&self.view) != before {
                    // Arrows scroll, but turn pages that fit the window.
                    let turns = match action {
                        Action::ScrollScreenUp | Action::ScrollScreenDown => true,
                        Action::ScrollUp
                        | Action::ScrollDown
                        | Action::ScrollLeft
                        | Action::ScrollRight => self.view.current_spread() != before.1,
                        _ => false,
                    };
                    if turns {
                        self.page_number.turned();
                    }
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
            #[cfg(test)]
            self.renders_received.push(rendered.page);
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
                // A page already shown stays up; it isn't asked for again
                // until the file is reloaded.
                Err(noido_engine::EngineError::Unreadable)
                    if self.textures.contains_key(&rendered.page) => {}
                Err(e) => {
                    eprintln!("noido: page {}: {e}", rendered.page + 1);
                    // Not an image of an earlier version in its place.
                    self.textures.remove(&rendered.page);
                    self.tracker.mark_failed(rendered.page, rendered.scale);
                }
            }
        }
    }

    /// The pages in the part of the scroll content that `viewport` shows.
    /// `outer` is the room for them and the solid scroll bars, each `bar`
    /// thick.
    fn pages(&mut self, ui: &mut egui::Ui, viewport: Rect, outer: Vec2, bar: Option<f32>) {
        // The pages next and previous would go to, rendered ahead so a far
        // hit is sharp at once, and so is the one left behind.
        let hit_pages: Vec<usize> = [true, false]
            .into_iter()
            .filter_map(|forward| self.hit_target(forward))
            .filter_map(|index| self.session.search().hits().get(index).map(|hit| hit.page))
            .collect();
        self.hovered_link = None;
        if self.typesetting_page.is_some() {
            // Behind the Typesetting page the document only scrolls. It is
            // what a preset is judged by, so it isn't dimmed.
            ui.visuals_mut().disabled_alpha = 1.0;
            ui.disable();
        }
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
                .is_some_and(|i| i != CardId::New);
            if response.clicked() && on_note {
                self.placing_note = false;
            } else if response.clicked() {
                let at = response.interact_pointer_pos().and_then(|pos| {
                    let p = layout.doc_point(pos.x - content.min.x, pos.y - content.min.y)?;
                    self.session.note_place_at(p).ok().flatten()
                });
                if let Some(at) = at {
                    // Inline: `layout` holds the view.
                    self.placing_note = false;
                    self.select.clear();
                    self.cards.write_new(at, &mut self.session);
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
        let mut preset = None;
        if let Some(page) = self.menu_page {
            let typeset_as = self.typeset_as();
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
                        .is_some_and(|p| matches!(self.session.note_place_at(p), Ok(Some(_)))),
                ),
                typeset_as: typeset_as.as_ref(),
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
                Some(Some(crate::rotation_menu::Choice::Preset(id))) => preset = Some(id),
                Some(Some(crate::rotation_menu::Choice::AddNoteHere)) => {
                    if let Some(at) =
                        (self.menu_point).and_then(|p| self.session.note_place_at(p).ok().flatten())
                    {
                        // Inline: `layout` holds the view.
                        self.placing_note = false;
                        self.select.clear();
                        self.cards.write_new(at, &mut self.session);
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

        let RenderPlan {
            visible,
            keep,
            renders,
        } = render_plan::plan(
            &self.view,
            &Situation {
                shown: (viewport.min.y, viewport.max.y),
                outer: (outer.x, outer.y),
                bar,
                pixels_per_point: ui.ctx().pixels_per_point(),
                max_side: render_side_limit(ui.ctx().input(|i| i.max_texture_side)),
                focus: self.focus,
                direction: self.direction,
                hits: hit_pages,
                history: self.nearest_history_targets(),
                pagelet: (self.pin_preview.as_ref())
                    .map(|preview| (preview.page, preview.page_rect.width())),
                budget: self.texture_budget,
                cost_per_megapixel: self.render_cost_per_megapixel(),
                frame_ms: ui
                    .ctx()
                    .input(|i| i.predicted_dt.max(DEFAULT_FRAME_SECONDS))
                    * 1000.0,
            },
        );
        // Set before requesting: the render thread skips pages outside this
        // set, and the tracker forgets them below, so none stays pending.
        self.renderer.set_keep(keep.clone());
        // Pages requested earlier, while scrolling past, wait behind these.
        let order = renders.iter().map(|&(page, _)| page).collect();
        self.renderer.set_priority(order);
        if self.view.scale() > 0.0 {
            for (page, scale) in renders {
                for (page, scale) in self.tracker.wanted(page..page + 1, |_| scale) {
                    #[cfg(test)]
                    self.renders_asked.push((page, scale));
                    self.renderer.request(RenderRequest { page, scale });
                }
            }
        }
        self.tracker.forget_outside(keep.clone());
        if let Some(thumbnails) = &mut self.thumbnails {
            let loading: Vec<usize> = visible
                .clone()
                .chain(self.pin_preview.as_ref().map(|preview| preview.page))
                .filter(|&page| self.tracker.loading(page))
                .collect();
            if thumbnails.loading != loading {
                thumbnails.thumbnailer.set_loading(loading.clone());
                thumbnails.loading = loading;
            }
            // After the pages waited for, so that none slips in before them.
            if let Some(page) = self.browse.or(self.focus)
                && thumbnails.sent != Some(page)
            {
                thumbnails.sent = Some(page);
                thumbnails.thumbnailer.set_focus(page, self.direction);
                let keep = window_keep(layout.page_count(), page, THUMBNAIL_BUDGET);
                thumbnails.textures.retain(|page, _| keep.contains(page));
            }
        }
        // Also images kept from an earlier version, which the tracker never knew.
        self.textures.retain(|&page, _| keep.contains(page));

        for page in visible.clone() {
            self.links.want(page);
            self.session.want_text(page);
        }
        // The pages of the highlight being edited: its ends, and a copy
        // across them, wait for their text.
        let editing = self
            .select
            .editing
            .and_then(|id| self.session.annotations().get(id))
            .map(|highlight| highlight.pages(&self.locations));
        for page in editing.clone().into_iter().flatten() {
            self.session.want_text(page);
        }
        // A highlight made of the selection has its quote at once if the
        // pages beside its ends are at hand.
        let carets = self.select.selection.and_then(|s| s.carets());
        let beside = carets.map_or([None; 2], |(start, end)| {
            [start.page.checked_sub(1), Some(end.page + 1)]
        });
        for page in beside.into_iter().flatten() {
            self.session.want_text(page);
        }
        // An end of the selection waiting for its page's text: a drag let go
        // past the pages' edge can leave it on a page out of view.
        if let Some(selection) = self.select.selection {
            for spot in [selection.anchor, selection.focus] {
                if let noido_core::Spot::Waiting(p) = spot {
                    self.session.want_text(p.page);
                }
            }
        }
        // The pages the reader can reach keep their text; what was wanted
        // longest ago goes when the budget is over, and the text thread
        // forgets it too. What is needed whole stays: a copy's pages, a
        // highlight being edited, a selection's ends and the pages beside
        // them, which each frame would ask for again.
        let selection = self.select.selection;
        let copying = self.select.copy_pending.and_then(|s| s.pages());
        let needed = |page: usize| {
            let ends = selection.is_some_and(|s| {
                [s.anchor, s.focus].iter().any(|spot| match *spot {
                    Spot::At(caret) => caret.page == page,
                    Spot::Waiting(p) => p.page == page,
                })
            });
            ends || beside.contains(&Some(page))
                || copying.as_ref().is_some_and(|pages| pages.contains(&page))
                || editing.as_ref().is_some_and(|pages| pages.contains(&page))
        };
        self.session.trim_texts(visible.clone(), needed);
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
            texts: self.session.texts(),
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
            .update(&shown, ui, self.session.annotations(), on_link, glide);
        self.select.place(&shown);
        if let Some((id, start, end)) = self.select.take_resized() {
            self.session.resize(id, start, end);
        }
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
        let hits = self.session.search().hits();
        let paper = self.paper_tint(ui.ctx());
        let dark = ui.visuals().dark_mode;
        let now = ui.input(|i| i.time);
        let mut fading = false;
        self.note_icons.clear();
        self.note_icon_pages.clear();
        self.drawn_pages.clear();
        self.content = Rect::from_min_size(
            content.min,
            vec2(layout.content_width(), layout.content_height()),
        );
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
                paint_failure(painter, rect, stand_in, self.failure_label(), ui.visuals());
            }
            // The document's highlights, under the selection and the
            // matches. The one being edited follows the selection, so a
            // handle resizes it on screen; while an end of the selection
            // waits for its page's text, it shows the range it has.
            let marks = self.session.marks_on(page).unwrap_or_default();
            for (colour, areas) in self.highlight_areas(page, &marks) {
                let fill = select::highlight_fill(colour, dark);
                paint_areas(painter, rect.min, layout.scale(), &areas, fill);
            }
            // Notes' icons, over the highlights they belong to. That of a note
            // being written for the first time is last, on top of the others.
            let first_note = drafted.as_ref().and_then(|(id, _)| id.note());
            let (last, others): (Vec<_>, Vec<_>) =
                (marks.iter()).partition(|mark| Some(mark.id) == first_note);
            let others = others.into_iter().chain(last);
            let mut icons: Vec<_> = others
                .filter_map(|mark| Some((CardId::Note(mark.id), mark.colour, mark.icon?)))
                .collect();
            if let Some((CardId::New, spot)) = &drafted
                && let Ok(Some(at)) = self.session.new_note_on(page)
            {
                icons.push((CardId::New, spot.colour, at));
            }
            for (id, colour, at) in icons {
                let anchor = Rect::from_min_size(
                    rect.min + vec2(at.x, at.y) * layout.scale(),
                    vec2(0.0, at.height * layout.scale()),
                );
                let icon = notes::icon_rect(anchor);
                let colour = colour.map_or(ui.visuals().window_fill, select::swatch_colour);
                let ink = ui.visuals().text_color();
                let alpha = if self.cards.lit == Some(id) {
                    1.0
                } else {
                    notes::ICON_ALPHA
                };
                notes::paint_icon(painter, icon, colour, ink, alpha);
                self.note_icons.push((id, icon));
                self.note_icon_pages.push(page);
            }
            // The selection, under the matches; a highlight being edited
            // already shows it in its own colour.
            if self.select.editing.is_none()
                && let Some((a, b)) = self.select.selection.and_then(|s| s.carets())
                && let Ok(areas) = self.session.areas_between(a, b, page)
            {
                let fill = ui
                    .visuals()
                    .selection
                    .bg_fill
                    .gamma_multiply(SELECTION_OPACITY);
                paint_areas(painter, rect.min, layout.scale(), &areas, fill);
            }
            // Matches over the page, the current one stronger.
            let current = hits.current_on(page);
            let warning = ui.visuals().warn_fg_color;
            for (i, hit) in hits.on_page(page).iter().enumerate() {
                let fill = if current == Some(i) {
                    search::current_fill(warning)
                } else {
                    search::highlight_fill(warning)
                };
                paint_areas(painter, rect.min, layout.scale(), &hit.text.rects, fill);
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
            match &link.target {
                noido_engine::LinkTarget::Web(uri) => {
                    crate::theme::hover_text_at_pointer(response, crate::links::shown(uri));
                }
                noido_engine::LinkTarget::File { file, place } => {
                    let shown = crate::links::shown_file(file, place.as_ref());
                    crate::theme::hover_text_at_pointer(response, shown);
                }
                noido_engine::LinkTarget::Internal(_) | noido_engine::LinkTarget::Step(_) => {}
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
        if let Some(preset) = preset {
            self.choose_preset(preset);
            ui.ctx().request_repaint();
        }
    }

    /// The note whose icon is at `pos`, as last drawn; the newest of
    /// several.
    fn note_at(&self, pos: egui::Pos2) -> Option<CardId> {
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
                pressed_at(i),
                i.modifiers.shift,
            )
        });
        let Some(origin) = origin.filter(|_| pressed) else {
            return;
        };
        // Hovered as of last frame: the scroll bars and the sidebar's edge
        // lie over the pages' rect. A menu that a tap closes is no longer
        // open here.
        let on_pages = self.select.pages_hovered
            && self
                .last_scroll
                .is_some_and(|last| last.inner.contains(origin))
            && !self.press_in_menu
            && !egui::Popup::is_any_open(ctx)
            && !self.select.bar_rect.is_some_and(|bar| bar.contains(origin));
        // A press on a note's icon is the note's, not the text's; one on
        // a card is the card's.
        let note = self.note_at(origin).filter(|_| on_pages);
        self.cards.pressed = note;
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
        let texts = self.session.texts();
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
                    for page in pages {
                        self.session.want_text(page);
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
            .and_then(|id| self.session.annotations().get(id));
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
                            let name = select::colour_name(colour);
                            let chosen = selected.is_some_and(|h| h.colour == Some(colour));
                            response.widget_info(|| {
                                WidgetInfo::selected(egui::Role::RadioButton, true, chosen, name)
                            });
                            // Above the bar, not just above the swatch: the
                            // swatch sits centred in the bar's taller row, so
                            // the tooltip lifts by the frame's padding and the
                            // row's slack, and by the bar's own gap.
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
                            if chosen {
                                let ring = Stroke::new(1.0, ui.visuals().text_color());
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
            if let Some(id) = self.select.editing {
                self.session.set_colour(id, colour);
            } else {
                self.select.editing = self.highlight_selection(colour);
            }
        }
        if note {
            // The note of the highlight being edited, or of one made of the
            // selection in the colour last picked: the bar gives way to
            // its card.
            let id = match self.select.editing {
                Some(id) => Some(id),
                None => self.highlight_selection(self.last_colour),
            };
            if let Some(id) = id {
                self.select.clear();
                if self.cards.write(id, &mut self.session) {
                    self.cards.focus = Some(CardId::Note(id));
                }
            }
        }
        if delete && let Some(id) = self.select.editing {
            self.session.remove(id);
            self.settle_cards();
        }
    }

    /// Makes the selection a highlight in `colour`; its id, or `None` with
    /// nothing selected.
    fn highlight_selection(&mut self, colour: HighlightColour) -> Option<AnnotationId> {
        let (start, end) = self.select.selection.and_then(|s| s.carets())?;
        self.session.add_highlight(start, end, colour)
    }

    /// The highlights to draw on `page`, which has these `marks`. The one being
    /// edited is where the selection is.
    fn highlight_areas(
        &self,
        page: usize,
        marks: &[Mark],
    ) -> Vec<(HighlightColour, Vec<noido_text::Rect>)> {
        let selected = self.select.selection.and_then(|s| s.carets());
        let edited = self.select.editing.zip(selected).and_then(|(id, (a, b))| {
            let colour = self.session.annotations().get(id)?.colour?;
            let areas = self.session.areas_between(a, b, page).ok()?;
            Some((id, colour, areas))
        });
        let others = marks.iter().filter_map(|mark| {
            let is_edited = edited.as_ref().is_some_and(|(id, ..)| *id == mark.id);
            (!is_edited).then_some((mark.id, mark.colour?, mark.areas.clone()))
        });
        let mut all: Vec<_> = others.collect();
        if let Some(edited) = edited {
            // In its place among the others, also on a page that it isn't on
            // without the selection.
            let ids = self.session.annotations().ids();
            let place = |id| ids.iter().position(|&i| i == id);
            let at = all.partition_point(|(id, ..)| place(*id) < place(edited.0));
            all.insert(at, edited);
        }
        let drawn = all.into_iter().map(|(_, colour, areas)| (colour, areas));
        drawn.collect()
    }

    /// The note being written that has no icon of its own yet: a new
    /// note's, or a highlight's first; keyed as its card is.
    fn drafted(&self) -> Option<(CardId, Annotation)> {
        let draft = self.session.draft()?;
        match draft.target {
            DraftTarget::Note(id) => self
                .session
                .annotations()
                .get(id)
                .filter(|a| a.note.is_none() && !a.orphaned)
                .map(|a| (CardId::Note(id), a.clone())),
            DraftTarget::NewSpot(_) => {
                let spot = draft.spot().filter(|spot| !spot.orphaned)?;
                let colour = draft.colour;
                Some((CardId::New, Annotation { colour, ..spot }))
            }
        }
    }

    /// Shift+N: every card shown, or none. Either way the cards open by
    /// hand and hidden one by one start afresh. Remembered in the settings.
    fn toggle_notes(&mut self, ctx: &egui::Context) {
        self.note_cards().cards_afresh(ctx);
        self.settle_selection();
        let before = self.settings;
        self.settings.show_notes = !before.show_notes;
        self.choices.change(before, self.settings);
    }

    /// What the note cards work on, for one call.
    fn note_cards(&mut self) -> NoteCards<'_> {
        NoteCards {
            page_open: self.page_open(),
            show_notes: self.settings.show_notes,
            cards: &mut self.cards,
            session: &mut self.session,
            note_icons: &mut self.note_icons,
            note_icon_pages: &mut self.note_icon_pages,
            drawn_pages: &self.drawn_pages,
            content: self.content,
            view: &self.view,
            reshaped: self.reshaped,
            last_scroll: self.last_scroll,
            locations: &self.locations,
        }
    }

    /// Has the window forget the notes and highlights that are gone.
    fn settle_cards(&mut self) {
        self.note_cards().settle_cards();
        self.settle_selection();
    }

    /// Lets go of the selection if its highlight is gone.
    fn settle_selection(&mut self) {
        if (self.select.editing).is_some_and(|id| !self.session.annotations().has(id)) {
            self.select.clear();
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

    /// Follows `link`, as [`NoidoApp::follow_target`] does.
    fn follow(&mut self, ctx: &egui::Context, link: noido_engine::Link) {
        self.follow_target(ctx, link.target);
    }

    /// Goes to `target` if it is in the document, flashing a place, or opens
    /// it if it is a web or mail address, or in noido if it is another file:
    /// for a link and an outline entry.
    fn follow_target(&mut self, ctx: &egui::Context, target: noido_engine::LinkTarget) {
        match target {
            noido_engine::LinkTarget::Internal(target) => {
                self.jump_to(|view, _| view.go_to_target(&target));
                let last = self.view.layout().page_count().saturating_sub(1);
                self.choose_page(target.page.min(last));
                self.session.reader_moved();
                self.links.start_flash(target);
            }
            noido_engine::LinkTarget::Web(uri) => {
                if let Some(uri) = crate::links::opened(&uri) {
                    ctx.open_url(egui::OpenUrl::new_tab(uri));
                }
            }
            noido_engine::LinkTarget::Step(step) => {
                let from = self.current_page();
                if let Some(page) = from.and_then(|from| self.view.page_after_step(step, from)) {
                    self.jump_to_page(page);
                }
            }
            noido_engine::LinkTarget::File { file, place } => {
                if let Some(path) = self.links.opened_file(&file) {
                    (self.open)(&path, place);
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
            close_focused: false,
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

    /// The page the pagelet shows, or will once the window does.
    fn pagelet_page(&self) -> Option<usize> {
        let shown = self.pin_preview.as_ref().map(|preview| preview.page);
        self.pending_pagelet.or(shown)
    }

    /// The text the pagelet shows, or will: what it follows into another
    /// layout, and what is saved.
    fn pagelet_place(&self) -> Option<noido_core::Place> {
        let page = self.pagelet_page()?;
        let held = self.pagelet_text.filter(|&(of, _)| of == page);
        Some(held.map_or_else(
            || noido_core::Place::of_page(page, &self.locations),
            |(_, text)| text,
        ))
    }

    /// Has the pagelet, on `page` until now, go with its `text` in a new
    /// layout, at its place and width. It stays on the page of that number
    /// where the text is gone.
    fn move_pagelet(&mut self, page: usize, text: noido_core::Place) {
        self.close_pagelet();
        let now = text.page(&self.locations);
        self.pending_pagelet = now.or(Some(page));
        self.pagelet_text = now.map(|page| (page, text));
    }

    /// Opens the pagelet again in its page's new shape, at its place and
    /// width, if `changed` says that the page has one.
    fn reshape_pagelet(&mut self, changed: impl Fn(usize) -> bool) {
        let shown = self.pin_preview.as_ref().map(|preview| preview.page);
        if let Some(page) = shown.filter(|&page| changed(page)) {
            self.close_pagelet();
            self.pending_pagelet = Some(page);
        }
    }

    /// Closes the pagelet, remembering where it was for the next one.
    fn close_pagelet(&mut self) {
        // The next one is at a text of its own.
        self.pagelet_text = None;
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
        // where the pins are read, and while its close chip has focus, whose
        // ring is hard to see on a faded page; half over the rest of the
        // pages.
        let pointer = ctx.input(|i| i.pointer.hover_pos());
        let in_sidebar = self.sidebar.open
            && pointer.is_some_and(|at| {
                let view = self
                    .last_scroll
                    .map_or_else(|| ctx.content_rect(), |last| last.inner);
                at.x < view.min.x && at.y >= view.min.y
            });
        let target = if preview.resizing
            || preview.close_focused
            || pointer.is_some_and(|at| rect.contains(at))
            || in_sidebar
        {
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
        let mut close_focused = false;
        // The page's size is the panel's: a drag keeps its aspect.
        let aspect = size.width / size.height;
        let min = (PAGELET_MIN.x - 2.0 * PAGELET_PADDING)
            .max((PAGELET_MIN.y - 2.0 * PAGELET_PADDING) * aspect);
        let bounds = self.pagelet_area(ctx);
        let inert = self.typesetting_page.is_some();
        let window = egui::Window::new("Preview")
            // The title is only heard: the id stays the one it had as
            // "pagelet", which egui hashes as an `Option`.
            .id(egui::Id::unique(Some("pagelet")))
            .title_bar(false)
            .resizable(false)
            .movable(!inert)
            .interactable(!inert)
            .current_pos(rect.min)
            .default_size(rect.size())
            .constrain_to(bounds)
            .frame(frame)
            .show(ctx, |ui| {
                if inert {
                    ui.visuals_mut().disabled_alpha = 1.0;
                    ui.disable();
                }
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
                    paint_failure(
                        &painter,
                        page_rect,
                        stand_in.is_some(),
                        self.failure_label(),
                        ui.visuals(),
                    );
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
                response
                    .widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, "Close preview"));
                close = response.clicked();
                if response.hovered() {
                    ui.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                paint_close(ui, chip, response.hovered(), opacity);
                close_focused = response.has_focus();
                if close_focused {
                    // Never dimmed, also while the pagelet eases to opaque.
                    let palette = theme.palette(ui.ctx().theme());
                    ui.painter().rect_stroke(
                        chip,
                        PAGELET_CLOSE / 4.0,
                        palette.focus_ring,
                        egui::StrokeKind::Inside,
                    );
                }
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
            if preview.close_focused != close_focused {
                preview.close_focused = close_focused;
                // The fade starts with the next frame.
                ctx.request_repaint();
            }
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
        self.take_settings(ctx);
    }

    /// Has the settings read again when the window gains the desktop's
    /// focus: off macOS each document is its own process, and another
    /// window may have saved a change since. Once per gain, not every
    /// pass. A file that can't be read leaves the settings as they are,
    /// without a word: it is said when the settings page opens.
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
        if gained {
            self.choices.feed().look_again();
        }
    }

    /// Lets go of the search field and the menus when the window enters or
    /// leaves fullscreen, which macOS does without noido's action: the
    /// field moves between the bar and the sidebar, and the menu goes with
    /// the bar. Left behind, either would keep the next Esc for itself.
    fn fullscreen_changed(&mut self, ctx: &egui::Context) {
        let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if fullscreen == std::mem::replace(&mut self.was_fullscreen, fullscreen) {
            return;
        }
        egui::Popup::close_all(ctx);
        if let Some(field) = self.search_focused.take() {
            ctx.memory_mut(|m| m.surrender_focus(field));
            self.select.widget_focused = false;
        }
        // As when the reader leaves the field: the sidebar is theirs now,
        // unless an open page is what took them out of it.
        if !self.page_open() {
            self.sidebar_opened_by_search = false;
        }
    }

    /// One frame of the viewer. The steps come in this order because the
    /// pages may move until [`Self::place`] has laid them out, and not after:
    /// this frame would draw them where they no longer are.
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, parent: Option<&eframe::Frame>) {
        let ctx = ui.ctx().clone();
        let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        self.window(&ctx);
        self.take_in(&ctx);
        self.act(&ctx, parent);
        self.around_pages(ui, parent, fullscreen);
        let placed = self.place(ui, fullscreen);
        let at = placed.at;
        self.draw(ui, placed, fullscreen);
        self.on_top(&ctx, parent);
        debug_assert!(
            at == pages_place(&self.view),
            "the pages moved after they were laid out"
        );
    }

    /// Takes in what became of the window: its size, fullscreen, the theme,
    /// and whether a press closes a menu.
    fn window(&mut self, ctx: &egui::Context) {
        self.fullscreen_changed(ctx);
        // Before any popup is shown, while last frame's menus still count
        // as open: one that sees a tap closes in the same frame.
        if ctx.input(|i| i.pointer.primary_pressed()) {
            self.press_in_menu = egui::Popup::is_any_open(ctx);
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
            && live.poll(ctx)
        {
            ctx.request_repaint();
        }
    }

    /// Takes in what came since the last frame: page images, egui's
    /// scrolling, another version of the file, answers from threads, and the
    /// view mode and page rotations chosen during that frame.
    fn take_in(&mut self, ctx: &egui::Context) {
        self.receive_renders(ctx);
        let lowres = self.thumbnails.as_ref().map(|t| &t.textures);
        self.sidebar_view.receive(ctx, lowres, &self.transforms);
        self.sync_from_egui();
        self.stood = Some(pages_place(&self.view));
        if let Some(mode) = self.pending_view_mode.take() {
            self.choose_view_mode(mode);
        }
        for (page, rotation) in std::mem::take(&mut self.pending_rotations) {
            self.turn_page(page, rotation);
        }
        self.receive_reload(ctx);
        self.follow_presets(ctx);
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
    }

    /// Does what the reader asked for by keys, menu actions and links.
    fn act(&mut self, ctx: &egui::Context, parent: Option<&eframe::Frame>) {
        self.handle_input(ctx, parent);
        for action in std::mem::take(&mut self.queued) {
            self.apply(ctx, parent, action);
        }
        self.start_screen_edge(ctx);
        if let Some(link) = self.clicked_link.take() {
            self.follow(ctx, link);
        }
        // A link from the pagelet waits a frame too, so the jump meets
        // egui's scroll offset rather than being undone by it.
        if let Some(target) = self.clicked_target.take() {
            self.follow_target(ctx, target);
        }
        self.update_focus();
        self.update_thumbnails(ctx);
    }

    /// Shows the title bar and the sidebar, and brings the search up to date
    /// between them. Also starts drags on the pages. Jumps from the sidebar,
    /// and a selection dragged to the edge, move the pages at once.
    fn around_pages(
        &mut self,
        ui: &mut egui::Ui,
        parent: Option<&eframe::Frame>,
        fullscreen: bool,
    ) {
        let ctx = ui.ctx().clone();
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
        // Fullscreen is the pages and nothing else: the bar goes, and the
        // sidebar has the search field. No rect of it may answer in its
        // place.
        if fullscreen {
            self.bar = titlebar::Rects::default();
            self.search_focused = None;
        } else {
            self.title_bar(ui, parent);
        }
        // And the pages get the window's whole area: the margins around
        // them, the desk's and the pages' own, go.
        let margin = if fullscreen { 0.0 } else { noido_core::MARGIN };
        self.refit(|view| view.set_margin(margin));
        self.update_search(&ctx);
        self.update_anchoring(&ctx);
        if let Some(mut pending) = self.select.copy_pending {
            // Placed like the selection, so an end placed when its page's
            // text came doesn't count as a change.
            let texts = self.session.texts();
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
            let search = fullscreen.then(|| sidebar::SearchRow {
                text: &mut self.search,
                focus: std::mem::take(&mut self.search_focus_requested),
                counter: self.session.search().counter(),
                counter_means: self.session.search().counter_means(),
            });
            let mut input = sidebar::Input {
                search,
                layout: self.view.layout(),
                lowres: self.thumbnails.as_ref().map(|t| &t.textures),
                current,
                highlighted,
                paper,
                results: self.session.search().wanted().then(|| sidebar::Results {
                    hits: self.session.search().hits(),
                    generation: self.session.search().generation(),
                    status: self
                        .session
                        .search()
                        .status(self.view.layout().page_count()),
                    numbers: &self.links.numbers,
                }),
                // Within a quarter second: wheel steps and a flick's last
                // frames come further apart than every frame.
                scrolling: self
                    .pages_scrolled_at
                    .is_some_and(|at| ctx.input(|i| i.time) - at < 0.25),
                session: &self.session,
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
                inert: self.typesetting_page.is_some(),
            };
            let output = self.sidebar_view.show(ui, &mut self.sidebar, &mut input);
            for page in output.wanted_texts {
                self.session.want_text(page);
            }
            if let Some(search) = output.search {
                self.bar.search = search.rect;
                // The search was brought up to date before the sidebar was
                // drawn: the next frame takes this in. egui runs one after
                // every frame with input.
                self.search_field_used(&ctx, search);
            }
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
                self.jump_to_page(page);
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
    }

    /// Lays the pages out for the room that is left. Nothing may move them
    /// after this until the next frame.
    fn place(&mut self, ui: &mut egui::Ui, fullscreen: bool) -> Placed {
        let ctx = ui.ctx().clone();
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
        } else if fullscreen {
            // The pages have the whole window; the desk keeps nothing.
            frame = frame.inner_margin(0);
        }
        if (self.stood.take()).is_some_and(|stood| stood != pages_place(&self.view)) {
            stop_coast(ui.ctx());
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
            self.refit(|view| view.set_viewport_size(width, height));
            self.settle_shrink(&ctx);
        }

        let (x, y) = self.view.offset();
        let wanted = vec2(x, y);
        let move_scroll = self
            .last_scroll
            .is_some_and(|last| (last.offset - wanted).abs().max_elem() > OFFSET_EPSILON);

        Placed {
            at: pages_place(&self.view),
            frame,
            area,
            bar,
            solid,
            wanted,
            move_scroll,
        }
    }

    /// Draws the pages and their scroll bars.
    fn draw(&mut self, ui: &mut egui::Ui, placed: Placed, fullscreen: bool) {
        let Placed {
            at: _,
            frame,
            area,
            bar,
            solid,
            wanted,
            move_scroll,
        } = placed;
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
            let panning = !other_button
                && self.typesetting_page.is_none()
                && self.select.drag.is_none_or(|d| d.kind == DragKind::Pan);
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
            let (pressed_at, primary) = ui.input(|i| (pressed_at(i), i.pointer.primary_pressed()));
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
            let grab_free = self.typesetting_page.is_none()
                && ui.ctx().output(|o| o.cursor_icon) == egui::CursorIcon::Default;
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
                let shown = scroll_area.show_viewport(ui, |ui, viewport| {
                    self.pages(ui, viewport, area.size(), bar)
                });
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
                outer: area,
                offset: output.state.clamped_offset(),
            });
            let count = self.view.layout().page_count();
            let numbers = &self.links.numbers;
            self.page_number.show(
                ui,
                output.inner_rect,
                fullscreen,
                self.view.centre_page(),
                |page| numbers.title_bar(page, count),
            );
        });
    }

    /// Shows what is over the pages, and saves what has changed.
    fn on_top(&mut self, ctx: &egui::Context, parent: Option<&eframe::Frame>) {
        self.pagelet(ctx);
        self.selection_bar(ctx, parent);
        self.note_cards().show(ctx);
        self.settle_selection();
        if !cfg!(target_os = "macos") {
            frame::border(ctx);
        }
        self.settings_page(ctx);
        self.info_page(ctx);
        self.typesetting_page(ctx);
        if let Some(why) = self.choices.failed_since() {
            self.notice = Some(Notice::new(why));
        }
        if let Some(typesetting) = &self.typesetting
            && let Some(why) = self.preset_change.failed_since(typesetting.feed())
        {
            self.notice = Some(Notice::new(unsaved_presets(why)));
        }
        // Last, so they are over the pages.
        let why = {
            let mut unopened = self.unopened.lock().unwrap_or_else(|e| e.into_inner());
            unopened.take()
        };
        if let Some(why) = why {
            self.notice = Some(Notice::new(why));
        }
        if self.notice.as_mut().is_some_and(|n| n.show(ctx)) {
            self.notice = None;
        }
        if self.question.as_mut().is_some_and(|q| q.show(ctx)) {
            self.question = None;
        }
        self.persist(ctx);
        self.select.widget_focused = ctx.memory(|m| m.focused().is_some());
    }

    fn open_info_page(&mut self, ctx: &egui::Context) {
        let settings = self.state_path();
        let source = self.source.as_ref();
        self.info_page = source.map(|source| info::Page::open(source, settings, ctx));
    }

    /// The file the document's state is saved in. Finding it lists a
    /// directory: not for every frame.
    #[allow(
        clippy::disallowed_methods,
        reason = "on the window thread, for a look in noido's own folder"
    )]
    fn state_path(&self) -> Option<PathBuf> {
        let session = &self.session;
        Some(session.store()?.state_path(session.slot()?))
    }

    /// Shows the document info page while it is open.
    fn info_page(&mut self, ctx: &egui::Context) {
        let (Some(page), Some(source)) = (&mut self.info_page, &self.source) else {
            return;
        };
        // The layout's own pages, rather than a copy of them per frame: a
        // long document's sizes are tens of kilobytes a frame.
        let layout = self.view.layout();
        let counts = self.session.counts();
        let Some(asked) = info::show(page, ctx, source, layout.page_sizes(), counts) else {
            return;
        };
        if asked == info::Asked::Close {
            self.info_page = None;
            return;
        }
        // Another window may have renamed the file since the page opened.
        let settings = self.state_path();
        if let Some(path) = &settings {
            match asked {
                info::Asked::Close => {}
                info::Asked::CopyPath => ctx.copy_text(path.display().to_string()),
                info::Asked::ShowFolder => (self.show_folder)(path),
            }
        }
        if let Some(page) = &mut self.info_page {
            page.settings = settings;
        }
        // The page is drawn, with the path as it was.
        ctx.request_repaint();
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
        page.follow(&mut self.choices);
        let before = self.settings;
        let output = settings::show(page, ctx, &mut self.settings, current);
        if output.changed {
            self.choices.typed(before);
        }
        if !output.editing || output.replace {
            self.choices.hand_over(&self.settings);
        }
        if output.replace {
            self.choices.feed().replace_file();
        }
        if output.close {
            self.choices.page_closes(&self.settings);
            self.settings_page = None;
            // Set from current view has read the flag; the reader has moved on.
            self.sidebar_opened_by_search = false;
        }
    }

    /// Shows the Typesetting page while it is open, and makes the changes
    /// asked for there.
    fn typesetting_page(&mut self, ctx: &egui::Context) {
        let typeset = self.is_typeset();
        let (Some(page), Some(typesetting)) = (&mut self.typesetting_page, &mut self.typesetting)
        else {
            return;
        };
        let presets = typesetting.presets();
        let feed = typesetting.feed();
        // What the page says of the changes made so far.
        let trouble = feed.trouble();
        page.error = self.preset_change.page_says(feed).map(unsaved_presets);
        let document = typeset.then(|| {
            let in_use = typesetting.in_use();
            typesetting::Document {
                chosen: in_use == typesetting.preset,
                in_use,
            }
        });
        let output = typesetting::show(page, ctx, &presets, document.as_ref(), trouble.as_deref());
        for change in output.changes {
            self.preset_change.made(feed.change(change));
            ctx.request_repaint();
        }
        if output.replace_file {
            feed.replace_file();
        }
        if let Some(preset) = output.use_for_document {
            typesetting.preset = preset;
            ctx.request_repaint();
        }
        if output.close {
            self.preset_change.page_closes(typesetting.feed());
            self.typesetting_page = None;
        }
    }

    /// Closes the Typesetting page, saving what is still being typed there;
    /// whether it was open.
    fn close_typesetting_page(&mut self) -> bool {
        self.save_typed_preset();
        let was_open = self.typesetting_page.take().is_some();
        if was_open && let Some(typesetting) = &self.typesetting {
            self.preset_change.page_closes(typesetting.feed());
        }
        was_open
    }

    /// Has what is still being typed on the Typesetting page saved, if
    /// anything is.
    fn save_typed_preset(&mut self) {
        if let (Some(page), Some(typesetting)) = (&self.typesetting_page, &self.typesetting)
            && let Some(change) = page.pending(&typesetting.presets())
        {
            let number = typesetting.feed().change(change);
            self.preset_change.made(number);
        }
    }
}

fn unsaved_presets(why: impl std::fmt::Display) -> String {
    format!("Couldn't save presets: {why}")
}

/// A place to go back to once a longer version has its page again.
#[derive(Clone, Copy)]
struct Wanted {
    state: ViewState,
    /// How the page was shown then, which the centre is a point on; `None`
    /// for a page the document didn't have. The page may be shown at
    /// another scale by the time it is back, and nothing can be worked out
    /// while it is gone: its size is gone too.
    shown: Option<noido_core::PageTransform>,
}

impl Wanted {
    /// The place in a version whose pages are shown as `transforms` say
    /// and have these `engine_sizes`.
    fn on(
        self,
        transforms: &noido_core::PageTransforms,
        engine_sizes: &[noido_engine::Size],
    ) -> ViewState {
        let mut state = self.state;
        let centre = &mut state.centre;
        if let (Some(shown), Some(&size)) = (self.shown, engine_sizes.get(centre.page)) {
            let point = noido_core::PageTransform::remap(
                noido_engine::Point {
                    x: centre.x,
                    y: centre.y,
                },
                shown,
                transforms.get(centre.page),
                size,
            );
            (centre.x, centre.y) = (point.x, point.y);
        }
        state
    }
}

/// Where `view` stands. One that waits for the window's size reports the
/// place it was given; this is the one it has in the document as it is.
fn stands(view: &View) -> Option<ViewState> {
    let state = view.state()?;
    let centre = view.place()?;
    Some(ViewState { centre, ..state })
}

/// `wanted` and where `view` stands instead, to remember for the next
/// reload; `None` when the page is the wanted one after all. Before the
/// view has a size that can't be told yet.
fn moved_from(wanted: Wanted, view: &View) -> Option<(Wanted, ViewState)> {
    let left = stands(view)?;
    let moved = left.centre.page != wanted.state.centre.page;
    (moved || view.waits_to_restore()).then_some((wanted, left))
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

/// The wheel's and the trackpad's steps this frame.
fn wheel_steps(input: &egui::InputState) -> Vec<WheelStep> {
    let steps = input.events.iter().filter_map(|event| match event {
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
    });
    steps.collect()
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

/// Brings the window whose pass this is forward. On Wayland, where an app
/// can't raise itself, the request for attention is what shows (on GNOME,
/// a "noido is ready" notice).
pub(crate) fn come_forward(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
        egui::UserAttentionType::Informational,
    ));
}

/// The keys pressed this frame, each with whether it is a repeat.
pub(crate) fn key_presses(ctx: &egui::Context) -> Vec<(KeyPress, bool)> {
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

#[cfg(test)]
pub(crate) mod tests;
