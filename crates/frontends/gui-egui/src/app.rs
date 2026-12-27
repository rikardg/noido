use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui::scroll_area::{DragScroll, ScrollSource};
use eframe::egui::{self, Color32, Rect, ScrollArea, Sense, Stroke, Vec2, WidgetInfo, pos2, vec2};
use noido_core::note_layout::Margins;
use noido_core::{
    Action, Annotation, Annotations, Defaults, Direction, DragKind, HighlightColour, History, Keep,
    Key, KeyPress, Keymap, LocationMap, OFFSET_EPSILON, PageRect, PageTextState, Pins, PresetId,
    RenderTracker, SidebarState, Spot, Stop, THUMBNAIL_BUDGET, Target, View, ViewMode, ViewState,
    drag_kind, fit_page, page_point, render_bytes, render_scale, render_side_limit, window_keep,
    window_order,
};
use noido_render::{DocumentInfo, RenderRequest, Renderer, TextSearcher, Thumbnailer};
use noido_settings::Settings;
use noido_state::{DocState, Frame, Moved, Pagelet, Slot, Store};

use crate::failure::Notice;
use crate::feed::LastChange;
use crate::frame;
use crate::image::{FAILED_PAGE, Fades, PageImage, UNREADABLE_PAGE, paint_failure, paint_page};
use crate::info;
use crate::instance::Activation;
use crate::leave::{Question, Unsaved};
use crate::links::{FLASH_SECONDS, Links, Named};
use crate::notes;
use crate::open;
use crate::page_number::PageNumber;
use crate::relayout::Typesetting;
use crate::search::{self, Search};
use crate::search_field;
use crate::select;
use crate::settings;
use crate::shrink::{self, Shrink};
use crate::sidebar::{self, SidebarView};
use crate::texts::Texts;
use crate::titlebar::{self, TypesetAs};
use crate::typesetting;
use crate::watch::{Reload, Version, Watcher};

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

/// Seconds the view must stay unchanged before its state is saved.
const SAVE_DELAY: f64 = 2.0;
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
struct ScrollState {
    /// The scroll area's id.
    id: egui::Id,
    /// The visible area, in screen coordinates.
    inner: Rect,
    /// The visible area with the room that solid bars take from it.
    outer: Rect,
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

/// Asking the text thread to find the highlights again, and what is
/// owed from it.
#[derive(Default)]
struct Anchoring {
    /// The list last sent; an answer to any other is out of date.
    sent: Option<Vec<Annotation>>,
    /// Whether the request under way lets moved highlights be searched for in
    /// the document.
    relocate: bool,
    /// Whether it is also for a step of Undo or Redo.
    step: bool,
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
    /// How the document is typeset. Nothing to one that isn't.
    typesetting: Option<Typesetting>,
    /// The page the pagelet came to in a new layout or at the open, and the
    /// text it shows: the page may start before it, and layouts in a row
    /// would walk backwards.
    pagelet_text: Option<(usize, noido_core::Place)>,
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
    /// The text thread, and the current query's hits.
    search_state: Search,
    /// The text thread's work on finding the highlights again.
    anchoring: Anchoring,
    /// Whether Undo or Redo may bring back highlights with their places in
    /// contents that the document no longer has.
    old_steps: bool,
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
    /// The note icons drawn this frame, in drawing order, with the index
    /// of their note: what a press on the pages hits first.
    note_icons: Vec<(usize, Rect)>,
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

/// Saves the state of the open document.
struct Persistence {
    store: Store,
    slot: Slot,
    saved: Option<DocState>,
    /// A state not saved yet, and the time it was first seen.
    changed: Option<(DocState, f64)>,
    /// Whether a failed save was already reported.
    warned: bool,
    /// Why the state couldn't even be written out for the store, until it
    /// can.
    unqueued: Option<String>,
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
                self.unqueued = None;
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
                self.unqueued = Some(e.to_string());
                false
            }
        }
    }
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
            persistence: None,
            frame: None,
            maximized_pending: false,
            history: History::default(),
            locations: info.locations,
            layout_key: info.layout_key,
            typesetting: None,
            pagelet_text: None,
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
            old_steps: false,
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
            texts: Texts::new(page_count),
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
        let remembered = self.persistence.as_ref().is_some_and(|p| p.saved.is_some());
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
        self.hold_card(ctx);
        let pagelet = self.pagelet_page().zip(self.pagelet_place());
        let old_sizes = self.view.layout().page_sizes().to_vec();
        let asked = std::mem::take(&mut self.anchoring);
        self.replace_version(version, |app, page_sizes, old| {
            app.view.reflow(page_sizes, old, &app.locations);
            // A page of the old layout.
            app.clamped = None;
        });
        self.drop_reshaped_images(&old_sizes);
        if let Some((page, text)) = pagelet {
            self.move_pagelet(page, text);
        }
        // What was asked of the old pages' text thread went with it.
        self.anchor(asked.relocate);
        self.anchoring.step = asked.step;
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
        self.search_state.reader_moved();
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
        self.search_state.reader_moved();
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
    /// state and the text thread are in place. Only in a file that was edited
    /// since they were last looked for may they have moved.
    fn anchor_opened(&mut self) {
        if let Some(persistence) = &self.persistence {
            // Any other is not to have all of its text read.
            let edited = persistence.slot.edited();
            // One that is deleted before the answer comes back unmoved.
            self.old_steps = edited;
            // Only if one of these can be read now is there more to find.
            let unread = persistence.slot.unread_pages().to_vec();
            self.anchor_with(edited, unread);
        }
    }

    /// Undoes a change of the highlights and notes, or redoes one if not
    /// `back`.
    fn step_changes(&mut self, back: bool) {
        let list = &mut self.annotations;
        // In text that reflows an edit of the file hides highlights and
        // keeps the steps: those on them wouldn't be seen.
        let stepped = match (back, self.locations.reflows()) {
            (true, false) => list.undo(),
            (true, true) => list.undo_shown(),
            (false, false) => list.redo(),
            (false, true) => list.redo_shown(),
        };
        if stepped {
            self.stepped();
        }
    }

    /// The highlights are as a step of Undo or Redo has left them.
    fn stepped(&mut self) {
        self.select.clear();
        self.cards.reset();
        self.anchor_stepped();
        if !self.may_hide() {
            self.annotations.settle();
        }
    }

    /// Whether highlights are being looked for in text that reflows, and may
    /// be hidden once the answer is there. Until then it isn't known which
    /// step of Undo and Redo is the next that the reader can see.
    fn may_hide(&self) -> bool {
        self.locations.reflows()
            && self.anchoring.sent.is_some()
            && self.anchoring.relocate
            && !self.search_state.is_gone()
    }

    /// Asks for anchoring after a step of Undo or Redo. A list from before
    /// the document changed has not been looked for in the text it has now:
    /// it is.
    fn anchor_stepped(&mut self) {
        if self.old_steps
            && let Some(persistence) = &mut self.persistence
        {
            persistence.slot.set_unanchored();
        }
        self.anchor(self.old_steps);
        self.anchoring.step = true;
    }

    /// Asks the text thread to find the highlights again, those that moved
    /// only with `relocate`. A request still under way is replaced, and a
    /// walk only skipped if neither needs it.
    fn anchor(&mut self, relocate: bool) {
        self.anchor_with(relocate, Vec::new());
    }

    /// [`anchor`](Self::anchor), where the pages `unread` could not be read
    /// when all of the highlights were last looked for in this very text.
    fn anchor_with(&mut self, relocate: bool, unread: Vec<usize>) {
        if self.to_anchor().is_empty() {
            // Nothing to find: those made from here on are in this text.
            if let Some(persistence) = &mut self.persistence {
                persistence.slot.set_anchored();
            }
            return;
        }
        self.quote_at_hand();
        let pending = self.anchoring.sent.is_some();
        let relocate = relocate || (pending && self.anchoring.relocate);
        let step = pending && self.anchoring.step;
        let items = self.to_anchor();
        // In text that reflows a quote is only compared with the text at its
        // place. Without one there is nothing to compare, and nothing to ask
        // where none is to be taken either.
        let asks = |h: &Annotation| match h.quote {
            Some(_) => relocate,
            None => !h.old_place,
        };
        if self.locations.reflows() && !items.iter().any(asks) {
            return;
        }
        let sent = if unread.is_empty() {
            self.search_state.anchor(items.clone(), relocate)
        } else {
            self.search_state.anchor_after_unread(items.clone(), unread)
        };
        if sent {
            self.anchoring = Anchoring {
                sent: Some(items),
                relocate,
                step,
            };
        }
    }

    /// Gives the highlights without a quote one from the pages' text, where
    /// the window has it: they are found by it should the document change
    /// before the text thread gets to them.
    fn quote_at_hand(&mut self) {
        let page_count = self.view.layout().page_count();
        let (texts, locations) = (&self.texts, &self.locations);
        let mut new_spot = self.cards.draft.as_ref().and_then(notes::Draft::spot);
        let known = |page| match texts.get(page) {
            PageTextState::Known(text) => Some(text),
            PageTextState::Unknown => None,
        };
        let quote = |highlight: &Annotation| {
            if locations.reflows() {
                let quote = noido_core::quote_in_flow(highlight, locations, page_count, known);
                return quote.ok().flatten();
            }
            let pages = highlight.window(page_count)?;
            let first = *pages.start();
            let pages: Option<Vec<_>> = pages.map(known).collect();
            highlight.quote_in(&noido_text::Joined::new(first, &pages?))
        };
        self.annotations.fill_quotes(quote);
        if let Some(spot) = &mut new_spot
            && spot.quote.is_none()
            && !spot.old_place
        {
            spot.quote = quote(spot);
        }
        if let (Some(draft), Some(spot)) = (&mut self.cards.draft, new_spot) {
            draft.found(spot);
        }
    }

    /// What is looked for in the text: the annotations, and after them the
    /// new note being written, which isn't one yet.
    fn to_anchor(&self) -> Vec<Annotation> {
        let new_spot = self.cards.draft.as_ref().and_then(notes::Draft::spot);
        let items = self.annotations.items().iter().cloned();
        items.chain(new_spot).collect()
    }

    /// Has `change` made to what is known of the new note being written, if
    /// one is.
    fn with_new_spot(&mut self, change: impl FnOnce(&mut Annotation)) {
        if let Some(draft) = &mut self.cards.draft
            && let Some(mut spot) = draft.spot()
        {
            change(&mut spot);
            draft.found(spot);
        }
    }

    /// Asks for anchoring after a highlight was resized, and takes in the
    /// answers.
    fn update_anchoring(&mut self, ctx: &egui::Context) {
        if self.select.take_resized() {
            self.anchor(false);
        }
        for (asked, answer) in self.search_state.take_anchored() {
            if self.anchoring.sent.as_ref() != Some(&asked) {
                // A newer answer is coming.
                continue;
            }
            // What is found may take its icon out of view.
            let held = self.cards.held().is_some();
            self.hold_card(ctx);
            let before = self.held_at();
            let Anchoring { relocate, step, .. } = std::mem::take(&mut self.anchoring);
            if asked == self.to_anchor() {
                let mut items = answer.items;
                self.with_new_spot(|spot| {
                    if let Some(found) = items.pop() {
                        *spot = found;
                    }
                });
                // The other lists stay after a step: the next one has its
                // list looked for as this one was. And they do in text that
                // reflows, where highlights are hidden but not moved.
                let moved = answer.relocated && !self.locations.reflows();
                self.annotations.anchored(items, moved && !step);
                if answer.relocated {
                    // The selection and the edited highlight are at the old place.
                    self.select.clear();
                }
                if relocate {
                    // A list from after this is one of these, or was made
                    // in the text there is. That goes for pages that could
                    // not be read too: this text thread doesn't try them
                    // again, and the entry says which they are.
                    self.old_steps = self.annotations.has_steps();
                }
                if let Some(persistence) = &mut self.persistence
                    && relocate
                    // With some still to be looked for the document counts as
                    // edited, for each opening until they are found.
                    && !answer.unsettled
                    && persistence.slot.set_searched(answer.unread)
                {
                    // Saved also if none moved, or each opening would look
                    // for them again.
                    persistence.saved = None;
                }
                if relocate && self.annotations.brought_hidden() {
                    // Not to lose what is being written on a card.
                    self.cards.commit(&mut self.annotations);
                    if self.annotations.pass_hidden() {
                        self.stepped();
                    }
                }
            } else {
                // Changed in a way that sent nothing, a colour or a removal.
                self.anchor(relocate);
                self.anchoring.step = step;
            }
            if !held && self.held_at() == before {
                // It is where it was: if it is cut off, the reader has
                // scrolled it there.
                self.cards.held = None;
            }
        }
        if self.may_hide() {
            return;
        }
        // Answered, or nothing is to be asked, or no one answers.
        self.annotations.settle();
        if self.anchoring.sent.is_none() && self.draft_is_hidden() && self.cards.held().is_none() {
            // Out of view, its card has no icon to be drawn at again: it is
            // as any other note whose text is gone.
            self.cards.commit(&mut self.annotations);
        }
        if self.cards.draft.is_some() {
            // A note begun after the presses, also with nothing typed yet:
            // a step would close its card under the cursor.
            self.annotations.forget_waiting();
        }
        while !self.may_hide()
            && let Some(back) = self.annotations.release()
        {
            self.step_changes(back);
        }
    }

    /// Whether the note being written is on text that is no longer there.
    fn draft_is_hidden(&self) -> bool {
        let Some(draft) = &self.cards.draft else {
            return false;
        };
        match draft.target {
            notes::DraftTarget::Note(index) => {
                self.annotations.get(index).is_some_and(|a| a.orphaned)
            }
            notes::DraftTarget::NewSpot(_) => draft.spot().is_some_and(|spot| spot.orphaned),
        }
    }

    /// Takes in the field's text at time `now`, as
    /// [`search::Search::edited`] does, and returns the seconds until it
    /// is due to be searched. The first letter typed opens the sidebar and
    /// shows the results list, its search still to come; later ones leave
    /// them be. Deciding that here, where the text is
    /// taken in, keeps it right whichever comes first in a frame: a step
    /// or [`Self::update_search`].
    fn search_edited(&mut self, now: f64) -> Option<f64> {
        let was_empty = self.search_state.text().is_empty();
        let was_wanted = self.search_state.wanted();
        let left = self.search_state.edited(&self.search, now);
        // Text deleted before it was searched has no search to clear.
        match (was_wanted, self.search_state.wanted()) {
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
    /// hit if the view is still where it put it, or still shows it, else
    /// from the view.
    fn hit_target(&self, forward: bool) -> Option<usize> {
        let hits = &self.search_state.hits;
        let current = hits.current().and_then(|index| hits.get(index));
        if current.is_some_and(|hit| self.search_state.at_hit || self.hit_in_view(hit)) {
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
        self.search_state.hit_picked();
        self.search_state.hits.set_current(Some(index));
        let Some(hit) = self.search_state.hits.get(index) else {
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
            self.cards_afresh(ctx);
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
    fn note_recent(&mut self, path: &Path) {
        let Some(persistence) = &self.persistence else {
            return;
        };
        if let Err(e) = persistence.store.note_recent(path) {
            eprintln!("noido: cannot save the recent files: {e}");
        }
        self.recent = persistence.store.recent();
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

    /// Saves the document's state now, waits for the write, and tries once
    /// more if it failed: why the state isn't on disk even so. The first
    /// write is waited for as long as it takes, or for `limit`, past which
    /// it is left to go on; the second for [`RETRY_WAIT`].
    pub fn save_or_why(&mut self, limit: Option<Duration>) -> Option<Unsaved> {
        self.save_now();
        let persistence = self.persistence.as_ref()?;
        match limit {
            None => persistence.store.flush(),
            Some(limit) => {
                if !persistence.store.flush_within(limit) {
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
    pub fn unsaved_after(&self, limit: Duration) -> Option<Unsaved> {
        let Persistence {
            store,
            slot,
            unqueued,
            ..
        } = self.persistence.as_ref()?;
        let landed = store.flush_within(limit) || !store.pending(slot);
        let why = if landed {
            unqueued.clone().or_else(|| store.save_error(slot))
        } else {
            Some("the disk does not answer".to_owned())
        };
        why.map(|why| Unsaved {
            name: self.name.clone(),
            why,
            lost: self
                .doc_state()
                .is_some_and(|state| store.loses_work(slot, &state)),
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
        if let Some(persistence) = &self.persistence {
            persistence.store.give_up();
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
                self.search_state.reader_moved();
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
                    self.search_state.reader_moved();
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
                self.search_state.reader_moved();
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
            let shown = self.persistence.as_ref().map(|p| p.slot.key().hex());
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
        if arriving.reload.moved.is_none() || self.persistence.is_none() {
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
                // While the text they were made in is at hand.
                self.quote_at_hand();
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
    fn look_again(&self, reload: &Reload, ctx: &egui::Context) -> Option<Receiver<Option<Moved>>> {
        let persistence = self.persistence.as_ref()?;
        let key = reload.moved.as_ref()?.key().clone();
        if self.has_unsaved_work() {
            return None;
        }
        let (finder, ctx) = (persistence.store.finder(), ctx.clone());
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
    fn has_unsaved_work(&self) -> bool {
        let state = self.persistence.as_ref().zip(self.doc_state());
        state.is_some_and(|(persistence, state)| {
            persistence.store.loses_work(&persistence.slot, &state)
        })
    }

    /// Shows `reload`, another document that was moved to the path of this
    /// one, with what is kept for it. What this one had is on disk, and is
    /// kept aside there.
    fn show_moved(&mut self, reload: Reload, moved: Moved, ctx: &egui::Context) {
        let Reload { version, key, .. } = reload;
        let Some(mut persistence) = self.persistence.take() else {
            return;
        };
        let (mut slot, state) = persistence.store.take(&persistence.slot, moved, key);
        self.cards.reset();
        self.close_pagelet();
        self.pending_pagelet = None;
        let (width, height) = self.view.viewport_size();
        self.replace_version(version, |app, page_sizes, _| {
            app.view = View::with_defaults(page_sizes, &app.settings.new_documents);
            app.view.set_viewport_size(width, height);
            app.clamped = None;
        });
        self.restore(&state, &mut slot);
        if let Some(typesetting) = &mut self.typesetting {
            let (kind, presets) = (typesetting.kind, typesetting.presets());
            typesetting.preset = noido_core::preset_of(state.preset, true, kind, &presets);
        }
        persistence.slot = slot;
        // The window stays as it is, and is saved with the rest.
        persistence.saved = None;
        self.persistence = Some(persistence);
        self.anchor_opened();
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
        self.reshape_pagelet(|page| changed.contains(&page));
    }

    /// Shows `reload`, a new version of the document, at the same place.
    fn reload(&mut self, reload: Reload, ctx: &egui::Context) {
        self.hold_card(ctx);
        // While the text they were made in is at hand.
        self.quote_at_hand();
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
        self.replace_version(version, |app, page_sizes, old| {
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
        self.old_steps = true;
        // Also under the same key: a sampled one doesn't see every change.
        self.annotations.contents_changed();
        self.with_new_spot(|spot| spot.old_place = spot.quote.is_none());
        // Before the highlights are looked for: they are for the new key.
        if let Some(persistence) = &mut self.persistence {
            persistence.store.rekey(&mut persistence.slot, key);
            // Also under the same key: it is saved though nothing else is new.
            persistence.slot.set_unanchored();
            persistence.saved = None;
        }
        self.anchor(true);
        self.settle_version(ctx);
    }

    /// Takes `version`'s pages and threads for those there are; `place` puts
    /// the view on the new pages, given their sizes and where the
    /// characters were. [`Self::settle_version`] comes after it.
    fn replace_version(
        &mut self,
        version: Version,
        place: impl FnOnce(&mut Self, Vec<noido_engine::Size>, &noido_engine::LocationMap),
    ) {
        let Version {
            renderer,
            thumbnailer,
            sidebar,
            searcher,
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
        if self.locations != info.locations {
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
        self.search_state.set_searcher(searcher);
        self.anchoring = Anchoring::default();
        self.links.set_linker(linker, page_count);
        self.texts.reset(page_count);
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
        mut slot: Slot,
        restored: Option<DocState>,
    ) -> Self {
        // Not under its own name yet, as that says nothing of the places.
        let unnamed = slot.goes_by_name();
        if let Some(state) = &restored {
            self.restore(state, &mut slot);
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
            saved: restored.filter(|_| !unnamed),
            changed: None,
            warned: false,
            unqueued: None,
        });
        self.anchor_opened();
        self
    }

    /// Puts everything back that was saved for the document, but for its
    /// window.
    fn restore(&mut self, state: &DocState, slot: &mut Slot) {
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
        self.annotations = Annotations::from_items(state.annotations.clone());
        // Older noidos never looked for highlights in text that reflows.
        if self.locations.reflows() && slot.distrust_name() {
            self.annotations.contents_changed();
        }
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

    /// What is remembered about the document now; `None` without pages.
    fn doc_state(&self) -> Option<DocState> {
        Some(DocState {
            preset: (self.typesetting.as_ref())
                .filter(|_| self.is_typeset())
                .map(|typesetting| typesetting.preset.clone()),
            frame: self.frame,
            view: self.view.state()?,
            sidebar: self.sidebar,
            history: self.history.clone(),
            annotations: self.cards.written(&self.annotations),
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
            counter: self.search_state.counter(),
            counter_means: self.search_state.counter_means(),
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
                self.search_state.clear();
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
                if let Some(index) = self.cards.draft_on() {
                    // The step closes the card. If it has to wait, the field
                    // would go on as a note begun after the press.
                    let field = self.cards.field_id(index);
                    ctx.memory_mut(|m| m.surrender_focus(field));
                }
                self.cards.commit(&mut self.annotations);
                let back = action == Action::Undo;
                if self.may_hide() {
                    self.annotations.hold(back);
                } else {
                    self.step_changes(back);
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
                    self.search_state.count();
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
            .filter_map(|index| self.search_state.hits.get(index).map(|hit| hit.page))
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
                        .and_then(|p| self.note_location(layout, p))
                        .is_some(),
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
        // A page off screen is rendered, and counted, at the scale it will be
        // shown at: in paged mode a fit gives each spread its own.
        let mut spread_scales = self.view.spread_scales((outer.x, outer.y), bar);
        let mut scale_of = |page: usize| {
            if visible.contains(&page) {
                display_scale
            } else {
                spread_scales.of(layout.spread_of(page)) * ui.ctx().pixels_per_point()
            }
        };
        let mut bytes_of = |page: usize| {
            let size = layout.page_size(page).expect("page in range");
            render_bytes(size, scale_of(page), max_side)
        };
        // What is kept is bounded by bytes as much as by spreads: a page costs
        // its size at its display scale. A document whose pages are ready
        // within a frame makes them again for less than a turn would wait, so
        // it keeps only what is on screen. The renderer reports its cost per
        // megapixel, which is what makes the answer hold when a zoom changes
        // how many pixels a page is.
        let frame_ms = ui
            .ctx()
            .input(|i| i.predicted_dt.max(DEFAULT_FRAME_SECONDS))
            * 1000.0;
        // In paged mode the spreads can differ in what they take, each at its
        // own scale: a small one on screen says nothing of those around it.
        let judged = if self.view.continuous() {
            focus..focus + 1
        } else {
            window_keep(spread_count, focus, KEEP)
        };
        let spread_megapixels = judged
            .map(|spread| layout.spread_pages(spread).map(&mut bytes_of).sum::<u64>())
            .max()
            .unwrap_or(0) as f32
            / 4.0
            / 1e6;
        let cheap = self
            .render_cost_per_megapixel()
            .is_none_or(|per_megapixel| per_megapixel * spread_megapixels < frame_ms);
        let kept = if cheap {
            KEEP_MIN_SPREADS
        } else {
            kept_spreads(self.texture_budget, spread_count, focus, layout, bytes_of)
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
                    _ => scale_of(page),
                };
                let wanted = self.tracker.wanted(page..page + 1, |page| {
                    let size = layout.page_size(page).expect("page in range");
                    render_scale(size, scale, max_side)
                });
                for (page, scale) in wanted {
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
                .chain(preview.map(|(page, _)| page))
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
        // A highlight made of the selection has its quote at once if the
        // pages beside its ends are at hand.
        let carets = self.select.selection.and_then(|s| s.carets());
        let beside = carets.map_or([None; 2], |(start, end)| {
            [start.page.checked_sub(1), Some(end.page + 1)]
        });
        for page in beside.into_iter().flatten() {
            let search = &self.search_state;
            self.texts.want(page, |page| search.request_text(page));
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
        // highlight being edited, a selection's ends and the pages beside
        // them, which each frame would ask for again.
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
            ends || beside.contains(&Some(page))
                || copying.as_ref().is_some_and(|pages| pages.contains(&page))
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
        let highlight = Annotation::from_carets(start, end, colour, &self.locations, |page| {
            self.texts.get(page)
        })?;
        let index = self.annotations.add(highlight)?;
        self.anchor(false);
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
                .filter(|a| a.note.is_none() && !a.orphaned)
                .map(|a| (index, a.clone())),
            notes::DraftTarget::NewSpot(_) => {
                let spot = draft.spot().filter(|spot| !spot.orphaned)?;
                let colour = draft.colour;
                Some((notes::NEW, Annotation { colour, ..spot }))
            }
        }
    }

    /// Keeps the card being written on the screen where it is, for as long as
    /// its icon has no place there: egui takes the focus from a field that
    /// one frame doesn't draw, and the next key is then a shortcut. For
    /// before the text of the pages goes, or the notes get new places, and for
    /// a frame that has the pages laid out another way. One
    /// that nobody writes in has no focus to lose: held, it would stay for
    /// good, as nothing closes it then.
    fn hold_card(&mut self, ctx: &egui::Context) {
        let drawn = |cards: &notes::Cards, index: usize| {
            let mut controls = cards.controls.iter();
            controls.find(|(i, _)| *i == index).map(|(_, c)| *c)
        };
        if let Some(index) = self.begun(ctx) {
            self.cards.pin(index);
            let stand = drawn(&self.cards, index).map(|c| c.stand);
            let index = self.cards.write(index, &mut self.annotations);
            self.cards.held = index.zip(stand);
            return;
        }
        if self.cards.held().is_some() {
            return;
        }
        self.cards.held = self.cards.draft_card().and_then(|index| {
            let to_focus = self.cards.focus == Some(index);
            let stand = match drawn(&self.cards, index) {
                Some(card) => (card.focused || to_focus).then_some(card.stand),
                // To be drawn first in this frame, with the focus.
                None => to_focus.then(|| self.first_stand(index)).flatten(),
            };
            Some((index, stand?))
        });
    }

    /// The card whose field got the focus in the last frame: its draft is to
    /// start in this one.
    fn begun(&mut self, ctx: &egui::Context) -> Option<usize> {
        let shown: Vec<usize> = self.cards.controls.iter().map(|(i, _)| *i).collect();
        let begun = shown.into_iter().find(|&index| {
            let field = self.cards.field_id(index);
            !self.cards.draft_is(index) && ctx.memory(|m| m.has_focus(field))
        });
        begun.filter(|&index| index != notes::NEW)
    }

    /// Where the note of the held card is in the document, and whether its
    /// text is gone.
    fn held_at(&self) -> Option<(noido_core::Location, bool)> {
        let (index, _) = self.cards.held()?;
        let note = match index {
            notes::NEW => self.cards.draft.as_ref()?.spot()?,
            _ => self.annotations.get(index)?.clone(),
        };
        Some((note.span().1, note.orphaned))
    }

    /// Where the card of `index` hangs when it is first drawn: from its icon
    /// on the pages as they are, or in the middle of the view.
    fn first_stand(&self, index: usize) -> Option<notes::Stand> {
        let last = self.last_scroll?;
        let on_page = || {
            let item = self.annotations.get(index)?;
            let page = item.caret(&self.locations)?.page;
            let PageTextState::Known(text) = self.texts.get(page) else {
                return None;
            };
            let at = notes::icon_anchor(item, page, text, &self.locations)?;
            let (x, y) = self.view.layout().content_point(noido_core::DocPoint {
                page,
                x: at.x,
                y: at.y,
            })?;
            let min = last.inner.min - last.offset + vec2(x, y);
            let height = at.height * self.view.scale();
            Some(notes::icon_rect(Rect::from_min_size(
                min,
                vec2(0.0, height),
            )))
        };
        let icon = on_page().unwrap_or(Rect::from_center_size(last.inner.center(), Vec2::ZERO));
        Some(notes::Stand {
            icon,
            place: None,
            in_margin: false,
        })
    }

    /// Where a card held at `stand` is drawn, if the layout had placed it:
    /// as high as its text needs by now, and [where it can be written
    /// in](Self::writable_place).
    fn held_place(&self, ctx: &egui::Context, stand: notes::Stand, view: Rect) -> Option<Rect> {
        let place = stand.place?;
        let draft = self.cards.draft.as_ref()?;
        let note = (self.cards.draft_on())
            .and_then(|index| self.annotations.get(index))
            .and_then(|annotation| annotation.note.as_ref());
        let given = note.and_then(|note| note.size);
        let width = given
            .filter(|_| !stand.in_margin)
            .map_or(place.width(), |[width, _]| {
                width.max(notes::card_min(ctx).x)
            });
        let with_auto = !stand.in_margin;
        let height = match given {
            Some([_, height]) => height.max(notes::card_least_height(ctx, width, with_auto)),
            None => notes::card_height(ctx, &draft.text, width, with_auto),
        };
        let place = Rect::from_min_size(place.min, vec2(width, height));
        Some(Self::writable_place(ctx, place, with_auto, view))
    }

    /// `place` moved to where a card can be written in: with all of its width
    /// in `view`, and all of its height if too little shows there for its
    /// buttons and two lines.
    fn writable_place(ctx: &egui::Context, place: Rect, with_auto: bool, view: Rect) -> Rect {
        let inside = notes::card_rect(place, place.size(), Some(Vec2::ZERO), view);
        let least = notes::card_least_height(ctx, place.width(), with_auto).min(place.height());
        let shows = view.y_range().intersection(place.y_range()).span() + 1.0 >= least;
        let y = if shows { place.min.y } else { inside.min.y };
        Rect::from_min_size(pos2(inside.min.x, y), place.size())
    }

    /// Moves the card being written to where it can be written in, if it got
    /// lower as its text did and shows too little for that now. It is pinned
    /// there, so it scrolls with its page. Says whether it was moved.
    fn pin_shrunk(
        &mut self,
        ctx: &egui::Context,
        places: &[(usize, Rect, bool)],
        view: Rect,
    ) -> bool {
        let Some(index) = self.cards.draft_card() else {
            return false;
        };
        let place = places.iter().find(|(i, ..)| *i == index);
        let icon = self.note_icons.iter().find(|(i, _)| *i == index);
        let drawn = self.cards.controls.iter().find(|(i, _)| *i == index);
        let before = drawn.and_then(|(_, c)| c.stand.place);
        let (Some(&(_, place, in_margin)), Some(&(_, icon)), Some(before)) = (place, icon, before)
        else {
            return false;
        };
        // As it would be at its height until now: what the reader has scrolled
        // away stays away.
        let as_before = Rect::from_min_size(place.min, before.size());
        // Lower by more than rounding makes it.
        if place.height() > before.height() - 0.5 || !view.intersects(as_before) {
            return false;
        }
        let to = Self::writable_place(ctx, place, !in_margin, view);
        if to.min.y == place.min.y {
            return false;
        }
        let to = pos2(place.min.x, to.min.y);
        let to = Rect::from_min_size(to, place.size());
        let to = self.off_icon(ctx, index, (place, in_margin), to, icon, view);
        self.cards.pinned = Some((index, to.min - icon.min));
        true
    }

    /// Whether `index`'s icon is drawn, and its card, where `places` has it,
    /// can be written in there.
    fn has_place(
        &self,
        ctx: &egui::Context,
        index: usize,
        places: &[(usize, Rect, bool)],
        view: Rect,
    ) -> bool {
        let Some((_, icon)) = self.note_icons.iter().find(|(i, _)| *i == index) else {
            return false;
        };
        match places.iter().find(|(i, ..)| *i == index) {
            Some(&(_, place, in_margin)) => {
                let to = Self::whole_place(ctx, place, !in_margin, view);
                let at = self.off_icon(ctx, index, (place, in_margin), to, *icon, view);
                (at.min - place.min).abs().max_elem() < 0.5
            }
            // Hanging from it, all of the card is in view.
            None => view.intersects(*icon),
        }
    }

    /// As [`writable_place`](Self::writable_place), and with its top in view:
    /// the line being written can be the first, and above the first page
    /// nothing can be scrolled to.
    fn whole_place(ctx: &egui::Context, place: Rect, with_auto: bool, view: Rect) -> Rect {
        let to = Self::writable_place(ctx, place, with_auto, view);
        if to.min.y >= view.min.y - 0.5 {
            return to;
        }
        notes::card_rect(place, place.size(), Some(Vec2::ZERO), view)
    }

    /// Where the card of `index` goes to be written in, if `to` is where it
    /// shows enough and `place` where the layout has it: `to`, or above or
    /// below its icon rather than over it. Only where the reader put it is its
    /// own place, as long as that shows.
    fn off_icon(
        &self,
        ctx: &egui::Context,
        index: usize,
        (place, in_margin): (Rect, bool),
        to: Rect,
        icon: Rect,
        view: Rect,
    ) -> Rect {
        let near = |a: Vec2, b: Vec2| (a - b).abs().max_elem() < 1.0;
        let with_auto = index != notes::NEW;
        if in_margin && with_auto {
            return to;
        }
        let note = self.annotations.get(index).and_then(|a| a.note.as_ref());
        let given = note.and_then(|note| note.offset).map(Vec2::from);
        let kept = to.min == place.min;
        let theirs = given.is_some_and(|given| near(given, place.min - icon.min));
        let least = notes::card_least_height(ctx, to.width(), with_auto);
        let header = vec2(to.width(), least - notes::two_lines(ctx));
        // Its text can be over the icon if it grew while it was written in.
        let over = if kept {
            !theirs && Rect::from_min_size(to.min, header).intersects(icon)
        } else {
            to.intersects(icon)
        };
        if !over {
            return to;
        }
        let card = notes::ByIcon {
            offset: Some(to.min - icon.min),
            peek: true,
            ..self.by_icon(ctx, index, icon, to.width(), to.height())
        };
        let (_, at) = card.place(None, view);
        Rect::from_min_size(at.min, to.size())
    }

    /// Pins the card being written where it can be written in, nearest to
    /// where `places` has it: it goes with its icon from there. Says whether
    /// it was pinned.
    fn pin_writable(
        &mut self,
        ctx: &egui::Context,
        places: &[(usize, Rect, bool)],
        view: Rect,
    ) -> bool {
        let Some(index) = self.cards.draft_card() else {
            return false;
        };
        let place = places.iter().find(|(i, ..)| *i == index);
        let icon = self.note_icons.iter().find(|(i, _)| *i == index);
        let (Some(&(_, place, in_margin)), Some(&(_, icon))) = (place, icon) else {
            return false;
        };
        let to = Self::whole_place(ctx, place, !in_margin, view);
        let to = self.off_icon(ctx, index, (place, in_margin), to, icon, view);
        self.cards.pinned = Some((index, to.min - icon.min));
        true
    }

    /// How the pages are laid out in `view`.
    fn arranged(&self, view: Rect) -> notes::Arranged {
        // Without the room that solid bars take from it.
        let area = self.last_scroll.map_or(view, |last| last.outer);
        let mode = self.view.mode();
        notes::Arranged {
            area,
            view,
            zoom: mode,
            scale: (mode == noido_core::ZoomMode::Custom).then_some(self.view.scale()),
            mode: self.view.view_mode(),
            odd_left: self.view.odd_left(),
            gapless: self.view.gapless(),
            reshaped: self.reshaped,
            page: self.view.centre_page(),
            all_shown: self.settings.show_notes,
        }
    }

    /// Lets the press in a card's text select once the pointer has moved
    /// further than in a click.
    fn drag_once_moved(&mut self, ctx: &egui::Context) {
        let Some(field) = self.cards.still else {
            return;
        };
        let threshold = ctx.options(|o| o.input_options.max_click_dist);
        let (down, moved) = ctx.input(|i| {
            let ends = i.pointer.press_origin().zip(i.pointer.latest_pos());
            let by = ends.map_or(0.0, |(origin, at)| (at - origin).length());
            (i.pointer.primary_down(), by > threshold)
        });
        if down && moved {
            ctx.set_dragged_id(field);
        }
        if !down || moved {
            self.cards.still = None;
        }
    }

    /// The note cards: a click on an icon opens or closes its card,
    /// hovering one peeks at it; then each card shown, with its colours,
    /// Delete, close and text.
    fn note_cards(&mut self, ctx: &egui::Context) {
        self.drag_once_moved(ctx);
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
                if index == notes::NEW {
                    self.new_icon_clicked();
                } else {
                    self.icon_clicked(index);
                }
                // The card closed was empty and its note went with it: the
                // icons just drawn have the indices from before. The rest is
                // done next frame, where the notes are then.
                if !self.cards.gone.is_empty() {
                    self.settle_cards();
                    self.cards.controls.clear();
                    self.cards.lit = None;
                    ctx.request_repaint();
                    return;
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
        // On the way from the icon to its peek, which may be in a margin
        // across the page: the box spanning both keeps the peek, and other
        // icons in it don't take it over.
        let on_the_way = self.cards.peek.is_some_and(|peek| {
            let icon = self.note_icons.iter().find(|(i, _)| *i == peek);
            let card = self.cards.controls.iter().find(|(i, _)| *i == peek);
            match (icon, card, pointer) {
                (Some((_, icon)), Some((_, card)), Some(at)) => {
                    icon.union(card.card).contains(at) && in_view(&at)
                }
                _ => false,
            }
        });
        let spot = on_icon.map_or_else(Vec::new, |i| notes::at_spot_of(&self.note_icons, i));
        let may_peek = self.cards.may_peek(&spot);
        match on_icon {
            Some(index)
                if may_peek
                    && !spot.iter().any(|i| self.cards.open.contains(i))
                    && !self.laid_out(index)
                    && !self.page_open()
                    && (!on_the_way || self.cards.peek == Some(index)) =>
            {
                self.cards.peek = Some(index);
                self.cards.peek_left = None;
            }
            _ => {
                if let Some(peek) = self.cards.peek {
                    let held = self.cards.dragging.is_some_and(|(i, ..)| i == peek);
                    if held || on_card == Some(peek) || on_icon == Some(peek) || on_the_way {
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
        if self.page_open() {
            self.cards.controls.clear();
            // The card isn't drawn under it, and its field lets go.
            self.cards.held = None;
            return;
        }
        let Some(view) = self.last_scroll.map(|last| last.inner) else {
            self.cards.controls.clear();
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
        if let Some(index) = self.begun(ctx) {
            // Before its draft is there: from here on the one written until
            // now is laid out as the others are, and may make room.
            self.cards.pin(index);
            // One asked for that isn't drawn yet has lost its turn.
            self.cards.focus = None;
        }
        // The layout places every card shown, or with only some shown,
        // those beside a margin; the rest are drawn by their icons.
        let mut places = self.card_places(ctx, view);
        let arranged = self.arranged(view);
        let rearranged = self.cards.rearranged(arranged);
        // The card being written is let go of once it has a place in view, and
        // held where another layout leaves it none. The reader's own scrolling
        // takes it out of view.
        let answered = self.anchoring.sent.is_none();
        if let Some(index) = self.cards.draft_card()
            && (rearranged || self.cards.held().is_some())
        {
            let mut there = self.has_place(ctx, index, &places, view);
            let icon = self.note_icons.iter().find(|(i, _)| *i == index);
            let icon_shows = icon.is_some_and(|(_, icon)| view.intersects(*icon));
            // Where it was from its icon is no place in this layout.
            if !there && icon_shows && answered && self.cards.pinned.take().is_some() {
                places = self.card_places(ctx, view);
                there = self.has_place(ctx, index, &places, view);
            }
            // The layout can put it partly out of view, above the first page
            // or with its icon: it goes as near to that as it can be written
            // in.
            let place = places.iter().find(|(i, ..)| *i == index);
            let near = icon_shows
                || place.is_some_and(|&(_, place, in_margin)| {
                    let to = Self::writable_place(ctx, place, !in_margin, view);
                    (to.min - place.min).abs().max_elem() < 0.5
                });
            if !there && near && answered && self.pin_writable(ctx, &places, view) {
                places = self.card_places(ctx, view);
                there = self.has_place(ctx, index, &places, view);
            }
            if there && answered {
                self.cards.held = None;
            }
        }
        if rearranged {
            let written = self.begun(ctx).or(self.cards.draft_card());
            if written.is_some_and(|index| !self.has_place(ctx, index, &places, view)) {
                self.hold_card(ctx);
            }
            // Another note, emptied, went as this one is begun. The icons just
            // drawn have the indices from before: the other cards are drawn
            // next frame.
            if !self.cards.gone.is_empty() {
                self.settle_cards();
                self.note_icons.clear();
                self.note_icon_pages.clear();
                ctx.request_repaint();
            }
        }
        if self.cards.held().is_none() {
            self.cards.held = None;
            if !rearranged && self.pin_shrunk(ctx, &places, view) {
                places = self.card_places(ctx, view);
            }
        }
        self.cards.controls.clear();
        let margins = notes::margins(ctx, view);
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
            let (place, in_margin) = match (self.cards.held(), place) {
                (Some((held, stand)), _) if held == index => {
                    (self.held_place(ctx, stand, view), stand.in_margin)
                }
                (_, Some((_, place, margin))) => (Some(*place), *margin),
                (_, None) => (None, self.beside_a_margin(index, &margins)),
            };
            self.note_card(ctx, index, view, place, in_margin);
            // The indices after a removed spot have moved: the rest are
            // drawn next frame, where they are then.
            if !self.cards.gone.is_empty() {
                self.settle_cards();
                ctx.request_repaint();
                break;
            }
        }
        self.cards.forget_hung();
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
            self.anchor(false);
        }
    }

    /// Whether `index`'s card is placed by the layout: every card shown,
    /// and this one not hidden.
    fn laid_out(&self, index: usize) -> bool {
        self.settings.show_notes && index != notes::NEW && !self.cards.hidden.contains(&index)
    }

    /// Whether the layout places `index`'s card this frame: every card
    /// shown, or one opened or peeked at beside a margin, which goes there
    /// whether or not every card is shown.
    fn in_layout(&self, index: usize, margins: &Margins) -> bool {
        self.laid_out(index)
            || (index != notes::NEW
                && (self.cards.open.contains(&index) || self.cards.peek == Some(index))
                && self.beside_a_margin(index, margins))
    }

    /// Whether `index`'s card is open on a page without margin room, with
    /// only some cards shown: it hangs from its icon, or is where it was
    /// moved, and the layout only keeps others clear of it.
    fn hangs(&self, index: usize, margins: &Margins) -> bool {
        !self.settings.show_notes
            && self.cards.open.contains(&index)
            && !self.beside_a_margin(index, margins)
    }

    /// A click on `index`'s icon, which stands for every note at its spot:
    /// goes on to the next of them, or with every card shown hides theirs,
    /// or shows them all once they are hidden.
    fn icon_clicked(&mut self, index: usize) {
        let mut spot = notes::at_spot_of(&self.note_icons, index);
        if !self.settings.show_notes {
            self.cards.step(&spot, &mut self.annotations);
            return;
        }
        if spot.iter().any(|&i| self.laid_out(i)) {
            spot.retain(|&i| self.laid_out(i));
        }
        // From the last: hiding an emptied one moves those after it.
        spot.sort_unstable_by(|a, b| b.cmp(a));
        for index in spot {
            self.hide_or_show(index);
        }
    }

    /// A click on the icon of the note being made: writes the note, which is
    /// then like any other with an open card. Left empty, it is gone; the
    /// click was not for a note under it.
    fn new_icon_clicked(&mut self) {
        let made = self.cards.commit(&mut self.annotations);
        let icon = self.note_icons.iter().position(|(i, _)| *i == notes::NEW);
        if !made {
            if let Some(icon) = icon {
                self.note_icons.remove(icon);
                self.note_icon_pages.remove(icon);
            }
            self.cards.peek = None;
            self.cards.closed_at = Some(Vec::new());
            return;
        }
        let index = self.annotations.items().len() - 1;
        if let Some(icon) = icon {
            self.note_icons[icon].0 = index;
        }
        if !self.settings.show_notes {
            self.cards.open.push(index);
        }
        self.icon_clicked(index);
    }

    /// With every card shown, hides `index`'s card, writing it first, or
    /// shows it again.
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

    /// The cards opened by hand and hidden one by one, forgotten: Show notes
    /// was switched. The one being written stays, as its field has the keys;
    /// one that nobody writes in any more is written first.
    fn cards_afresh(&mut self, ctx: &egui::Context) {
        let written = match self.begun(ctx) {
            Some(index) => self.cards.write(index, &mut self.annotations),
            None => self.cards.draft_card().filter(|&index| {
                let mut controls = self.cards.controls.iter();
                controls.any(|(i, c)| *i == index && c.focused)
            }),
        };
        if written.is_none() {
            self.cards.commit(&mut self.annotations);
        }
        self.settle_cards();
        self.cards.open.retain(|&index| Some(index) == written);
        self.cards.hidden.clear();
        self.cards.peek = None;
        self.cards.closed_at = None;
    }

    /// Shift+N: every card shown, or none. Either way the cards open by
    /// hand and hidden one by one start afresh. Remembered in the settings.
    fn toggle_notes(&mut self, ctx: &egui::Context) {
        self.cards_afresh(ctx);
        let before = self.settings;
        self.settings.show_notes = !before.show_notes;
        self.choices.change(before, self.settings);
    }

    /// Whether `index`'s icon is on a page drawn with margin room beside it.
    fn beside_a_margin(&self, index: usize, margins: &Margins) -> bool {
        self.margin_room(index, margins).is_some()
    }

    /// The room in the margin beside the page that `index`'s icon is on, if
    /// it is drawn with one.
    fn margin_room(&self, index: usize, margins: &Margins) -> Option<f32> {
        let page = self
            .note_icons
            .iter()
            .zip(&self.note_icon_pages)
            .find(|((i, _), _)| *i == index)
            .map(|(_, &page)| page)?;
        self.drawn_pages
            .iter()
            .filter(|(p, ..)| *p == page)
            .find_map(|&(p, rect, left)| {
                noido_core::note_layout::margin_room(&laid_page(p, rect, left), margins)
            })
    }

    /// Where every laid-out card goes this frame, from the icons and pages
    /// just drawn, and whether it is in a margin; clear of those that hang.
    fn card_places(&self, ctx: &egui::Context, view: Rect) -> Vec<(usize, Rect, bool)> {
        use noido_core::note_layout::{
            Area, LaidCard, LaidPage, has_margin, lay_out, margin_place, margin_room,
        };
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
        let margins = notes::margins(ctx, view);
        let margin = |page: usize| {
            pages
                .iter()
                .any(|p| p.page == page && has_margin(p, &margins))
        };
        let height = |index: usize, width: f32| {
            let note = self.annotations.get(index).and_then(|a| a.note.as_ref());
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
            let with_auto = !page.is_some_and(margin);
            if let Some([_, h]) = note.and_then(|n| n.size) {
                // Kept from a card that stood alone, or was wider, it may
                // have no room for the text.
                return h.max(notes::card_least_height(ctx, width, with_auto));
            }
            notes::card_height(ctx, text, width, with_auto)
        };
        // Kept where they are: a card moved by hand on a page without a
        // margin (in a margin, cards are always placed for it), the one
        // being written, and those that hang: a note being made does.
        let making = self
            .cards
            .draft
            .as_ref()
            .is_some_and(|d| matches!(d.target, notes::DraftTarget::NewSpot(_)));
        let cards: Vec<LaidCard> = self
            .note_icons
            .iter()
            .zip(&self.note_icon_pages)
            .filter(|((index, _), _)| {
                self.in_layout(*index, &margins)
                    || (*index == notes::NEW && making)
                    || self.hangs(*index, &margins)
            })
            .map(|(&(index, icon), &page)| {
                let note = self.annotations.get(index).and_then(|a| a.note.as_ref());
                let width = note
                    .and_then(|n| n.size)
                    .map_or_else(|| notes::card_width(ctx), |[w, _]| w)
                    // A size kept from smaller text is shown wide enough.
                    .max(notes::card_min(ctx).x);
                // One written in beside a margin is kept only at its height
                // on the page: it is as wide as there is room for and next
                // to the page, as the layout would have it.
                let beside = pages
                    .iter()
                    .filter(|p| p.page == page && index != notes::NEW)
                    .filter(|_| self.cards.pinned.is_some_and(|(i, _)| i == index))
                    .find_map(|p| {
                        let room = margin_room(p, &margins)?;
                        Some(margin_place(p, room, &area(icon), width, &margins))
                    });
                let width = beside.map_or(width, |(_, width)| width);
                let from = match self.cards.pinned {
                    Some((i, at)) if i == index => Some(at),
                    // Where it hangs, but for the view's top and bottom,
                    // which can hold it: that moves with a scroll.
                    _ if index == notes::NEW || self.hangs(index, &margins) => {
                        let card = self.by_icon(ctx, index, icon, width, height(index, width));
                        let side = self.cards.hung(index).map(|hung| hung.side);
                        Some(card.unbounded(side, view).min - icon.min)
                    }
                    _ if margin(page) => None,
                    _ => note.and_then(|n| n.offset).map(|[x, y]| vec2(x, y)),
                };
                let fixed = from.map(|from| Area {
                    x: beside.map_or(icon.min.x + from.x, |(x, _)| x),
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
        // In stages, each around the cards placed before it: those every
        // card shown puts there, and those kept where they are; then, with
        // only some shown, each opened card in the order it was opened;
        // then a peek. A card that is placed later moves none placed
        // earlier, and a peek opened lands where it peeked.
        let stage = |card: &LaidCard| {
            let key = card.key;
            if self.laid_out(key) || key == notes::NEW || card.fixed.is_some() {
                0
            } else if let Some(at) = self.cards.open.iter().position(|&i| i == key) {
                1 + at
            } else {
                usize::MAX
            }
        };
        let mut stages: Vec<usize> = cards.iter().map(stage).collect();
        stages.sort_unstable();
        stages.dedup();
        let mut placed: Vec<(usize, noido_core::note_layout::Area)> = Vec::new();
        for at in stages {
            let round: Vec<LaidCard> = cards
                .iter()
                .filter_map(|c| {
                    if let Some(&(_, area)) = placed.iter().find(|(k, _)| *k == c.key) {
                        Some(LaidCard {
                            fixed: Some(area),
                            ..*c
                        })
                    } else {
                        (stage(c) == at).then_some(*c)
                    }
                })
                .collect();
            placed = lay_out(&pages, &round, &margins, &area(self.content), height);
        }
        placed
            .into_iter()
            .filter(|&(index, _)| !self.hangs(index, &margins))
            .map(|(index, a)| {
                let rect = Rect::from_min_size(pos2(a.x, a.y), vec2(a.width, a.height));
                let hung = (index == notes::NEW)
                    .then(|| self.hang_new(ctx, view))
                    .flatten();
                let rect = hung.map_or(rect, |(_, rect)| rect);
                (index, rect, page_of(index).is_some_and(margin))
            })
            .collect()
    }

    /// How the card of the note being made hangs from its icon, while that is
    /// in view. Out of view with its icon, the card goes with it, and so does
    /// one that has been [moved to where it can be written
    /// in](Self::pin_shrunk).
    fn hang_new(&self, ctx: &egui::Context, view: Rect) -> Option<(notes::Hung, Rect)> {
        let draft = self.cards.draft.as_ref()?;
        let &(_, icon) = self.note_icons.iter().find(|(i, _)| *i == notes::NEW)?;
        let pinned = self.cards.pinned.is_some_and(|(i, _)| i == notes::NEW);
        if pinned || !view.intersects(icon) {
            return None;
        }
        let width = notes::card_width(ctx);
        let height = notes::card_height(ctx, &draft.text, width, false);
        let card = self.by_icon(ctx, notes::NEW, icon, width, height);
        Some(card.place(self.cards.hung(notes::NEW), view))
    }

    /// `index`'s card by its `icon`, `width` wide and as high as `height`, on a
    /// page without a margin.
    fn by_icon(
        &self,
        ctx: &egui::Context,
        index: usize,
        icon: Rect,
        width: f32,
        height: f32,
    ) -> notes::ByIcon {
        let note = self.annotations.get(index).and_then(|a| a.note.as_ref());
        let least = notes::card_least_height(ctx, width, index != notes::NEW);
        notes::ByIcon {
            icon,
            size: vec2(width, height.max(least)),
            least,
            lines: notes::two_lines(ctx),
            offset: note.and_then(|note| note.offset).map(Vec2::from),
            peek: self.cards.peek == Some(index),
        }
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
        let held = (self.cards.held())
            .filter(|(i, _)| *i == index)
            .map(|(_, stand)| stand);
        let drawn = self.note_icons.iter().find(|(i, _)| *i == index);
        let Some(icon) = held.map(|h| h.icon).or(drawn.map(|(_, r)| *r)) else {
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
        // A size kept from smaller text is shown wide enough for the
        // buttons, and left as it is in the note.
        let size = note.as_ref().and_then(|n| n.size).map_or_else(
            || vec2(notes::card_width(ctx), notes::CARD_SIZE.y),
            |[w, h]| vec2(w.max(notes::card_min(ctx).x), h),
        );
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
        let with_auto = !new && !in_margin;
        // What a resize under way will leave, and that size as the card is
        // shown at it then: letting go changes nothing.
        let given = note.as_ref().and_then(|n| n.size);
        let least = notes::card_min(ctx);
        let kept = notes::kept_size(given, self.cards.resize_from, grown, least);
        let mut size = if resizing {
            let mut width = kept.x.max(least.x);
            if in_margin && let Some(room) = self.margin_room(index, &notes::margins(ctx, view)) {
                width = width.min(room);
            }
            let height = if place.is_some() {
                kept.y.max(notes::card_least_height(ctx, width, with_auto))
            } else {
                kept.y
            };
            vec2(width, height)
        } else if let Some(place) = place {
            let mut size = place.size();
            if self.cards.draft_is(index) {
                // No further than the edge of the view, or the line written
                // would be past it: the text scrolls.
                let least = notes::card_least_height(ctx, size.x, with_auto);
                size.y = size.y.min((view.max.y - place.min.y).max(least));
            }
            size
        } else {
            size
        };
        // Out of view with its icon, rather than held at the edge; a laid
        // out card shows while it is in view itself.
        if held.is_none() && !view.intersects(place.unwrap_or(icon)) {
            return;
        }
        // Moved from where it stands, and kept in view while moving; a laid
        // out card scrolls with its page, so it isn't held in view.
        let (stands, at) = if let Some(place) = place {
            let hung = if new {
                let hung = self.hang_new(ctx, view).map(|(hung, _)| hung);
                hung.or(self.cards.hung(index))
            } else {
                None
            };
            self.cards.set_hung(key, hung);
            (place.min, Rect::from_min_size(place.min + moved, size))
        } else {
            let height = if exact {
                size.y
            } else {
                notes::card_height(ctx, &text, size.x, with_auto)
            };
            let card = self.by_icon(ctx, index, icon, size.x, height);
            let (hung, placed) = card.place(self.cards.hung(index), view);
            self.cards.set_hung(key, Some(hung));
            if placed.height() < card.size.y {
                size.y = placed.height();
            }
            let at = if moved == Vec2::ZERO {
                placed
            } else {
                notes::card_rect(
                    icon,
                    placed.size(),
                    Some(placed.min - icon.min + moved),
                    view,
                )
            };
            (placed.min, at)
        };
        // In a margin the layout places it, wherever it is dragged.
        let movable = !new && !in_margin && (self.cards.open.contains(&index) || place.is_some());
        // Lit while the card is where it would go by itself, at its own
        // size; a click puts it back there.
        let auto_lit = note
            .as_ref()
            .is_some_and(|n| n.offset.is_none() && n.size.is_none());
        let mut auto = None;
        let mut header = None;
        let mut grip = None;
        let stroke = match colour {
            Some(colour) => egui::Stroke::new(2.0, select::swatch_colour(colour)),
            None => ctx.global_style().visuals.window_stroke,
        };
        let mut chosen = None;
        let (mut delete, mut close, mut to_auto) = (false, false, false);
        let mut delete_at = None;
        let mut parts = None;
        let mut field = None;
        let mut scrolls = false;
        let was = self.cards.line.filter(|line| line.key == key);
        let mut line = None;
        let one_row = notes::header_fits(ctx, size.x, with_auto);
        // egui has the whole card lie over the sidebar and the bars, also
        // the part that is cut off, and wouldn't scroll those under it.
        let dragged = self.cards.dragging.is_some_and(|(i, ..)| i == index);
        let takes_pointer = dragged
            || ctx
                .input(|i| i.pointer.hover_pos())
                .is_none_or(|at| view.contains(at));
        // Cut off at the edges of the pages, as the pages are, rather than
        // drawn over the bars: a laid-out card scrolls with its page. Its
        // presses are cut there too. Not pushed back in view.
        let shown = egui::Area::new(egui::Id::unique("note-card").with(key))
            .order(egui::Order::Foreground)
            .constrain_to(view)
            .constrain(false)
            .interactable(takes_pointer)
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
                            let response =
                                ui.interact(row, ui.scope_id().with("note-header"), Sense::drag());
                            response.widget_info(|| {
                                WidgetInfo::labeled(egui::Role::TitleBar, true, "Move note")
                            });
                            header = Some(response);
                        }
                        let mut swatches = [Rect::NOTHING; 5];
                        let (mut delete_rect, mut close_rect) = (Rect::NOTHING, Rect::NOTHING);
                        let mut buttons = |ui: &mut egui::Ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let response = ui.button("×").accessible_name("Close note");
                                    close = response.clicked();
                                    close_rect = response.rect;
                                    let response = ui.button("Delete");
                                    delete = response.clicked();
                                    delete_at = response.interact_pointer_pos();
                                    delete_rect = response.rect;
                                    if with_auto {
                                        let response = ui
                                            .add(egui::Button::new("A").selected(auto_lit))
                                            .on_hover_text("Place automatically")
                                            .accessible_name("Place automatically");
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
                                response.widget_info(|| {
                                    WidgetInfo::selected(
                                        egui::Role::RadioButton,
                                        true,
                                        colour == Some(swatch),
                                        select::colour_name(swatch),
                                    )
                                });
                                ui.painter().circle_filled(
                                    rect.center(),
                                    6.0,
                                    select::swatch_colour(swatch),
                                );
                                if colour == Some(swatch) {
                                    let ring = Stroke::new(1.0, ui.visuals().text_color());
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
                        // The text gets what is left. A laid-out card is
                        // exactly its place, so it overlaps no other; one
                        // that stands alone may grow to show two lines, as
                        // many as a card fitting its text has room for: that
                        // one looks the same once its height is kept.
                        let two_rows = 2.0 * ui.text_style_height(&egui::TextStyle::Body);
                        let least = if place.is_some() {
                            0.0
                        } else {
                            two_rows.min(40.0)
                        };
                        let used = ui.cursor().min.y - top;
                        let room = (size.y - extra.y - used).max(least);
                        let text_area = egui::ScrollArea::vertical()
                            .max_height(room)
                            .min_scrolled_height(room.min(64.0))
                            .auto_shrink([false, !exact])
                            .show(ui, |ui| {
                                let output = egui::TextEdit::multiline(&mut text)
                                    .id(text_id)
                                    .frame(egui::Frame::NONE)
                                    .desired_rows(2)
                                    .desired_width(f32::INFINITY)
                                    .show(ui);
                                let response = output.response.response.accessible_name("Note");
                                let at = output.cursor_range.map(|range| {
                                    let at = output.galley.pos_from_cursor(range.primary);
                                    at.translate(output.galley_pos.to_vec2())
                                });
                                // egui follows the cursor only as it moves.
                                let resized = was.is_some_and(|was| was.shows && was.card != size);
                                if let Some(at) = at.filter(|_| resized && !response.changed()) {
                                    let at_once = egui::style::ScrollAnimation::none();
                                    ui.scroll_to_rect_animation(at, None, at_once);
                                }
                                field = Some(response);
                                at.map(|at| (at, resized))
                            });
                        line = text_area.inner.map(|(at, resized)| {
                            let rows = text_area.inner_rect.expand(1.0).y_range();
                            notes::Line {
                                key,
                                card: size,
                                shows: resized || rows.contains(at.center().y),
                            }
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
                response
                    .widget_info(|| WidgetInfo::labeled(egui::Role::Splitter, true, "Resize note"));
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
        if line.is_some() {
            self.cards.line = line;
        }
        let card = shown.response.rect;
        let grip_rect = grip.as_ref().map_or(Rect::NOTHING, |g| g.rect);
        // A click that nothing on the card took; the grip takes only drags.
        let on_body = shown.response.clicked()
            && shown
                .response
                .interact_pointer_pos()
                .is_some_and(|at| !grip_rect.contains(at));
        // A moved or laid-out card is tied to its icon by a line; a note
        // being made hangs from it. One held for good has no icon to point at.
        let points = held.is_none() || self.anchoring.sent.is_some();
        if points && ((place.is_some() && !new) || offset.is_some() || moved != Vec2::ZERO) {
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
                // A press alone is a drag too, and one can end where it
                // began or push against the edge that holds the card: then
                // the card keeps the place or the size it was given, if any.
                let by = match drag {
                    notes::Drag::Move => at.min - stands,
                    notes::Drag::Resize => {
                        let from = self.cards.resize_from;
                        notes::resized(from, grown, least) - from
                    }
                };
                let still = by.abs().max_elem() < notes::CARD_MOVED;
                match drag {
                    _ if still => {}
                    notes::Drag::Move => {
                        if let Some((_, stand)) = &mut self.cards.held
                            && let Some(place) = &mut stand.place
                        {
                            *place = place.translate(at.min - stands);
                        }
                        let offset = at.min - icon.min;
                        self.annotations
                            .set_card(index, stored_size, Some([offset.x, offset.y]));
                        self.cards.set_hung(key, None);
                    }
                    notes::Drag::Resize => {
                        self.annotations
                            .set_card(index, Some(kept.into()), stored_offset);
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
                    stand: notes::Stand {
                        icon,
                        place,
                        in_margin,
                    },
                    delete: delete_rect,
                    close: close_rect,
                    swatches,
                    grip: grip_rect,
                    scrolls,
                    auto,
                    layer: shown.response.layer_id,
                    focused: false,
                },
            ));
        }
        if let Some(field) = field {
            if field.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_pressed()) {
                // egui takes a long press for a drag, though the pointer is
                // still: what moves under it would be selected, and replaced
                // by the next letter.
                ctx.stop_dragging();
                self.cards.still = Some(text_id);
            }
            if self.cards.focus == Some(index) {
                self.cards.focus = None;
                field.request_focus();
            }
            if place.is_some()
                && !new
                && field.has_focus()
                && self.cards.draft_is(index)
                && self.cards.pinned.is_none_or(|(i, _)| i != index)
            {
                // Writing began: the layout keeps the card where it is.
                self.cards.pinned = Some((index, card.min - icon.min));
            }
            if let Some((_, controls)) = self.cards.controls.last_mut() {
                controls.focused = field.has_focus();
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
        // Where the reader put Delete over the note's own icon, a click may be
        // meant for that: it is taken as one, as it takes no text away.
        if delete
            && let Some(at) = delete_at
            && (self.note_icons.iter()).any(|(i, icon)| *i == index && icon.contains(at))
        {
            if !new {
                self.icon_clicked(index);
            }
            return;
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
                // For the selection to forget too, and the cards still to
                // come to wait for the next frame.
                self.cards.gone.push(index);
            } else {
                self.cards.close(index, &mut self.annotations);
            }
        } else if close {
            // With every card shown, closing one hides it; one opened or
            // peeked at, in a margin or not, just closes.
            if self.laid_out(index) {
                self.hide_or_show(index);
            } else {
                self.cards.close(index, &mut self.annotations);
            }
        } else if on_body && self.cards.peek == Some(index) {
            // As its own icon would.
            if self.settings.show_notes {
                self.hide_or_show(index);
            } else {
                self.cards.toggle(index, &mut self.annotations);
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
                self.search_state.reader_moved();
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

/// The spreads on each side of `focus` whose renders fit `budget`, a page's
/// taking `bytes_of` it: as many as [`KEEP`] allows, and never fewer than
/// [`KEEP_MIN_SPREADS`].
fn kept_spreads(
    budget: u64,
    spread_count: usize,
    focus: usize,
    layout: &noido_core::Layout,
    mut bytes_of: impl FnMut(usize) -> u64,
) -> usize {
    let mut spreads = KEEP;
    while spreads > KEEP_MIN_SPREADS {
        let bytes: u64 = window_keep(spread_count, focus, spreads)
            .flat_map(|spread| layout.spread_pages(spread))
            .map(&mut bytes_of)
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

    /// One frame of the viewer.
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, parent: Option<&eframe::Frame>) {
        let ctx = ui.ctx().clone();
        self.fullscreen_changed(&ctx);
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
        self.stood = Some(pages_place(&self.view));
        if let Some(mode) = self.pending_view_mode.take() {
            self.choose_view_mode(mode);
        }
        for (page, rotation) in std::mem::take(&mut self.pending_rotations) {
            self.turn_page(page, rotation);
        }
        self.receive_reload(&ctx);
        self.follow_presets(&ctx);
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
        // Fullscreen is the pages and nothing else: the bar goes, and the
        // sidebar has the search field. No rect of it may answer in its
        // place.
        let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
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
            let search = fullscreen.then(|| sidebar::SearchRow {
                text: &mut self.search,
                focus: std::mem::take(&mut self.search_focus_requested),
                counter: self.search_state.counter(),
                counter_means: self.search_state.counter_means(),
            });
            let mut input = sidebar::Input {
                search,
                layout: self.view.layout(),
                lowres: self.thumbnails.as_ref().map(|t| &t.textures),
                current,
                highlighted,
                paper,
                results: self.search_state.wanted().then(|| sidebar::Results {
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
                inert: self.typesetting_page.is_some(),
            };
            let output = self.sidebar_view.show(ui, &mut self.sidebar, &mut input);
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
        self.pagelet(&ctx);
        self.selection_bar(&ctx, parent);
        self.note_cards(&ctx);
        if !cfg!(target_os = "macos") {
            frame::border(&ctx);
        }
        self.settings_page(&ctx);
        self.info_page(&ctx);
        self.typesetting_page(&ctx);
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
        if self.notice.as_mut().is_some_and(|n| n.show(&ctx)) {
            self.notice = None;
        }
        if self.question.as_mut().is_some_and(|q| q.show(&ctx)) {
            self.question = None;
        }
        self.persist(&ctx);
        self.select.widget_focused = ctx.memory(|m| m.focused().is_some());
    }

    fn open_info_page(&mut self, ctx: &egui::Context) {
        let settings = self.state_path();
        let source = self.source.as_ref();
        self.info_page = source.map(|source| info::Page::open(source, settings, ctx));
    }

    /// The file the document's state is saved in. Finding it lists a
    /// directory: not for every frame.
    fn state_path(&self) -> Option<PathBuf> {
        let persistence = self.persistence.as_ref()?;
        Some(persistence.store.state_path(&persistence.slot))
    }

    /// Shows the document info page while it is open.
    fn info_page(&mut self, ctx: &egui::Context) {
        let (Some(page), Some(source)) = (&mut self.info_page, &self.source) else {
            return;
        };
        // The layout's own pages, rather than a copy of them per frame: a
        // long document's sizes are tens of kilobytes a frame.
        let layout = self.view.layout();
        let counts = self.search_state.counts();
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
pub(crate) mod tests;
